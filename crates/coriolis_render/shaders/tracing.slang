// What the passes that trace rays through the scene share: the surface a
// ray meets, whether a surface cut out by its alpha is drawn where the ray
// meets it, and whether a ray meets anything at all. The file that
// includes this one declares `materials`, the materials of the frame,
// `vertices` and `textures`, those of the geometry, `surfaces`, the
// surface each instance of the top-level structure names by its custom
// index, `corners`, the corners of the traced triangles of every mesh, and
// `scene`, the top-level structure.
//
// The rules are those of `acceleration.rs`.

#include "materials.slang"

// Every ray meets every instance, as `acceleration::EVERY_RAY`.
static const uint EVERY_RAY = 0xFF;

// The corners of a triangle.
static const uint TRIANGLE_CORNERS = 3;

// One corner of triangle `primitive` of the mesh of `surface`.
VertexRecord traced_corner(uint2 surface, uint primitive, uint corner)
{
    return vertices[corners[surface.y + primitive * TRIANGLE_CORNERS + corner]];
}

// The weights of the three corners of a triangle at `barycentrics`.
float3 corner_weights(float2 barycentrics)
{
    return float3(1.0 - barycentrics.x - barycentrics.y, barycentrics.x, barycentrics.y);
}

// The first then the second texture coordinates of triangle `primitive`
// of the mesh of `surface` at `barycentrics`.
float4 traced_uvs(uint2 surface, uint primitive, float2 barycentrics)
{
    float3 weights = corner_weights(barycentrics);
    float4 uvs = float4(0.0);
    for (uint corner = 0; corner < TRIANGLE_CORNERS; corner++)
    {
        VertexRecord vertex = traced_corner(surface, primitive, corner);
        uvs += weights[corner] * float4(
            vertex.position_u.w, vertex.normal_v.w, asfloat(vertex.uv1_u), asfloat(vertex.uv1_v));
    }
    return uvs;
}

// Whether the surface `surface` cut out by its alpha is drawn where a ray
// meets its triangle `primitive` at `barycentrics`, as the geometry passes
// cut it out.
bool is_drawn_at(uint surface, uint primitive, float2 barycentrics)
{
    uint2 record = surfaces[surface];
    MaterialRecord material = materials[record.x];
    float2 uv = map_uv(material, MATERIAL_BASE_COLOUR_UV1, traced_uvs(record, primitive, barycentrics));
    float alpha = material.base_colour_opacity.a;
    if (material.base_colour_map != NO_TEXTURE)
    {
        alpha *= textures[NonUniformResourceIndex(material.base_colour_map)].SampleLevel(uv, 0.0).a;
    }
    return alpha >= material.factors.w;
}

// Whether a ray from `origin` along unit `direction` meets anything within
// `distance`.
bool meets_something(float3 origin, float3 direction, float distance)
{
    RayDesc ray;
    ray.Origin = origin;
    ray.Direction = direction;
    ray.TMin = 0.0;
    ray.TMax = distance;
    RayQuery<RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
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
    return query.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
}
