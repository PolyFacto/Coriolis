// How far and how brightly a point or spot light shines, shared by the
// passes that light surfaces, those that list the lights and the rays of
// the probes of indirect light. The file that includes this one declares
// `frame`, the values of the frame. The rules are those of `shading.rs`,
// `lights.rs` and `light_grid.rs`, where they are tested.

// Smallest square of the distance to a light a direction towards it is
// worked out from, in square metres.
static const float SMALLEST_LIGHT_DISTANCE_SQUARED = 1e-12;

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

// Whether a light reaches the point at `relative`, relative to what the
// light is placed from, with the unit vector towards it and the illuminance
// it gives the point facing it, in lux, not pre-exposed, as
// `Light::illuminance_at`.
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
    illuminance = light.intensity.rgb * distance_falloff(distance_squared, radius) * cone;
    return true;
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
