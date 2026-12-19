//! Running a server on the real clock.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use crate::server::Server;

/// Number of steps the server may fall behind before it gives up catching
/// up. A stall longer than that slows the simulation down instead of making
/// it run flat out afterwards.
const MAX_BACKLOG_STEPS: u32 = 8;

/// Steps `server` at its fixed rate until `is_stopped` is set, calling
/// `between_steps` once each step has run: what it does to the server
/// falls between two steps.
///
/// Between two steps the thread sleeps until the next one is due. How late
/// the operating system wakes it up is measured and ends up in the server's
/// summary line.
pub fn run(
    server: &mut Server,
    is_stopped: &AtomicBool,
    mut between_steps: impl FnMut(&mut Server),
) {
    let step = server.step_duration();
    let mut due = Instant::now();
    while !is_stopped.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now < due {
            thread::sleep(due.saturating_duration_since(now));
            continue;
        }
        let lateness = now.saturating_duration_since(due);
        server.note_lateness(lateness);
        server.step(now);
        between_steps(server);
        due += step;
        if lateness > step * MAX_BACKLOG_STEPS {
            due = Instant::now();
        }
    }
}
