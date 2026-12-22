//! Drawing the views without a window, through the code a game runs: the
//! client loads each scene from the server it runs inside itself, with
//! its content, and draws each view after the warm-up of a replay.

use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::content::PlacedLight;
use coriolis_core::image::Image;
use coriolis_core::math::{Mat4, Vec3, ViewAngles};
use coriolis_import::TexturePace;
use coriolis_render::{
    DebugView, DetailSettings, DeviceInfo, Eye, Frame, FrameFigures, Instance, Picture,
    ProbeSample, Renderer,
};
use coriolis_samples::SampleScene;
use coriolis_server::TargetMotion;
use coriolis_sim::LightSwitches;
use coriolis_sim::character::MovementIntent;

use super::ReferenceError;
use super::views::{HeldPoints, ReferenceView};
use crate::app::{ClientError, Smoothing, frame_of, replay_size};
use crate::arguments::ServerChoice;
use crate::flight::WARM_UP_FRAMES;
use crate::lights::{DeclaredLight, LightSource};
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

/// What was made of each view, such as its picture, and the card and
/// driver that drew them.
pub(crate) struct Drawn<T> {
    /// Each view's name and what was made of it, in the order the views
    /// were given.
    pub(crate) views: Vec<(String, T)>,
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

/// One scene loaded on a server of its own, through which its views are
/// drawn frame by frame.
pub(crate) struct Drawer {
    stage: Stage,
    clock: Clock,
    /// Where the searchlight of the firing lane is held, as a share of its
    /// rail.
    searchlight_point: f32,
    /// How far the shutter of the pair of rooms is held closed at the start
    /// of each view, from 0 open to 1 closed.
    shutter_point: f32,
    /// Where the other characters are held since the view started, once
    /// its first frame placed them.
    held: Option<Vec<Instance>>,
    /// Whether the probes of indirect light settle, each update weighing a
    /// fixed share, as the reference images need to come out the same at
    /// every drawing; otherwise they follow changes in their reaction time,
    /// as in game, which a measure of that time needs.
    probes_settle: bool,
    /// The points whose light of the probes each frame measures.
    probe_samples: Vec<ProbeSample>,
    /// The lamp a measure carries, which no map holds.
    lamp: Option<PlacedLight>,
}

impl Drawer {
    /// Starts drawing `view` afresh: the lights held at its moment, the
    /// shutter of the pair of rooms held where the file of the views says,
    /// the temporal anti-aliasing without history and at the first frame of
    /// its cycle, the other characters to be held where the next frame
    /// places them, on [`HELD_PLACEMENT_GRID`].
    pub(crate) fn start(&mut self, view: &ReferenceView) {
        self.stage.hold_lights(view.time, self.searchlight_point);
        self.hold_shutter(self.shutter_point);
        self.stage.renderer.restart_history();
        self.held = None;
    }

    /// Holds the shutter of the test ground's pair of rooms `share` closed,
    /// from 0 open to 1 closed, from the next frame drawn on, until it is
    /// held elsewhere or the next view starts: a measure that opens or
    /// closes it between two frames sees how fast the light follows.
    pub(crate) fn hold_shutter(&mut self, share: f32) {
        self.stage.hold_shutter(share);
    }

    /// Lets the probes of indirect light follow changes in their reaction
    /// time, as in game, or settle, as the reference images draw them.
    pub(crate) fn follow_light_in_time(&mut self, follows: bool) {
        self.probes_settle = !follows;
    }

    /// Measures the light of the probes at `samples` in every frame drawn
    /// from now on.
    pub(crate) fn measure_probes_at(&mut self, samples: Vec<ProbeSample>) {
        self.probe_samples = samples;
    }

    /// Shines `lamp`, which moves and is on no map, from the next frame
    /// drawn on, or nothing more: what a measure of how the light of a
    /// mobile lamp bounces carries. It stays until it is held elsewhere.
    pub(crate) fn hold_lamp(&mut self, lamp: Option<PlacedLight>) {
        self.lamp = lamp;
    }

    /// Draws one frame of `view` from `position`, looking along `angles`,
    /// smoothed over time or not. Objects change level at once and the eye
    /// settles at once where it comes to rest: a fade or an adaptation at
    /// its speeds would still be under way after frames drawn without
    /// waiting for the display, and two drawings of the same view would
    /// differ. Settled, the eye shows what a player sees once used to the
    /// place.
    pub(crate) fn frame(
        &mut self,
        view: &ReferenceView,
        (position, angles): (Vec3, ViewAngles),
        smoothing: Smoothing,
    ) -> Result<FrameFigures, ReferenceError> {
        let stage = &mut self.stage;
        self.clock.step(stage, view.mode)?;
        let placed = self
            .held
            .get_or_insert_with(|| stage.moving.iter().map(on_held_grid).collect());
        stage.moving.clone_from(placed);
        stage.place_shutter(Instant::now());
        let lamp = self.lamp.as_ref().map(|light| DeclaredLight {
            source: LightSource::Measure,
            light: light.clone(),
        });
        stage
            .moving_lights
            .extend(lamp.and_then(|lamp| lamp.drawn(&LightSwitches::new())));
        let frame = frame_of(
            (&stage.moving, &stage.moving_lights),
            position,
            angles,
            &[],
            None,
            DetailSettings {
                fade_time: 0.0,
                ..stage.detail()
            },
            &stage.light_at(view.time),
        );
        let figures = stage.renderer.draw(Frame {
            view: view.mode,
            picture: Picture {
                eye: Eye::Settles,
                ..frame.picture
            },
            indirect_light: if self.probes_settle {
                frame.indirect_light.settling()
            } else {
                frame.indirect_light
            },
            probe_samples: &self.probe_samples,
            counts_culling: !self.probe_samples.is_empty(),
            temporal_aa: frame.temporal_aa.filter(|_| smoothing == Smoothing::On),
            ..frame
        })?;
        Ok(figures)
    }

    /// Draws `view` from its start through the warm-up of a replay, from
    /// its own place: the picture is then that of the reference images,
    /// the same at every drawing.
    pub(crate) fn settle(
        &mut self,
        view: &ReferenceView,
        smoothing: Smoothing,
    ) -> Result<(), ReferenceError> {
        self.settle_from(view, (view.position, view.angles), smoothing)
            .map(drop)
    }

    /// Draws `view` as [`Drawer::settle`] does, but from `position`,
    /// looking along `angles`, and gives the figures of the last frame.
    pub(crate) fn settle_from(
        &mut self,
        view: &ReferenceView,
        place: (Vec3, ViewAngles),
        smoothing: Smoothing,
    ) -> Result<FrameFigures, ReferenceError> {
        self.start(view);
        let mut figures = self.frame(view, place, smoothing)?;
        for _ in 0..WARM_UP_FRAMES {
            figures = self.frame(view, place, smoothing)?;
        }
        Ok(figures)
    }

    /// The picture of the latest frame.
    pub(crate) fn picture(&self) -> Result<Image, ReferenceError> {
        Ok(self.stage.renderer.picture()?)
    }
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

/// Goes through `views` without a window, each scene loaded once on a
/// server of its own whose targets stand where `held` says, the
/// searchlight of the firing lane and the shutter of the pair of rooms
/// too, and gives what `visit` made of each view, in the order of
/// `views`.
pub(crate) fn visit_views<T>(
    views: &[&ReferenceView],
    held: HeldPoints<'_>,
    mut visit: impl FnMut(&mut Drawer, &ReferenceView) -> Result<T, ReferenceError>,
) -> Result<Drawn<T>, ReferenceError> {
    let mut scenes: Vec<SampleScene> = Vec::new();
    for view in views {
        if !scenes.contains(&view.scene) {
            scenes.push(view.scene);
        }
    }
    let mut device = None;
    let mut visited = Vec::with_capacity(views.len());
    for scene in scenes {
        let renderer = Renderer::without_window(replay_size())?;
        device.get_or_insert_with(|| renderer.device_info().clone());
        let stage = Stage::open(
            renderer,
            ServerChoice::Internal(Some(scene)),
            &TargetMotion::Held(held.targets.to_vec()),
            // Fast compressions would make two drawings of a view differ.
            Some(TexturePace::HighAtOnce),
        )?;
        let mut drawer = Drawer {
            stage,
            clock: Clock {
                last_frame: Instant::now(),
            },
            searchlight_point: held.searchlight,
            shutter_point: held.shutter,
            held: None,
            probes_settle: true,
            probe_samples: Vec::new(),
            lamp: None,
        };
        let started = Instant::now();
        load(&mut drawer.stage, &mut drawer.clock, scene)?;
        tracing::info!(
            "{scene} loaded and settled in {:.1} s",
            started.elapsed().as_secs_f64()
        );
        for (place, view) in views
            .iter()
            .enumerate()
            .filter(|(_, view)| view.scene == scene)
        {
            visited.push((place, view.name.clone(), visit(&mut drawer, view)?));
        }
    }
    visited.sort_by_key(|(place, _, _)| *place);
    Ok(Drawn {
        views: visited
            .into_iter()
            .map(|(_, name, made)| (name, made))
            .collect(),
        device: device.ok_or(ReferenceError::NoView)?,
    })
}

/// Draws `views` as the reference images show them: each settled through
/// the warm-up of a replay, the temporal anti-aliasing on.
pub(crate) fn draw_views(
    views: &[&ReferenceView],
    held: HeldPoints<'_>,
) -> Result<Drawn<Image>, ReferenceError> {
    visit_views(views, held, |drawer, view| {
        drawer.settle(view, Smoothing::On)?;
        drawer.picture()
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
