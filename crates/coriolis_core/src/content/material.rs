//! The file of a material in the content.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Deserializer};

use crate::content::{
    ContentPath, InvalidContentPath, LocateError, PATH_SEPARATOR, PlacedCollision,
};
use crate::data::{
    InvalidValue, Record, load_record, require, require_not_negative, require_positive,
};

/// The folder of the content that holds one file per material.
pub const MATERIALS_DIRECTORY: &str = "materials";

/// The extension of the file of a material.
pub const MATERIAL_EXTENSION: &str = "ron";

/// The UV set a map reads when it says `uv: 1`: the second one exported
/// from Blender. A map that says nothing reads the first, `uv: 0`.
pub const SECOND_UV_SET: u32 = 1;

/// The alpha below which a cutout material shows no pixel when its file
/// sets no threshold: Unreal's default Opacity Mask Clip Value.
pub const DEFAULT_CUTOUT_THRESHOLD: f32 = 0.5;

/// The tint of clear glass whose file sets none: white, which lets every
/// colour through.
pub const DEFAULT_GLASS_TINT: [f32; 3] = [1.0, 1.0, 1.0];

/// How much clear glass hides what is behind it when its file says
/// nothing: not at all, as a clean window.
pub const DEFAULT_GLASS_OPACITY: f32 = 0.0;

/// Number of materials a layered material mixes: the first shows where the
/// vertex colour is black, the second comes with red, the third with green.
pub const LAYER_COUNT: usize = 3;

/// How hard the transitions between the layers of a layered material are
/// when its file says nothing: halfway between soft and sharp.
pub const DEFAULT_LAYER_SHARPNESS: f32 = 0.5;

/// The extension of the only texture format read: PNG.
pub const TEXTURE_EXTENSION: &str = "png";

/// Why a texture named by a material file that is not a PNG is refused.
const NOT_A_PNG: &str = "a texture is a PNG file, whose name ends in .png";

/// What is set once on a material and shared by every model that wears
/// it: the content of the file named after the material. A material is
/// recognised by its name in Blender.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialSettings {
    /// The name of its surface type, one of the list of surface types.
    pub surface: String,
    /// The thickness, in centimetres, of what the material covers when it
    /// is a sheet: a shell or a plane that stands for something thin, such
    /// as a crate, sheet metal or a pane. Each face a round crosses then
    /// costs that thickness. Left out, the material is solid: the matter
    /// between the face a round enters and the face it leaves is measured
    /// on the model.
    #[serde(default, deserialize_with = "written_bare")]
    pub sheet_thickness_cm: Option<f32>,
    /// How the material lets what is behind it show, Unreal's Blend Mode.
    /// Left out, the glTF decides: its alpha mode `MASK` is cutout,
    /// `BLEND` or a transmission (Blender's Transmission Weight) is glass,
    /// a diffuse transmission is foliage, anything else is opaque.
    #[serde(default, deserialize_with = "written_bare")]
    pub mode: Option<MaterialMode>,
    /// The colour of the surface, Unreal's Base Color. Left out, the
    /// glTF's base colour texture and factor are used.
    #[serde(default, deserialize_with = "written_bare")]
    pub base_colour: Option<ColourMap>,
    /// The small relief of the surface, Unreal's Normal. Left out, the
    /// glTF's normal texture is used.
    #[serde(default, deserialize_with = "written_bare")]
    pub normal: Option<NormalMap>,
    /// Occlusion, roughness and metal packed in one texture, as Substance
    /// Painter's "glTF PBR Metal Roughness" template exports them. Left
    /// out, the glTF's occlusion and metallic-roughness textures and
    /// factors are used.
    #[serde(default, deserialize_with = "written_bare")]
    pub orm: Option<OrmMap>,
    /// The light the surface gives off by itself, Unreal's Emissive Color.
    /// Left out, the glTF's emissive texture, factor and strength are used.
    #[serde(default, deserialize_with = "written_bare")]
    pub emissive: Option<EmissiveMap>,
    /// How many times every map repeats across the UV square, along U
    /// then along V, as Unreal's tiling parameters on a Texture
    /// Coordinate node: `(2.0, 2.0)` repeats each map twice each way.
    /// Left out, each map covers the UV square once.
    #[serde(default, deserialize_with = "written_bare")]
    pub tiling: Option<[f32; 2]>,
    /// In the cutout mode, the alpha of the base colour below which a
    /// pixel is not drawn, between 0 and 1: Unreal's Opacity Mask Clip
    /// Value. Left out, the glTF's alpha cutoff is used, or
    /// [`DEFAULT_CUTOUT_THRESHOLD`] when it has none.
    #[serde(default, deserialize_with = "written_bare")]
    pub cutout_threshold: Option<f32>,
    /// Whether the back of each face is drawn too, its normal turned
    /// around, as for a leaf or a sheet seen from both sides: Unreal's Two
    /// Sided. Left out, the glTF's double-sided flag is used.
    #[serde(default, deserialize_with = "written_bare")]
    pub two_sided: Option<bool>,
    /// In the foliage mode, the colour a leaf lights up in when the sun is
    /// behind it, Unreal's Subsurface Color: its texture (a transmission or
    /// thickness map exported from Substance Painter) times its colour.
    /// Left out, the glTF's diffuse transmission is used, or white.
    #[serde(default, deserialize_with = "written_bare")]
    pub subsurface: Option<ColourMap>,
    /// In the glass mode, the clear glass: its tint and how much it hides.
    /// Where the base colour map's alpha is high, the glass is covered by
    /// what the base colour, normal and ORM maps say, dirt or mist, lit as
    /// an opaque surface. Left out, clear and untinted.
    #[serde(default, deserialize_with = "written_bare")]
    pub glass: Option<GlassSettings>,
    /// The relief of the surface, Unreal's Height (or Displacement): white
    /// is high, black is low. It draws no relief by itself; a layered
    /// material reads it to lay its layers in the hollows first.
    #[serde(default, deserialize_with = "written_bare")]
    pub height: Option<HeightMap>,
    /// When set, the material is a layered material: it mixes three other
    /// materials by the colour painted on the vertices, as Unreal's
    /// Material Layers. It then sets nothing of how it is drawn besides,
    /// only its surface type and its thickness.
    #[serde(default, deserialize_with = "written_bare")]
    pub layers: Option<LayerSettings>,
}

impl MaterialSettings {
    /// A material of the surface type `surface` that is solid and drawn
    /// as the glTF says: what a file that holds only its surface type
    /// sets.
    #[must_use]
    pub fn of_surface(surface: impl Into<String>) -> Self {
        Self {
            surface: surface.into(),
            sheet_thickness_cm: None,
            mode: None,
            base_colour: None,
            normal: None,
            orm: None,
            emissive: None,
            tiling: None,
            cutout_threshold: None,
            two_sided: None,
            subsurface: None,
            glass: None,
            height: None,
            layers: None,
        }
    }

    /// Whether the file sets anything of how the material is drawn by
    /// itself, which a layered material takes from its layers instead.
    fn sets_drawing(&self) -> bool {
        self.mode.is_some()
            || self.base_colour.is_some()
            || self.normal.is_some()
            || self.orm.is_some()
            || self.emissive.is_some()
            || self.tiling.is_some()
            || self.cutout_threshold.is_some()
            || self.two_sided.is_some()
            || self.subsurface.is_some()
            || self.glass.is_some()
            || self.height.is_some()
    }
}

/// What a layered material mixes, and how.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerSettings {
    /// The names of the three materials it mixes, each with its own file
    /// and none of them layered: the first shows where the vertex colour is
    /// black, the second where it is red, the third where it is green. Blue
    /// is kept for puddles. Each keeps its own textures and tiling.
    pub materials: [String; LAYER_COUNT],
    /// How hard the transitions are, from 0, soft, to 1, sharp. A layer
    /// with a height map comes first where it stands higher than what it
    /// covers, in the joints of a brick wall for instance; one without
    /// blends evenly whatever this says. Left out,
    /// [`DEFAULT_LAYER_SHARPNESS`].
    #[serde(default = "default_layer_sharpness")]
    pub sharpness: f32,
}

/// The sharpness of a layered material whose file sets none.
fn default_layer_sharpness() -> f32 {
    DEFAULT_LAYER_SHARPNESS
}

/// How a material lets what is behind it show, Unreal's Blend Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum MaterialMode {
    /// Nothing shows through: Unreal's Opaque.
    Opaque,
    /// Each pixel is either drawn whole or not at all, after the alpha of
    /// the base colour: Unreal's Masked. Fences, torn cloth.
    Cutout,
    /// Cut out as `Cutout`, drawn from both sides, and lit through in its
    /// subsurface colour where the sun is behind it: Unreal's Masked with
    /// the Two Sided Foliage shading model. Leaves, grass, thin cloth.
    Foliage,
    /// What is behind shows through, tinted, under a reflection that grows
    /// at grazing angles: Unreal's Translucent. Glass, a visor, a bottle,
    /// tinted plastic.
    Glass,
}

/// The clear part of a material in the glass mode.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlassSettings {
    /// Red, green and blue, each from 0 to 1, in linear light: the share
    /// of each colour of what is behind that comes through. Left out,
    /// white.
    pub tint: [f32; 3],
    /// From 0, a clean pane that hides nothing, to 1, a milky one that
    /// hides everything behind its tint, lit. Left out, 0.
    pub opacity: f32,
}

impl Default for GlassSettings {
    fn default() -> Self {
        Self {
            tint: DEFAULT_GLASS_TINT,
            opacity: DEFAULT_GLASS_OPACITY,
        }
    }
}

/// Whether a texture of a material file is compressed for the graphics
/// card, as Unreal's Compression Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
pub enum Compression {
    /// Compressed in the format that suits what the texture holds: a
    /// quarter of the memory, at the cost of slight blurring that only
    /// shows close up on sharp detail.
    #[default]
    Automatic,
    /// Kept as exported, for a texture where compression shows, such as
    /// small text or pixel-sharp patterns: four times the memory.
    Uncompressed,
}

/// What every map of a material file says of its texture.
///
/// A map names a texture, a PNG file relative to the content folder, and
/// the UV set it reads. A constant value of the map stands in for the
/// texture when it names none, and multiplies it when it names one, as
/// glTF factors do.
pub trait TextureMap {
    /// The texture as written in the file, when the map names one.
    fn texture(&self) -> Option<&str>;

    /// The UV set the texture reads: 0 for the first, [`SECOND_UV_SET`]
    /// for the second.
    fn uv(&self) -> u32;

    /// Whether the texture is compressed for the graphics card.
    fn compression(&self) -> Compression;

    /// The texture as a path in the content, or none when the map names
    /// no texture. It cannot fail on a map read from a file, which was
    /// checked when it was read.
    ///
    /// # Errors
    ///
    /// Fails when the texture is not a path in the content or not a PNG
    /// file.
    fn texture_path(&self) -> Result<Option<ContentPath>, InvalidContentPath> {
        self.texture()
            .map(|texture| {
                let path = ContentPath::new(texture)?;
                if path.extension() == Some(TEXTURE_EXTENSION) {
                    Ok(path)
                } else {
                    Err(InvalidContentPath {
                        path: texture.to_owned(),
                        reason: NOT_A_PNG,
                    })
                }
            })
            .transpose()
    }
}

/// A map of colour: the base colour of a material, or the subsurface colour
/// of foliage.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ColourMap {
    /// The texture, a PNG file named from the content folder:
    /// `"textures/T_Crate_BaseColor.png"`. The alpha of a base colour is
    /// what a cutout material cuts by, and where glass is dirty. Left out,
    /// the glTF's texture is used, if any.
    #[serde(deserialize_with = "written_bare")]
    pub texture: Option<String>,
    /// The UV set the texture reads: 0, the first, unless it says 1, the
    /// second.
    pub uv: u32,
    /// `Uncompressed` keeps the texture as exported, for one where
    /// compression shows; left out, it is compressed.
    pub compression: Compression,
    /// Red, green and blue, each 0 or more, in linear light: they stand in
    /// for the texture when there is none and tint it when there is one.
    /// Left out, the glTF's factor is used.
    #[serde(deserialize_with = "written_bare")]
    pub colour: Option<[f32; 3]>,
}

/// A normal map, in the OpenGL convention that Blender and glTF use.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NormalMap {
    /// The texture, a PNG file named from the content folder:
    /// `"textures/T_Crate_Normal.png"`. Left out, the glTF's texture is
    /// used, if any.
    #[serde(deserialize_with = "written_bare")]
    pub texture: Option<String>,
    /// The UV set the texture reads: 0, the first, unless it says 1, the
    /// second.
    pub uv: u32,
    /// `Uncompressed` keeps the texture as exported, for one where
    /// compression shows; left out, it is compressed.
    pub compression: Compression,
    /// Whether the green channel is turned upside down, for a map baked in
    /// the DirectX convention, Unreal's: Unreal's Flip Green Channel.
    pub flip_green: bool,
}

/// Occlusion, roughness and metal packed in the red, green and blue of
/// one texture.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OrmMap {
    /// The texture, a PNG file named from the content folder:
    /// `"textures/T_Crate_OcclusionRoughnessMetallic.png"`. Left out, the
    /// glTF's textures are used, if any.
    #[serde(deserialize_with = "written_bare")]
    pub texture: Option<String>,
    /// The UV set the texture reads: 0, the first, unless it says 1, the
    /// second.
    pub uv: u32,
    /// `Uncompressed` keeps the texture as exported, for one where
    /// compression shows; left out, it is compressed.
    pub compression: Compression,
    /// How much of the ambient light and of the reflection of the sky
    /// reaches the surface, between 0 and 1, Unreal's Ambient Occlusion:
    /// it never darkens the sun. Left out, the glTF's occlusion strength
    /// is used.
    #[serde(deserialize_with = "written_bare")]
    pub occlusion: Option<f32>,
    /// From 0, a mirror, to 1, fully matte: Unreal's Roughness. Left out,
    /// the glTF's factor is used.
    #[serde(deserialize_with = "written_bare")]
    pub roughness: Option<f32>,
    /// From 0, not a metal, to 1, a bare metal: Unreal's Metallic. Left
    /// out, the glTF's factor is used.
    #[serde(deserialize_with = "written_bare")]
    pub metal: Option<f32>,
}

/// The light a surface gives off by itself. It glows but lights nothing
/// around it, as Unreal's Emissive does without Lumen.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EmissiveMap {
    /// The texture, a PNG file named from the content folder:
    /// `"textures/T_Sign_Emissive.png"`. Left out, the glTF's texture is
    /// used, if any.
    #[serde(deserialize_with = "written_bare")]
    pub texture: Option<String>,
    /// The UV set the texture reads: 0, the first, unless it says 1, the
    /// second.
    pub uv: u32,
    /// `Uncompressed` keeps the texture as exported, for one where
    /// compression shows; left out, it is compressed.
    pub compression: Compression,
    /// Red, green and blue, each 0 or more, in linear light: they stand in
    /// for the texture when there is none and tint it when there is one.
    /// Left out, the glTF's factor is used.
    #[serde(deserialize_with = "written_bare")]
    pub colour: Option<[f32; 3]>,
    /// How bright the surface is where texture and colour are white, in
    /// nits (candelas per square metre), as with Unreal's physical units:
    /// about 500 for a phone screen, a few thousand for a neon sign. Left
    /// out, the glTF's emissive strength is used.
    #[serde(deserialize_with = "written_bare")]
    pub nits: Option<f32>,
}

/// Implements [`TextureMap`] for maps that hold their texture and UV set
/// in fields of those names.
macro_rules! texture_map {
    ($($map:ty),+) => {
        $(impl TextureMap for $map {
            fn texture(&self) -> Option<&str> {
                self.texture.as_deref()
            }

            fn uv(&self) -> u32 {
                self.uv
            }

            fn compression(&self) -> Compression {
                self.compression
            }
        })+
    };
}

/// A height map: the relief of a surface in grey, white high and black low,
/// as Substance Painter's Height channel exports it.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HeightMap {
    /// The texture, a PNG file named from the content folder:
    /// `"textures/T_Brick_Height.png"`. Only its red channel is read.
    #[serde(deserialize_with = "written_bare")]
    pub texture: Option<String>,
    /// The UV set the texture reads: 0, the first, unless it says 1, the
    /// second.
    pub uv: u32,
    /// `Uncompressed` keeps the texture as exported, for one where
    /// compression shows; left out, it is compressed.
    pub compression: Compression,
}

texture_map!(ColourMap, NormalMap, OrmMap, EmissiveMap, HeightMap);

/// Reads a value that a file either leaves out or writes as it is, without
/// the `Some(...)` the format otherwise asks for.
fn written_bare<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Checks the texture and the UV set of a map, reported as `texture` and
/// `uv`, the names of those fields with the name of the map before them.
fn validate_map(
    map: &impl TextureMap,
    texture: &'static str,
    uv: &'static str,
) -> Result<(), InvalidValue> {
    map.texture_path().map_err(|error| {
        InvalidValue::new(
            texture,
            format!("be a PNG file in the content: {}", error.reason),
        )
    })?;
    require(
        map.uv() <= SECOND_UV_SET,
        uv,
        "be 0, the first UV set, or 1, the second",
    )
}

/// Checks that a value, when the file sets it, is between 0 and 1.
fn validate_fraction(value: Option<f32>, field: &'static str) -> Result<(), InvalidValue> {
    value.map_or(Ok(()), |value| {
        require((0.0..=1.0).contains(&value), field, "be between 0 and 1")
    })
}

/// Checks that a field that only applies to the mode `needed` is not set
/// on a material whose file sets another mode. When the file sets no
/// mode, the glTF decides, and resolving the material says whether the
/// field was used.
fn validate_mode(
    mode: Option<MaterialMode>,
    needed: MaterialMode,
    field: &'static str,
    reason: &'static str,
) -> Result<(), InvalidValue> {
    require(mode.is_none_or(|mode| mode == needed), field, reason)
}

/// Checks that each channel of a colour, when the file sets it, is a
/// number that is zero or more.
fn validate_colour(colour: Option<[f32; 3]>, field: &'static str) -> Result<(), InvalidValue> {
    colour
        .into_iter()
        .flatten()
        .try_for_each(|channel| require_not_negative(channel, field))
}

impl Record for MaterialSettings {
    fn validate(&self) -> Result<(), InvalidValue> {
        require(
            !self.surface.trim().is_empty(),
            "surface",
            "name a surface type",
        )?;
        self.sheet_thickness_cm.map_or(Ok(()), |thickness| {
            require_positive(thickness, "sheet_thickness_cm")
        })?;
        if let Some(map) = &self.base_colour {
            validate_map(map, "base_colour.texture", "base_colour.uv")?;
            validate_colour(map.colour, "base_colour.colour")?;
        }
        if let Some(map) = &self.normal {
            validate_map(map, "normal.texture", "normal.uv")?;
        }
        if let Some(map) = &self.orm {
            validate_map(map, "orm.texture", "orm.uv")?;
            validate_fraction(map.occlusion, "orm.occlusion")?;
            validate_fraction(map.roughness, "orm.roughness")?;
            validate_fraction(map.metal, "orm.metal")?;
        }
        if let Some(map) = &self.emissive {
            validate_map(map, "emissive.texture", "emissive.uv")?;
            validate_colour(map.colour, "emissive.colour")?;
            map.nits
                .map_or(Ok(()), |nits| require_not_negative(nits, "emissive.nits"))?;
        }
        self.tiling
            .into_iter()
            .flatten()
            .try_for_each(|repeats| require_positive(repeats, "tiling"))?;
        validate_fraction(self.cutout_threshold, "cutout_threshold")?;
        if let Some(map) = &self.subsurface {
            validate_mode(
                self.mode,
                MaterialMode::Foliage,
                "subsurface",
                "be set only on a material in the Foliage mode",
            )?;
            validate_map(map, "subsurface.texture", "subsurface.uv")?;
            validate_colour(map.colour, "subsurface.colour")?;
        }
        if let Some(glass) = &self.glass {
            validate_mode(
                self.mode,
                MaterialMode::Glass,
                "glass",
                "be set only on a material in the Glass mode",
            )?;
            glass
                .tint
                .iter()
                .try_for_each(|channel| validate_fraction(Some(*channel), "glass.tint"))?;
            validate_fraction(Some(glass.opacity), "glass.opacity")?;
        }
        if let Some(map) = &self.height {
            validate_map(map, "height.texture", "height.uv")?;
        }
        if let Some(layers) = &self.layers {
            require(
                !self.sets_drawing(),
                "layers",
                "be all that draws the material: a layered material takes its maps, its \
                 tiling and its mode from its layers",
            )?;
            for name in &layers.materials {
                require(
                    !name.trim().is_empty() && material_file(name).is_ok(),
                    "layers.materials",
                    "name materials, each a name a file can have",
                )?;
            }
            validate_fraction(Some(layers.sharpness), "layers.sharpness")?;
        }
        Ok(())
    }
}

/// The file of the material named `name`.
///
/// # Errors
///
/// Fails when the name cannot be a file name.
pub fn material_file(name: &str) -> Result<ContentPath, InvalidContentPath> {
    ContentPath::new(&format!(
        "{MATERIALS_DIRECTORY}{PATH_SEPARATOR}{name}.{MATERIAL_EXTENSION}"
    ))
}

/// What the content says of some materials, as read from their files.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaterialFiles {
    /// Each material, in the order of the names, with what its file sets:
    /// nothing when it has no file, and the reason when its file cannot
    /// be used.
    pub materials: Vec<(String, Result<Option<MaterialSettings>, String>)>,
}

impl MaterialFiles {
    /// Reads the file of each of `materials`, once each.
    #[must_use]
    pub fn read<'a>(content: &Path, materials: impl IntoIterator<Item = &'a str>) -> Self {
        let names: BTreeSet<&str> = materials.into_iter().collect();
        Self {
            materials: names
                .into_iter()
                .map(|name| (name.to_owned(), read_material(content, name)))
                .collect(),
        }
    }

    /// Reads the file of each material the triangles of `placed` wear.
    #[must_use]
    pub fn of_placed(content: &Path, placed: &[PlacedCollision]) -> Self {
        Self::read(
            content,
            placed
                .iter()
                .flat_map(|object| object.collision.mesh().materials())
                .map(|run| run.material.as_str()),
        )
    }
}

/// Reads the file of the material named `name`, or nothing when the
/// content holds no such file.
///
/// # Errors
///
/// Fails with the reason when the file exists and cannot be used.
pub fn read_material(content: &Path, name: &str) -> Result<Option<MaterialSettings>, String> {
    let file = material_file(name).map_err(|error| error.reason.to_owned())?;
    match file.locate(content) {
        Ok(path) => load_record(&path)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(LocateError::Missing) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{DataError, parse_record};

    /// A file that sets every field of a material.
    const FULL: &str = r#"(
        surface: "wood",
        sheet_thickness_cm: 2.0,
        mode: Cutout,
        base_colour: (
            texture: "textures/T_Crate_BaseColor.png",
            uv: 1,
            colour: (1.0, 0.5, 0.25),
            compression: Uncompressed,
        ),
        normal: (texture: "textures/T_Crate_Normal.png", flip_green: true),
        orm: (texture: "textures/T_Crate_ORM.png", occlusion: 1.0, roughness: 0.8, metal: 0.0),
        emissive: (texture: "textures/T_Crate_Emissive.png", colour: (1.0, 0.2, 0.1), nits: 800.0),
        tiling: (2.0, 3.0),
        cutout_threshold: 0.3,
        two_sided: true,
        height: (texture: "textures/T_Crate_Height.png", uv: 1, compression: Uncompressed),
    )"#;

    /// Leaves lit through from behind.
    const FOLIAGE: &str = r#"(
        surface: "foliage",
        mode: Foliage,
        base_colour: (texture: "textures/T_Leaf_BaseColor.png"),
        subsurface: (texture: "textures/T_Leaf_Transmission.png", colour: (0.6, 0.9, 0.2)),
    )"#;

    /// A dirty pane of green glass.
    const GLASS: &str = r#"(
        surface: "glass",
        sheet_thickness_cm: 0.6,
        mode: Glass,
        base_colour: (texture: "textures/T_Window_Dirt.png"),
        glass: (tint: (0.8, 0.95, 0.85), opacity: 0.05),
    )"#;

    /// A layered material: three materials mixed by vertex colour.
    const LAYERED: &str = r#"(
        surface: "brick",
        sheet_thickness_cm: 12.0,
        layers: (
            materials: ("M_Brick", "M_Plaster", "M_Dirt"),
            sharpness: 0.8,
        ),
    )"#;

    fn path(text: &str) -> ContentPath {
        ContentPath::new(text).unwrap()
    }

    #[test]
    fn every_field_of_a_full_material_file_is_read_back() {
        let material: MaterialSettings = parse_record(FULL).unwrap();
        assert_eq!(
            material,
            MaterialSettings {
                sheet_thickness_cm: Some(2.0),
                mode: Some(MaterialMode::Cutout),
                base_colour: Some(ColourMap {
                    texture: Some("textures/T_Crate_BaseColor.png".to_owned()),
                    uv: SECOND_UV_SET,
                    compression: Compression::Uncompressed,
                    colour: Some([1.0, 0.5, 0.25]),
                }),
                normal: Some(NormalMap {
                    texture: Some("textures/T_Crate_Normal.png".to_owned()),
                    uv: 0,
                    compression: Compression::Automatic,
                    flip_green: true,
                }),
                orm: Some(OrmMap {
                    texture: Some("textures/T_Crate_ORM.png".to_owned()),
                    uv: 0,
                    compression: Compression::Automatic,
                    occlusion: Some(1.0),
                    roughness: Some(0.8),
                    metal: Some(0.0),
                }),
                emissive: Some(EmissiveMap {
                    texture: Some("textures/T_Crate_Emissive.png".to_owned()),
                    uv: 0,
                    compression: Compression::Automatic,
                    colour: Some([1.0, 0.2, 0.1]),
                    nits: Some(800.0),
                }),
                tiling: Some([2.0, 3.0]),
                cutout_threshold: Some(0.3),
                two_sided: Some(true),
                height: Some(HeightMap {
                    texture: Some("textures/T_Crate_Height.png".to_owned()),
                    uv: SECOND_UV_SET,
                    compression: Compression::Uncompressed,
                }),
                ..MaterialSettings::of_surface("wood")
            }
        );
        let normal = material.normal.unwrap();
        assert_eq!(
            normal.texture_path(),
            Ok(Some(path("textures/T_Crate_Normal.png")))
        );
        assert_eq!(normal.uv(), 0);
        assert_eq!(normal.compression(), Compression::Automatic);
        assert_eq!(
            material.base_colour.map(|map| map.compression()),
            Some(Compression::Uncompressed)
        );
    }

    #[test]
    fn foliage_names_its_subsurface_colour_and_glass_its_tint() {
        let foliage: MaterialSettings = parse_record(FOLIAGE).unwrap();
        assert_eq!(foliage.mode, Some(MaterialMode::Foliage));
        assert_eq!(
            foliage.subsurface,
            Some(ColourMap {
                texture: Some("textures/T_Leaf_Transmission.png".to_owned()),
                colour: Some([0.6, 0.9, 0.2]),
                ..ColourMap::default()
            })
        );
        let glass: MaterialSettings = parse_record(GLASS).unwrap();
        assert_eq!(glass.mode, Some(MaterialMode::Glass));
        assert_eq!(
            glass.glass,
            Some(GlassSettings {
                tint: [0.8, 0.95, 0.85],
                opacity: 0.05,
            })
        );
        // Clear glass says nothing but its mode, or an empty glass.
        let clear: MaterialSettings =
            parse_record(r#"(surface: "glass", mode: Glass, glass: ())"#).unwrap();
        assert_eq!(clear.glass, Some(GlassSettings::default()));
        assert_eq!(
            GlassSettings::default(),
            GlassSettings {
                tint: DEFAULT_GLASS_TINT,
                opacity: DEFAULT_GLASS_OPACITY,
            }
        );
        // Without a mode, the glTF decides whether they are used.
        assert!(parse_record::<MaterialSettings>(r#"(surface: "glass", glass: ())"#).is_ok());
    }

    #[test]
    fn a_file_with_only_a_surface_type_leaves_the_drawing_to_the_gltf() {
        let material: MaterialSettings = parse_record(r#"(surface: "wood")"#).unwrap();
        assert_eq!(material, MaterialSettings::of_surface("wood"));
        assert_eq!(
            (
                material.mode,
                &material.base_colour,
                &material.normal,
                &material.orm,
                &material.emissive,
            ),
            (None, &None, &None, &None, &None)
        );
        assert_eq!(
            (
                material.tiling,
                material.cutout_threshold,
                material.two_sided
            ),
            (None, None, None)
        );
        // A map that says nothing reads the first UV set, names no
        // texture and keeps the green channel.
        let empty: MaterialSettings =
            parse_record(r#"(surface: "wood", normal: (), emissive: (nits: 0.0))"#).unwrap();
        assert_eq!(empty.normal, Some(NormalMap::default()));
        assert_eq!(empty.normal.unwrap().texture_path(), Ok(None));
        assert_eq!(
            empty.emissive.map(|map| (map.uv, map.nits)),
            Some((0, Some(0.0)))
        );
    }

    #[test]
    fn a_value_that_cannot_be_drawn_is_refused_with_the_name_of_its_field() {
        for (written, field) in [
            ("emissive: (nits: -1.0)", "emissive.nits"),
            ("emissive: (nits: inf)", "emissive.nits"),
            ("cutout_threshold: 1.5", "cutout_threshold"),
            ("cutout_threshold: -0.1", "cutout_threshold"),
            ("tiling: (0.0, 1.0)", "tiling"),
            ("tiling: (1.0, -2.0)", "tiling"),
            ("tiling: (inf, 1.0)", "tiling"),
            ("base_colour: (uv: 2)", "base_colour.uv"),
            ("orm: (uv: 2)", "orm.uv"),
            ("orm: (roughness: -0.1)", "orm.roughness"),
            ("orm: (occlusion: 1.1)", "orm.occlusion"),
            ("orm: (metal: NaN)", "orm.metal"),
            ("height: (uv: 2)", "height.uv"),
            (
                r#"height: (texture: "textures/T_Height.tga")"#,
                "height.texture",
            ),
            (
                "base_colour: (colour: (1.0, NaN, 1.0))",
                "base_colour.colour",
            ),
            ("emissive: (colour: (1.0, 1.0, -0.5))", "emissive.colour"),
            (
                "mode: Foliage, subsurface: (colour: (0.5, -0.1, 0.5))",
                "subsurface.colour",
            ),
            ("mode: Foliage, subsurface: (uv: 2)", "subsurface.uv"),
            ("mode: Glass, subsurface: ()", "subsurface"),
            ("mode: Glass, glass: (tint: (1.0, 1.5, 1.0))", "glass.tint"),
            ("mode: Glass, glass: (tint: (1.0, NaN, 1.0))", "glass.tint"),
            ("mode: Glass, glass: (opacity: -0.1)", "glass.opacity"),
            ("mode: Cutout, glass: ()", "glass"),
            ("mode: Opaque, subsurface: ()", "subsurface"),
            (
                r#"base_colour: (texture: "../outside.png")"#,
                "base_colour.texture",
            ),
            (r#"normal: (texture: "a.jpg")"#, "normal.texture"),
            (r#"orm: (texture: "textures/T_Crate_ORM")"#, "orm.texture"),
            (
                r#"emissive: (texture: "textures\\T_Sign.png")"#,
                "emissive.texture",
            ),
        ] {
            let refused =
                parse_record::<MaterialSettings>(&format!(r#"(surface: "wood", {written})"#));
            assert!(
                matches!(&refused, Err(DataError::OutOfRange { field: found, .. }) if *found == field),
                "{written}: {refused:?}"
            );
        }
    }

    #[test]
    fn an_unknown_mode_or_an_unknown_field_of_a_map_is_refused() {
        for written in [
            "mode: Translucent",
            r#"mode: "Opaque""#,
            "glass: (tint: (1.0, 1.0, 1.0), roughness: 0.1)",
            "glass: (tint: 1.0)",
            "normal: (strength: 2.0)",
            r#"orm: (texture: "textures/T_Crate_ORM.png", specular: 0.5)"#,
            "base_colour: Some((uv: 1))",
            "normal: (compression: Bc5)",
            "orm: (compression: true)",
        ] {
            let refused =
                parse_record::<MaterialSettings>(&format!(r#"(surface: "wood", {written})"#));
            assert!(
                matches!(refused, Err(DataError::Syntax { .. })),
                "{written}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_layered_material_names_three_materials_and_its_sharpness() {
        let material: MaterialSettings = parse_record(LAYERED).unwrap();
        assert_eq!(
            material,
            MaterialSettings {
                sheet_thickness_cm: Some(12.0),
                layers: Some(LayerSettings {
                    materials: ["M_Brick", "M_Plaster", "M_Dirt"].map(str::to_owned),
                    sharpness: 0.8,
                }),
                ..MaterialSettings::of_surface("brick")
            }
        );
        let soft: MaterialSettings = parse_record(
            r#"(surface: "brick", layers: (materials: ("M_Brick", "M_Plaster", "M_Dirt")))"#,
        )
        .unwrap();
        assert_eq!(
            soft.layers.map(|layers| layers.sharpness),
            Some(DEFAULT_LAYER_SHARPNESS)
        );
    }

    #[test]
    fn a_layered_material_that_draws_by_itself_or_names_no_material_is_refused() {
        const NAMES: &str = r#"materials: ("M_Brick", "M_Plaster", "M_Dirt")"#;
        for (written, field) in [
            (
                format!(r"layers: ({NAMES}), base_colour: (colour: (1.0, 1.0, 1.0))"),
                "layers",
            ),
            (format!("layers: ({NAMES}), tiling: (2.0, 2.0)"), "layers"),
            (format!("layers: ({NAMES}), mode: Cutout"), "layers"),
            (format!("layers: ({NAMES}), height: ()"), "layers"),
            (format!("layers: ({NAMES}), two_sided: true"), "layers"),
            (format!("layers: ({NAMES}), glass: ()"), "layers"),
            (format!("layers: ({NAMES}), subsurface: ()"), "layers"),
            (
                format!("layers: ({NAMES}, sharpness: 1.5)"),
                "layers.sharpness",
            ),
            (
                format!("layers: ({NAMES}, sharpness: NaN)"),
                "layers.sharpness",
            ),
            (
                r#"layers: (materials: ("M_Brick", " ", "M_Dirt"))"#.to_owned(),
                "layers.materials",
            ),
            (
                r#"layers: (materials: ("M_Brick", "M_Plaster", "../M_Dirt"))"#.to_owned(),
                "layers.materials",
            ),
        ] {
            let refused =
                parse_record::<MaterialSettings>(&format!(r#"(surface: "brick", {written})"#));
            assert!(
                matches!(&refused, Err(DataError::OutOfRange { field: found, .. }) if *found == field),
                "{written}: {refused:?}"
            );
        }
        for written in [
            r#"layers: (materials: ("M_Brick", "M_Plaster"))"#,
            r#"layers: (materials: ("M_Brick", "M_Plaster", "M_Dirt", "M_Moss"))"#,
            r#"layers: (materials: ("M_Brick", "M_Plaster", "M_Dirt"), contrast: 1.0)"#,
            "layers: ()",
        ] {
            let refused =
                parse_record::<MaterialSettings>(&format!(r#"(surface: "brick", {written})"#));
            assert!(
                matches!(refused, Err(DataError::Syntax { .. })),
                "{written}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_material_is_solid_unless_its_file_declares_a_sheet() {
        let solid: MaterialSettings = parse_record(r#"(surface: "wood")"#).unwrap();
        assert_eq!(solid.sheet_thickness_cm, None);
        // The thickness is written as it is.
        let sheet: MaterialSettings =
            parse_record(r#"(surface: "wood", sheet_thickness_cm: 2.0)"#).unwrap();
        assert_eq!(sheet.sheet_thickness_cm, Some(2.0));
        for thickness in ["0.0", "-1.0", "NaN", "inf"] {
            let refused = parse_record::<MaterialSettings>(&format!(
                r#"(surface: "wood", sheet_thickness_cm: {thickness})"#
            ));
            assert!(
                matches!(
                    refused,
                    Err(DataError::OutOfRange {
                        field: "sheet_thickness_cm",
                        ..
                    })
                ),
                "{thickness}: {refused:?}"
            );
        }
        assert!(parse_record::<MaterialSettings>(r#"(surface: "wood", thickness: 2.0)"#).is_err());
    }
}
