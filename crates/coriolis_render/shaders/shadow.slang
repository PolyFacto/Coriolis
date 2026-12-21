// The shadows of the sun and the moon as the passes that light surfaces
// read them: the deferred lighting pass of `deferred.slang` and the pass of
// `clusters.slang` that draws what is seen through. Included by
// `lighting.slang`; the file that includes it declares `frame`.
//
// A point reads the fine cascade whose slice of the view holds it, by its
// distance ahead of the camera, and blends into the next one over the last
// part of that slice; beyond the last slice it reads the far cascade, whose
// shadows fade out at its edge, and beyond that nothing shadows it. The
// point is first pushed out of its surface, towards the light, by the
// normal bias, and its depth towards the light by the depth bias, both in
// texels of the cascade read; the normal bias grows with the sine of the
// angle between the normal and the light, as Unreal's. Each reading is a disc of comparisons, the points of a
// spiral by the golden angle turned by an angle of its own at each pixel
// and at each frame of the cycle of the temporal anti-aliasing, each
// filtered bilinearly by the sampler: the steps of the shadow maps become a
// fine grain, which the anti-aliasing smooths, and the softness does not
// change with the distance to what casts. Each comparison is made against
// the plane of the surface where it reads (receiver plane depth bias), not
// against the depth of the point itself, so that the far ones do not fall
// under a surface the light grazes. A short march towards
// the light in the depth buffer adds the contact shadows of what the
// cascades are too coarse for. The rules of where cascades lie are those of
// `cascades.rs`, where they are tested.

#include "sampling.slang"

[[vk::binding(SHADOW_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<ShadowUniforms> shadows;
[[vk::binding(CASCADES_BINDING, FRAME_SET)]] Sampler2DArrayShadow cascade_maps;
[[vk::binding(FAR_CASCADE_BINDING, FRAME_SET)]] Sampler2DArrayShadow far_cascade_maps;

// What takes clip coordinates, from -1 to 1, to texture coordinates, from 0
// to 1: a scale, then an offset.
static const float2 CLIP_TO_TEXTURE = float2(0.5, 0.5);

// The colour of each cascade in the view of the cascades, as Unreal's
// Shadow Cascades shows them: red, green, blue and yellow for the fine ones,
// magenta for the far one.
static const float3 CASCADE_COLOURS[CASCADE_COUNT] = {
    float3(1.0, 0.0, 0.0),
    float3(0.0, 1.0, 0.0),
    float3(0.0, 0.0, 1.0),
    float3(1.0, 1.0, 0.0),
    float3(1.0, 0.0, 1.0),
};

// Angle between two points of the spiral of the shadow filter, the golden
// angle, in radians.
static const float GOLDEN_ANGLE = 2.399963;

// Where comparison `index` of the shadow filter reads, as a share of its
// radius, turned by `rotation` radians: as `cascades::filter_sample`.
float2 filter_sample(uint index, float rotation)
{
    float radius = sqrt((float(index) + 0.5) / float(SHADOW_FILTER_SAMPLES));
    float angle = float(index) * GOLDEN_ANGLE + rotation;
    return radius * float2(cos(angle), sin(angle));
}

// The steepest a surface is taken to be as a light sees it: how far its
// depth towards the light changes over a metre across the light, as
// `cascades::MAX_RECEIVER_SLOPE`. A surface that faces the light at more
// than about 84 degrees is taken as this steep: it gets almost no light, and
// its depth would change too fast for any bias.
static const float MAX_RECEIVER_SLOPE = 10.0;

// The sine of the angle between the unit normal `outwards` of a surface,
// on the side the light reaches, and `to_light`: 0 facing the light, 1
// grazed. As `cascades::grazing_sine`.
float grazing_sine(float3 outwards, float3 to_light)
{
    float facing = saturate(dot(outwards, to_light));
    return sqrt(saturate(1.0 - facing * facing));
}

// How far the depth towards the light of the plane of a surface of unit
// normal `outwards` changes over a metre along `across` and `up`, two unit
// vectors across the light towards `to_light`, held to MAX_RECEIVER_SLOPE,
// as `cascades::receiver_slope`.
float2 receiver_slope(float3 outwards, float3 to_light, float3 across, float3 up)
{
    float facing = saturate(dot(outwards, to_light));
    float2 tangent = float2(dot(outwards, across), dot(outwards, up));
    float tangent_length = length(tangent);
    if (tangent_length < MAX_RECEIVER_SLOPE * facing)
    {
        return -tangent / facing;
    }
    return tangent_length > 0.0 ? -tangent * (MAX_RECEIVER_SLOPE / tangent_length) : float2(0.0);
}

// Which cascades a point reads, and how.
struct CascadeChoice
{
    // The cascade it reads, or CASCADE_COUNT when none shadows it.
    uint cascade;
    // How much of its shadow comes from the next cascade, for a fine one;
    // how much of its shadow has faded out, for the far one.
    float blend;
};

// The point of clip space of a cascade a position relative to the camera
// falls at: across, up, then depth.
float3 cascade_clip(uint cascade, float3 relative)
{
    float4 point = float4(relative, 1.0);
    uint row = cascade * 3;
    return float3(
        dot(shadows.cascade_rows[row], point),
        dot(shadows.cascade_rows[row + 1], point),
        dot(shadows.cascade_rows[row + 2], point));
}

// Which cascade a position relative to the camera reads.
CascadeChoice choose_cascade(float3 relative)
{
    float ahead = dot(relative, shadows.camera_forward.xyz);
    CascadeChoice choice;
    choice.blend = 0.0;
    float start = 0.0;
    for (uint cascade = 0; cascade < FINE_CASCADE_COUNT; cascade++)
    {
        float end = shadows.cascade_ends[cascade];
        if (ahead < end)
        {
            float blend_length = shadows.biases.z * (end - start);
            choice.cascade = cascade;
            choice.blend = saturate((ahead - (end - blend_length)) / blend_length);
            return choice;
        }
        start = end;
    }
    float3 clip = cascade_clip(FAR_CASCADE, relative);
    float reach = max(abs(clip.x), abs(clip.y));
    float4 far = shadows.cascade_texels[FAR_CASCADE];
    choice.cascade = reach < far.w && clip.z >= 0.0 && clip.z <= 1.0 ? FAR_CASCADE : CASCADE_COUNT;
    choice.blend = saturate((reach - far.z) / (far.w - far.z));
    return choice;
}

// How much of the light a position relative to the camera, on a surface of
// unit `normal`, receives through cascade `cascade`, its filter turned by
// `rotation` radians: 0 in shadow, 1 lit. As `cascades::filter_taps`.
float cascade_visibility(uint cascade, float3 relative, float3 normal, float rotation)
{
    float3 to_light = shadows.to_light.xyz;
    float4 texels = shadows.cascade_texels[cascade];
    float texel = texels.x;
    // The side of the surface the light reaches: a two-sided leaf lit from
    // behind is pushed out of its back.
    float3 outwards = dot(normal, to_light) < 0.0 ? -normal : normal;
    float3 pushed = relative + outwards * (shadows.biases.y * grazing_sine(outwards, to_light) * texel);
    float3 clip = cascade_clip(cascade, pushed);
    float2 uv = clip.xy * CLIP_TO_TEXTURE.x + CLIP_TO_TEXTURE.y;
    float reference = clip.z + shadows.biases.x * texel * texels.y;
    float2 size;
    float layers;
    if (cascade == FAR_CASCADE)
    {
        far_cascade_maps.GetDimensions(size.x, size.y, layers);
    }
    else
    {
        cascade_maps.GetDimensions(size.x, size.y, layers);
    }
    float radius_uv = shadows.biases.w / size.x;
    // How much the depth of the plane of the surface changes, in the depth
    // of the cascade, over the side of the map: across, then up.
    uint row = cascade * 3;
    float3 across = normalize(shadows.cascade_rows[row].xyz);
    float3 up = normalize(shadows.cascade_rows[row + 1].xyz);
    float2 depth_per_uv = receiver_slope(outwards, to_light, across, up) * (texel * size.x * texels.y);
    float lit = 0.0;
    for (uint index = 0; index < SHADOW_FILTER_SAMPLES; index++)
    {
        float2 offset = filter_sample(index, rotation) * radius_uv;
        float2 tap = uv + offset;
        float tap_reference = reference + dot(depth_per_uv, offset);
        lit += cascade == FAR_CASCADE
            ? far_cascade_maps.SampleCmpLevelZero(float3(tap, float(shadows.far_layer)), tap_reference)
            : cascade_maps.SampleCmpLevelZero(float3(tap, float(cascade)), tap_reference);
    }
    return lit / float(SHADOW_FILTER_SAMPLES);
}

// How much of the light of the shadowed light a position relative to the
// camera, on a surface of unit `normal` drawn at `pixel`, receives through
// the cascades.
float cascade_shadow(float3 relative, float3 normal, float2 pixel)
{
    CascadeChoice choice = choose_cascade(relative);
    if (choice.cascade == CASCADE_COUNT)
    {
        return 1.0;
    }
    float rotation = disc_noise(pixel, frame.temporal_index) * FULL_TURN;
    float visibility = cascade_visibility(choice.cascade, relative, normal, rotation);
    if (choice.cascade == FAR_CASCADE)
    {
        return lerp(visibility, 1.0, choice.blend);
    }
    if (choice.blend > 0.0)
    {
        float next = cascade_visibility(choice.cascade + 1, relative, normal, rotation);
        visibility = lerp(visibility, next, choice.blend);
    }
    return visibility;
}

// The colour of the cascades a position relative to the camera reads, in
// the view of the cascades; white beyond them all.
float3 cascade_colour(float3 relative)
{
    CascadeChoice choice = choose_cascade(relative);
    if (choice.cascade == CASCADE_COUNT)
    {
        return float3(1.0);
    }
    float3 colour = CASCADE_COLOURS[choice.cascade];
    if (choice.cascade == FAR_CASCADE)
    {
        return lerp(colour, float3(1.0), choice.blend);
    }
    return lerp(colour, CASCADE_COLOURS[choice.cascade + 1], choice.blend);
}

// The share of the light of the sun, then of the moon, a surface receives
// when the shadowed light gives it `visibility` of its own.
float2 light_visibility(float visibility)
{
    return shadows.shadowed_light == SHADOWED_LIGHT_SUN ? float2(visibility, 1.0) : float2(1.0, visibility);
}

// Number of steps a contact shadow marches towards the light.
static const uint CONTACT_SHADOW_STEPS = 12;

// How much of the light of the shadowed light reaches a position relative
// to the camera past what the depth buffer `depth` holds just around it,
// towards the light: a march of CONTACT_SHADOW_STEPS steps over the length
// of contact shadows, started at a place within the first step that
// changes from pixel to pixel and from frame to frame of the cycle of the
// temporal anti-aliasing, so that the steps become a grain it smooths. A
// step is in shadow when it lies behind the depth buffer by less than the
// thickness taken for what it holds.
float contact_shadow(Texture2D<float> depth, float3 relative, float2 pixel)
{
    float march_length = shadows.contact.x;
    if (march_length <= 0.0)
    {
        return 1.0;
    }
    float2 size = float2(frame.target_width, frame.target_height);
    float step_length = march_length / float(CONTACT_SHADOW_STEPS);
    float3 to_light = shadows.to_light.xyz;
    float near = shadows.camera_forward.w;
    float offset = temporal_noise(pixel, frame.temporal_index);
    for (uint step = 0; step < CONTACT_SHADOW_STEPS; step++)
    {
        float3 point = relative + to_light * (step_length * (float(step) + offset));
        float4 clip = mul(frame.clip_from_camera_relative, float4(point, 1.0));
        if (clip.w <= near)
        {
            return 1.0;
        }
        float2 share = clip.xy / clip.w * CLIP_TO_TEXTURE.x + CLIP_TO_TEXTURE.y;
        if (any(share < 0.0) || any(share >= 1.0))
        {
            return 1.0;
        }
        float stored = depth.Load(int3(int2(share * size), 0));
        if (stored <= 0.0)
        {
            continue;
        }
        float behind = clip.w - near / stored;
        if (behind > clip.w * shadows.contact.z && behind < shadows.contact.y)
        {
            return 0.0;
        }
    }
    return 1.0;
}
