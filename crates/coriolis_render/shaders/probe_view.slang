// The view of the probes of indirect light, as Unreal's visualisation of a
// Volumetric Lightmap: each probe that gives light drawn as a small sphere
// lit by what it receives from each direction, as a white surface would
// show it; its rim in the colour of its grid, red, green, blue then yellow
// from the finest; a probe turned off, inside something, in magenta. Each
// place shows the probes of the finest grid that holds it. Drawn over the
// lit scene, tested against its depth.

#include "shader_interface.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(SKY_IRRADIANCE_BINDING, FRAME_SET)]] StructuredBuffer<float4> sky_harmonics;
[[vk::binding(PROBE_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<ProbeUniforms> probe_uniforms;
[[vk::binding(PROBE_IRRADIANCE_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_irradiance;
[[vk::binding(PROBE_DISTANCE_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_distance;
[[vk::binding(PROBE_RECORDS_BINDING, FRAME_SET)]] StructuredBuffer<ProbeRecord> probe_records;
[[vk::binding(PROBE_SEEN_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_seen;
[[vk::binding(PROBE_OPEN_SKY_BINDING, FRAME_SET)]] Sampler2DArray<float4> probe_open_sky;

#include "indirect_light.slang"

// The corners of the two triangles of the square each probe is drawn on.
static const uint SQUARE_CORNERS = 6;
static const float2 SQUARE[SQUARE_CORNERS] = {
    float2(-1.0, -1.0), float2(1.0, -1.0), float2(1.0, 1.0),
    float2(-1.0, -1.0), float2(1.0, 1.0), float2(-1.0, 1.0)
};

// The radius of the sphere of a probe, as a share of the distance between
// the probes of its grid.
static const float SPHERE_SHARE = 0.08;

// A point outside what the camera sees, where the corners of a probe that
// is not drawn go.
static const float4 NOWHERE = float4(2.0, 2.0, 2.0, 1.0);

// Above this share of the way up, the axis a square is turned about is
// taken across instead of up, as the camera looks almost straight up or
// down at it.
static const float MOSTLY_UP = 0.99;

// The cosine between the normal of a sphere and the way to the camera below
// which its rim shows.
static const float RIM_COSINE = 0.35;

// The colour of the rim of the probes of each grid, and of a probe turned
// off, as light in the scene colour.
static const float3 GRID_COLOURS[MAX_PROBE_GRIDS] = {
    float3(1.0, 0.0, 0.0), float3(0.0, 1.0, 0.0), float3(0.0, 0.0, 1.0), float3(1.0, 1.0, 0.0)
};
static const float3 OFF_COLOUR = float3(1.0, 0.0, 1.0);

// What the fragments of the square of a probe read: where the point of the
// square is, relative to the camera, and the centre and radius of the
// sphere, with the place of the probe.
struct ProbeFragment
{
    float4 position : SV_Position;
    [[vk::location(0)]] float3 relative : TEXCOORD0;
    [[vk::location(1)]] nointerpolation float4 sphere : TEXCOORD1;
    [[vk::location(2)]] nointerpolation uint place : TEXCOORD2;
};

// What a probe gives the scene colour: its light, and nothing kept of what
// was there.
struct ProbeOutput
{
    [[vk::location(0)]] [[vk::index(0)]] float4 light : SV_Target0;
    [[vk::location(0)]] [[vk::index(1)]] float4 filter : SV_Target1;
};

[shader("vertex")]
ProbeFragment probe_vertex_main(uint vertex : SV_VertexID)
{
    ProbeFragment output;
    output.position = NOWHERE;
    output.relative = float3(0.0);
    output.sphere = float4(0.0);
    uint place = vertex / SQUARE_CORNERS;
    output.place = place;
    uint grid = place / probes_per_grid();
    if (grid >= probe_uniforms.grid_count)
    {
        return output;
    }
    ProbeRecord record = probe_records[place];
    if (record.state == PROBE_WAITING)
    {
        return output;
    }
    float3 world = probe_position(grid, cell_of_slot(grid, place % probes_per_grid()), record);
    if (grid > 0 && grid_margin(grid - 1, world) >= 0.0)
    {
        return output;
    }
    float radius = grid_spacing(grid) * SPHERE_SHARE;
    float3 centre = world - frame.camera_position.xyz;
    float distance = length(centre);
    if (distance <= radius)
    {
        return output;
    }
    float3 forward = centre / distance;
    float3 axis = abs(forward.z) < MOSTLY_UP ? float3(0.0, 0.0, 1.0) : float3(1.0, 0.0, 0.0);
    float3 right = normalize(cross(forward, axis));
    float3 up = cross(right, forward);
    // The square at the centre of the sphere that just covers its outline.
    float half_side = radius * distance / sqrt(distance * distance - radius * radius);
    float2 corner = SQUARE[vertex % SQUARE_CORNERS];
    float3 point = centre + (corner.x * right + corner.y * up) * half_side;
    output.position = mul(frame.clip_from_camera_relative, float4(point, 1.0));
    output.relative = point;
    output.sphere = float4(centre, radius);
    return output;
}

[shader("fragment")]
ProbeOutput probe_fragment_main(ProbeFragment input)
{
    float3 direction = normalize(input.relative);
    float3 centre = input.sphere.xyz;
    float radius = input.sphere.w;
    float along = dot(direction, centre);
    float across = along * along - (dot(centre, centre) - radius * radius);
    if (across < 0.0)
    {
        discard;
    }
    float3 normal = (direction * (along - sqrt(across)) - centre) / radius;
    uint grid = input.place / probes_per_grid();
    uint slot = input.place % probes_per_grid();
    ProbeRecord record = probe_records[input.place];
    float3 light;
    if (record.state == PROBE_OFF)
    {
        light = OFF_COLOUR;
    }
    else if (dot(normal, -direction) < RIM_COSINE)
    {
        light = GRID_COLOURS[grid];
    }
    else
    {
        light = probe_irradiance.SampleLevel(atlas_point(grid, slot, normal, PROBE_IRRADIANCE_SIDE), 0.0).rgb
            * frame.pre_exposure;
    }
    ProbeOutput output;
    output.light = float4(light, 0.0);
    output.filter = float4(0.0, 0.0, 0.0, 1.0);
    return output;
}
