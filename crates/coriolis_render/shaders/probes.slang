// The passes that keep the probes of indirect light up to date, the rules
// of `probes.rs`, where they are tested: a probe is a point that holds the
// light it receives from every direction and how far it sees, as Unreal's
// Volumetric Lightmap holds the light of its points, but computed again
// all the time, as NVIDIA's Dynamic Diffuse Global Illumination does.
//
// Each frame:
// - the scroll pass gives every probe whose grid moved on, as it follows
//   the camera, a fresh start at its new place, and counts the probes that
//   give no light;
// - the lamp pass lists the point and spot lights that may reach each cell
//   of the grids of `probe_lamps.slang`, when some bounce;
// - the trace pass casts the rays of the probes the frame updates, by
//   hardware ray tracing: a ray that meets a surface brings the light the
//   surface emits, and that it reflects from the sun, the moon and the
//   point and spot lights, a shadow ray deciding whether they reach it, and from the sky and what bounces, which the
//   probes themselves give it as the previous frame left them; a ray that
//   meets nothing brings the light of the sky; one that meets the back of
//   a surface brings nothing and says so;
// - the update pass mixes the rays of each of those probes into its maps,
//   of the light it receives, of how far it sees and of what it sees there,
//   weighing them more the faster light must follow, and moves a probe
//   that stands too near a surface, or inside something, clear of it, or
//   turns it off when it cannot;
// - the sample pass measures the light at the points the frame asks for.
//
// What the probes hold is light as it is, in nits, not pre-exposed: a
// probe keeps it from frame to frame while the exposure changes.

#include "shader_interface.slang"
#include "sampling.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(COUNTERS_BINDING, FRAME_SET)]] RWStructuredBuffer<uint> counters;
[[vk::binding(MATERIALS_BINDING, FRAME_SET)]] StructuredBuffer<MaterialRecord> materials;
[[vk::binding(SKY_BINDING, FRAME_SET)]] SamplerCube<float4> sky;
[[vk::binding(SKY_IRRADIANCE_BINDING, FRAME_SET)]] StructuredBuffer<float4> sky_harmonics;
[[vk::binding(PROBE_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<ProbeUniforms> probe_uniforms;
[[vk::binding(PROBE_IRRADIANCE_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_irradiance;
[[vk::binding(PROBE_DISTANCE_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_distance;
[[vk::binding(PROBE_RECORDS_BINDING, FRAME_SET)]] StructuredBuffer<ProbeRecord> probe_records;
[[vk::binding(PROBE_SEEN_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_seen;
[[vk::binding(PROBE_OPEN_SKY_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_open_sky;

[[vk::binding(VERTICES_BINDING, GEOMETRY_SET)]] StructuredBuffer<VertexRecord> vertices;
[[vk::binding(TEXTURES_BINDING, GEOMETRY_SET)]] Sampler2D textures[];

[[vk::binding(PROBE_SCENE_BINDING, PROBE_SET)]] RaytracingAccelerationStructure scene;
[[vk::binding(PROBE_SURFACES_BINDING, PROBE_SET)]] StructuredBuffer<uint2> surfaces;
[[vk::binding(PROBE_CORNERS_BINDING, PROBE_SET)]] StructuredBuffer<uint> corners;
[[vk::binding(PROBE_RAYS_BINDING, PROBE_SET)]] RWStructuredBuffer<float4> rays;
[[vk::binding(PROBE_UPDATES_BINDING, PROBE_SET)]] StructuredBuffer<uint> updates;
[[vk::binding(PROBE_IRRADIANCE_TARGET_BINDING, PROBE_SET)]] RWTexture2DArray<float4> irradiance_target;
[[vk::binding(PROBE_DISTANCE_TARGET_BINDING, PROBE_SET)]] RWTexture2DArray<float2> distance_target;
[[vk::binding(PROBE_RECORDS_TARGET_BINDING, PROBE_SET)]] RWStructuredBuffer<ProbeRecord> records_target;
[[vk::binding(PROBE_SAMPLES_BINDING, PROBE_SET)]] RWStructuredBuffer<float4> samples;
[[vk::binding(PROBE_GLOWS_BINDING, PROBE_SET)]] StructuredBuffer<float> glows;
[[vk::binding(PROBE_LAMPS_BINDING, PROBE_SET)]] StructuredBuffer<LightRecord> lamps;
[[vk::binding(PROBE_LAMP_CELLS_BINDING, PROBE_SET)]] RWStructuredBuffer<uint> lamp_cells;
[[vk::binding(PROBE_SEEN_TARGET_BINDING, PROBE_SET)]] [[vk::image_format("r11f_g11f_b10f")]]
RWTexture2DArray<float3> seen_target;
[[vk::binding(PROBE_OPEN_SKY_TARGET_BINDING, PROBE_SET)]] [[vk::image_format("r8")]]
RWTexture2DArray<float> open_sky_target;

#include "tracing.slang"
#include "indirect_light.slang"
#include "probe_lamps.slang"

static const float PI = 3.14159265358979;

// The fractional part of the golden ratio, the turn from one direction of
// a spherical Fibonacci set to the next, as `probes::GOLDEN_TURN`.
static const float GOLDEN_TURN = 0.618033988749895;

// The level of the textures of materials the rays read their colour at:
// a blur of their texels, as the light that bounces carries no detail, as
// `probes::TEXTURE_LEVEL`.
static const float PROBE_TEXTURE_LEVEL = 4.0;

// The roughness whose level of the prefiltered sky a ray that meets
// nothing reads: a ray stands for a patch of directions, not a point.
static const float PROBE_SKY_ROUGHNESS = 0.5;

// The brightest light a surface emits the probes take, in nits, as
// `probes::MAX_BOUNCED_EMISSION`.
static const float MAX_BOUNCED_EMISSION = 32000.0;

// How far above a surface a shadow ray starts, in metres, per metre of the
// ray that met it, and at least.
static const float SHADOW_RAY_OFFSET_PER_METRE = 0.002;
static const float SHADOW_RAY_OFFSET = 0.01;

// Shortest cross product of two edges of a triangle whose direction is
// taken as its normal: below it, the triangle is too thin to face a way.
static const float MIN_TRIANGLE_CROSS = 1e-12;

// Shortest normal painted on the corners of a triangle whose direction is
// taken.
static const float MIN_VERTEX_NORMAL = 1e-6;

// How sharply the weight of a ray in a texel of the map of distances falls
// as it turns from the direction of the texel, as RTXGI's.
static const float DISTANCE_SHARPNESS = 50.0;

// The brightest light the maps of the surfaces a probe sees hold, in nits,
// as `probes::MAX_SEEN_LIGHT`.
static const float MAX_SEEN_LIGHT = 64512.0;

// The bits after the first of red, green and blue in the format of those
// maps, and its smallest exponent, as `probes::SEEN_MANTISSA_BITS` and
// `probes::SEEN_LEAST_EXPONENT`.
static const float3 SEEN_MANTISSA_BITS = float3(6.0, 6.0, 5.0);
static const float SEEN_LEAST_EXPONENT = -14.0;

// Smallest weight of the rays of a texel its mean is taken over.
static const float MIN_SEEN_WEIGHT = 1e-20;

// The steps of the map of open sky from none to all, as
// `probes::OPEN_SKY_STEPS`.
static const float OPEN_SKY_STEPS = 255.0;

// The share of how far a ray went to the back of a surface that the map of
// distances keeps, as `probes::BACKFACE_DISTANCE_SHARE`: a probe behind a
// wall sees it as nearer, so that it lights less of what lies past it.
static const float BACKFACE_DISTANCE_SHARE = 0.2;

// How far a probe sees at most, in diagonals of a cell, times the diagonal
// of a cube of side one.
static const float DISTANCE_REACH = 1.5;
static const float CELL_DIAGONAL = 1.7320508;

// Half the diagonal of a cube of side one.
static const float CELL_HALF_DIAGONAL = CELL_DIAGONAL * 0.5;

// The share of the rays of a probe that meet the back of a surface above
// which it stands inside something, as `probes::BACKFACE_SHARE`.
static const float BACKFACE_SHARE = 0.25;

// How near a surface a probe may stand, as a share of the distance between
// probes, as `probes::MIN_FRONTFACE_SHARE`.
static const float MIN_FRONTFACE_SHARE = 0.1;

// How far a probe may move from its point of the lattice, as a share of
// the distance between probes, as `probes::MAX_OFFSET_SHARE`.
static const float MAX_OFFSET_SHARE = 0.45;

// The share of the light that one update leaves to change, from one update
// to the next with no time between them, over the reaction time: a tenth,
// so that nine tenths of a change are reached, as `probes::REACTION_LEFT`.
static const float REACTION_LEFT = 0.1;

// Mask of the place of a probe in an entry of the list of updates.
static const uint PROBE_SLOT_MASK = (1u << PROBE_GRID_SHIFT) - 1;

// Number of threads of a group of the update pass.
static const uint UPDATE_GROUP_THREADS = PROBE_UPDATE_GROUP_SIDE * PROBE_UPDATE_GROUP_SIDE;

// The `index`th of `count` directions spread evenly over the sphere, a
// spherical Fibonacci set, as `probes::fibonacci_direction`.
float3 fibonacci_direction(uint index, uint count)
{
    float z = 1.0 - (2.0 * float(index) + 1.0) / float(count);
    float across = sqrt(max(1.0 - z * z, 0.0));
    float turn = frac(float(index) * GOLDEN_TURN) * 2.0 * PI;
    return float3(across * cos(turn), across * sin(turn), z);
}

// The rotation, as a unit quaternion, the rays of the probe at `place`
// turn by in its update `update`, as `probes::ray_rotation`: unrelated
// from one update to the next, so that over its updates a probe casts its
// rays every way, and the same in every drawing.
float4 ray_rotation(uint place, uint update)
{
    uint first = mixed_bits(place ^ mixed_bits(update));
    uint second = mixed_bits(first);
    uint third = mixed_bits(second);
    float u1 = unit_share(first);
    float turn2 = 2.0 * PI * unit_share(second);
    float turn3 = 2.0 * PI * unit_share(third);
    float low = sqrt(1.0 - u1);
    float high = sqrt(u1);
    return float4(low * sin(turn2), low * cos(turn2), high * sin(turn3), high * cos(turn3));
}

// `vector` turned by unit quaternion `rotation`.
float3 rotated(float4 rotation, float3 vector)
{
    float3 turn = 2.0 * cross(rotation.xyz, vector);
    return vector + rotation.w * turn + cross(rotation.xyz, turn);
}

// How many of the `count` rays of a probe are cast the same way at every
// update, its first ones, which alone move it and tell whether it stands
// inside something, as `probes::fixed_ray_count`.
uint fixed_ray_count(uint count)
{
    return count / PROBE_FIXED_RAY_DIVISOR;
}

// The direction of ray `ray` of `count` that the probe at `place` casts
// in its update `update`, as `probes::ray_direction`: a fixed ray along
// its own Fibonacci set, the others along theirs turned another way at each
// update.
float3 probe_ray_direction(uint ray, uint count, uint place, uint update)
{
    uint steady = fixed_ray_count(count);
    if (ray < steady)
    {
        return fibonacci_direction(ray, steady);
    }
    return rotated(ray_rotation(place, update), fibonacci_direction(ray - steady, count - steady));
}

// The grid of an entry of the list of updates.
uint entry_grid(uint entry)
{
    return entry >> PROBE_GRID_SHIFT;
}

// The place of a probe in its grid of an entry of the list of updates.
uint entry_slot(uint entry)
{
    return entry & PROBE_SLOT_MASK;
}

// The cell a record says its probe stands at.
int3 record_cell(ProbeRecord record)
{
    return int3(asint(record.cell_x), asint(record.cell_y), asint(record.cell_z));
}

[shader("compute")]
[numthreads(PROBE_GROUP_SIZE, 1, 1)]
void scroll_main(uint3 thread : SV_DispatchThreadID)
{
    uint place = thread.x;
    uint total = probe_uniforms.grid_count * probes_per_grid();
    bool is_probe = place < total;
    uint state = PROBE_WAITING;
    if (is_probe)
    {
        uint grid = place / probes_per_grid();
        uint slot = place % probes_per_grid();
        int3 cell = cell_of_slot(grid, slot);
        ProbeRecord record = records_target[place];
        if (any(record_cell(record) != cell))
        {
            record.offset_time = float4(0.0);
            record.cell_x = asuint(cell.x);
            record.cell_y = asuint(cell.y);
            record.cell_z = asuint(cell.z);
            record.state = PROBE_WAITING;
            record.update_count = 0;
            records_target[place] = record;
        }
        state = record.state;
    }
    if (frame.counts_culling != 0)
    {
        uint off = WaveActiveCountBits(is_probe && state == PROBE_OFF);
        uint waiting = WaveActiveCountBits(is_probe && state == PROBE_WAITING);
        if (WaveIsFirstLane())
        {
            InterlockedAdd(counters[COUNTER_PROBES_OFF], off);
            InterlockedAdd(counters[COUNTER_PROBES_WAITING], waiting);
        }
    }
}

[shader("compute")]
[numthreads(PROBE_GROUP_SIZE, 1, 1)]
void lamp_main(uint3 thread : SV_DispatchThreadID)
{
    if (thread.x < LAMP_GRID_COUNT * LAMP_CELLS_PER_GRID)
    {
        list_lamps(thread.x);
    }
}

// Map `map` of `material`, whose second texture coordinates flag `uv1`
// asks for, at `uvs`, read at a coarse level; white without a map.
float3 coarse_map(MaterialRecord material, uint map, uint uv1, float4 uvs)
{
    return map == NO_TEXTURE
        ? float3(1.0)
        : textures[NonUniformResourceIndex(map)].SampleLevel(map_uv(material, uv1, uvs), PROBE_TEXTURE_LEVEL).rgb;
}

// The colour `material` reflects light with diffusely at texture
// coordinates `uvs`: its base colour where it is not metal, a metal
// reflecting nothing diffusely. Its metal factor multiplies the blue of its
// map, as `clusters.slang` reads it: most materials with a map have a
// factor of 1, and the map alone says that they are not metal.
float3 diffuse_colour_at(MaterialRecord material, float4 uvs)
{
    float3 colour = material.base_colour_opacity.rgb
        * coarse_map(material, material.base_colour_map, MATERIAL_BASE_COLOUR_UV1, uvs);
    float metal = material.factors.y
        * coarse_map(material, material.roughness_metal_map, MATERIAL_ROUGHNESS_METAL_UV1, uvs).b;
    return colour * (1.0 - saturate(metal));
}

// The light `material` emits at texture coordinates `uvs`, in nits, its map
// read at a coarse level.
float3 emitted_at(MaterialRecord material, float4 uvs)
{
    float3 emitted = material.emissive_normal_scale.rgb;
    return any(emitted > 0.0)
        ? emitted * coarse_map(material, material.emissive_map, MATERIAL_EMISSIVE_UV1, uvs)
        : emitted;
}

// What a ray sees of the surface it met: the colour that reflects light
// diffusely, and the light emitted, in nits.
struct SeenSurface
{
    float3 colour;
    float3 emitted;
};

// What a ray that met triangle `primitive` of `surface`, whose material is
// `material`, at `barycentrics` sees there, for the light that bounces: its
// maps at a coarse level, the mix of its layers by the colour painted on its
// vertices for a layered material.
SeenSurface seen_surface(uint2 surface, MaterialRecord material, uint primitive, float2 barycentrics)
{
    float4 uvs = traced_uvs(surface, primitive, barycentrics);
    SeenSurface seen;
    if ((material.flags & MATERIAL_LAYERED) != 0)
    {
        float3 weights = corner_weights(barycentrics);
        float4 painted = float4(0.0);
        for (uint corner = 0; corner < TRIANGLE_CORNERS; corner++)
        {
            painted += weights[corner] * unpack_colour(traced_corner(surface, primitive, corner).colour);
        }
        float second = saturate(painted.r);
        float third = saturate(painted.g);
        float3 shares = float3((1.0 - second) * (1.0 - third), second * (1.0 - third), third);
        seen.colour = float3(0.0);
        seen.emitted = float3(0.0);
        for (uint place = 0; place < LAYER_COUNT; place++)
        {
            MaterialRecord layer = materials[surface.x + 1 + place];
            seen.colour += shares[place] * diffuse_colour_at(layer, uvs);
            seen.emitted += shares[place] * emitted_at(layer, uvs);
        }
    }
    else
    {
        seen.colour = diffuse_colour_at(material, uvs);
        seen.emitted = emitted_at(material, uvs);
    }
    return seen;
}

// Light `emitted` by a surface, in nits, held to the brightest the probes
// take, its colour kept, as `probes::held_emission`.
float3 held_emission(float3 emitted)
{
    float most = max(emitted.r, max(emitted.g, emitted.b));
    return most > MAX_BOUNCED_EMISSION ? emitted * (MAX_BOUNCED_EMISSION / most) : emitted;
}

// The light of the sun or the moon a surface of unit `normal` at `origin`,
// relative to the anchor, receives, in lux: `illuminance` times the cosine,
// none where a shadow ray towards `to_light` meets something.
float3 received_light(float3 origin, float3 normal, float3 to_light, float3 illuminance)
{
    float n_dot_l = dot(normal, to_light);
    if (n_dot_l <= 0.0 || all(illuminance <= 0.0))
    {
        return float3(0.0);
    }
    return meets_something(origin, to_light, probe_uniforms.anchor.w) ? float3(0.0) : illuminance * n_dot_l;
}

// The light a surface of unit `normal` at `origin`, relative to the anchor,
// receives from the point and spot lights its cell lists, in lux, a shadow
// ray deciding for each whether it reaches it.
float3 lamp_light(float3 origin, float3 normal)
{
    if (probe_uniforms.lamp_count == 0)
    {
        return float3(0.0);
    }
    uint cell = lamp_cell(origin);
    if (cell == NO_LAMP_CELL)
    {
        return float3(0.0);
    }
    uint start = cell * LIGHT_CELL_WORDS;
    uint count = lamp_cells[start];
    float3 sum = float3(0.0);
    for (uint entry = 1; entry <= count; entry++)
    {
        LightRecord lamp = lamps[lamp_cells[start + entry]];
        float3 to_lamp;
        float3 illuminance;
        if (!light_reaches(lamp, origin, to_lamp, illuminance))
        {
            continue;
        }
        float n_dot_l = dot(normal, to_lamp);
        if (n_dot_l <= 0.0 || all(illuminance <= 0.0))
        {
            continue;
        }
        float distance = length(lamp.position_radius.xyz - origin);
        if (!meets_something(origin, to_lamp, shadow_reach(lamp, to_lamp, distance)))
        {
            sum += illuminance * n_dot_l;
        }
    }
    return sum;
}

// What a ray from `origin`, relative to the anchor, along unit `direction`
// brings: the light it carries back, then how far it went, below zero when
// it met the back of a surface, which brings none.
float4 traced_light(float3 origin, float3 direction)
{
    float reach = probe_uniforms.anchor.w;
    RayDesc ray;
    ray.Origin = origin;
    ray.Direction = direction;
    ray.TMin = 0.0;
    ray.TMax = reach;
    RayQuery<RAY_FLAG_NONE> query;
    query.TraceRayInline(scene, RAY_FLAG_NONE, EVERY_RAY, ray);
    while (query.Proceed())
    {
        if (query.CandidateType() == CANDIDATE_NON_OPAQUE_TRIANGLE
            && is_drawn_at(query.CandidateInstanceID(), query.CandidatePrimitiveIndex(),
                query.CandidateTriangleBarycentrics()))
        {
            query.CommitNonOpaqueTriangleHit();
        }
    }
    if (query.CommittedStatus() != COMMITTED_TRIANGLE_HIT)
    {
        float level = PROBE_SKY_ROUGHNESS * frame.environment.x;
        return float4(sky.SampleLevel(direction, level).rgb / frame.pre_exposure, reach);
    }
    uint2 surface = surfaces[query.CommittedInstanceID()];
    uint primitive = query.CommittedPrimitiveIndex();
    float2 barycentrics = query.CommittedTriangleBarycentrics();
    float distance = query.CommittedRayT();
    float3x4 world_from_local = query.CommittedObjectToWorld3x4();
    float3 positions[TRIANGLE_CORNERS];
    float3 vertex_normal = float3(0.0);
    float3 weights = corner_weights(barycentrics);
    for (uint corner = 0; corner < TRIANGLE_CORNERS; corner++)
    {
        VertexRecord vertex = traced_corner(surface, primitive, corner);
        positions[corner] = mul(world_from_local, float4(vertex.position_u.xyz, 1.0));
        vertex_normal += weights[corner] * vertex.normal_v.xyz;
    }
    vertex_normal = mul(world_from_local, float4(vertex_normal, 0.0));
    // The side a surface faces is the side its normals point to, whatever
    // the order of the corners of its triangles. A triangle too thin to
    // face a way takes the normal of its corners, and one without either
    // faces the ray.
    float3 across = cross(positions[1] - positions[0], positions[2] - positions[0]);
    float3 normal;
    if (dot(across, across) > MIN_TRIANGLE_CROSS)
    {
        normal = normalize(across);
        if (dot(normal, vertex_normal) < 0.0)
        {
            normal = -normal;
        }
    }
    else if (length(vertex_normal) > MIN_VERTEX_NORMAL)
    {
        normal = normalize(vertex_normal);
    }
    else
    {
        normal = -direction;
    }
    MaterialRecord material = materials[surface.x];
    if (dot(normal, direction) > 0.0)
    {
        if ((material.flags & MATERIAL_TWO_SIDED) == 0)
        {
            return float4(0.0, 0.0, 0.0, -distance);
        }
        normal = -normal;
    }
    float3 hit = origin + direction * distance;
    float3 lifted = hit + normal * (SHADOW_RAY_OFFSET + SHADOW_RAY_OFFSET_PER_METRE * distance);
    float3 direct = received_light(lifted, normal, frame.direction_to_sun.xyz, frame.sun_illuminance.rgb)
        + received_light(lifted, normal, frame.direction_to_moon.xyz, frame.moon_illuminance.rgb)
        + lamp_light(lifted, normal);
    float3 bounced = absolute_indirect_irradiance(hit + probe_uniforms.anchor.xyz, normal, -direction);
    SeenSurface seen = seen_surface(surface, material, primitive, barycentrics);
    float3 light = seen.colour * (direct / PI + bounced);
    if ((probe_uniforms.flags & PROBES_EMISSIVE) != 0)
    {
        light += held_emission(seen.emitted * glows[query.CommittedInstanceID()]);
    }
    return float4(light, distance);
}

[shader("compute")]
[numthreads(PROBE_GROUP_SIZE, 1, 1)]
void trace_main(uint3 thread : SV_DispatchThreadID)
{
    uint count = probe_uniforms.rays_per_probe;
    uint entry_index = thread.x / count;
    if (entry_index >= probe_uniforms.update_count)
    {
        return;
    }
    uint ray = thread.x % count;
    uint entry = updates[entry_index];
    uint grid = entry_grid(entry);
    uint slot = entry_slot(entry);
    uint place = record_place(grid, slot);
    ProbeRecord record = records_target[place];
    float3 position = probe_position(grid, record_cell(record), record);
    float3 direction = probe_ray_direction(ray, count, place, record.update_count);
    rays[thread.x] = traced_light(position - probe_uniforms.anchor.xyz, direction);
}

// The rays of the probe a group of the update pass updates, and their
// directions.
groupshared float4 group_rays[MAX_PROBE_RAYS];
groupshared float3 group_directions[MAX_PROBE_RAYS];

// What each brings to the maps of what the probe sees: the light of the
// surface it met, or none and 1 when it met the sky; and whether it brings
// light at all, 1 or 0, worked out once for all the texels.
groupshared float4 group_seen[MAX_PROBE_RAYS];
groupshared float group_brings_light[MAX_PROBE_RAYS];

// The texel of the inside of a map of `side` texels a texel of its tile,
// its border included and counted from -1, repeats, as
// `probes::mirrored_texel`: the border repeats the texels across the edge
// of the octahedron, so that filtering wraps around it.
int2 mirrored_texel(int2 texel, int side)
{
    bool outside_x = texel.x < 0 || texel.x >= side;
    bool outside_y = texel.y < 0 || texel.y >= side;
    if (outside_x && outside_y)
    {
        return int2(texel.x < 0 ? side - 1 : 0, texel.y < 0 ? side - 1 : 0);
    }
    if (outside_x)
    {
        return int2(clamp(texel.x, 0, side - 1), side - 1 - texel.y);
    }
    if (outside_y)
    {
        return int2(side - 1 - texel.x, clamp(texel.y, 0, side - 1));
    }
    return texel;
}

// The direction the centre of texel `texel` of the inside of a map of
// `side` texels stands for.
float3 texel_direction(int2 texel, int side)
{
    return octahedral_direction((float2(texel) + 0.5) / float(side) * 2.0 - 1.0);
}

// Whether a ray that went `distance` met nothing and brings the sky.
bool met_sky(float distance)
{
    return distance >= probe_uniforms.anchor.w;
}

// Whether a ray brings light to the probe: the back of a surface brings none
// and is left out rather than darkening the probe; so is a ray whose light
// could not be worked out, which would spoil every probe that reads it.
bool brings_light(float4 ray)
{
    return ray.w >= 0.0 && all(isfinite(ray.rgb));
}

// The share of an update that takes `share` in a probe that a texel whose
// `count` rays weigh `weight` takes, as `probes::texel_share`: more where
// more of them pass near its direction, the same on the whole.
float texel_share(float share, float weight, uint count)
{
    float usual = float(count) / (2.0 * (DISTANCE_SHARPNESS + 1.0));
    return 1.0 - pow(1.0 - share, weight / usual);
}

// `light` as the maps of the surfaces a probe sees hold it, each colour
// rounded up or down by chance, `chances` from 0 to 1, as
// `probes::kept_light`: rounded one way, a small share of a new light would
// be lost at each update and the map would never reach it.
float3 kept_light(float3 light, float3 chances)
{
    float most = max(light.r, max(light.g, light.b));
    float3 held = most > MAX_SEEN_LIGHT ? light * (MAX_SEEN_LIGHT / most) : light;
    float3 exponent = max(floor(log2(max(held, exp2(SEEN_LEAST_EXPONENT)))), SEEN_LEAST_EXPONENT);
    float3 step = exp2(exponent - SEEN_MANTISSA_BITS);
    return min(floor(held / step + chances) * step, MAX_SEEN_LIGHT);
}

// The same for the share of open sky, as `probes::kept_open_sky`.
float kept_open_sky(float open_sky, float chance)
{
    return saturate(floor(open_sky * OPEN_SKY_STEPS + chance) / OPEN_SKY_STEPS);
}

// The share of each update in what a probe holds, as
// `probes::update_share`: the mean of its updates so far while they are
// few, then at least the share that follows a change in the reaction time,
// or the share of the probes that settle.
float update_share(ProbeRecord record)
{
    float mean = 1.0 / float(record.update_count + 1);
    float least;
    if ((probe_uniforms.flags & PROBES_SETTLE) != 0)
    {
        least = probe_uniforms.biases.w;
    }
    else
    {
        float since = max(probe_uniforms.now - record.offset_time.w, 0.0);
        least = 1.0 - pow(REACTION_LEFT, since / probe_uniforms.biases.z);
    }
    return max(mean, least);
}

// How far a ray went, as the map of distances keeps it: a ray that met the
// back of a surface counts a share of it, and no ray counts farther than
// the reach of the probe.
float kept_distance(float distance, float reach)
{
    return min(distance < 0.0 ? -distance * BACKFACE_DISTANCE_SHARE : distance, reach);
}

// `record` once its probe is moved clear of what is near it and its state
// worked out from the fixed ones of its `count` rays, as `probes::relocated`, after RTXGI's
// relocation and classification: a probe whose rays meet mostly the backs
// of surfaces stands inside something and moves out through the nearest;
// one too near a surface moves away from it; one clear of everything by
// more than the way back moves back towards its point of the lattice, so
// that it does not swing between the two; and none moves farther from that
// point than a share of the distance between probes. A probe still inside
// something is off.
ProbeRecord relocated(ProbeRecord record, uint count, float spacing)
{
    uint backfaces = 0;
    float nearest_back = probe_uniforms.anchor.w;
    float3 nearest_back_direction = float3(0.0);
    float nearest_front = probe_uniforms.anchor.w;
    float3 nearest_front_direction = float3(0.0);
    float farthest_front = 0.0;
    float3 farthest_front_direction = float3(0.0);
    uint steady = fixed_ray_count(count);
    for (uint ray = 0; ray < steady; ray++)
    {
        float distance = group_rays[ray].w;
        float3 direction = group_directions[ray];
        if (distance < 0.0)
        {
            backfaces++;
            if (-distance < nearest_back)
            {
                nearest_back = -distance;
                nearest_back_direction = direction;
            }
        }
        else
        {
            if (distance < nearest_front)
            {
                nearest_front = distance;
                nearest_front_direction = direction;
            }
            if (distance > farthest_front)
            {
                farthest_front = distance;
                farthest_front_direction = direction;
            }
        }
    }
    float3 offset = record.offset_time.xyz;
    float3 moved = offset;
    float least_front = spacing * MIN_FRONTFACE_SHARE;
    bool is_inside = float(backfaces) > BACKFACE_SHARE * float(steady);
    if (is_inside)
    {
        moved = offset + nearest_back_direction * (nearest_back + least_front * 0.5);
    }
    else if (nearest_front < least_front)
    {
        if (dot(nearest_front_direction, farthest_front_direction) <= 0.0)
        {
            moved = offset + farthest_front_direction * min(farthest_front, least_front);
        }
    }
    else if (length(offset) > 0.0 && nearest_front > least_front + length(offset))
    {
        float back = min(nearest_front - least_front, length(offset));
        moved = offset - normalize(offset) * back;
    }
    if (length(moved) < MAX_OFFSET_SHARE * spacing)
    {
        offset = moved;
    }
    record.offset_time = float4(offset, probe_uniforms.now);
    record.state = is_inside ? PROBE_OFF : PROBE_ACTIVE;
    record.update_count += 1;
    return record;
}

[shader("compute")]
[numthreads(PROBE_UPDATE_GROUP_SIDE, PROBE_UPDATE_GROUP_SIDE, 1)]
void update_main(uint3 group : SV_GroupID, uint3 thread : SV_GroupThreadID, uint index : SV_GroupIndex)
{
    uint entry_index = group.x;
    uint entry = updates[entry_index];
    uint grid = entry_grid(entry);
    uint slot = entry_slot(entry);
    uint place = record_place(grid, slot);
    ProbeRecord record = records_target[place];
    uint count = probe_uniforms.rays_per_probe;
    for (uint ray = index; ray < count; ray += UPDATE_GROUP_THREADS)
    {
        group_rays[ray] = rays[entry_index * count + ray];
        group_directions[ray] = probe_ray_direction(ray, count, place, record.update_count);
        bool is_lit = brings_light(group_rays[ray]);
        bool is_sky = met_sky(group_rays[ray].w);
        group_seen[ray] = is_lit ? float4(is_sky ? float3(0.0) : group_rays[ray].rgb, is_sky ? 1.0 : 0.0) : float4(0.0);
        group_brings_light[ray] = is_lit ? 1.0 : 0.0;
    }
    GroupMemoryBarrierWithGroupSync();
    float share = update_share(record);
    float spacing = grid_spacing(grid);
    uint layer = tile_layer(grid, slot);

    // The map of distances: every thread of the group, one per texel of the
    // tile, its border included.
    int2 tile_texel = int2(thread.xy);
    int2 distance_texel = mirrored_texel(tile_texel - int(PROBE_BORDER), PROBE_DISTANCE_SIDE);
    float3 distance_direction = texel_direction(distance_texel, PROBE_DISTANCE_SIDE);
    float reach = spacing * CELL_DIAGONAL * DISTANCE_REACH;
    float2 moments = float2(0.0);
    float distance_weights = 0.0;
    float4 seen = float4(0.0);
    float seen_weights = 0.0;
    // The fixed rays only place the probe: the maps are made of the others,
    // which turn and so cover every direction over the updates.
    uint steady = fixed_ray_count(count);
    bool keeps_seen = (probe_uniforms.flags & PROBES_REFLECTIONS) != 0;
    for (uint ray = steady; ray < count; ray++)
    {
        float weight = pow(saturate(dot(distance_direction, group_directions[ray])), DISTANCE_SHARPNESS);
        float distance = kept_distance(group_rays[ray].w, reach);
        moments += weight * float2(distance, distance * distance);
        distance_weights += weight;
        if (keeps_seen)
        {
            seen += weight * group_seen[ray];
            seen_weights += weight * group_brings_light[ray];
        }
    }
    int3 distance_target_texel = int3(tile_origin(slot, PROBE_DISTANCE_SIDE) + tile_texel, layer);
    if (distance_weights > 0.0)
    {
        float2 mean = moments / distance_weights;
        float2 previous = distance_target[distance_target_texel];
        distance_target[distance_target_texel] = record.update_count == 0 ? mean : lerp(previous, mean, share);
    }

    // The maps of what the probe sees, for reflections, by the same weights:
    // the light of the surfaces, and apart from it the share of open sky,
    // which the surfaces that reflect it read sharper than a probe holds it.
    if (keeps_seen)
    {
        bool starts = record.update_count == 0;
        float taken = starts ? 1.0 : texel_share(share, seen_weights, count - steady);
        float weights = max(seen_weights, MIN_SEEN_WEIGHT);
        // The border takes the chances of the texel it repeats.
        uint chance = mixed_bits(place ^ mixed_bits(record.update_count
            ^ mixed_bits(uint(distance_texel.x + distance_texel.y * int(PROBE_DISTANCE_SIDE)))));
        uint second = mixed_bits(chance);
        uint third = mixed_bits(second);
        float3 light = lerp(seen_target[distance_target_texel], seen.rgb / weights, taken);
        float sky = lerp(open_sky_target[distance_target_texel], seen.a / weights, taken);
        seen_target[distance_target_texel] =
            kept_light(light, float3(unit_share(chance), unit_share(second), unit_share(third)));
        open_sky_target[distance_target_texel] = kept_open_sky(sky, unit_share(mixed_bits(third)));
    }

    // The map of light: the threads of the smaller tile.
    uint irradiance_tile = PROBE_IRRADIANCE_SIDE + 2 * PROBE_BORDER;
    if (all(thread.xy < irradiance_tile))
    {
        int2 irradiance_texel = mirrored_texel(tile_texel - int(PROBE_BORDER), PROBE_IRRADIANCE_SIDE);
        float3 irradiance_direction = texel_direction(irradiance_texel, PROBE_IRRADIANCE_SIDE);
        // The light, and the share of it that comes from the sky.
        float4 light = float4(0.0);
        float light_weights = 0.0;
        for (uint ray = steady; ray < count; ray++)
        {
            if (!brings_light(group_rays[ray]))
            {
                continue;
            }
            float weight = saturate(dot(irradiance_direction, group_directions[ray]));
            light += weight * float4(group_rays[ray].rgb, met_sky(group_rays[ray].w) ? 1.0 : 0.0);
            light_weights += weight;
        }
        int3 irradiance_target_texel = int3(tile_origin(slot, PROBE_IRRADIANCE_SIDE) + tile_texel, layer);
        if (light_weights > 0.0)
        {
            float4 previous = irradiance_target[irradiance_target_texel];
            float4 mean = light / light_weights;
            bool starts = record.update_count == 0 || !all(isfinite(previous));
            irradiance_target[irradiance_target_texel] = starts ? mean : lerp(previous, mean, share);
        }
    }

    if (index == 0)
    {
        records_target[place] = relocated(record, count, spacing);
    }
}

[shader("compute")]
[numthreads(MAX_PROBE_SAMPLES, 1, 1)]
void sample_main(uint3 thread : SV_DispatchThreadID)
{
    uint sample = thread.x;
    if (sample >= probe_uniforms.sample_count)
    {
        return;
    }
    float3 position = probe_uniforms.sample_positions[sample].xyz;
    float3 normal = probe_uniforms.sample_normals[sample].xyz;
    float left;
    ProbeSum probes = probe_light(position, normal, normal, no_reflection(), left);
    float3 sky_light = sky_irradiance(normal) / frame.pre_exposure;
    samples[sample] = float4(probes.light + sky_light * left, 1.0 - left);
}
