// The temporal anti-aliasing: each frame is drawn with the camera shifted
// by a fraction of a pixel, a new shift each frame, and mixed with the
// picture of the frames before it, its history, so that edges and fine
// detail come out smooth and what changes from frame to frame on purpose
// (the dither of fades, the shadow filter, the rays of sky occlusion) is
// averaged. Two passes follow the lighting and the glass, before exposure
// and bloom, which read what they leave in the scene colour.
//
// The resolve reads the history where the surface of each pixel was in the
// previous frame, with the motion the geometry passes wrote, the sky by the
// turn of the camera, through a Catmull-Rom filter, sharp in motion. The
// history is brought to the pre-exposure of this frame, then pulled into
// the box of the colours of the nine pixels around, a few standard
// deviations wide, in YCoCg (variance clipping), and mixed with the new
// frame. Where the reprojection leaves the screen, or the history at that
// place was another surface, nearer or farther, the new frame is taken
// alone. Colours are mixed as tone mapped, each divided by one plus its
// luminance (Karis 2014), so that a very bright pixel weighs as a bright
// one and neither flickers nor leaves a trail. The history keeps, in its
// alpha, the distance from the camera of what each pixel showed.
//
// The sharpening then brings the mixed picture to the scene colour, a light
// unsharp mask of its four neighbours, held between the darkest and the
// brightest of them so that it rings nowhere. The history stays
// unsharpened.
//
// The rules are those of `temporal_aa.rs`, where they are tested.

#include "shader_interface.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(SCENE_DEPTH_BINDING, FRAME_SET)]] Texture2D<float> scene_depth;
[[vk::binding(SCENE_COLOUR_BINDING, FRAME_SET)]] Texture2D<float4> scene_colour;
[[vk::binding(GBUFFER_MOTION_BINDING, FRAME_SET)]] Texture2D<float4> gbuffer_motion;
[[vk::binding(TEMPORAL_HISTORY_BINDING, TEMPORAL_AA_SET)]] Sampler2D<float4> history;
[[vk::binding(TEMPORAL_RESOLVED_BINDING, TEMPORAL_AA_SET)]] RWTexture2D<float4> resolved;
[[vk::binding(TEMPORAL_SCENE_COLOUR_BINDING, TEMPORAL_AA_SET)]] RWTexture2D<float4> sharpened;

[[vk::push_constant]] ConstantBuffer<TemporalAaConstants> constants;

#include "motion.slang"

// The luminance of a linear sRGB colour (Rec. 709).
static const float3 LUMINANCE = float3(0.2126, 0.7152, 0.0722);

// The largest value a half float holds: the brightest light the scene
// colour keeps.
static const float HALF_FLOAT_MAX = 65504.0;

// Distance kept for a pixel where the sky shows, in metres: farther than
// any surface, within what a half float holds.
static const float SKY_DISTANCE = HALF_FLOAT_MAX;

// The smallest spread of the box the history is pulled into, so that a
// flat neighbourhood still has a box.
static const float SMALLEST_SPREAD = 1e-6;

// The smallest that one minus the luminance of a tone-mapped colour may be
// when it is brought back to light.
static const float SMALLEST_HEADROOM = 1e-6;

// The parameter of Keys's cubic that makes it Catmull-Rom's spline.
static const float CATMULL_ROM = -0.5;

// Number of bilinear reads of the history through Catmull-Rom's filter.
static const uint CATMULL_ROM_TAPS = 5;

// Where the centre of a texel is, from its corner, in texels.
static const float TEXEL_CENTRE = 0.5;

// Number of pixels the statistics of the neighbourhood are taken over: the
// pixel and the eight around it.
static const float NEIGHBOURHOOD_PIXELS = 9.0;

// Number of the neighbours the sharpening compares a pixel with: those
// right, left, below and above.
static const uint SHARPENING_SIDES = 4;
static const float SHARPENING_NEIGHBOURS = float(SHARPENING_SIDES);

// What takes a linear sRGB colour to YCoCg, and back: luma, then the
// orange and the green chroma.
static const float3x3 YCOCG_FROM_RGB = float3x3(
    0.25, 0.5, 0.25,
    0.5, 0.0, -0.5,
    -0.25, 0.5, -0.25);
static const float3x3 RGB_FROM_YCOCG = float3x3(
    1.0, 1.0, -1.0,
    1.0, 0.0, 1.0,
    1.0, -1.0, -1.0);

// A colour the passes can mix: a value that is not a number, or beyond
// what a half float holds, would stay in the history for ever.
float3 kept_colour(float3 colour)
{
    bool is_broken = any(isnan(colour)) || any(isinf(colour));
    return is_broken ? float3(0.0) : clamp(colour, 0.0, HALF_FLOAT_MAX);
}

// A light as it is mixed, tone mapped: divided by one plus its luminance.
float3 tone_mapped(float3 light)
{
    return light / (1.0 + dot(light, LUMINANCE));
}

// The light a tone-mapped colour stands for.
float3 light_of(float3 tone_mapped_colour)
{
    return tone_mapped_colour / max(1.0 - dot(tone_mapped_colour, LUMINANCE), SMALLEST_HEADROOM);
}

// The weight Keys's cubic gives a texel at `distance` texels from the point
// sampled.
float keys_weight(float distance)
{
    float x = abs(distance);
    float a = CATMULL_ROM;
    return x <= 1.0
        ? ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0
        : ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a;
}

// The history at `share` of the screen through Catmull-Rom's filter over
// four by four texels, in five bilinear reads: the corners, whose weights
// are the smallest, are left out and the rest weighed again.
float3 history_at(float2 share)
{
    float2 size = picture_size();
    float2 position = share * size;
    float2 centre = floor(position - TEXEL_CENTRE) + TEXEL_CENTRE;
    float2 offset = position - centre;
    float2 before_weight = float2(keys_weight(1.0 + offset.x), keys_weight(1.0 + offset.y));
    float2 middle_weight = float2(keys_weight(offset.x) + keys_weight(1.0 - offset.x),
        keys_weight(offset.y) + keys_weight(1.0 - offset.y));
    float2 after_weight = float2(keys_weight(2.0 - offset.x), keys_weight(2.0 - offset.y));
    float2 second_weight = float2(keys_weight(1.0 - offset.x), keys_weight(1.0 - offset.y));
    float2 middle = (centre + second_weight / middle_weight) / size;
    float2 before = (centre - 1.0) / size;
    float2 after = (centre + 2.0) / size;
    float weights[CATMULL_ROM_TAPS] = {
        middle_weight.x * before_weight.y,
        before_weight.x * middle_weight.y,
        middle_weight.x * middle_weight.y,
        after_weight.x * middle_weight.y,
        middle_weight.x * after_weight.y,
    };
    float2 places[CATMULL_ROM_TAPS] = {
        float2(middle.x, before.y),
        float2(before.x, middle.y),
        middle,
        float2(after.x, middle.y),
        float2(middle.x, after.y),
    };
    float3 sum = float3(0.0);
    float total = 0.0;
    for (uint tap = 0; tap < CATMULL_ROM_TAPS; tap++)
    {
        sum += history.SampleLevel(places[tap], 0.0).rgb * weights[tap];
        total += weights[tap];
    }
    return max(sum / total, 0.0);
}

// Whether the history around `share` holds the surface now at `distance`
// from the camera: one of the four texels nearest it kept a distance close
// to the one the surface had from the camera of the previous frame,
// `previous_distance`.
bool history_holds(float2 share, float previous_distance)
{
    int2 last = int2(frame.target_width, frame.target_height) - 1;
    int2 first = int2(floor(share * picture_size() - TEXEL_CENTRE));
    float tolerance = constants.camera_motion.w * previous_distance;
    for (int y = 0; y <= 1; y++)
    {
        for (int x = 0; x <= 1; x++)
        {
            int2 texel = clamp(first + int2(x, y), 0, last);
            if (abs(history.Load(int3(texel, 0)).a - previous_distance) <= tolerance)
            {
                return true;
            }
        }
    }
    return false;
}

// The history pulled towards the mean of the neighbourhood until it lies in
// its box, `spread` wide on each side, in YCoCg; a history inside stays as
// it is.
float3 clipped(float3 history_colour, float3 mean, float3 spread)
{
    float3 offset = history_colour - mean;
    float3 units = abs(offset) / max(spread, SMALLEST_SPREAD);
    float farthest = max(units.x, max(units.y, units.z));
    return farthest > 1.0 ? mean + offset / farthest : history_colour;
}

[shader("compute")]
[numthreads(TEMPORAL_AA_GROUP_SIDE, TEMPORAL_AA_GROUP_SIDE, 1)]
void resolve_main(uint3 thread : SV_DispatchThreadID)
{
    int2 pixel = int2(thread.xy);
    int2 last = int2(frame.target_width, frame.target_height) - 1;
    if (any(pixel > last))
    {
        return;
    }
    // The colours around the pixel, and the surface nearest the camera
    // among them, whose motion is taken: the edges of what moves keep their
    // history.
    float3 sum = float3(0.0);
    float3 sum_of_squares = float3(0.0);
    float3 current = float3(0.0);
    float nearest_depth = FAR_DEPTH;
    int2 nearest = pixel;
    for (int y = -1; y <= 1; y++)
    {
        for (int x = -1; x <= 1; x++)
        {
            int2 texel = clamp(pixel + int2(x, y), 0, last);
            float3 colour = tone_mapped(kept_colour(scene_colour.Load(int3(texel, 0)).rgb));
            float3 chroma = mul(YCOCG_FROM_RGB, colour);
            sum += chroma;
            sum_of_squares += chroma * chroma;
            if (x == 0 && y == 0)
            {
                current = colour;
            }
            float depth = scene_depth.Load(int3(texel, 0));
            if (depth > nearest_depth)
            {
                nearest_depth = depth;
                nearest = texel;
            }
        }
    }
    float3 mean = sum / NEIGHBOURHOOD_PIXELS;
    float3 deviation = sqrt(max(sum_of_squares / NEIGHBOURHOOD_PIXELS - mean * mean, 0.0));

    float2 nearest_pixel = float2(nearest) + TEXEL_CENTRE;
    bool is_sky = !(nearest_depth > FAR_DEPTH);
    float2 motion = is_sky ? camera_motion(nearest_pixel, nearest_depth) : gbuffer_motion.Load(int3(nearest, 0)).xy;
    float2 ndc = (nearest_pixel / picture_size() - NDC_TO_SHARE) / NDC_TO_SHARE;
    float3 relative = float3(0.0);
    if (!is_sky)
    {
        float4 point = mul(frame.camera_relative_from_clip, float4(ndc, nearest_depth, 1.0));
        relative = point.xyz / point.w;
    }
    float distance = is_sky ? SKY_DISTANCE : length(relative);
    float previous_distance = is_sky ? SKY_DISTANCE : length(relative + constants.camera_motion.xyz);

    float2 share = (float2(pixel) + TEXEL_CENTRE) / picture_size();
    float2 history_share = share + motion;
    bool keeps_history = (constants.flags & TEMPORAL_RESTARTS) == 0
        && all(history_share >= 0.0) && all(history_share <= 1.0)
        && history_holds(history_share, previous_distance);
    float3 mixed = current;
    if (keeps_history)
    {
        float3 previous = tone_mapped(kept_colour(history_at(history_share) * constants.mixing.w));
        float3 kept = mul(RGB_FROM_YCOCG, clipped(mul(YCOCG_FROM_RGB, previous), mean, deviation * constants.mixing.z));
        mixed = lerp(kept, current, constants.mixing.x);
    }
    resolved[pixel] = float4(light_of(mixed), distance);
}

[shader("compute")]
[numthreads(TEMPORAL_AA_GROUP_SIDE, TEMPORAL_AA_GROUP_SIDE, 1)]
void sharpen_main(uint3 thread : SV_DispatchThreadID)
{
    int2 pixel = int2(thread.xy);
    int2 last = int2(frame.target_width, frame.target_height) - 1;
    if (any(pixel > last))
    {
        return;
    }
    float3 centre = tone_mapped(resolved[pixel].rgb);
    int2 sides[SHARPENING_SIDES] = { int2(1, 0), int2(-1, 0), int2(0, 1), int2(0, -1) };
    float3 around = float3(0.0);
    float3 darkest = centre;
    float3 brightest = centre;
    for (uint side = 0; side < SHARPENING_SIDES; side++)
    {
        float3 neighbour = tone_mapped(resolved[clamp(pixel + sides[side], 0, last)].rgb);
        around += neighbour;
        darkest = min(darkest, neighbour);
        brightest = max(brightest, neighbour);
    }
    float3 sharper = centre + constants.mixing.y * (centre - around / SHARPENING_NEIGHBOURS);
    sharpened[pixel] = float4(light_of(clamp(sharper, darkest, brightest)), 0.0);
}
