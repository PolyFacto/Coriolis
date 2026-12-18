//! The test ground as the renderer sees it: meshes, textures and light.

use std::f32::consts::PI;

use coriolis_core::math::{Aabb, Mat4, Vec3, ViewAngles, WORLD_UP};
use coriolis_core::mesh::Mesh;
use coriolis_render::{DrawItem, Lighting, MeshHandle, Renderer, TextureHandle};
use coriolis_samples::{BlockKind, TestGround, prototype_grid_texture};
use coriolis_sim::HitZonesTuning;
use coriolis_sim::collision::{Capsule, PlacedCapsule};
use coriolis_sim::hit_zones::{HitZone, HitZones};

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

/// Tint of the other characters' volume while nothing says where their hit
/// zones are, an orange no part of the test ground has.
const PLAYER_TINT: Vec3 = Vec3::new(1.0, 0.45, 0.1);

/// Tint of the head of the other characters, a bright red.
const HEAD_TINT: Vec3 = Vec3::new(1.0, 0.15, 0.1);

/// Tint of the torso of the other characters: the orange of their volume.
const TORSO_TINT: Vec3 = PLAYER_TINT;

/// Tint of the legs of the other characters, a yellow.
const LEGS_TINT: Vec3 = Vec3::new(1.0, 0.8, 0.15);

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

/// How a hit zone is tinted.
fn zone_tint(zone: HitZone) -> Vec3 {
    match zone {
        HitZone::Head => HEAD_TINT,
        HitZone::Torso => TORSO_TINT,
        HitZone::Legs => LEGS_TINT,
    }
}

/// The volumes that draw a character whose collision volume is `collision`
/// with its lowest point at `bottom`, each with its tint: its hit zones as
/// the server judges them, `body_height` tall, once `zones` says where
/// they are, and its collision volume until then.
pub(crate) fn body_volumes(
    collision: Capsule,
    bottom: Vec3,
    body_height: f32,
    zones: Option<&HitZonesTuning>,
) -> Vec<(PlacedCapsule, Vec3)> {
    let Some(zones) = zones else {
        let whole = PlacedCapsule {
            capsule: Capsule {
                radius: collision.radius,
                height: body_height,
            },
            bottom,
        };
        return vec![(whole, PLAYER_TINT)];
    };
    let placed = HitZones::placed(bottom, body_height, collision.radius, zones);
    HitZone::ALL
        .map(|zone| (placed.zone(zone), zone_tint(zone)))
        .to_vec()
}

/// Another character to draw.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DrawnPlayer {
    /// The volumes that make its body, each with its tint.
    pub(crate) volumes: Vec<(PlacedCapsule, Vec3)>,
    /// Radius of the character's collision volume.
    pub(crate) radius: f32,
    /// Where the character sees from.
    pub(crate) eye: Vec3,
    /// Direction the character looks in.
    pub(crate) view: ViewAngles,
}

impl PlayerMeshes {
    fn item(&self, mesh: MeshHandle, tint: Vec3, world_from_local: Mat4) -> DrawItem {
        DrawItem {
            mesh,
            texture: Some(self.texture),
            tint,
            world_from_local,
        }
    }

    /// Adds to `items` what draws an upright capsule.
    fn draw_capsule(&self, placed: PlacedCapsule, tint: Vec3, items: &mut Vec<DrawItem>) {
        let Capsule { radius, height } = placed.capsule;
        let lower_center = placed.bottom + WORLD_UP * radius;
        let upper_center = placed.bottom + WORLD_UP * (height - radius);
        let side_height = (height - 2.0 * radius).max(0.0);
        items.push(self.item(
            self.tube,
            tint,
            Mat4::from_translation(lower_center)
                * Mat4::from_scale(Vec3::new(radius, radius, side_height)),
        ));
        items.push(self.item(
            self.dome,
            tint,
            Mat4::from_translation(upper_center) * Mat4::from_scale(Vec3::splat(radius)),
        ));
        items.push(self.item(
            self.dome,
            tint,
            Mat4::from_translation(lower_center)
                * Mat4::from_rotation_x(PI)
                * Mat4::from_scale(Vec3::splat(radius)),
        ));
    }

    /// Adds to `items` what draws a character: its body, and a mark at eye
    /// height that sticks out of it towards where the character looks.
    pub(crate) fn draw(&self, player: &DrawnPlayer, items: &mut Vec<DrawItem>) {
        for (volume, tint) in &player.volumes {
            self.draw_capsule(*volume, *tint, items);
        }
        let (forward, right) = (player.view.forward(), player.view.right());
        let center = player.eye + forward * player.radius;
        items.push(self.item(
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
    fn a_character_is_drawn_whole_until_its_hit_zones_are_known() {
        let collision = Capsule {
            radius: 0.3,
            height: 1.8,
        };
        let bottom = Vec3::new(2.0, 3.0, 0.5);
        let whole = body_volumes(collision, bottom, 1.8, None);
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0].0.capsule, collision);
        assert_eq!(whole[0].1, PLAYER_TINT);

        let shooting: coriolis_sim::ShootingTuning =
            coriolis_core::data::parse_record(coriolis_server::BUILT_IN_SHOOTING).unwrap();
        let zones = body_volumes(collision, bottom, 1.8, Some(&shooting.hit_zones));
        let tints: Vec<Vec3> = zones.iter().map(|(_, tint)| *tint).collect();
        assert_eq!(tints, [HEAD_TINT, TORSO_TINT, LEGS_TINT]);
        // The zones stand on each other from the feet to the top of the head.
        let lowest = zones
            .iter()
            .map(|(zone, _)| zone.bottom.z)
            .fold(f32::INFINITY, f32::min);
        let highest = zones
            .iter()
            .map(|(zone, _)| zone.bottom.z + zone.capsule.height)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!((lowest - bottom.z).abs() < 1e-4 && (highest - bottom.z - 1.8).abs() < 1e-4);
    }

    #[test]
    fn light_never_exceeds_what_the_screen_can_show() {
        assert!((SUN_RADIANCE + AMBIENT_RADIANCE).max_element() <= 1.0);
    }
}
