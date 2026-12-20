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
