// Sky occlusion: how much of the sky each pixel sees, by rays traced
// through the acceleration structure of the scene with hardware ray
// tracing, in the role of Unreal's Distance Field Ambient Occlusion. Three
// passes over images half the size of the picture, then one over the
// picture:
//
// - trace_main: each traced pixel stands on the pixel of the picture at the
//   top left of its two by two, casts a few rays over the hemisphere of its
//   surface, spread as the cosine, in directions that are its share of a
//   pattern spread over a square of pixels and moved from each frame of the
//   cycle of the temporal anti-aliasing to the next, and counts those that
//   meet nothing within the distance: the share of the sky it sees. The
//   structure places the instances around an anchor near the camera, which
//   the rays are moved to. Glass is not in the structure; a surface cut out
//   by its alpha hides the sky where the geometry passes draw it. That
//   share is then gathered with what the pixel gathered in the frames
//   before, found where its surface was by the motion of the picture and
//   kept where the surface is the same; the renderer copies the result and
//   the guide for the next frame before the blur.
// - blur_main, across then down: a Gaussian blur that the depth and the
//   normal stop, so that a wall is not mixed with the floor.
// - upsample_main: each pixel of the picture takes the traced pixels around
//   it that stand on its surface.
//
// The rules are those of `sky_occlusion.rs`, where they are tested.

#include "shader_interface.slang"
#include "gbuffer.slang"
#include "sampling.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(MATERIALS_BINDING, FRAME_SET)]] StructuredBuffer<MaterialRecord> materials;
[[vk::binding(GBUFFER_NORMAL_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_normal;
[[vk::binding(GBUFFER_MOTION_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_motion;
[[vk::binding(SCENE_DEPTH_BINDING, FRAME_SET)]] Texture2D<float> scene_depth;

[[vk::binding(VERTICES_BINDING, GEOMETRY_SET)]] StructuredBuffer<VertexRecord> vertices;
[[vk::binding(TEXTURES_BINDING, GEOMETRY_SET)]] Sampler2D textures[];

[[vk::binding(SKY_OCCLUSION_SCENE_BINDING, SKY_OCCLUSION_SET)]] RaytracingAccelerationStructure scene;
[[vk::binding(SKY_OCCLUSION_CUTOUTS_BINDING, SKY_OCCLUSION_SET)]] StructuredBuffer<uint2> cutouts;
[[vk::binding(SKY_OCCLUSION_CORNERS_BINDING, SKY_OCCLUSION_SET)]] StructuredBuffer<uint> corners;
[[vk::binding(SKY_OCCLUSION_GUIDE_BINDING, SKY_OCCLUSION_SET)]] [[vk::image_format("rgba16f")]]
RWTexture2D<float4> guide;
[[vk::binding(SKY_OCCLUSION_TRACED_BINDING, SKY_OCCLUSION_SET)]] [[vk::image_format("rg16f")]]
RWTexture2D<float2> traced;
[[vk::binding(SKY_OCCLUSION_BLURRED_BINDING, SKY_OCCLUSION_SET)]] [[vk::image_format("r16f")]]
RWTexture2D<float> blurred;
[[vk::binding(SKY_OCCLUSION_VISIBILITY_BINDING, SKY_OCCLUSION_SET)]] [[vk::image_format("r8")]]
RWTexture2D<float> visibility;
[[vk::binding(SKY_OCCLUSION_PREVIOUS_GUIDE_BINDING, SKY_OCCLUSION_SET)]] [[vk::image_format("rgba16f")]]
RWTexture2D<float4> previous_guide;
[[vk::binding(SKY_OCCLUSION_HISTORY_BINDING, SKY_OCCLUSION_SET)]] [[vk::image_format("rg16f")]]
RWTexture2D<float2> history;

[[vk::push_constant]] ConstantBuffer<SkyOcclusionConstants> constants;

static const float PI = 3.14159265358979;

// Depth of the far plane, at infinity, with reversed depth: where nothing
// is drawn.
static const float FAR_DEPTH = 0.0;

// Depth of the near plane with reversed depth.
static const float NEAR_DEPTH = 1.0;

// Position of the centre of a pixel within it.
static const float PIXEL_CENTRE = 0.5;

// Shortest sum of the normal and a point of the sphere taken as the
// direction of a ray, as `sky_occlusion::NORMALISABLE_LENGTH`.
static const float NORMALISABLE_LENGTH = 1e-6;

// Every ray meets every instance, as `acceleration::EVERY_RAY`.
static const uint EVERY_RAY = 0xFF;

// How much of the sky a pixel where the sky shows sees, and the distance
// the guide stores for it.
static const float WHOLE_SKY = 1.0;
static const float NO_DISTANCE = 0.0;

// Number of traced pixels around a pixel of the picture it may take from,
// and around the place a traced pixel was in the previous frame: two by
// two.
static const uint UPSAMPLE_SIDE = 2;

// The pixel of the picture a traced pixel stands on.
uint2 picture_pixel(uint2 traced_pixel)
{
    uint2 pixel = traced_pixel << SKY_OCCLUSION_RESOLUTION_SHIFT;
    return min(pixel, uint2(frame.target_width, frame.target_height) - 1);
}

// The point of the picture at `pixel` and `depth`, relative to the camera
// in the axes of the world.
float3 camera_relative(uint2 pixel, float depth)
{
    float2 ndc = (float2(pixel) + PIXEL_CENTRE) / float2(frame.target_width, frame.target_height) * 2.0 - 1.0;
    float4 point = mul(frame.camera_relative_from_clip, float4(ndc, depth, 1.0));
    return point.xyz / point.w;
}

// The unit direction from the camera through `pixel`.
float3 pixel_direction(uint2 pixel)
{
    return normalize(camera_relative(pixel, NEAR_DEPTH));
}

// The neighbour of `pixel` one pixel along `step`, and whether it is in the
// picture and shows a surface.
bool neighbour(uint2 pixel, int2 step, out float3 position)
{
    int2 other = int2(pixel) + step;
    position = float3(0.0);
    if (any(other < 0) || other.x >= int(frame.target_width) || other.y >= int(frame.target_height))
    {
        return false;
    }
    float depth = scene_depth.Load(int3(other, 0));
    position = camera_relative(uint2(other), depth);
    return depth > FAR_DEPTH;
}

// The step from `position` to the neighbour of `pixel` along `axis` on its
// side nearer in distance, the one on its surface at an edge; false when
// neither shows a surface.
bool surface_step(uint2 pixel, float3 position, int2 axis, out float3 step)
{
    float3 after;
    float3 before;
    bool has_after = neighbour(pixel, axis, after);
    bool has_before = neighbour(pixel, -axis, before);
    float distance = length(position);
    bool takes_after = has_after
        && (!has_before || abs(length(after) - distance) <= abs(length(before) - distance));
    step = takes_after ? after - position : position - before;
    return has_after || has_before;
}

// The unit normal of the surface the picture shows at `pixel`, at
// `position`, from the depth of its neighbours, facing the camera: the
// geometry the rays meet, whatever its normal map. The normal the geometry
// passes wrote when the neighbours do not tell.
float3 surface_normal(uint2 pixel, float3 position)
{
    float3 across;
    float3 down;
    float3 written = decode_normal(gbuffer_normal.Load(int3(pixel, 0)).xyz);
    if (!surface_step(pixel, position, int2(1, 0), across) || !surface_step(pixel, position, int2(0, 1), down))
    {
        return written;
    }
    float3 normal = cross(across, down);
    float normal_length = length(normal);
    if (!(normal_length > 0.0))
    {
        return written;
    }
    normal /= normal_length;
    return dot(normal, position) > 0.0 ? -normal : normal;
}

// The place of a traced pixel in the square of pixels the directions of the
// rays are shared out over, as `sky_occlusion::tile_place`.
uint tile_place(uint2 traced_pixel)
{
    uint2 inside = traced_pixel % SKY_RAY_TILE_SIDE;
    return inside.y * SKY_RAY_TILE_SIDE + inside.x;
}

// How the pattern of the square of pixels `traced_pixel` is in is turned
// around the unit square, as `sky_occlusion::tile_rotation`.
float2 tile_rotation(uint2 traced_pixel)
{
    uint2 tile = traced_pixel / SKY_RAY_TILE_SIDE;
    uint first = mixed_bits(tile.x + mixed_bits(tile.y));
    return float2(unit_share(first), unit_share(mixed_bits(first)));
}

// How far the pattern of rays is moved around the unit square from a frame
// of the cycle of the temporal anti-aliasing to the next, as
// `sky_occlusion::FRAME_SHIFT_STEP`.
static const float2 FRAME_SHIFT_STEP = float2(0.7548777, 0.5698403);

// How the pattern of rays is moved around the unit square in frame `index`
// of the cycle, as `sky_occlusion::frame_shift`: nothing in the first.
float2 frame_shift(uint index)
{
    return frac(FRAME_SHIFT_STEP * float(index % TEMPORAL_CYCLE));
}

// The point of the unit sphere a point of the unit square stands for, as
// `sky_occlusion::sphere_point`.
float3 sphere_point(float2 square)
{
    float z = 1.0 - 2.0 * square.x;
    float across = sqrt(max(1.0 - z * z, 0.0));
    float phi = 2.0 * PI * square.y;
    return float3(across * cos(phi), across * sin(phi), z);
}

// The direction of ray `ray` a traced pixel casts from a surface of unit
// `normal`, as `sky_occlusion::ray_direction`.
float3 ray_direction(float3 normal, uint2 traced_pixel, uint ray)
{
    uint tile = SKY_RAY_TILE_SIDE * SKY_RAY_TILE_SIDE;
    float2 point = frac(hammersley(ray * tile + tile_place(traced_pixel), constants.rays_per_pixel * tile)
        + tile_rotation(traced_pixel) + frame_shift(frame.temporal_index));
    float3 direction = normal + sphere_point(point);
    float direction_length = length(direction);
    return direction_length > NORMALISABLE_LENGTH ? direction / direction_length : normal;
}

// Whether the surface of the instance cut out by its alpha at `cutout` is
// drawn where a ray meets its triangle `primitive` at `barycentrics`, as
// the geometry passes cut it out.
bool is_drawn_at(uint cutout, uint primitive, float2 barycentrics)
{
    uint2 record = cutouts[cutout];
    MaterialRecord material = materials[record.x];
    uint first = record.y + primitive * 3;
    float3 weights = float3(1.0 - barycentrics.x - barycentrics.y, barycentrics.x, barycentrics.y);
    float4 uvs = float4(0.0);
    for (uint corner = 0; corner < 3; corner++)
    {
        VertexRecord vertex = vertices[corners[first + corner]];
        uvs += weights[corner] * float4(
            vertex.position_u.w, vertex.normal_v.w, asfloat(vertex.uv1_u), asfloat(vertex.uv1_v));
    }
    float2 uv = (material.flags & MATERIAL_BASE_COLOUR_UV1) != 0 ? uvs.zw : uvs.xy * material.tiling.xy;
    float alpha = material.base_colour_opacity.a;
    if (material.base_colour_map != NO_TEXTURE)
    {
        alpha *= textures[NonUniformResourceIndex(material.base_colour_map)].SampleLevel(uv, 0.0).a;
    }
    return alpha >= material.factors.w;
}

// Whether a ray from `origin` along unit `direction` meets anything within
// the distance it looks.
bool meets_something(float3 origin, float3 direction)
{
    RayDesc ray;
    ray.Origin = origin;
    ray.Direction = direction;
    ray.TMin = 0.0;
    ray.TMax = constants.tracing.x;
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

// Where the traced pixel standing on the picture pixel `pixel` stood in the
// traced images of the previous frame, in traced pixels, the centre of the
// first at 0, as `sky_occlusion::previous_place`.
float2 previous_place(uint2 pixel)
{
    float2 size = float2(frame.target_width, frame.target_height);
    float2 motion = gbuffer_motion.Load(int3(pixel, 0)).xy;
    float2 previous = ((float2(pixel) + PIXEL_CENTRE) / size + motion) * size - PIXEL_CENTRE;
    return previous / float(1u << SKY_OCCLUSION_RESOLUTION_SHIFT);
}

// Whether a traced pixel at `position` relative to the camera, on a surface
// of unit `normal`, shows the surface `kept`, the guide of the previous
// frame, stood on, as `sky_occlusion::is_same_surface`.
bool is_same_surface(float4 kept, float3 position, float3 normal)
{
    float3 before = position + constants.history.xyz;
    float distance = length(before);
    float facing = abs(dot(normal, before / distance));
    float off_plane = abs(kept.w - distance) * facing;
    return kept.w > NO_DISTANCE
        && off_plane <= constants.blur.x * distance
        && dot(kept.xyz, normal) >= constants.tracing.w;
}

// What the traced pixel standing on the picture pixel `pixel`, at
// `position` on a surface of unit `normal`, gathered in the frames before:
// how much of the sky it saw and over how many frames, from the traced
// pixels around where it was that stood on the same surface, weighed
// bilinearly; nothing where none did, or when the frame keeps no history.
float2 kept_history(uint2 pixel, float3 position, float3 normal)
{
    if ((constants.flags & SKY_HISTORY_RESTARTS) != 0)
    {
        return float2(0.0);
    }
    float2 place = previous_place(pixel);
    float2 first = floor(place);
    float2 share = place - first;
    int2 size = int2(constants.traced_width, constants.traced_height);
    float2 sum = float2(0.0);
    float total = 0.0;
    for (uint corner = 0; corner < UPSAMPLE_SIDE * UPSAMPLE_SIDE; corner++)
    {
        uint2 offset = uint2(corner % UPSAMPLE_SIDE, corner / UPSAMPLE_SIDE);
        int2 texel = int2(first) + int2(offset);
        float2 bilinear = float2(offset.x == 1 ? share.x : 1.0 - share.x, offset.y == 1 ? share.y : 1.0 - share.y);
        float weight = bilinear.x * bilinear.y;
        if (all(texel >= 0) && all(texel < size) && weight > 0.0
            && is_same_surface(previous_guide[uint2(texel)], position, normal))
        {
            sum += weight * history[uint2(texel)];
            total += weight;
        }
    }
    return total > 0.0 ? sum / total : float2(0.0);
}

// How much of the sky a traced pixel sees once the share of its rays that
// met nothing, `share`, is gathered with what it kept, and over how many
// frames, as `sky_occlusion::gathered`.
float2 gathered(float share, float2 kept)
{
    float frames = min(kept.y + 1.0, constants.history.w);
    return float2(kept.x + (share - kept.x) / frames, frames);
}

[shader("compute")]
[numthreads(SKY_OCCLUSION_GROUP_SIDE, SKY_OCCLUSION_GROUP_SIDE, 1)]
void trace_main(uint3 thread : SV_DispatchThreadID)
{
    uint2 traced_pixel = thread.xy;
    if (traced_pixel.x >= constants.traced_width || traced_pixel.y >= constants.traced_height)
    {
        return;
    }
    uint2 pixel = picture_pixel(traced_pixel);
    float depth = scene_depth.Load(int3(pixel, 0));
    if (!(depth > FAR_DEPTH))
    {
        guide[traced_pixel] = float4(0.0, 0.0, 0.0, NO_DISTANCE);
        traced[traced_pixel] = float2(WHOLE_SKY, 0.0);
        return;
    }
    float3 position = camera_relative(pixel, depth);
    float3 normal = surface_normal(pixel, position);
    float distance = length(position);
    float3 origin = constants.camera_offset.xyz + position
        + normal * (constants.tracing.y + constants.tracing.z * distance);
    uint open = 0;
    for (uint ray = 0; ray < constants.rays_per_pixel; ray++)
    {
        if (!meets_something(origin, ray_direction(normal, traced_pixel, ray)))
        {
            open++;
        }
    }
    guide[traced_pixel] = float4(normal, distance);
    float share = float(open) / float(constants.rays_per_pixel);
    traced[traced_pixel] = gathered(share, kept_history(pixel, position, normal));
}

// What a traced pixel stands on, as the blur compares it with another.
struct GuidePoint
{
    float3 position;
    float3 normal;
};

// What the traced pixel at `traced_pixel` stands on, and whether it stands
// on a surface rather than the sky.
bool guide_point(uint2 traced_pixel, out GuidePoint point)
{
    float4 stored = guide[traced_pixel];
    point.normal = stored.xyz;
    point.position = pixel_direction(picture_pixel(traced_pixel)) * stored.w;
    return stored.w > NO_DISTANCE;
}

// How much of `other` the blur mixes into `centre`, besides the Gaussian of
// their distance, as `sky_occlusion::edge_weight`.
float edge_weight(GuidePoint centre, GuidePoint other)
{
    float distance = length(centre.position);
    float off_plane = abs(dot(centre.normal, other.position - centre.position));
    float depth = saturate(1.0 - off_plane / (constants.blur.x * distance));
    float cos_threshold = constants.tracing.w;
    float turn = saturate((dot(centre.normal, other.normal) - cos_threshold) / (1.0 - cos_threshold));
    return depth * turn;
}

// The Gaussian weight of a traced pixel `offset` pixels from the centre of
// the blur, as `sky_occlusion::gaussian_weight`.
float gaussian_weight(int offset)
{
    if (offset == 0)
    {
        return 1.0;
    }
    float deviation = constants.blur.y;
    return exp(-float(offset * offset) / (2.0 * deviation * deviation));
}

// What one pass of the blur reads: the traced values across, the values
// blurred across down.
float blur_source(uint2 traced_pixel, bool down)
{
    return down ? blurred[traced_pixel] : traced[traced_pixel].x;
}

[shader("compute")]
[numthreads(SKY_OCCLUSION_GROUP_SIDE, SKY_OCCLUSION_GROUP_SIDE, 1)]
void blur_main(uint3 thread : SV_DispatchThreadID)
{
    uint2 traced_pixel = thread.xy;
    uint2 size = uint2(constants.traced_width, constants.traced_height);
    if (any(traced_pixel >= size))
    {
        return;
    }
    bool down = (constants.flags & SKY_BLUR_DOWN) != 0;
    GuidePoint centre;
    float result = blur_source(traced_pixel, down);
    if (guide_point(traced_pixel, centre))
    {
        int2 axis = down ? int2(0, 1) : int2(1, 0);
        int radius = int(constants.blur_radius);
        float sum = 0.0;
        float total = 0.0;
        for (int offset = -radius; offset <= radius; offset++)
        {
            int2 other_pixel = clamp(int2(traced_pixel) + axis * offset, int2(0), int2(size) - 1);
            GuidePoint other;
            if (guide_point(uint2(other_pixel), other))
            {
                float weight = gaussian_weight(offset) * edge_weight(centre, other);
                sum += weight * blur_source(uint2(other_pixel), down);
                total += weight;
            }
        }
        result = total > 0.0 ? sum / total : result;
    }
    if (down)
    {
        traced[traced_pixel] = float2(result, 0.0);
    }
    else
    {
        blurred[traced_pixel] = result;
    }
}

[shader("compute")]
[numthreads(SKY_OCCLUSION_GROUP_SIDE, SKY_OCCLUSION_GROUP_SIDE, 1)]
void upsample_main(uint3 thread : SV_DispatchThreadID)
{
    uint2 pixel = thread.xy;
    if (pixel.x >= frame.target_width || pixel.y >= frame.target_height)
    {
        return;
    }
    float depth = scene_depth.Load(int3(pixel, 0));
    if (!(depth > FAR_DEPTH))
    {
        visibility[pixel] = WHOLE_SKY;
        return;
    }
    GuidePoint here;
    here.position = camera_relative(pixel, depth);
    here.normal = surface_normal(pixel, here.position);
    float distance = length(here.position);
    uint2 base = pixel >> SKY_OCCLUSION_RESOLUTION_SHIFT;
    float2 share = float2(pixel - (base << SKY_OCCLUSION_RESOLUTION_SHIFT))
        / float(1u << SKY_OCCLUSION_RESOLUTION_SHIFT);
    uint2 last = uint2(constants.traced_width, constants.traced_height) - 1;
    float sum = 0.0;
    float total = 0.0;
    float nearest = WHOLE_SKY;
    // Negative until a traced pixel on a surface is found.
    float nearest_gap = -1.0;
    for (uint corner = 0; corner < UPSAMPLE_SIDE * UPSAMPLE_SIDE; corner++)
    {
        uint2 offset = uint2(corner % UPSAMPLE_SIDE, corner / UPSAMPLE_SIDE);
        uint2 traced_pixel = min(base + offset, last);
        GuidePoint other;
        if (!guide_point(traced_pixel, other))
        {
            continue;
        }
        float value = traced[traced_pixel].x;
        float2 bilinear = float2(offset.x == 1 ? share.x : 1.0 - share.x, offset.y == 1 ? share.y : 1.0 - share.y);
        float weight = bilinear.x * bilinear.y * edge_weight(here, other);
        sum += weight * value;
        total += weight;
        float gap = abs(length(other.position) - distance);
        if (nearest_gap < 0.0 || gap < nearest_gap)
        {
            nearest_gap = gap;
            nearest = value;
        }
    }
    visibility[pixel] = total > constants.blur.z ? sum / total : nearest;
}
