// Points spread evenly over the unit square, shared by the passes that
// sample directions: the prefiltering of the sky and the rays of sky
// occlusion.

// Bits of the radical inverse kept for the second coordinate of a
// Hammersley point, as `shading.rs`: as many as a float holds exactly.
static const uint RADICAL_INVERSE_BITS = 24;

// Bits of a word.
static const uint WORD_BITS = 32;

// A point of the unit square, the `index`th of `count` of a Hammersley
// set, as `shading::hammersley`.
float2 hammersley(uint index, uint count)
{
    uint kept = reversebits(index) >> (WORD_BITS - RADICAL_INVERSE_BITS);
    return float2(float(index) / float(count), float(kept) / float(1u << RADICAL_INVERSE_BITS));
}
