// Draws the scene: textured meshes cut into clusters of triangles, lit by one
// sun and a constant ambient light.
//
// One task shader judges a run of clusters of one instance: the instance,
// then each cluster, is left out when it is out of view, and a cluster also
// when it faces away. One mesh shader draws each cluster that is left. The
// rules are those of `culling.rs`, where they are tested.
//
// Matrices are stored column-major and multiply column vectors, as in the
// engine's math library. Positions are made relative to the camera before
// anything else, so that precision holds far from the origin of the world.
// Lighting is computed in world space.

#include "shader_interface.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(COUNTERS_BINDING, FRAME_SET)]] RWStructuredBuffer<uint> counters;

[[vk::binding(VERTICES_BINDING, GEOMETRY_SET)]] StructuredBuffer<VertexRecord> vertices;
[[vk::binding(CLUSTER_VERTICES_BINDING, GEOMETRY_SET)]] StructuredBuffer<uint> cluster_vertices;
[[vk::binding(CLUSTER_TRIANGLES_BINDING, GEOMETRY_SET)]] StructuredBuffer<uint> cluster_triangles;
[[vk::binding(CLUSTERS_BINDING, GEOMETRY_SET)]] StructuredBuffer<ClusterRecord> clusters;
[[vk::binding(TEXTURES_BINDING, GEOMETRY_SET)]] Sampler2D textures[];

[[vk::binding(INSTANCES_BINDING, BATCH_SET)]] StructuredBuffer<InstanceRecord> instances;
[[vk::binding(RUNS_BINDING, BATCH_SET)]] StructuredBuffer<RunRecord> runs;

[[vk::push_constant]] ConstantBuffer<DrawConstants> draw;

// Number of bits a corner of a triangle takes in the word that packs three.
static const uint CORNER_BITS = 8;

// The bits of one corner in that word.
static const uint CORNER_MASK = 0xff;

// What a task shader hands to the mesh shaders it starts.
struct RunPayload
{
    // Place of the instance in its batch.
    uint instance;
    // Places of the clusters to draw among the clusters.
    uint clusters[CLUSTERS_PER_RUN];
};

// Takes a direction, or a position relative to the instance's origin, from
// the mesh's own space to the axes of the world.
float3 to_world_axes(InstanceRecord instance, float3 local)
{
    return instance.world_x_axis.xyz * local.x
        + instance.world_y_axis.xyz * local.y
        + instance.world_z_axis.xyz * local.z;
}

// Takes a position from the mesh's own space to the axes of the world,
// relative to the camera.
float3 to_camera_relative(InstanceRecord instance, float3 local)
{
    float3 origin = instance.translation_scale.xyz - frame.camera_position.xyz;
    return origin + to_world_axes(instance, local);
}

// Whether a ball, placed relative to the camera, is wholly outside what the
// camera sees.
bool sphere_is_out_of_view(float3 center, float radius)
{
    for (uint plane = 0; plane < FRUSTUM_PLANE_COUNT; plane++)
    {
        float4 inside = frame.frustum_planes[plane];
        if (dot(inside.xyz, center) + inside.w < -radius)
        {
            return true;
        }
    }
    return false;
}

// Whether every triangle of a cluster is seen from behind by the camera,
// from the cone of the cluster placed relative to the camera.
bool cone_faces_away(float3 apex, float3 axis, float cutoff)
{
    return dot(apex, axis) >= cutoff * length(apex);
}

[shader("amplification")]
[numthreads(1, 1, 1)]
void task_main(uint3 group : SV_GroupID)
{
    RunRecord run = runs[draw.first_run + group.x];
    InstanceRecord instance = instances[run.instance];
    float scale = instance.translation_scale.w;

    RunPayload payload;
    payload.instance = run.instance;
    uint drawn = 0;
    uint out_of_view = 0;
    uint facing_away = 0;
    uint triangles = 0;
    uint objects_left = 0;

    float3 instance_center = to_camera_relative(instance, instance.bounds.xyz);
    if (sphere_is_out_of_view(instance_center, instance.bounds.w * scale))
    {
        out_of_view = run.cluster_count;
    }
    else
    {
        objects_left = run.flags & RUN_STARTS_INSTANCE;
        bool judges_facing = (instance.flags & INSTANCE_IS_STRETCHED) == 0;
        for (uint place = 0; place < run.cluster_count; place++)
        {
            uint cluster_place = run.first_cluster + place;
            ClusterRecord cluster = clusters[cluster_place];
            float3 center = to_camera_relative(instance, cluster.bounds.xyz);
            if (sphere_is_out_of_view(center, cluster.bounds.w * scale))
            {
                out_of_view++;
                continue;
            }
            float3 apex = to_camera_relative(instance, cluster.cone_apex_cutoff.xyz);
            float3 axis = normalize(to_world_axes(instance, cluster.cone_axis.xyz));
            if (judges_facing && cone_faces_away(apex, axis, cluster.cone_apex_cutoff.w))
            {
                facing_away++;
                continue;
            }
            payload.clusters[drawn] = cluster_place;
            drawn++;
            triangles += cluster.triangle_count;
        }
    }

    if (frame.counts_culling != 0)
    {
        InterlockedAdd(counters[COUNTER_OBJECTS_LEFT], objects_left);
        InterlockedAdd(counters[COUNTER_CLUSTERS_OUT_OF_VIEW], out_of_view);
        InterlockedAdd(counters[COUNTER_CLUSTERS_FACING_AWAY], facing_away);
        InterlockedAdd(counters[COUNTER_CLUSTERS_DRAWN], drawn);
        InterlockedAdd(counters[COUNTER_TRIANGLES_DRAWN], triangles);
    }
    DispatchMesh(drawn, 1, 1, payload);
}

struct VertexOutput
{
    float4 clip_position : SV_Position;
    float3 world_normal : NORMAL;
    float2 uv : TEXCOORD;
    // Place of the instance in its batch.
    nointerpolation uint instance : INSTANCE;
    // Place of the cluster among the clusters.
    nointerpolation uint cluster : CLUSTER;
};

// Each thread writes one vertex, then the triangles whose rank is its own
// plus a multiple of the number of threads.
[shader("mesh")]
[numthreads(MAX_CLUSTER_VERTICES, 1, 1)]
[outputtopology("triangle")]
void mesh_main(
    uint thread : SV_GroupIndex,
    uint3 group : SV_GroupID,
    in payload RunPayload payload,
    OutputVertices<VertexOutput, MAX_CLUSTER_VERTICES> out_vertices,
    OutputIndices<uint3, MAX_CLUSTER_TRIANGLES> out_triangles)
{
    uint cluster_place = payload.clusters[group.x];
    ClusterRecord cluster = clusters[cluster_place];
    SetMeshOutputCounts(cluster.vertex_count, cluster.triangle_count);

    if (thread < cluster.vertex_count)
    {
        InstanceRecord instance = instances[payload.instance];
        VertexRecord vertex = vertices[cluster_vertices[cluster.first_vertex + thread]];
        VertexOutput output;
        float3 position = to_camera_relative(instance, vertex.position_u.xyz);
        output.clip_position = mul(frame.clip_from_camera_relative, float4(position, 1.0));
        output.world_normal = to_world_axes(instance, vertex.normal_v.xyz);
        output.uv = float2(vertex.position_u.w, vertex.normal_v.w);
        output.instance = payload.instance;
        output.cluster = cluster_place;
        out_vertices[thread] = output;
    }
    for (uint triangle = thread; triangle < cluster.triangle_count; triangle += MAX_CLUSTER_VERTICES)
    {
        uint corners = cluster_triangles[cluster.first_triangle + triangle];
        out_triangles[triangle] = uint3(
            corners & CORNER_MASK,
            (corners >> CORNER_BITS) & CORNER_MASK,
            (corners >> (2 * CORNER_BITS)) & CORNER_MASK);
    }
}

// Multiplier and shifts of the scrambling that turns a place into a colour.
static const uint SCRAMBLE_MULTIPLIER = 0x9e3779b1;
static const uint SCRAMBLE_SHIFT = 15;

// Darkest value of each channel of such a colour: none is too dark to show
// the light on it.
static const float DARKEST_CHANNEL = 0.25;

// A colour that depends on nothing but `place`, different enough between
// neighbouring places to tell them apart.
float3 color_of(uint place)
{
    uint bits = (place + 1) * SCRAMBLE_MULTIPLIER;
    bits ^= bits >> SCRAMBLE_SHIFT;
    bits *= SCRAMBLE_MULTIPLIER;
    bits ^= bits >> SCRAMBLE_SHIFT;
    float3 channels = float3(
        bits & CORNER_MASK,
        (bits >> CORNER_BITS) & CORNER_MASK,
        (bits >> (2 * CORNER_BITS)) & CORNER_MASK) / float(CORNER_MASK);
    return DARKEST_CHANNEL + (1.0 - DARKEST_CHANNEL) * channels;
}

[shader("fragment")]
float4 fragment_main(VertexOutput input) : SV_Target
{
    InstanceRecord instance = instances[input.instance];
    float3 normal = normalize(input.world_normal);
    float sun_amount = max(dot(normal, frame.direction_to_sun.xyz), 0.0);
    float3 light = frame.ambient_radiance.rgb + frame.sun_radiance.rgb * sun_amount;

    float4 albedo;
    if (frame.view_mode == VIEW_CLUSTERS)
    {
        albedo = float4(color_of(input.cluster), 1.0);
    }
    else if (frame.view_mode == VIEW_OBJECTS)
    {
        albedo = float4(color_of(draw.color_offset + input.instance), 1.0);
    }
    else
    {
        albedo = textures[NonUniformResourceIndex(instance.texture)].Sample(input.uv) * instance.tint;
    }
    return float4(albedo.rgb * light, albedo.a);
}
