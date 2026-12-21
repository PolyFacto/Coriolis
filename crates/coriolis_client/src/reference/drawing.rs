//! Drawing the views without a window, through the code a game runs: the
//! client loads each scene from the server it runs inside itself, with
//! its content, and draws each view after the warm-up of a replay.

use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::image::Image;
use coriolis_import::TexturePace;
use coriolis_render::{DebugView, DetailSettings, DeviceInfo, Eye, Frame, Picture, Renderer};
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
/// the same at the last frame of every drawing.
fn draw(
    stage: &mut Stage,
    clock: &mut Clock,
    (view, searchlight_point): (&ReferenceView, f32),
) -> Result<Image, ReferenceError> {
    stage.hold_lights(view.time, searchlight_point);
    stage.renderer.restart_history();
    for _ in 0..=WARM_UP_FRAMES {
        clock.step(stage, view.mode)?;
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
