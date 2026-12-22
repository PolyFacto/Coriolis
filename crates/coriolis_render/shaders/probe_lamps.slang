// The point and spot lights that bounce through the probes of indirect
// light: every light that shines around the camera, whatever it looks at,
// listed by nested grids of cells laid over the world, so that a ray that
// meets a surface anywhere reads only those that may reach it. Included by
// `probes.slang`, which declares `probe_uniforms`, `counters`, `lamps`
// and `lamp_cells`. The rules are those of `probe_lamps.rs`, where they
// are tested.

#include "light_rules.slang"

// Number of cells of a grid.
static const uint LAMP_CELLS_PER_GRID = LAMP_CELLS_ACROSS * LAMP_CELLS_ACROSS * LAMP_CELLS_HIGH;

// Number of cells of a grid along each axis.
static const int3 LAMP_CELL_COUNTS = int3(LAMP_CELLS_ACROSS, LAMP_CELLS_ACROSS, LAMP_CELLS_HIGH);

// What stands for no cell: the point is beyond every grid.
static const uint NO_LAMP_CELL = 0xFFFFFFFF;

// How near a light, along the axis its shadow map measures depth on, nothing
// casts a shadow, as `light_shadows::LIGHT_SHADOW_NEAR`: the bulb or the
// lens that stands around a light does not hold it back.
static const float LAMP_SHADOW_NEAR = 0.1;

// The cell of the finest grid that holds `point`, relative to the anchor,
// as `probe_lamps::lamp_cell`.
uint lamp_cell(float3 point)
{
    for (uint grid = 0; grid < LAMP_GRID_COUNT; grid++)
    {
        float4 placed = probe_uniforms.lamp_grids[grid];
        int3 inside = int3(floor(point / placed.w)) - int3(placed.xyz);
        if (all(inside >= 0) && all(inside < LAMP_CELL_COUNTS))
        {
            uint3 place = uint3(inside);
            return grid * LAMP_CELLS_PER_GRID
                + place.x + LAMP_CELLS_ACROSS * (place.y + LAMP_CELLS_ACROSS * place.z);
        }
    }
    return NO_LAMP_CELL;
}

// Whether the light of `lamp` may reach the cube of side `side` whose
// lowest corner is `low`, relative to the anchor, as
// `probe_lamps::may_reach`.
bool may_reach(LightRecord lamp, float3 low, float side)
{
    float3 centre = lamp.position_radius.xyz;
    float3 beyond = centre - clamp(centre, low, low + side);
    float radius = lamp.position_radius.w;
    if (dot(beyond, beyond) > radius * radius)
    {
        return false;
    }
    float4 ball = float4(low + side * 0.5, side * CELL_HALF_DIAGONAL);
    return (lamp.flags & LIGHT_IS_SPOT) == 0 || !cone_misses(lamp, ball);
}

// Lists in cell `cell` the lights that may reach it, the nearest the camera
// first, and counts those it has no room for.
void list_lamps(uint cell)
{
    float4 placed = probe_uniforms.lamp_grids[cell / LAMP_CELLS_PER_GRID];
    uint inside = cell % LAMP_CELLS_PER_GRID;
    float3 place = float3(
        inside % LAMP_CELLS_ACROSS,
        inside / LAMP_CELLS_ACROSS % LAMP_CELLS_ACROSS,
        inside / (LAMP_CELLS_ACROSS * LAMP_CELLS_ACROSS));
    float3 low = (placed.xyz + place) * placed.w;
    uint start = cell * LIGHT_CELL_WORDS;
    uint listed = 0;
    uint left_out = 0;
    for (uint lamp = 0; lamp < probe_uniforms.lamp_count; lamp++)
    {
        if (!may_reach(lamps[lamp], low, placed.w))
        {
            continue;
        }
        if (listed < MAX_LIGHTS_PER_CELL)
        {
            lamp_cells[start + 1 + listed] = lamp;
            listed++;
        }
        else
        {
            left_out++;
        }
    }
    lamp_cells[start] = listed;
    if (frame.counts_culling != 0 && left_out > 0)
    {
        InterlockedAdd(counters[COUNTER_PROBE_LAMPS_LEFT_OUT], left_out);
    }
}

// How far from a point `distance` metres from `lamp`, unit `to_lamp`
// towards it, something may stand in its light, as
// `probe_lamps::shadow_reach`: up to where the near plane of its shadow map
// would be.
float shadow_reach(LightRecord lamp, float3 to_lamp, float distance)
{
    float3 size = abs(to_lamp);
    float ahead = (lamp.flags & LIGHT_IS_SPOT) != 0
        ? dot(-to_lamp, lamp.direction_cone.xyz)
        : max(size.x, max(size.y, size.z));
    return max(distance - LAMP_SHADOW_NEAR / ahead, 0.0);
}
