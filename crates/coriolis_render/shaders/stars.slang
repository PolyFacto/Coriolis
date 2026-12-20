// The stars: one point each, added to the scene colour where the sky
// shows, each the light of its illuminance through the air spread over one
// pixel, as `celestial.rs` describes. Tested against the depth buffer at a
// depth just nearer than the sky's, so that anything drawn hides them.

#include "shader_interface.slang"
#include "screen.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(TRANSMITTANCE_BINDING, FRAME_SET)]] Sampler2D<float4> transmittance_table;

#include "atmosphere.slang"

// Depth a star is drawn at: nearer than the sky, which the depth buffer
// holds at zero, farther than anything drawn.
static const float STAR_DEPTH = 1e-9;

// Size of the point of a star, in pixels.
static const float STAR_POINT_SIZE = 1.0;

// One star, as `celestial::StarVertex`.
struct StarInput
{
    [[vk::location(0)]] float3 direction : POSITION;
    [[vk::location(1)]] float3 illuminance : COLOR;
};

// What the fragment of a star reads: its direction in the world and its
// illuminance.
struct StarFragment
{
    float4 position : SV_Position;
    [[vk::location(0)]] float3 direction : TEXCOORD0;
    [[vk::location(1)]] float3 illuminance : TEXCOORD1;
};

// A star placed on the screen, with the size of its point.
struct StarPoint
{
    StarFragment fragment;
    float point_size : SV_PointSize;
};

// What a star gives the scene colour: the light added, and what multiplies
// what the colour holds, which a star leaves as it is.
struct StarOutput
{
    [[vk::location(0)]] [[vk::index(0)]] float4 light : SV_Target0;
    [[vk::location(0)]] [[vk::index(1)]] float4 filter : SV_Target1;
};

[shader("vertex")]
StarPoint star_vertex_main(StarInput input)
{
    float3 direction = mul(frame.world_from_equatorial, float4(input.direction, 0.0)).xyz;
    // A direction, not a point: the star is at infinity.
    float4 position = mul(frame.clip_from_camera_relative, float4(direction, 0.0));
    position.z = STAR_DEPTH * position.w;
    StarPoint point;
    point.fragment.position = position;
    point.fragment.direction = direction;
    point.fragment.illuminance = input.illuminance;
    point.point_size = STAR_POINT_SIZE;
    return point;
}

[shader("fragment")]
StarOutput star_fragment_main(StarFragment point)
{
    StarOutput output;
    output.filter = float4(1.0);
    float3 light = shows_sky(frame.view_mode)
        ? star_light(normalize(point.direction), point.illuminance, transmittance_table)
        : float3(0.0);
    output.light = float4(light, 0.0);
    return output;
}
