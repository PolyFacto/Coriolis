// How a surface reads its vertices and its material, shared by the passes
// that draw clusters and those that trace rays: the colour painted on a
// vertex, and the texture coordinates each map of a material is read at.

// The colour painted on a vertex: red, green, blue and alpha, each an
// unsigned normalised value, red in the lowest bits.
float4 unpack_colour(uint packed)
{
    uint mask = (1u << COLOUR_CHANNEL_BITS) - 1;
    uint4 channels = uint4(
        packed & mask,
        (packed >> COLOUR_CHANNEL_BITS) & mask,
        (packed >> (2 * COLOUR_CHANNEL_BITS)) & mask,
        packed >> (3 * COLOUR_CHANNEL_BITS));
    return float4(channels) / float(mask);
}

// The texture coordinates a map of a material is read at: the second ones
// when the material's flag `second_uv` says so, else the first ones times
// the material's tiling.
float2 map_uv(MaterialRecord material, uint second_uv, float4 uvs)
{
    return (material.flags & second_uv) != 0 ? uvs.zw : uvs.xy * material.tiling.xy;
}
