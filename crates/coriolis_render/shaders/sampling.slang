// Points spread evenly over the unit square, shared by the passes that
// sample directions: the prefiltering of the sky and the rays of sky
// occlusion; and the noises the passes that light surfaces turn their
// patterns by, from pixel to pixel and from frame to frame of the cycle of
// the temporal anti-aliasing.

// Bits of the radical inverse kept for the second coordinate of a
// Hammersley point, as `shading.rs`: as many as a float holds exactly.
static const uint RADICAL_INVERSE_BITS = 24;

// Bits of a uint.
static const uint UINT_BITS = 32;

// A point of the unit square, the `index`th of `count` of a Hammersley
// set, as `shading::hammersley`.
float2 hammersley(uint index, uint count)
{
    uint kept = reversebits(index) >> (UINT_BITS - RADICAL_INVERSE_BITS);
    return float2(float(index) / float(count), float(kept) / float(1u << RADICAL_INVERSE_BITS));
}

// Number of bits that count the frames of the cycle of the temporal
// anti-aliasing, and the number of its frames, as `temporal::TEMPORAL_CYCLE`.
static const uint TEMPORAL_CYCLE_BITS = 4;
static const uint TEMPORAL_CYCLE = 1u << TEMPORAL_CYCLE_BITS;

// The rank of frame `index` of the cycle: the bits of its index in reverse
// order, as `temporal::temporal_rank`. 0 for the first frame, the only one
// drawn while the anti-aliasing is off.
uint temporal_rank(uint index)
{
    return reversebits(index % TEMPORAL_CYCLE) >> (UINT_BITS - TEMPORAL_CYCLE_BITS);
}

// The share from 0 to 1 frame `index` of the cycle moves a noise by, as
// `temporal::temporal_share`.
float temporal_share(uint index)
{
    return float(temporal_rank(index)) / float(TEMPORAL_CYCLE);
}

// Interleaved gradient noise, after Jimenez: a value from 0 to 1 that
// changes from pixel to pixel without a visible pattern, as
// `cascades::GRADIENT_NOISE`.
static const float3 GRADIENT_NOISE = float3(0.06711056, 0.00583715, 52.9829189);

float gradient_noise(float2 pixel)
{
    return frac(GRADIENT_NOISE.z * frac(dot(pixel, GRADIENT_NOISE.xy)));
}

// The interleaved gradient noise of the pixel whose centre is `pixel`,
// moved by the share of frame `index` of the cycle and wrapped from 0 to 1,
// as `cascades::temporal_noise`: over the cycle each pixel takes every
// sixteenth of the range once, so that the same frames bring every pixel to
// the same mean; the noise of the pixel itself in the first frame.
float temporal_noise(float2 pixel, uint index)
{
    return frac(gradient_noise(pixel) + temporal_share(index));
}
