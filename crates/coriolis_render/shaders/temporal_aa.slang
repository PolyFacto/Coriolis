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
// place was another surface, nearer than the nearest of the nine pixels or
// farther than the farthest, the new frame is taken alone.
//
// The history also keeps how much each pixel varies from frame to frame:
// the running variance of the luma of its tone-mapped colour, mixed with
// the same weight. Where the camera and the surface stand still, the box is
// widened to cover that variance: what flickers by nature, a wire thinner
// than a pixel or the rays of sky occlusion, keeps its history and settles,
// while a steady pixel whose light changes at once varies little and is
// held to the new colours, leaving no trail.
//
// The history also counts for how many frames each pixel has stood still,
// its history kept and inside the box: the share of the new frame comes
// down from that of a moving pixel to the lower share of a still one over a
// cycle of frames, and goes back up at once when the pixel moves, its
// history is thrown out or pulled into the box.
//
// Colours are mixed as tone mapped, each divided by one plus its luminance
// (Karis 2014), so that a very bright pixel weighs as a bright one and
// neither flickers nor leaves a trail. The history keeps, in its alpha, the
// distance from the camera of what each pixel showed.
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
[[vk::binding(TEMPORAL_VARIANCE_HISTORY_BINDING, TEMPORAL_AA_SET)]] Sampler2D<float2> variance_history;
[[vk::binding(TEMPORAL_VARIANCE_RESOLVED_BINDING, TEMPORAL_AA_SET)]] [[vk::image_format("rg16f")]]
RWTexture2D<float2> variance_resolved;

[[vk::push_constant]] ConstantBuffer<TemporalAaConstants> constants;

#include "motion.slang"

// The luminance of a linear sRGB colour (Rec. 709).
static const float3 LUMINANCE = float3(0.2126, 0.7152, 0.0722);

// The largest value a half float holds: the brightest light the scene
// colour keeps.
static const float HALF_FLOAT_MAX = 65504.0;

// Depth of the near plane with reversed depth: nearer than any surface.
static const float NEAR_DEPTH = 1.0;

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

// The distance from the camera of what the pixel `texel` shows at `depth`,
// then its distance from the camera of the previous frame; the sky is
// farther than anything.
float2 distances(int2 texel, float depth)
{
    if (!(depth > FAR_DEPTH))
    {
        return float2(SKY_DISTANCE, SKY_DISTANCE);
    }
    float2 ndc = ((float2(texel) + TEXEL_CENTRE) / picture_size() - NDC_TO_SHARE) / NDC_TO_SHARE;
    float4 point = mul(frame.camera_relative_from_clip, float4(ndc, depth, 1.0));
    float3 relative = point.xyz / point.w;
    return float2(length(relative), length(relative + constants.camera_motion.xyz));
}

// Whether the history around `share` holds what the pixels around now
// show: one of the four texels nearest it kept a distance within the range
// of those pixels from the camera of the previous frame, from `nearest` to
// `farthest`, widened by the tolerance on each side. A wire thinner than a
// pixel, which the history kept in some frames and the sky behind it in
// others, keeps its history.
bool history_holds(float2 share, float nearest, float farthest)
{
    int2 last = int2(frame.target_width, frame.target_height) - 1;
    int2 first = int2(floor(share * picture_size() - TEXEL_CENTRE));
    float tolerance = constants.camera_motion.w;
    for (int y = 0; y <= 1; y++)
    {
        for (int x = 0; x <= 1; x++)
        {
            int2 texel = clamp(first + int2(x, y), 0, last);
            float kept = history.Load(int3(texel, 0)).a;
            if (kept >= nearest * (1.0 - tolerance) && kept <= farthest * (1.0 + tolerance))
            {
                return true;
            }
        }
    }
    return false;
}

// How still a pixel that moved `motion`, in shares of the screen, is: 1
// below the motion of a still pixel, 0 from that of a moving one.
float stillness(float2 motion)
{
    float pixels = length(motion * picture_size());
    return 1.0 - saturate((pixels - constants.still_motion_pixels)
        / (constants.moving_motion_pixels - constants.still_motion_pixels));
}

// What the variance of the history, drawn at another pre-exposure, is
// multiplied by once its light is multiplied by `scale`, the luminance of
// that light now being `luminance`: the square of the slope of the tone
// mapping between the two.
float variance_scale(float scale, float luminance)
{
    float before = 1.0 + luminance / scale;
    float slope = scale * before * before / ((1.0 + luminance) * (1.0 + luminance));
    return slope * slope;
}

// The variance of the luma of a pixel once the frame is mixed in with
// `weight`: that of the history, `variance`, and the square of how far the
// new luma, `current`, lies from the history's, `kept`, mixed as the
// colours are; all of it for a pixel of `still` 1, none once it moves
// fully, so that what passes over a pixel does not widen its history once
// it stands still again. As `temporal_aa::next_variance`.
float next_variance(float variance, float kept, float current, float weight, float still)
{
    float offset = current - kept;
    return (1.0 - weight) * (variance + weight * offset * offset) * still;
}

// For how many frames a pixel has stood still once this frame is mixed in,
// up to the length of the ramp: one more than `previous` for a pixel of
// `still` 1, less as it moves, none when its history is thrown out or
// pulled into the box (`kept` false).
float next_still_frames(float previous, float still, bool kept)
{
    return kept ? min((previous + 1.0) * still, constants.still_mixing.y) : 0.0;
}

// The share of the new frame in a pixel that has stood still for
// `still_frames`: from that of a moving pixel down to that of a still one
// at the end of the ramp, in a straight line.
float frame_weight(float still_frames)
{
    float share = saturate(still_frames / constants.still_mixing.y);
    return lerp(constants.mixing.x, constants.still_mixing.x, share);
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
    float farthest_depth = NEAR_DEPTH;
    int2 farthest = pixel;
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
            if (depth < farthest_depth)
            {
                farthest_depth = depth;
                farthest = texel;
            }
        }
    }
    float3 mean = sum / NEIGHBOURHOOD_PIXELS;
    float3 deviation = sqrt(max(sum_of_squares / NEIGHBOURHOOD_PIXELS - mean * mean, 0.0));

    bool is_sky = !(nearest_depth > FAR_DEPTH);
    float2 motion = is_sky ? camera_motion(float2(nearest) + TEXEL_CENTRE, nearest_depth) : gbuffer_motion.Load(int3(nearest, 0)).xy;
    float2 near = distances(nearest, nearest_depth);
    float2 far = distances(farthest, farthest_depth);
    float distance = distances(pixel, scene_depth.Load(int3(pixel, 0))).x;

    float still = stillness(motion);
    float2 share = (float2(pixel) + TEXEL_CENTRE) / picture_size();
    float2 history_share = share + motion;
    bool keeps_history = (constants.flags & TEMPORAL_RESTARTS) == 0
        && all(history_share >= 0.0) && all(history_share <= 1.0)
        && history_holds(history_share, near.y, far.y);
    float3 mixed = current;
    float variance = 0.0;
    float still_frames = 0.0;
    if (keeps_history)
    {
        float3 light = kept_colour(history_at(history_share) * constants.mixing.w);
        float3 previous = mul(YCOCG_FROM_RGB, tone_mapped(light));
        float2 kept_statistics = variance_history.SampleLevel(history_share, 0.0);
        float previous_variance = kept_statistics.x * variance_scale(constants.mixing.w, dot(light, LUMINANCE));
        float3 spread = max(deviation * constants.mixing.z,
            sqrt(previous_variance) * constants.still_history_spread * still);
        float3 inside = clipped(previous, mean, spread);
        still_frames = next_still_frames(kept_statistics.y, still, all(inside == previous));
        float weight = frame_weight(still_frames);
        mixed = lerp(mul(RGB_FROM_YCOCG, inside), current, weight);
        variance = next_variance(previous_variance, previous.x, mul(YCOCG_FROM_RGB, current).x, weight, still);
    }
    variance_resolved[pixel] = float2(min(variance, HALF_FLOAT_MAX), still_frames);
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
