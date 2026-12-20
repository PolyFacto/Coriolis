// The stars: one point each, added to the scene colour where the sky
// shows, each the light of its illuminance through the air spread over one
// pixel and shared among the two by two pixels nearest its exact place, as
// `celestial.rs` describes, so that it glides as the sky turns. Tested against the depth buffer at a
// depth just nearer than the sky's, so that anything drawn hides them.

#include "shader_interface.slang"
#include "screen.slang"

[[vk::binding(FRAME_UNIFORMS_BINDING, FRAME_SET)]] ConstantBuffer<FrameUniforms> frame;
[[vk::binding(TRANSMITTANCE_BINDING, FRAME_SET)]] Sampler2D<float4> transmittance_table;

#include "atmosphere.slang"

// Depth a star is drawn at: nearer than the sky, which the depth buffer
// holds at zero, farther than anything drawn.
static const float STAR_DEPTH = 1e-9;

// One star, as `celestial::StarVertex`.
struct StarInput
{
    [[vk::location(0)]] float3 direction : POSITION;
    [[vk::location(1)]] float3 illuminance : COLOR;
};

// What the fragment of a star reads: its direction in the world, its
// illuminance and its exact place on the screen, in pixels.
struct StarFragment
{
    float4 position : SV_Position;
    [[vk::location(0)]] float3 direction : TEXCOORD0;
    [[vk::location(1)]] float3 illuminance : TEXCOORD1;
    [[vk::location(2)]] float2 centre : TEXCOORD2;
};

// Half the span of the screen in normalised device coordinates, -1 to 1:
// what turns them into a share of the screen, 0 to 1.
static const float HALF_SCREEN = 0.5;

// The share of a star's light the pixel whose centre is at `pixel` gets,
// the star being at `centre`, both in pixels: the product along each axis
// of a tent reaching the edge of the point, as
// `celestial::star_splat_weight`. Over the pixels of the point the shares
// add up to one wherever the star is.
float star_splat_weight(float2 pixel, float2 centre)
{
    float radius = float(STAR_FOOTPRINT_PIXELS) / 2.0;
    float2 share = max(radius - abs(pixel - centre), 0.0) / (radius * radius);
    return share.x * share.y;
}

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
    float2 screen_share = position.xy / position.w * HALF_SCREEN + HALF_SCREEN;
    position.z = STAR_DEPTH * position.w;
    StarPoint point;
    point.fragment.position = position;
    point.fragment.direction = direction;
    point.fragment.illuminance = input.illuminance;
    point.fragment.centre = screen_share * float2(frame.target_width, frame.target_height);
    point.point_size = float(STAR_FOOTPRINT_PIXELS);
    return point;
}

[shader("fragment")]
StarOutput star_fragment_main(StarFragment point)
{
    StarOutput output;
    output.filter = float4(1.0);
    float3 light = shows_sky(frame.view_mode)
        ? star_light(normalize(point.direction), point.illuminance, transmittance_table)
            * star_splat_weight(point.position.xy, point.centre)
        : float3(0.0);
    output.light = float4(light, 0.0);
    return output;
}
