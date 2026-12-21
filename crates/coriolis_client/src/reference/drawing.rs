//! Drawing the views without a window, through the code a game runs: the
//! client loads each scene from the server it runs inside itself, with
//! its content, and draws each view after the warm-up of a replay.

use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::image::Image;
use coriolis_core::math::Mat4;
use coriolis_import::TexturePace;
use coriolis_render::{
    DebugView, DetailSettings, DeviceInfo, Eye, Frame, Instance, Picture, Renderer,
};
use coriolis_samples::SampleScene;
use coriolis_server::TargetMotion;
use coriolis_sim::character::MovementIntent;

use super::ReferenceError;
use super::views::ReferenceView;
use crate::app::{ClientError, frame_of, replay_size};
use crate::arguments::ServerChoice;
use crate::flight::WARM_UP_FRAMES;
use crate::stage::Stage;

/// Pause between two frames while a scene loads and settles: the server
/// steps meanwhile, and nothing is drawn.
const LOADING_PAUSE: Duration = Duration::from_millis(5);

/// Longest a scene may take to load, its content imported if need be.
pub(super) const LOADING_PATIENCE: Duration = Duration::from_mins(5);

/// Grid the other characters are placed on while a view is drawn, in
/// metres. A target held still by the server still settles by a few
/// tenths of a micrometre from one step to the next, which the history of
/// the temporal anti-aliasing would keep as motion and which would differ
/// from one drawing to the next; a tenth of a millimetre is far below what
/// a pixel shows.
const HELD_PLACEMENT_GRID: f32 = 1e-4;

/// How long a loaded scene is left before its first view is drawn: the
/// targets land where they are held, and the client shows them there.
const SETTLING_TIME: Duration = Duration::from_secs(2);

/// The pictures of the views and the card and driver that drew them.
pub(crate) struct Drawn {
    /// Each view's name and picture, in the order the views were given.
    pub(crate) pictures: Vec<(String, Image)>,
    /// The card and driver that drew them.
    pub(crate) device: DeviceInfo,
}

/// Runs what one frame of a game owes its raid, without anyone at the
/// keys: what the server sent is read, the scene is followed as it loads
/// and the other characters are listed.
struct Clock {
    last_frame: Instant,
}

impl Clock {
    fn step(&mut self, stage: &mut Stage, mode: DebugView) -> Result<(), ClientError> {
        let now = Instant::now();
        let frame_time = now.duration_since(self.last_frame);
        self.last_frame = now;
        stage
            .game
            .frame(frame_time, stage.settings.value(), now, |view| {
                MovementIntent {
                    view,
                    ..MovementIntent::default()
                }
            });
        stage.follow_scene(mode)?;
        stage.list_other_characters(now);
        stage.list_moving_lights(now);
        Ok(())
    }
}

/// Whether the scene is loaded and its map read.
fn is_loaded(stage: &Stage) -> bool {
    stage.scene.is_some()
        && stage
            .content
            .as_ref()
            .is_some_and(|content| content.status().last_read.is_some())
}

/// Runs frames until `scene` is loaded, then lets it settle.
fn load(stage: &mut Stage, clock: &mut Clock, scene: SampleScene) -> Result<(), ReferenceError> {
    let started = Instant::now();
    let mut loaded_at = None;
    loop {
        clock.step(stage, DebugView::Lit)?;
        match loaded_at {
            None if is_loaded(stage) => loaded_at = Some(Instant::now()),
            None if started.elapsed() > LOADING_PATIENCE => {
                return Err(ReferenceError::Loading { scene });
            }
            Some(loaded) if Instant::now().duration_since(loaded) >= SETTLING_TIME => {
                return Ok(());
            }
            _ => {}
        }
        thread::sleep(LOADING_PAUSE);
    }
}

/// Draws one view after the warm-up of a replay, and gives its picture.
/// Objects change level at once and the eye settles at once where it comes
/// to rest on the view: a fade or an adaptation at its speeds would still be
/// under way after warm-up frames drawn without waiting for the display, and
/// two drawings of the same view would differ. Settled, the eye shows what a
/// player sees once used to the place. The temporal anti-aliasing starts
/// afresh on each view, so that its history and the shift of the camera are
/// the same at the last frame of every drawing, and the other characters
/// stay where the first frame placed them, on [`HELD_PLACEMENT_GRID`].
fn draw(
    stage: &mut Stage,
    clock: &mut Clock,
    (view, searchlight_point): (&ReferenceView, f32),
) -> Result<Image, ReferenceError> {
    stage.hold_lights(view.time, searchlight_point);
    stage.renderer.restart_history();
    let mut held: Option<Vec<Instance>> = None;
    for _ in 0..=WARM_UP_FRAMES {
        clock.step(stage, view.mode)?;
        let placed = held.get_or_insert_with(|| stage.moving.iter().map(on_held_grid).collect());
        stage.moving.clone_from(placed);
        let frame = frame_of(
            (&stage.moving, &stage.moving_lights),
            view.position,
            view.angles,
            &[],
            None,
            DetailSettings {
                fade_time: 0.0,
                ..stage.detail()
            },
            &stage.light_at(view.time),
        );
        stage.renderer.draw(Frame {
            view: view.mode,
            picture: Picture {
                eye: Eye::Settles,
                ..frame.picture
            },
            ..frame
        })?;
    }
    Ok(stage.renderer.picture()?)
}

/// `instance` moved onto [`HELD_PLACEMENT_GRID`].
fn on_held_grid(instance: &Instance) -> Instance {
    Instance {
        world_from_local: placed_on_grid(instance.world_from_local),
        ..instance.clone()
    }
}

/// `placement` moved to the nearest point of [`HELD_PLACEMENT_GRID`],
/// turned and scaled as it was.
fn placed_on_grid(placement: Mat4) -> Mat4 {
    let position = placement.w_axis.truncate();
    Mat4 {
        w_axis: ((position / HELD_PLACEMENT_GRID).round() * HELD_PLACEMENT_GRID).extend(1.0),
        ..placement
    }
}

/// Draws `views` without a window, each scene loaded once on a server
/// of its own whose targets stand at `target_points`, the searchlight of
/// the firing lane at `searchlight_point` of its rail.
pub(crate) fn draw_views(
    views: &[&ReferenceView],
    (target_points, searchlight_point): (&[f32], f32),
) -> Result<Drawn, ReferenceError> {
    let mut scenes: Vec<SampleScene> = Vec::new();
    for view in views {
        if !scenes.contains(&view.scene) {
            scenes.push(view.scene);
        }
    }
    let mut device = None;
    let mut pictures = Vec::with_capacity(views.len());
    for scene in scenes {
        let renderer = Renderer::without_window(replay_size())?;
        device.get_or_insert_with(|| renderer.device_info().clone());
        let mut stage = Stage::open(
            renderer,
            ServerChoice::Internal(Some(scene)),
            &TargetMotion::Held(target_points.to_vec()),
            // Fast compressions would make two drawings of a view differ.
            Some(TexturePace::HighAtOnce),
        )?;
        let mut clock = Clock {
            last_frame: Instant::now(),
        };
        let started = Instant::now();
        load(&mut stage, &mut clock, scene)?;
        tracing::info!(
            "{scene} loaded and settled in {:.1} s",
            started.elapsed().as_secs_f64()
        );
        for (place, view) in views
            .iter()
            .enumerate()
            .filter(|(_, view)| view.scene == scene)
        {
            pictures.push((
                place,
                view.name.clone(),
                draw(&mut stage, &mut clock, (view, searchlight_point))?,
            ));
        }
    }
    pictures.sort_by_key(|(place, _, _)| *place);
    Ok(Drawn {
        pictures: pictures
            .into_iter()
            .map(|(_, name, picture)| (name, picture))
            .collect(),
        device: device.ok_or(ReferenceError::NoView)?,
    })
}

#[cfg(test)]
mod tests {
    use coriolis_core::math::{Quat, Vec3};

    use super::*;

    #[test]
    fn a_placement_moves_onto_the_grid_by_less_than_half_its_step_and_keeps_its_turn() {
        let settled = Vec3::new(12.345_678, -3.210_987, 0.012_73);
        let placement = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            Quat::from_rotation_z(0.7),
            settled,
        );
        let placed = placed_on_grid(placement);
        let moved = placed.w_axis.truncate() - settled;
        assert!(moved.abs().max_element() <= HELD_PLACEMENT_GRID / 2.0 + 1e-6);
        assert_eq!(placed.x_axis, placement.x_axis);
        assert_eq!(placed.z_axis, placement.z_axis);
        // A target settling by a few tenths of a micrometre is drawn at the
        // same place.
        let resettled = placed_on_grid(Mat4::from_translation(settled + Vec3::splat(3e-7)));
        assert_eq!(
            resettled.w_axis,
            placed_on_grid(Mat4::from_translation(settled)).w_axis
        );
    }
}
