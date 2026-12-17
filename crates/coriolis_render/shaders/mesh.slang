// Draws textured meshes lit by one sun and a constant ambient light.
//
// Matrices are stored column-major and multiply column vectors, as in the
// engine's math library. Lighting is computed in world space.

// Values shared by every mesh of a frame.
struct FrameUniforms
{
    // Unit vector from any surface towards the sun, in world space.
    float4 direction_to_sun;
    // Light received by a surface that faces the sun.
    float4 sun_radiance;
    // Light received by every surface, whatever its orientation.
    float4 ambient_radiance;
};

// Values that change with each mesh drawn.
struct ObjectConstants
{
    // Takes a mesh position straight to clip space.
    float4x4 clip_from_local;
    // World-space directions of the mesh's own X, Y and Z axes.
    float4 world_x_axis;
    float4 world_y_axis;
    float4 world_z_axis;
    // Colour multiplied with the texture.
    float4 tint;
};

[[vk::binding(0, 0)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(0, 1)]] Sampler2D albedo_texture;
[[vk::push_constant]] ConstantBuffer<ObjectConstants> object;

struct VertexInput
{
    [[vk::location(0)]] float3 position;
    [[vk::location(1)]] float3 normal;
    [[vk::location(2)]] float2 uv;
};

struct VertexOutput
{
    float4 clip_position : SV_Position;
    [[vk::location(0)]] float3 world_normal;
    [[vk::location(1)]] float2 uv;
};

[shader("vertex")]
VertexOutput vertex_main(VertexInput input)
{
    VertexOutput output;
    output.clip_position = mul(object.clip_from_local, float4(input.position, 1.0));
    output.world_normal = object.world_x_axis.xyz * input.normal.x
        + object.world_y_axis.xyz * input.normal.y
        + object.world_z_axis.xyz * input.normal.z;
    output.uv = input.uv;
    return output;
}

[shader("fragment")]
float4 fragment_main(VertexOutput input) : SV_Target
{
    float3 normal = normalize(input.world_normal);
    float sun_amount = max(dot(normal, frame.direction_to_sun.xyz), 0.0);
    float3 light = frame.ambient_radiance.rgb + frame.sun_radiance.rgb * sun_amount;
    float4 albedo = albedo_texture.Sample(input.uv) * object.tint;
    return float4(albedo.rgb * light, albedo.a);
}
