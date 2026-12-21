// Draws the shadows of the sun and the moon: the depth, seen from the
// light, of what casts into each cascade drawn in a frame, as
// `shadow.slang` reads it.
//
// For each batch, the selection pass judges every opaque run once: whether
// the instance shows its level, whether it is left out for looking small,
// and for each cascade drawn whether it may cast into it. It lists the run
// for that cascade, in one of two ways: depth alone, for what is neither
// cut out nor fading, through the fragment shader otherwise. The lists
// count themselves into the indirect draw calls that draw them. Then each
// draw call into a cascade starts one task shader per run of its list,
// which keeps the clusters of the run that may cast into the cascade and
// hands them to the mesh shader of its way.
//
// What may cast into a cascade lies in its box seen from the light, and for
// a fine cascade its shadow may fall into the slice of the view the cascade
// holds shadows for. A caster smaller than a texel of a cascade is left out
// of it when it may be left out at all for looking small: never what may
// hide a character. The far cascade is drawn into a map not yet read, over
// several frames, a share of its instances each frame. The rules are those
// of `cascades.rs` and `vanishing.rs`, where they are tested.
//
// No triangle is left out for facing away: every surface casts from both
// sides, so that a wall seen from the light through its back still does.
// What a cut-out material leaves out casts nothing, and an instance that
// fades between two levels casts through the complementary patterns of
// both, as the geometry passes draw it. Glass is never drawn here: the sun
// passes through it. Each instance is drawn at the level of detail the
// camera's passes of the frame chose for it.
//
// The same passes draw the shadow maps of point and spot lights, one view
// at a time: a spot's map, or a face of a point light's cube. The CPU
// lists for each view the runs of every level of each instance that may
// cast into it, as `light_shadow_maps.rs` says; its task shader keeps the
// runs of the level the camera's passes chose, and the clusters that may
// cast into the view, and its mesh shader places them in the view.

#include "clusters.slang"

[[vk::binding(SHADOW_LISTS_BINDING, SHADOW_LIST_SET)]] RWStructuredBuffer<uint> shadow_lists;
[[vk::binding(SHADOW_COUNTS_BINDING, SHADOW_LIST_SET)]] RWStructuredBuffer<uint> shadow_counts;
[[vk::binding(SHADOW_ARGS_BINDING, SHADOW_LIST_SET)]] RWStructuredBuffer<uint> shadow_args;

[[vk::binding(LIGHT_VIEWS_BINDING, FRAME_SET)]] StructuredBuffer<LightViewRecord> light_views;

[[vk::push_constant]] ConstantBuffer<ShadowSelectConstants> select;

// Number of words of an indirect draw call: the groups along x, y and z.
static const uint INDIRECT_WORDS = 3;

// Whether a ball, placed relative to the camera, lies wholly outside
// cascade `cascade`: beyond a side of its square, or beyond either end of
// its depth.
bool ball_is_out_of_cascade(uint cascade, float3 center, float radius)
{
    float3 clip = cascade_clip(cascade, center);
    uint row = cascade * 3;
    float3 reach = radius * float3(
        length(shadows.cascade_rows[row].xyz),
        length(shadows.cascade_rows[row + 1].xyz),
        length(shadows.cascade_rows[row + 2].xyz));
    return any(abs(clip.xy) - reach.xy > 1.0) || clip.z + reach.z < 0.0 || clip.z - reach.z > 1.0;
}

// Whether a ball, placed relative to the camera, may cast a shadow into
// cascade `cascade`: it is not out of its box and, for a fine cascade, not
// wholly outside a plane of its slice with its shadow going farther out,
// as `cascades::may_cast_into`.
bool may_cast_into(uint cascade, float3 center, float radius)
{
    if (ball_is_out_of_cascade(cascade, center, radius))
    {
        return false;
    }
    if (cascade >= FINE_CASCADE_COUNT)
    {
        return true;
    }
    for (uint plane = 0; plane < SLICE_PLANE_COUNT; plane++)
    {
        float4 inside = shadows.slice_planes[cascade * SLICE_PLANE_COUNT + plane];
        if (dot(inside.xyz, center) + inside.w < -radius && dot(inside.xyz, shadows.to_light.xyz) >= 0.0)
        {
            return false;
        }
    }
    return true;
}

// Whether an instance is too small to cast into cascade `cascade`, as
// `Vanishing::leaves_out_of_shadow` says: smaller than a texel of it, and
// allowed to be left out for looking small.
bool is_too_small_for(uint cascade, InstanceRecord instance)
{
    return may_vanish(instance)
        && instance.model_size.x < shadows.cascade_texels[cascade].x * shadows.small_caster_texels;
}

// Adds the run at `run_place` to the list of the cascade drawn at
// `slot`, the fine ones first then the far one, and of way `path`, and
// counts it into the indirect draw call of its share of the list.
void append(uint slot, uint path, uint run_place)
{
    uint list = select.first_list + slot * SHADOW_PATH_COUNT + path;
    uint entry;
    InterlockedAdd(shadow_counts[list], 1, entry);
    shadow_lists[select.first_entry + (list - select.first_list) * select.list_capacity + entry] = run_place;
    uint call = list * select.chunk_count + entry / select.chunk_runs;
    InterlockedAdd(shadow_args[call * INDIRECT_WORDS], 1);
}

// Lists each opaque run of a batch for each cascade drawn it may cast into.
[shader("compute")]
[numthreads(SHADOW_SELECT_GROUP_SIZE, 1, 1)]
void shadow_select_main(uint3 thread : SV_DispatchThreadID)
{
    uint run_place = thread.x;
    if (run_place >= select.run_count)
    {
        return;
    }
    RunRecord run = runs[run_place];
    InstanceRecord instance = instances[run.instance];
    float distance = model_distance(instance);
    LevelState state = frame_state(instance, run.instance, distance, true);
    float share;
    uint coverage = run_coverage(state, run.flags >> RUN_LEVEL_SHIFT, instance.mesh_level_count, share);
    if (coverage == COVERAGE_NONE || vanishes(instance, distance))
    {
        return;
    }
    bool is_cut_out = (materials[instance.material].flags & MATERIAL_CUTOUT) != 0;
    uint path = coverage == COVERAGE_WHOLE && !is_cut_out ? SHADOW_PATH_DEPTH_ONLY : SHADOW_PATH_MASKED;
    float3 center = to_camera_relative(instance, instance.bounds.xyz);
    float radius = instance.bounds.w * instance.translation_scale.w;
    for (uint cascade = 0; cascade < FINE_CASCADE_COUNT; cascade++)
    {
        if (!is_too_small_for(cascade, instance) && may_cast_into(cascade, center, radius))
        {
            append(cascade, path, run_place);
        }
    }
    bool is_in_far_part = run.instance % max(select.far_part_count, 1) == select.far_part;
    if (is_in_far_part && !is_too_small_for(DRAWN_FAR_CASCADE, instance)
        && may_cast_into(DRAWN_FAR_CASCADE, center, radius))
    {
        append(FINE_CASCADE_COUNT, path, run_place);
    }
}

// Whether a ball, placed relative to the camera, may cast into view `view`
// of a light: it lies outside none of the planes that bound it.
bool may_cast_into_light_view(uint view, float3 center, float radius)
{
    LightViewRecord record = light_views[view];
    for (uint plane = 0; plane < LIGHT_VIEW_PLANE_COUNT; plane++)
    {
        float4 inside = record.planes[plane];
        if (dot(inside.xyz, center) + inside.w < -radius)
        {
            return false;
        }
    }
    return true;
}

// Whether a run drawn into the view of a light in the way of its draw call
// draws there: a run of the level the instance shows, not left out for
// looking small, drawn depth alone when whole and not cut out, through the
// fragment shader otherwise.
bool draws_into_light_view(InstanceRecord instance, uint coverage, float distance)
{
    if (coverage == COVERAGE_NONE || vanishes(instance, distance))
    {
        return false;
    }
    bool is_depth_only = coverage == COVERAGE_WHOLE && (materials[instance.material].flags & MATERIAL_CUTOUT) == 0;
    return is_depth_only == ((draw.flags & DRAW_DEPTH_ONLY) != 0);
}

// Whether a ball, placed relative to the camera, may cast into what the
// draw call draws: the cascade, or the view of a light, its flags name.
bool may_cast_into_drawn(float3 center, float radius)
{
    uint drawn = draw.flags >> DRAW_CASCADE_SHIFT;
    if ((draw.flags & DRAW_LIGHT_VIEW) != 0)
    {
        return may_cast_into_light_view(drawn, center, radius);
    }
    return may_cast_into(drawn, center, radius);
}

// What the task shader of a run hands to the mesh shaders, and how many of
// its clusters it hands them.
groupshared RunPayload shadow_payload;
groupshared uint shadow_handed;

// One thread per cluster of the run its draw call's list names at its
// place: each keeps its cluster when it may cast into the cascade.
[shader("amplification")]
[numthreads(CLUSTERS_PER_RUN, 1, 1)]
void shadow_task_main(uint3 group : SV_GroupID, uint thread : SV_GroupIndex)
{
    uint run_place = shadow_lists[draw.first_run + group.x];
    RunRecord run = runs[run_place];
    InstanceRecord instance = instances[run.instance];
    bool is_light_view = (draw.flags & DRAW_LIGHT_VIEW) != 0;
    if (thread == 0)
    {
        uint level = run.flags >> RUN_LEVEL_SHIFT;
        uint coverage = COVERAGE_WHOLE;
        float share = 1.0;
        // The selection judged the runs drawn into the cascades depth
        // alone; the CPU listed those of the views of lights without
        // knowing their level.
        if ((draw.flags & DRAW_DEPTH_ONLY) == 0 || is_light_view)
        {
            float distance = model_distance(instance);
            LevelState state = frame_state(instance, run.instance, distance, true);
            coverage = run_coverage(state, level, instance.mesh_level_count, share);
            if (is_light_view && !draws_into_light_view(instance, coverage, distance))
            {
                coverage = COVERAGE_NONE;
            }
        }
        shadow_handed = 0;
        shadow_payload.instance = run.instance;
        shadow_payload.level = level;
        shadow_payload.coverage = coverage;
        shadow_payload.share = share;
    }
    GroupMemoryBarrierWithGroupSync();
    if (thread < run.cluster_count && shadow_payload.coverage != COVERAGE_NONE)
    {
        uint cluster_place = run.first_cluster + thread;
        ClusterRecord cluster = clusters[cluster_place];
        float3 center = to_camera_relative(instance, cluster.bounds.xyz);
        if (may_cast_into_drawn(center, cluster.bounds.w * instance.translation_scale.w))
        {
            uint slot;
            InterlockedAdd(shadow_handed, 1, slot);
            shadow_payload.clusters[slot] = cluster_place;
        }
    }
    GroupMemoryBarrierWithGroupSync();
    DispatchMesh(shadow_handed, 1, 1, shadow_payload);
}

// Where a vertex of a cluster of the instance of `payload` falls in the
// cascade, or the view of a light, the draw call names.
float4 shadow_clip_position(RunPayload payload, VertexRecord vertex)
{
    uint drawn = draw.flags >> DRAW_CASCADE_SHIFT;
    float3 position = to_camera_relative(instances[payload.instance], vertex.position_u.xyz);
    if ((draw.flags & DRAW_LIGHT_VIEW) != 0)
    {
        return mul(light_views[drawn].clip_from_camera_relative, float4(position, 1.0));
    }
    return float4(cascade_clip(drawn, position), 1.0);
}

// The corners of a triangle of a cluster, packed in one word.
uint3 triangle_corners(uint packed)
{
    return uint3(packed & CORNER_MASK, (packed >> CORNER_BITS) & CORNER_MASK, (packed >> (2 * CORNER_BITS)) & CORNER_MASK);
}

// What the mesh shader of the runs drawn through the fragment shader hands
// to it.
struct ShadowVertex
{
    float4 clip_position : SV_Position;
    // The first texture coordinates, then the second.
    float4 uvs : TEXCOORD;
    // Place of the instance in its batch.
    nointerpolation uint instance : INSTANCE;
    // How its run draws it: one of the COVERAGE values.
    nointerpolation uint coverage : COVERAGE;
    // While its instance fades, the share of the pixels given to the level
    // it goes to.
    nointerpolation float share : SHARE;
};

// Each thread writes one vertex, then the triangles whose rank is its own
// plus a multiple of the number of threads.
[shader("mesh")]
[numthreads(MAX_CLUSTER_VERTICES, 1, 1)]
[outputtopology("triangle")]
void shadow_mesh_main(
    uint thread : SV_GroupIndex,
    uint3 group : SV_GroupID,
    in payload RunPayload payload,
    OutputVertices<ShadowVertex, MAX_CLUSTER_VERTICES> out_vertices,
    OutputIndices<uint3, MAX_CLUSTER_TRIANGLES> out_triangles)
{
    ClusterRecord cluster = clusters[payload.clusters[group.x]];
    SetMeshOutputCounts(cluster.vertex_count, cluster.triangle_count);
    if (thread < cluster.vertex_count)
    {
        VertexRecord vertex = vertices[cluster_vertices[cluster.first_vertex + thread]];
        ShadowVertex output;
        output.clip_position = shadow_clip_position(payload, vertex);
        output.uvs = float4(
            vertex.position_u.w, vertex.normal_v.w, asfloat(vertex.uv1_u), asfloat(vertex.uv1_v));
        output.instance = payload.instance;
        output.coverage = payload.coverage;
        output.share = payload.share;
        out_vertices[thread] = output;
    }
    for (uint triangle = thread; triangle < cluster.triangle_count; triangle += MAX_CLUSTER_VERTICES)
    {
        out_triangles[triangle] = triangle_corners(cluster_triangles[cluster.first_triangle + triangle]);
    }
}

// What the mesh shader of the runs drawn depth alone hands on: the place
// of each vertex, and nothing for a fragment shader, which there is none.
struct DepthVertex
{
    float4 clip_position : SV_Position;
};

// The same as `shadow_mesh_main`, for depth alone.
[shader("mesh")]
[numthreads(MAX_CLUSTER_VERTICES, 1, 1)]
[outputtopology("triangle")]
void shadow_depth_mesh_main(
    uint thread : SV_GroupIndex,
    uint3 group : SV_GroupID,
    in payload RunPayload payload,
    OutputVertices<DepthVertex, MAX_CLUSTER_VERTICES> out_vertices,
    OutputIndices<uint3, MAX_CLUSTER_TRIANGLES> out_triangles)
{
    ClusterRecord cluster = clusters[payload.clusters[group.x]];
    SetMeshOutputCounts(cluster.vertex_count, cluster.triangle_count);
    if (thread < cluster.vertex_count)
    {
        DepthVertex output;
        output.clip_position = shadow_clip_position(payload, vertices[cluster_vertices[cluster.first_vertex + thread]]);
        out_vertices[thread] = output;
    }
    for (uint triangle = thread; triangle < cluster.triangle_count; triangle += MAX_CLUSTER_VERTICES)
    {
        out_triangles[triangle] = triangle_corners(cluster_triangles[cluster.first_triangle + triangle]);
    }
}

// Leaves out the pixels of the other level of a fading instance, and those
// a cut-out material cuts out by the alpha of its base colour.
[shader("fragment")]
void shadow_fragment_main(ShadowVertex input)
{
    InstanceRecord instance = instances[input.instance];
    MaterialRecord material = materials[instance.material];
    // The map is read before any pixel is discarded, so that each pixel
    // still has the neighbours its level of mip is worked out from.
    float map_alpha = read_map(
        material.base_colour_map, map_uv(material, MATERIAL_BASE_COLOUR_UV1, input.uvs), float4(1.0)).a;
    bool is_other_level = input.coverage != COVERAGE_WHOLE
        && is_arriving_pixel(input.clip_position.xy, input.share) != (input.coverage == COVERAGE_ARRIVING);
    bool is_cut_out = (material.flags & MATERIAL_CUTOUT) != 0
        && map_alpha * material.base_colour_opacity.a < material.factors.w;
    if (is_other_level || is_cut_out)
    {
        discard;
    }
}
