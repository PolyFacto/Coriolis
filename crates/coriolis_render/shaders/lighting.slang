// The rules of light shared by the passes that light surfaces: the lighting
// pass of `deferred.slang`, which lights the G-buffer, and the pass of
// `clusters.slang` that draws what is seen through. The file that includes
// this one declares `frame`, the values of the frame, `sky`, the sky
// prefiltered by roughness, and `environment_brdf`, the table of the
// environment BRDF.
//
// The rules are those of `shading.rs`, where they are tested; the frame
// gives the constants they share.

static const float PI = 3.14159265358979;

// What multiplies z^2 in the zonal harmonic of the second band, 3z^2 - 1.
static const float ZONAL_HARMONIC_SLOPE = 3.0;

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

// The GGX lobe of `alpha` at a cosine from its axis, Unreal's D_GGX.
float ggx_lobe(float cosine, float alpha)
{
    float alpha_squared = alpha * alpha;
    float clamped = saturate(cosine);
    float denominator = clamped * clamped * (alpha_squared - 1.0) + 1.0;
    return alpha_squared / (PI * denominator * denominator);
}

// GGX / Trowbridge-Reitz normal distribution.
float ggx_distribution(float n_dot_h, float roughness)
{
    return ggx_lobe(n_dot_h, ggx_alpha(roughness));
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

// The light a leaf of unit `normal` lets through towards the viewer from
// the sun behind it, as `shading::foliage_transmission`: Unreal's Two
// Sided Foliage.
float3 foliage_transmission(float3 normal, float3 to_viewer, float3 subsurface)
{
    float3 to_light = frame.direction_to_sun.xyz;
    float wrap = frame.environment.z;
    float wrapped = saturate((wrap - dot(normal, to_light)) / ((1.0 + wrap) * (1.0 + wrap)));
    float scatter = ggx_lobe(-dot(to_viewer, to_light), frame.environment.w);
    return frame.sun_radiance.rgb * wrapped * scatter * subsurface;
}

// The light a leaf lets through towards the viewer: the sun's behind it,
// and the sky's from behind it, darkened by ambient occlusion.
float3 foliage_light(float3 normal, float3 to_viewer, float3 subsurface, float occlusion)
{
    float3 sky_behind = sky_irradiance(-normal) * subsurface * occlusion;
    return foliage_transmission(normal, to_viewer, subsurface) + sky_behind;
}

// The share of each colour of the light from behind that comes through
// glass, as `shading::glass_transmittance`.
float3 glass_transmittance(float coverage, float opacity, float3 tint, float cos_view)
{
    float3 reflected = fresnel_schlick(float3(frame.shading_rules.y), cos_view);
    return tint * (1.0 - saturate(coverage)) * (1.0 - reflected) * (1.0 - saturate(opacity));
}
