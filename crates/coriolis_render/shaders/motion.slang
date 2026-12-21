// Where what a pixel shows was in the previous frame, which the temporal
// anti-aliasing reads its history at and the view of motion shows.
// The rules are those of `temporal_aa.rs`, where they are tested. The file
// that includes this one declares the values of the frame, `frame`.

// What takes a normalised screen coordinate, from -1 to 1, to a share of
// the screen, from 0 to 1: a scale, then an offset.
static const float2 NDC_TO_SHARE = float2(0.5, 0.5);

// Depth of the far plane with reversed depth, at infinity: what the depth
// buffer holds where the sky shows.
static const float FAR_DEPTH = 0.0;

// The size of the picture, in pixels.
float2 picture_size()
{
    return float2(frame.target_width, frame.target_height);
}

// The share of the screen, from 0 to 1, of a point of clip space.
float2 share_of(float4 clip)
{
    return clip.xy / clip.w * NDC_TO_SHARE + NDC_TO_SHARE;
}

// The motion of the surface seen at `pixel`, its centre in pixels, which
// stood at `previous_clip` in the clip space of the previous frame: the
// offset from where it is, the shift of this frame's camera left out, to
// where it was, in shares of the screen.
float2 screen_motion(float2 pixel, float4 previous_clip)
{
    float2 share = pixel / picture_size() - frame.temporal_jitter.xy;
    return share_of(previous_clip) - share;
}

// The motion of what does not move by itself, seen at `pixel` at `depth`:
// that of the camera alone. Where the sky shows, at the far plane, the
// point is at infinity and moves by the turn of the camera alone.
float2 camera_motion(float2 pixel, float depth)
{
    float2 ndc = (pixel / picture_size() - NDC_TO_SHARE) / NDC_TO_SHARE;
    float4 point = mul(frame.camera_relative_from_clip, float4(ndc, depth, 1.0));
    return screen_motion(pixel, mul(frame.previous_clip_from_camera_relative, point));
}
