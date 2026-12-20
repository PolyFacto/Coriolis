//! Asset import of the Coriolis engine.
//!
//! Turns the glTF files of a content folder into what the engine draws and
//! collides against, once, and keeps the result in a cache that later launches reuse. The
//! client uses this library to import by itself, at launch and while it
//! runs; the program of the same name imports a whole content folder from
//! the command line. The dedicated server never compiles any of it: it
//! only reads the cache, through `coriolis_core::content`.

mod collision;
mod compression;
mod drawn;
mod hull;
mod import;
mod map;
mod material;
mod model;
mod source;
mod texture;

pub use compression::{CompressionQuality, encode, encoding_for, has_qualities};
pub use drawn::{
    DrawnLayers, DrawnMap, DrawnMaterial, DrawnTransmission, ImageSource, MaterialDrawing,
    Resolved, ResolvedDrawing, TextureKey, resolve_layers, resolve_material,
};
pub use import::{
    ENCODED_TEXTURE_KIND, ImportError, ImportOutcome, ImportProblem, ImportReport, Imported,
    Importer,
};
pub use map::{MapReader, MapUpdate, PlacedModel, Refinement, TexturePace};
pub use material::{AlphaMode, GltfMaterial, SourceTexture};
pub use model::{DRAWING_KIND, DrawingError, ImportedModel, ModelPart};
pub use source::{COLLISION_PREFIX, DEFAULT_MATERIAL, GLTF_EMISSIVE_NITS, SourceProblem};
pub use texture::{MAX_TEXTURE_SIDE, PngEncodingError, TextureError, decode_png, encode_png};
