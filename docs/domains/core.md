# Core

Conventions and foundations every other domain builds on.

## Requirements

- Maps about the size of the largest maps in comparable extraction shooters, with engagements at any distance the map allows.
- Code is maintained by AI engineers and not reviewed line by line: behaviour must be verifiable by headless tests and benchmarks.
- Designers change values without recompiling.

## Decisions

- Units are metres. Z is up, right-handed, matching Blender. The editor grid is 1 m with subdivisions.
- Maps are centred on the origin and at most 8 km by 8 km. Positions are single-precision; rendering is camera-relative so the held weapon stays stable.
- The simulation runs at a fixed 60 steps per second. The rate is a parameter; 30, 60 and 120 are compared by benchmark before it is frozen. Rendering interpolates between steps at any frame rate.
- The ECS is in-house and deliberately small: systems run in a fixed, explicit order, and character state can be recorded and replayed for client prediction and lag compensation. Replay covers character state, not the whole physics world. Storage sits behind an interface so it can change; benchmarks exist from the start.
- The server is authoritative and sends snapshots; bit-exact determinism between machines is not required.
- Tuning data lives in typed RON files that can reference each other, hot-reload, and are edited through forms in the editor. The engine provides the mechanism; a game defines its own record types.
- A single surface-type system (plasterboard, wood, concrete, glass, grass, ...) drives bullet penetration, footstep sounds, impact effects, decals, acoustic occlusion and thermal signature. It is assigned once per material.
- Approved dependencies: `ash`, `winit`, `egui`, `rapier3d`, Steam Audio bindings, Opus bindings, Steamworks bindings, `glam`, `serde`, `ron`, `tracing`, `notify`, `criterion`, `cosmic-text`, `ash-window`, `raw-window-handle`, `gpu-allocator`, `bytemuck`, `thiserror`, `egui-winit`, `egui-ash-renderer`. Anything else needs the owner's agreement.

## Open questions

- ECS storage layout and the exact replay mechanism.
- Job system and multithreading model.
- Debug tooling: console, debug drawing, free camera.
- Profiling: Tracy integration (dependency not yet approved), on-screen statistics, automated captures.

## Status

Workspace skeleton only. `coriolis_core` holds build identification; nothing else exists yet.
