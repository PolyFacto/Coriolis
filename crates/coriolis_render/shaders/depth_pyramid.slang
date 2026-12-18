// Builds one level of the pyramid of depths from the level before it, or
// the first level from the depth buffer: each texel keeps the farthest depth
// of the texels it covers, which is the smallest since depth is reversed.
// The rule is that of `occlusion.rs`, where it is tested.

#include "shader_interface.slang"

[[vk::binding(PYRAMID_SOURCE_BINDING, 0)]] Texture2D<float> source;
[[vk::binding(PYRAMID_TARGET_BINDING, 0)]] [[vk::image_format("r32f")]] RWTexture2D<float> target;

[[vk::push_constant]] ConstantBuffer<PyramidConstants> level;

// Depth of the near plane: nothing is nearer.
static const float NEAREST_DEPTH = 1.0;

// Number of texels of the source one texel covers along each side, when the
// side is even.
static const uint TEXELS_HALVED = 2;

[shader("compute")]
[numthreads(PYRAMID_GROUP_SIDE, PYRAMID_GROUP_SIDE, 1)]
void reduce_main(uint3 thread : SV_DispatchThreadID)
{
    uint2 source_size = uint2(level.source_width, level.source_height);
    uint2 target_size = max(source_size / TEXELS_HALVED, 1);
    if (any(thread.xy >= target_size))
    {
        return;
    }
    // Two texels along each side, and a third when the side is odd, so that
    // the last row or column is not forgotten. None goes beyond the source.
    uint2 reach = TEXELS_HALVED + source_size % TEXELS_HALVED;
    uint2 last = source_size - 1;
    float farthest = NEAREST_DEPTH;
    for (uint y = 0; y < reach.y; y++)
    {
        for (uint x = 0; x < reach.x; x++)
        {
            uint2 at = min(thread.xy * TEXELS_HALVED + uint2(x, y), last);
            farthest = min(farthest, source.Load(int3(at, 0)));
        }
    }
    target[thread.xy] = farthest;
}
