// The passes that follow the geometry passes, each drawn as one triangle
// that covers the screen.
//
// The lighting pass reads the G-buffer and the depth buffer and adds to the
// scene colour, which holds the light the surfaces emit, the light each
// pixel reflects, as Unreal's Default Lit: from the sun and the moon,
// Lambert diffuse and GGX specular, and from the sky, its irradiance as
// ambient light and its prefiltered reflection, both darkened by ambient
// occlusion, which never darkens the sun nor the moon. Foliage adds the
// light it lets through from behind, as Unreal's Two Sided Foliage. The haze
// between the camera and the surface then dims all of it, the light the
// surface emits included, and adds its own. Where nothing is drawn the sky
// shows, with the sun's disc. The view modes that show what a buffer holds
// show it instead.
//
// The present pass brings the scene colour to the screen, or in the
// overdraw view how many times each pixel was drawn.
//
// The rules of light are those of `lighting.slang`, those of the
// atmosphere those of `atmosphere.slang`.

#include "shader_interface.slang"
#include "gbuffer.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(GBUFFER_BASE_COLOUR_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_base_colour;
[[vk::binding(GBUFFER_NORMAL_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_normal;
[[vk::binding(GBUFFER_SURFACE_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_surface;
[[vk::binding(SCENE_DEPTH_BINDING, FRAME_SET)]] Texture2D<float> scene_depth;
[[vk::binding(SCENE_COLOUR_BINDING, FRAME_SET)]] Texture2D<float4> scene_colour;
[[vk::binding(SKY_BINDING, FRAME_SET)]] SamplerCube<float4> sky;
[[vk::binding(ENVIRONMENT_BRDF_BINDING, FRAME_SET)]] Sampler2D<float4> environment_brdf;
[[vk::binding(GBUFFER_SUBSURFACE_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_subsurface;
[[vk::binding(OVERDRAW_BINDING, FRAME_SET)]] StructuredBuffer<uint> overdraw;
[[vk::binding(SKY_VIEW_BINDING, FRAME_SET)]] Sampler2D<float4> sky_view_table;
[[vk::binding(AERIAL_PERSPECTIVE_BINDING, FRAME_SET)]] Sampler3D<float4> aerial_perspective;
[[vk::binding(SKY_IRRADIANCE_BINDING, FRAME_SET)]] StructuredBuffer<float4> sky_harmonics;

#include "lighting.slang"
#include "atmosphere.slang"

// The bit of the place of a corner of the triangle that covers the screen
// which says it lies beyond the right of the screen, once shifted left by
// one, and beyond its bottom.
static const uint FAR_CORNER_BIT = 2;

// Depth the triangle that covers the screen is drawn at; nothing tests it.
static const float FULLSCREEN_DEPTH = 0.0;

// Base colour of every surface in the view of the light alone: a neutral
// grey, as Unreal's Lighting Only.
static const float3 LIGHTING_ONLY_GREY = float3(0.5, 0.5, 0.5);

// The sRGB curve, which the screen applies: the encoded value up to which
// it is a straight line, the slope of that line, then the offset, scale and
// exponent of its curved part.
static const float SRGB_STRAIGHT_PART_END = 0.04045;
static const float SRGB_STRAIGHT_SLOPE = 12.92;
static const float SRGB_CURVE_OFFSET = 0.055;
static const float SRGB_CURVE_SCALE = 1.055;
static const float SRGB_CURVE_EXPONENT = 2.4;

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

// The light that shows a value of 0 to 1 on the screen as that value: what
// the views of data, which are not colours, show.
float3 shown_as_is(float3 value)
{
    float3 curved = pow((value + SRGB_CURVE_OFFSET) / SRGB_CURVE_SCALE, SRGB_CURVE_EXPONENT);
    return select(value <= SRGB_STRAIGHT_PART_END, value / SRGB_STRAIGHT_SLOPE, curved);
}

// Whether a view mode shows the sky where nothing is drawn; the views of
// what a buffer holds show black.
bool shows_sky(uint view_mode)
{
    return view_mode == VIEW_LIT || view_mode == VIEW_CLUSTERS || view_mode == VIEW_OBJECTS
        || view_mode == VIEW_LODS || view_mode == VIEW_LIGHTING_ONLY || view_mode == VIEW_UNLIT
        || view_mode == VIEW_LAYERS;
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
    if (shading_model == SHADING_MODEL_NONE)
    {
        float3 view = view_direction(ndc);
        float3 sky_colour = sky_view_radiance(sky_view_table, view) + celestial_bodies(view);
        output.light = float4(shows_sky(frame.view_mode) ? sky_colour : float3(0.0), 0.0);
        return output;
    }
    float4 base_colour_occlusion = gbuffer_base_colour.Load(texel);
    float3 stored_normal = gbuffer_normal.Load(texel).xyz;
    float3 shown;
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
    default:
    {
        Surface surface;
        surface.base_colour = base_colour_occlusion.rgb;
        surface.metal = stored_surface.g;
        surface.roughness = stored_surface.r;
        surface.normal = decode_normal(stored_normal);
        if (frame.view_mode == VIEW_LIGHTING_ONLY)
        {
            surface.base_colour = LIGHTING_ONLY_GREY;
            surface.metal = 0.0;
        }
        float3 relative = camera_relative(ndc, scene_depth.Load(texel));
        float3 to_viewer = -normalize(relative);
        shown = reflected_light(surface, base_colour_occlusion.a, to_viewer);
        if (shading_model == SHADING_MODEL_TWO_SIDED_FOLIAGE)
        {
            float3 subsurface = gbuffer_subsurface.Load(texel).rgb;
            shown += foliage_light(surface.normal, to_viewer, subsurface, base_colour_occlusion.a);
        }
        float4 haze = aerial_perspective_at(aerial_perspective, screen_share, length(relative));
        shown = shown * haze.a + haze.rgb;
        output.filter = float4(haze.aaa, 1.0);
        break;
    }
    }
    output.light = float4(shown, 0.0);
    return output;
}

// PROVISIONAL (step 9 brings exposure and tone mapping): the scene colour
// clamped to what the screen shows. In the overdraw view, the colour of the
// number of times the pixel was drawn instead.
[shader("fragment")]
float4 present_main(float4 position : SV_Position) : SV_Target
{
    uint2 pixel = uint2(position.xy);
    if (frame.view_mode == VIEW_OVERDRAW)
    {
        uint count = overdraw[pixel.y * frame.target_width + pixel.x];
        return float4(shown_as_is(frame.overdraw_ramp[min(count, OVERDRAW_COLOURS - 1)].rgb), 1.0);
    }
    float3 colour = scene_colour.Load(int3(int2(pixel), 0)).rgb;
    return float4(saturate(colour), 1.0);
}
