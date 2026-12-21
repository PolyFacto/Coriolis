//! What the user sees over the scene while playing: a dot where the
//! weapon is aimed, a mark when a round hits, the settings of the weapon
//! and what the game announces.
//!
//! Like the debug panel, this is development text, in English in the code.

use coriolis_net::CharacterId;
use coriolis_server::TestGroundNotice;
use coriolis_sim::WeaponTuning;
use coriolis_sim::weapon::WeaponState;

/// Colour of the dot in the middle of the screen.
const DOT_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 255, 255);

/// Colour of the mark that tells of a hit.
const HIT_MARK_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 70, 50);

/// Where the four strokes of the hit mark start and end, in dot radii from
/// the middle of the screen.
const HIT_MARK_SPAN: (f32, f32) = (3.0, 7.0);

/// Width of the strokes of the hit mark, in points.
const HIT_MARK_WIDTH: f32 = 2.0;

/// Distance of the announcement from the top of the screen and of the
/// weapon line from its bottom, in points.
const EDGE_MARGIN: f32 = 48.0;

/// Distance from the top of the screen of the mention that the culling is
/// frozen, in points: under the announcement.
const FROZEN_MENTION_MARGIN: f32 = 2.0 * EDGE_MARGIN;

/// Colour of the frame around the mention that the culling is frozen: the
/// orange of the pyramid that shows where it was frozen from.
const FROZEN_MENTION_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 140, 30);

/// What the screen says while the culling is frozen.
pub(crate) const FROZEN_MENTION: &str = "Culling frozen: what is drawn is what was seen from the \
                                         orange pyramid. F6 brings everything back";

/// Distance from the top of the screen of the mention that the content
/// differs from the server's, in points: under the one of the culling.
const CONTENT_MENTION_MARGIN: f32 = 3.0 * EDGE_MARGIN;

/// Colour of the frame around the mention that the content differs from
/// the server's: a red, since what is seen is not what is collided
/// against.
const CONTENT_MENTION_COLOR: egui::Color32 = egui::Color32::from_rgb(235, 70, 60);

/// What the screen says while the content differs from the server's.
pub(crate) const CONTENT_MENTION: &str = "Content differs from the server's: it collides against \
                                          what it read when it started. Restart the server";

/// Distance from the top of the screen of the mention that the temporal
/// anti-aliasing is off, in points: under the one of the content.
const SMOOTHING_MENTION_MARGIN: f32 = 4.0 * EDGE_MARGIN;

/// Colour of the frame around the mention that the temporal anti-aliasing
/// is off: a yellow, a comparison and not a fault.
const SMOOTHING_MENTION_COLOR: egui::Color32 = egui::Color32::from_rgb(240, 210, 60);

/// What the screen says while the temporal anti-aliasing is off.
pub(crate) const SMOOTHING_MENTION: &str = "Temporal anti-aliasing off. F7 turns it back on";

/// What separates the parts of the weapon line.
const PART_SEPARATOR: &str = "    ";

/// What is shown over the scene.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hud {
    /// Radius of the dot, in points.
    pub(crate) dot_radius: f32,
    /// Whether one of the user's rounds just hit.
    pub(crate) shows_hit: bool,
    /// The settings of the weapon and what the game says of the character.
    pub(crate) weapon: Option<String>,
    /// What the game announces.
    pub(crate) announcement: Option<String>,
}

/// The line that tells the settings of the weapon, and the life left when
/// the game tells it.
pub(crate) fn weapon_text(
    weapon: &WeaponState,
    tuning: &WeaponTuning,
    life: Option<f32>,
) -> String {
    let mode = tuning
        .fire_mode(weapon.fire_mode_index())
        .map(|mode| format!("Fire mode: {mode}"));
    let zeroing = tuning
        .zeroing_distance(weapon.zeroing_index())
        .map(|distance| format!("Zeroed at {distance:.0} m"));
    let life = life.map(|life| format!("Life: {life:.0}"));
    [mode, zeroing, life]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(PART_SEPARATOR)
}

/// How an announcement names a character to the user whose character is
/// `own`.
fn name_of(character: CharacterId, own: Option<CharacterId>) -> String {
    if Some(character) == own {
        "you".to_owned()
    } else if character.player().is_some() {
        character.to_string()
    } else {
        format!("target {}", character.0)
    }
}

/// What an announcement of the test ground says, to the user whose
/// character is `own`.
pub(crate) fn announcement_text(notice: TestGroundNotice, own: Option<CharacterId>) -> String {
    let TestGroundNotice::Kill { killer, victim } = notice;
    format!(
        "{} sent {} back to the start",
        name_of(killer, own),
        name_of(victim, own)
    )
}

/// Says something on screen in a frame of its own colour, under the top
/// of the screen, for as long as it is called.
fn show_mention(ui: &egui::Ui, text: &str, margin: f32, color: egui::Color32) {
    egui::Area::new(egui::Id::new(text))
        .anchor(egui::Align2::CENTER_TOP, egui::Vec2::new(0.0, margin))
        .interactable(false)
        .show(ui.ctx(), |ui| {
            let mut frame = egui::Frame::popup(ui.style());
            frame.stroke.color = color;
            frame.show(ui, |ui| ui.heading(text));
        });
}

/// What the screen says of the state of the program, each for as long as
/// it lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mentions {
    /// The culling is frozen.
    pub(crate) culling_is_frozen: bool,
    /// The content differs from the server's.
    pub(crate) content_differs: bool,
    /// The temporal anti-aliasing is off.
    pub(crate) smoothing_is_off: bool,
}

/// Says on screen that the culling is frozen, that the content differs
/// from the server's and that the temporal anti-aliasing is off, each for
/// as long as it lasts.
pub(crate) fn show_mentions(ui: &egui::Ui, mentions: Mentions) {
    let Mentions {
        culling_is_frozen,
        content_differs,
        smoothing_is_off,
    } = mentions;
    if culling_is_frozen {
        show_mention(
            ui,
            FROZEN_MENTION,
            FROZEN_MENTION_MARGIN,
            FROZEN_MENTION_COLOR,
        );
    }
    if content_differs {
        show_mention(
            ui,
            CONTENT_MENTION,
            CONTENT_MENTION_MARGIN,
            CONTENT_MENTION_COLOR,
        );
    }
    if smoothing_is_off {
        show_mention(
            ui,
            SMOOTHING_MENTION,
            SMOOTHING_MENTION_MARGIN,
            SMOOTHING_MENTION_COLOR,
        );
    }
}

/// Draws what is shown over the scene.
pub(crate) fn show(ui: &egui::Ui, hud: &Hud) {
    let reach = hud.dot_radius * HIT_MARK_SPAN.1;
    egui::Area::new(egui::Id::new("aim"))
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            let (response, painter) =
                ui.allocate_painter(egui::Vec2::splat(2.0 * reach), egui::Sense::hover());
            let center = response.rect.center();
            painter.circle_filled(center, hud.dot_radius, DOT_COLOR);
            if hud.shows_hit {
                let stroke = egui::Stroke::new(HIT_MARK_WIDTH, HIT_MARK_COLOR);
                for (x, y) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                    let towards_corner = egui::Vec2::new(x, y) * hud.dot_radius;
                    painter.line_segment(
                        [
                            center + towards_corner * HIT_MARK_SPAN.0,
                            center + towards_corner * HIT_MARK_SPAN.1,
                        ],
                        stroke,
                    );
                }
            }
        });
    if let Some(weapon) = &hud.weapon {
        egui::Area::new(egui::Id::new("weapon"))
            .anchor(
                egui::Align2::CENTER_BOTTOM,
                egui::Vec2::new(0.0, -EDGE_MARGIN),
            )
            .interactable(false)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(weapon));
            });
    }
    if let Some(announcement) = &hud.announcement {
        egui::Area::new(egui::Id::new("announcement"))
            .anchor(egui::Align2::CENTER_TOP, egui::Vec2::new(0.0, EDGE_MARGIN))
            .interactable(false)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.heading(announcement));
            });
    }
}

#[cfg(test)]
mod tests {
    use coriolis_core::data::parse_record;
    use coriolis_core::math::Vec3;
    use coriolis_server::BUILT_IN_SHOOTING;
    use coriolis_sim::ShootingTuning;
    use coriolis_sim::character::{CharacterState, MovementIntent};
    use coriolis_sim::weapon::step_held_weapon;

    use super::*;

    #[test]
    fn the_weapon_line_names_the_fire_mode_the_zeroing_and_the_life() {
        let shooting: ShootingTuning = parse_record(BUILT_IN_SHOOTING).unwrap();
        let at_rest = WeaponState::new(&shooting.weapon);
        let holder = CharacterState::standing_at(Vec3::ZERO);
        let press = |weapon: &WeaponState, intent: MovementIntent| {
            step_held_weapon(weapon, &holder, &intent, &shooting.weapon, 1.0).state
        };
        let mut weapon = press(
            &at_rest,
            MovementIntent {
                cycle_fire_mode: true,
                ..MovementIntent::default()
            },
        );
        for _ in 0..2 {
            weapon = press(
                &weapon,
                MovementIntent {
                    zeroing_up: true,
                    ..MovementIntent::default()
                },
            );
        }
        assert_eq!(
            weapon_text(&weapon, &shooting.weapon, Some(64.6)),
            "Fire mode: burst of 3    Zeroed at 300 m    Life: 65"
        );
        assert_eq!(
            weapon_text(&at_rest, &shooting.weapon, None),
            "Fire mode: single shot    Zeroed at 100 m"
        );
    }

    #[test]
    fn an_announcement_names_the_user_the_players_and_the_targets() {
        let own = Some(CharacterId(2));
        let text = |killer, victim| {
            announcement_text(
                TestGroundNotice::Kill {
                    killer: CharacterId(killer),
                    victim: CharacterId(victim),
                },
                own,
            )
        };
        assert_eq!(text(2, 17), "you sent target 17 back to the start");
        assert_eq!(text(5, 2), "player 5 sent you back to the start");
    }
}
