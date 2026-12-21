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
#include "light_shadows.slang"

[[vk::binding(LIGHTS_BINDING, FRAME_SET)]] StructuredBuffer<LightRecord> lights;
[[vk::binding(LIGHT_GRID_BINDING, FRAME_SET)]] StructuredBuffer<uint> light_grid;

// Smallest square of the distance to a light a direction towards it is
// worked out from, in square metres.
static const float SMALLEST_LIGHT_DISTANCE_SQUARED = 1e-12;

// The sine of the angular radius of a point or spot light: they have no
// size.
static const float POINT_SOURCE_SIN_RADIUS = 0.0;

// The illuminance a light of one candela gives at a distance whose square
// is `distance_squared`, as `shading::distance_falloff`: the inverse
// square, windowed to nothing at the attenuation radius `radius`.
float distance_falloff(float distance_squared, float radius)
{
    float ratio_squared = distance_squared / (radius * radius);
    float window = saturate(1.0 - ratio_squared * ratio_squared);
    return window * window / (distance_squared + frame.light_grid.z);
}

// The share of the light of a spot that leaves it at an angle of cosine
// `cos_angle` from where it points, as `shading::spot_cone`.
float spot_cone(float cos_angle, float cos_outer, float cone_scale)
{
    float share = saturate((cos_angle - cos_outer) * cone_scale);
    return share * share;
}

// Whether a light reaches a point at `relative` to the camera, with the
// unit vector towards it and the illuminance it gives the point facing it,
// pre-exposed, as `Light::illuminance_at`.
bool light_reaches(LightRecord light, float3 relative, out float3 to_light, out float3 illuminance)
{
    float3 offset = light.position_radius.xyz - relative;
    float distance_squared = dot(offset, offset);
    float radius = light.position_radius.w;
    to_light = offset * rsqrt(max(distance_squared, SMALLEST_LIGHT_DISTANCE_SQUARED));
    illuminance = float3(0.0);
    if (distance_squared >= radius * radius)
    {
        return false;
    }
    float cone = 1.0;
    if ((light.flags & LIGHT_IS_SPOT) != 0)
    {
        cone = spot_cone(dot(-to_light, light.direction_cone.xyz), light.direction_cone.w, light.cone_scale);
        if (cone <= 0.0)
        {
            return false;
        }
    }
    illuminance = light.intensity.rgb * distance_falloff(distance_squared, radius) * cone * frame.pre_exposure;
    return true;
}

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
