//! The world's clock: the server keeps it, tells every client, and moves it
//! when the game or, in development, a player asks.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use coriolis_core::data::parse_record;
use coriolis_net::RaidEvent;
use coriolis_server::{BUILT_IN_SETTINGS, ServerSettings};
use coriolis_sim::calendar::CalendarDate;
use coriolis_sim::clock::{ClockSetting, WorldClock, WorldTime};

use crate::common::{NORTH, Player, Raid, STEP, data_file, facing, shipped_settings, test_ground};

/// Longest wait for a saved file to be noticed.
const PATIENCE: Duration = Duration::from_secs(15);

/// Pause between two steps while waiting for a file to be noticed.
const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Time left for a saved file that should change nothing to be noticed.
const SETTLING: Duration = Duration::from_millis(600);

/// The latest clock the server told `player`.
fn told_clock(player: &Player) -> Option<WorldClock> {
    player.events.iter().rev().find_map(|event| match event {
        RaidEvent::Clock(clock) => Some(*clock),
        _ => None,
    })
}

/// How many times the server told `player` the clock.
fn clocks_told(player: &Player) -> usize {
    player
        .events
        .iter()
        .filter(|event| matches!(event, RaidEvent::Clock(_)))
        .count()
}

/// The moment `player` works out for the latest step it heard of.
fn client_time(player: &Player) -> WorldTime {
    let step = player.snapshot.as_ref().unwrap().step;
    told_clock(player)
        .unwrap()
        .time_at(step, STEP.as_secs_f64())
}

fn assert_same_moment(a: WorldTime, b: WorldTime) {
    assert_eq!(a.date, b.date, "{a:?} {b:?}");
    assert!((a.hour - b.hour).abs() < 1e-9, "{a:?} {b:?}");
}

fn setting(hour: f64) -> ClockSetting {
    ClockSetting {
        date: CalendarDate {
            year: 2026,
            month: 6,
            day: 21,
        },
        hour,
        speed: 12.0,
        frozen: false,
    }
}

#[test]
fn a_client_is_told_the_clock_when_it_arrives_and_agrees_with_the_server_at_every_step() {
    let mut raid = Raid::new("clock_on_arrival");
    let shipped = shipped_settings().clock;
    let mut player = raid.join();
    assert_eq!(clocks_told(&player), 1);
    assert_same_moment(client_time(&player), raid.server.world_time());
    // The clock runs on at its speed without another word to the client.
    raid.run(&mut [(&mut player, facing(NORTH))], 3.0);
    assert_eq!(clocks_told(&player), 1);
    let now = raid.server.world_time();
    assert_same_moment(client_time(&player), now);
    let expected = shipped.time().advanced(
        f64::from(player.snapshot.as_ref().unwrap().step)
            * STEP.as_secs_f64()
            * f64::from(shipped.speed)
            / 3600.0,
    );
    assert_same_moment(now, expected);
    // A client arriving later works out the same moment.
    let mut late = raid.join();
    raid.step(&mut [(&mut player, facing(NORTH)), (&mut late, facing(NORTH))]);
    assert_same_moment(client_time(&late), raid.server.world_time());
    assert_same_moment(client_time(&player), raid.server.world_time());
}

#[test]
fn the_game_sets_the_clock_and_every_client_is_told() {
    let mut raid = Raid::new("clock_set");
    let mut first = raid.join();
    let mut second = raid.join();
    raid.server.set_clock(&setting(5.5)).unwrap();
    assert_same_moment(raid.server.world_time(), setting(5.5).time());
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))],
        0.5,
    );
    for player in [&first, &second] {
        assert_eq!(clocks_told(player), 2);
        assert_same_moment(client_time(player), raid.server.world_time());
    }
    assert!(raid.server.world_time().hour > 5.5);

    // A setting out of range changes nothing and tells nobody.
    let wrong = ClockSetting {
        hour: 25.0,
        ..setting(5.5)
    };
    assert_eq!(
        raid.server.set_clock(&wrong).map_err(|error| error.field),
        Err("clock.hour")
    );
    raid.run(
        &mut [(&mut first, facing(NORTH)), (&mut second, facing(NORTH))],
        0.5,
    );
    assert_eq!(clocks_told(&first), 2);
    assert!(raid.server.world_time().hour < 6.0);

    // A frozen clock stands still.
    raid.server
        .set_clock(&ClockSetting {
            frozen: true,
            ..setting(20.0)
        })
        .unwrap();
    raid.run(&mut [(&mut first, facing(NORTH))], 1.0);
    assert_same_moment(raid.server.world_time(), setting(20.0).time());
    assert_same_moment(client_time(&first), setting(20.0).time());
}

#[test]
fn a_development_request_moves_the_hour_forwards_and_backwards() {
    let mut raid = Raid::new("clock_scrolled");
    let mut player = raid.join();
    raid.server
        .set_clock(&ClockSetting {
            frozen: true,
            ..setting(23.0)
        })
        .unwrap();
    player.clock_scroll = player.clock_scroll.wrapping_add(90);
    raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
    let forwards = raid.server.world_time();
    assert_eq!(forwards.date.day, 22);
    assert!((forwards.hour - 0.5).abs() < 1e-9, "{forwards:?}");
    assert_same_moment(client_time(&player), forwards);
    // The request is made once, however many packets repeat it.
    assert_eq!(clocks_told(&player), 3);

    // Backwards across the wrap of the count.
    player.clock_scroll = player.clock_scroll.wrapping_sub(150);
    raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
    let backwards = raid.server.world_time();
    assert_eq!(backwards.date.day, 21);
    assert!((backwards.hour - 22.0).abs() < 1e-9, "{backwards:?}");
    assert_same_moment(client_time(&player), backwards);
}

#[test]
fn a_server_can_refuse_to_have_its_clock_moved() {
    let settings = ServerSettings {
        allow_development_requests: false,
        ..shipped_settings()
    };
    let mut raid = Raid::with("clock_not_scrolled", settings, test_ground());
    let mut player = raid.join();
    raid.server
        .set_clock(&ClockSetting {
            frozen: true,
            ..setting(12.0)
        })
        .unwrap();
    player.clock_scroll = player.clock_scroll.wrapping_add(120);
    raid.run(&mut [(&mut player, facing(NORTH))], 0.5);
    assert_same_moment(raid.server.world_time(), setting(12.0).time());
    assert_eq!(clocks_told(&player), 2);
}

/// Steps the raid in real time until `done` holds; panics when it takes
/// too long.
fn step_until(raid: &mut Raid, player: &mut Player, done: impl Fn(&Raid) -> bool) {
    let start = Instant::now();
    while !done(raid) {
        assert!(start.elapsed() < PATIENCE, "the file was not applied");
        thread::sleep(POLL_INTERVAL);
        raid.step(&mut [(&mut *player, facing(NORTH))]);
    }
}

/// Steps the raid in real time for a while.
fn step_for(raid: &mut Raid, player: &mut Player, duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        thread::sleep(POLL_INTERVAL);
        raid.step(&mut [(&mut *player, facing(NORTH))]);
    }
}

#[test]
fn saving_the_clock_block_sets_the_clock_and_saving_anything_else_leaves_it_running() {
    let path = data_file("clock_file", "server", BUILT_IN_SETTINGS);
    let mut raid = Raid::with_clock_file("clock_file", &path);
    let mut player = raid.join();
    let shipped: ServerSettings = parse_record(BUILT_IN_SETTINGS).unwrap();
    let hour = format!("hour: {:?},", shipped.clock.hour);
    let dawn = BUILT_IN_SETTINGS.replace(&hour, "hour: 6.0,");
    assert_ne!(dawn, BUILT_IN_SETTINGS);
    fs::write(&path, &dawn).unwrap();
    step_until(&mut raid, &mut player, |raid| {
        (raid.server.world_time().hour - 6.0).abs() < 0.01
    });
    raid.run(&mut [(&mut player, facing(NORTH))], 0.2);
    assert_same_moment(client_time(&player), raid.server.world_time());
    let told = clocks_told(&player);

    // Another setting saved: the clock runs on from where it was.
    raid.run(&mut [(&mut player, facing(NORTH))], 3.0);
    let before = raid.server.world_time().hour;
    fs::write(
        &path,
        dawn.replace("summary_interval: 10.0", "summary_interval: 9.0"),
    )
    .unwrap();
    step_for(&mut raid, &mut player, SETTLING);
    assert!(raid.server.world_time().hour >= before);
    assert_eq!(clocks_told(&player), told);

    // A clock out of range is not applied.
    fs::write(&path, dawn.replace("hour: 6.0,", "hour: 30.0,")).unwrap();
    step_for(&mut raid, &mut player, SETTLING);
    assert!(raid.server.world_time().hour >= before);
    assert_eq!(clocks_told(&player), told);
}
