// The passes that fill the tables of the sky, as Hillaire's model in
// `atmosphere.rs`, where it is tested, and the sky the scene is lit by and
// reflects, as `shading.rs` prefilters it. The tables of transmittance and
// multiple scattering depend on the atmosphere alone and are filled once;
// the others follow the lights and the camera and are filled every frame,
// before the scene is drawn:
//
// - the sky seen from the camera, by azimuth and angle from the zenith;
// - the haze between the camera and what it sees, a volume over the screen
//   and the distance;
// - the sky as a cube, from the table of the sky, then its levels blurred
//   by rougher GGX lobes, and its spherical harmonics.
//
// What they hold is pre-exposed, as every light written to the scene
// colour.

#include "shader_interface.slang"

[[vk::binding(SKY_PASS_FRAME_BINDING, 0)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(SKY_PASS_TRANSMITTANCE_BINDING, 0)]] Sampler2D<float4> transmittance_table;
[[vk::binding(SKY_PASS_MULTIPLE_SCATTERING_BINDING, 0)]] Sampler2D<float4> multiple_scattering_table;
[[vk::binding(SKY_PASS_SKY_VIEW_BINDING, 0)]] Sampler2D<float4> sky_view_table;
[[vk::binding(SKY_PASS_CUBE_BINDING, 0)]] SamplerCube<float4> sky_cube;
[[vk::binding(SKY_PASS_TRANSMITTANCE_TARGET_BINDING, 0)]] [[vk::image_format("rgba16f")]]
RWTexture2D<float4> transmittance_target;
[[vk::binding(SKY_PASS_MULTIPLE_SCATTERING_TARGET_BINDING, 0)]] [[vk::image_format("rgba16f")]]
RWTexture2D<float4> multiple_scattering_target;
[[vk::binding(SKY_PASS_SKY_VIEW_TARGET_BINDING, 0)]] [[vk::image_format("rgba16f")]]
RWTexture2D<float4> sky_view_target;
[[vk::binding(SKY_PASS_AERIAL_PERSPECTIVE_TARGET_BINDING, 0)]] [[vk::image_format("rgba16f")]]
RWTexture3D<float4> aerial_perspective_target;
[[vk::binding(SKY_PASS_CUBE_TARGETS_BINDING, 0)]] [[vk::image_format("rgba16f")]]
RWTexture2DArray<float4> cube_targets[SKY_LEVEL_COUNT];
[[vk::binding(SKY_PASS_IRRADIANCE_TARGET_BINDING, 0)]] RWStructuredBuffer<float4> irradiance_target;

[[vk::push_constant]] ConstantBuffer<SkyPassConstants> pass;

#include "atmosphere.slang"
#include "harmonics.slang"

// The alpha of a texel of a table: opaque.
static const float OPAQUE = 1.0;

// Number of faces of a cube image.
static const uint CUBE_FACES = 6;

// Each face of a cube image, in Vulkan's order, as the axis it is centred
// on, the direction its horizontal texture coordinate grows along and the
// direction its vertical one grows along, as `shading::CUBE_FACE_AXES`.
static const float3 CUBE_FACE_AXES[CUBE_FACES][3] = {
    { float3(1.0, 0.0, 0.0), float3(0.0, 0.0, -1.0), float3(0.0, -1.0, 0.0) },
    { float3(-1.0, 0.0, 0.0), float3(0.0, 0.0, 1.0), float3(0.0, -1.0, 0.0) },
    { float3(0.0, 1.0, 0.0), float3(1.0, 0.0, 0.0), float3(0.0, 0.0, 1.0) },
    { float3(0.0, -1.0, 0.0), float3(1.0, 0.0, 0.0), float3(0.0, 0.0, -1.0) },
    { float3(0.0, 0.0, 1.0), float3(1.0, 0.0, 0.0), float3(0.0, -1.0, 0.0) },
    { float3(0.0, 0.0, -1.0), float3(-1.0, 0.0, 0.0), float3(0.0, -1.0, 0.0) },
};

// Bits of the radical inverse kept for the second coordinate of a
// Hammersley point, as `shading.rs`: as many as a float holds exactly.
static const uint RADICAL_INVERSE_BITS = 24;

// Bits of a word.
static const uint WORD_BITS = 32;

// Directions sampled per texel to prefilter the sky.
static const uint SKY_SAMPLES = 128;

// Number of threads of the group that sums the sky into spherical
// harmonics: a power of two, as the sum halves the group at each step.
static const uint IRRADIANCE_GROUP_SIZE = 64;

// What a third of the sum of red, green and blue is multiplied by.
static const float THIRD = 1.0 / 3.0;

// The solid angle a texel of a cube covers goes as one over this power of
// one plus the squares of its coordinates across its face.
static const float SOLID_ANGLE_EXPONENT = 1.5;

// What crosses the air from `point` towards unit `direction`, from the
// table: nothing when the ground hides it.
float3 transmittance_towards(float3 point, float3 direction)
{
    if (is_shadowed_by_the_ground(point, direction))
    {
        return float3(0.0);
    }
    float radius = length(point);
    return transmittance_table.SampleLevel(transmittance_uv(radius, dot(point, direction) / radius), 0.0).rgb;
}

// The light scattered more than once at `point` for a light of one lux
// along unit `direction`, from the table.
float3 multiple_scattering_towards(float3 point, float3 direction)
{
    float radius = length(point);
    float cos_zenith = dot(point, direction) / radius;
    float altitude = saturate((radius - bottom_radius()) / (top_radius() - bottom_radius()));
    float2 unit = float2(cos_zenith * STEP_MIDDLE + STEP_MIDDLE, altitude);
    float2 size = float2(MULTIPLE_SCATTERING_SIZE, MULTIPLE_SCATTERING_SIZE);
    return multiple_scattering_table.SampleLevel(texel_centred(unit, size), 0.0).rgb;
}

// The light one atmosphere light of the frame scatters per kilometre at
// `point`, in `air`, towards the eye looking along unit `view`.
float3 scattered_light(float4 light, float3 point, float3 view, Medium air)
{
    float cosine = dot(view, light.xyz);
    float3 phase = air.rayleigh * rayleigh_phase(cosine) + air.mie * mie_phase(cosine);
    return light.w
        * (transmittance_towards(point, light.xyz) * phase
            + multiple_scattering_towards(point, light.xyz) * air.scattering);
}

// The light the ground at `ground` reflects of one atmosphere light.
float3 ground_light(float4 light, float3 ground)
{
    return light.w * transmittance_towards(ground, light.xyz) * saturate(dot(normalize(ground), light.xyz))
        * frame.atmosphere_planet.w / ATMOSPHERE_PI;
}

// The sky seen from `view_height` along unit `view`, as
// `atmosphere::sky_radiance`, not pre-exposed.
float3 sky_radiance(float3 view, float view_height)
{
    float3 origin = float3(0.0, 0.0, view_height);
    bool meets_ground;
    float path = march_length(origin, view, meets_ground);
    float step = path / SKY_VIEW_STEPS;
    float3 throughput = float3(1.0);
    float3 radiance = float3(0.0);
    for (uint index = 0; index < SKY_VIEW_STEPS; index++)
    {
        float3 point = origin + view * (step * (float(index) + STEP_MIDDLE));
        Medium air = medium_at(length(point) - bottom_radius());
        float3 extinction = max(air.extinction, MIN_EXTINCTION);
        float3 through_step = exp(-extinction * step);
        float3 source = scattered_light(frame.direction_to_sun, point, view, air)
            + scattered_light(frame.direction_to_moon, point, view, air);
        radiance += throughput * (source - source * through_step) / extinction;
        throughput *= through_step;
    }
    if (meets_ground)
    {
        float3 ground = origin + view * path;
        radiance += throughput * (ground_light(frame.direction_to_sun, ground) + ground_light(frame.direction_to_moon, ground));
        // The night sky lights the ground as an even sky dimmed as through
        // the air straight up.
        radiance += throughput * frame.night_sky.rgb * transmittance_towards(ground, normalize(ground))
            * frame.atmosphere_planet.w;
    }
    else
    {
        // Beyond the air, the night sky's glow, dimmed by the air crossed.
        radiance += throughput * frame.night_sky.rgb;
    }
    return radiance;
}

// Fills the table of transmittance: what crosses the air to the top from
// the radius and in the direction of each texel.
[shader("compute")]
[numthreads(SKY_GROUP_SIDE, SKY_GROUP_SIDE, 1)]
void transmittance_main(uint3 thread : SV_DispatchThreadID)
{
    uint2 size = uint2(TRANSMITTANCE_WIDTH, TRANSMITTANCE_HEIGHT);
    if (any(thread.xy >= size))
    {
        return;
    }
    float radius;
    float cos_zenith;
    transmittance_parameters((float2(thread.xy) + STEP_MIDDLE) / float2(size), radius, cos_zenith);
    float3 origin = float3(0.0, 0.0, radius);
    float3 direction = direction_at_zenith_cosine(cos_zenith);
    float step = max(ray_sphere(origin, direction, top_radius()), 0.0) / TRANSMITTANCE_STEPS;
    float3 depth = float3(0.0);
    for (uint index = 0; index < TRANSMITTANCE_STEPS; index++)
    {
        float3 point = origin + direction * (step * (float(index) + STEP_MIDDLE));
        depth += medium_at(length(point) - bottom_radius()).extinction * step;
    }
    transmittance_target[thread.xy] = float4(exp(-depth), OPAQUE);
}

// Fills the table of multiple scattering, as
// `atmosphere::multiple_scattering_texel`: the light of one lux scattered
// twice that reaches each point from every direction, evenly, times the
// sum of every further order.
[shader("compute")]
[numthreads(SKY_GROUP_SIDE, SKY_GROUP_SIDE, 1)]
void multiple_scattering_main(uint3 thread : SV_DispatchThreadID)
{
    float2 size = float2(MULTIPLE_SCATTERING_SIZE, MULTIPLE_SCATTERING_SIZE);
    if (any(thread.xy >= uint2(size)))
    {
        return;
    }
    float2 unit = unit_from_texel((float2(thread.xy) + STEP_MIDDLE) / size, size);
    float cos_zenith = 2.0 * unit.x - 1.0;
    float altitude = max(unit.y * (top_radius() - bottom_radius()), MIN_ALTITUDE);
    float3 origin = float3(0.0, 0.0, bottom_radius() + altitude);
    float3 light = direction_at_zenith_cosine(cos_zenith);
    float3 second_order = float3(0.0);
    float3 transfer = float3(0.0);
    for (uint ring = 0; ring < MULTIPLE_SCATTERING_RINGS; ring++)
    {
        float up = 2.0 * (float(ring) + STEP_MIDDLE) / MULTIPLE_SCATTERING_RINGS - 1.0;
        float across = sqrt(1.0 - up * up);
        for (uint azimuth = 0; azimuth < MULTIPLE_SCATTERING_AZIMUTHS; azimuth++)
        {
            float angle = FULL_TURN * (float(azimuth) + STEP_MIDDLE) / MULTIPLE_SCATTERING_AZIMUTHS;
            float3 direction = float3(across * cos(angle), across * sin(angle), up);
            bool meets_ground;
            float path = march_length(origin, direction, meets_ground);
            float step = path / MULTIPLE_SCATTERING_STEPS;
            float3 throughput = float3(1.0);
            for (uint index = 0; index < MULTIPLE_SCATTERING_STEPS; index++)
            {
                float3 point = origin + direction * (step * (float(index) + STEP_MIDDLE));
                Medium air = medium_at(length(point) - bottom_radius());
                float3 extinction = max(air.extinction, MIN_EXTINCTION);
                float3 through_step = exp(-extinction * step);
                float3 source = air.scattering * ISOTROPIC_PHASE * transmittance_towards(point, light);
                second_order += throughput * (source - source * through_step) / extinction;
                transfer += throughput * (air.scattering - air.scattering * through_step) / extinction;
                throughput *= through_step;
            }
            if (meets_ground)
            {
                float3 ground = origin + direction * path;
                second_order += throughput * ground_light(float4(light, 1.0), ground);
            }
        }
    }
    float count = MULTIPLE_SCATTERING_RINGS * MULTIPLE_SCATTERING_AZIMUTHS;
    multiple_scattering_target[thread.xy] = float4((second_order / count) / (1.0 - transfer / count), OPAQUE);
}

// Fills the table of the sky seen from the camera, pre-exposed.
[shader("compute")]
[numthreads(SKY_GROUP_SIDE, SKY_GROUP_SIDE, 1)]
void sky_view_main(uint3 thread : SV_DispatchThreadID)
{
    float2 size = float2(SKY_VIEW_WIDTH, SKY_VIEW_HEIGHT);
    if (any(thread.xy >= uint2(size)))
    {
        return;
    }
    float2 unit = unit_from_texel((float2(thread.xy) + STEP_MIDDLE) / size, size);
    float view_height = camera_height();
    float3 view = sky_view_direction(unit, view_height);
    sky_view_target[thread.xy] = float4(sky_radiance(view, view_height) * frame.pre_exposure, OPAQUE);
}

// Fills the volume of the haze between the camera and what it sees: for
// each column of the screen, marched once from the camera, at each slice
// the light the air added on the way, pre-exposed, and the share of light
// it let through, the mean of red, green and blue. Slice k stands for the
// distance ((k + 0.5) / AERIAL_PERSPECTIVE_SIZE)^2 times the farthest, so
// that slices are finer near the camera.
[shader("compute")]
[numthreads(SKY_GROUP_SIDE, SKY_GROUP_SIDE, 1)]
void aerial_perspective_main(uint3 thread : SV_DispatchThreadID)
{
    if (any(thread.xy >= AERIAL_PERSPECTIVE_SIZE))
    {
        return;
    }
    float2 ndc = (float2(thread.xy) + STEP_MIDDLE) / AERIAL_PERSPECTIVE_SIZE * 2.0 - 1.0;
    float3 view = view_direction(ndc);
    float3 origin = float3(0.0, 0.0, camera_height());
    float3 throughput = float3(1.0);
    float3 radiance = float3(0.0);
    float travelled = 0.0;
    for (uint slice = 0; slice < AERIAL_PERSPECTIVE_SIZE; slice++)
    {
        float depth = (float(slice) + STEP_MIDDLE) / AERIAL_PERSPECTIVE_SIZE;
        float distance = frame.atmosphere_layers.z * depth * depth;
        float step = distance - travelled;
        float3 point = origin + view * (travelled + step * STEP_MIDDLE);
        Medium air = medium_at(length(point) - bottom_radius());
        float3 extinction = max(air.extinction, MIN_EXTINCTION);
        float3 through_step = exp(-extinction * step);
        float3 source = scattered_light(frame.direction_to_sun, point, view, air)
            + scattered_light(frame.direction_to_moon, point, view, air);
        radiance += throughput * (source - source * through_step) / extinction;
        throughput *= through_step;
        travelled = distance;
        float let_through = dot(throughput, float3(THIRD));
        aerial_perspective_target[uint3(thread.xy, slice)] = float4(radiance * frame.pre_exposure, let_through);
    }
}

// The unit direction through the texel at `share` (0 to 1, right and
// down) of `face` of a cube image, as `shading::cube_direction`.
float3 cube_direction(uint face, float2 share)
{
    float3 axes[3] = CUBE_FACE_AXES[face];
    return normalize(axes[0] + axes[1] * (2.0 * share.x - 1.0) + axes[2] * (2.0 * share.y - 1.0));
}

// Fills the first level of the sky as a cube, a mirror, from the table of
// the sky. One thread per texel, the faces along Z.
[shader("compute")]
[numthreads(SKY_GROUP_SIDE, SKY_GROUP_SIDE, 1)]
void sky_cube_main(uint3 thread : SV_DispatchThreadID)
{
    if (any(thread.xy >= SKY_FACE_SIZE) || thread.z >= CUBE_FACES)
    {
        return;
    }
    float3 direction = cube_direction(thread.z, (float2(thread.xy) + STEP_MIDDLE) / SKY_FACE_SIZE);
    cube_targets[0][thread] = float4(sky_view_radiance(sky_view_table, direction), OPAQUE);
}

// A point of the unit square, the `index`th of `count` of a Hammersley
// set, as `shading::hammersley`.
float2 hammersley(uint index, uint count)
{
    uint kept = reversebits(index) >> (WORD_BITS - RADICAL_INVERSE_BITS);
    return float2(float(index) / float(count), float(kept) / float(1u << RADICAL_INVERSE_BITS));
}

// A half vector drawn from the GGX distribution of `alpha` around +Z, as
// `shading::ggx_half_vector`.
float3 ggx_half_vector(float2 point, float alpha)
{
    float phi = FULL_TURN * point.x;
    float cos_theta = sqrt((1.0 - point.y) / (1.0 + (alpha * alpha - 1.0) * point.y));
    float sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    return float3(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta);
}

// Fills one level of the sky as a cube, after the first: the first level
// seen through the GGX lobe of the level's roughness, with the viewer and
// the reflection along the normal, as `shading::prefiltered_radiance`.
[shader("compute")]
[numthreads(SKY_GROUP_SIDE, SKY_GROUP_SIDE, 1)]
void prefilter_main(uint3 thread : SV_DispatchThreadID)
{
    uint size = pass.level_size;
    if (any(thread.xy >= size) || thread.z >= CUBE_FACES)
    {
        return;
    }
    float3 normal = cube_direction(thread.z, (float2(thread.xy) + STEP_MIDDLE) / float(size));
    float roughness = float(pass.level) / float(SKY_LEVEL_COUNT - 1);
    float clamped = clamp(roughness, frame.shading_rules.x, 1.0);
    float alpha = clamped * clamped;
    // Duff and others' orthonormal basis, as the engine's math library.
    float sign = normal.z >= 0.0 ? 1.0 : -1.0;
    float a = -1.0 / (sign + normal.z);
    float b = normal.x * normal.y * a;
    float3 tangent = float3(1.0 + sign * normal.x * normal.x * a, sign * b, -sign * normal.x);
    float3 bitangent = float3(b, sign + normal.y * normal.y * a, -normal.y);
    float3 sum = float3(0.0);
    float weight = 0.0;
    for (uint index = 0; index < SKY_SAMPLES; index++)
    {
        float3 local = ggx_half_vector(hammersley(index, SKY_SAMPLES), alpha);
        float3 half_vector = tangent * local.x + bitangent * local.y + normal * local.z;
        float3 light = 2.0 * dot(normal, half_vector) * half_vector - normal;
        float n_dot_l = dot(normal, light);
        if (n_dot_l > 0.0)
        {
            sum += sky_cube.SampleLevel(light, 0.0).rgb * n_dot_l;
            weight += n_dot_l;
        }
    }
    float3 radiance = weight > 0.0 ? sum / weight : sky_cube.SampleLevel(normal, 0.0).rgb;
    cube_targets[pass.level][thread] = float4(radiance, OPAQUE);
}

// What each thread of the group summed, gathered for the group to add up.
groupshared float3 summed_light[IRRADIANCE_GROUP_SIZE][SKY_IRRADIANCE_COEFFICIENTS];
groupshared float summed_weight[IRRADIANCE_GROUP_SIZE];

// Sums the first level of the sky as a cube into spherical harmonics, as
// `shading::irradiance_coefficients`: each texel weighed by the solid
// angle it covers, the whole scaled to the sphere, each sum multiplied by
// its weight in the pass's values. One group.
[shader("compute")]
[numthreads(IRRADIANCE_GROUP_SIZE, 1, 1)]
void irradiance_main(uint thread : SV_GroupIndex)
{
    float3 light[SKY_IRRADIANCE_COEFFICIENTS];
    for (uint place = 0; place < SKY_IRRADIANCE_COEFFICIENTS; place++)
    {
        light[place] = float3(0.0);
    }
    float weight = 0.0;
    uint face_texels = SKY_FACE_SIZE * SKY_FACE_SIZE;
    for (uint texel = thread; texel < CUBE_FACES * face_texels; texel += IRRADIANCE_GROUP_SIZE)
    {
        uint face = texel / face_texels;
        uint2 at = uint2(texel % SKY_FACE_SIZE, (texel % face_texels) / SKY_FACE_SIZE);
        float2 share = (float2(at) + STEP_MIDDLE) / SKY_FACE_SIZE;
        float2 across = share * 2.0 - 1.0;
        float solid_angle = pow(1.0 + dot(across, across), -SOLID_ANGLE_EXPONENT);
        float3 radiance = cube_targets[0][uint3(at, face)].rgb;
        float values[SKY_IRRADIANCE_COEFFICIENTS];
        harmonic_polynomials(cube_direction(face, share), values);
        for (uint place = 0; place < SKY_IRRADIANCE_COEFFICIENTS; place++)
        {
            light[place] += radiance * values[place] * solid_angle;
        }
        weight += solid_angle;
    }
    for (uint place = 0; place < SKY_IRRADIANCE_COEFFICIENTS; place++)
    {
        summed_light[thread][place] = light[place];
    }
    summed_weight[thread] = weight;
    GroupMemoryBarrierWithGroupSync();
    for (uint stride = IRRADIANCE_GROUP_SIZE / 2; stride > 0; stride /= 2)
    {
        if (thread < stride)
        {
            for (uint place = 0; place < SKY_IRRADIANCE_COEFFICIENTS; place++)
            {
                summed_light[thread][place] += summed_light[thread + stride][place];
            }
            summed_weight[thread] += summed_weight[thread + stride];
        }
        GroupMemoryBarrierWithGroupSync();
    }
    if (thread == 0)
    {
        float scale = SPHERE_SOLID_ANGLE / summed_weight[0];
        for (uint place = 0; place < SKY_IRRADIANCE_COEFFICIENTS; place++)
        {
            float harmonic_weight = pass.harmonic_weights[place / 4][place % 4];
            irradiance_target[place] = float4(summed_light[0][place] * scale * harmonic_weight, 0.0);
        }
    }
}
