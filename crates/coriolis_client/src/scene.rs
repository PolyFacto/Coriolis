//! The test ground as the renderer sees it: meshes, textures and light.

use coriolis_core::math::{Mat4, Vec3};
use coriolis_render::{DrawItem, Lighting, Renderer};
use coriolis_samples::{BlockKind, TestGround, prototype_grid_texture};

use crate::app::ClientError;

/// Direction from the scene towards the sun, before normalisation: high in
/// the sky, to the south-west, so that each face of a box gets its own shade.
const DIRECTION_TO_SUN: Vec3 = Vec3::new(-0.45, -0.6, 0.8);

/// Light received by a surface that faces the sun, in linear colour.
const SUN_RADIANCE: Vec3 = Vec3::new(0.72, 0.68, 0.6);

/// Light received by every surface, in linear colour.
const AMBIENT_RADIANCE: Vec3 = Vec3::new(0.24, 0.27, 0.32);

/// Colour of the sky, in linear colour.
const SKY_COLOR: Vec3 = Vec3::new(0.35, 0.55, 0.85);

/// The light of the test ground: a fixed sun and ambient light, no shadows.
pub(crate) const LIGHTING: Lighting = Lighting {
    direction_to_sun: DIRECTION_TO_SUN,
    sun_radiance: SUN_RADIANCE,
    ambient_radiance: AMBIENT_RADIANCE,
    sky_color: SKY_COLOR,
};

/// Tint of the ground, a dull green.
const GROUND_TINT: Vec3 = Vec3::new(0.55, 0.62, 0.5);

/// Tint of walls and slabs: the prototype grid as it is.
const STRUCTURE_TINT: Vec3 = Vec3::ONE;

/// Tint of the staircase, a pale sand.
const STAIR_TINT: Vec3 = Vec3::new(0.95, 0.85, 0.7);

/// Tint of the ramps, a pale blue that sets them apart from the stairs.
const RAMP_TINT: Vec3 = Vec3::new(0.7, 0.82, 0.95);

/// Tint of the crates, a light wood.
const CRATE_TINT: Vec3 = Vec3::new(0.9, 0.68, 0.42);

/// Tint of the untextured crate: the missing-texture pattern as it is.
const UNTEXTURED_TINT: Vec3 = Vec3::ONE;

/// Tint of distance posts and the firing line, a signal yellow.
const MARKER_TINT: Vec3 = Vec3::new(1.0, 0.75, 0.15);

/// Tint of the person-sized silhouettes, a red that stands out at range.
const SILHOUETTE_TINT: Vec3 = Vec3::new(0.9, 0.25, 0.2);

/// How a kind of block is drawn.
struct Appearance {
    /// Whether the block carries the prototype grid. Without it, the
    /// engine's missing-texture pattern shows.
    has_texture: bool,
    /// Linear colour multiplied with the texture.
    tint: Vec3,
}

fn appearance_of(kind: BlockKind) -> Appearance {
    let (has_texture, tint) = match kind {
        BlockKind::Ground => (true, GROUND_TINT),
        BlockKind::Structure => (true, STRUCTURE_TINT),
        BlockKind::Stair => (true, STAIR_TINT),
        BlockKind::Ramp => (true, RAMP_TINT),
        BlockKind::Crate => (true, CRATE_TINT),
        BlockKind::UntexturedCrate => (false, UNTEXTURED_TINT),
        BlockKind::Marker => (true, MARKER_TINT),
        BlockKind::Silhouette => (true, SILHOUETTE_TINT),
    };
    Appearance { has_texture, tint }
}

/// Uploads the test ground to the renderer and lists what to draw.
pub(crate) fn upload_test_ground(
    renderer: &mut Renderer,
    ground: &TestGround,
) -> Result<Vec<DrawItem>, ClientError> {
    let grid = renderer.upload_texture(&prototype_grid_texture())?;
    let mut items = Vec::new();
    for kind in BlockKind::ALL {
        let appearance = appearance_of(kind);
        items.push(DrawItem {
            mesh: renderer.upload_mesh(&ground.mesh_of(kind)?)?,
            texture: appearance.has_texture.then_some(grid),
            tint: appearance.tint,
            world_from_local: Mat4::IDENTITY,
        });
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_untextured_crate_shows_the_missing_texture() {
        for kind in BlockKind::ALL {
            assert_eq!(
                appearance_of(kind).has_texture,
                kind != BlockKind::UntexturedCrate
            );
        }
    }

    #[test]
    fn light_never_exceeds_what_the_screen_can_show() {
        assert!((SUN_RADIANCE + AMBIENT_RADIANCE).max_element() <= 1.0);
    }
}
