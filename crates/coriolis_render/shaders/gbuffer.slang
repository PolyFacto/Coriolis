// How the geometry passes store what each pixel is made of and how the
// lighting pass reads it back: the G-buffer, as Unreal's.
//
// - Base colour and occlusion: linear base colour, stored as sRGB by the
//   image, then ambient occlusion in alpha.
// - Normal: the unit normal in the axes of the world, each component taken
//   from -1..1 to 0..1.
// - Surface: roughness, metal, an unused channel, then the shading model.
// - Subsurface: for foliage, the linear colour it lights up in from behind,
//   stored as sRGB by the image.
// - Motion: the offset on screen from where the surface is to where it was
//   in the previous frame, as `motion.slang` works it out.
// - Scene colour: the light emitted, in high dynamic range, to which the
//   lighting pass adds the light reflected.

// Shading model of a pixel where nothing is drawn: the sky shows there.
static const uint SHADING_MODEL_NONE = 0;

// Shading model of the standard material, Unreal's Default Lit: Lambert
// diffuse and GGX specular.
static const uint SHADING_MODEL_DEFAULT_LIT = 1;

// Shading model of foliage, Unreal's Two Sided Foliage: Default Lit, with
// the light it lets through from behind in its subsurface colour.
static const uint SHADING_MODEL_TWO_SIDED_FOLIAGE = 2;

// What the shading model is divided by to be stored in a channel of 8
// unsigned normalised bits: the largest value of such a channel.
static const float SHADING_MODEL_SCALE = 255.0;

// What takes a component of a unit vector, from -1 to 1, to a stored value
// from 0 to 1: a scale, then an offset.
static const float NORMAL_ENCODING_SCALE = 0.5;
static const float NORMAL_ENCODING_OFFSET = 0.5;

// The shading model as the surface image stores it.
float encode_shading_model(uint model)
{
    return float(model) / SHADING_MODEL_SCALE;
}

// The shading model the surface image stores.
uint decode_shading_model(float stored)
{
    return uint(round(stored * SHADING_MODEL_SCALE));
}

// A unit normal as the normal image stores it.
float3 encode_normal(float3 normal)
{
    return normal * NORMAL_ENCODING_SCALE + NORMAL_ENCODING_OFFSET;
}

// The unit normal the normal image stores.
float3 decode_normal(float3 stored)
{
    return normalize((stored - NORMAL_ENCODING_OFFSET) / NORMAL_ENCODING_SCALE);
}

// Whether a view mode shows the emissive light of the surfaces.
bool shows_emissive(uint view_mode)
{
    return view_mode == VIEW_LIT || view_mode == VIEW_UNLIT || view_mode == VIEW_EMISSIVE
        || view_mode == VIEW_SHADOW_CASCADES;
}
