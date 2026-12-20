//! Materials: how a surface is drawn, the engine's standard material, as
//! Unreal's Default Lit; and the table of the materials of a frame, as the
//! shaders read it.

use std::collections::HashMap;

use coriolis_core::content::LAYER_COUNT;
use coriolis_core::math::{Vec2, Vec3};

use crate::error::RenderError;
use crate::interface::{
    MATERIAL_BASE_COLOUR_UV1, MATERIAL_CUTOUT, MATERIAL_EMISSIVE_UV1, MATERIAL_FLIP_GREEN,
    MATERIAL_FOLIAGE, MATERIAL_GLASS, MATERIAL_HEIGHT_UV1, MATERIAL_LAYERED, MATERIAL_NORMAL_UV1,
    MATERIAL_OCCLUSION_UV1, MATERIAL_ROUGHNESS_METAL_UV1, MATERIAL_SUBSURFACE_UV1,
    MATERIAL_TINT_BY_BASE_COLOUR, MATERIAL_TWO_SIDED, MAX_MATERIALS, MaterialRecord, NO_TEXTURE,
};
use crate::scene::{MISSING_TEXTURE, TextureHandle, table_place};
use crate::shading::layer_contrast;

/// PROVISIONAL (step 9 brings exposure): the luminance, in nits (cd/m²),
/// that the screen shows as full white. Emissive light in nits is divided
/// by it, so that 1000 nits shows white and anything brighter saturates
/// until exposure exists.
pub const PROVISIONAL_SCREEN_NITS: f32 = 1000.0;

/// Roughness of a plain material: fully rough, so that the sun leaves no
/// visible highlight on it, as on the surfaces lit before materials.
const PLAIN_ROUGHNESS: f32 = 1.0;

/// A value that leaves what it multiplies as it is.
const UNCHANGED: f32 = 1.0;

/// Where a material reads one of its maps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialMap {
    /// The texture; none when it could not be used: a base colour then
    /// shows the missing-texture pattern, any other map is left out.
    pub texture: Option<TextureHandle>,
    /// Read through the second texture coordinates (`uv1`) rather than
    /// the first.
    pub second_uv: bool,
}

/// How light goes through a surface besides what it reflects.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Transmission {
    /// None: the surface is opaque, or cut out.
    #[default]
    Opaque,
    /// Foliage, Unreal's Two Sided Foliage: where the sun is behind it, it
    /// lights up in its subsurface colour.
    Foliage {
        /// The linear subsurface colour, multiplying its map.
        colour: Vec3,
        /// The subsurface map (sRGB).
        map: Option<MaterialMap>,
        /// Whether that colour is multiplied with the base colour too.
        tinted_by_base_colour: bool,
    },
    /// Glass, Unreal's Translucent: what is behind shows through, filtered
    /// by its tint, under a reflection that grows at grazing angles. Its
    /// opacity, times the alpha of its base colour map unless it is cut
    /// out, is how much of it is covered by what its maps say, dirt or
    /// mist, lit as an opaque surface.
    Glass {
        /// The share of each colour of what is behind that comes through
        /// its clear part, linear.
        tint: Vec3,
        /// How much that clear part hides what is behind it, from 0 to 1.
        opacity: f32,
        /// Whether the tint is multiplied with the base colour too.
        tinted_by_base_colour: bool,
    },
}

/// How a surface is drawn: the engine's standard material, Unreal's Default
/// Lit. Every value multiplies its map, and stands alone when there is no
/// map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    /// Base colour, linear.
    pub base_colour: Vec3,
    /// Opacity: multiplies the alpha of the base colour map, the result
    /// being compared with the threshold of a cutout.
    pub opacity: f32,
    /// The base colour map (sRGB), with its alpha.
    pub base_colour_map: Option<MaterialMap>,
    /// The normal map, in the tangent space of the mesh, OpenGL
    /// convention unless `flip_green` says otherwise.
    pub normal_map: Option<MaterialMap>,
    /// What multiplies the x and y of the normal map: 0 flattens it.
    pub normal_scale: f32,
    /// Whether the normal map follows the DirectX convention: its green
    /// channel is turned around.
    pub flip_green: bool,
    /// Strength of the occlusion map, from 0 to 1: the occlusion is
    /// `mix(1, map.r, occlusion)`, and 1 without a map. It darkens only
    /// the light of the sky, never the sun's.
    pub occlusion: f32,
    /// The occlusion map, read in its red channel.
    pub occlusion_map: Option<MaterialMap>,
    /// Roughness, from 0 (mirror) to 1.
    pub roughness: f32,
    /// Metal, from 0 (dielectric) to 1 (metal).
    pub metal: f32,
    /// The map of roughness (green) and metal (blue), as glTF's and the
    /// ORM textures of Substance Painter both pack them.
    pub roughness_metal_map: Option<MaterialMap>,
    /// Light emitted, linear, in nits (cd/m²): multiplies the emissive map
    /// (sRGB).
    pub emissive_nits: Vec3,
    /// The emissive map.
    pub emissive_map: Option<MaterialMap>,
    /// What multiplies the first texture coordinates of the maps read
    /// through them; the second ones are never tiled.
    pub tiling: Vec2,
    /// The alpha threshold of a cutout: pixels whose alpha is below it are
    /// left out, in every pass. None for an opaque material.
    pub cutout: Option<f32>,
    /// Whether it is drawn from both sides, the back with its normal turned
    /// around; such a surface is never left out for facing away.
    pub two_sided: bool,
    /// The height map, read in its red channel: what a layered material
    /// lays this one by when it is one of its layers.
    pub height_map: Option<MaterialMap>,
    /// How light goes through it.
    pub transmission: Transmission,
}

impl Material {
    /// A plain, fully rough, non-metallic, opaque, one-sided material of
    /// this linear colour, without maps.
    #[must_use]
    pub const fn plain(base_colour: Vec3) -> Self {
        Self {
            base_colour,
            opacity: UNCHANGED,
            base_colour_map: None,
            normal_map: None,
            normal_scale: UNCHANGED,
            flip_green: false,
            occlusion: UNCHANGED,
            occlusion_map: None,
            roughness: PLAIN_ROUGHNESS,
            metal: 0.0,
            roughness_metal_map: None,
            emissive_nits: Vec3::ZERO,
            emissive_map: None,
            tiling: Vec2::ONE,
            cutout: None,
            two_sided: false,
            height_map: None,
            transmission: Transmission::Opaque,
        }
    }

    /// Whether what is behind it shows through: glass.
    #[must_use]
    pub fn is_transparent(&self) -> bool {
        matches!(self.transmission, Transmission::Glass { .. })
    }

    /// Whether one of its maps reads `texture`.
    fn uses(&self, texture: TextureHandle) -> bool {
        self.maps()
            .into_iter()
            .flatten()
            .any(|map| map.texture == Some(texture))
    }

    /// Its maps: base colour, normal, occlusion, roughness and metal,
    /// emissive, height, subsurface.
    fn maps(&self) -> [Option<MaterialMap>; 7] {
        let subsurface = match self.transmission {
            Transmission::Foliage { map, .. } => map,
            Transmission::Opaque | Transmission::Glass { .. } => None,
        };
        [
            self.base_colour_map,
            self.normal_map,
            self.occlusion_map,
            self.roughness_metal_map,
            self.emissive_map,
            self.height_map,
            subsurface,
        ]
    }

    /// The material as the shaders read it. `holds_texture` says whether
    /// the renderer holds a texture at a place.
    ///
    /// # Errors
    ///
    /// Fails when a map names a texture the renderer does not hold.
    fn record(&self, holds_texture: impl Fn(u32) -> bool) -> Result<MaterialRecord, RenderError> {
        let place = |map: Option<MaterialMap>, missing: u32| match map {
            None => Ok(NO_TEXTURE),
            Some(MaterialMap { texture: None, .. }) => Ok(missing),
            Some(MaterialMap {
                texture: Some(texture),
                ..
            }) => {
                if holds_texture(texture.0) {
                    Ok(texture.0)
                } else {
                    Err(RenderError::UnknownHandle)
                }
            }
        };
        let mut flags = 0;
        for (map, flag) in self.maps().into_iter().zip([
            MATERIAL_BASE_COLOUR_UV1,
            MATERIAL_NORMAL_UV1,
            MATERIAL_OCCLUSION_UV1,
            MATERIAL_ROUGHNESS_METAL_UV1,
            MATERIAL_EMISSIVE_UV1,
            MATERIAL_HEIGHT_UV1,
            MATERIAL_SUBSURFACE_UV1,
        ]) {
            if map.is_some_and(|map| map.second_uv) {
                flags |= flag;
            }
        }
        let (transmission, subsurface_map, transmission_flag, is_tinted) = match self.transmission {
            Transmission::Opaque => ([0.0; 4], None, 0, false),
            Transmission::Foliage {
                colour,
                map,
                tinted_by_base_colour,
            } => (
                colour.extend(0.0).to_array(),
                map,
                MATERIAL_FOLIAGE,
                tinted_by_base_colour,
            ),
            Transmission::Glass {
                tint,
                opacity,
                tinted_by_base_colour,
            } => (
                tint.extend(opacity).to_array(),
                None,
                MATERIAL_GLASS,
                tinted_by_base_colour,
            ),
        };
        flags |= transmission_flag;
        for (is_set, flag) in [
            (self.two_sided, MATERIAL_TWO_SIDED),
            (self.cutout.is_some(), MATERIAL_CUTOUT),
            (self.flip_green, MATERIAL_FLIP_GREEN),
            (is_tinted, MATERIAL_TINT_BY_BASE_COLOUR),
        ] {
            if is_set {
                flags |= flag;
            }
        }
        Ok(MaterialRecord {
            base_colour_opacity: self.base_colour.extend(self.opacity).to_array(),
            emissive_normal_scale: (self.emissive_nits / PROVISIONAL_SCREEN_NITS)
                .extend(self.normal_scale)
                .to_array(),
            factors: [
                self.roughness,
                self.metal,
                self.occlusion,
                self.cutout.unwrap_or(0.0),
            ],
            tiling: [self.tiling.x, self.tiling.y, 0.0, 0.0],
            transmission,
            base_colour_map: place(self.base_colour_map, MISSING_TEXTURE)?,
            normal_map: place(self.normal_map, NO_TEXTURE)?,
            occlusion_map: place(self.occlusion_map, NO_TEXTURE)?,
            roughness_metal_map: place(self.roughness_metal_map, NO_TEXTURE)?,
            emissive_map: place(self.emissive_map, NO_TEXTURE)?,
            flags,
            height_map: place(self.height_map, NO_TEXTURE)?,
            subsurface_map: place(subsurface_map, NO_TEXTURE)?,
        })
    }
}

/// A layered material: three materials mixed by the colour painted on the
/// vertices, as Unreal's Material Layers. Each layer keeps its maps and its
/// tiling; it is drawn opaque, from one side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayeredMaterial {
    /// The layers: the first where the vertex colour is black, the second
    /// where it is red, the third where it is green.
    pub layers: [Material; LAYER_COUNT],
    /// How hard the transitions are, from 0, soft, to 1, sharp.
    pub sharpness: f32,
}

impl LayeredMaterial {
    /// What heads its layers in the table: the flag that says the layers
    /// follow, and the contrast of their transitions.
    fn header(&self) -> MaterialRecord {
        MaterialRecord {
            tiling: [0.0, 0.0, layer_contrast(self.sharpness), 0.0],
            base_colour_map: NO_TEXTURE,
            normal_map: NO_TEXTURE,
            occlusion_map: NO_TEXTURE,
            roughness_metal_map: NO_TEXTURE,
            emissive_map: NO_TEXTURE,
            flags: MATERIAL_LAYERED,
            height_map: NO_TEXTURE,
            subsurface_map: NO_TEXTURE,
            ..bytemuck::Zeroable::zeroed()
        }
    }
}

/// How the triangles of an instance are drawn: one material, or layers.
#[derive(Debug, Clone, PartialEq)]
pub enum Look {
    /// The engine's standard material, Unreal's Default Lit.
    Standard(Material),
    /// Three materials mixed by vertex colour.
    Layered(Box<LayeredMaterial>),
}

impl From<Material> for Look {
    fn from(material: Material) -> Self {
        Self::Standard(material)
    }
}

impl Look {
    /// Whether it is drawn from both sides: never for layers.
    #[must_use]
    pub fn two_sided(&self) -> bool {
        match self {
            Self::Standard(material) => material.two_sided,
            Self::Layered(_) => false,
        }
    }

    /// Whether what is behind it shows through: never for layers.
    #[must_use]
    pub fn is_transparent(&self) -> bool {
        match self {
            Self::Standard(material) => material.is_transparent(),
            Self::Layered(_) => false,
        }
    }

    /// Whether one of its maps reads `texture`.
    pub(crate) fn uses(&self, texture: TextureHandle) -> bool {
        match self {
            Self::Standard(material) => material.uses(texture),
            Self::Layered(layered) => layered.layers.iter().any(|layer| layer.uses(texture)),
        }
    }

    /// Its records as the shaders read them, one after the other: the
    /// material, or the head of the layers then each layer.
    fn records(
        &self,
        holds_texture: &impl Fn(u32) -> bool,
    ) -> Result<Vec<MaterialRecord>, RenderError> {
        match self {
            Self::Standard(material) => Ok(vec![material.record(holds_texture)?]),
            Self::Layered(layered) => {
                let mut records = Vec::with_capacity(LAYER_COUNT + 1);
                records.push(layered.header());
                for layer in &layered.layers {
                    records.push(layer.record(holds_texture)?);
                }
                Ok(records)
            }
        }
    }
}

/// The materials of a batch as the shaders read them, each once however
/// many instances wear it, a layered material followed by its layers. A
/// table may start after another in the table of the frame: the scene's
/// first, then that of what moves.
#[derive(Debug, Default)]
pub(crate) struct MaterialTable {
    records: Vec<MaterialRecord>,
    /// The place of each look among the materials of the frame, by the
    /// words of its records.
    places: HashMap<Vec<u32>, u32>,
    /// Place of its first material among the materials of the frame.
    first: u32,
}

impl MaterialTable {
    /// An empty table whose first material is at `first` among the
    /// materials of the frame.
    pub(crate) fn starting_at(first: u32) -> Self {
        Self {
            first,
            ..Self::default()
        }
    }

    /// The place of a look among the materials of the frame, added to the
    /// table unless an equal one is there: that of the material, or of the
    /// head of the layers. `holds_texture` says whether the renderer holds
    /// a texture at a place.
    ///
    /// # Errors
    ///
    /// Fails when a map names a texture the renderer does not hold, or when
    /// the frame would hold more materials than the renderer can.
    pub(crate) fn place(
        &mut self,
        look: &Look,
        holds_texture: impl Fn(u32) -> bool,
    ) -> Result<u32, RenderError> {
        let records = look.records(&holds_texture)?;
        let words: Vec<u32> = bytemuck::cast_slice(&records).to_vec();
        if let Some(place) = self.places.get(&words) {
            return Ok(*place);
        }
        let place = self.end()?;
        let last = place.saturating_add(table_place(records.len())?);
        if last > MAX_MATERIALS {
            return Err(RenderError::TooManyMaterials);
        }
        self.records.extend(records);
        self.places.insert(words, place);
        Ok(place)
    }

    /// The materials, in the order of their places.
    pub(crate) fn records(&self) -> &[MaterialRecord] {
        &self.records
    }

    /// The place after its last material: where a table that follows it
    /// starts.
    pub(crate) fn end(&self) -> Result<u32, RenderError> {
        Ok(self.first + table_place(self.records.len())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Vec3 = Vec3::new(1.0, 0.0, 0.0);

    fn map(place: u32, second_uv: bool) -> MaterialMap {
        MaterialMap {
            texture: Some(TextureHandle(place)),
            second_uv,
        }
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn a_plain_material_has_no_map_and_is_fully_rough() {
        let record = Material::plain(RED).record(|_| true).unwrap();
        assert_eq!(record.base_colour_opacity, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(record.factors, [1.0, 0.0, 1.0, 0.0]);
        assert_eq!(record.tiling[..2], [1.0, 1.0]);
        assert_eq!(record.emissive_normal_scale, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(
            [
                record.base_colour_map,
                record.normal_map,
                record.occlusion_map,
                record.roughness_metal_map,
                record.emissive_map,
                record.height_map
            ],
            [NO_TEXTURE; 6]
        );
        assert_eq!(record.flags, 0);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the values are copied, or divided by a power of ten into the float nearest the literal"
    )]
    fn every_value_and_map_of_a_material_reaches_the_shaders() {
        let material = Material {
            base_colour: Vec3::new(0.5, 0.25, 1.0),
            opacity: 0.75,
            base_colour_map: Some(map(1, false)),
            normal_map: Some(map(2, true)),
            normal_scale: 0.5,
            flip_green: true,
            occlusion: 0.8,
            occlusion_map: Some(map(3, true)),
            roughness: 0.4,
            metal: 0.9,
            roughness_metal_map: Some(map(4, false)),
            emissive_nits: Vec3::new(800.0, 160.0, 0.0),
            emissive_map: Some(map(5, true)),
            tiling: Vec2::new(2.0, 3.0),
            cutout: Some(0.5),
            two_sided: true,
            height_map: Some(map(6, true)),
            transmission: Transmission::Opaque,
        };
        let record = material.record(|place| place < 7).unwrap();
        assert_eq!(record.base_colour_opacity, [0.5, 0.25, 1.0, 0.75]);
        // Emissive light reaches the shaders in units of the screen.
        assert_eq!(record.emissive_normal_scale, [0.8, 0.16, 0.0, 0.5]);
        assert_eq!(record.factors, [0.4, 0.9, 0.8, 0.5]);
        assert_eq!(record.tiling, [2.0, 3.0, 0.0, 0.0]);
        assert_eq!(
            [
                record.base_colour_map,
                record.normal_map,
                record.occlusion_map,
                record.roughness_metal_map,
                record.emissive_map,
                record.height_map
            ],
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(
            record.flags,
            MATERIAL_TWO_SIDED
                | MATERIAL_CUTOUT
                | MATERIAL_FLIP_GREEN
                | MATERIAL_NORMAL_UV1
                | MATERIAL_OCCLUSION_UV1
                | MATERIAL_EMISSIVE_UV1
                | MATERIAL_HEIGHT_UV1
        );
        for (one, other) in [
            (MATERIAL_BASE_COLOUR_UV1, MATERIAL_NORMAL_UV1),
            (MATERIAL_NORMAL_UV1, MATERIAL_OCCLUSION_UV1),
            (MATERIAL_OCCLUSION_UV1, MATERIAL_ROUGHNESS_METAL_UV1),
            (MATERIAL_ROUGHNESS_METAL_UV1, MATERIAL_EMISSIVE_UV1),
            (MATERIAL_EMISSIVE_UV1, MATERIAL_HEIGHT_UV1),
            (MATERIAL_HEIGHT_UV1, MATERIAL_LAYERED),
            (MATERIAL_LAYERED, MATERIAL_FOLIAGE),
            (MATERIAL_FOLIAGE, MATERIAL_GLASS),
            (MATERIAL_GLASS, MATERIAL_TINT_BY_BASE_COLOUR),
            (MATERIAL_TINT_BY_BASE_COLOUR, MATERIAL_SUBSURFACE_UV1),
        ] {
            assert_eq!(one & other, 0);
        }
        assert_eq!(record.transmission, [0.0; 4]);
        assert_eq!(record.subsurface_map, NO_TEXTURE);
        assert!(material.uses(TextureHandle(4)));
        assert!(material.uses(TextureHandle(6)));
        assert!(!material.uses(TextureHandle(7)));
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "the values are copied unchanged")]
    fn foliage_and_glass_reach_the_shaders_with_their_colours() {
        let leaf = Material {
            two_sided: true,
            cutout: Some(0.5),
            transmission: Transmission::Foliage {
                colour: Vec3::new(0.5, 1.0, 0.25),
                map: Some(map(8, true)),
                tinted_by_base_colour: false,
            },
            ..Material::plain(RED)
        };
        assert!(!leaf.is_transparent());
        assert!(leaf.uses(TextureHandle(8)));
        let record = leaf.record(|_| true).unwrap();
        assert_eq!(record.transmission, [0.5, 1.0, 0.25, 0.0]);
        assert_eq!(record.subsurface_map, 8);
        assert_eq!(
            record.flags,
            MATERIAL_TWO_SIDED | MATERIAL_CUTOUT | MATERIAL_FOLIAGE | MATERIAL_SUBSURFACE_UV1
        );
        let pane = Material {
            opacity: 0.1,
            transmission: Transmission::Glass {
                tint: Vec3::new(0.6, 0.85, 1.0),
                opacity: 0.2,
                tinted_by_base_colour: true,
            },
            ..Material::plain(RED)
        };
        assert!(pane.is_transparent());
        assert!(Look::from(pane).is_transparent());
        let record = pane.record(|_| true).unwrap();
        assert_eq!(record.transmission, [0.6, 0.85, 1.0, 0.2]);
        assert_eq!(record.base_colour_opacity[3], 0.1);
        assert_eq!(record.subsurface_map, NO_TEXTURE);
        assert_eq!(record.flags, MATERIAL_GLASS | MATERIAL_TINT_BY_BASE_COLOUR);
        // Layers are never seen through.
        assert!(!layered(1.0).is_transparent());
    }

    #[test]
    fn a_map_without_texture_shows_the_missing_pattern_for_base_colour_only() {
        let unusable = Some(MaterialMap {
            texture: None,
            second_uv: false,
        });
        let material = Material {
            base_colour_map: unusable,
            normal_map: unusable,
            emissive_map: unusable,
            ..Material::plain(RED)
        };
        let record = material.record(|_| false).unwrap();
        assert_eq!(record.base_colour_map, MISSING_TEXTURE);
        assert_eq!(record.normal_map, NO_TEXTURE);
        assert_eq!(record.emissive_map, NO_TEXTURE);
    }

    #[test]
    fn a_texture_the_renderer_does_not_hold_is_refused() {
        let material = Material {
            roughness_metal_map: Some(map(7, false)),
            ..Material::plain(RED)
        };
        assert!(matches!(
            MaterialTable::default().place(&material.into(), |place| place < 7),
            Err(RenderError::UnknownHandle)
        ));
    }

    #[test]
    fn equal_materials_share_one_place_after_the_table_before() {
        let mut scene = MaterialTable::starting_at(0);
        let red = Material::plain(RED);
        let rough_red = Material {
            roughness: 0.5,
            ..red
        };
        let places: Vec<u32> = [red, rough_red, red, rough_red, Material::plain(Vec3::ONE)]
            .iter()
            .map(|material| scene.place(&(*material).into(), |_| true).unwrap())
            .collect();
        assert_eq!(places, [0, 1, 0, 1, 2]);
        assert_eq!(scene.records().len(), 3);
        assert_eq!(scene.end().unwrap(), 3);
        // What moves follows the scene in the table of the frame.
        let mut moving = MaterialTable::starting_at(scene.end().unwrap());
        assert_eq!(moving.place(&red.into(), |_| true).unwrap(), 3);
        assert_eq!(moving.records()[0], scene.records()[0]);
    }

    #[test]
    fn a_frame_holds_no_more_materials_than_the_renderer_can() {
        let mut table = MaterialTable::starting_at(MAX_MATERIALS - 1);
        assert!(table.place(&Material::plain(RED).into(), |_| true).is_ok());
        assert!(matches!(
            table.place(&Material::plain(Vec3::ONE).into(), |_| true),
            Err(RenderError::TooManyMaterials)
        ));
    }

    /// Three layers, red, green and blue, the second with a height map.
    fn layered(sharpness: f32) -> Look {
        Look::Layered(Box::new(LayeredMaterial {
            layers: [
                Material::plain(RED),
                Material {
                    height_map: Some(map(4, false)),
                    ..Material::plain(Vec3::Y)
                },
                Material::plain(Vec3::Z),
            ],
            sharpness,
        }))
    }

    #[test]
    fn a_layered_material_is_its_head_then_its_layers_in_a_row() {
        let mut table = MaterialTable::starting_at(0);
        let red = table.place(&Material::plain(RED).into(), |_| true).unwrap();
        let place = table.place(&layered(1.0), |_| true).unwrap();
        assert_eq!((red, place), (0, 1));
        let records = table.records();
        assert_eq!(records.len(), 1 + 1 + LAYER_COUNT);
        let header = records[1];
        assert_eq!(header.flags, MATERIAL_LAYERED);
        assert!((header.tiling[2] - layer_contrast(1.0)).abs() < f32::EPSILON);
        assert_eq!(header.base_colour_map, NO_TEXTURE);
        // Its layers follow it, the first equal to the material placed
        // alone before: a layer is not shared with what wears it alone.
        assert_eq!(records[2], records[0]);
        assert_eq!(records[3].height_map, 4);
        assert_eq!(
            records[4].base_colour_opacity.map(f32::to_bits),
            [0.0, 0.0, 1.0, 1.0].map(f32::to_bits)
        );
        // The same layers share their place; another sharpness does not.
        assert_eq!(table.place(&layered(1.0), |_| true).unwrap(), 1);
        assert_eq!(table.place(&layered(0.0), |_| true).unwrap(), 5);
        assert!(layered(0.0).uses(TextureHandle(4)));
        assert!(!layered(0.0).uses(TextureHandle(5)));
        assert!(!layered(0.0).two_sided());
    }

    #[test]
    fn a_layered_material_fits_whole_or_not_at_all() {
        let mut table = MaterialTable::starting_at(MAX_MATERIALS - 3);
        assert!(matches!(
            table.place(&layered(0.5), |_| true),
            Err(RenderError::TooManyMaterials)
        ));
        assert!(table.records().is_empty());
        let mut table = MaterialTable::starting_at(MAX_MATERIALS - 4);
        assert!(table.place(&layered(0.5), |_| true).is_ok());
    }
}
