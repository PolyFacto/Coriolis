// Point and spot lights as the passes that light surfaces read them: the
// deferred lighting pass of `deferred.slang` and the pass of
// `clusters.slang` that draws what is seen through. Included at the end of
// `lighting.slang`, whose rules of light they share with the sun and the
// moon, as lights of no size. A pixel reads only the lights its cell of the
// light grid lists, which `light_culling.slang` filled; a frame without
// lights reads nothing. The rules of their light are those of `shading.rs`
// and `lights.rs`, where they are tested. A light that casts a shadow in
// the frame is darkened by it, as `light_shadows.slang` reads it.

#include "light_grid.slang"
#include "light_rules.slang"
#include "light_shadows.slang"

[[vk::binding(LIGHTS_BINDING, FRAME_SET)]] StructuredBuffer<LightRecord> lights;
[[vk::binding(LIGHT_GRID_BINDING, FRAME_SET)]] StructuredBuffer<uint> light_grid;

// The sine of the angular radius of a point or spot light: they have no
// size.
static const float POINT_SOURCE_SIN_RADIUS = 0.0;

// The place of the first word of the cell of the light grid that holds a
// point at `relative` to the camera, seen at `pixel`.
uint light_cell_of(float3 relative, float2 pixel)
{
    return light_cell_start(pixel, dot(relative, frame.camera_forward.xyz));
}

// The light a surface at `relative` to the camera, seen at `pixel`,
// reflects towards the viewer from the point and spot lights of its cell,
// by the rules of the sun's; for a leaf of subsurface colour `subsurface`,
// with the light it lets through from those behind it.
float3 point_lights(Surface surface, float3 to_viewer, float3 relative, float2 pixel, bool is_leaf, float3 subsurface)
{
    float3 sum = float3(0.0);
    if (frame.light_count == 0)
    {
        return sum;
    }
    uint start = light_cell_of(relative, pixel);
    uint count = light_grid[start];
    for (uint entry = 1; entry <= count; entry++)
    {
        LightRecord light = lights[light_grid[start + entry]];
        float3 to_light;
        float3 illuminance;
        if (!light_reaches(light, relative, to_light, illuminance))
        {
            continue;
        }
        illuminance *= frame.pre_exposure;
        illuminance *= light_shadow(light, relative, surface.normal, pixel);
        float3 received = direct_light(surface, to_viewer, to_light, illuminance, POINT_SOURCE_SIN_RADIUS);
        if (is_leaf)
        {
            received += foliage_transmission(surface.normal, to_viewer, to_light, illuminance, subsurface);
        }
        sum += received;
    }
    return sum;
}

// How many point and spot lights reach a point at `relative` to the
// camera, seen at `pixel`: what the light complexity view shows.
uint lights_reaching(float3 relative, float2 pixel)
{
    if (frame.light_count == 0)
    {
        return 0;
    }
    uint start = light_cell_of(relative, pixel);
    uint count = light_grid[start];
    uint reaching = 0;
    for (uint entry = 1; entry <= count; entry++)
    {
        float3 to_light;
        float3 illuminance;
        if (light_reaches(lights[light_grid[start + entry]], relative, to_light, illuminance))
        {
            reaching++;
        }
    }
    return reaching;
}
