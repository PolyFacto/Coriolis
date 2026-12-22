// The rules of light shared by the passes that light surfaces: the lighting
// pass of `deferred.slang`, which lights the G-buffer, and the pass of
// `clusters.slang` that draws what is seen through. The file that includes
// this one declares `frame`, the values of the frame, `sky`, the sky
// prefiltered by roughness, `environment_brdf`, the table of the
// environment BRDF, and what `indirect_light.slang` reads: the light of the
// sky and of what bounces comes from the probes of indirect light. Everything it
// returns is pre-exposed, as the sky is. The shadows of the sun and the
// moon come from `shadow.slang`: what lights a surface is told how much of
// each light reaches it. The point and spot lights come from `lights.slang`,
// included at the end, which shares these rules.
//
// The rules are those of `shading.rs`, where they are tested; the frame
// gives the constants they share.

#include "indirect_light.slang"
#include "shadow.slang"

static const float PI = 3.14159265358979;

// The light of the sun at the camera, pre-exposed.
float3 sun_light()
{
    return frame.sun_illuminance.rgb * frame.pre_exposure;
}

// The light of the moon at the camera, pre-exposed.
float3 moon_light()
{
    return frame.moon_illuminance.rgb * frame.pre_exposure;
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

// The GGX lobe of `alpha` at a cosine from its axis, Unreal's D_GGX.
float ggx_lobe(float cosine, float alpha)
{
    float alpha_squared = alpha * alpha;
    float clamped = saturate(cosine);
    float denominator = clamped * clamped * (alpha_squared - 1.0) + 1.0;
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

// The square of the alpha of the GGX lobe that reflects a light seen as a
// disc of angular radius of sine `sin_radius`, as
// `shading::disc_alpha_squared`.
float disc_alpha_squared(float alpha, float sin_radius, float v_dot_h)
{
    return alpha * alpha
        + frame.specular_filter.z * sin_radius * (3.0 * alpha + sin_radius)
            / (max(v_dot_h, 0.0) + frame.specular_filter.w);
}

// The roughness a pixel shades with, its own widened by how much its unit
// `normal` turns to the next pixel across and down, as
// `shading::filtered_roughness`. Only in a fragment shader.
float filtered_roughness(float roughness, float3 normal)
{
    float3 across = ddx(normal);
    float3 down = ddy(normal);
    float change = dot(across, across) + dot(down, down);
    float kernel = min(2.0 * frame.specular_filter.x * change, frame.specular_filter.y);
    float alpha = saturate(roughness) * saturate(roughness);
    return sqrt(sqrt(min(alpha * alpha + kernel, 1.0)));
}

// The sine of the angular radius of the sun's disc.
float sun_sin_radius()
{
    float cos_radius = frame.atmosphere_layers.y;
    return sqrt(saturate(1.0 - cos_radius * cos_radius));
}

// The light a surface reflects towards the viewer from one light, a disc of
// angular radius of sine `sin_radius`, as `shading::direct_light`.
float3 direct_light(Surface surface, float3 to_viewer, float3 to_light, float3 radiance, float sin_radius)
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
    float v_dot_h = dot(to_viewer, half_vector);
    float widened = sqrt(disc_alpha_squared(ggx_alpha(surface.roughness), sin_radius, v_dot_h));
    float3 specular = fresnel_schlick(specular_colour(surface), v_dot_h)
        * ggx_lobe(dot(surface.normal, half_vector), widened)
        * smith_visibility(n_dot_v, n_dot_l, surface.roughness);
    float3 diffuse = surface.base_colour * (1.0 - surface.metal) / PI;
    return radiance * (diffuse + specular) * n_dot_l;
}

// The light a surface reflects towards the viewer from the sun and the
// moon, each times the share of it `visibility` says reaches the surface,
// and from the sky and what bounces, `irradiance` the pre-exposed light a
// white surface there reflects of it, darkened by ambient occlusion. The
// reflection of the sky is darkened as much as the probes find the surface
// darker than the open sky would make it.
float3 reflected_light(Surface surface, float occlusion, float3 to_viewer, float2 visibility, float3 irradiance)
{
    float3 lights = direct_light(surface, to_viewer, frame.direction_to_sun.xyz, sun_light(), sun_sin_radius())
            * visibility.x
        + direct_light(surface, to_viewer, frame.direction_to_moon.xyz, moon_light(), frame.celestial.y)
            * visibility.y;
    float3 ambient = irradiance * surface.base_colour * (1.0 - surface.metal);
    float n_dot_v = clamp(dot(surface.normal, to_viewer), frame.shading_rules.z, 1.0);
    float level = saturate(surface.roughness) * frame.environment.x;
    float3 prefiltered = sky.SampleLevel(reflect(-to_viewer, surface.normal), level).rgb;
    float2 brdf = environment_brdf.SampleLevel(float2(n_dot_v, saturate(surface.roughness)), 0.0).rg;
    float3 reflection = prefiltered * (specular_colour(surface) * brdf.x + brdf.y)
        * sky_reflection_share(surface.normal, irradiance);
    return lights + (ambient + reflection) * occlusion;
}

// The light a leaf of unit `normal` lets through towards the viewer from
// one light behind it, as `shading::foliage_transmission`: Unreal's Two
// Sided Foliage.
float3 foliage_transmission(float3 normal, float3 to_viewer, float3 to_light, float3 light, float3 subsurface)
{
    float wrap = frame.environment.z;
    float wrapped = saturate((wrap - dot(normal, to_light)) / ((1.0 + wrap) * (1.0 + wrap)));
    float scatter = ggx_lobe(-dot(to_viewer, to_light), frame.environment.w);
    return light * wrapped * scatter * subsurface;
}

// The light a leaf lets through towards the viewer: the sun's and the
// moon's behind it, each times the share of it `visibility` says reaches
// the leaf, and that of the sky and of what bounces from behind it,
// `behind` the pre-exposed light a white surface facing away there
// reflects of it, darkened by ambient occlusion.
float3 foliage_light(float3 normal, float3 to_viewer, float3 subsurface, float occlusion, float2 visibility, float3 behind)
{
    float3 sky_behind = behind * subsurface * occlusion;
    return foliage_transmission(normal, to_viewer, frame.direction_to_sun.xyz, sun_light(), subsurface)
            * visibility.x
        + foliage_transmission(normal, to_viewer, frame.direction_to_moon.xyz, moon_light(), subsurface)
            * visibility.y
        + sky_behind;
}

// The share of each colour of the light from behind that comes through
// glass, as `shading::glass_transmittance`.
float3 glass_transmittance(float coverage, float opacity, float3 tint, float cos_view)
{
    float3 reflected = fresnel_schlick(float3(frame.shading_rules.y), cos_view);
    return tint * (1.0 - saturate(coverage)) * (1.0 - reflected) * (1.0 - saturate(opacity));
}

#include "lights.slang"
