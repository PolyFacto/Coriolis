# Core

Conventions and foundations every other domain builds on.

## Requirements

- Maps about the size of the largest maps in comparable extraction shooters, with engagements at any distance the map allows.
- Code is maintained by AI engineers and not reviewed line by line: behaviour must be verifiable by headless tests and benchmarks.
- Designers change values without recompiling.

## Decisions

- Units are metres. Z is up, right-handed, matching Blender. The editor grid is 1 m with subdivisions.
- Angles are radians. A view direction is a yaw and a pitch: at zero yaw the viewer looks along +Y with +X on the right; yaw is positive to the left, pitch positive upwards and limited to 89 degrees. These conventions live in `coriolis_core::math`, which re-exports `glam`; other crates take their math types from there.
- Maps are centred on the origin and at most 8 km by 8 km. Positions are single-precision; rendering is camera-relative so the held weapon stays stable.
- The simulation runs at a fixed 60 steps per second. The rate is a parameter; 30, 60 and 120 are compared by benchmark before it is frozen. Rendering interpolates between steps at any frame rate. After a stall, at most 8 steps are replayed in one frame and the rest of the lost time is dropped.
- The ECS is in-house and deliberately small: systems run in a fixed, explicit order, and character state can be recorded and replayed for client prediction and lag compensation. Replay covers character state, not the whole physics world. Storage sits behind an interface so it can change; benchmarks exist from the start.
- The server is authoritative and sends snapshots; bit-exact determinism between machines is not required.
- Tuning data lives in typed RON files that can reference each other, hot-reload, and are edited through forms in the editor. The engine provides the mechanism; a game defines its own record types.
- Until the editor exists, a tuning file is edited as text. Saving it applies the values in under a second, between two simulation steps. A syntax error or an out-of-range value keeps the previous values and is shown in the debug panel; a bad file never crashes a program.
- The mechanism is `coriolis_core::data`: a record type says how its values are checked, `WatchedRecord` keeps one in step with its file and reports when it was last applied and what is wrong with it. Errors name the line. Files live in `data/` and are read relative to the directory a program is started in; the client embeds a copy of each file as it was when built and uses it while the file itself cannot be.
- Simulation tuning, client settings and server settings are separate files: `data/movement.ron` (record type in `coriolis_sim`, read by the server, which sends the values to its clients), `data/client.ron` (record type in the client) and `data/server.ron` (record type in `coriolis_server`, read once at start).
- Scenery is described by `coriolis_core::solid`: boxes and wedges, a wedge being a box cut along its diagonal to make a ramp. Meshes and collision volumes are both built from them.
- Benchmarks use `criterion` and live next to the code they measure: one character step (`coriolis_sim`), the ECS (`coriolis_core`) and one step of a server with 16 players (`coriolis_server`). On pull requests CI compares them with the base branch, measured in the same job, and fails on a slowdown beyond a 15 % noise threshold.
- The ECS is `coriolis_core::ecs`, built in step 3a: entities with a generation so a stale handle is noticed, one dense storage per component type behind the `ComponentStorage` interface, and a `Schedule` that runs plain functions in the order they were added. The server keeps its characters in it. Recording and replaying character state comes with prediction in step 3b.
- `coriolis_core::bytes` writes and reads the binary values of network packets. Reading never trusts its input: a short packet, a number that is not finite or an unknown code is an error, never a panic.
- A single surface-type system (plasterboard, wood, concrete, glass, grass, ...) drives bullet penetration, footstep sounds, impact effects, decals, acoustic occlusion and thermal signature. It is assigned once per material.
- Approved dependencies: `ash`, `winit`, `egui`, `rapier3d`, Steam Audio bindings, Opus bindings, Steamworks bindings, `glam`, `serde`, `ron`, `tracing`, `notify`, `criterion`, `cosmic-text`, `ash-window`, `raw-window-handle`, `gpu-allocator`, `bytemuck`, `thiserror`, `egui-winit`, `egui-ash-renderer`, `tracing-subscriber`, `getrandom`. Anything else needs the owner's agreement.
- Versions follow the least up-to-date link of a chain: `egui` and `egui-winit` stay on 0.36 for as long as `egui-ash-renderer` supports nothing newer, and `ash` stays on 0.38.
- `notify` is licensed CC0-1.0; it is accepted through an exception in `deny.toml` limited to that package.
- Logs go through `tracing` and are printed to the console by `tracing-subscriber`, set up in `coriolis_core::logging`: debug level and above in development builds, info and above in release builds.
- Sample scenes are generated by code in `coriolis_samples`, which depends only on `coriolis_core`, so the client can draw them and the server can later collide against them.

## Open questions

- The exact replay mechanism of character state; whether the dense ECS storage is enough once there are many kinds of entities.
- Job system and multithreading model.
- Debug tooling: console. The free camera and the on-screen statistics panel exist in the client since step 1, debug lines since step 2.
- Data files referencing each other, and where data files are found once the client is distributed rather than run from the repository.
- Profiling: Tracy integration (dependency not yet approved), automated captures.

## Status

Step 3a built. `coriolis_core` holds build identification, logging, math conventions, in-memory meshes and images, scenery solids, data files with validation and hot reload, the ECS and the reading and writing of packet bytes. `coriolis_sim` holds the fixed-step clock, the collision query interface and the character controller. Benchmarks: one character step, the ECS, one server step. Surface types do not exist yet.
