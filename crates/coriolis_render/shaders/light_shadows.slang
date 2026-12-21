// The shadows of point and spot lights as the passes that light surfaces
// read them: included by `lights.slang`, after `shadow.slang`, whose filter
// they share with the sun.
//
// A spot's shadow is one map, a square perspective view along its axis; a
// point light's is a cube of six, read along the direction from the light.
// Depth is reversed: the near plane is at 1 and infinity at 0, so that the
// depth a map holds at a distance d ahead of the light is near / d. As for
// the sun, the point read is first pushed out of its surface, towards the
// light, by the normal bias, and its depth towards the light by the depth
// bias, both in texels of the light's map, a texel being wider the farther
// from the light; then a disc of comparisons, the same as the sun's, reads
// the map over the radius of the filter, in those texels. A light the
// frame gave no shadow lights without one. The rules are those of
// `light_shadows.rs`, where they are tested.

[[vk::binding(SPOT_SHADOWS_BINDING, FRAME_SET)]] Sampler2DArrayShadow spot_shadow_maps;
[[vk::binding(POINT_SHADOWS_BINDING, FRAME_SET)]] SamplerCubeArrayShadow point_shadow_maps;
[[vk::binding(LIGHT_SHADOWS_BINDING, FRAME_SET)]] StructuredBuffer<LightShadowRecord> light_shadows;

// The faces of a cube of texels span from -1 to 1 along each of their axes.
static const float CUBE_FACE_SPAN = 2.0;

// The depth a map of the shadow `shadow` holds for a point `ahead` metres
// ahead of the light, pushed towards the light by the depth bias.
float light_shadow_reference(LightShadowRecord shadow, float ahead)
{
    float near = shadow.projection.x;
    float pushed = ahead * (1.0 - frame.light_shadow_biases.x * shadow.projection.y);
    return near / max(pushed, near);
}

// How much of the light of `light` a position relative to the camera, on a
// surface of unit `normal` drawn at `pixel`, receives through its shadow:
// 0 in shadow, 1 lit.
float light_shadow(LightRecord light, float3 relative, float3 normal, float2 pixel)
{
    if (light.shadow == NO_LIGHT_SHADOW)
    {
        return 1.0;
    }
    LightShadowRecord shadow = light_shadows[light.shadow];
    float3 from_light = relative - light.position_radius.xyz;
    // The side of the surface the light reaches: a two-sided leaf lit from
    // behind is pushed out of its back.
    float3 outwards = dot(normal, from_light) > 0.0 ? -normal : normal;
    float rotation = temporal_noise(pixel, frame.temporal_index) * FULL_TURN;
    float radius_texels = frame.light_shadow_biases.z;
    float lit = 0.0;
    if ((shadow.flags & LIGHT_SHADOW_IS_POINT) != 0)
    {
        float3 size = abs(from_light);
        float ahead = max(size.x, max(size.y, size.z));
        float3 pushed = from_light + outwards * (frame.light_shadow_biases.y * shadow.projection.y * ahead);
        float3 pushed_size = abs(pushed);
        float pushed_ahead = max(pushed_size.x, max(pushed_size.y, pushed_size.z));
        float reference = light_shadow_reference(shadow, pushed_ahead);
        // The two axes across the face the direction reads.
        bool is_x = pushed_size.x >= pushed_size.y && pushed_size.x >= pushed_size.z;
        bool is_y = !is_x && pushed_size.y >= pushed_size.z;
        float3 across = is_x ? float3(0.0, 1.0, 0.0) : float3(1.0, 0.0, 0.0);
        float3 down = is_x || is_y ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
        float spread = radius_texels * CUBE_FACE_SPAN / shadow.projection.z * pushed_ahead;
        for (uint index = 0; index < SHADOW_FILTER_SAMPLES; index++)
        {
            float2 tap = filter_sample(index, rotation) * spread;
            float3 direction = pushed + across * tap.x + down * tap.y;
            lit += point_shadow_maps.SampleCmpLevelZero(float4(direction, float(shadow.layer)), reference);
        }
    }
    else
    {
        float4 clip = mul(shadow.clip_from_camera_relative, float4(relative, 1.0));
        float3 pushed = relative + outwards * (frame.light_shadow_biases.y * shadow.projection.y * clip.w);
        clip = mul(shadow.clip_from_camera_relative, float4(pushed, 1.0));
        if (clip.w <= shadow.projection.x)
        {
            return 1.0;
        }
        float2 uv = clip.xy / clip.w * CLIP_TO_TEXTURE.x + CLIP_TO_TEXTURE.y;
        float reference = light_shadow_reference(shadow, clip.w);
        float radius_uv = radius_texels / shadow.projection.z;
        for (uint index = 0; index < SHADOW_FILTER_SAMPLES; index++)
        {
            float2 tap = uv + filter_sample(index, rotation) * radius_uv;
            lit += spot_shadow_maps.SampleCmpLevelZero(float3(tap, float(shadow.layer)), reference);
        }
    }
    return lit / float(SHADOW_FILTER_SAMPLES);
}
