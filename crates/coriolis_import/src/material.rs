//! The materials of a model as its glTF file describes them, kept in the
//! drawing file of the model so that the content's material files can be
//! laid over them without reading the glTF file again.

use coriolis_core::bytes::{ByteError, ByteReader, ByteWriter};
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::{Vec3, Vec4};

/// How a drawing file says that a material reads no texture in a slot.
const SLOT_EMPTY: u8 = 0;

/// How a drawing file says that a material reads an image in a slot.
const SLOT_IMAGE: u8 = 1;

/// How a drawing file says that the image of a slot could not be used.
const SLOT_UNUSABLE: u8 = 2;

/// How a drawing file says that a material is opaque.
const ALPHA_OPAQUE: u8 = 0;

/// How a drawing file says that a material is cut out by its alpha.
const ALPHA_MASK: u8 = 1;

/// How a drawing file says that a material blends with what is behind it.
const ALPHA_BLEND: u8 = 2;

/// A texture a glTF material reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTexture {
    /// The PNG image with this fingerprint, read through the set of
    /// texture coordinates `uv`: 0 for the first, 1 for the second.
    Image {
        /// The image, kept in the cache under this fingerprint.
        image: Fingerprint,
        /// The set of texture coordinates it is read through.
        uv: u32,
    },
    /// An image that could not be used: a base colour shows the
    /// missing-texture pattern in its place, any other map is left out.
    Unusable,
}

/// How a glTF material treats the alpha of its base colour: Blender's
/// Blend Mode, as the glTF exporter writes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AlphaMode {
    /// Alpha is ignored.
    Opaque,
    /// A texel whose alpha is below this threshold is not drawn: alpha
    /// clip in Blender, Masked in Unreal.
    Mask(f32),
    /// The surface lets what is behind it show through: alpha blend in
    /// Blender, Translucent in Unreal.
    Blend,
}

/// A material as a glTF file describes it: the metal-roughness model of
/// glTF 2.0, which Blender's Principled BSDF exports to. Every factor
/// multiplies the map of the same name, as in the format.
#[derive(Debug, Clone, PartialEq)]
pub struct GltfMaterial {
    /// Linear base colour and opacity, multiplied with the base colour
    /// map.
    pub base_colour: Vec4,
    /// The base colour map, sRGB with its alpha.
    pub base_colour_texture: Option<SourceTexture>,
    /// The normal map, in the OpenGL convention.
    pub normal_texture: Option<SourceTexture>,
    /// How much the normal map bends the surface: its Strength in Blender.
    pub normal_scale: f32,
    /// The ambient occlusion map, read from its red channel.
    pub occlusion_texture: Option<SourceTexture>,
    /// How much of the occlusion map applies, from 0 to 1.
    pub occlusion_strength: f32,
    /// The map of roughness, in its green channel, and metal, in its blue
    /// channel.
    pub metal_roughness_texture: Option<SourceTexture>,
    /// How metallic the surface is, from 0 to 1.
    pub metal: f32,
    /// How rough the surface is, from 0 to 1.
    pub roughness: f32,
    /// The emissive map, sRGB.
    pub emissive_texture: Option<SourceTexture>,
    /// The linear colour the surface gives off, the emissive factor times
    /// its strength; 1 stands for [`GLTF_EMISSIVE_NITS`](crate::GLTF_EMISSIVE_NITS).
    pub emissive: Vec3,
    /// How the alpha of the base colour is used.
    pub alpha: AlphaMode,
    /// Whether both faces of each triangle are drawn: unticked Backface
    /// Culling in Blender, Two Sided in Unreal.
    pub double_sided: bool,
    /// How much light goes through the surface, from 0 to 1, tinted by its
    /// base colour: `KHR_materials_transmission`, Blender's Transmission
    /// Weight. Above 0 the material is glass.
    pub transmission: f32,
    /// How much light the surface lets through diffusely, from 0 to 1:
    /// `KHR_materials_diffuse_transmission`. Above 0 the material is
    /// foliage, lit from behind.
    pub diffuse_transmission: f32,
    /// The linear colour of that light, multiplied with its map.
    pub diffuse_transmission_colour: Vec3,
    /// The map of that colour, sRGB.
    pub diffuse_transmission_texture: Option<SourceTexture>,
}

impl Default for GltfMaterial {
    /// The material of triangles that have none: white, rough and not
    /// metallic, unlike the format's default material, which is metal.
    fn default() -> Self {
        Self {
            base_colour: Vec4::ONE,
            base_colour_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            occlusion_texture: None,
            occlusion_strength: 1.0,
            metal_roughness_texture: None,
            metal: 0.0,
            roughness: 1.0,
            emissive_texture: None,
            emissive: Vec3::ZERO,
            alpha: AlphaMode::Opaque,
            double_sided: false,
            transmission: 0.0,
            diffuse_transmission: 0.0,
            diffuse_transmission_colour: Vec3::ONE,
            diffuse_transmission_texture: None,
        }
    }
}

impl GltfMaterial {
    /// Each texture the material reads, whether or not it could be used.
    #[must_use]
    pub fn textures(&self) -> [Option<SourceTexture>; 6] {
        [
            self.base_colour_texture,
            self.normal_texture,
            self.occlusion_texture,
            self.metal_roughness_texture,
            self.emissive_texture,
            self.diffuse_transmission_texture,
        ]
    }

    /// Writes the material into a drawing file.
    pub(crate) fn write(&self, writer: &mut ByteWriter) {
        for value in self.base_colour.to_array() {
            writer.f32(value);
        }
        write_slot(writer, self.base_colour_texture);
        write_slot(writer, self.normal_texture);
        writer.f32(self.normal_scale);
        write_slot(writer, self.occlusion_texture);
        writer.f32(self.occlusion_strength);
        write_slot(writer, self.metal_roughness_texture);
        writer.f32(self.metal);
        writer.f32(self.roughness);
        write_slot(writer, self.emissive_texture);
        writer.vec3(self.emissive);
        match self.alpha {
            AlphaMode::Opaque => writer.u8(ALPHA_OPAQUE),
            AlphaMode::Mask(threshold) => {
                writer.u8(ALPHA_MASK);
                writer.f32(threshold);
            }
            AlphaMode::Blend => writer.u8(ALPHA_BLEND),
        }
        writer.bool(self.double_sided);
        writer.f32(self.transmission);
        writer.f32(self.diffuse_transmission);
        writer.vec3(self.diffuse_transmission_colour);
        write_slot(writer, self.diffuse_transmission_texture);
    }

    /// Reads a material back from a drawing file.
    pub(crate) fn read(reader: &mut ByteReader<'_>) -> Result<Self, ByteError> {
        let base_colour = Vec4::new(reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?);
        let base_colour_texture = read_slot(reader)?;
        let normal_texture = read_slot(reader)?;
        let normal_scale = reader.f32()?;
        let occlusion_texture = read_slot(reader)?;
        let occlusion_strength = reader.f32()?;
        let metal_roughness_texture = read_slot(reader)?;
        let metal = reader.f32()?;
        let roughness = reader.f32()?;
        let emissive_texture = read_slot(reader)?;
        let emissive = reader.vec3()?;
        let alpha = match reader.u8()? {
            ALPHA_OPAQUE => AlphaMode::Opaque,
            ALPHA_MASK => AlphaMode::Mask(reader.f32()?),
            ALPHA_BLEND => AlphaMode::Blend,
            _ => return Err(ByteError::Invalid("alpha mode")),
        };
        Ok(Self {
            base_colour,
            base_colour_texture,
            normal_texture,
            normal_scale,
            occlusion_texture,
            occlusion_strength,
            metal_roughness_texture,
            metal,
            roughness,
            emissive_texture,
            emissive,
            alpha,
            double_sided: reader.bool()?,
            transmission: reader.f32()?,
            diffuse_transmission: reader.f32()?,
            diffuse_transmission_colour: reader.vec3()?,
            diffuse_transmission_texture: read_slot(reader)?,
        })
    }
}

fn write_slot(writer: &mut ByteWriter, slot: Option<SourceTexture>) {
    match slot {
        None => writer.u8(SLOT_EMPTY),
        Some(SourceTexture::Image { image, uv }) => {
            writer.u8(SLOT_IMAGE);
            writer.u64(image.number());
            writer.u32(uv);
        }
        Some(SourceTexture::Unusable) => writer.u8(SLOT_UNUSABLE),
    }
}

fn read_slot(reader: &mut ByteReader<'_>) -> Result<Option<SourceTexture>, ByteError> {
    Ok(match reader.u8()? {
        SLOT_EMPTY => None,
        SLOT_IMAGE => Some(SourceTexture::Image {
            image: Fingerprint::from_number(reader.u64()?),
            uv: reader.u32()?,
        }),
        SLOT_UNUSABLE => Some(SourceTexture::Unusable),
        _ => return Err(ByteError::Invalid("kind of texture")),
    })
}
