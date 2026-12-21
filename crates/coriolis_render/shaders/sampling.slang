// Points spread evenly over the unit square, shared by the passes that
// sample directions: the prefiltering of the sky and the rays of sky
// occlusion; a mix of bits that turns a number into a value without a
// pattern; and the noises the passes that light surfaces turn their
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

// Shifts and multipliers of `mixed_bits`, as `sky_occlusion`'s.
static const uint HASH_FIRST_SHIFT = 16;
static const uint HASH_SECOND_SHIFT = 15;
static const uint HASH_FIRST_MULTIPLIER = 0x7feb352d;
static const uint HASH_SECOND_MULTIPLIER = 0x846ca68b;

// Bits of a share of the unit square, and the number of their steps.
static const uint SHARE_BITS = 24;
static const float SHARE_STEPS = 16777216.0;

// Mixes the bits of `value`, as `sky_occlusion::mixed_bits`.
uint mixed_bits(uint value)
{
    uint bits = value;
    bits ^= bits >> HASH_FIRST_SHIFT;
    bits *= HASH_FIRST_MULTIPLIER;
    bits ^= bits >> HASH_SECOND_SHIFT;
    bits *= HASH_SECOND_MULTIPLIER;
    return bits ^ (bits >> HASH_FIRST_SHIFT);
}

// The share from 0 to 1 the high bits of `bits` stand for.
float unit_share(uint bits)
{
    return float(bits >> (UINT_BITS - SHARE_BITS)) / SHARE_STEPS;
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

// `noise`, from 0 to 1, moved by the share of frame `index` of the cycle
// and wrapped from 0 to 1.
float cycled_noise(float noise, uint index)
{
    return frac(noise + temporal_share(index));
}

// The interleaved gradient noise of the pixel whose centre is `pixel`,
// moved by the share of frame `index` of the cycle and wrapped from 0 to 1,
// as `cascades::temporal_noise`: over the cycle each pixel takes every
// sixteenth of the range once, so that the same frames bring every pixel to
// the same mean; the noise of the pixel itself in the first frame.
float temporal_noise(float2 pixel, uint index)
{
    return cycled_noise(gradient_noise(pixel), index);
}

// A value from 0 to 1 that changes from pixel to pixel without a pattern,
// the bits of the coordinates of the pixel whose centre is `pixel` mixed,
// as `cascades::pixel_noise`: unlike interleaved gradient noise, it has no
// diagonal stripes.
float pixel_noise(float2 pixel)
{
    uint2 place = uint2(pixel);
    return unit_share(mixed_bits(place.x + mixed_bits(place.y)));
}

// The noise the disc of the shadow filter turns by at the pixel whose centre
// is `pixel` in frame `index` of the cycle, as `cascades::disc_noise`: its
// `pixel_noise`, moved by the share of the frame and wrapped, so that over
// the cycle each pixel takes every sixteenth of the range once.
float disc_noise(float2 pixel, uint index)
{
    return cycled_noise(pixel_noise(pixel), index);
}
