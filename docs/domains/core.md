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
- Since step 4a there are two more: `data/shooting.ron` (munition, weapon, hit zones; record type in `coriolis_sim`, read by the server and sent to clients like movement values) and `data/test_ground.ron` (the rules of the test ground; record type in `coriolis_server`). `data/client.ron` gained a `shooting` block for what the client draws: tracer length, size and lifetime of impact marks, the dot, how long the hit mark and a notice stay. Step 4b added `character_impacts` (impacts of one's own rounds on characters shown at once or once confirmed) and `server_view_time` (how long the F4 drawings of what the server judged stay) to that block, and `max_rewind`, `max_display_delay` and `rewind_tolerance` to `data/server.ron`.
- `coriolis_core::random` is a small seeded generator, moved there from the bad-connection simulator so that the server draws spread with it. It is reproducible and not suited to anything secret.
- Scenery is described by `coriolis_core::solid`: boxes and wedges, a wedge being a box cut along its diagonal to make a ramp. Meshes and collision volumes are both built from them.
- Benchmarks use `criterion` and live next to the code they measure: one character step and one prediction replay of 20 steps among 15 players (`coriolis_sim`), the ECS (`coriolis_core`) one step of a server with 16 players, walking and firing on automatic (`coriolis_server`), and one step of a thousand projectiles among sixteen characters and finding sixteen characters in the past for one projectile step (`coriolis_sim`). On pull requests CI compares them with the base branch, measured in the same job, and fails on a slowdown beyond a 15 % noise threshold.
- The ECS is `coriolis_core::ecs`, built in step 3a: entities with a generation so a stale handle is noticed, one dense storage per component type behind the `ComponentStorage` interface, and a `Schedule` that runs plain functions in the order they were added. The server keeps its characters in it. Recording and replaying character state is `coriolis_sim::prediction`, built in step 3b: a `PredictionHistory` keeps the numbered intents the server has not acknowledged, each with the state predicted after it, compares the server's state with the prediction for the same intent and replays the rest from the server's state when they differ. It is given the function that runs one step, so it knows nothing of collisions or tuning. Since step 4b it predicts any state that implements `Predictable` (the client predicts its character and its weapon together). Lag compensation has its own record of past states on the server, `coriolis_sim::rewind`: a `StateHistory` per character and `BlendedBody::between`, the one function that says where a character is between two steps, used by the server to go back in time and by the client to draw the other characters.
- Numbers that wrap around (intent numbers, step numbers) are compared with `coriolis_core::counter::is_later`, shared by the server and the client.
- `coriolis_core::bytes` writes and reads the binary values of network packets. Reading never trusts its input: a short packet, a number that is not finite or an unknown code is an error, never a panic.
- A single surface-type system (plasterboard, wood, concrete, glass, grass, ...) drives bullet penetration, footstep sounds, impact effects, decals, acoustic occlusion and thermal signature. It is assigned once per material. The list of surface types is open and lives in a data file: adding one never needs a code change.
- Approved dependencies: `ash`, `winit`, `egui`, `rapier3d`, Steam Audio bindings, Opus bindings, Steamworks bindings, `glam`, `serde`, `ron`, `tracing`, `notify`, `criterion`, `cosmic-text`, `ash-window`, `raw-window-handle`, `gpu-allocator`, `bytemuck`, `thiserror`, `egui-winit`, `egui-ash-renderer`, `tracing-subscriber`, `getrandom`, `meshopt`. Anything else needs the owner's agreement.
- `meshopt` wraps the C++ library meshoptimizer, so building the client needs a C++ compiler. It is approved for cutting meshes into clusters (step 5a) and decimating them (step 7), and must stay out of what the server compiles.
- Versions follow the least up-to-date link of a chain: `egui` and `egui-winit` stay on 0.36 for as long as `egui-ash-renderer` supports nothing newer, and `ash` stays on 0.38.
- `notify` is licensed CC0-1.0; it is accepted through an exception in `deny.toml` limited to that package.
- Logs go through `tracing` and are printed to the console by `tracing-subscriber`, set up in `coriolis_core::logging`: debug level and above in development builds, info and above in release builds.
- Sample scenes are generated by code in `coriolis_samples`, which depends only on `coriolis_core`, so the client can draw them and the server can later collide against them.

## Open questions

- Whether the dense ECS storage is enough once there are many kinds of entities.
- A character that stands still does not rest at exactly the same height from one step to the next (a fraction of a micrometre). Prediction copes with it; it may deserve a fix in the controller.
- Job system and multithreading model.
- Debug tooling: console. The free camera and the on-screen statistics panel exist in the client since step 1, debug lines since step 2.
- Data files referencing each other, and where data files are found once the client is distributed rather than run from the repository.
- Profiling: Tracy integration (dependency not yet approved), automated captures.

## Status

Step 4a built on 2026-12-18: `coriolis_core` gained the seeded generator; `coriolis_sim` the projectile function, hit zones, the weapon and zeroing. Step 3b built. `coriolis_core` holds build identification, logging, math conventions, in-memory meshes and images, scenery solids, data files with validation and hot reload, the ECS and the reading and writing of packet bytes. `coriolis_sim` holds the fixed-step clock, the collision query interface, the character controller and the prediction history. Benchmarks: one character step, one prediction replay, the ECS, one server step. Surface types do not exist yet.
