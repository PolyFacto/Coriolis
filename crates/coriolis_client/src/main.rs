//! The Coriolis game client.

use coriolis_core::{ENGINE_BUILD, ProgramRole};

fn main() {
    println!("{}", ENGINE_BUILD.startup_banner(ProgramRole::Client));
}
