// Draws the scene into the G-buffer: meshes cut into clusters of triangles,
// each with its material, as `gbuffer.slang` lays it out. The lighting pass
// of `deferred.slang` lights them afterwards. What is seen through, glass,
// is drawn after it by `transparent_main`, lit there, over the scene colour.
// The light both write into the scene colour, emitted or reflected, is
// multiplied by the pre-exposure of the frame.
//
// One task shader judges a run of clusters of one level of detail of one
// instance. It works out the level the instance shows, and the level it
// fades from while it cross-fades between two, and draws nothing when the
// run is of neither, or when the instance looks too small to be drawn.
// Otherwise the instance, then each cluster, is left out when it is out of
// view or hidden behind something else, and a cluster also when it faces
// away, unless its material is drawn from both sides. One mesh shader draws
// each cluster that is left, without the triangles that face away from a
// material drawn from one side; while the instance fades, the fragment
// shader keeps the pixels of each of the two levels through complementary
// patterns, and discards those a cutout material leaves out. The rules are those of `detail.rs`,
// `fade.rs`, `vanishing.rs`, `culling.rs` and `occlusion.rs`, where they
// are tested.
//
// Every run of an instance works out its level and its fade from the same
// values, so all find the same ones. What an instance showed is kept in two
// states: a frame reads one and its late pass writes the other, which the
// next frame reads, so that no run reads what another run of the same frame
// wrote.
//
// A draw call into a cascade of the shadows of the sun and the moon,
// whose mesh and fragment shaders are those of `shadow_casting.slang`,
// draws each instance at the level of detail the passes of the camera
// chose for it in the frame, and leaves out what lies outside the cascade:
// never what faces away, since a surface casts from both sides, nor what
// the camera does not see.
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
#include "gbuffer.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(COUNTERS_BINDING, FRAME_SET)]] RWStructuredBuffer<uint> counters;
[[vk::binding(PYRAMID_BINDING, FRAME_SET)]] Texture2D<float> pyramid;
[[vk::binding(AIMED_BINDING, FRAME_SET)]] RWStructuredBuffer<uint64_t> aimed;
[[vk::binding(MATERIALS_BINDING, FRAME_SET)]] StructuredBuffer<MaterialRecord> materials;
[[vk::binding(SKY_BINDING, FRAME_SET)]] SamplerCube<float4> sky;
[[vk::binding(ENVIRONMENT_BRDF_BINDING, FRAME_SET)]] Sampler2D<float4> environment_brdf;
[[vk::binding(OVERDRAW_BINDING, FRAME_SET)]] RWStructuredBuffer<uint> overdraw;
[[vk::binding(SKY_VIEW_BINDING, FRAME_SET)]] Sampler2D<float4> sky_view_table;
[[vk::binding(AERIAL_PERSPECTIVE_BINDING, FRAME_SET)]] Sampler3D<float4> aerial_perspective;
[[vk::binding(SKY_IRRADIANCE_BINDING, FRAME_SET)]] StructuredBuffer<float4> sky_harmonics;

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

#include "lighting.slang"
#include "atmosphere.slang"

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
    // How the run draws its clusters: one of the COVERAGE values.
    uint coverage;
    // While the instance fades, the share of the pixels given to the level
    // it goes to.
    float share;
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

// Number of states that keep what an instance showed: one read by a frame,
// the other written for the next.
static const uint LEVEL_STATE_COPIES = 2;

// What an instance showed, as `fade.rs` keeps it.
struct LevelState
{
    // The level it shows, or goes to while it fades.
    uint shown;
    // The level it fades from, or LEVEL_UNKNOWN when it does not fade.
    uint leaving;
    // When the fade started, in seconds.
    float started;
};

// Where a state of an instance starts among the words that keep them.
uint state_place(uint instance, uint copy)
{
    return (instance * LEVEL_STATE_COPIES + copy) * LEVEL_STATE_WORDS;
}

// What an instance showed, from the copy of its state `parity` names.
LevelState read_state(uint instance, uint parity)
{
    uint place = state_place(instance, parity);
    uint packed = levels[place];
    LevelState state;
    state.shown = packed & LEVEL_MASK;
    state.leaving = (packed >> LEVEL_LEAVING_SHIFT) & LEVEL_MASK;
    state.started = asfloat(levels[place + 1]);
    return state;
}

// Keeps what an instance shows for the next frame.
void write_state(uint instance, LevelState state)
{
    uint place = state_place(instance, 1 - frame.level_parity);
    levels[place] = state.shown | (state.leaving << LEVEL_LEAVING_SHIFT);
    levels[place + 1] = asuint(state.started);
}

// The error of one level of detail of an instance.
float level_error(InstanceRecord instance, uint level)
{
    return instance.level_errors[level / VECTOR_LANES][level % VECTOR_LANES];
}

// The distance from the viewpoint culling judges from to the nearest point
// of the ball of the model, never closer than the near plane.
float model_distance(InstanceRecord instance)
{
    float3 center = to_viewpoint_relative(instance, instance.level_bounds.xyz);
    float reach = instance.level_bounds.w * instance.translation_scale.w;
    return max(length(center) - reach, frame.view_forward.w);
}

// The lightest level whose error, seen from `distance`, makes no more than
// the threshold on screen. A level lighter than the one the instance showed,
// `previous` when known, must fit by a margin.
uint chosen_level(InstanceRecord instance, float distance, uint previous)
{
    bool is_known = previous != LEVEL_UNKNOWN;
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

// What an instance seen from `distance` shows in this frame. A change of
// level starts a fade when the instance fades and fades take time; a fade
// ends once its time is over. While the culling is frozen, an instance
// keeps what it showed. A draw call that `casts_shadow` keeps what the
// passes of the camera chose in the frame.
LevelState frame_state(InstanceRecord instance, uint place, float distance, bool casts_shadow)
{
    LevelState next;
    next.shown = 0;
    next.leaving = LEVEL_UNKNOWN;
    next.started = 0.0;
    if (instance.level_count <= 1)
    {
        return next;
    }
    LevelState previous = read_state(place, casts_shadow ? shadows.level_parity : frame.level_parity);
    bool is_known = previous.shown != LEVEL_UNKNOWN;
    if ((casts_shadow || frame.chooses_levels == 0) && is_known)
    {
        previous.shown = min(previous.shown, instance.level_count - 1);
        return previous;
    }
    next.shown = chosen_level(instance, distance, previous.shown);
    if (!is_known)
    {
        return next;
    }
    float fade_time = frame.level_choice.z;
    float now = frame.level_choice.w;
    if (next.shown != previous.shown)
    {
        if ((instance.flags & INSTANCE_FADES) != 0 && fade_time > 0.0)
        {
            next.leaving = previous.shown;
            next.started = now;
        }
    }
    else if (previous.leaving != LEVEL_UNKNOWN && now - previous.started < fade_time)
    {
        next.leaving = previous.leaving;
        next.started = previous.started;
    }
    return next;
}

// Whether an instance fades at the time of the frame, and the share of the
// pixels already given to the level it goes to.
bool is_fading(LevelState state, out float share)
{
    share = 1.0;
    float fade_time = frame.level_choice.z;
    if (state.leaving == LEVEL_UNKNOWN || fade_time <= 0.0)
    {
        return false;
    }
    share = max((frame.level_choice.w - state.started) / fade_time, 0.0);
    return share < 1.0;
}

// How a run draws its clusters: on every pixel, on those of the level an
// instance fades to, on the others for the level it fades from, or not at
// all.
static const uint COVERAGE_WHOLE = 0;
static const uint COVERAGE_ARRIVING = 1;
static const uint COVERAGE_LEAVING = 2;
static const uint COVERAGE_NONE = 3;

// How the run of level `run_level` of a mesh of `mesh_level_count` levels
// is drawn. A part with fewer levels than its model stays on its last: when
// both levels of a fade are that one, it is drawn whole.
uint run_coverage(LevelState state, uint run_level, uint mesh_level_count, out float share)
{
    uint last = mesh_level_count - 1;
    bool is_arriving = run_level == min(state.shown, last);
    if (!is_fading(state, share))
    {
        return is_arriving ? COVERAGE_WHOLE : COVERAGE_NONE;
    }
    bool is_leaving = run_level == min(state.leaving, last);
    if (is_arriving && is_leaving)
    {
        return COVERAGE_WHOLE;
    }
    if (is_arriving)
    {
        return COVERAGE_ARRIVING;
    }
    return is_leaving ? COVERAGE_LEAVING : COVERAGE_NONE;
}

// Whether an instance seen from `distance` looks too small to be drawn:
// its largest dimension makes less than the server's angle, and it is too
// small to hide a character or allowed to go all the same.
bool vanishes(InstanceRecord instance, float distance)
{
    if ((instance.flags & INSTANCE_NEVER_VANISHES) != 0)
    {
        return false;
    }
    float size = instance.model_size.x;
    bool may_vanish = (instance.flags & INSTANCE_MAY_VANISH) != 0 || size < frame.vanishing.y;
    return may_vanish && size < distance * frame.vanishing.x;
}

// Whether every triangle of a cluster is seen from behind by the camera,
// from the cone of the cluster placed relative to the camera.
bool cone_faces_away(float3 apex, float3 axis, float cutoff)
{
    return dot(apex, axis) >= cutoff * length(apex);
}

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

// Places in `payload` the clusters of a run that may cast a shadow into the
// cascade its draw call names, and gives their number.
uint shadow_clusters(RunRecord run, InstanceRecord instance, inout RunPayload payload)
{
    uint cascade = draw.flags >> DRAW_CASCADE_SHIFT;
    float scale = instance.translation_scale.w;
    float3 instance_center = to_camera_relative(instance, instance.bounds.xyz);
    if (ball_is_out_of_cascade(cascade, instance_center, instance.bounds.w * scale))
    {
        return 0;
    }
    uint handed = 0;
    for (uint place = 0; place < run.cluster_count; place++)
    {
        uint cluster_place = run.first_cluster + place;
        ClusterRecord cluster = clusters[cluster_place];
        float3 center = to_camera_relative(instance, cluster.bounds.xyz);
        if (!ball_is_out_of_cascade(cascade, center, cluster.bounds.w * scale))
        {
            payload.clusters[handed] = cluster_place;
            handed++;
        }
    }
    return handed;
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
    bool keeps_levels = (draw.flags & DRAW_KEEPS_LEVELS) != 0;
    bool casts_shadow = (draw.flags & DRAW_CASTS_SHADOW) != 0;
    // One bit per cluster of the run: set when it was visible last frame.
    uint remembered = remembers ? visibility[run_place] : 0;

    // What the instance shows, and how this run draws, the mesh having
    // perhaps fewer levels than its model.
    uint run_level = run.flags >> RUN_LEVEL_SHIFT;
    float distance = model_distance(instance);
    LevelState state = frame_state(instance, run.instance, distance, casts_shadow);
    float share;
    uint coverage = run_coverage(state, run_level, instance.mesh_level_count, share);
    bool is_vanished = vanishes(instance, distance);
    bool is_shown = coverage != COVERAGE_NONE && !is_vanished;
    // The pass that draws the instance last keeps what it showed for the
    // next frame, once per instance: from the first run of its full level,
    // which every instance has.
    bool starts_instance = (run.flags & RUN_STARTS_INSTANCE) != 0;
    bool speaks_for_instance = run_level == 0 && starts_instance;
    if (keeps_levels && instance.level_count > 1 && speaks_for_instance)
    {
        write_state(run.instance, state);
    }

    RunPayload payload;
    payload.instance = run.instance;
    payload.level = run_level;
    payload.coverage = coverage;
    payload.share = share;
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
    uint objects_fading = 0;
    uint objects_vanished = 0;

    float3 instance_center = to_viewpoint_relative(instance, instance.bounds.xyz);
    float instance_radius = instance.bounds.w * scale;
    bool instance_is_out_of_view = sphere_is_out_of_view(instance_center, instance_radius);
    if (casts_shadow)
    {
        // A shadow judges against its cascade alone, and counts nothing.
        handed = is_shown ? shadow_clusters(run, instance, payload) : 0;
    }
    else if (!is_shown)
    {
        // A level the instance does not show draws nothing and counts for
        // nothing; what it remembered is forgotten, since it may come back
        // when what it saw has changed. An instance in view that looks too
        // small is counted once.
        objects_vanished = is_vanished && speaks_for_instance && !instance_is_out_of_view ? 1 : 0;
    }
    else if (instance_is_out_of_view)
    {
        out_of_view = run.cluster_count;
    }
    else
    {
        // The early pass judges nothing on what hides it: the pyramid is
        // built from what it draws.
        bool instance_is_hidden = !is_early && sphere_is_hidden(instance_center, instance_radius);
        // An instance that fades counts at the level it goes to.
        if (!instance_is_hidden && starts_instance && coverage != COVERAGE_LEAVING)
        {
            objects_left = 1;
            float ignored_share;
            objects_fading = is_fading(state, ignored_share) ? 1 : 0;
        }
        bool judges_facing = (instance.flags & (INSTANCE_IS_STRETCHED | INSTANCE_TWO_SIDED)) == 0;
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
    if (!is_early && !casts_shadow)
    {
        if (remembers)
        {
            visibility[run_place] = visible;
        }
        if (frame.counts_culling != 0)
        {
            InterlockedAdd(counters[COUNTER_OBJECTS_LEFT], objects_left);
            InterlockedAdd(counters[COUNTER_OBJECTS_AT_LEVEL + run_level], objects_left);
            InterlockedAdd(counters[COUNTER_OBJECTS_FADING], objects_fading);
            InterlockedAdd(counters[COUNTER_OBJECTS_VANISHED], objects_vanished);
            InterlockedAdd(counters[COUNTER_CLUSTERS_OUT_OF_VIEW], out_of_view);
            InterlockedAdd(counters[COUNTER_CLUSTERS_FACING_AWAY], facing_away);
            InterlockedAdd(counters[COUNTER_CLUSTERS_HIDDEN], hidden);
            InterlockedAdd(counters[COUNTER_CLUSTERS_DRAWN], drawn);
            InterlockedAdd(counters[COUNTER_TRIANGLES_DRAWN], triangles);
        }
    }
    DispatchMesh(handed, 1, 1, payload);
}

// Number of bits of a 32-bit word.
static const uint WORD_BITS = 32;

// The colour painted on a vertex: red, green, blue and alpha, each an
// unsigned normalised value, red in the lowest bits.
float4 unpack_colour(uint packed)
{
    uint mask = (1u << COLOUR_CHANNEL_BITS) - 1;
    uint4 channels = uint4(
        packed & mask,
        (packed >> COLOUR_CHANNEL_BITS) & mask,
        (packed >> (2 * COLOUR_CHANNEL_BITS)) & mask,
        packed >> (3 * COLOUR_CHANNEL_BITS));
    return float4(channels) / float(mask);
}

// The tangent packed in a vertex: three signed normalised components, then
// the sign that orients the third axis of the surface.
float4 unpack_tangent(uint packed)
{
    uint unused_bits = WORD_BITS - TANGENT_COMPONENT_BITS;
    // Each component is moved to the top of the word, then back down with
    // its sign.
    int3 raw = int3(
        asint(packed << unused_bits),
        asint(packed << (unused_bits - TANGENT_COMPONENT_BITS)),
        asint(packed << (unused_bits - 2 * TANGENT_COMPONENT_BITS))) >> unused_bits;
    float largest = float((1u << (TANGENT_COMPONENT_BITS - 1)) - 1);
    float sign = (asint(packed) >> TANGENT_SIGN_SHIFT) < 0 ? -1.0 : 1.0;
    return float4(max(float3(raw) / largest, -1.0), sign);
}

struct VertexOutput
{
    float4 clip_position : SV_Position;
    // Position relative to the camera, in the axes of the world.
    float3 relative_position : POSITION;
    float3 world_normal : NORMAL;
    // Tangent in the axes of the world, then its sign.
    float4 world_tangent : TANGENT;
    // The first texture coordinates, then the second.
    float4 uvs : TEXCOORD;
    // The colour painted on the vertex, linear: what mixes the layers of a
    // layered material.
    float4 colour : COLOR;
    // Place of the instance in its batch.
    nointerpolation uint instance : INSTANCE;
    // Place of the cluster among the clusters.
    nointerpolation uint cluster : CLUSTER;
    // Level of detail the cluster belongs to.
    nointerpolation uint level : LEVEL;
    // How its run draws it: one of the COVERAGE values.
    nointerpolation uint coverage : COVERAGE;
    // While its instance fades, the share of the pixels given to the level
    // it goes to.
    nointerpolation float share : SHARE;
};

// What the mesh shader says of each triangle besides its corners.
struct PrimitiveOutput
{
    // Whether the triangle is left out: it faces away from the camera and
    // its material is drawn from one side only.
    bool culled : SV_CullPrimitive;
};

// Positions of the vertices of the cluster relative to the camera, shared
// by the threads of a mesh shader to judge which way each triangle faces.
groupshared float3 corner_positions[MAX_CLUSTER_VERTICES];

// Whether the camera, at the origin, sees a triangle placed relative to it
// from behind: its corners turn clockwise seen from the camera. The rule is
// that of `culling.rs`, where it is tested.
bool faces_away(float3 a, float3 b, float3 c)
{
    return dot(cross(b - a, c - a), a) >= 0.0;
}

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
    OutputIndices<uint3, MAX_CLUSTER_TRIANGLES> out_triangles,
    OutputPrimitives<PrimitiveOutput, MAX_CLUSTER_TRIANGLES> out_primitives)
{
    uint cluster_place = payload.clusters[group.x];
    ClusterRecord cluster = clusters[cluster_place];
    InstanceRecord instance = instances[payload.instance];
    SetMeshOutputCounts(cluster.vertex_count, cluster.triangle_count);

    if (thread < cluster.vertex_count)
    {
        VertexRecord vertex = vertices[cluster_vertices[cluster.first_vertex + thread]];
        float4 tangent = unpack_tangent(vertex.tangent);
        VertexOutput output;
        float3 position = to_camera_relative(instance, vertex.position_u.xyz);
        output.clip_position = mul(frame.clip_from_camera_relative, float4(position, 1.0));
        output.relative_position = position;
        output.world_normal = to_world_axes(instance, vertex.normal_v.xyz);
        output.world_tangent = float4(to_world_axes(instance, tangent.xyz), tangent.w);
        output.uvs = float4(
            vertex.position_u.w, vertex.normal_v.w, asfloat(vertex.uv1_u), asfloat(vertex.uv1_v));
        output.colour = unpack_colour(vertex.colour);
        output.instance = payload.instance;
        output.cluster = cluster_place;
        output.level = payload.level;
        output.coverage = payload.coverage;
        output.share = payload.share;
        out_vertices[thread] = output;
        corner_positions[thread] = position;
    }
    GroupMemoryBarrierWithGroupSync();
    bool culls_back_faces = (instance.flags & INSTANCE_TWO_SIDED) == 0;
    for (uint triangle = thread; triangle < cluster.triangle_count; triangle += MAX_CLUSTER_VERTICES)
    {
        uint corners = cluster_triangles[cluster.first_triangle + triangle];
        uint3 corner = uint3(
            corners & CORNER_MASK,
            (corners >> CORNER_BITS) & CORNER_MASK,
            (corners >> (2 * CORNER_BITS)) & CORNER_MASK);
        out_triangles[triangle] = corner;
        PrimitiveOutput primitive;
        primitive.culled = culls_back_faces
            && faces_away(corner_positions[corner.x], corner_positions[corner.y], corner_positions[corner.z]);
        out_primitives[triangle] = primitive;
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

// The order in which the pixels of a square of the pattern of a fade change,
// row by row, as `fade.rs` gives it.
static const uint DITHER_ORDER[DITHER_SIDE * DITHER_SIDE] = {
    0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5
};

// Whether a pixel of the screen belongs to the level a fading instance goes
// to: its place in the pattern comes before the share of the fade.
bool is_arriving_pixel(float2 position, float share)
{
    uint2 cell = uint2(position) % DITHER_SIDE;
    float order = float(DITHER_ORDER[cell.y * DITHER_SIDE + cell.x]);
    return (order + 0.5) / float(DITHER_SIDE * DITHER_SIDE) < share;
}

// The texture coordinates a map of a material is read at: the second ones
// when the material's flag `second_uv` says so, else the first ones times
// the material's tiling.
float2 map_uv(MaterialRecord material, uint second_uv, float4 uvs)
{
    return (material.flags & second_uv) != 0 ? uvs.zw : uvs.xy * material.tiling.xy;
}

// A map of a material at its texture coordinates, or `absent` when the
// material has no such map.
float4 read_map(uint map, float2 uv, float4 absent)
{
    return map == NO_TEXTURE ? absent : textures[NonUniformResourceIndex(map)].Sample(uv);
}

// What the texel-density view gives a surface without a base colour map:
// a neutral grey, as `shading.rs` says.
static const float3 NO_DENSITY_GREY = float3(0.5, 0.5, 0.5);

// Colours of a density an octave or more below the target, at the target,
// and an octave or more above it, as `shading.rs` gives them.
static const float3 DENSITY_TOO_LOW = float3(0.0, 0.0, 1.0);
static const float3 DENSITY_ON_TARGET = float3(0.0, 1.0, 0.0);
static const float3 DENSITY_TOO_HIGH = float3(1.0, 0.0, 0.0);

// Number of texels along each side of a square of the checker the
// texel-density view lays over the colour, so that the texels of the map
// can be counted, and the brightness of its darker squares.
static const float DENSITY_CHECKER_TEXELS = 32.0;
static const float DENSITY_CHECKER_DARK = 0.7;

// Smallest area, in square metres, a pixel is taken to cover: a surface
// seen edge on covers none.
static const float SMALLEST_PIXEL_AREA = 1e-12;

// The colour of a surface in the texel-density view: how many texels of its
// base colour map it shows per metre against the target, blue an octave or
// more under, green on it, red an octave or more above, mixed in between,
// with a checker of the texels over it.
float3 texel_density_colour(MaterialRecord material, float4 uvs, float3 position)
{
    if (material.base_colour_map == NO_TEXTURE)
    {
        return NO_DENSITY_GREY;
    }
    uint width;
    uint height;
    textures[NonUniformResourceIndex(material.base_colour_map)].GetDimensions(width, height);
    float2 texels = map_uv(material, MATERIAL_BASE_COLOUR_UV1, uvs) * float2(width, height);
    // Areas covered by the pixel, in texels and in square metres.
    float2 texels_across = ddx(texels);
    float2 texels_down = ddy(texels);
    float texel_area = abs(texels_across.x * texels_down.y - texels_across.y * texels_down.x);
    float metre_area = max(length(cross(ddx(position), ddy(position))), SMALLEST_PIXEL_AREA);
    float density = sqrt(texel_area / metre_area);
    float octaves = clamp(log2(density / frame.environment.y), -1.0, 1.0);
    float3 colour = octaves < 0.0
        ? lerp(DENSITY_ON_TARGET, DENSITY_TOO_LOW, -octaves)
        : lerp(DENSITY_ON_TARGET, DENSITY_TOO_HIGH, octaves);
    int2 square = int2(floor(texels / DENSITY_CHECKER_TEXELS));
    return ((square.x + square.y) & 1) == 0 ? colour : colour * DENSITY_CHECKER_DARK;
}

// The normal straight out of a surface, in the frame of the surface.
static const float3 FLAT_NORMAL = float3(0.0, 0.0, 1.0);

// The unit normal a normal map of a material stores, in the frame of the
// surface: straight out without a map.
float3 tangent_normal(MaterialRecord material, float4 stored)
{
    if (material.normal_map == NO_TEXTURE)
    {
        return FLAT_NORMAL;
    }
    // Only the first two components are read: a normal map compressed in
    // BC5 keeps no third, which follows from the normal being unit length.
    float2 across = (stored.xy - NORMAL_ENCODING_OFFSET) / NORMAL_ENCODING_SCALE;
    float3 local = float3(across, sqrt(saturate(1.0 - dot(across, across))));
    if ((material.flags & MATERIAL_FLIP_GREEN) != 0)
    {
        local.y = -local.y;
    }
    local.xy *= material.emissive_normal_scale.w;
    return normalize(local);
}

// The unit normal of a surface in the axes of the world, from a normal in
// the frame of the interpolated normal and tangent.
float3 mapped_normal(float3 local, float3 normal, float4 tangent)
{
    // Straight out is the interpolated normal itself, not worked out again
    // through the frame.
    if (all(local == FLAT_NORMAL))
    {
        return normal;
    }
    // The tangent, made square to the normal; a vertex without one keeps
    // its normal.
    float3 along = tangent.xyz - normal * dot(normal, tangent.xyz);
    float along_length = length(along);
    if (!(along_length > 0.0))
    {
        return normal;
    }
    along /= along_length;
    float3 up = cross(normal, along) * (tangent.w < 0.0 ? -1.0 : 1.0);
    return normalize(along * local.x + up * local.y + normal * local.z);
}

// What a material gives a pixel before light, each value multiplied by its
// factor.
struct SurfaceSample
{
    // Linear base colour.
    float3 base_colour;
    // Alpha of the base colour times the opacity.
    float alpha;
    // Alpha of the base colour map alone.
    float map_alpha;
    // For foliage, the linear subsurface colour times its map; for glass,
    // the tint of its clear part.
    float3 transmission;
    // Unit normal in the frame of the surface.
    float3 normal;
    float occlusion;
    float roughness;
    float metal;
    // Light emitted, in nits.
    float3 emitted;
    // Height from its height map, or LAYER_NEUTRAL_HEIGHT without one.
    float height;
    // Whether it has a height map.
    bool has_height;
};

// Height a layer without a height map stands at, as `shading.rs` says.
static const float LAYER_NEUTRAL_HEIGHT = 0.5;

// The share of a layer around which its transition turns, and what takes a
// difference of heights, from -1 to 1, to a value from 0 to 1 around it, as
// `shading.rs` says.
static const float LAYER_TRANSITION_MIDDLE = 0.5;

// What a material gives a pixel at its texture coordinates. Every map is
// read, so that it is read before any pixel is discarded and each pixel
// still has the neighbours its level of mip is worked out from.
SurfaceSample sample_material(MaterialRecord material, float4 uvs)
{
    float4 base_colour = read_map(
        material.base_colour_map, map_uv(material, MATERIAL_BASE_COLOUR_UV1, uvs), float4(1.0));
    float4 stored_normal = read_map(
        material.normal_map, map_uv(material, MATERIAL_NORMAL_UV1, uvs), float4(0.0));
    float4 occlusion = read_map(
        material.occlusion_map, map_uv(material, MATERIAL_OCCLUSION_UV1, uvs), float4(1.0));
    float4 roughness_metal = read_map(
        material.roughness_metal_map, map_uv(material, MATERIAL_ROUGHNESS_METAL_UV1, uvs), float4(1.0));
    float4 emissive = read_map(
        material.emissive_map, map_uv(material, MATERIAL_EMISSIVE_UV1, uvs), float4(1.0));
    float4 height = read_map(
        material.height_map, map_uv(material, MATERIAL_HEIGHT_UV1, uvs), float4(LAYER_NEUTRAL_HEIGHT));
    float4 subsurface = read_map(
        material.subsurface_map, map_uv(material, MATERIAL_SUBSURFACE_UV1, uvs), float4(1.0));
    SurfaceSample sample;
    sample.base_colour = material.base_colour_opacity.rgb * base_colour.rgb;
    sample.alpha = base_colour.a * material.base_colour_opacity.a;
    sample.map_alpha = base_colour.a;
    sample.transmission = material.transmission.rgb * subsurface.rgb;
    sample.normal = tangent_normal(material, stored_normal);
    sample.occlusion = lerp(1.0, occlusion.r, material.factors.z);
    sample.roughness = material.factors.x * roughness_metal.g;
    sample.metal = material.factors.y * roughness_metal.b;
    sample.emitted = material.emissive_normal_scale.rgb * emissive.rgb;
    sample.height = height.r;
    sample.has_height = material.height_map != NO_TEXTURE;
    return sample;
}

// The share of a layer laid with `paint` over what stands at `below`, as
// `shading::layer_share`: a height lerp sharpened by `contrast`, or the
// paint alone for a layer without a height map.
float layer_share(float below, SurfaceSample layer, float paint, float contrast)
{
    if (!layer.has_height)
    {
        return saturate(paint);
    }
    float higher = (layer.height - below) * LAYER_TRANSITION_MIDDLE + LAYER_TRANSITION_MIDDLE;
    float reach = saturate(higher + 2.0 * saturate(paint) - 1.0);
    return saturate((reach - LAYER_TRANSITION_MIDDLE) * contrast + LAYER_TRANSITION_MIDDLE);
}

// The share of each of the three layers, as `shading::layer_shares`: the
// second laid with the red of the vertex colour, the third with its green.
float3 layer_shares(SurfaceSample layers[LAYER_COUNT], float4 colour, float contrast)
{
    float first = layers[0].height;
    float second = layer_share(first, layers[1], colour.r, contrast);
    float below_third = lerp(first, layers[1].height, second);
    float third = layer_share(below_third, layers[2], colour.g, contrast);
    return float3((1.0 - second) * (1.0 - third), second * (1.0 - third), third);
}

// The layers of a layered material mixed by their shares.
SurfaceSample mixed_layers(SurfaceSample layers[LAYER_COUNT], float3 shares)
{
    SurfaceSample mixed;
    mixed.base_colour = float3(0.0);
    mixed.alpha = 1.0;
    mixed.map_alpha = 1.0;
    mixed.transmission = float3(0.0);
    mixed.normal = float3(0.0);
    mixed.occlusion = 0.0;
    mixed.roughness = 0.0;
    mixed.metal = 0.0;
    mixed.emitted = float3(0.0);
    mixed.height = 0.0;
    mixed.has_height = true;
    for (uint place = 0; place < LAYER_COUNT; place++)
    {
        float share = shares[place];
        mixed.base_colour += layers[place].base_colour * share;
        mixed.normal += layers[place].normal * share;
        mixed.occlusion += layers[place].occlusion * share;
        mixed.roughness += layers[place].roughness * share;
        mixed.metal += layers[place].metal * share;
        mixed.emitted += layers[place].emitted * share;
        mixed.height += layers[place].height * share;
    }
    // Normals that lean apart average to a shorter one: it stays a
    // direction.
    float normal_length = length(mixed.normal);
    mixed.normal = normal_length > 0.0 ? mixed.normal / normal_length : FLAT_NORMAL;
    return mixed;
}

// What the layers view gives a surface whose material is not layered, as
// `shading.rs` says.
static const float3 NOT_LAYERED_GREY = float3(0.5, 0.5, 0.5);

// What the geometry passes write: the G-buffer and the light emitted.
struct GBufferOutput
{
    float4 base_colour_occlusion : SV_Target0;
    float4 normal : SV_Target1;
    float4 surface : SV_Target2;
    float4 subsurface : SV_Target3;
    float4 emitted : SV_Target4;
};

// What the pass of what is seen through writes: the light it adds, and
// what the light from behind is multiplied by, colour by colour.
struct TransparentOutput
{
    [[vk::location(0)]] [[vk::index(0)]] float4 light : SV_Target0;
    [[vk::location(0)]] [[vk::index(1)]] float4 filter : SV_Target1;
};

// In the overdraw view, counts one more drawing of the pixel at `position`.
void count_overdraw(float2 position)
{
    if (frame.view_mode == VIEW_OVERDRAW)
    {
        uint2 pixel = uint2(position);
        InterlockedAdd(overdraw[pixel.y * frame.target_width + pixel.x], 1);
    }
}

// The alpha a material is cut out by: that of its base colour times its
// opacity; for glass, whose opacity is how much of it its maps cover, that
// of its base colour map alone.
float cutout_alpha(MaterialRecord material, SurfaceSample surface)
{
    return (material.flags & MATERIAL_GLASS) != 0 ? surface.map_alpha : surface.alpha;
}

// Whether a pixel is left out: it belongs to the other level of a fading
// instance, or its material cuts it out.
bool is_left_out(VertexOutput input, MaterialRecord material, SurfaceSample surface)
{
    bool is_other_level = input.coverage != COVERAGE_WHOLE
        && is_arriving_pixel(input.clip_position.xy, input.share) != (input.coverage == COVERAGE_ARRIVING);
    bool is_cut_out = (material.flags & MATERIAL_CUTOUT) != 0
        && cutout_alpha(material, surface) < material.factors.w;
    return is_other_level || is_cut_out;
}

// The nearest surface at the centre of the screen tells which instance it
// belongs to: reversed depth grows towards the camera.
void note_aimed(VertexOutput input)
{
    uint2 centre = uint2(frame.target_width, frame.target_height) / 2;
    if (all(uint2(input.clip_position.xy) == centre))
    {
        uint64_t depth = asuint(input.clip_position.z);
        InterlockedMax(aimed[0], (depth << WORD_BITS) | uint64_t(draw.instance_offset + input.instance));
    }
}

// What turns the frame of a pixel around: -1 on the back of a material
// drawn from both sides, 1 otherwise.
float facing_of(MaterialRecord material, bool is_front)
{
    return (!is_front && (material.flags & MATERIAL_TWO_SIDED) != 0) ? -1.0 : 1.0;
}

// Roughness and metal of the surfaces of the views that colour them for
// debugging: fully rough, not metal, so that their colours read plainly.
static const float DEBUG_ROUGHNESS = 1.0;
static const float DEBUG_METAL = 0.0;

[shader("fragment")]
GBufferOutput fragment_main(VertexOutput input, bool is_front : SV_IsFrontFace)
{
    count_overdraw(input.clip_position.xy);
    InstanceRecord instance = instances[input.instance];
    MaterialRecord material = materials[instance.material];
    // Every map is read before any pixel is discarded, so that each pixel
    // still has the neighbours its level of mip is worked out from.
    SurfaceSample surface;
    // The share of each layer of a layered material; the material alone
    // otherwise.
    float3 shares = float3(1.0, 0.0, 0.0);
    bool is_layered = (material.flags & MATERIAL_LAYERED) != 0;
    if (is_layered)
    {
        SurfaceSample layers[LAYER_COUNT];
        for (uint place = 0; place < LAYER_COUNT; place++)
        {
            layers[place] = sample_material(materials[instance.material + 1 + place], input.uvs);
        }
        shares = layer_shares(layers, input.colour, material.tiling.z);
        surface = mixed_layers(layers, shares);
    }
    else
    {
        surface = sample_material(material, input.uvs);
    }
    float3 density_colour = float3(0.0);
    if (frame.view_mode == VIEW_TEXEL_DENSITY)
    {
        if (is_layered)
        {
            // Each layer is measured, so that its rate of change across
            // the screen never mixes two tilings, and the layer most shown
            // gives its colour.
            float3 densities[LAYER_COUNT];
            for (uint place = 0; place < LAYER_COUNT; place++)
            {
                densities[place] = texel_density_colour(
                    materials[instance.material + 1 + place], input.uvs, input.relative_position);
            }
            uint most_shown = shares.y > shares.x ? (shares.z > shares.y ? 2 : 1) : (shares.z > shares.x ? 2 : 0);
            density_colour = densities[most_shown];
        }
        else
        {
            density_colour = texel_density_colour(material, input.uvs, input.relative_position);
        }
    }

    // While an instance fades, each of its two levels keeps its own pixels.
    if (is_left_out(input, material, surface))
    {
        discard;
    }
    note_aimed(input);

    // A material drawn from both sides turns its frame around on the back.
    float facing = facing_of(material, is_front);
    float3 vertex_normal = normalize(input.world_normal);
    GBufferOutput output;
    output.emitted = float4(0.0);
    output.subsurface = float4(0.0);
    uint shading_model = SHADING_MODEL_DEFAULT_LIT;
    float3 colour;
    float3 normal = vertex_normal;
    float ambient_occlusion = 1.0;
    float roughness = DEBUG_ROUGHNESS;
    float metal = DEBUG_METAL;
    if (frame.view_mode == VIEW_CLUSTERS)
    {
        colour = color_of(input.cluster);
    }
    else if (frame.view_mode == VIEW_OBJECTS)
    {
        colour = color_of(draw.instance_offset + input.instance);
    }
    else if (frame.view_mode == VIEW_LODS)
    {
        colour = LEVEL_COLORS[min(input.level, MAX_DETAIL_LEVELS - 1)];
    }
    else if (frame.view_mode == VIEW_TEXEL_DENSITY)
    {
        colour = density_colour;
    }
    else if (frame.view_mode == VIEW_LAYERS)
    {
        colour = is_layered ? shares : NOT_LAYERED_GREY;
    }
    else
    {
        colour = surface.base_colour * instance.tint.rgb;
        normal = mapped_normal(surface.normal, vertex_normal, input.world_tangent);
        ambient_occlusion = surface.occlusion;
        roughness = filtered_roughness(surface.roughness, normal);
        metal = surface.metal;
        if (shows_emissive(frame.view_mode))
        {
            output.emitted = float4(surface.emitted * frame.pre_exposure, 0.0);
        }
        // Foliage lights up from behind in its subsurface colour, which
        // may take the colour of its face.
        if ((material.flags & MATERIAL_FOLIAGE) != 0)
        {
            bool is_tinted = (material.flags & MATERIAL_TINT_BY_BASE_COLOUR) != 0;
            output.subsurface = float4(surface.transmission * (is_tinted ? colour : float3(1.0)), 0.0);
            shading_model = SHADING_MODEL_TWO_SIDED_FOLIAGE;
        }
    }
    output.base_colour_occlusion = float4(colour, ambient_occlusion);
    output.normal = float4(encode_normal(normal * facing), 0.0);
    output.surface = float4(roughness, metal, 0.0, encode_shading_model(shading_model));
    return output;
}

// Draws glass over the lit scene colour, as Unreal's Translucent: where its
// maps cover it, dirt or mist lit as Default Lit; elsewhere its clear part,
// which reflects the sun and the sky by Fresnel, is lit in its tint as much
// as it hides what is behind, and lets the rest of the light from behind
// through, filtered by its tint. Only the lit and unlit views show it; it
// still tells the centre of the screen what is aimed at, and counts in the
// overdraw view.
// Depth is tested before the shader runs: glass writes no depth, so a
// pane hidden behind a wall costs nothing. The overdraw view counts only
// the layers of glass in front of what is opaque.
[shader("fragment")]
[earlydepthstencil]
TransparentOutput transparent_main(VertexOutput input, bool is_front : SV_IsFrontFace)
{
    count_overdraw(input.clip_position.xy);
    InstanceRecord instance = instances[input.instance];
    MaterialRecord material = materials[instance.material];
    SurfaceSample surface = sample_material(material, input.uvs);
    if (is_left_out(input, material, surface))
    {
        discard;
    }
    note_aimed(input);

    TransparentOutput output;
    output.light = float4(0.0);
    output.filter = float4(1.0);
    bool is_lit = frame.view_mode == VIEW_LIT || frame.view_mode == VIEW_SHADOW_CASCADES;
    if (!is_lit && frame.view_mode != VIEW_UNLIT)
    {
        return output;
    }
    float facing = facing_of(material, is_front);
    float3 normal = mapped_normal(surface.normal, normalize(input.world_normal), input.world_tangent) * facing;
    float3 to_viewer = -normalize(input.relative_position);
    // A cut-out pane is cut by the alpha of its map: its opacity alone
    // says how much of what is left its maps cover.
    float coverage = (material.flags & MATERIAL_CUTOUT) != 0 ? material.base_colour_opacity.a : surface.alpha;
    float3 base_colour = surface.base_colour * instance.tint.rgb;
    bool is_tinted = (material.flags & MATERIAL_TINT_BY_BASE_COLOUR) != 0;
    float3 tint = surface.transmission * (is_tinted ? base_colour : float3(1.0));
    float clear_opacity = material.transmission.w;
    float3 dirt;
    float3 clear;
    if (is_lit)
    {
        Surface covered;
        covered.base_colour = base_colour;
        covered.metal = surface.metal;
        covered.roughness = filtered_roughness(surface.roughness, normal);
        covered.normal = normal;
        // Glass reads the cascades: the depth buffer holds what is behind
        // it, not the pane, so it has no contact shadows.
        float2 visibility = light_visibility(cascade_shadow(input.relative_position, normal));
        // Clean glass, as most of a pane is, skips the light of its dirt.
        dirt = coverage > 0.0 ? reflected_light(covered, surface.occlusion, to_viewer, visibility) : float3(0.0);
        Surface pane = covered;
        pane.base_colour = tint * clear_opacity;
        pane.metal = 0.0;
        clear = reflected_light(pane, surface.occlusion, to_viewer, visibility);
    }
    else
    {
        dirt = base_colour;
        clear = tint * clear_opacity;
    }
    float3 light = lerp(clear, dirt, saturate(coverage)) + surface.emitted * frame.pre_exposure;
    float3 filter = glass_transmittance(coverage, clear_opacity, tint, dot(normal, to_viewer));
    if (is_lit)
    {
        // What is behind already holds the haze in front of the glass,
        // which the glass must not filter: what it holds back of that haze
        // is added again.
        float2 screen_share = input.clip_position.xy / float2(frame.target_width, frame.target_height);
        float4 haze = aerial_perspective_at(aerial_perspective, screen_share, length(input.relative_position));
        light = light * haze.a + haze.rgb * (1.0 - filter);
    }
    output.light = float4(light, 0.0);
    output.filter = float4(filter, 1.0);
    return output;
}
