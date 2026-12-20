//! Materials: how a surface is drawn, the engine's standard material, as
//! Unreal's Default Lit; and the table of the materials of a frame, as the
//! shaders read it.

use std::collections::HashMap;

use coriolis_core::math::{Vec2, Vec3};

use crate::error::RenderError;
use crate::interface::{
    MATERIAL_BASE_COLOUR_UV1, MATERIAL_CUTOUT, MATERIAL_EMISSIVE_UV1, MATERIAL_FLIP_GREEN,
    MATERIAL_NORMAL_UV1, MATERIAL_OCCLUSION_UV1, MATERIAL_ROUGHNESS_METAL_UV1, MATERIAL_TWO_SIDED,
    MAX_MATERIALS, MaterialRecord, NO_TEXTURE,
};
use crate::scene::{MISSING_TEXTURE, TextureHandle, table_place};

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

/// Number of 32-bit words of a material as the shaders read it.
const MATERIAL_WORDS: usize = size_of::<MaterialRecord>() / size_of::<u32>();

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
        }
    }

    /// Whether one of its maps reads `texture`.
    pub(crate) fn uses(&self, texture: TextureHandle) -> bool {
        self.maps()
            .into_iter()
            .flatten()
            .any(|map| map.texture == Some(texture))
    }

    /// Its maps: base colour, normal, occlusion, roughness and metal,
    /// emissive.
    fn maps(&self) -> [Option<MaterialMap>; 5] {
        [
            self.base_colour_map,
            self.normal_map,
            self.occlusion_map,
            self.roughness_metal_map,
            self.emissive_map,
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
        ]) {
            if map.is_some_and(|map| map.second_uv) {
                flags |= flag;
            }
        }
        for (is_set, flag) in [
            (self.two_sided, MATERIAL_TWO_SIDED),
            (self.cutout.is_some(), MATERIAL_CUTOUT),
            (self.flip_green, MATERIAL_FLIP_GREEN),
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
            base_colour_map: place(self.base_colour_map, MISSING_TEXTURE)?,
            normal_map: place(self.normal_map, NO_TEXTURE)?,
            occlusion_map: place(self.occlusion_map, NO_TEXTURE)?,
            roughness_metal_map: place(self.roughness_metal_map, NO_TEXTURE)?,
            emissive_map: place(self.emissive_map, NO_TEXTURE)?,
            flags,
            padding_0: 0,
            padding_1: 0,
        })
    }
}

/// The materials of a batch as the shaders read them, each once however
/// many instances wear it. A table may start after another in the table of
/// the frame: the scene's first, then that of what moves.
#[derive(Debug, Default)]
pub(crate) struct MaterialTable {
    records: Vec<MaterialRecord>,
    /// The place of each material among the materials of the frame, by its
    /// words.
    places: HashMap<[u32; MATERIAL_WORDS], u32>,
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

    /// The place of a material among the materials of the frame, added to
    /// the table unless an equal one is there. `holds_texture` says
    /// whether the renderer holds a texture at a place.
    ///
    /// # Errors
    ///
    /// Fails when a map names a texture the renderer does not hold, or when
    /// the frame would hold more materials than the renderer can.
    pub(crate) fn place(
        &mut self,
        material: &Material,
        holds_texture: impl Fn(u32) -> bool,
    ) -> Result<u32, RenderError> {
        let record = material.record(holds_texture)?;
        let words: [u32; MATERIAL_WORDS] = bytemuck::cast(record);
        if let Some(place) = self.places.get(&words) {
            return Ok(*place);
        }
        let place = self.end()?;
        if place >= MAX_MATERIALS {
            return Err(RenderError::TooManyMaterials);
        }
        self.records.push(record);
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
                record.emissive_map
            ],
            [NO_TEXTURE; 5]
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
        };
        let record = material.record(|place| place < 6).unwrap();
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
                record.emissive_map
            ],
            [1, 2, 3, 4, 5]
        );
        assert_eq!(
            record.flags,
            MATERIAL_TWO_SIDED
                | MATERIAL_CUTOUT
                | MATERIAL_FLIP_GREEN
                | MATERIAL_NORMAL_UV1
                | MATERIAL_OCCLUSION_UV1
                | MATERIAL_EMISSIVE_UV1
        );
        for (one, other) in [
            (MATERIAL_BASE_COLOUR_UV1, MATERIAL_NORMAL_UV1),
            (MATERIAL_NORMAL_UV1, MATERIAL_OCCLUSION_UV1),
            (MATERIAL_OCCLUSION_UV1, MATERIAL_ROUGHNESS_METAL_UV1),
            (MATERIAL_ROUGHNESS_METAL_UV1, MATERIAL_EMISSIVE_UV1),
        ] {
            assert_eq!(one & other, 0);
        }
        assert!(material.uses(TextureHandle(4)));
        assert!(!material.uses(TextureHandle(6)));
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
            MaterialTable::default().place(&material, |place| place < 7),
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
            .map(|material| scene.place(material, |_| true).unwrap())
            .collect();
        assert_eq!(places, [0, 1, 0, 1, 2]);
        assert_eq!(scene.records().len(), 3);
        assert_eq!(scene.end().unwrap(), 3);
        // What moves follows the scene in the table of the frame.
        let mut moving = MaterialTable::starting_at(scene.end().unwrap());
        assert_eq!(moving.place(&red, |_| true).unwrap(), 3);
        assert_eq!(moving.records()[0], scene.records()[0]);
    }

    #[test]
    fn a_frame_holds_no_more_materials_than_the_renderer_can() {
        let mut table = MaterialTable::starting_at(MAX_MATERIALS - 1);
        assert!(table.place(&Material::plain(RED), |_| true).is_ok());
        assert!(matches!(
            table.place(&Material::plain(Vec3::ONE), |_| true),
            Err(RenderError::TooManyMaterials)
        ));
    }
}
