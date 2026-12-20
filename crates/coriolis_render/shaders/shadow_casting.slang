// Draws the shadows of the sun and the moon: the depth, seen from the
// light, of what casts into one cascade, as `shadow.slang` reads it. The
// task shader is that of `clusters.slang`, whose draw calls into a cascade
// say which one; these are its mesh and fragment shaders.
//
// No triangle is left out for facing away: every surface casts from both
// sides, so that a wall seen from the light through its back still does.
// What a cut-out material leaves out casts nothing, and an instance that
// fades between two levels casts through the complementary patterns of
// both, as the geometry passes draw it. Glass is never drawn here: the sun
// passes through it.

#include "clusters.slang"

// What the mesh shader hands to the fragment shader.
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
    uint cluster_place = payload.clusters[group.x];
    ClusterRecord cluster = clusters[cluster_place];
    InstanceRecord instance = instances[payload.instance];
    SetMeshOutputCounts(cluster.vertex_count, cluster.triangle_count);
    uint cascade = draw.flags >> DRAW_CASCADE_SHIFT;

    if (thread < cluster.vertex_count)
    {
        VertexRecord vertex = vertices[cluster_vertices[cluster.first_vertex + thread]];
        ShadowVertex output;
        float3 position = to_camera_relative(instance, vertex.position_u.xyz);
        output.clip_position = float4(cascade_clip(cascade, position), 1.0);
        output.uvs = float4(
            vertex.position_u.w, vertex.normal_v.w, asfloat(vertex.uv1_u), asfloat(vertex.uv1_v));
        output.instance = payload.instance;
        output.coverage = payload.coverage;
        output.share = payload.share;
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
