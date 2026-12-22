// The light of the sky and of what bounces, read from the probes of
// indirect light, as Unreal's Volumetric Lightmap would read it if it were
// computed again all the time, close to NVIDIA's Dynamic Diffuse Global
// Illumination: nested grids of probes around the camera, each holding on
// octahedral maps the light it receives from every direction and how far
// it sees in every direction. A point reads the eight probes of its cell,
// each weighed by how near it stands, by how much it faces the surface and
// by whether it can see the point at all, so that a probe behind a wall
// weighs nothing. The finest grid that holds the point gives its light,
// blended into the next one near its edges; beyond the last, and where no
// probe gives light, the sky's harmonics give it, as before the probes.
//
// The file that includes this one declares `frame`, the values of the
// frame, `sky_harmonics`, the spherical harmonics of the sky,
// `probe_uniforms`, the values of the probes, `probe_irradiance`,
// `probe_distance`, `probe_seen` and `probe_open_sky`, their maps, and
// `probe_records`, their records.
// What it returns is not pre-exposed, unless it says so.
//
// The rules are those of `probes.rs`, where they are tested.

#include "harmonics.slang"

// How wide the band near the edge of a grid where its light is blended
// into the next grid's is, in cells of the grid, as `probes::BLEND_CELLS`.
static const float PROBE_BLEND_CELLS = 2.0;

// What the weight of a probe by how much it faces the surface never falls
// below, as `probes::WRAP_FLOOR`.
static const float PROBE_WRAP_FLOOR = 0.2;

// The smallest weight a probe keeps for whether it sees the point, as
// `probes::MIN_VISIBILITY`.
static const float PROBE_MIN_VISIBILITY = 0.05;

// Below this weight a probe's weight falls faster, so that probes that
// barely reach a point do not tint it, as `probes::CRUSH_THRESHOLD`.
static const float PROBE_CRUSH_THRESHOLD = 0.2;

// The exponent of the visibility test of a probe, as
// `probes::VISIBILITY_EXPONENT`.
static const float PROBE_VISIBILITY_EXPONENT = 3.0;

// Smallest sum of the weights of the probes of a cell that counts as light.
static const float PROBE_MIN_WEIGHT_SUM = 1e-4;

// Shortest distance from a probe whose direction is taken, in metres.
static const float PROBE_MIN_DISTANCE = 1e-4;

// Smallest light of the sky a surface sees for its share to be worked out.
static const float PROBE_MIN_SKY_LIGHT = 1e-6;

// The weights of red, green and blue in luminance, Rec. 709.
static const float3 LUMINANCE_WEIGHTS = float3(0.2126, 0.7152, 0.0722);

// The corners of a cell.
static const uint CELL_CORNERS = 8;

// Where the probe of a cell stands in it, in cells, as
// `probes::LATTICE_SHIFT`: halfway along each axis, so that floors and
// walls built on whole metres never run through the probes.
static const float PROBE_LATTICE_SHIFT = 0.5;

// The light a white Lambert surface of unit `normal` reflects from the sky,
// from its spherical harmonics, pre-exposed as they are.
float3 sky_irradiance(float3 normal)
{
    float harmonics[SKY_IRRADIANCE_COEFFICIENTS];
    harmonic_polynomials(normal, harmonics);
    float3 sum = float3(0.0);
    for (uint place = 0; place < SKY_IRRADIANCE_COEFFICIENTS; place++)
    {
        sum += sky_harmonics[place].rgb * harmonics[place];
    }
    return max(sum, 0.0);
}

// Number of probes of a grid along each axis.
int3 probe_counts()
{
    return int3(probe_uniforms.probes_x, probe_uniforms.probes_y, probe_uniforms.probes_z);
}

// Number of probes of a grid.
uint probes_per_grid()
{
    return probe_uniforms.probes_x * probe_uniforms.probes_y * probe_uniforms.probes_z;
}

// The distance between the probes of grid `grid`, in metres.
float grid_spacing(uint grid)
{
    return probe_uniforms.grid_origins[grid].w;
}

// The cell of the world the first probe of grid `grid` stands at.
int3 grid_origin(uint grid)
{
    return int3(probe_uniforms.grid_origins[grid].xyz);
}

// `value` wrapped into 0..`count`, as `probes::wrapped`. The remainder of
// a negative integer is worked out through a floor in floats rather than
// with `%`: on the owner's NVIDIA driver the signed remainder of a negative
// number came out wrong, which mapped the cells of the probes to the wrong
// places. The cells of a map are far within what a float holds exactly.
int3 wrapped(int3 value, int3 count)
{
    int3 below = int3(floor(float3(value) / float3(count)));
    return value - below * count;
}

// The place in its grid of the probe that stands at `cell`, as
// `probes::slot_of_cell`: the grid scrolls over its probes as it follows
// the camera, so that a probe keeps its place while it stays in the grid.
uint slot_of_cell(int3 cell)
{
    int3 counts = probe_counts();
    int3 inside = wrapped(cell, counts);
    return uint(inside.x + counts.x * (inside.y + counts.y * inside.z));
}

// Where the probe at `slot` stands along each axis of its grid's probes.
int3 slot_coordinates(uint slot)
{
    int3 counts = probe_counts();
    int along_x = int(slot) % counts.x;
    int rest = int(slot) / counts.x;
    return int3(along_x, rest % counts.y, rest / counts.y);
}

// The cell of the world the probe at `slot` of grid `grid` stands at, as
// `probes::cell_of_slot`.
int3 cell_of_slot(uint grid, uint slot)
{
    int3 origin = grid_origin(grid);
    return origin + wrapped(slot_coordinates(slot) - origin, probe_counts());
}

// The place of the record of the probe at `slot` of grid `grid`.
uint record_place(uint grid, uint slot)
{
    return grid * probes_per_grid() + slot;
}

// Where the probe of `record`, at `cell` of grid `grid`, stands in the
// world: its point of the lattice, moved clear of what is near it.
float3 probe_position(uint grid, int3 cell, ProbeRecord record)
{
    return (float3(cell) + PROBE_LATTICE_SHIFT) * grid_spacing(grid) + record.offset_time.xyz;
}

// Where `position` in the world stands in grid `grid`, in its cells from
// its first probe.
float3 lattice_coordinates(uint grid, float3 position)
{
    return position / grid_spacing(grid) - PROBE_LATTICE_SHIFT - float3(grid_origin(grid));
}

// Sign of each component, 1 for zero.
float2 sign_not_zero(float2 value)
{
    return float2(value.x >= 0.0 ? 1.0 : -1.0, value.y >= 0.0 ? 1.0 : -1.0);
}

// The point from -1 to 1 of the octahedral map that stands for unit
// `direction`, as `probes::octahedral`.
float2 octahedral(float3 direction)
{
    float2 point = direction.xy / (abs(direction.x) + abs(direction.y) + abs(direction.z));
    return direction.z < 0.0 ? (1.0 - abs(point.yx)) * sign_not_zero(point) : point;
}

// The unit direction the point from -1 to 1 of the octahedral map stands
// for, as `probes::octahedral_direction`.
float3 octahedral_direction(float2 point)
{
    float3 direction = float3(point, 1.0 - abs(point.x) - abs(point.y));
    if (direction.z < 0.0)
    {
        direction.xy = (1.0 - abs(direction.yx)) * sign_not_zero(direction.xy);
    }
    return normalize(direction);
}

// The texel where the tile of the probe at `slot` starts in its layer of
// the maps, its border included, for maps of `side` texels, as
// `probes::tile_origin`: one layer per grid and height, the tiles of the
// probes of a layer side by side along X and Y.
int2 tile_origin(uint slot, uint side)
{
    int3 along = slot_coordinates(slot);
    return along.xy * int(side + 2 * PROBE_BORDER);
}

// The layer of the maps of the probe at `slot` of grid `grid`.
uint tile_layer(uint grid, uint slot)
{
    return grid * probe_uniforms.probes_z + uint(slot_coordinates(slot).z);
}

// The size in texels of a layer of the maps of `side` texels.
float2 atlas_size(uint side)
{
    float tile = float(side + 2 * PROBE_BORDER);
    return float2(probe_counts().xy) * tile;
}

// Where unit `direction` reads the map of `side` texels of the probe at
// `slot` of grid `grid`: from 0 to 1 across its layer, then the layer.
float3 atlas_point(uint grid, uint slot, float3 direction, uint side)
{
    float2 texel = float2(tile_origin(slot, side)) + float(PROBE_BORDER)
        + (octahedral(direction) * 0.5 + 0.5) * float(side);
    return float3(texel / atlas_size(side), float(tile_layer(grid, slot)));
}

// The weight of a probe by how much it faces the surface: its direction
// from the point against the normal, wrapped, as `probes::wrap_weight`.
float wrap_weight(float3 to_probe, float3 normal)
{
    float wrap = (dot(to_probe, normal) + 1.0) * 0.5;
    return wrap * wrap + PROBE_WRAP_FLOOR;
}

// The weight of a probe by whether it sees a point `distance` away, from
// the mean and the mean square of how far it sees that way, Chebyshev's
// bound as Dynamic Diffuse Global Illumination: 1 when the point is no
// farther than what it sees, less the farther it lies behind it, as
// `probes::visibility_weight`.
float visibility_weight(float distance, float2 moments)
{
    if (distance <= moments.x)
    {
        return 1.0;
    }
    float variance = abs(moments.x * moments.x - moments.y);
    float beyond = distance - moments.x;
    float bound = variance / (variance + beyond * beyond);
    return max(bound * bound * bound, PROBE_MIN_VISIBILITY);
}

// A weight below the crush threshold made smaller still, as
// `probes::crushed`.
float crushed(float weight)
{
    return weight < PROBE_CRUSH_THRESHOLD
        ? weight * weight * weight / (PROBE_CRUSH_THRESHOLD * PROBE_CRUSH_THRESHOLD)
        : weight;
}

// What a point reads of the probes besides its light, for its reflection:
// nothing unless `is_read`; otherwise what they see along unit `direction`,
// unless `roughness`, as `probes::reflection_roughness`, is 1: a surface that
// rough reflects the light they give it.
struct ReflectionRead
{
    bool is_read;
    float3 direction;
    float roughness;
};

// The reading of a point that reflects nothing.
ReflectionRead no_reflection()
{
    return { false, float3(0.0), 0.0 };
}

// What the probes give a point, not pre-exposed: the light a white Lambert
// surface there reflects and the share of the directions it comes from that
// are open sky; the light of the surfaces they see along its reflection and
// the share of open sky there.
struct ProbeSum
{
    float3 light;
    float light_sky;
    float3 seen;
    float open_sky;
};

// Nothing.
ProbeSum no_probe_sum()
{
    return { float3(0.0), 0.0, float3(0.0), 0.0 };
}

// `sum` with `share` of `added`.
ProbeSum added_share(ProbeSum sum, ProbeSum added, float share)
{
    return {
        sum.light + added.light * share,
        sum.light_sky + added.light_sky * share,
        sum.seen + added.seen * share,
        sum.open_sky + added.open_sky * share,
    };
}

// What the probe at `slot` of grid `grid` holds for a surface of unit
// `normal` that reads `reflection`.
ProbeSum probe_held(uint grid, uint slot, float3 normal, ReflectionRead reflection)
{
    ProbeSum held = no_probe_sum();
    float4 light = probe_irradiance.SampleLevel(atlas_point(grid, slot, normal, PROBE_IRRADIANCE_SIDE), 0.0);
    held.light = light.rgb;
    held.light_sky = light.a;
    if (reflection.is_read && reflection.roughness < 1.0)
    {
        float3 point = atlas_point(grid, slot, reflection.direction, PROBE_DISTANCE_SIDE);
        held.seen = probe_seen.SampleLevel(point, 0.0).rgb;
        held.open_sky = probe_open_sky.SampleLevel(point, 0.0).r;
    }
    return held;
}

// What the probes of grid `grid` give a surface of unit `normal` at
// `position`, seen towards `to_viewer`, that reads `reflection`: nothing
// where none of them sees it, so that what the probes do not see stays
// dark.
ProbeSum grid_light(uint grid, float3 position, float3 normal, float3 to_viewer, ReflectionRead reflection)
{
    float spacing = grid_spacing(grid);
    float3 biased = position
        + (normal * probe_uniforms.biases.x + to_viewer * probe_uniforms.biases.y) * spacing;
    float3 local = lattice_coordinates(grid, biased);
    int3 base = int3(floor(local));
    float3 along = local - float3(base);
    ProbeSum sum = no_probe_sum();
    float weight_sum = 0.0;
    for (uint corner = 0; corner < CELL_CORNERS; corner++)
    {
        int3 step = int3(corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
        int3 cell = grid_origin(grid) + base + step;
        uint slot = slot_of_cell(cell);
        ProbeRecord record = probe_records[record_place(grid, slot)];
        if (record.state != PROBE_ACTIVE)
        {
            continue;
        }
        float3 probe = probe_position(grid, cell, record);
        float3 to_probe = normalize(probe - position);
        float3 from_probe = biased - probe;
        float distance = length(from_probe);
        float2 moments = probe_distance.SampleLevel(
            atlas_point(grid, slot, from_probe / max(distance, PROBE_MIN_DISTANCE), PROBE_DISTANCE_SIDE), 0.0).rg;
        float3 trilinear = lerp(1.0 - along, along, float3(step));
        float weight = crushed(max(wrap_weight(to_probe, normal) * visibility_weight(distance, moments), 0.0));
        weight *= trilinear.x * trilinear.y * trilinear.z;
        sum = added_share(sum, probe_held(grid, slot, normal, reflection), weight);
        weight_sum += weight;
    }
    return added_share(no_probe_sum(), sum, weight_sum > PROBE_MIN_WEIGHT_SUM ? 1.0 / weight_sum : 0.0);
}

// How far `position` stands inside grid `grid`, in its cells, from the
// nearest of its edges where a cell still has eight probes: below zero
// outside it.
float grid_margin(uint grid, float3 position)
{
    float3 local = lattice_coordinates(grid, position);
    float3 last = float3(probe_counts() - 1);
    float3 margins = min(local, last - local);
    return min(margins.x, min(margins.y, margins.z));
}

// What the probes give a surface of unit `normal` at `position` in the
// world, seen towards `to_viewer`, that reads `reflection`; `left` is the
// share of it they do not give: each grid that holds the point gives its
// share, the finest first, blended into the next near its edges, dark
// where none of its probes sees the point; the sky's harmonics give the
// rest, beyond the last grid. A point no probe of a grid that holds it
// sees, as one hidden inside a wall or a closed room, is not lit by the
// open sky: the light would leak in.
ProbeSum probe_light(
    float3 position, float3 normal, float3 to_viewer, ReflectionRead reflection, out float left)
{
    ProbeSum sum = no_probe_sum();
    left = 1.0;
    for (uint grid = 0; grid < probe_uniforms.grid_count && left > 0.0; grid++)
    {
        float margin = grid_margin(grid, position);
        if (margin < 0.0)
        {
            continue;
        }
        float share = saturate(margin / PROBE_BLEND_CELLS) * left;
        sum = added_share(sum, grid_light(grid, position, normal, to_viewer, reflection), share);
        left -= share;
    }
    return sum;
}

// The light the sky and what bounces give a white Lambert surface of unit
// `normal` at `position` in the world, seen towards `to_viewer`, not
// pre-exposed: the probes', the sky's harmonics beyond their grids, or the
// harmonics alone while the probes are off.
float3 absolute_indirect_irradiance(float3 position, float3 normal, float3 to_viewer)
{
    float3 sky_light = sky_irradiance(normal) / frame.pre_exposure;
    if ((probe_uniforms.flags & PROBES_ENABLED) == 0)
    {
        return sky_light;
    }
    float left;
    ProbeSum probes = probe_light(position, normal, to_viewer, no_reflection(), left);
    return probes.light + sky_light * left;
}

// The same, pre-exposed, as the passes that light surfaces add it.
float3 indirect_irradiance(float3 position, float3 normal, float3 to_viewer)
{
    return absolute_indirect_irradiance(position, normal, to_viewer) * frame.pre_exposure;
}

// How much of the reflection of the sky a surface of unit `normal` that
// receives `irradiance` of indirect light sees, from 0 to 1: the share of
// the light of the open sky that reaches it, as `probes::sky_share`: while
// the probes give no reflection, a surface they find in the dark reflects as
// little of the sky.
float sky_reflection_share(float3 normal, float3 irradiance)
{
    float open_sky = dot(sky_irradiance(normal), LUMINANCE_WEIGHTS);
    return open_sky > PROBE_MIN_SKY_LIGHT ? saturate(dot(irradiance, LUMINANCE_WEIGHTS) / open_sky) : 1.0;
}
