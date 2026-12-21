// Fills the light grid of a frame, one thread per cell: the point and spot
// lights that may reach the cell, the nearest first, as many as it has
// room for; those it has no room for are counted. A light is listed when
// its sphere of influence is on the inner side of every plane of the cell,
// or beyond it by less than its radius, and for a spot when its cone may
// reach the ball around the cell, after Bart Wronski's "Cull that cone!"
// (2017). The test is conservative: a light that reaches a cell is always
// listed. The rules are those of `light_grid.rs`, where they are tested.

#include "shader_interface.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(COUNTERS_BINDING, FRAME_SET)]] RWStructuredBuffer<uint> counters;
[[vk::binding(LIGHTS_BINDING, FRAME_SET)]] StructuredBuffer<LightRecord> lights;
[[vk::binding(LIGHT_GRID_BINDING, FRAME_SET)]] RWStructuredBuffer<uint> light_grid;

#include "light_grid.slang"

// Depth of the near plane in clip space: depth is reversed.
static const float NEAR_CLIP_DEPTH = 1.0;

// Number of corners of a tile, and of either end of a cell.
static const uint TILE_CORNERS = 4;

// Number of planes that bound a cell whose slice ends: the four sides of
// its tile, then its near and far depths.
static const uint CELL_PLANE_COUNT = 6;

// The planes that bound a cell, each a unit vector that points inside then
// the distance of the camera from it, positions relative to the camera, and
// a ball around it, its centre then its radius, the radius below zero when
// the cell has no far end.
struct CellBounds
{
    float4 planes[CELL_PLANE_COUNT];
    uint plane_count;
    float4 ball;
};

// The direction from the camera through a point of the picture, in pixels
// from its top left corner, scaled to lie one metre ahead.
float3 direction_through(float2 pixel)
{
    float2 ndc = pixel / float2(frame.target_width, frame.target_height) * 2.0 - 1.0;
    float4 point = mul(frame.camera_relative_from_clip, float4(ndc, NEAR_CLIP_DEPTH, 1.0));
    float3 on_near = point.xyz / point.w;
    return on_near / dot(on_near, frame.camera_forward.xyz);
}

// The bounds of a cell, as `GridView::cell_bounds`.
CellBounds cell_bounds(uint2 tile, uint slice)
{
    uint2 top_left = tile * LIGHT_TILE_PIXELS;
    uint2 bottom_right = min(top_left + LIGHT_TILE_PIXELS, uint2(frame.target_width, frame.target_height));
    float3 corners[TILE_CORNERS] = {
        direction_through(float2(top_left)),
        direction_through(float2(bottom_right.x, top_left.y)),
        direction_through(float2(bottom_right)),
        direction_through(float2(top_left.x, bottom_right.y)),
    };
    float3 middle = corners[0] + corners[1] + corners[2] + corners[3];
    CellBounds bounds;
    for (uint side = 0; side < TILE_CORNERS; side++)
    {
        float3 normal = cross(corners[side], corners[(side + 1) % TILE_CORNERS]);
        float length_squared = dot(normal, normal);
        normal = length_squared > 0.0 ? normal * rsqrt(length_squared) : float3(0.0);
        bounds.planes[side] = float4(dot(normal, middle) < 0.0 ? -normal : normal, 0.0);
    }
    float near = light_slice_start(slice);
    float3 forward = frame.camera_forward.xyz;
    bounds.planes[TILE_CORNERS] = float4(forward, -near);
    if (slice + 1 >= LIGHT_GRID_SLICES)
    {
        bounds.plane_count = CELL_PLANE_COUNT - 1;
        bounds.planes[TILE_CORNERS + 1] = float4(0.0);
        bounds.ball = float4(0.0, 0.0, 0.0, -1.0);
        return bounds;
    }
    float far = light_slice_start(slice + 1);
    bounds.planes[TILE_CORNERS + 1] = float4(-forward, far);
    bounds.plane_count = CELL_PLANE_COUNT;
    float3 centre = middle * ((near + far) / float(2 * TILE_CORNERS));
    float radius = 0.0;
    for (uint corner = 0; corner < TILE_CORNERS; corner++)
    {
        radius = max(radius, distance(corners[corner] * near, centre));
        radius = max(radius, distance(corners[corner] * far, centre));
    }
    bounds.ball = float4(centre, radius);
    return bounds;
}

// Whether the cone of a spot, cut at its radius, misses a ball, as
// `light_grid::cone_misses`.
bool cone_misses(LightRecord light, float4 ball)
{
    float cos_outer = light.direction_cone.w;
    float sin_outer = sqrt(max(1.0 - cos_outer * cos_outer, 0.0));
    float3 offset = ball.xyz - light.position_radius.xyz;
    float along = dot(offset, light.direction_cone.xyz);
    float across = sqrt(max(dot(offset, offset) - along * along, 0.0));
    bool beside = cos_outer * across - along * sin_outer > ball.w;
    bool beyond = along > ball.w + light.position_radius.w;
    bool behind = along < -ball.w;
    return beside || beyond || behind;
}

// Whether the grid lists a light in a cell, as `light_grid::touches`.
bool touches(LightRecord light, CellBounds bounds)
{
    float3 centre = light.position_radius.xyz;
    float radius = light.position_radius.w;
    for (uint place = 0; place < bounds.plane_count; place++)
    {
        if (dot(bounds.planes[place].xyz, centre) + bounds.planes[place].w < -radius)
        {
            return false;
        }
    }
    bool is_spot = (light.flags & LIGHT_IS_SPOT) != 0;
    return !is_spot || bounds.ball.w < 0.0 || !cone_misses(light, bounds.ball);
}

[shader("compute")]
[numthreads(LIGHT_GRID_GROUP_SIZE, 1, 1)]
void light_grid_main(uint3 thread : SV_DispatchThreadID)
{
    uint2 tiles = light_grid_tiles();
    uint cell = thread.x;
    if (cell >= tiles.x * tiles.y * LIGHT_GRID_SLICES)
    {
        return;
    }
    uint2 tile = uint2(cell % tiles.x, (cell / tiles.x) % tiles.y);
    uint slice = cell / (tiles.x * tiles.y);
    CellBounds bounds = cell_bounds(tile, slice);
    uint start = cell * LIGHT_CELL_WORDS;
    uint listed = 0;
    uint touching = 0;
    for (uint place = 0; place < frame.light_count; place++)
    {
        if (!touches(lights[place], bounds))
        {
            continue;
        }
        if (listed < MAX_LIGHTS_PER_CELL)
        {
            light_grid[start + 1 + listed] = place;
            listed++;
        }
        touching++;
    }
    light_grid[start] = listed;
    if (frame.counts_culling != 0)
    {
        InterlockedMax(counters[COUNTER_MOST_LIGHTS_IN_CELL], touching);
        if (touching > listed)
        {
            InterlockedAdd(counters[COUNTER_LIGHTS_LEFT_OUT], touching - listed);
        }
    }
}
