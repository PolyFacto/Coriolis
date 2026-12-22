//! On-screen debug panel: frame statistics, what drawing takes, the view
//! modes, the connection, the character, the data files in use, the
//! imported content and a reminder of the controls.
//!
//! The panel is a development tool, so its text is in English in the code
//! rather than in translation files.

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use coriolis_core::data::ReloadStatus;
use coriolis_core::math::Vec3;
use coriolis_net::{
    Compensation, Hit, LinkConditions, LinkStats, PlayerId, ServerStats, ShotOutcome,
};
use coriolis_render::{
    DebugView, ExposureFigures, FrameFigures, IndirectLightFigures, LightFigures,
    LightShadowFigures, PassTimes,
};
use coriolis_samples::SampleScene;
use coriolis_sim::LightSwitches;
use coriolis_sim::character::{CharacterState, Locomotion, Stance};
use coriolis_sim::clock::WorldTime;
use coriolis_sim::projectile::{Passage, PassageKind};
use coriolis_sim::surface::{CENTIMETRES_PER_METRE, SurfaceTypes};

use crate::app::ViewMode;
use crate::content::ContentStatus;
use crate::game::NetcodeStats;
use crate::shots::{HitTally, ServedShot};

/// How far back the frame statistics go.
const STATISTICS_SPAN: Duration = Duration::from_secs(1);

/// Minutes in an hour, to display the world's clock.
const MINUTES_PER_HOUR: f64 = 60.0;

/// Bytes in a mebibyte, to display graphics memory.
const BYTES_PER_MEBIBYTE: f64 = 1_048_576.0;

/// Where the panel first appears, in points from the top-left corner.
const INITIAL_POSITION: [f32; 2] = [12.0, 12.0];

/// Colour of the errors the panel reports.
const ERROR_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 110, 90);

/// Most problems of the content the panel lists; the console lists all.
const MAX_SHOWN_PROBLEMS: usize = 12;

/// Milliseconds in a second, to display durations.
const MILLISECONDS_PER_SECOND: f32 = 1000.0;

/// Bytes in a kilobyte, to display data rates.
const BYTES_PER_KILOBYTE: f32 = 1000.0;

/// What multiplies a share to display it as a percentage.
const PERCENT: f32 = 100.0;

/// Durations of the frames of the last second, with what the graphics card
/// took over the passes it timed in them.
#[derive(Debug, Default)]
pub(crate) struct FrameStats {
    recent: VecDeque<(Duration, Option<PassTimes>)>,
    /// What the durations in `recent` add up to.
    span: Duration,
}

impl FrameStats {
    /// Adds the duration of the frame that just ended, and forgets the
    /// frames that ended more than a second before it did.
    pub(crate) fn record(&mut self, frame_time: Duration) {
        self.recent.push_back((frame_time, None));
        self.span += frame_time;
        while self.span > STATISTICS_SPAN && self.recent.len() > 1 {
            if let Some((oldest, _)) = self.recent.pop_front() {
                self.span -= oldest;
            }
        }
    }

    /// Notes what the graphics card took over the passes of the latest
    /// frame recorded, when it timed them.
    pub(crate) fn note_passes(&mut self, times: Option<PassTimes>) {
        if let Some((_, latest)) = self.recent.back_mut() {
            *latest = times;
        }
    }

    /// The mean time of the passes over the recent frames that were timed;
    /// `None` when none was.
    pub(crate) fn pass_times(&self) -> Option<PassTimes> {
        PassTimes::mean(self.recent.iter().filter_map(|(_, times)| *times))
    }

    /// Mean duration of the recent frames; `None` before the first frame.
    pub(crate) fn average(&self) -> Option<Duration> {
        let count = u32::try_from(self.recent.len())
            .ok()
            .filter(|count| *count > 0)?;
        Some(self.span / count)
    }

    /// Longest of the recent frames; `None` before the first frame.
    pub(crate) fn worst(&self) -> Option<Duration> {
        self.recent.iter().map(|(time, _)| *time).max()
    }

    /// Frames drawn per second over the recent frames.
    pub(crate) fn frames_per_second(&self) -> Option<f32> {
        self.average()
            .filter(|average| !average.is_zero())
            .map(|average| average.as_secs_f32().recip())
    }
}

/// A data file the client keeps in step with.
pub(crate) struct DataFile<'a> {
    /// What the file holds, as shown in the panel.
    pub(crate) title: &'a str,
    /// Where the file is, relative to where the client was started.
    pub(crate) path: &'a str,
    /// Outcome of the latest attempts to read it.
    pub(crate) status: &'a ReloadStatus,
}

/// A set of tuning values the server sent and where they come from.
pub(crate) struct ServerValues<'a> {
    /// The values.
    pub(crate) values: &'a dyn fmt::Debug,
    /// How many times the server changed them, this one included.
    pub(crate) revision: u32,
    /// The file the server reads them from, when the server is the one
    /// inside this client.
    pub(crate) file: Option<DataFile<'a>>,
}

/// What the panel says of shooting.
pub(crate) struct ShootingInfo<'a> {
    /// The settings of the weapon and the life left, in words.
    pub(crate) weapon: String,
    /// Number of projectiles in flight on the server.
    pub(crate) projectiles: u16,
    /// The latest hit of the user's own rounds.
    pub(crate) last_hit: Option<&'a Hit>,
    /// The latest of the user's own rounds the server said the end of,
    /// as the server flew it, with the server's list of surface types.
    pub(crate) last_shot: Option<(&'a ServedShot, &'a SurfaceTypes)>,
    /// How far back the server judged the latest of the user's rounds.
    pub(crate) compensation: Option<&'a Compensation>,
    /// How often the client and the server agreed on what the user's
    /// rounds hit and went through.
    pub(crate) tally: HitTally,
}

/// What the panel says of the connection.
pub(crate) struct ConnectionInfo<'a> {
    /// The server, as the user knows it.
    pub(crate) server: &'a str,
    /// Where the connection stands, in words.
    pub(crate) state: String,
    /// The number the server gave this client.
    pub(crate) player: Option<PlayerId>,
    /// Number of players connected, this one included.
    pub(crate) player_count: Option<usize>,
    /// Ping, loss and data rates.
    pub(crate) link: Option<LinkStats>,
    /// What the server says of its own health.
    pub(crate) server_stats: Option<ServerStats>,
}

/// What the panel says of how the client holds its connection.
pub(crate) struct NetcodeInfo {
    /// The connection the bad-connection simulator imitates; nothing while
    /// it is off.
    pub(crate) simulator: Option<LinkConditions>,
    /// Prediction and smoothing figures, once the server described the
    /// players.
    pub(crate) stats: Option<NetcodeStats>,
    /// Whether the ghosts of what the server last said are drawn.
    pub(crate) shows_ghosts: bool,
}

/// What drawing a frame took.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnFigures {
    /// What the renderer said of the frame.
    pub(crate) frame: FrameFigures,
    /// Graphics memory the renderer holds, in bytes.
    pub(crate) memory_in_use: u64,
    /// Graphics memory the card offers the program, in bytes.
    pub(crate) memory_budget: u64,
}

/// What the panel displays besides the frame statistics.
pub(crate) struct PanelInfo<'a> {
    /// Simulation steps run each second.
    pub(crate) steps_per_second: u32,
    /// Where the camera is.
    pub(crate) camera_position: Vec3,
    /// Size of the drawn image, in pixels.
    pub(crate) resolution: (u32, u32),
    /// The scene the server simulates, once it is loaded.
    pub(crate) scene: Option<SampleScene>,
    /// What drawing the latest frame took, once a frame was drawn with the
    /// panel open.
    pub(crate) figures: Option<DrawnFigures>,
    /// The flight being recorded, or what became of the latest one.
    pub(crate) flight: Option<String>,
    /// What the keys and the mouse drive.
    pub(crate) view_mode: ViewMode,
    /// The connection to the server.
    pub(crate) connection: ConnectionInfo<'a>,
    /// How the client holds that connection.
    pub(crate) netcode: NetcodeInfo,
    /// The character, once the server described it.
    pub(crate) character: Option<&'a CharacterState>,
    /// Shooting, once the server described the character.
    pub(crate) shooting: Option<ShootingInfo<'a>>,
    /// The movement values, once the server sent them.
    pub(crate) movement: Option<ServerValues<'a>>,
    /// The shooting values, once the server sent them.
    pub(crate) shooting_values: Option<ServerValues<'a>>,
    /// The list of surface types, once the server sent it.
    pub(crate) surface_values: Option<ServerValues<'a>>,
    /// What the server leaves out of the picture when it looks small,
    /// once received.
    pub(crate) visibility_values: Option<ServerValues<'a>>,
    /// The values of exposure and bloom the server imposes, once received.
    pub(crate) lighting_values: Option<ServerValues<'a>>,
    /// The moment of the world, once the server told its clock.
    pub(crate) world_time: Option<WorldTime>,
    /// The switches of the lights, as the server last told them.
    pub(crate) light_switches: &'a LightSwitches,
    /// Where the imported content of the scene stands, once it is read.
    pub(crate) content: Option<&'a ContentStatus>,
    /// What the scene is made of where the centre of the screen aims.
    pub(crate) surface: SurfaceInfo<'a>,
    /// The file the client settings come from.
    pub(crate) settings_file: DataFile<'a>,
}

/// What the panel says of surfaces and of the content the server has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SurfaceInfo<'a> {
    /// The name of the surface type at the centre of the screen, when a
    /// shot from there would meet something.
    pub(crate) aimed: Option<&'a str>,
    /// The name of the material drawn at the centre of the screen, when
    /// something is drawn there.
    pub(crate) material: Option<&'a str>,
    /// How far a surface is looked for, in metres.
    pub(crate) reach: f32,
    /// Whether the server collides against the same placed models as this
    /// client, once both are known.
    pub(crate) matches_server: Option<bool>,
}

/// A moment of the world as the panel and the reports write it: its date,
/// then its hour and minute of local solar time.
pub(crate) fn clock_text(WorldTime { date, hour }: WorldTime) -> String {
    let (hours, minutes) = hours_and_minutes(hour);
    format!(
        "{:04}-{:02}-{:02} {hours:02}:{minutes:02}",
        date.year, date.month, date.day,
    )
}

/// The whole hours and the whole minutes past them of an hour of the day.
pub(crate) fn hours_and_minutes(hour: f64) -> (f64, f64) {
    let minutes = (hour * MINUTES_PER_HOUR).floor();
    let whole_hours = (minutes / MINUTES_PER_HOUR).floor();
    (whole_hours, minutes - whole_hours * MINUTES_PER_HOUR)
}

/// What the panel says of the world's clock.
fn world_time_text(time: Option<WorldTime>) -> String {
    time.map_or_else(
        || "World clock: not received from the server yet".to_owned(),
        |time| format!("World clock: {} (local solar time)", clock_text(time)),
    )
}

/// What the panel says of the switches of the lights: each by its name,
/// off, or on at the share of their brightness its lights shine with.
fn light_switches_text(switches: &LightSwitches) -> String {
    if switches.is_empty() {
        return "Light switches: none set by the server".to_owned();
    }
    let states: Vec<String> = switches
        .iter()
        .map(|(name, switch)| {
            if switch.on {
                format!("{name} on at {:.0} %", switch.intensity * PERCENT)
            } else {
                format!("{name} off")
            }
        })
        .collect();
    format!("Light switches: {}", states.join(", "))
}

/// What the panel says of the surface aimed at.
fn surface_text(surface: &SurfaceInfo<'_>) -> String {
    match surface.aimed {
        Some(name) => format!("Surface aimed at: {name}"),
        None => format!("Surface aimed at: nothing within {:.0} m", surface.reach),
    }
}

/// What the panel says of the material drawn at the centre of the screen.
fn material_text(surface: &SurfaceInfo<'_>) -> String {
    format!(
        "Material aimed at: {}",
        surface.material.unwrap_or("nothing, the sky")
    )
}

/// Shows the surface type and the material aimed at, and whether the
/// server collides against the same content.
fn show_surface(ui: &mut egui::Ui, surface: &SurfaceInfo<'_>) {
    ui.label(surface_text(surface));
    ui.label(material_text(surface));
    match surface.matches_server {
        Some(true) => {
            ui.label("Placed models: the same as the server's");
        }
        Some(false) => {
            ui.colored_label(ERROR_COLOR, crate::hud::CONTENT_MENTION);
        }
        None => {}
    }
}

/// How the panel names a stance.
fn stance_name(stance: Stance) -> &'static str {
    match stance {
        Stance::Standing => "standing",
        Stance::Crouched => "crouched",
        Stance::Prone => "prone",
    }
}

/// What the panel says of the character's stance.
fn stance_text(character: &CharacterState) -> String {
    let goal = stance_name(character.stance.goal());
    if character.stance.is_settled() {
        goal.to_owned()
    } else {
        format!("going {goal}")
    }
}

/// What the panel says of how the character relates to the ground.
fn locomotion_text(locomotion: &Locomotion) -> &'static str {
    match locomotion {
        Locomotion::Grounded => "grounded",
        Locomotion::Airborne => "airborne",
        Locomotion::Vaulting(_) => "vaulting",
    }
}

/// What the panel says of when a file's values were last applied.
fn reload_text(status: &ReloadStatus) -> String {
    match status.last_reload {
        Some(when) => format!("applied {:.0} s ago", when.elapsed().as_secs_f32()),
        None => "never read: built-in values in use".to_owned(),
    }
}

/// Shows where a data file stands: when it was applied and what is wrong
/// with it, if anything.
fn show_data_file(ui: &mut egui::Ui, file: &DataFile<'_>) {
    ui.label(format!(
        "{} ({}): {}",
        file.title,
        file.path,
        reload_text(file.status)
    ));
    if let Some(error) = &file.status.last_error {
        ui.colored_label(ERROR_COLOR, format!("Not applied: {error}"));
    }
    if let Some(error) = &file.status.watch_error {
        ui.colored_label(
            ERROR_COLOR,
            format!("Saving it will not be noticed: {error}"),
        );
    }
}

/// What the panel says of the imported content of the scene.
fn content_text(status: &ContentStatus) -> String {
    let read = match status.last_read {
        Some((when, duration)) => format!(
            "read {:.0} s ago in {:.0} ms",
            when.elapsed().as_secs_f32(),
            milliseconds(duration)
        ),
        None => "being read".to_owned(),
    };
    format!(
        "Content: {} objects placed, {} models in {} parts, {} textures; {read}",
        status.placed, status.models, status.parts, status.textures
    )
}

/// What the panel says of the solid materials worn by an open mesh.
fn open_materials_text(materials: &[String]) -> String {
    let shown: Vec<&str> = materials
        .iter()
        .take(MAX_SHOWN_PROBLEMS)
        .map(String::as_str)
        .collect();
    let hidden = materials.len() - shown.len();
    let more = if hidden > 0 {
        format!(" and {hidden} more")
    } else {
        String::new()
    };
    format!(
        "Solid materials on an open mesh, which stops every round (close the mesh, or give \
         the material a sheet thickness): {}{more}",
        shown.join(", ")
    )
}

/// Shows the imported content of the scene: what the map places, whether
/// it follows its files, and everything that is wrong with it.
fn show_content(ui: &mut egui::Ui, status: Option<&ContentStatus>) {
    let Some(status) = status else {
        return;
    };
    ui.label(content_text(status));
    if !status.reimports {
        ui.label("Automatic reimport is off (content.auto_reimport in the client settings)");
    }
    if let Some(error) = &status.watch_error {
        ui.colored_label(
            ERROR_COLOR,
            format!("Changes of the content will not be noticed: {error}"),
        );
    }
    if !status.unset_materials.is_empty() {
        let shown: Vec<&str> = status
            .unset_materials
            .iter()
            .take(MAX_SHOWN_PROBLEMS)
            .map(String::as_str)
            .collect();
        let hidden = status.unset_materials.len() - shown.len();
        let more = if hidden > 0 {
            format!(" and {hidden} more")
        } else {
            String::new()
        };
        ui.label(format!(
            "Materials without a surface type, the default one in use: {}{more}",
            shown.join(", ")
        ));
    }
    if !status.open_materials.is_empty() {
        ui.colored_label(ERROR_COLOR, open_materials_text(&status.open_materials));
    }
    for problem in status.problems.iter().take(MAX_SHOWN_PROBLEMS) {
        ui.colored_label(ERROR_COLOR, format!("{}: {}", problem.file, problem.reason));
    }
    let hidden = status.problems.len().saturating_sub(MAX_SHOWN_PROBLEMS);
    if hidden > 0 {
        ui.colored_label(
            ERROR_COLOR,
            format!("and {hidden} more problems, listed in the console"),
        );
    }
}

/// Shows the character: what drives the view, speed, stance and state.
fn show_character(ui: &mut egui::Ui, info: &PanelInfo<'_>) {
    ui.label(match info.view_mode {
        ViewMode::Character => "View: character",
        ViewMode::FreeCamera => "View: free camera",
    });
    let Some(character) = info.character else {
        ui.label("Character: not received from the server yet");
        return;
    };
    ui.label(format!("Speed: {:.1} m/s", character.horizontal_speed()));
    ui.label(format!("Stance: {}", stance_text(character)));
    ui.label(format!("State: {}", locomotion_text(&character.locomotion)));
}

/// What the panel says of the time a packet takes to go to the server and
/// back.
fn ping_text(ping: Option<Duration>) -> String {
    ping.map_or_else(
        || "not measured yet".to_owned(),
        |ping| format!("{:.0} ms", milliseconds(ping)),
    )
}

/// Shows the connection: server, state, ping, loss, data rates and the
/// server's health.
fn show_connection(ui: &mut egui::Ui, connection: &ConnectionInfo<'_>) {
    ui.label(format!(
        "Server: {} ({})",
        connection.server, connection.state
    ));
    if let (Some(player), Some(count)) = (connection.player, connection.player_count) {
        ui.label(format!("You are {player}; {count} connected"));
    }
    if let Some(link) = connection.link {
        ui.label(format!(
            "Ping: {}    Loss: {:.1} %",
            ping_text(link.ping),
            link.loss * PERCENT
        ));
        ui.label(format!(
            "Sent: {:.1} kB/s    Received: {:.1} kB/s",
            link.sent_per_second / BYTES_PER_KILOBYTE,
            link.received_per_second / BYTES_PER_KILOBYTE
        ));
    }
    if let Some(stats) = connection.server_stats {
        ui.label(format!(
            "Server: {:.1} steps per second, {:.3} ms per step",
            stats.steps_per_second,
            milliseconds(stats.step_time)
        ));
    }
}

/// What the panel says of the bad-connection simulator.
fn simulator_text(simulator: Option<LinkConditions>) -> String {
    match simulator {
        Some(conditions) => format!(
            "Simulator: on, ping +{:.0} ms, irregularity {:.0} ms, loss {:.1} %",
            milliseconds(conditions.added_ping),
            milliseconds(conditions.irregularity),
            conditions.loss * PERCENT
        ),
        None => "Simulator: off".to_owned(),
    }
}

/// What the panel says of the prediction of the local character.
fn prediction_text(stats: &NetcodeStats) -> String {
    format!(
        "Prediction: {} steps ahead of the server, pace {:+.1} %",
        stats.steps_ahead,
        (stats.pace - 1.0) * PERCENT
    )
}

/// What the panel says of the corrections of the local character.
fn corrections_text(stats: &NetcodeStats) -> String {
    format!(
        "Corrections over the last seconds: {}, largest {:.1} cm ({} since connecting)",
        stats.corrections.count,
        stats.corrections.largest * CENTIMETRES_PER_METRE,
        stats.corrections.total
    )
}

/// What the panel says of the smoothing of the other players.
fn smoothing_text(stats: &NetcodeStats) -> String {
    let delay = stats.display_delay.map_or_else(
        || "not started".to_owned(),
        |delay| format!("{:.0} ms in the past", milliseconds(delay)),
    );
    format!(
        "Other players: drawn {delay}, carried on without news {:.1} % of the time",
        stats.carried_on_share * PERCENT
    )
}

/// Shows how the client holds its connection: the simulator, the
/// prediction of the local character and the smoothing of the others.
fn show_netcode(ui: &mut egui::Ui, netcode: &NetcodeInfo) {
    ui.label(simulator_text(netcode.simulator));
    if let Some(stats) = &netcode.stats {
        ui.label(prediction_text(stats));
        ui.label(corrections_text(stats));
        ui.label(smoothing_text(stats));
    }
    ui.label(if netcode.shows_ghosts {
        "Ghosts: shown (what the server last said, without smoothing)"
    } else {
        "Ghosts: hidden"
    });
}

/// Shows a set of tuning values, named `name` with a capital: where they
/// come from and what they are.
fn show_values(ui: &mut egui::Ui, name: &str, values: Option<&ServerValues<'_>>) {
    let Some(values) = values else {
        ui.label(format!("{name} values: not received from the server yet"));
        return;
    };
    if let Some(file) = &values.file {
        show_data_file(ui, file);
    } else {
        ui.label(format!(
            "{name} values: read by the server from its own file"
        ));
    }
    ui.collapsing(
        format!(
            "{name} values sent by the server (version {})",
            values.revision
        ),
        |ui| {
            ui.monospace(format!("{:#?}", values.values));
        },
    );
}

/// What the panel says of a hit.
fn hit_text(hit: &Hit) -> String {
    let through = if hit.crossings == 0 && hit.bounces == 0 {
        String::new()
    } else {
        format!(
            ", {:.0} m/s lost on the way (crossings: {}, ricochets: {})",
            hit.speed_lost, hit.crossings, hit.bounces
        )
    };
    format!(
        "Last hit: {}, {}, {:.1} m away, {:.0} damage, after {:.0} ms of flight, at {:.0} \
         m/s{through}",
        hit.target,
        hit.zone,
        hit.distance,
        hit.damage,
        hit.flight_time * MILLISECONDS_PER_SECOND,
        hit.speed
    )
}

/// What the panel says of a surface a round went through or bounced off.
fn passage_text(passage: &Passage, types: &SurfaceTypes) -> String {
    let surface = &types.get(passage.surface).name;
    let speeds = format!(
        "{:.0} to {:.0} m/s",
        passage.speed_in,
        passage.velocity_out.length()
    );
    match passage.kind {
        PassageKind::Crossed { thickness } => format!(
            "{surface}, {:.1} cm: {speeds}",
            thickness * CENTIMETRES_PER_METRE
        ),
        PassageKind::Bounced { angle } => format!(
            "ricochet on {surface} at {:.0} degrees: {speeds}",
            angle.to_degrees()
        ),
    }
}

/// What the panel says of the latest of the user's rounds the server said
/// the end of: what happened to it, in order, one line per thing.
fn served_shot_lines(shot: &ServedShot, types: &SurfaceTypes) -> Vec<String> {
    let mut lines: Vec<String> = shot
        .passages
        .iter()
        .map(|passage| passage_text(passage, types))
        .collect();
    lines.push(match &shot.end.outcome {
        ShotOutcome::Expired => "flew on until it was removed".to_owned(),
        ShotOutcome::Hit(hit) => {
            format!("hit {}, {}, at {:.0} m/s", hit.target, hit.zone, hit.speed)
        }
        ShotOutcome::Scenery { surface, depth } => {
            let surface = &types.get(*surface).name;
            if *depth > 0.0 {
                format!(
                    "stopped in {surface} after {:.1} cm",
                    depth * CENTIMETRES_PER_METRE
                )
            } else {
                format!("stopped on {surface}")
            }
        }
    });
    lines
}

/// Shows shooting: the weapon, the projectiles in flight and the latest
/// hit.
fn show_shooting(ui: &mut egui::Ui, shooting: Option<&ShootingInfo<'_>>) {
    let Some(shooting) = shooting else {
        return;
    };
    ui.label(&shooting.weapon);
    ui.label(format!(
        "Projectiles in flight on the server: {}",
        shooting.projectiles
    ));
    ui.label(
        shooting
            .last_hit
            .map_or_else(|| "Last hit: none yet".to_owned(), hit_text),
    );
    ui.label(
        shooting
            .compensation
            .map_or_else(|| "Last shot: none yet".to_owned(), compensation_text),
    );
    if let Some((shot, types)) = shooting.last_shot {
        ui.label("Last shot, as the server flew it:");
        for line in served_shot_lines(shot, types) {
            ui.label(format!("    {line}"));
        }
    }
    ui.label(tally_text(shooting.tally));
}

/// How far back in time the server judged a round, in words.
fn compensation_text(compensation: &Compensation) -> String {
    let cut = if compensation.is_cut {
        ", cut short: lead the target by the rest"
    } else {
        ""
    };
    format!(
        "Last shot judged {:.0} ms back in time{cut}",
        compensation.seconds * MILLISECONDS_PER_SECOND
    )
}

/// How often the client and the server agreed on hits and on what rounds
/// went through, in words.
fn tally_text(tally: HitTally) -> String {
    format!(
        "Hits counted: {}    shown but not counted: {}    counted but not shown: {}    rounds \
         through other surfaces than the server's: {}",
        tally.counted, tally.refused, tally.unannounced, tally.differing
    )
}

fn milliseconds(duration: Duration) -> f32 {
    duration.as_secs_f32() * MILLISECONDS_PER_SECOND
}

#[expect(
    clippy::cast_precision_loss,
    reason = "amounts of graphics memory stay far below what an f64 holds exactly"
)]
fn mebibytes(bytes: u64) -> f64 {
    bytes as f64 / BYTES_PER_MEBIBYTE
}

/// What the panel says of graphics memory.
fn memory_text(figures: &DrawnFigures) -> String {
    format!(
        "Video memory: {:.0} MiB used by the engine, {:.0} MiB offered by the card",
        mebibytes(figures.memory_in_use),
        mebibytes(figures.memory_budget)
    )
}

/// What the panel says of what a frame drew, one line per figure. What the
/// graphics card counted is missing from the first frames drawn with the
/// panel open.
fn figures_text(frame: &FrameFigures) -> Vec<String> {
    let Some(culling) = &frame.culling else {
        return vec![
            format!("Objects: {} in the scene", frame.objects),
            format!("Clusters: {} in the scene", frame.clusters),
            format!("Triangles: {} in the scene", frame.triangles),
            format!("Draw calls: {}", frame.draw_calls),
        ];
    };
    vec![
        format!(
            "Objects: {} in the scene, {} left after culling",
            frame.objects, culling.objects_left
        ),
        format!(
            "Clusters: {} in the scene, {} out of view, {} facing away, {} hidden, {} drawn",
            frame.clusters,
            culling.clusters_out_of_view,
            culling.clusters_facing_away,
            culling.clusters_hidden,
            culling.clusters_drawn
        ),
        format!(
            "Triangles: {} in the scene, {} drawn",
            frame.triangles, culling.triangles_drawn
        ),
        levels_text(&culling.objects_at_level),
        format!(
            "Objects fading between two levels: {}    left out as too small: {}",
            culling.objects_fading, culling.objects_vanished
        ),
        format!("Draw calls: {}", frame.draw_calls),
    ]
}

/// What the panel says of the exposure of a frame: where the eye is, the
/// base it adapts around, and how far from it.
fn exposure_text(exposure: &ExposureFigures) -> String {
    format!(
        "Exposure: EV100 {:.1} (base {:.1}, eye {:+.1} stops)",
        exposure.ev100,
        exposure.base_ev100,
        exposure.adaptation_stops()
    )
}

/// What the panel says of the time the graphics card took over the passes
/// it timed, the mean over the last second.
fn passes_text(times: &PassTimes) -> String {
    format!(
        "Graphics card over the last second: shadows {:.2} ms (far cascade {:.2} ms), \
         shadows of lights {:.2} ms, sky occlusion {:.2} ms, probes {:.2} ms, \
         top-level structure {:.2} ms, light grid {:.2} ms, lighting {:.2} ms, \
         temporal anti-aliasing {:.2} ms",
        times.shadows,
        times.far_cascade,
        times.light_shadows,
        times.sky_occlusion,
        times.probes,
        times.top_level,
        times.light_grid,
        times.lighting,
        times.temporal_aa
    )
}

/// What the panel says of the probes of indirect light of a frame: how
/// many there are, how many it updated, how many stand inside something or
/// wait for their first update, the graphics memory they hold, then how many
/// lights bounce through them and how many do not for want of room. What the
/// graphics card counted is missing from the first frames drawn with the
/// panel open.
fn indirect_light_text(probes: &IndirectLightFigures) -> String {
    let counted = match (probes.off, probes.waiting) {
        (Some(off), Some(waiting)) => format!(", {off} inside something, {waiting} waiting"),
        _ => String::new(),
    };
    let cells = probes
        .lamps_left_out_of_cells
        .map_or_else(String::new, |count| format!(", {count} left out of cells"));
    format!(
        "Probes: {} in every grid, {} updated{counted}, {:.1} MiB; \
         {} lights bounce, {} left out{cells}",
        probes.probes,
        probes.updated,
        mebibytes(probes.video_memory),
        probes.lamps,
        probes.lamps_left_out,
    )
}

/// What the panel says of the point and spot lights of a frame: how many
/// the scene has, how many are in view, and how many the frame and the
/// cells of the light grid had no room for. What the graphics card counted
/// is missing from the first frames drawn with the panel open.
fn lights_text(lights: &LightFigures) -> String {
    let grid = lights.grid.map_or_else(String::new, |grid| {
        format!(
            ", at most {} in one cell, {} left out of full cells",
            grid.most_in_cell, grid.left_out_of_cells
        )
    });
    format!(
        "Lights: {} immobile, {} moving, {} in view, {} left out of the frame{grid}",
        lights.immobile, lights.moving, lights.visible, lights.left_out
    )
}

/// What the panel says of the shadows of point and spot lights: how many
/// lights in view of each reserve cast one, and how many kept shadows the
/// frame read as they were or drew again.
fn light_shadows_text(shadows: &LightShadowFigures) -> String {
    format!(
        "Shadows of lights: {} of {} priority lights in view, {} of {} other lights that cast \
         ({} without), kept shadows {} reused, {} drawn again",
        shadows.priority_shadowed,
        shadows.priority_in_view,
        shadows.others_shadowed,
        shadows.others_in_view,
        shadows.others_unshadowed,
        shadows.kept_reused,
        shadows.kept_redrawn
    )
}

/// What the panel says of the levels of detail objects were drawn at: the
/// number at each level, the full one first, up to the lightest any was
/// drawn at.
fn levels_text(objects_at_level: &[u64]) -> String {
    let used = objects_at_level
        .iter()
        .rposition(|count| *count > 0)
        .map_or(1, |last| last + 1);
    let counts: Vec<String> = objects_at_level[..used]
        .iter()
        .enumerate()
        .map(|(level, count)| format!("{count} at {level}"))
        .collect();
    format!("Levels of detail: {}", counts.join(", "))
}

/// Shows what drawing takes and lets the user choose what the scene is
/// drawn as.
fn show_rendering(
    ui: &mut egui::Ui,
    figures: Option<&DrawnFigures>,
    pass_times: Option<PassTimes>,
    view: &mut DebugView,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Scene drawn as:");
        for candidate in DebugView::ALL {
            ui.radio_value(view, candidate, candidate.name());
        }
    });
    let Some(figures) = figures else {
        return;
    };
    ui.label(memory_text(figures));
    for line in figures_text(&figures.frame) {
        ui.label(line);
    }
    ui.label(lights_text(&figures.frame.lights));
    ui.label(light_shadows_text(&figures.frame.lights.shadows));
    ui.label(indirect_light_text(&figures.frame.indirect_light));
    if let Some(times) = &pass_times {
        ui.label(passes_text(times));
    }
    if let Some(exposure) = &figures.frame.exposure {
        ui.label(exposure_text(exposure));
    }
}

/// Draws the debug panel, which may change what the scene is drawn as, and
/// says whether its content is shown: the figures of drawing are only
/// worked out while it is.
pub(crate) fn show(
    ui: &egui::Ui,
    stats: &FrameStats,
    info: &PanelInfo<'_>,
    view: &mut DebugView,
) -> bool {
    egui::Window::new("Debug")
        .default_pos(INITIAL_POSITION)
        .resizable(false)
        .show(ui.ctx(), |ui| {
            if let (Some(rate), Some(average), Some(worst)) =
                (stats.frames_per_second(), stats.average(), stats.worst())
            {
                ui.label(format!("{rate:.0} frames per second"));
                ui.label(format!(
                    "Frame time over the last second: mean {:.2} ms, worst {:.2} ms",
                    milliseconds(average),
                    milliseconds(worst)
                ));
            }
            show_rendering(ui, info.figures.as_ref(), stats.pass_times(), view);
            ui.label(format!(
                "Simulation: {} steps per second",
                info.steps_per_second
            ));
            ui.label(format!(
                "Resolution: {} x {}",
                info.resolution.0, info.resolution.1
            ));
            if let Some(scene) = info.scene {
                ui.label(format!("Scene: {scene}"));
            }
            let position = info.camera_position;
            ui.label(format!(
                "Camera: X {:.1} m, Y {:.1} m, Z {:.1} m",
                position.x, position.y, position.z
            ));
            if let Some(flight) = &info.flight {
                ui.label(flight);
            }
            ui.separator();
            show_connection(ui, &info.connection);
            show_netcode(ui, &info.netcode);
            ui.separator();
            show_character(ui, info);
            show_shooting(ui, info.shooting.as_ref());
            ui.separator();
            show_values(ui, "Movement", info.movement.as_ref());
            show_values(ui, "Shooting", info.shooting_values.as_ref());
            show_values(ui, "Surface", info.surface_values.as_ref());
            show_values(ui, "Visibility", info.visibility_values.as_ref());
            show_values(ui, "Lighting", info.lighting_values.as_ref());
            ui.label(world_time_text(info.world_time));
            ui.label(light_switches_text(info.light_switches));
            show_data_file(ui, &info.settings_file);
            show_content(ui, info.content);
            show_surface(ui, &info.surface);
            ui.separator();
            ui.label(
                "Character: the mouse looks around; Escape frees the cursor, a click takes it back",
            );
            ui.label("Free camera: hold the right mouse button to look around");
            ui.label("F1: character / free camera");
            ui.label("F2: ask the server to return to a start point");
            ui.label("F3: bad-connection simulator on / off");
            ui.label("F4: ghosts of what the server last said (own one: free camera),");
            ui.label("    and what it judged of your rounds: their path, the targets hit");
            ui.label("F5: record what is seen as a flight, on foot or flying; F5 again writes it");
            ui.label("F6: freeze the culling, then fly away with F1 to see what was left out");
            ui.label("T + mouse wheel: ask the server to move the hour of the world");
            ui.label("W A S D (Z Q S D on AZERTY): move");
            ui.label("Left Shift: sprint");
            ui.label("Space: jump, or vault when moving towards an obstacle");
            ui.label("C: crouch    X: prone");
            ui.label("Left mouse button: fire    B: fire mode");
            ui.label("Page Up / Page Down: zero the weapon farther / nearer");
            ui.label("Free camera: Space / left Ctrl go up / down, left Shift flies faster");
        })
        .is_some_and(|shown| shown.inner.is_some())
}

#[cfg(test)]
mod tests {
    use coriolis_sim::LightSwitch;
    use coriolis_sim::character::StanceState;

    use super::*;

    const TOLERANCE: f32 = 1e-3;

    #[test]
    fn the_switches_of_the_lights_are_listed_by_name() {
        let mut switches = LightSwitches::new();
        assert_eq!(
            light_switches_text(&switches),
            "Light switches: none set by the server"
        );
        switches.set("street_lamps", LightSwitch::ON).unwrap();
        switches.set("porch", LightSwitch::OFF).unwrap();
        switches
            .set(
                "hall",
                LightSwitch {
                    on: true,
                    intensity: 0.25,
                },
            )
            .unwrap();
        assert_eq!(
            light_switches_text(&switches),
            "Light switches: hall on at 25 %, porch off, street_lamps on at 100 %"
        );
    }

    #[test]
    fn there_is_nothing_to_report_before_the_first_frame() {
        let stats = FrameStats::default();
        assert!(stats.average().is_none());
        assert!(stats.worst().is_none());
        assert!(stats.frames_per_second().is_none());
    }

    #[test]
    fn statistics_cover_the_recorded_frames() {
        let mut stats = FrameStats::default();
        stats.record(Duration::from_millis(10));
        stats.record(Duration::from_millis(30));
        assert_eq!(stats.average(), Some(Duration::from_millis(20)));
        assert_eq!(stats.worst(), Some(Duration::from_millis(30)));
        assert!((stats.frames_per_second().unwrap() - 50.0).abs() < TOLERANCE);
    }

    #[test]
    fn the_times_of_the_passes_are_the_mean_of_the_timed_frames_of_the_last_second() {
        let mut stats = FrameStats::default();
        assert_eq!(stats.pass_times(), None);
        let times = |shadows| PassTimes {
            shadows,
            far_cascade: shadows / 4.0,
            sky_occlusion: 0.3,
            top_level: 0.0,
            light_grid: 0.05,
            light_shadows: 0.4,
            temporal_aa: 0.15,
            probes: 0.6,
            lighting: 0.25,
        };
        stats.record(Duration::from_millis(900));
        stats.note_passes(Some(times(4.0)));
        stats.record(Duration::from_millis(10));
        stats.note_passes(Some(times(1.0)));
        // A frame that was not timed does not count.
        stats.record(Duration::from_millis(10));
        stats.note_passes(None);
        stats.record(Duration::from_millis(10));
        stats.note_passes(Some(times(2.0)));
        let mean = stats.pass_times().unwrap();
        assert!((mean.shadows - 7.0 / 3.0).abs() < 1e-9);
        // The slow frame ended more than a second before the latest did.
        stats.record(Duration::from_millis(100));
        stats.note_passes(Some(times(3.0)));
        let mean = stats.pass_times().unwrap();
        assert!((mean.shadows - 2.0).abs() < 1e-9);
        assert!((mean.far_cascade - 0.5).abs() < 1e-9);
        assert_eq!(
            passes_text(&mean),
            "Graphics card over the last second: shadows 2.00 ms (far cascade 0.50 ms), \
             shadows of lights 0.40 ms, sky occlusion 0.30 ms, probes 0.60 ms, \
             top-level structure 0.00 ms, light grid 0.05 ms, lighting 0.25 ms, \
             temporal anti-aliasing 0.15 ms"
        );
    }

    #[test]
    fn frames_older_than_a_second_are_forgotten() {
        let mut stats = FrameStats::default();
        stats.record(Duration::from_millis(500));
        for _ in 0..49 {
            stats.record(Duration::from_millis(10));
        }
        // The slow frame ended less than a second before the latest did.
        assert_eq!(stats.worst(), Some(Duration::from_millis(500)));
        stats.record(Duration::from_millis(10));
        stats.record(Duration::from_millis(10));
        assert_eq!(stats.worst(), Some(Duration::from_millis(10)));
        assert_eq!(stats.average(), Some(Duration::from_millis(10)));
        // A frame longer than a second is still reported.
        stats.record(Duration::from_secs(3));
        assert_eq!(stats.worst(), Some(Duration::from_secs(3)));
        assert_eq!(stats.average(), Some(Duration::from_secs(3)));
    }

    #[test]
    fn the_probes_are_counted_once_the_graphics_card_counted_them() {
        let mut probes = IndirectLightFigures {
            probes: 27_648,
            updated: 3906,
            video_memory: 3 * 1_048_576,
            lamps: 96,
            ..IndirectLightFigures::default()
        };
        assert_eq!(
            indirect_light_text(&probes),
            "Probes: 27648 in every grid, 3906 updated, 3.0 MiB; 96 lights bounce, 0 left out"
        );
        probes.off = Some(120);
        probes.waiting = Some(0);
        probes.lamps_left_out_of_cells = Some(2);
        assert_eq!(
            indirect_light_text(&probes),
            "Probes: 27648 in every grid, 3906 updated, 120 inside something, 0 waiting, 3.0 MiB; \
             96 lights bounce, 0 left out, 2 left out of cells"
        );
    }

    #[test]
    fn the_exposure_is_shown_in_stops_around_its_base() {
        let exposure = ExposureFigures {
            ev100: 13.3,
            base_ev100: 15.3,
            measured_ev100: 12.0,
        };
        assert_eq!(
            exposure_text(&exposure),
            "Exposure: EV100 13.3 (base 15.3, eye -2.0 stops)"
        );
    }

    #[test]
    fn what_drawing_takes_is_shown_in_figures() {
        let mut frame = FrameFigures {
            draw_calls: 2,
            objects: 5078,
            clusters: 180_000,
            triangles: 13_670_004,
            culling: None,
            aimed_instance: None,
            exposure: None,
            pass_times: None,
            lights: LightFigures::default(),
            indirect_light: IndirectLightFigures::default(),
        };
        let lines = figures_text(&frame);
        assert_eq!(lines[0], "Objects: 5078 in the scene");
        assert_eq!(lines[3], "Draw calls: 2");

        frame.culling = Some(coriolis_render::CullingFigures {
            objects_at_level: [700, 150, 0, 50, 0, 0, 0, 0],
            objects_fading: 3,
            objects_vanished: 12,
            objects_left: 900,
            clusters_out_of_view: 150_000,
            clusters_facing_away: 10_000,
            clusters_hidden: 12_000,
            clusters_drawn: 8000,
            triangles_drawn: 1_500_000,
        });
        assert_eq!(
            figures_text(&frame),
            [
                "Objects: 5078 in the scene, 900 left after culling",
                "Clusters: 180000 in the scene, 150000 out of view, 10000 facing away, \
                 12000 hidden, 8000 drawn",
                "Triangles: 13670004 in the scene, 1500000 drawn",
                "Levels of detail: 700 at 0, 150 at 1, 0 at 2, 50 at 3",
                "Objects fading between two levels: 3    left out as too small: 12",
                "Draw calls: 2",
            ]
        );
        assert_eq!(levels_text(&[0; 8]), "Levels of detail: 0 at 0");
        frame.lights = LightFigures {
            immobile: 40,
            moving: 2,
            visible: 12,
            left_out: 0,
            grid: None,
            shadows: LightShadowFigures::default(),
        };
        assert_eq!(
            lights_text(&frame.lights),
            "Lights: 40 immobile, 2 moving, 12 in view, 0 left out of the frame"
        );
        frame.lights.grid = Some(coriolis_render::LightGridFigures {
            most_in_cell: 5,
            left_out_of_cells: 0,
        });
        assert_eq!(
            lights_text(&frame.lights),
            "Lights: 40 immobile, 2 moving, 12 in view, 0 left out of the frame, \
             at most 5 in one cell, 0 left out of full cells"
        );
        frame.lights.shadows = LightShadowFigures {
            priority_in_view: 1,
            priority_shadowed: 1,
            others_in_view: 11,
            others_shadowed: 8,
            others_unshadowed: 3,
            kept_reused: 7,
            kept_redrawn: 1,
        };
        assert_eq!(
            light_shadows_text(&frame.lights.shadows),
            "Shadows of lights: 1 of 1 priority lights in view, 8 of 11 other lights that cast \
             (3 without), kept shadows 7 reused, 1 drawn again"
        );
        let memory = memory_text(&DrawnFigures {
            frame,
            memory_in_use: 64 * 1_048_576,
            memory_budget: 11_000 * 1_048_576,
        });
        assert_eq!(
            memory,
            "Video memory: 64 MiB used by the engine, 11000 MiB offered by the card"
        );
    }

    #[test]
    fn a_stance_is_named_and_a_change_of_stance_is_told_apart() {
        let mut character = CharacterState::standing_at(Vec3::ZERO);
        assert_eq!(stance_text(&character), "standing");
        character.stance = StanceState::settled(Stance::Prone);
        assert_eq!(stance_text(&character), "prone");
    }

    #[test]
    fn the_state_of_the_character_is_named() {
        assert_eq!(locomotion_text(&Locomotion::Grounded), "grounded");
        assert_eq!(locomotion_text(&Locomotion::Airborne), "airborne");
    }

    #[test]
    fn a_file_never_read_says_that_built_in_values_are_in_use() {
        assert!(reload_text(&ReloadStatus::default()).contains("built-in"));
    }

    #[test]
    fn a_ping_is_shown_in_milliseconds_once_measured() {
        assert_eq!(ping_text(Some(Duration::from_millis(42))), "42 ms");
        assert_eq!(ping_text(None), "not measured yet");
    }

    #[test]
    fn the_simulator_is_shown_with_the_values_in_use() {
        assert_eq!(simulator_text(None), "Simulator: off");
        let text = simulator_text(Some(LinkConditions {
            added_ping: Duration::from_millis(150),
            irregularity: Duration::from_millis(20),
            loss: 0.02,
        }));
        assert_eq!(
            text,
            "Simulator: on, ping +150 ms, irregularity 20 ms, loss 2.0 %"
        );
    }

    #[test]
    fn prediction_and_smoothing_are_shown_in_figures() {
        let stats = NetcodeStats {
            steps_ahead: 12,
            corrections: crate::predicted::CorrectionStats {
                count: 3,
                largest: 0.042,
                total: 7,
            },
            display_delay: Some(Duration::from_millis(50)),
            carried_on_share: 0.125,
            pace: 1.02,
        };
        let prediction = prediction_text(&stats);
        assert!(prediction.contains("12 steps ahead"), "{prediction}");
        assert!(prediction.contains("pace +2.0 %"), "{prediction}");
        let corrections = corrections_text(&stats);
        assert!(
            corrections.contains("3, largest 4.2 cm (7 since"),
            "{corrections}"
        );
        let smoothing = smoothing_text(&stats);
        assert!(smoothing.contains("50 ms in the past"), "{smoothing}");
        assert!(smoothing.contains("12.5 %"), "{smoothing}");
    }

    #[test]
    fn a_hit_is_told_with_who_where_and_how_hard() {
        let hit = Hit {
            target: coriolis_net::CharacterId(17),
            zone: coriolis_sim::hit_zones::HitZone::Head,
            distance: 99.96,
            flight_time: 0.1195,
            speed: 786.4,
            damage: 140.0,
            crossings: 0,
            bounces: 0,
            speed_lost: 0.0,
        };
        assert_eq!(
            hit_text(&hit),
            "Last hit: character 17, head, 100.0 m away, 140 damage, after 120 ms of flight, at 786 m/s"
        );
        let through = Hit {
            crossings: 2,
            bounces: 1,
            speed_lost: 113.6,
            ..hit
        };
        assert!(
            hit_text(&through)
                .ends_with("at 786 m/s, 114 m/s lost on the way (crossings: 2, ricochets: 1)"),
            "{}",
            hit_text(&through)
        );
    }

    #[test]
    fn the_last_shot_is_told_in_the_order_things_happened_to_it() {
        use coriolis_core::data::parse_record;
        use coriolis_net::{CharacterId, ShotEnd};

        let types: SurfaceTypes = parse_record(coriolis_server::BUILT_IN_SURFACE_TYPES).unwrap();
        let surface = |name: &str| types.id_of(name).unwrap();
        let passage = |kind, name: &str, speed_in: f32, speed_out: f32| Passage {
            kind,
            surface: surface(name),
            entry: Vec3::ZERO,
            exit: Vec3::ZERO,
            speed_in,
            velocity_out: Vec3::Y * speed_out,
        };
        let shot = ServedShot {
            passages: vec![
                passage(
                    PassageKind::Crossed { thickness: 0.05 },
                    "wood",
                    870.0,
                    795.0,
                ),
                passage(
                    PassageKind::Bounced {
                        angle: 12.0_f32.to_radians(),
                    },
                    "metal",
                    795.0,
                    556.4,
                ),
            ],
            end: ShotEnd {
                shooter: CharacterId(0),
                shot: 3,
                point: Vec3::ZERO,
                outcome: ShotOutcome::Scenery {
                    surface: surface("concrete"),
                    depth: 0.031,
                },
            },
        };
        assert_eq!(
            served_shot_lines(&shot, &types),
            [
                "wood, 5.0 cm: 870 to 795 m/s",
                "ricochet on metal at 12 degrees: 795 to 556 m/s",
                "stopped in concrete after 3.1 cm",
            ]
        );
    }

    #[test]
    fn durations_are_displayed_in_milliseconds() {
        assert!((milliseconds(Duration::from_millis(16)) - 16.0).abs() < TOLERANCE);
    }
}
