// How values reach the screen, shared by the passes that show them.

// The sRGB curve, which the screen applies: the encoded value up to which
// it is a straight line, the slope of that line, then the offset, scale and
// exponent of its curved part.
static const float SRGB_STRAIGHT_PART_END = 0.04045;
static const float SRGB_STRAIGHT_SLOPE = 12.92;
static const float SRGB_CURVE_OFFSET = 0.055;
static const float SRGB_CURVE_SCALE = 1.055;
static const float SRGB_CURVE_EXPONENT = 2.4;

// The light that shows a value of 0 to 1 on the screen as that value: what
// the views of data, which are not colours, show.
float3 shown_as_is(float3 value)
{
    float3 curved = pow((value + SRGB_CURVE_OFFSET) / SRGB_CURVE_SCALE, SRGB_CURVE_EXPONENT);
    return select(value <= SRGB_STRAIGHT_PART_END, value / SRGB_STRAIGHT_SLOPE, curved);
}

// Whether a view mode shows the sky where nothing is drawn; the views of
// what a buffer holds show black.
bool shows_sky(uint view_mode)
{
    return view_mode == VIEW_LIT || view_mode == VIEW_CLUSTERS || view_mode == VIEW_OBJECTS
        || view_mode == VIEW_LODS || view_mode == VIEW_LIGHTING_ONLY || view_mode == VIEW_UNLIT
        || view_mode == VIEW_LAYERS || view_mode == VIEW_SHADOW_CASCADES;
}
