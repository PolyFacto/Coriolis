// The passes that follow the geometry passes, each drawn as one triangle
// that covers the screen.
//
// The lighting pass reads the G-buffer and the depth buffer and adds to the
// scene colour, which holds the light the surfaces emit, the light each
// pixel reflects, as Unreal's Default Lit: from the sun, Lambert diffuse and
// GGX specular, and from the sky, its irradiance as ambient light and its
// prefiltered reflection, both darkened by ambient occlusion, which never
// darkens the sun. Where nothing is drawn the sky shows. The view modes that
// show what a buffer holds show it instead.
//
// The present pass brings the scene colour to the screen.
//
// The rules are those of `shading.rs`, where they are tested; the frame
// gives the constants they share.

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

static const float PI = 3.14159265358979;

// The bit of the place of a corner of the triangle that covers the screen
// which says it lies beyond the right of the screen, once shifted left by
// one, and beyond its bottom.
static const uint FAR_CORNER_BIT = 2;

// Depth of the near plane, where reversed depth is largest.
static const float NEAR_DEPTH = 1.0;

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

// What multiplies z^2 in the zonal harmonic of the second band, 3z^2 - 1.
static const float ZONAL_HARMONIC_SLOPE = 3.0;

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

// PROVISIONAL (step 9 replaces the sky): the radiance of the sky looking
// along `direction`, as `SkyGradient::radiance`.
float3 sky_radiance(float3 direction)
{
    float up = normalize(direction).z;
    if (up >= 0.0)
    {
        return lerp(frame.sky_horizon.rgb, frame.sky_zenith.rgb, sqrt(up));
    }
    float below = asin(-up) / frame.sky_ground_band.w;
    return lerp(frame.sky_horizon.rgb, frame.sky_ground_band.rgb, smoothstep(0.0, 1.0, below));
}

// The light a white Lambert surface of unit `normal` reflects from the sky,
// from its spherical harmonics.
float3 sky_irradiance(float3 normal)
{
    float3 n = normal;
    float harmonics[SKY_IRRADIANCE_COEFFICIENTS] = {
        1.0, n.y, n.z, n.x, n.x * n.y, n.y * n.z, ZONAL_HARMONIC_SLOPE * n.z * n.z - 1.0, n.x * n.z,
        n.x * n.x - n.y * n.y
    };
    float3 sum = float3(0.0);
    for (uint place = 0; place < SKY_IRRADIANCE_COEFFICIENTS; place++)
    {
        sum += frame.sky_irradiance[place].rgb * harmonics[place];
    }
    return max(sum, 0.0);
}

// The alpha of GGX for a roughness: its square, roughness clamped.
float ggx_alpha(float roughness)
{
    float clamped = clamp(roughness, frame.shading_rules.x, 1.0);
    return clamped * clamped;
}

// Schlick's approximation of Fresnel's equations.
float3 fresnel_schlick(float3 f0, float cos_theta)
{
    return f0 + (1.0 - f0) * pow(1.0 - saturate(cos_theta), frame.shading_rules.w);
}

// GGX / Trowbridge-Reitz normal distribution.
float ggx_distribution(float n_dot_h, float roughness)
{
    float alpha_squared = ggx_alpha(roughness) * ggx_alpha(roughness);
    float cosine = saturate(n_dot_h);
    float denominator = cosine * cosine * (alpha_squared - 1.0) + 1.0;
    return alpha_squared / (PI * denominator * denominator);
}

// Height-correlated Smith visibility, Unreal's Vis_SmithJointApprox.
float smith_visibility(float n_dot_v, float n_dot_l, float roughness)
{
    float alpha = ggx_alpha(roughness);
    float smallest = frame.shading_rules.z;
    float v = clamp(n_dot_v, smallest, 1.0);
    float l = clamp(n_dot_l, smallest, 1.0);
    float view = l * (v * (1.0 - alpha) + alpha);
    float light = v * (l * (1.0 - alpha) + alpha);
    return 0.5 / (view + light);
}

// What a surface is made of at a pixel.
struct Surface
{
    float3 base_colour;
    float metal;
    float roughness;
    float3 normal;
};

// Reflectance at normal incidence: that of a dielectric, the base colour
// for a metal.
float3 specular_colour(Surface surface)
{
    return lerp(float3(frame.shading_rules.y), surface.base_colour, surface.metal);
}

// The light a surface reflects towards the viewer from the sun, as
// `shading::direct_light`.
float3 direct_light(Surface surface, float3 to_viewer, float3 to_light, float3 radiance)
{
    float n_dot_l = dot(surface.normal, to_light);
    if (n_dot_l <= 0.0)
    {
        return float3(0.0);
    }
    float n_dot_v = dot(surface.normal, to_viewer);
    float3 sum = to_viewer + to_light;
    float sum_length = length(sum);
    float3 half_vector = sum_length > 0.0 ? sum / sum_length : surface.normal;
    float3 specular = fresnel_schlick(specular_colour(surface), dot(to_viewer, half_vector))
        * ggx_distribution(dot(surface.normal, half_vector), surface.roughness)
        * smith_visibility(n_dot_v, n_dot_l, surface.roughness);
    float3 diffuse = surface.base_colour * (1.0 - surface.metal) / PI;
    return radiance * (diffuse + specular) * n_dot_l;
}

// The light a surface reflects towards the viewer from the sun and the sky,
// the sky's darkened by ambient occlusion.
float3 reflected_light(Surface surface, float occlusion, float3 to_viewer)
{
    float3 sun = direct_light(surface, to_viewer, frame.direction_to_sun.xyz, frame.sun_radiance.rgb);
    float3 ambient = sky_irradiance(surface.normal) * surface.base_colour * (1.0 - surface.metal);
    float n_dot_v = clamp(dot(surface.normal, to_viewer), frame.shading_rules.z, 1.0);
    float level = saturate(surface.roughness) * frame.environment.x;
    float3 prefiltered = sky.SampleLevel(reflect(-to_viewer, surface.normal), level).rgb;
    float2 brdf = environment_brdf.SampleLevel(float2(n_dot_v, saturate(surface.roughness)), 0.0).rg;
    float3 reflection = prefiltered * (specular_colour(surface) * brdf.x + brdf.y);
    return sun + (ambient + reflection) * occlusion;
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

[shader("fragment")]
float4 lighting_main(float4 position : SV_Position) : SV_Target
{
    int3 texel = int3(int2(position.xy), 0);
    float2 ndc = position.xy / float2(frame.target_width, frame.target_height) * 2.0 - 1.0;
    float4 stored_surface = gbuffer_surface.Load(texel);
    if (decode_shading_model(stored_surface.a) == SHADING_MODEL_NONE)
    {
        float3 sky_colour = sky_radiance(camera_relative(ndc, NEAR_DEPTH));
        return float4(shows_sky(frame.view_mode) ? sky_colour : float3(0.0), 0.0);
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
        float3 to_viewer = -normalize(camera_relative(ndc, scene_depth.Load(texel)));
        shown = reflected_light(surface, base_colour_occlusion.a, to_viewer);
        break;
    }
    }
    return float4(shown, 0.0);
}

// PROVISIONAL (step 9 brings exposure and tone mapping): the scene colour
// clamped to what the screen shows.
[shader("fragment")]
float4 present_main(float4 position : SV_Position) : SV_Target
{
    float3 colour = scene_colour.Load(int3(int2(position.xy), 0)).rgb;
    return float4(saturate(colour), 1.0);
}
