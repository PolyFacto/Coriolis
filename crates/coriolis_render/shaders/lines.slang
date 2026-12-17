// Draws debug lines of a plain colour, hidden by what stands in front of them.
//
// Matrices are stored column-major and multiply column vectors, as in the
// engine's math library.

// Values shared by every line of a frame.
struct LineConstants
{
    // Takes a position relative to the camera, in world axes, to clip space.
    float4x4 clip_from_camera_relative;
};

[[vk::push_constant]] ConstantBuffer<LineConstants> constants;

struct VertexInput
{
    // Position relative to the camera, in world axes.
    [[vk::location(0)]] float3 position;
    // Linear colour.
    [[vk::location(1)]] float3 color;
};

struct VertexOutput
{
    float4 clip_position : SV_Position;
    [[vk::location(0)]] float3 color;
};

[shader("vertex")]
VertexOutput vertex_main(VertexInput input)
{
    VertexOutput output;
    output.clip_position = mul(constants.clip_from_camera_relative, float4(input.position, 1.0));
    output.color = input.color;
    return output;
}

[shader("fragment")]
float4 fragment_main(VertexOutput input) : SV_Target
{
    return float4(input.color, 1.0);
}
