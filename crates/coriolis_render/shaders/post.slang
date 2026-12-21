// The passes after the lighting, which bring the light of the scene to the
// screen as Unreal's post-processing does: a histogram of the luminance of
// the picture, the adaptation of the eye around the base of the exposure,
// Unreal's Standard bloom without threshold, held below a ceiling, then the pass that exposes the
// picture, adds the bloom, applies Unreal's filmic tone mapping and writes
// to the image shown.
//
// Everything in the scene colour was multiplied by the pre-exposure of the
// frame when it was written; these passes divide it out. The rules are
// those of `exposure.rs`, where they are tested; the uniforms give the
// values they share.

#include "shader_interface.slang"
#include "screen.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(SCENE_COLOUR_BINDING, FRAME_SET)]] Texture2D<float4> scene_colour;
[[vk::binding(OVERDRAW_BINDING, FRAME_SET)]] StructuredBuffer<uint> overdraw;

[[vk::binding(POST_UNIFORMS_BINDING, POST_SET)]] ConstantBuffer<PostUniforms> post;
[[vk::binding(POST_SOURCE_BINDING, POST_SET)]] Sampler2D<float4> source;
[[vk::binding(POST_TARGET_BINDING, POST_SET)]] [[vk::image_format("rgba16f")]] RWTexture2D<float4> target;
[[vk::binding(EXPOSURE_BINDING, POST_SET)]] RWStructuredBuffer<ExposureState> exposure;
[[vk::binding(HISTOGRAM_BINDING, POST_SET)]] RWStructuredBuffer<uint> histogram;
[[vk::binding(BLOOM_BINDING, POST_SET)]] Sampler2D<float4> bloom;

[[vk::push_constant]] ConstantBuffer<PostConstants> pass;

// The luminance of a linear sRGB colour (Rec. 709).
static const float3 LUMINANCE = float3(0.2126, 0.7152, 0.0722);

// Smallest luminance taken the logarithm of.
static const float SMALLEST_LUMINANCE = 1e-10;

// Smallest value the filmic curve takes the logarithm of, as
// `FILM_SMALLEST`.
static const float FILM_SMALLEST = 1e-10;

// Weights of the 13 texels a halving reads, Jimenez's filter of Call of Duty:
// the four around the centre, then each of the four corners of three by
// three texels.
static const float HALVING_CENTRE_WEIGHT = 0.5;
static const float HALVING_CORNER_WEIGHT = 0.125;
// Number of texels each group of four of the filter averages.
static const float TEXELS_PER_GROUP = 4.0;

// Where the centre of a texel is within it, and of a bin of the histogram.
static const float TEXEL_CENTRE = 0.5;

// --- Histogram and adaptation ------------------------------------------

groupshared uint group_bins[HISTOGRAM_BINS];

// Adds the pixels of a square of the picture to the histogram of their
// luminance around the base of the exposure.
[shader("compute")]
[numthreads(HISTOGRAM_GROUP_SIDE, HISTOGRAM_GROUP_SIDE, 1)]
void histogram_main(uint3 thread : SV_DispatchThreadID, uint index : SV_GroupIndex)
{
    if (index < HISTOGRAM_BINS)
    {
        group_bins[index] = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    uint2 size = uint2(pass.target_width, pass.target_height);
    if (all(thread.xy < size))
    {
        float2 uv = (float2(thread.xy) + TEXEL_CENTRE) / float2(size);
        float3 colour = source.SampleLevel(uv, 0.0).rgb;
        float luminance = dot(colour, LUMINANCE) / post.measure.w;
        float ev100 = log2(max(luminance, SMALLEST_LUMINANCE) * post.meter.x);
        float place = floor((ev100 - post.meter.z) / post.meter.w);
        uint bin = uint(clamp(place, 0.0, float(HISTOGRAM_BINS - 1)));
        InterlockedAdd(group_bins[bin], 1);
    }
    GroupMemoryBarrierWithGroupSync();
    if (index < HISTOGRAM_BINS && group_bins[index] > 0)
    {
        InterlockedAdd(histogram[index], group_bins[index]);
    }
}

// The EV100 the eye measures on the histogram: the mean of the pixels
// between the low and the high shares, as `measured_ev100`; the base when
// the histogram is empty.
float measured_ev100(float base)
{
    float total = 0.0;
    for (uint bin = 0; bin < HISTOGRAM_BINS; bin++)
    {
        total += float(group_bins[bin]);
    }
    float low = total * post.measure.x;
    float high = total * max(post.measure.y, post.measure.x);
    float below = 0.0;
    float weighted = 0.0;
    float kept = 0.0;
    for (uint bin = 0; bin < HISTOGRAM_BINS; bin++)
    {
        float count = float(group_bins[bin]);
        float centre = post.meter.z + (float(bin) + TEXEL_CENTRE) * post.meter.w;
        float share = min(below + count, high) - max(below, low);
        if (share > 0.0)
        {
            weighted += centre * share;
            kept += share;
        }
        below += count;
    }
    return kept > 0.0 ? weighted / kept : base;
}

// Reads the histogram and empties it for the next frame, then moves the eye
// towards where it comes to rest on the picture, far towards the light and
// little towards darkness, at its speeds, as `adapted_ev100`; or settles it
// there at once, as `settled_ev100`, when it starts or is asked to.
[shader("compute")]
[numthreads(HISTOGRAM_BINS, 1, 1)]
void adapt_main(uint index : SV_GroupIndex)
{
    group_bins[index] = histogram[index];
    histogram[index] = 0;
    GroupMemoryBarrierWithGroupSync();
    if (index != 0)
    {
        return;
    }
    float base = post.exposure.x;
    float lowest = base - max(post.exposure.z, 0.0);
    float highest = base + max(post.exposure.y, 0.0);
    float measured = measured_ev100(base);
    float steps = float(SETTLED_STEPS_PER_STOP);
    float settled = clamp(round(measured * steps) / steps, lowest, highest);
    float adapted = settled;
    if (post.eye_settles == 0)
    {
        float previous = exposure[0].ev100.x;
        float difference = settled - previous;
        float speed = difference > 0.0 ? post.exposure.w : post.speed_down;
        float step = max(speed * post.measure.z, 0.0);
        adapted = clamp(previous + clamp(difference, -step, step), lowest, highest);
    }
    ExposureState state;
    state.ev100 = float4(adapted, measured, base, 1.0 / (post.meter.y * exp2(adapted)));
    exposure[0] = state;
}

// --- Bloom ---------------------------------------------------------------

// The centre of a texel of the target, in coordinates of 0 to 1.
float2 target_uv(uint2 texel)
{
    return (float2(texel) + TEXEL_CENTRE) / float2(pass.target_width, pass.target_height);
}

// The light of the source around `uv` as it feeds the bloom: as it is, or,
// when `ceiled`, held to `limit`, its colour kept, as `fed_to_bloom`.
float3 fed(float2 uv, bool ceiled, float limit)
{
    float3 colour = source.SampleLevel(uv, 0.0).rgb;
    float luminance = dot(colour, LUMINANCE);
    return ceiled && luminance > limit ? colour * (limit / luminance) : colour;
}

// Halves the source into the target with Jimenez's 13-texel filter, which
// keeps small bright points from flickering as the picture moves. The
// halving that reads the picture holds what it takes to the ceiling of the
// bloom: the scene colour is pre-exposed at the exposure of a recent frame,
// so an exposed luminance holds there as it is.
[shader("compute")]
[numthreads(BLOOM_GROUP_SIDE, BLOOM_GROUP_SIDE, 1)]
void downsample_main(uint3 thread : SV_DispatchThreadID)
{
    if (any(thread.xy >= uint2(pass.target_width, pass.target_height)))
    {
        return;
    }
    float2 uv = target_uv(thread.xy);
    float2 texel = pass.sampling.xy;
    bool ceiled = (pass.flags & BLOOM_CEILED) != 0;
    float limit = pass.sampling.z;
    float3 a = fed(uv + texel * float2(-2.0, -2.0), ceiled, limit);
    float3 b = fed(uv + texel * float2(0.0, -2.0), ceiled, limit);
    float3 c = fed(uv + texel * float2(2.0, -2.0), ceiled, limit);
    float3 d = fed(uv + texel * float2(-1.0, -1.0), ceiled, limit);
    float3 e = fed(uv + texel * float2(1.0, -1.0), ceiled, limit);
    float3 f = fed(uv + texel * float2(-2.0, 0.0), ceiled, limit);
    float3 g = fed(uv, ceiled, limit);
    float3 h = fed(uv + texel * float2(2.0, 0.0), ceiled, limit);
    float3 i = fed(uv + texel * float2(-1.0, 1.0), ceiled, limit);
    float3 j = fed(uv + texel * float2(1.0, 1.0), ceiled, limit);
    float3 k = fed(uv + texel * float2(-2.0, 2.0), ceiled, limit);
    float3 l = fed(uv + texel * float2(0.0, 2.0), ceiled, limit);
    float3 m = fed(uv + texel * float2(2.0, 2.0), ceiled, limit);
    float3 centre = (d + e + i + j) * (HALVING_CENTRE_WEIGHT / TEXELS_PER_GROUP);
    float3 corners = (a + b + f + g) + (b + c + g + h) + (f + g + k + l) + (g + h + l + m);
    float3 halved = centre + corners * (HALVING_CORNER_WEIGHT / TEXELS_PER_GROUP);
    target[thread.xy] = float4(halved, 1.0);
}

// Blurs the source into the target, of the same size, along one direction:
// a Gaussian of the standard deviation and the reach the pass gives.
[shader("compute")]
[numthreads(BLOOM_GROUP_SIDE, BLOOM_GROUP_SIDE, 1)]
void blur_main(uint3 thread : SV_DispatchThreadID)
{
    if (any(thread.xy >= uint2(pass.target_width, pass.target_height)))
    {
        return;
    }
    float2 uv = target_uv(thread.xy);
    float sigma = max(pass.sampling.z, SMALLEST_LUMINANCE);
    float3 sum = float3(0.0);
    float weights = 0.0;
    int reach = int(pass.tap_count);
    for (int tap = -reach; tap <= reach; tap++)
    {
        float weight = exp(-float(tap * tap) / (2.0 * sigma * sigma));
        sum += source.SampleLevel(uv + pass.sampling.xy * float(tap), 0.0).rgb * weight;
        weights += weight;
    }
    target[thread.xy] = float4(sum / weights, 1.0);
}

// Adds a blurred image, stretched to the size of the bloom, to the bloom,
// weighted; or replaces what the bloom holds.
[shader("compute")]
[numthreads(BLOOM_GROUP_SIDE, BLOOM_GROUP_SIDE, 1)]
void combine_main(uint3 thread : SV_DispatchThreadID)
{
    if (any(thread.xy >= uint2(pass.target_width, pass.target_height)))
    {
        return;
    }
    float weight = pass.sampling.w;
    float3 added = weight > 0.0 ? source.SampleLevel(target_uv(thread.xy), 0.0).rgb * weight : float3(0.0);
    float3 held = (pass.flags & BLOOM_REPLACES) != 0 ? float3(0.0) : target[thread.xy].rgb;
    target[thread.xy] = float4(held + added, 1.0);
}

// --- The picture ---------------------------------------------------------

// The curve of Unreal's filmic tone mapping on one channel of a working
// colour, as `FilmCurve::channel`.
float3 film_curve(float3 value)
{
    float slope = post.film_curve.x;
    float toe_match = post.film_curve.y;
    float straight_match = post.film_curve.z;
    float shoulder_match = post.film_curve.w;
    float black_clip = post.film_clips.x;
    float white_clip = post.film_clips.y;
    float toe_scale = post.film_clips.z;
    float shoulder_scale = post.film_clips.w;
    float3 log_colour = log10(max(value, FILM_SMALLEST));
    float3 straight = slope * (log_colour + straight_match);
    float3 toe = -black_clip + (2.0 * toe_scale) / (1.0 + exp((-2.0 * slope / toe_scale) * (log_colour - toe_match)));
    float3 shoulder = (1.0 + white_clip) - (2.0 * shoulder_scale) / (1.0 + exp((2.0 * slope / shoulder_scale) * (log_colour - shoulder_match)));
    toe = select(log_colour < toe_match, toe, straight);
    shoulder = select(log_colour > shoulder_match, shoulder, straight);
    float3 t = saturate((log_colour - toe_match) / (shoulder_match - toe_match));
    t = shoulder_match < toe_match ? 1.0 - t : t;
    t = (3.0 - 2.0 * t) * t * t;
    return lerp(toe, shoulder, t);
}

// The colour shown on the screen for an exposed linear sRGB colour, as
// `FilmCurve::tone_map`.
float3 tone_mapped(float3 colour)
{
    float3 working = max(mul(post.working_from_srgb, float4(colour, 0.0)).xyz, 0.0);
    float3 toned = max(film_curve(working), 0.0);
    return saturate(mul(post.srgb_from_working, float4(toned, 0.0)).xyz);
}

// Brings the scene colour to the screen: exposed, with its bloom, through
// the filmic curve; the views of data as they are; in the overdraw view,
// the colour of the number of times the pixel was drawn.
[shader("fragment")]
float4 present_main(float4 position : SV_Position) : SV_Target
{
    uint2 pixel = uint2(position.xy);
    if (frame.view_mode == VIEW_OVERDRAW)
    {
        uint count = overdraw[pixel.y * frame.target_width + pixel.x];
        return float4(shown_as_is(frame.overdraw_ramp[min(count, OVERDRAW_COLOURS - 1)].rgb), 1.0);
    }
    float3 colour = scene_colour.Load(int3(int2(pixel), 0)).rgb;
    float pre_exposure = post.measure.w;
    if (post.shows_light == 0)
    {
        return float4(saturate(colour / pre_exposure), 1.0);
    }
    float2 uv = (float2(pixel) + TEXEL_CENTRE) / float2(frame.target_width, frame.target_height);
    float3 bloomed = colour + bloom.SampleLevel(uv, 0.0).rgb;
    float3 exposed = bloomed * (exposure[0].ev100.w / pre_exposure);
    return float4(tone_mapped(exposed), 1.0);
}
