//! The constants and the data layouts the Rust code shares with the
//! shaders, from their one definition in `shader_interface.rs`. The build
//! script writes the same definition in Slang for the shaders to include.

use bytemuck::{Pod, Zeroable};

/// The Rust type of a field of a structure shared with the shaders.
macro_rules! shader_type {
    (uint) => {
        u32
    };
    (float) => {
        f32
    };
    (float4) => {
        [f32; 4]
    };
    (float4x4) => {
        [f32; 16]
    };
    ([float4; $length:literal]) => {
        [[f32; 4]; $length]
    };
}

/// Turns the interface into Rust constants and structures.
macro_rules! shader_interface {
    (
        constants {
            $($(#[$constant_meta:meta])* $constant:ident = $value:literal;)*
        }
        $(
            $(#[$structure_meta:meta])*
            struct $structure:ident {
                $($(#[$field_meta:meta])* $field:ident: $kind:tt,)*
            }
        )*
    ) => {
        $(
            $(#[$constant_meta])*
            pub(crate) const $constant: u32 = $value;
        )*
        $(
            $(#[$structure_meta])*
            #[repr(C)]
            #[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
            pub(crate) struct $structure {
                $($(#[$field_meta])* pub(crate) $field: shader_type!($kind),)*
            }
        )*
    };
}

include!("shader_interface.rs");

// The shaders are compiled for clusters of the size the geometry crate cuts.
const _: () = assert!(MAX_CLUSTER_VERTICES as usize == coriolis_geometry::MAX_CLUSTER_VERTICES);
const _: () = assert!(MAX_CLUSTER_TRIANGLES as usize == coriolis_geometry::MAX_CLUSTER_TRIANGLES);

// Every level of detail of a mesh has a place among the errors of its
// instance, a colour in the view of the levels and a counter, and the
// level it showed always tells apart from the unknown one.
const _: () = assert!(MAX_DETAIL_LEVELS as usize == coriolis_geometry::MAX_DETAIL_LEVELS);

// A layered material file names as many layers as the shaders mix.
const _: () = assert!(LAYER_COUNT as usize == coriolis_core::content::LAYER_COUNT);
const _: () = assert!(MAX_DETAIL_LEVELS <= LEVEL_UNKNOWN);
const _: () = assert!(LEVEL_UNKNOWN <= LEVEL_MASK && LEVEL_MASK < 1 << LEVEL_LEAVING_SHIFT);
const _: () = assert!(COUNTER_OBJECTS_AT_LEVEL + MAX_DETAIL_LEVELS == COUNTER_OBJECTS_FADING);
const _: () = assert!(COUNTER_OBJECTS_FADING + 1 == COUNTER_OBJECTS_VANISHED);
const _: () = assert!(COUNTER_OBJECTS_VANISHED + 1 == COUNTER_MOST_LIGHTS_IN_CELL);
const _: () = assert!(COUNTER_MOST_LIGHTS_IN_CELL + 1 == COUNTER_LIGHTS_LEFT_OUT);
const _: () = assert!(COUNTER_LIGHTS_LEFT_OUT + 1 == COUNTER_PROBES_OFF);
const _: () = assert!(COUNTER_PROBES_OFF + 1 == COUNTER_PROBES_WAITING);
const _: () = assert!(COUNTER_PROBES_WAITING + 1 == COUNTER_PROBE_LAMPS_LEFT_OUT);
const _: () = assert!(COUNTER_PROBE_LAMPS_LEFT_OUT + 1 == COUNTER_COUNT);

// A cell of the light grid holds its count, then a place for each light it
// may list.
const _: () = assert!(LIGHT_CELL_WORDS == MAX_LIGHTS_PER_CELL + 1);

// The frame holds every coefficient of the light of the sky.
const _: () =
    assert!(SKY_IRRADIANCE_COEFFICIENTS as usize == crate::shading::IRRADIANCE_COEFFICIENT_COUNT);

// A light without a shadow names no shadow of the frame, and each light
// that casts one has room for the six views of a cube.
const _: () = assert!(NO_LIGHT_SHADOW >= MAX_LIGHT_SHADOWS);
const _: () = assert!(MAX_LIGHT_VIEWS == MAX_LIGHT_SHADOWS * CUBE_FACE_COUNT);

// The far cascade of the shadows comes after the fine ones.
const _: () = assert!(FAR_CASCADE == FINE_CASCADE_COUNT && FAR_CASCADE + 1 == CASCADE_COUNT);

// A material without a map never names a place of the table of textures.
const _: () = assert!(NO_TEXTURE >= MAX_TEXTURES);
