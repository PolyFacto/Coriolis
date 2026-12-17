# Roadmap

Build order and status. A step starts only after its plan has been validated with the owner, and ends with something the owner can check.

## Phase 1 — Playable backbone

Goal: two clients connected to a dedicated server, in a grey room, moving and shooting each other with server-validated ballistics.

- **Step 0 — Repository setup.** Workspace, conventions, documentation, CI on Windows and Linux. Owner check: CI is green. Status: done.
- **Step 1 — Window and grey room.** Window, fixed-step loop, minimal Vulkan renderer, a code-generated grey room, free camera, frame time display. Owner check: fly around the test ground. Plan: `docs/plans/step-1-window-and-grey-room.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 2 — Local first-person movement.** Collisions, character controller (walk, sprint, crouch, prone, jump, basic vaulting up to 2 m), tuning values in a hot-reloadable data file. Owner check: walk the room and tune speeds without recompiling. Plan: `docs/plans/step-2-local-movement.md`. Status: built on 2026-12-17, waiting for the owner's check.
- **Step 3 — Dedicated server and networking.** UDP protocol, authoritative fixed-rate server, prediction, interpolation, bad-connection simulator. Owner check: two clients see each other move with 150 ms simulated latency. Status: not started.
- **Step 4 — Shooting and projectiles.** Server-simulated projectiles with drop and travel time, lag compensation, simple damage, tracers; "firing range" sample scene. Owner check: two clients shoot each other and hits are fair. Status: not started.

## Later, in rough order

Each gets its own questions and plan, and its own sample scene.

- Asset import from Blender (glTF, FBX, textures) and the asset database.
- Editor, first version: object placement, then materials, then lighting.
- Standard material, dynamic lighting, weather.
- Animation system and full-body first person.
- 3D audio with propagation; voice chat.
- Destruction, glass, doors.
- NPC navigation and behaviour.
- Vegetation, terrain tools, particles.
- Game UI system, text and localisation.
- Replays, load-test bots, profiling tools.
- Network security, packaging, Steam integration.
