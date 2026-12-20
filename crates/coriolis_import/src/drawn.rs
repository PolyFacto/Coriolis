//! The material a part is drawn with: its glTF material with the
//! content's material file of the same name laid over it.

use coriolis_core::bytes::ByteWriter;
use coriolis_core::content::{
    Compression, ContentPath, DEFAULT_CUTOUT_THRESHOLD, DEFAULT_GLASS_OPACITY, EmissiveMap,
    LAYER_COUNT, LayerSettings, MaterialMode, MaterialSettings, SECOND_UV_SET, TextureMap,
    material_file,
};
use coriolis_core::encoded_texture::TextureEncoding;
use coriolis_core::fingerprint::Fingerprint;
use coriolis_core::math::{Vec2, Vec3};
use coriolis_core::texture::TextureRole;

use crate::compression::encoding_for;
use crate::material::{AlphaMode, GltfMaterial, SourceTexture};
use crate::source::GLTF_EMISSIVE_NITS;

/// How many times textures repeat over their texture coordinates when the
/// material file says nothing.
const DEFAULT_TILING: Vec2 = Vec2::ONE;

/// The colour of an emissive map the material file names without a
/// colour: the map alone decides.
const PLAIN_EMISSIVE: Vec3 = Vec3::ONE;

/// The subsurface colour of foliage whose map gives the colour alone, or
/// that says nothing: white, Unreal's default Subsurface Color, which the
/// base colour then tints.
const PLAIN_SUBSURFACE: Vec3 = Vec3::ONE;

/// One texture as the renderer holds it: an image, what it is used for,
/// for a base colour that is cut out the threshold its smaller versions
/// keep the outline for, and how it is encoded for the graphics card. The
/// same image used two ways is two textures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureKey {
    /// The PNG file, by the fingerprint of its bytes.
    pub image: Fingerprint,
    /// What it holds.
    pub role: TextureRole,
    /// The cutout threshold, as the bits of the number.
    cutout_bits: Option<u32>,
    /// How its texels are laid out on the graphics card.
    pub encoding: TextureEncoding,
}

impl TextureKey {
    /// The texture of `image` used as `role`, cut out at `cutout`, encoded
    /// as `encoding`.
    #[must_use]
    pub fn new(
        image: Fingerprint,
        role: TextureRole,
        cutout: Option<f32>,
        encoding: TextureEncoding,
    ) -> Self {
        Self {
            image,
            role,
            cutout_bits: cutout.map(f32::to_bits),
            encoding,
        }
    }

    /// The alpha threshold whose outline the smaller versions keep.
    #[must_use]
    pub fn cutout(&self) -> Option<f32> {
        self.cutout_bits.map(f32::from_bits)
    }

    /// What tells this texture from any other in the cache: its image, its
    /// role, its cutout and its encoding.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let place = |found: Option<usize>| {
            found
                .and_then(|place| u8::try_from(place).ok())
                .unwrap_or(u8::MAX)
        };
        let mut writer = ByteWriter::new();
        writer.u64(self.image.number());
        writer.u8(place(
            TextureRole::ALL.iter().position(|role| *role == self.role),
        ));
        writer.u8(place(
            TextureEncoding::ALL
                .iter()
                .position(|encoding| *encoding == self.encoding),
        ));
        writer.bool(self.cutout_bits.is_some());
        writer.u32(self.cutout_bits.unwrap_or_default());
        Fingerprint::of(writer.as_slice())
    }
}

/// Where a map of a material comes from: an image of the cache, or a file
/// of the content the material file names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// An image a glTF file carries, kept in the cache.
    Cache(Fingerprint),
    /// A PNG file of the content.
    Content(ContentPath),
}

/// One map of a drawn material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawnMap {
    /// The texture, or none when its image cannot be used: a base colour
    /// then shows the missing-texture pattern, any other map is left out.
    pub texture: Option<TextureKey>,
    /// Whether it is read through the second texture coordinates.
    pub second_uv: bool,
}

/// How light goes through a drawn material besides what it reflects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrawnTransmission {
    /// None: the material is opaque or cut out.
    Opaque,
    /// Foliage, Unreal's Two Sided Foliage: lit through from behind.
    Foliage {
        /// The linear colour it lights up in, multiplied with its map.
        colour: Vec3,
        /// Its map, sRGB.
        map: Option<DrawnMap>,
        /// Whether that colour is multiplied with the base colour too.
        tinted_by_base_colour: bool,
    },
    /// Glass, Unreal's Translucent: what is behind shows through.
    Glass {
        /// The share of each colour of what is behind that comes through
        /// clear glass, linear.
        tint: Vec3,
        /// How much clear glass hides what is behind it, from 0 to 1.
        opacity: f32,
        /// Whether the tint is multiplied with the base colour too, as
        /// glTF's transmission is.
        tinted_by_base_colour: bool,
    },
}

/// A material as the engine draws it. Every value multiplies the map of the
/// same name, as in glTF and Unreal's material instances.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnMaterial {
    /// Linear base colour.
    pub base_colour: Vec3,
    /// Opacity multiplied with the alpha of the base colour map, which a
    /// cut-out material compares with its threshold. On glass, how much of
    /// it is covered by what its maps say (dirt, mist), the rest being
    /// clear: multiplied with that alpha unless the glass is cut out.
    pub opacity: f32,
    /// The base colour map, sRGB with its alpha.
    pub base_colour_map: Option<DrawnMap>,
    /// The normal map, in the OpenGL convention.
    pub normal_map: Option<DrawnMap>,
    /// How much the normal map bends the surface.
    pub normal_scale: f32,
    /// Whether the green channel of the normal map is turned around: a map
    /// in the DirectX convention, Unreal's own.
    pub flip_green: bool,
    /// How much of the occlusion map applies, from 0 to 1.
    pub occlusion: f32,
    /// The occlusion map, read from its red channel.
    pub occlusion_map: Option<DrawnMap>,
    /// Roughness, from 0 for a mirror to 1.
    pub roughness: f32,
    /// How metallic the surface is, from 0 to 1.
    pub metal: f32,
    /// The map of roughness, in its green channel, and metal, in its blue
    /// channel.
    pub roughness_metal_map: Option<DrawnMap>,
    /// The light the surface gives off, linear, in nits (candelas per
    /// square metre).
    pub emissive_nits: Vec3,
    /// The emissive map, sRGB.
    pub emissive_map: Option<DrawnMap>,
    /// How many times the maps read through the first texture coordinates
    /// repeat over them.
    pub tiling: Vec2,
    /// The alpha threshold below which nothing is drawn, for a cut-out
    /// material.
    pub cutout: Option<f32>,
    /// Whether both faces of each triangle are drawn.
    pub two_sided: bool,
    /// The height map, read from its red channel: what a layered material
    /// lays its layers by.
    pub height_map: Option<DrawnMap>,
    /// How light goes through it.
    pub transmission: DrawnTransmission,
}

impl DrawnMaterial {
    /// The material that shows the missing-texture pattern: what a
    /// layered material that cannot be put together is drawn with.
    #[must_use]
    pub fn missing() -> Self {
        let mut material =
            resolve_material(&GltfMaterial::default(), None, &mut |_| Err(String::new())).material;
        material.base_colour_map = Some(DrawnMap {
            texture: None,
            second_uv: false,
        });
        material
    }

    /// Its maps: base colour, normal, occlusion, roughness and metal,
    /// emissive, height, subsurface.
    #[must_use]
    pub fn maps(&self) -> [Option<DrawnMap>; 7] {
        let subsurface = match self.transmission {
            DrawnTransmission::Foliage { map, .. } => map,
            DrawnTransmission::Opaque | DrawnTransmission::Glass { .. } => None,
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

    /// Whether what is behind it shows through: glass.
    #[must_use]
    pub fn is_transparent(&self) -> bool {
        matches!(self.transmission, DrawnTransmission::Glass { .. })
    }
}

/// A layered material as the engine draws it: three materials mixed by the
/// colour painted on the vertices, as Unreal's Material Layers.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnLayers {
    /// The layers: the first where the vertex colour is black, the second
    /// where it is red, the third where it is green.
    pub layers: [DrawnMaterial; LAYER_COUNT],
    /// How hard the transitions are, from 0, soft, to 1, sharp.
    pub sharpness: f32,
}

/// How the triangles that wear a material are drawn.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a map holds tens of materials, resolved when the content changes"
)]
pub enum MaterialDrawing {
    /// One material, Unreal's Default Lit.
    Standard(DrawnMaterial),
    /// Three materials mixed by vertex colour.
    Layered(DrawnLayers),
}

impl MaterialDrawing {
    /// The materials it draws with: itself, or its layers.
    #[must_use]
    pub fn materials(&self) -> &[DrawnMaterial] {
        match self {
            Self::Standard(material) => std::slice::from_ref(material),
            Self::Layered(layered) => &layered.layers,
        }
    }

    /// Every map of the materials it draws with.
    pub fn maps(&self) -> impl Iterator<Item = DrawnMap> + '_ {
        self.materials()
            .iter()
            .flat_map(DrawnMaterial::maps)
            .flatten()
    }

    /// Every texture it reads.
    pub fn textures(&self) -> impl Iterator<Item = TextureKey> + '_ {
        self.maps().filter_map(|map| map.texture)
    }
}

/// A material resolved, with the images its maps read and what is wrong
/// with its file.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The material as it is drawn.
    pub material: DrawnMaterial,
    /// Where each texture of the material comes from.
    pub images: Vec<(Fingerprint, ImageSource)>,
    /// What cannot be drawn as the file asks, each said whole.
    pub problems: Vec<String>,
}

/// Lays the material file `file`, if there is one, over the glTF material
/// `gltf`: for each map, the file's texture when it names one, else the
/// glTF's; for each value, the file's, else the glTF's. `fingerprint`
/// gives the fingerprint of a PNG file of the content, or why it cannot be
/// read.
pub fn resolve_material(
    gltf: &GltfMaterial,
    file: Option<&MaterialSettings>,
    fingerprint: &mut dyn FnMut(&ContentPath) -> Result<Fingerprint, String>,
) -> Resolved {
    let mut resolving = Resolving {
        fingerprint,
        images: Vec::new(),
        problems: Vec::new(),
    };
    let mode = mode_of(gltf, file);
    let cutout = cutout_threshold(gltf, file, mode);

    let base = file.and_then(|file| file.base_colour.as_ref());
    let base_colour_map = resolving.map(
        base.map(|map| map as &dyn TextureMap),
        gltf.base_colour_texture,
        TextureRole::BaseColour,
        cutout,
        "base_colour",
    );
    let normal = file.and_then(|file| file.normal.as_ref());
    let normal_map = resolving.map(
        normal.map(|map| map as &dyn TextureMap),
        gltf.normal_texture,
        TextureRole::Normal,
        None,
        "normal",
    );
    let orm = file.and_then(|file| file.orm.as_ref());
    let file_orm = orm.filter(|orm| orm.texture.is_some());
    let (occlusion_map, roughness_metal_map) = match file_orm {
        // One packed map: occlusion in red, roughness in green, metal in
        // blue, as Substance Painter's Unreal export writes it.
        Some(orm) => {
            let map = resolving.map(Some(orm), None, TextureRole::Data, None, "orm");
            (map, map)
        }
        None => (
            resolving.map(None, gltf.occlusion_texture, TextureRole::Data, None, "orm"),
            resolving.map(
                None,
                gltf.metal_roughness_texture,
                TextureRole::Data,
                None,
                "orm",
            ),
        ),
    };
    let emissive = file.and_then(|file| file.emissive.as_ref());
    let emissive_map = resolving.map(
        emissive.map(|map| map as &dyn TextureMap),
        gltf.emissive_texture,
        TextureRole::Emissive,
        None,
        "emissive",
    );

    let height = file.and_then(|file| file.height.as_ref());
    let height_map = resolving.map(
        height.map(|map| map as &dyn TextureMap),
        None,
        TextureRole::Height,
        None,
        "height",
    );

    let transmission = resolving.transmission(gltf, file, mode);
    let opacity = match transmission {
        DrawnTransmission::Glass { .. } => glass_coverage(gltf, file, cutout, base_colour_map),
        DrawnTransmission::Opaque | DrawnTransmission::Foliage { .. } => gltf.base_colour.w,
    };
    let material = DrawnMaterial {
        base_colour: base
            .and_then(|map| map.colour)
            .map_or_else(|| gltf.base_colour.truncate(), Vec3::from_array),
        opacity,
        base_colour_map,
        normal_map,
        normal_scale: gltf.normal_scale,
        flip_green: normal.is_some_and(|map| map.flip_green),
        occlusion: orm
            .and_then(|orm| orm.occlusion)
            .unwrap_or(gltf.occlusion_strength),
        occlusion_map,
        roughness: orm.and_then(|orm| orm.roughness).unwrap_or(gltf.roughness),
        metal: orm.and_then(|orm| orm.metal).unwrap_or(gltf.metal),
        roughness_metal_map,
        // An emissive map that cannot be read gives off nothing, rather
        // than its colour over the whole surface.
        emissive_nits: if emissive_map.is_some_and(|map| map.texture.is_none()) {
            Vec3::ZERO
        } else {
            emissive_nits(gltf, emissive)
        },
        emissive_map,
        tiling: file
            .and_then(|file| file.tiling)
            .map_or(DEFAULT_TILING, Vec2::from_array),
        cutout,
        // Foliage is always drawn from both sides, as Unreal's Two Sided
        // Foliage.
        two_sided: mode == MaterialMode::Foliage
            || file
                .and_then(|file| file.two_sided)
                .unwrap_or(gltf.double_sided),
        height_map,
        transmission,
    };
    Resolved {
        material,
        images: resolving.images,
        problems: resolving.problems,
    }
}

/// The mode a material is drawn in: its file's, else what its glTF says.
/// A transmission or the Blend mode make glass, a diffuse transmission
/// foliage, the Mask mode a cutout.
fn mode_of(gltf: &GltfMaterial, file: Option<&MaterialSettings>) -> MaterialMode {
    file.and_then(|file| file.mode).unwrap_or({
        if gltf.transmission > 0.0 || gltf.alpha == AlphaMode::Blend {
            MaterialMode::Glass
        } else if gltf.diffuse_transmission > 0.0 {
            MaterialMode::Foliage
        } else if matches!(gltf.alpha, AlphaMode::Mask(_)) {
            MaterialMode::Cutout
        } else {
            MaterialMode::Opaque
        }
    })
}

/// The alpha below which a material in `mode` is cut out, or nothing when
/// it is not: the file's threshold, else the glTF's when the glTF chose the
/// mode, else the default one. Glass is cut only where a threshold is set,
/// in its file or by its glTF's Mask mode: holes in a pane.
fn cutout_threshold(
    gltf: &GltfMaterial,
    file: Option<&MaterialSettings>,
    mode: MaterialMode,
) -> Option<f32> {
    let gltf_threshold = match gltf.alpha {
        AlphaMode::Mask(threshold) if file.and_then(|file| file.mode).is_none() => Some(threshold),
        AlphaMode::Opaque | AlphaMode::Mask(_) | AlphaMode::Blend => None,
    };
    let file_threshold = file.and_then(|file| file.cutout_threshold);
    match mode {
        MaterialMode::Opaque => None,
        MaterialMode::Cutout | MaterialMode::Foliage => Some(
            file_threshold
                .or(gltf_threshold)
                .unwrap_or(DEFAULT_CUTOUT_THRESHOLD),
        ),
        MaterialMode::Glass => file_threshold.or(gltf_threshold),
    }
}

/// How much of a glass material is covered by what its maps say, where it
/// is not cut out. Glass its file sets up is clear but where the alpha of
/// its base colour map says it is dirty; glass its glTF sets up is covered
/// by its alpha, as Blender's Blend mode, less what its transmission lets
/// through.
fn glass_coverage(
    gltf: &GltfMaterial,
    file: Option<&MaterialSettings>,
    cutout: Option<f32>,
    base_colour_map: Option<DrawnMap>,
) -> f32 {
    if is_glass_of_the_file(file) {
        if cutout.is_some() || base_colour_map.is_none() {
            0.0
        } else {
            gltf.base_colour.w
        }
    } else {
        let alpha = if gltf.alpha == AlphaMode::Blend {
            gltf.base_colour.w
        } else {
            1.0
        };
        alpha * (1.0 - gltf.transmission)
    }
}

/// Whether the file of a material sets it up as glass, rather than leaving
/// that to its glTF.
fn is_glass_of_the_file(file: Option<&MaterialSettings>) -> bool {
    file.is_some_and(|file| file.mode == Some(MaterialMode::Glass) || file.glass.is_some())
}

/// A material resolved, with the images its maps read and what is wrong
/// with its files: one material, or three layers.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedDrawing {
    /// How it is drawn: its layers, or the missing-texture pattern when
    /// one of them cannot be used.
    pub drawing: MaterialDrawing,
    /// Where each texture of its layers comes from.
    pub images: Vec<(Fingerprint, ImageSource)>,
    /// What cannot be drawn as the files ask, each said whole.
    pub problems: Vec<String>,
}

impl From<Resolved> for ResolvedDrawing {
    fn from(resolved: Resolved) -> Self {
        Self {
            drawing: MaterialDrawing::Standard(resolved.material),
            images: resolved.images,
            problems: resolved.problems,
        }
    }
}

/// Puts a layered material together from the materials it names: each is
/// read by `read`, which gives its file, or nothing when it has none, or
/// why it cannot be read, and laid over `gltf` of its name, the glTF
/// material a model wears under that name if any. A layer without a file,
/// unreadable or layered itself makes the whole material show the
/// missing-texture pattern. A layer is drawn opaque and from one side
/// whatever its file says.
pub fn resolve_layers(
    layers: &LayerSettings,
    read: &mut dyn FnMut(&str) -> Result<Option<MaterialSettings>, String>,
    gltf: &dyn Fn(&str) -> Option<GltfMaterial>,
    fingerprint: &mut dyn FnMut(&ContentPath) -> Result<Fingerprint, String>,
) -> ResolvedDrawing {
    let mut images = Vec::new();
    let mut problems = Vec::new();
    let mut resolved = Vec::with_capacity(LAYER_COUNT);
    for name in &layers.materials {
        let where_ = material_file(name).map_or_else(|_| name.clone(), |file| file.to_string());
        let file = match read(name) {
            Ok(Some(file)) if file.layers.is_some() => Err(format!(
                "its layer \"{name}\" is a layered material itself, which a layer cannot be"
            )),
            Ok(Some(file)) => Ok(file),
            Ok(None) => Err(format!(
                "its layer \"{name}\" has no material file: the content holds no {where_}"
            )),
            Err(reason) => Err(format!("its layer \"{name}\" cannot be read ({reason})")),
        };
        let file = match file {
            Ok(file) => file,
            Err(problem) => {
                problems.push(format!("{problem}: the missing-texture pattern shows"));
                continue;
            }
        };
        let layer = resolve_material(&gltf(name).unwrap_or_default(), Some(&file), fingerprint);
        let mut material = layer.material;
        if material.cutout.is_some()
            || material.two_sided
            || material.transmission != DrawnTransmission::Opaque
        {
            problems.push(format!(
                "its layer \"{name}\" is cut out, drawn from both sides, foliage or glass, \
                 which a layer is not: it is drawn opaque, from one side"
            ));
            material.cutout = None;
            material.two_sided = false;
            material.transmission = DrawnTransmission::Opaque;
        }
        problems.extend(
            layer
                .problems
                .into_iter()
                .map(|problem| format!("its layer \"{name}\" ({where_}): {problem}")),
        );
        for (image, source) in layer.images {
            if !images.iter().any(|(known, _)| *known == image) {
                images.push((image, source));
            }
        }
        resolved.push(material);
    }
    let drawing = if let Ok(layers_drawn) = <[DrawnMaterial; LAYER_COUNT]>::try_from(resolved) {
        MaterialDrawing::Layered(DrawnLayers {
            layers: layers_drawn,
            sharpness: layers.sharpness,
        })
    } else {
        images.clear();
        MaterialDrawing::Standard(DrawnMaterial::missing())
    };
    ResolvedDrawing {
        drawing,
        images,
        problems,
    }
}

/// The light a surface gives off, in nits: the file's colour times its
/// intensity, each standing in for the glTF's when left out.
fn emissive_nits(gltf: &GltfMaterial, file: Option<&EmissiveMap>) -> Vec3 {
    let colour = match file {
        Some(map) => map.colour.map_or(
            if map.texture.is_some() {
                PLAIN_EMISSIVE
            } else {
                gltf.emissive
            },
            Vec3::from_array,
        ),
        None => gltf.emissive,
    };
    colour * file.and_then(|map| map.nits).unwrap_or(GLTF_EMISSIVE_NITS)
}

/// What resolving a material gathers besides the material.
struct Resolving<'a> {
    fingerprint: &'a mut dyn FnMut(&ContentPath) -> Result<Fingerprint, String>,
    images: Vec<(Fingerprint, ImageSource)>,
    problems: Vec<String>,
}

impl Resolving<'_> {
    /// How light goes through a material drawn in `mode`, and what of its
    /// file is not used because it is drawn in another.
    fn transmission(
        &mut self,
        gltf: &GltfMaterial,
        file: Option<&MaterialSettings>,
        mode: MaterialMode,
    ) -> DrawnTransmission {
        let subsurface = file.and_then(|file| file.subsurface.as_ref());
        let glass = file.and_then(|file| file.glass);
        for (is_unused, field, needed) in [
            (
                subsurface.is_some() && mode != MaterialMode::Foliage,
                "subsurface colour",
                "Foliage",
            ),
            (
                glass.is_some() && mode != MaterialMode::Glass,
                "glass",
                "Glass",
            ),
        ] {
            if is_unused {
                self.problems.push(format!(
                    "its {field} is not used: the material is not drawn in the {needed} mode \
                     (set mode: {needed})"
                ));
            }
        }
        match mode {
            MaterialMode::Opaque | MaterialMode::Cutout => DrawnTransmission::Opaque,
            MaterialMode::Foliage => {
                let has_gltf_colour = gltf.diffuse_transmission > 0.0;
                let map = self.map(
                    subsurface.map(|map| map as &dyn TextureMap),
                    gltf.diffuse_transmission_texture
                        .filter(|_| has_gltf_colour),
                    TextureRole::Subsurface,
                    None,
                    "subsurface",
                );
                let file_colour = subsurface.and_then(|map| map.colour).map(Vec3::from_array);
                let names_texture = subsurface.is_some_and(|map| map.texture.is_some());
                let colour = match file_colour {
                    Some(colour) => colour,
                    None if names_texture => PLAIN_SUBSURFACE,
                    None if has_gltf_colour => {
                        gltf.diffuse_transmission_colour * gltf.diffuse_transmission
                    }
                    None => PLAIN_SUBSURFACE,
                };
                DrawnTransmission::Foliage {
                    colour,
                    map,
                    // Leaves that say nothing of the light through them
                    // take the colour of their face.
                    tinted_by_base_colour: file_colour.is_none()
                        && map.is_none()
                        && !has_gltf_colour,
                }
            }
            MaterialMode::Glass => {
                if is_glass_of_the_file(file) {
                    let glass = glass.unwrap_or_default();
                    DrawnTransmission::Glass {
                        tint: Vec3::from_array(glass.tint),
                        opacity: glass.opacity,
                        tinted_by_base_colour: false,
                    }
                } else {
                    // glTF's transmission is tinted by the base colour;
                    // its Blend mode is not tinted.
                    DrawnTransmission::Glass {
                        tint: Vec3::ONE,
                        opacity: DEFAULT_GLASS_OPACITY,
                        tinted_by_base_colour: gltf.transmission > 0.0,
                    }
                }
            }
        }
    }

    /// One map: the texture the file names, else the glTF's.
    fn map(
        &mut self,
        file: Option<&dyn TextureMap>,
        gltf: Option<SourceTexture>,
        role: TextureRole,
        cutout: Option<f32>,
        field: &str,
    ) -> Option<DrawnMap> {
        let named = file.and_then(|map| map.texture_path().ok().flatten());
        if let (Some(path), Some(map)) = (named, file) {
            let texture = match (self.fingerprint)(&path) {
                Ok(image) => {
                    self.note(image, ImageSource::Content(path));
                    let encoding = encoding_for(role, map.compression());
                    Some(TextureKey::new(image, role, cutout, encoding))
                }
                Err(reason) => {
                    self.problems.push(format!(
                        "its {field} texture {path} cannot be used ({reason}): {}",
                        if role == TextureRole::BaseColour {
                            "the missing-texture pattern shows in its place"
                        } else {
                            "the map is left out"
                        }
                    ));
                    None
                }
            };
            return Some(DrawnMap {
                texture,
                second_uv: map.uv() == SECOND_UV_SET,
            });
        }
        gltf.map(|texture| match texture {
            SourceTexture::Image { image, uv } => {
                self.note(image, ImageSource::Cache(image));
                DrawnMap {
                    texture: Some(TextureKey::new(
                        image,
                        role,
                        cutout,
                        encoding_for(role, Compression::Automatic),
                    )),
                    second_uv: uv == SECOND_UV_SET,
                }
            }
            SourceTexture::Unusable => DrawnMap {
                texture: None,
                second_uv: false,
            },
        })
    }

    fn note(&mut self, image: Fingerprint, source: ImageSource) {
        if !self.images.iter().any(|(known, _)| *known == image) {
            self.images.push((image, source));
        }
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::content::{
        ColourMap, EmissiveMap, GlassSettings, HeightMap, NormalMap, OrmMap,
    };
    use coriolis_core::math::Vec4;

    use super::*;

    fn image(number: u64) -> Fingerprint {
        Fingerprint::from_number(number)
    }

    /// A glTF material with every map, each read through the first UV map.
    fn exported() -> GltfMaterial {
        let texture = |number| {
            Some(SourceTexture::Image {
                image: image(number),
                uv: 0,
            })
        };
        GltfMaterial {
            base_colour: Vec4::new(0.5, 0.5, 0.5, 0.75),
            base_colour_texture: texture(1),
            normal_texture: texture(2),
            normal_scale: 0.5,
            occlusion_texture: texture(3),
            occlusion_strength: 0.5,
            metal_roughness_texture: texture(4),
            metal: 0.25,
            roughness: 0.75,
            emissive_texture: texture(5),
            emissive: Vec3::new(2.0, 1.0, 0.0),
            alpha: AlphaMode::Mask(0.25),
            double_sided: true,
            ..GltfMaterial::default()
        }
    }

    /// Fingerprints a file of the content by its length.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "resolve_material takes a fingerprinting that can fail"
    )]
    fn by_length(path: &ContentPath) -> Result<Fingerprint, String> {
        Ok(image(100 + path.as_str().len() as u64))
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "compared with the optional texture of a map"
    )]
    fn key(number: u64, role: TextureRole, cutout: Option<f32>) -> Option<TextureKey> {
        Some(TextureKey::new(
            image(number),
            role,
            cutout,
            encoding_for(role, Compression::Automatic),
        ))
    }

    #[test]
    fn a_texture_used_another_way_is_another_texture_of_the_cache() {
        let base = TextureKey::new(image(1), TextureRole::Data, None, TextureEncoding::Bc7);
        let others = [
            TextureKey::new(image(2), TextureRole::Data, None, TextureEncoding::Bc7),
            TextureKey::new(image(1), TextureRole::Emissive, None, TextureEncoding::Bc7),
            TextureKey::new(image(1), TextureRole::Data, Some(0.5), TextureEncoding::Bc7),
            TextureKey::new(
                image(1),
                TextureRole::Data,
                Some(0.25),
                TextureEncoding::Bc7,
            ),
            TextureKey::new(image(1), TextureRole::Data, None, TextureEncoding::Rgba8),
        ];
        let mut fingerprints: Vec<Fingerprint> =
            others.iter().map(TextureKey::fingerprint).collect();
        fingerprints.push(base.fingerprint());
        fingerprints.sort_unstable_by_key(|fingerprint| fingerprint.number());
        fingerprints.dedup();
        assert_eq!(fingerprints.len(), others.len() + 1);
        assert_eq!(
            base.fingerprint(),
            TextureKey::new(image(1), TextureRole::Data, None, TextureEncoding::Bc7).fingerprint()
        );
    }

    #[test]
    fn without_a_file_the_material_is_the_gltf_one() {
        let resolved = resolve_material(&exported(), None, &mut by_length);
        let material = resolved.material;
        assert!(resolved.problems.is_empty());
        assert_eq!(material.base_colour, Vec3::splat(0.5));
        assert!((material.opacity - 0.75).abs() < f32::EPSILON);
        assert_eq!(material.cutout, Some(0.25));
        assert!(material.two_sided);
        let map = |map: Option<DrawnMap>| map.and_then(|map| map.texture);
        assert_eq!(
            map(material.base_colour_map),
            key(1, TextureRole::BaseColour, Some(0.25))
        );
        assert_eq!(map(material.normal_map), key(2, TextureRole::Normal, None));
        assert_eq!(map(material.occlusion_map), key(3, TextureRole::Data, None));
        assert_eq!(
            map(material.roughness_metal_map),
            key(4, TextureRole::Data, None)
        );
        assert_eq!(
            map(material.emissive_map),
            key(5, TextureRole::Emissive, None)
        );
        assert_eq!(
            material.emissive_nits,
            Vec3::new(2.0, 1.0, 0.0) * GLTF_EMISSIVE_NITS
        );
        assert_eq!(material.tiling, DEFAULT_TILING);
        assert_eq!(resolved.images.len(), 5);
        assert!(
            resolved
                .images
                .iter()
                .all(|(image, source)| *source == ImageSource::Cache(*image))
        );
    }

    #[test]
    fn what_the_file_names_wins_and_the_rest_comes_from_the_gltf() {
        let file = MaterialSettings {
            mode: Some(MaterialMode::Opaque),
            base_colour: Some(ColourMap {
                texture: None,
                uv: 0,
                compression: Compression::Automatic,
                colour: Some([1.0, 0.0, 0.0]),
            }),
            normal: Some(NormalMap {
                texture: Some("textures/normal.png".to_owned()),
                uv: SECOND_UV_SET,
                compression: Compression::Uncompressed,
                flip_green: true,
            }),
            orm: Some(OrmMap {
                texture: Some("textures/orm.png".to_owned()),
                uv: 0,
                compression: Compression::Automatic,
                occlusion: None,
                roughness: Some(0.5),
                metal: None,
            }),
            emissive: Some(EmissiveMap {
                texture: None,
                uv: 0,
                compression: Compression::Automatic,
                colour: None,
                nits: Some(10.0),
            }),
            tiling: Some([2.0, 3.0]),
            two_sided: Some(false),
            ..MaterialSettings::of_surface("wood")
        };
        let resolved = resolve_material(&exported(), Some(&file), &mut by_length);
        let material = resolved.material;
        // The colour of the file, over the glTF's map, which stays.
        assert_eq!(material.base_colour, Vec3::X);
        assert_eq!(
            material.base_colour_map.and_then(|map| map.texture),
            key(1, TextureRole::BaseColour, None)
        );
        assert_eq!(material.cutout, None);
        assert!(!material.two_sided);
        // The file's normal map, through the second UV map, kept
        // uncompressed as the file asks.
        let normal = material.normal_map.unwrap();
        assert_eq!(
            normal.texture,
            Some(TextureKey::new(
                image(119),
                TextureRole::Normal,
                None,
                TextureEncoding::Rgba8
            ))
        );
        assert!(normal.second_uv);
        assert!(material.flip_green);
        // One packed map for occlusion, roughness and metal.
        assert_eq!(material.occlusion_map, material.roughness_metal_map);
        assert_eq!(
            material.occlusion_map.and_then(|map| map.texture),
            key(116, TextureRole::Data, None)
        );
        assert!((material.roughness - 0.5).abs() < f32::EPSILON);
        assert!((material.metal - 0.25).abs() < f32::EPSILON);
        assert!((material.occlusion - 0.5).abs() < f32::EPSILON);
        // The glTF's emissive colour at the file's intensity.
        assert_eq!(material.emissive_nits, Vec3::new(20.0, 10.0, 0.0));
        assert_eq!(material.tiling, Vec2::new(2.0, 3.0));
        assert!(resolved.images.contains(&(
            image(119),
            ImageSource::Content(ContentPath::new("textures/normal.png").unwrap())
        )));
    }

    #[test]
    fn a_cutout_file_over_an_opaque_gltf_takes_the_default_threshold() {
        let gltf = GltfMaterial {
            alpha: AlphaMode::Opaque,
            ..exported()
        };
        let file = MaterialSettings {
            mode: Some(MaterialMode::Cutout),
            ..MaterialSettings::of_surface("grass")
        };
        let material = resolve_material(&gltf, Some(&file), &mut by_length).material;
        assert_eq!(material.cutout, Some(DEFAULT_CUTOUT_THRESHOLD));
        let threshold = MaterialSettings {
            cutout_threshold: Some(0.75),
            ..file
        };
        let material = resolve_material(&gltf, Some(&threshold), &mut by_length).material;
        assert_eq!(material.cutout, Some(0.75));
    }

    #[test]
    fn a_blended_or_transmissive_gltf_is_glass_and_a_diffuse_one_foliage() {
        let blended = GltfMaterial {
            alpha: AlphaMode::Blend,
            double_sided: false,
            ..exported()
        };
        let material = resolve_material(&blended, None, &mut by_length).material;
        assert_eq!(material.cutout, None);
        assert!(material.is_transparent());
        // Blend covers the glass by the alpha, untinted.
        assert!((material.opacity - 0.75).abs() < f32::EPSILON);
        assert_eq!(
            material.transmission,
            DrawnTransmission::Glass {
                tint: Vec3::ONE,
                opacity: DEFAULT_GLASS_OPACITY,
                tinted_by_base_colour: false,
            }
        );
        // A transmission of 0.9 over a cut-out pane: holes, and glass
        // tinted by its base colour, a tenth covered.
        let window = GltfMaterial {
            transmission: 0.9,
            ..exported()
        };
        let material = resolve_material(&window, None, &mut by_length).material;
        assert_eq!(material.cutout, Some(0.25));
        assert!((material.opacity - 0.1).abs() < 1e-6);
        assert!(matches!(
            material.transmission,
            DrawnTransmission::Glass {
                tinted_by_base_colour: true,
                ..
            }
        ));
        // A diffuse transmission makes foliage, drawn from both sides, cut
        // out, its colour dimmed by the factor.
        let leaves = GltfMaterial {
            alpha: AlphaMode::Opaque,
            double_sided: false,
            diffuse_transmission: 0.5,
            diffuse_transmission_colour: Vec3::new(1.0, 0.5, 0.0),
            diffuse_transmission_texture: Some(SourceTexture::Image {
                image: image(6),
                uv: 1,
            }),
            ..exported()
        };
        let material = resolve_material(&leaves, None, &mut by_length).material;
        assert!(material.two_sided);
        assert_eq!(material.cutout, Some(DEFAULT_CUTOUT_THRESHOLD));
        assert!(!material.is_transparent());
        assert_eq!(
            material.transmission,
            DrawnTransmission::Foliage {
                colour: Vec3::new(0.5, 0.25, 0.0),
                map: Some(DrawnMap {
                    texture: key(6, TextureRole::Subsurface, None),
                    second_uv: true,
                }),
                tinted_by_base_colour: false,
            }
        );
    }

    #[test]
    fn glass_the_file_sets_up_is_clear_but_where_its_map_is_dirty() {
        let file = MaterialSettings {
            mode: Some(MaterialMode::Glass),
            glass: Some(GlassSettings {
                tint: [0.5, 1.0, 0.5],
                opacity: 0.25,
            }),
            ..MaterialSettings::of_surface("glass")
        };
        let gltf = GltfMaterial {
            alpha: AlphaMode::Opaque,
            ..exported()
        };
        let material = resolve_material(&gltf, Some(&file), &mut by_length).material;
        assert_eq!(material.cutout, None);
        // The alpha of the base colour map is where dirt is, times the
        // glTF's alpha.
        assert!((material.opacity - 0.75).abs() < f32::EPSILON);
        assert_eq!(
            material.transmission,
            DrawnTransmission::Glass {
                tint: Vec3::new(0.5, 1.0, 0.5),
                opacity: 0.25,
                tinted_by_base_colour: false,
            }
        );
        // Without a base colour map, nothing covers it.
        let bare = GltfMaterial {
            base_colour_texture: None,
            ..gltf
        };
        let material = resolve_material(&bare, Some(&file), &mut by_length).material;
        assert!(material.opacity.abs() < f32::EPSILON);
        // A subsurface colour on glass is not used, which is said.
        let mixed = MaterialSettings {
            subsurface: Some(ColourMap::default()),
            ..file
        };
        let resolved = resolve_material(&gltf, Some(&mixed), &mut by_length);
        assert_eq!(resolved.problems.len(), 1, "{:?}", resolved.problems);
        assert!(resolved.problems[0].contains("subsurface"));
    }

    #[test]
    fn foliage_the_file_sets_up_takes_its_subsurface_map_and_colour() {
        let file = MaterialSettings {
            mode: Some(MaterialMode::Foliage),
            subsurface: Some(ColourMap {
                texture: Some("textures/leaf_sss.png".to_owned()),
                colour: Some([0.5, 1.0, 0.25]),
                ..ColourMap::default()
            }),
            ..MaterialSettings::of_surface("foliage")
        };
        let gltf = GltfMaterial {
            alpha: AlphaMode::Opaque,
            double_sided: false,
            ..exported()
        };
        let material = resolve_material(&gltf, Some(&file), &mut by_length).material;
        assert!(material.two_sided);
        assert_eq!(material.cutout, Some(DEFAULT_CUTOUT_THRESHOLD));
        assert_eq!(
            material.transmission,
            DrawnTransmission::Foliage {
                colour: Vec3::new(0.5, 1.0, 0.25),
                map: Some(DrawnMap {
                    texture: key(121, TextureRole::Subsurface, None),
                    second_uv: false,
                }),
                tinted_by_base_colour: false,
            }
        );
        // The subsurface map is among those the cache makes.
        assert!(
            material
                .maps()
                .iter()
                .flatten()
                .any(|map| map.texture == key(121, TextureRole::Subsurface, None))
        );
        // Foliage that says nothing of its subsurface colour takes the
        // colour of its face.
        let plain = MaterialSettings {
            subsurface: None,
            ..file
        };
        let material = resolve_material(&gltf, Some(&plain), &mut by_length).material;
        assert_eq!(
            material.transmission,
            DrawnTransmission::Foliage {
                colour: PLAIN_SUBSURFACE,
                map: None,
                tinted_by_base_colour: true,
            }
        );
    }

    #[test]
    fn a_texture_the_file_names_that_cannot_be_read_is_said_and_left_out() {
        let file = MaterialSettings {
            base_colour: Some(ColourMap {
                texture: Some("textures/missing.png".to_owned()),
                uv: 0,
                compression: Compression::Automatic,
                colour: None,
            }),
            emissive: Some(EmissiveMap {
                texture: Some("textures/missing_glow.png".to_owned()),
                uv: 0,
                compression: Compression::Automatic,
                colour: None,
                nits: None,
            }),
            ..MaterialSettings::of_surface("wood")
        };
        let resolved = resolve_material(&exported(), Some(&file), &mut |_| {
            Err("no such file".to_owned())
        });
        assert_eq!(resolved.problems.len(), 2, "{:?}", resolved.problems);
        assert!(resolved.problems[0].contains("missing-texture pattern"));
        assert!(resolved.problems[1].contains("left out"));
        let material = resolved.material;
        // A base colour that cannot be read shows the missing pattern, not
        // the glTF's texture: the file asked for another.
        assert_eq!(
            material.base_colour_map,
            Some(DrawnMap {
                texture: None,
                second_uv: false
            })
        );
        // An emissive map that cannot be read gives off nothing.
        assert_eq!(material.emissive_nits, Vec3::ZERO);
    }

    /// Three layers named after what they are.
    fn wall() -> LayerSettings {
        LayerSettings {
            materials: ["brick", "plaster", "dirt"].map(str::to_owned),
            sharpness: 0.25,
        }
    }

    /// A layer's file: a height map named after it, under `textures/`.
    fn layer_file(name: &str) -> MaterialSettings {
        MaterialSettings {
            height: Some(HeightMap {
                texture: Some(format!("textures/{name}_height.png")),
                uv: 0,
                compression: Compression::Automatic,
            }),
            ..MaterialSettings::of_surface("concrete")
        }
    }

    /// Resolves `layers` with `read` and no glTF material of any layer.
    fn layered(
        layers: &LayerSettings,
        read: &mut dyn FnMut(&str) -> Result<Option<MaterialSettings>, String>,
    ) -> ResolvedDrawing {
        resolve_layers(layers, read, &|_| None, &mut by_length)
    }

    #[test]
    fn a_layered_material_draws_its_three_layers_with_their_height_maps() {
        let resolved = layered(&wall(), &mut |name| Ok(Some(layer_file(name))));
        assert!(resolved.problems.is_empty(), "{:?}", resolved.problems);
        let MaterialDrawing::Layered(drawn) = &resolved.drawing else {
            panic!("{:?}", resolved.drawing);
        };
        assert!((drawn.sharpness - 0.25).abs() < f32::EPSILON);
        let heights: Vec<Option<TextureKey>> = drawn
            .layers
            .iter()
            .map(|layer| layer.height_map.and_then(|map| map.texture))
            .collect();
        // Fingerprinted by length: the three names differ in length.
        let length = |name: &str| 100 + format!("textures/{name}_height.png").len() as u64;
        assert_eq!(
            heights,
            [
                key(length("brick"), TextureRole::Height, None),
                key(length("plaster"), TextureRole::Height, None),
                key(length("dirt"), TextureRole::Height, None),
            ]
        );
        assert_eq!(resolved.images.len(), 3);
        assert_eq!(resolved.drawing.textures().count(), 3);
    }

    #[test]
    fn a_layer_missing_unreadable_or_layered_shows_the_missing_pattern() {
        let missing = MaterialDrawing::Standard(DrawnMaterial::missing());
        let cases: [(&str, Result<Option<MaterialSettings>, String>); 3] = [
            ("has no material file", Ok(None)),
            ("cannot be read", Err("a syntax error".to_owned())),
            (
                "is a layered material itself",
                Ok(Some(MaterialSettings {
                    layers: Some(wall()),
                    ..MaterialSettings::of_surface("concrete")
                })),
            ),
        ];
        for (said, plaster) in cases {
            let resolved = layered(&wall(), &mut |name| {
                if name == "plaster" {
                    plaster.clone()
                } else {
                    Ok(Some(layer_file(name)))
                }
            });
            assert_eq!(resolved.drawing, missing, "{said}");
            assert!(resolved.images.is_empty(), "{said}");
            assert_eq!(resolved.problems.len(), 1, "{:?}", resolved.problems);
            let problem = &resolved.problems[0];
            assert!(problem.contains("\"plaster\""), "{problem}");
            assert!(problem.contains(said), "{problem}");
            assert!(problem.contains("missing-texture pattern"), "{problem}");
        }
    }

    #[test]
    fn a_cut_out_or_two_sided_layer_is_drawn_opaque_from_one_side() {
        let resolved = layered(&wall(), &mut |name| {
            Ok(Some(MaterialSettings {
                mode: (name == "dirt").then_some(MaterialMode::Cutout),
                two_sided: Some(name == "brick"),
                ..layer_file(name)
            }))
        });
        let MaterialDrawing::Layered(drawn) = &resolved.drawing else {
            panic!("{:?}", resolved.drawing);
        };
        assert!(
            drawn
                .layers
                .iter()
                .all(|layer| layer.cutout.is_none() && !layer.two_sided)
        );
        assert_eq!(resolved.problems.len(), 2, "{:?}", resolved.problems);
        assert!(resolved.problems[0].contains("\"brick\""));
        assert!(resolved.problems[1].contains("\"dirt\""));
    }
}
