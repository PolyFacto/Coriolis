//! The test ground as the renderer sees it: meshes, textures and light.

use std::f32::consts::PI;

use coriolis_core::math::{Aabb, Mat4, Vec3, ViewAngles, WORLD_UP};
use coriolis_core::mesh::Mesh;
use coriolis_render::{DrawItem, Lighting, MeshHandle, Renderer, TextureHandle};
use coriolis_samples::{BlockKind, TestGround, prototype_grid_texture};
use coriolis_sim::collision::Capsule;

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

/// Tint of the other players' volume, an orange no part of the test ground
/// has.
const PLAYER_TINT: Vec3 = Vec3::new(1.0, 0.45, 0.1);

/// Tint of the mark that shows where another player looks, a light blue
/// that stands out against the volume it sticks out of.
const VIEW_MARK_TINT: Vec3 = Vec3::new(0.3, 0.85, 1.0);

/// Half the size of the mark that shows where another player looks, in
/// metres: across, along the view and upwards.
const VIEW_MARK_HALF_SIZE: Vec3 = Vec3::new(0.09, 0.14, 0.05);

/// Radius and height of the round meshes as uploaded. Drawing scales them
/// to the size of each character.
const UNIT: f32 = 1.0;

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

/// What the renderer holds to draw the other players.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlayerMeshes {
    /// Half a sphere of radius 1, pole up, rim on the origin's plane.
    dome: MeshHandle,
    /// The side of a cylinder of radius 1 from the origin up to 1.
    tube: MeshHandle,
    /// The mark that shows where a player looks, centred on the origin and
    /// pointing along +Y.
    view_mark: MeshHandle,
    texture: TextureHandle,
}

/// Another player to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnPlayer {
    /// The character's volume.
    pub(crate) capsule: Capsule,
    /// Lowest point of the volume.
    pub(crate) bottom: Vec3,
    /// Where the character sees from.
    pub(crate) eye: Vec3,
    /// Direction the character looks in.
    pub(crate) view: ViewAngles,
}

impl PlayerMeshes {
    /// Adds to `items` what draws a player: its volume, and a mark at eye
    /// height that sticks out of it towards where the player looks.
    pub(crate) fn draw(&self, player: &DrawnPlayer, items: &mut Vec<DrawItem>) {
        let Capsule { radius, height } = player.capsule;
        let lower_center = player.bottom + WORLD_UP * radius;
        let upper_center = player.bottom + WORLD_UP * (height - radius);
        let side_height = (height - 2.0 * radius).max(0.0);
        let item = |mesh, tint, world_from_local| DrawItem {
            mesh,
            texture: Some(self.texture),
            tint,
            world_from_local,
        };
        items.push(item(
            self.tube,
            PLAYER_TINT,
            Mat4::from_translation(lower_center)
                * Mat4::from_scale(Vec3::new(radius, radius, side_height)),
        ));
        items.push(item(
            self.dome,
            PLAYER_TINT,
            Mat4::from_translation(upper_center) * Mat4::from_scale(Vec3::splat(radius)),
        ));
        items.push(item(
            self.dome,
            PLAYER_TINT,
            Mat4::from_translation(lower_center)
                * Mat4::from_rotation_x(PI)
                * Mat4::from_scale(Vec3::splat(radius)),
        ));
        let (forward, right) = (player.view.forward(), player.view.right());
        let center = player.eye + forward * radius;
        items.push(item(
            self.view_mark,
            VIEW_MARK_TINT,
            Mat4::from_cols(
                right.extend(0.0),
                forward.extend(0.0),
                right.cross(forward).extend(0.0),
                center.extend(1.0),
            ),
        ));
    }
}

/// What the renderer holds once the scene is uploaded.
pub(crate) struct UploadedScene {
    /// What draws the test ground.
    pub(crate) ground: Vec<DrawItem>,
    /// What draws the other players.
    pub(crate) players: PlayerMeshes,
}

/// Uploads the test ground and the shapes of the players to the renderer.
pub(crate) fn upload(
    renderer: &mut Renderer,
    ground: &TestGround,
) -> Result<UploadedScene, ClientError> {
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
    let (mut dome, mut tube, mut view_mark) = (Mesh::default(), Mesh::default(), Mesh::default());
    dome.push_dome(UNIT)?;
    tube.push_tube(UNIT, UNIT)?;
    view_mark.push_box(Aabb::from_corners(
        -VIEW_MARK_HALF_SIZE,
        VIEW_MARK_HALF_SIZE,
    ))?;
    Ok(UploadedScene {
        ground: items,
        players: PlayerMeshes {
            dome: renderer.upload_mesh(&dome)?,
            tube: renderer.upload_mesh(&tube)?,
            view_mark: renderer.upload_mesh(&view_mark)?,
            texture: grid,
        },
    })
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
