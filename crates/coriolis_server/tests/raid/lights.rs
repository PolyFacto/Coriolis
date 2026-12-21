//! The switches of the lights: the server keeps them, tells every client,
//! and the rules of the sample scenes light the street lamps at night.

use std::collections::BTreeMap;

use coriolis_net::{MAX_SWITCHES_PER_EVENT, RaidEvent};
use coriolis_samples::STREET_LAMP_SWITCH;
use coriolis_server::BUILT_IN_SHOOTING;
use coriolis_sim::calendar::CalendarDate;
use coriolis_sim::clock::{ClockSetting, MAX_SPEED};
use coriolis_sim::{LightSwitch, MAX_SWITCH_INTENSITY};

use crate::common::{
    NORTH, Player, Raid, facing, shipped_settings, test_ground, test_ground_rules,
};

/// What the server told `player` of each switch, the latest last.
fn told_switches(player: &Player) -> BTreeMap<String, LightSwitch> {
    player
        .events
        .iter()
        .filter_map(|event| match event {
            RaidEvent::Switches(switches) => Some(switches),
            _ => None,
        })
        .flatten()
        .cloned()
        .collect()
}

/// How many switches the server told `player`, counting each time.
fn switches_told(player: &Player) -> usize {
    player
        .events
        .iter()
        .map(|event| match event {
            RaidEvent::Switches(switches) => switches.len(),
            _ => 0,
        })
        .sum()
}

const DIMMED: LightSwitch = LightSwitch {
    on: true,
    intensity: 0.5,
};

#[test]
fn a_client_is_told_every_switch_when_it_arrives() {
    let mut raid = Raid::new("switches_on_arrival");
    // More switches than one event carries.
    let count = MAX_SWITCHES_PER_EVENT + 5;
    for index in 0..count {
        raid.server
            .set_light_switch(&format!("lamp_{index:02}"), LightSwitch::OFF)
            .unwrap();
    }
    raid.server.set_light_switch("porch", DIMMED).unwrap();
    raid.server
        .set_light_switch("porch", LightSwitch::ON)
        .unwrap();
    let player = raid.join();
    let told = told_switches(&player);
    assert_eq!(told.len(), count + 1);
    assert_eq!(told.get("porch"), Some(&LightSwitch::ON));
    assert_eq!(told.get("lamp_00"), Some(&LightSwitch::OFF));
    assert_eq!(
        &told,
        &raid
            .server
            .light_switches()
            .iter()
            .map(|(name, switch)| (name.to_owned(), switch))
            .collect()
    );
    // Told once each: what was set before it arrived is not told again.
    assert_eq!(switches_told(&player), count + 1);
}

#[test]
fn a_switch_set_by_the_game_reaches_every_client_once() {
    let mut raid = Raid::new("switches_set");
    let mut first = raid.join();
    let mut second = raid.join();
    assert!(told_switches(&first).is_empty());
    raid.server.set_light_switch("hall", DIMMED).unwrap();
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))],
        0.5,
    );
    for player in [&first, &second] {
        assert_eq!(told_switches(player).get("hall"), Some(&DIMMED));
        assert_eq!(switches_told(player), 1);
    }
    // The same state again changes nothing and tells nobody.
    raid.server.set_light_switch("hall", DIMMED).unwrap();
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))],
        0.5,
    );
    assert_eq!(switches_told(&first), 1);
    raid.server
        .set_light_switch("hall", LightSwitch::OFF)
        .unwrap();
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))],
        0.5,
    );
    for player in [&first, &second] {
        assert_eq!(told_switches(player).get("hall"), Some(&LightSwitch::OFF));
        assert_eq!(switches_told(player), 2);
    }

    // A switch that cannot be is refused, set nowhere and told nobody.
    let field = |outcome: Result<(), _>| {
        outcome.map_err(|error: coriolis_core::data::InvalidValue| error.field)
    };
    assert_eq!(
        field(raid.server.set_light_switch("", LightSwitch::ON)),
        Err("switch")
    );
    assert_eq!(
        field(
            raid.server
                .set_light_switch(&"s".repeat(33), LightSwitch::ON)
        ),
        Err("switch")
    );
    let too_bright = LightSwitch {
        on: true,
        intensity: MAX_SWITCH_INTENSITY * 2.0,
    };
    assert_eq!(
        field(raid.server.set_light_switch("hall", too_bright)),
        Err("intensity")
    );
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))],
        0.5,
    );
    assert_eq!(switches_told(&first), 2);
    assert_eq!(raid.server.light_switches().len(), 1);
}

/// The clock set on midsummer's day at `hour`, an hour of the world each
/// real second.
fn midsummer(hour: f64) -> ClockSetting {
    ClockSetting {
        date: CalendarDate {
            year: 2026,
            month: 6,
            day: 21,
        },
        hour,
        speed: MAX_SPEED,
        frozen: false,
    }
}

/// What the street lamps are, on the server and as `player` was told.
fn street_lamps(raid: &Raid, player: &Player) -> (Option<LightSwitch>, Option<LightSwitch>) {
    (
        raid.server.light_switches().get(STREET_LAMP_SWITCH),
        told_switches(player).get(STREET_LAMP_SWITCH).copied(),
    )
}

#[test]
fn the_street_lamps_are_lit_at_sunset_and_put_out_at_sunrise() {
    let mut raid = Raid::with_rules(
        "street_lamps",
        shipped_settings(),
        test_ground(),
        test_ground_rules("street_lamps", Vec::new()),
        BUILT_IN_SHOOTING,
    );
    let mut player = raid.join();
    let off = Some(LightSwitch::OFF);
    let on = Some(LightSwitch::ON);

    // At 45 degrees north on midsummer's day the sun sets about 19:40 and
    // rises about 4:20, local solar time.
    raid.server.set_clock(&midsummer(18.5)).unwrap();
    raid.run(&mut [(&mut player, facing(NORTH))], 0.2);
    assert_eq!(street_lamps(&raid, &player), (off, off));
    let told = switches_told(&player);
    // Two hours of the world in two seconds: the sun goes down.
    raid.run(&mut [(&mut player, facing(NORTH))], 2.0);
    assert!(raid.server.world_time().hour > 20.0);
    assert_eq!(street_lamps(&raid, &player), (on, on));
    // Told once, when they went on.
    assert_eq!(switches_told(&player), told + 1);

    raid.server.set_clock(&midsummer(3.0)).unwrap();
    raid.run(&mut [(&mut player, facing(NORTH))], 0.2);
    assert_eq!(street_lamps(&raid, &player), (on, on));
    raid.run(&mut [(&mut player, facing(NORTH))], 2.0);
    assert!(raid.server.world_time().hour > 5.0);
    assert_eq!(street_lamps(&raid, &player), (off, off));
    assert_eq!(switches_told(&player), told + 2);

    // A client arriving at night is told they are lit.
    raid.server.set_clock(&midsummer(23.0)).unwrap();
    raid.run(&mut [(&mut player, facing(NORTH))], 0.2);
    let late = raid.join();
    assert_eq!(street_lamps(&raid, &late), (on, on));
}
