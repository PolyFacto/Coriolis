// Draws the scene: textured meshes cut into clusters of triangles, lit by one
// sun and a constant ambient light.
//
// One task shader judges a run of clusters of one level of detail of one
// instance. It works out the level the instance shows, and draws nothing
// when the run is of another. Otherwise the instance, then each cluster, is
// left out when it is out of view or hidden behind something else, and a
// cluster also when it faces away. One mesh shader draws each cluster that
// is left. The rules are those of `detail.rs`, `culling.rs` and
// `occlusion.rs`, where they are tested.
//
// Every run of an instance works out its level from the same values, so all
// find the same one. The level an instance showed is kept in two words: a
// frame reads one and its late pass writes the other, which the next frame
// reads, so that no run reads what another run of the same frame wrote.
//
// A frame draws in two passes. The early pass draws the clusters remembered
// as visible in the previous frame. A pyramid of depths is built from the
// depth buffer it leaves. The late pass judges everything against that
// pyramid, draws what is visible and was not drawn yet, and remembers what
// is visible for the next frame. Nothing visible is ever left out: what
// comes into sight is drawn by the late pass of the same frame.
//
// Matrices are stored column-major and multiply column vectors, as in the
// engine's math library. Positions are made relative to the camera before
// anything else, so that precision holds far from the origin of the world.
// Lighting is computed in world space.

#include "shader_interface.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(COUNTERS_BINDING, FRAME_SET)]] RWStructuredBuffer<uint> counters;
[[vk::binding(PYRAMID_BINDING, FRAME_SET)]] Texture2D<float> pyramid;

[[vk::binding(VERTICES_BINDING, GEOMETRY_SET)]] StructuredBuffer<VertexRecord> vertices;
[[vk::binding(CLUSTER_VERTICES_BINDING, GEOMETRY_SET)]] StructuredBuffer<uint> cluster_vertices;
[[vk::binding(CLUSTER_TRIANGLES_BINDING, GEOMETRY_SET)]] StructuredBuffer<uint> cluster_triangles;
[[vk::binding(CLUSTERS_BINDING, GEOMETRY_SET)]] StructuredBuffer<ClusterRecord> clusters;
[[vk::binding(TEXTURES_BINDING, GEOMETRY_SET)]] Sampler2D textures[];

[[vk::binding(INSTANCES_BINDING, BATCH_SET)]] StructuredBuffer<InstanceRecord> instances;
[[vk::binding(RUNS_BINDING, BATCH_SET)]] StructuredBuffer<RunRecord> runs;
[[vk::binding(VISIBILITY_BINDING, BATCH_SET)]] RWStructuredBuffer<uint> visibility;
[[vk::binding(LEVELS_BINDING, BATCH_SET)]] RWStructuredBuffer<uint> levels;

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
    // Level of detail of the run.
    uint level;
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

// Takes a position from the mesh's own space to the axes of the world,
// relative to the viewpoint culling judges from.
float3 to_viewpoint_relative(InstanceRecord instance, float3 local)
{
    float3 origin = instance.translation_scale.xyz - frame.culling_position.xyz;
    return origin + to_world_axes(instance, local);
}

// What takes a normalised screen coordinate, from -1 to 1, to a share of
// the screen, from 0 to 1: a scale, then an offset.
static const float2 NDC_TO_SHARE = float2(0.5, 0.5);

// The farthest depth one texel of a level of the pyramid holds.
float farthest_depth(uint2 texel, uint level)
{
    return pyramid.Load(int3(texel, level));
}

// Whether a ball, placed relative to the viewpoint, is hidden behind what
// the depth buffer the pyramid was built from holds: its nearest point is
// farther than the farthest depth of the texels it may cover.
bool sphere_is_hidden(float3 center, float radius)
{
    float ahead = dot(frame.view_forward.xyz, center);
    float near = frame.view_forward.w;
    // A ball that reaches the near plane may cover anything.
    if (ahead - radius <= near)
    {
        return false;
    }
    // Seen from above, the ball is a disc and the viewpoint a point: the two
    // lines from the viewpoint that touch the disc bound it sideways. The
    // same holds seen from the side.
    float2 along = float2(dot(frame.screen_right.xyz, center), dot(frame.screen_down.xyz, center));
    float2 scale = float2(frame.screen_right.w, frame.screen_down.w);
    float reach = ahead * ahead - radius * radius;
    float2 root = radius * sqrt(along * along + reach);
    float2 size = float2(frame.depth_width, frame.depth_height);
    float2 last_pixel = size - 1.0;
    float2 low = (along * ahead - root) / reach * scale * NDC_TO_SHARE.x + NDC_TO_SHARE.y;
    float2 high = (along * ahead + root) / reach * scale * NDC_TO_SHARE.x + NDC_TO_SHARE.y;
    uint2 first = uint2(clamp(floor(low * size) - float(RECTANGLE_MARGIN), 0.0, last_pixel));
    uint2 last = uint2(clamp(floor(high * size) + float(RECTANGLE_MARGIN), 0.0, last_pixel));

    // The finest level whose texels are at least as wide as the rectangle:
    // the rectangle then lies within two texels by two.
    uint extent = max(last.x - first.x, last.y - first.y);
    uint halvings = extent <= 1 ? 0 : firstbithigh(extent - 1) + 1;
    uint level = min(max(halvings, PYRAMID_BASE_SHIFT) - PYRAMID_BASE_SHIFT, frame.pyramid_level_count - 1);
    uint shift = level + PYRAMID_BASE_SHIFT;
    // Pixels beyond the last texel belong to it: an odd side leaves some.
    uint2 last_texel = max(uint2(frame.depth_width, frame.depth_height) >> shift, 1) - 1;
    uint2 from = min(first >> shift, last_texel);
    uint2 to = min(last >> shift, last_texel);
    float farthest = min(
        min(farthest_depth(from, level), farthest_depth(uint2(to.x, from.y), level)),
        min(farthest_depth(uint2(from.x, to.y), level), farthest_depth(to, level)));
    return near / (ahead - radius) < farthest;
}

// Whether a ball, placed relative to the viewpoint, is wholly outside what
// the viewpoint sees.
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

// Number of values in a vector of four.
static const uint VECTOR_LANES = 4;

// Number of words that keep the level of detail an instance showed.
static const uint LEVEL_WORDS = 2;

// The error of one level of detail of an instance.
float level_error(InstanceRecord instance, uint level)
{
    return instance.level_errors[level / VECTOR_LANES][level % VECTOR_LANES];
}

// The level of detail of its model an instance shows in this frame: the
// lightest whose error, seen from the nearest point of the ball of the
// model, makes no more than the threshold on screen. A level lighter than
// the one it showed must fit by a margin. While the culling is frozen, an
// instance keeps the level it showed.
uint chosen_level(InstanceRecord instance, uint place)
{
    if (instance.level_count <= 1)
    {
        return 0;
    }
    uint previous = levels[place * LEVEL_WORDS + frame.level_parity];
    bool is_known = previous != LEVEL_UNKNOWN;
    if (frame.chooses_levels == 0 && is_known)
    {
        return min(previous, instance.level_count - 1);
    }
    float3 center = to_viewpoint_relative(instance, instance.level_bounds.xyz);
    float reach = instance.level_bounds.w * instance.translation_scale.w;
    float distance = max(length(center) - reach, frame.view_forward.w);
    uint chosen = 0;
    for (uint level = 1; level < instance.level_count; level++)
    {
        float margin = is_known && level > previous ? frame.level_choice.y : 1.0;
        if (level_error(instance, level) * frame.level_choice.x * margin > distance)
        {
            break;
        }
        chosen = level;
    }
    return chosen;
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
    uint run_place = draw.first_run + group.x;
    RunRecord run = runs[run_place];
    InstanceRecord instance = instances[run.instance];
    float scale = instance.translation_scale.w;
    bool is_early = (draw.flags & DRAW_IS_EARLY) != 0;
    bool remembers = (draw.flags & DRAW_REMEMBERS) != 0;
    // One bit per cluster of the run: set when it was visible last frame.
    uint remembered = remembers ? visibility[run_place] : 0;

    // The level the instance shows, and that of the mesh, which may have
    // fewer levels than its model.
    uint run_level = run.flags >> RUN_LEVEL_SHIFT;
    uint chosen = chosen_level(instance, run.instance);
    bool is_shown = run_level == min(chosen, instance.mesh_level_count - 1);
    // The late pass keeps the level for the next frame, once per instance:
    // from the first run of its full level.
    bool starts_instance = (run.flags & RUN_STARTS_INSTANCE) != 0;
    if (!is_early && remembers && instance.level_count > 1 && run_level == 0 && starts_instance)
    {
        levels[run.instance * LEVEL_WORDS + 1 - frame.level_parity] = chosen;
    }

    RunPayload payload;
    payload.instance = run.instance;
    payload.level = run_level;
    // Number of clusters this pass hands to the mesh shaders.
    uint handed = 0;
    // The bits of the clusters found visible by this pass.
    uint visible = 0;
    uint drawn = 0;
    uint out_of_view = 0;
    uint facing_away = 0;
    uint hidden = 0;
    uint triangles = 0;
    uint objects_left = 0;

    float3 instance_center = to_viewpoint_relative(instance, instance.bounds.xyz);
    float instance_radius = instance.bounds.w * scale;
    if (!is_shown)
    {
        // A level the instance does not show draws nothing and counts for
        // nothing; what it remembered is forgotten, since it may come back
        // when what it saw has changed.
    }
    else if (sphere_is_out_of_view(instance_center, instance_radius))
    {
        out_of_view = run.cluster_count;
    }
    else
    {
        // The early pass judges nothing on what hides it: the pyramid is
        // built from what it draws.
        bool instance_is_hidden = !is_early && sphere_is_hidden(instance_center, instance_radius);
        if (!instance_is_hidden)
        {
            objects_left = starts_instance ? 1 : 0;
        }
        bool judges_facing = (instance.flags & INSTANCE_IS_STRETCHED) == 0;
        for (uint place = 0; place < run.cluster_count; place++)
        {
            uint bit = 1u << place;
            bool was_remembered = (remembered & bit) != 0;
            // The early pass only draws what is remembered, and of a hidden
            // instance only what the early pass drew counts as drawn.
            if ((is_early || instance_is_hidden) && !was_remembered)
            {
                hidden++;
                continue;
            }
            uint cluster_place = run.first_cluster + place;
            ClusterRecord cluster = clusters[cluster_place];
            float3 center = to_viewpoint_relative(instance, cluster.bounds.xyz);
            float radius = cluster.bounds.w * scale;
            if (sphere_is_out_of_view(center, radius))
            {
                out_of_view++;
                continue;
            }
            float3 apex = to_viewpoint_relative(instance, cluster.cone_apex_cutoff.xyz);
            float3 axis = normalize(to_world_axes(instance, cluster.cone_axis.xyz));
            if (judges_facing && cone_faces_away(apex, axis, cluster.cone_apex_cutoff.w))
            {
                facing_away++;
                continue;
            }
            // A remembered cluster that reaches this point was drawn by the
            // early pass, which applied the same two rules.
            bool is_visible = is_early || (!instance_is_hidden && !sphere_is_hidden(center, radius));
            if (is_visible)
            {
                visible |= bit;
            }
            if (is_early || (is_visible && !was_remembered))
            {
                payload.clusters[handed] = cluster_place;
                handed++;
            }
            if (is_visible || was_remembered)
            {
                drawn++;
                triangles += cluster.triangle_count;
            }
            else
            {
                hidden++;
            }
        }
    }

    // The late pass speaks for the whole frame: it remembers and it counts.
    if (!is_early)
    {
        if (remembers)
        {
            visibility[run_place] = visible;
        }
        if (frame.counts_culling != 0)
        {
            InterlockedAdd(counters[COUNTER_OBJECTS_LEFT], objects_left);
            InterlockedAdd(counters[COUNTER_OBJECTS_AT_LEVEL + run_level], objects_left);
            InterlockedAdd(counters[COUNTER_CLUSTERS_OUT_OF_VIEW], out_of_view);
            InterlockedAdd(counters[COUNTER_CLUSTERS_FACING_AWAY], facing_away);
            InterlockedAdd(counters[COUNTER_CLUSTERS_HIDDEN], hidden);
            InterlockedAdd(counters[COUNTER_CLUSTERS_DRAWN], drawn);
            InterlockedAdd(counters[COUNTER_TRIANGLES_DRAWN], triangles);
        }
    }
    DispatchMesh(handed, 1, 1, payload);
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
    // Level of detail the cluster belongs to.
    nointerpolation uint level : LEVEL;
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
        output.level = payload.level;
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

// The colour of each level of detail in the view of the levels, as Unreal's
// LOD Coloration shows them: white, red, green, blue, yellow, magenta, cyan
// and orange.
static const float3 LEVEL_COLORS[MAX_DETAIL_LEVELS] = {
    float3(1.0, 1.0, 1.0),
    float3(1.0, 0.0, 0.0),
    float3(0.0, 1.0, 0.0),
    float3(0.0, 0.0, 1.0),
    float3(1.0, 1.0, 0.0),
    float3(1.0, 0.0, 1.0),
    float3(0.0, 1.0, 1.0),
    float3(1.0, 0.5, 0.0),
};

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
    else if (frame.view_mode == VIEW_LODS)
    {
        albedo = float4(LEVEL_COLORS[min(input.level, MAX_DETAIL_LEVELS - 1)], 1.0);
    }
    else
    {
        albedo = textures[NonUniformResourceIndex(instance.texture)].Sample(input.uv) * instance.tint;
    }
    return float4(albedo.rgb * light, albedo.a);
}
