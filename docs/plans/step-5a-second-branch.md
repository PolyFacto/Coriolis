# Step 5a, second branch — The new renderer

Hand-off for the coding conversation that finishes step 5a. Written on 2026-12-18 at the end of the first branch. Read `CLAUDE.md`, `docs/roadmap.md`, `docs/domains/rendering.md`, `docs/plans/step-5a-rendering-foundations.md` and this file, then ask the owner for an explicit go-ahead before writing code.

The plan of step 5a stays the reference for what is settled. This file only says where the first branch stopped and what it learnt.

## What exists

- The district: `coriolis_samples::District` (blocks by kind, placed objects, buildings, start points) and `ObjectModel` (ten models, `mesh()`, `size()`). 13,913 boxes and wedges, 5,072 objects, 13.7 million triangles when every object is drawn.
- The scene is chosen by the server (`scene` in `data/server.ron`), named to the client in protocol version 5 and loaded by the client once known (`Session::load_scene_once_named` in `app.rs`, `scene::load` in `scene.rs`). `--scene` chooses it for the internal server.
- Flights: `flight.rs` (file, recorder on F5 on foot or from the free camera, replay), `report.rs` (figures and text), `--replay`. The supplied flight is `data/flights/district.ron`.
- The step 1 renderer gained `Pacing`, `DeviceInfo`, `FrameFigures` (returned by `draw`) and `memory_in_use`. The new renderer keeps these four, however it is organised inside.
- The reference: `docs/reports/step-5a-district-phase-1-renderer.txt`.

## What remains, in order

Points 3 to 6 of the build order of the plan:

3. `coriolis_geometry`: clustering with `meshopt` 0.7 (approved, not yet in `Cargo.toml`), tests, benchmark added to the list CI compares. Check with `cargo tree -p coriolis_server` that the server does not compile it.
4. The new renderer: mesh shaders required and the error for a card without them, the scene in video memory, task and mesh shaders, culling out of view and facing away with the same rules proven on the CPU; the test ground, the district, characters, tracers and marks moved onto it; `DrawItem`, `upload_mesh` and the per-draw constants removed.
5. The figures panel and the view modes (normal, clusters, objects); the same figures in the report.
6. The second report committed beside the reference, and compared in the end report.

## What the report must change

- `report.rs` writes a fixed line, "Renderer: one draw call per object, nothing culled (phase 1)", and "Clusters drawn: none". Both become real: the renderer describes itself and `FrameFigures` gains the clusters and the culled counts the panel shows.
- Triangles drawn are counted on the CPU today, as everything submitted. With the new renderer they are what the mesh shaders emitted, read back from the GPU.
- The replay draws the scene without the overlay. Keep that, and read the GPU's counters during a replay as the plan says.

## What the first branch measured

On the owner's PC (GeForce RTX 4070 Ti, driver 616.92, 1920 by 1080, not waiting for the display), three replays in a row of the supplied flight, which the owner recorded (6,168 views, on foot then flying): mean 0.81 to 0.89 ms per frame, worst 2.2 to 2.3 ms, 5,078 draw calls and 13.67 million triangles every frame, 24 MiB held by the allocator.

The district is therefore light for this card with the step 1 renderer already. Draw calls and triangles drawn will show the change; frame time may not move much, or may even rise by the cost of culling. Say so to the owner with the second report rather than tuning for the figure. Whether to make the district denser so that the gap shows is the owner's decision; it is a matter of constants in `district/mod.rs` and `district/building.rs`.

A frame time is measured on the CPU, from the start of one frame to the start of the next, with two frames in flight. If the new renderer changes the number of frames in flight, the two reports no longer measure the same thing: keep it at two or say so in the report.

## The three views to compare by eye

Captured from the step 1 renderer at 1920 by 1080 and handed to the owner outside the repository, under `reports/step-5a-old-renderer/` of their working copy (git ignores `reports/`): `district_avenue.png`, `district_overview.png`, `district_street.png`. Position in metres, yaw and pitch in radians, vertical field of view 60 degrees:

| View | X | Y | Z | Yaw | Pitch |
| --- | --- | --- | --- | --- | --- |
| Avenue | 0 | -142 | 1.7 | 0 | 0 |
| Overview | 55 | -20 | 45 | 1.222 | -0.6555 |
| Street | 45 | 0 | 2 | 1.5708 | 0 |

To draw one again: a flight file whose views are all the same line, replayed with `--replay`, and a capture of the window while it runs. Capture the content of the client's own window, not the screen: a copy of the screen takes whatever else the owner has open. Compare the new captures with the old ones before asking for the owner's check; the picture must not have changed.

## Not done, to keep in mind

- Do not replace `data/flights/district.ron`: the reference report was produced with it.
- A server and two clients on the district were tested headless, not with two windows.
- The debug panel does not yet show the figures of the plan; it shows the scene and the state of a recording.
