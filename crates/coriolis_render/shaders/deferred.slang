// The lighting pass, which follows the geometry passes, drawn as one
// triangle that covers the screen.
//
// The lighting pass reads the G-buffer and the depth buffer and adds to the
// scene colour, which holds the light the surfaces emit, the light each
// pixel reflects, as Unreal's Default Lit: from the sun and the moon,
// Lambert diffuse and GGX specular, and from the sky and what bounces, the
// light the probes of indirect light give as ambient light and the
// reflection of what they see and of the prefiltered sky, both darkened by ambient occlusion and
// by the sky the pixel sees close around it, which `sky_occlusion.slang`
// traced, neither of which darkens the sun nor the moon. Foliage adds the light it lets through from behind, as Unreal's Two
// Sided Foliage. The sun and the moon are held back by the shadows of
// `shadow.slang`: the cascades, and the contact shadows the depth buffer
// gives. The point and spot lights of the pixel's cell of the light grid
// add their light by the same rules, as `lights.slang` reads them. The haze
// between the camera and the surface then dims all of it, the light the
// surface emits included, and adds its own. Where nothing is drawn the sky
// shows, with the sun's disc, the moon and the stars. The view modes that
// show what a buffer holds show it instead; the view of motion, how each
// pixel moved, the sky by the turn of the camera. Everything it adds is
// multiplied by the pre-exposure of the frame, as every light written into
// the scene colour is; `post.slang` brings it to the screen.
//
// The rules of light are those of `lighting.slang`, those of the
// atmosphere those of `atmosphere.slang`.

#include "shader_interface.slang"
#include "gbuffer.slang"
#include "screen.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(GBUFFER_BASE_COLOUR_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_base_colour;
[[vk::binding(GBUFFER_NORMAL_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_normal;
[[vk::binding(GBUFFER_SURFACE_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_surface;
[[vk::binding(SCENE_DEPTH_BINDING, FRAME_SET)]] Texture2D<float> scene_depth;
[[vk::binding(SKY_BINDING, FRAME_SET)]] SamplerCube<float4> sky;
[[vk::binding(ENVIRONMENT_BRDF_BINDING, FRAME_SET)]] Sampler2D<float4> environment_brdf;
[[vk::binding(GBUFFER_SUBSURFACE_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_subsurface;
[[vk::binding(SKY_VIEW_BINDING, FRAME_SET)]] Sampler2D<float4> sky_view_table;
[[vk::binding(AERIAL_PERSPECTIVE_BINDING, FRAME_SET)]] Sampler3D<float4> aerial_perspective;
[[vk::binding(SKY_IRRADIANCE_BINDING, FRAME_SET)]] StructuredBuffer<float4> sky_harmonics;
[[vk::binding(MOON_BINDING, FRAME_SET)]] Sampler2D<float4> moon_map;
[[vk::binding(SKY_VISIBILITY_BINDING, FRAME_SET)]] Texture2D<float> sky_visibility;
[[vk::binding(GBUFFER_MOTION_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_motion;
[[vk::binding(PROBE_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<ProbeUniforms> probe_uniforms;
[[vk::binding(PROBE_IRRADIANCE_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_irradiance;
[[vk::binding(PROBE_DISTANCE_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_distance;
[[vk::binding(PROBE_RECORDS_BINDING, FRAME_SET)]] StructuredBuffer<ProbeRecord> probe_records;
[[vk::binding(PROBE_SEEN_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_seen;
[[vk::binding(PROBE_OPEN_SKY_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_open_sky;

#include "lighting.slang"
#include "atmosphere.slang"
#include "motion.slang"

// The bit of the place of a corner of the triangle that covers the screen
// which says it lies beyond the right of the screen, once shifted left by
// one, and beyond its bottom.
static const uint FAR_CORNER_BIT = 2;

// Depth the triangle that covers the screen is drawn at; nothing tests it.
static const float FULLSCREEN_DEPTH = 0.0;

// Base colour of every surface in the view of the light alone: a neutral
// grey, as Unreal's Lighting Only.
static const float3 LIGHTING_ONLY_GREY = float3(0.5, 0.5, 0.5);

// Share of the base colour of a surface the colour of its cascade takes in
// the view of the cascades.
static const float CASCADE_TINT = 0.6;

// How far a pixel moves for the view of motion to show it at its brightest,
// in pixels; it shows slower ones darker, in proportion.
static const float MOTION_VIEW_BRIGHTEST_PIXELS = 8.0;

// What turns a hue, from 0 to 1 round the circle of colours, into its red,
// green and blue: the offsets of the three channels round the circle, the
// number of sixths of it, and the middle of the ramp each channel follows.
static const float3 HUE_CHANNEL_OFFSETS = float3(1.0, 2.0 / 3.0, 1.0 / 3.0);
static const float HUE_SIXTHS = 6.0;
static const float HUE_RAMP_MIDDLE = 3.0;

// How the view of motion shows a motion, in shares of the screen, as a
// value from 0 to 1 of each channel: black for none, the hue of its
// direction, brighter the longer it is.
float3 motion_colour(float2 motion)
{
    float2 pixels = motion * picture_size();
    float hue = atan2(pixels.y, pixels.x) / FULL_TURN;
    float3 channels = saturate(abs(frac(hue + HUE_CHANNEL_OFFSETS) * HUE_SIXTHS - HUE_RAMP_MIDDLE) - 1.0);
    return channels * saturate(length(pixels) / MOTION_VIEW_BRIGHTEST_PIXELS);
}

// One triangle that covers the screen: its corners are the top left of the
// screen, twice its width to the right and twice its height below.
[shader("vertex")]
float4 fullscreen_main(uint corner : SV_VulkanVertexID) : SV_Position
{
    float2 share = float2((corner << 1) & FAR_CORNER_BIT, corner & FAR_CORNER_BIT);
    return float4(share * 2.0 - 1.0, FULLSCREEN_DEPTH, 1.0);
}

// The point of clip space at a normalised screen coordinate and a depth, as
// a position relative to the camera in the axes of the world.
float3 camera_relative(float2 ndc, float depth)
{
    float4 point = mul(frame.camera_relative_from_clip, float4(ndc, depth, 1.0));
    return point.xyz / point.w;
}

// What the lighting pass gives the scene colour: the light added, and what
// multiplies the light the surface emits, already there.
struct LightingOutput
{
    [[vk::location(0)]] [[vk::index(0)]] float4 light : SV_Target0;
    [[vk::location(0)]] [[vk::index(1)]] float4 filter : SV_Target1;
};

[shader("fragment")]
LightingOutput lighting_main(float4 position : SV_Position)
{
    int3 texel = int3(int2(position.xy), 0);
    float2 screen_share = position.xy / float2(frame.target_width, frame.target_height);
    float2 ndc = screen_share * 2.0 - 1.0;
    float4 stored_surface = gbuffer_surface.Load(texel);
    uint shading_model = decode_shading_model(stored_surface.a);
    LightingOutput output;
    output.filter = float4(1.0);
    if (frame.view_mode == VIEW_MOTION_VECTORS)
    {
        float2 motion = shading_model == SHADING_MODEL_NONE
            ? camera_motion(position.xy, scene_depth.Load(texel))
            : gbuffer_motion.Load(texel).xy;
        output.light = float4(shown_as_is(motion_colour(motion)) * frame.pre_exposure, 0.0);
        return output;
    }
    if (shading_model == SHADING_MODEL_NONE)
    {
        float3 view = view_direction(ndc);
        float3 sky_colour = sky_view_radiance(sky_view_table, view) + celestial_bodies(view, moon_map);
        output.light = float4(shows_sky(frame.view_mode) ? sky_colour : float3(0.0), 0.0);
        return output;
    }
    float4 base_colour_occlusion = gbuffer_base_colour.Load(texel);
    float3 stored_normal = gbuffer_normal.Load(texel).xyz;
    float3 shown;
    // Whether `shown` is light, already multiplied by the pre-exposure, or
    // a value of a buffer, which the present pass shows as it is once the
    // pre-exposure is divided out again.
    bool is_light = false;
    switch (frame.view_mode)
    {
    case VIEW_BASE_COLOUR:
    case VIEW_UNLIT:
    case VIEW_TEXEL_DENSITY:
        shown = base_colour_occlusion.rgb;
        break;
    case VIEW_WORLD_NORMAL:
        shown = shown_as_is(stored_normal);
        break;
    case VIEW_ROUGHNESS:
        shown = shown_as_is(float3(stored_surface.r));
        break;
    case VIEW_METAL:
        shown = shown_as_is(float3(stored_surface.g));
        break;
    case VIEW_OCCLUSION:
        shown = shown_as_is(float3(base_colour_occlusion.a));
        break;
    case VIEW_EMISSIVE:
        shown = float3(0.0);
        break;
    case VIEW_SKY_OCCLUSION:
        shown = shown_as_is(float3(sky_visibility.Load(texel)));
        break;
    case VIEW_INDIRECT_LIGHT:
    {
        float3 relative = camera_relative(ndc, scene_depth.Load(texel));
        float3 normal = decode_normal(stored_normal);
        shown = indirect_irradiance(frame.camera_position.xyz + relative, normal, -normalize(relative));
        is_light = true;
        break;
    }
    case VIEW_REFLECTIONS:
    {
        float3 relative = camera_relative(ndc, scene_depth.Load(texel));
        Surface surface;
        surface.base_colour = base_colour_occlusion.rgb;
        surface.metal = stored_surface.g;
        surface.roughness = stored_surface.r;
        surface.normal = decode_normal(stored_normal);
        shown = indirect_light(frame.camera_position.xyz + relative, surface, -normalize(relative)).reflection;
        is_light = true;
        break;
    }
    case VIEW_LIGHT_COMPLEXITY:
    {
        uint reaching = lights_reaching(camera_relative(ndc, scene_depth.Load(texel)), position.xy);
        shown = shown_as_is(frame.light_complexity_ramp[min(reaching, LIGHT_COMPLEXITY_COLOURS - 1)].rgb);
        break;
    }
    default:
    {
        Surface surface;
        surface.base_colour = base_colour_occlusion.rgb;
        surface.metal = stored_surface.g;
        surface.roughness = stored_surface.r;
        surface.normal = decode_normal(stored_normal);
        float3 relative = camera_relative(ndc, scene_depth.Load(texel));
        if (frame.view_mode == VIEW_LIGHTING_ONLY)
        {
            surface.base_colour = LIGHTING_ONLY_GREY;
            surface.metal = 0.0;
        }
        else if (frame.view_mode == VIEW_SHADOW_CASCADES)
        {
            surface.base_colour = lerp(surface.base_colour, cascade_colour(relative), CASCADE_TINT);
        }
        float3 to_viewer = -normalize(relative);
        // What darkens the light of the sky: the material's ambient
        // occlusion, and what hides the sky from the pixel.
        float sky_occlusion = base_colour_occlusion.a * sky_visibility.Load(texel);
        float cascades = cascade_shadow(relative, surface.normal, position.xy);
        // What a leaf lets through comes from behind it, where the depth
        // buffer holds nothing of what may shade it: only the cascades
        // shadow it.
        float contact = contact_shadow(scene_depth, relative, position.xy);
        float3 world_position = frame.camera_position.xyz + relative;
        IndirectLight indirect = indirect_light(world_position, surface, to_viewer);
        shown = reflected_light(surface, sky_occlusion, to_viewer, light_visibility(cascades * contact), indirect);
        bool is_leaf = shading_model == SHADING_MODEL_TWO_SIDED_FOLIAGE;
        float3 subsurface = is_leaf ? gbuffer_subsurface.Load(texel).rgb : float3(0.0);
        if (is_leaf)
        {
            float3 behind = indirect_irradiance(world_position, -surface.normal, to_viewer);
            shown += foliage_light(
                surface.normal, to_viewer, subsurface, sky_occlusion, light_visibility(cascades), behind);
        }
        shown += point_lights(surface, to_viewer, relative, position.xy, is_leaf, subsurface);
        float4 haze = aerial_perspective_at(aerial_perspective, screen_share, length(relative));
        shown = shown * haze.a + haze.rgb;
        output.filter = float4(haze.aaa, 1.0);
        is_light = true;
        break;
    }
    }
    output.light = float4(is_light ? shown : shown * frame.pre_exposure, 0.0);
    return output;
}
