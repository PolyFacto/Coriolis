# Roadmap

Build order and status. A step starts only after its plan has been validated with the owner, and ends with something the owner can check.

## Phase 1 — Playable backbone

Goal: two clients connected to a dedicated server, in a grey room, moving and shooting each other with server-validated ballistics.

- **Step 0 — Repository setup.** Workspace, conventions, documentation, CI on Windows and Linux. Owner check: CI is green. Status: done.
- **Step 1 — Window and grey room.** Window, fixed-step loop, minimal Vulkan renderer, a code-generated grey room, free camera, frame time display. Owner check: fly around the test ground. Plan: `docs/plans/step-1-window-and-grey-room.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 2 — Local first-person movement.** Collisions, character controller (walk, sprint, crouch, prone, jump, basic vaulting up to 2 m), tuning values in a hot-reloadable data file. Owner check: walk the room and tune speeds without recompiling. Plan: `docs/plans/step-2-local-movement.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 3a — Server and connection.** ECS, UDP protocol, authoritative fixed-rate server, players blocking each other, the client's internal server for playing alone. Owner check: a server and two clients on one PC, each player sees the other move. Plan: `docs/plans/step-3a-server-and-connection.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 3b — Holding a bad connection.** Bad-connection simulator, prediction of the local character, smoothing of the other players. Owner check: two clients see each other move with 150 ms simulated latency, and the local character answers as it does alone. Plan: `docs/plans/step-3b-holding-a-bad-connection.md`. Status: not started; plan validated with the owner on 2026-12-17.
- **Step 4 — Shooting and projectiles.** Server-simulated projectiles with drop and travel time, lag compensation, simple damage, tracers; "firing range" sample scene. Owner check: two clients shoot each other and hits are fair. Status: not started.

## Later, in rough order

Each gets its own questions and plan, and its own sample scene.

- Asset import from Blender (glTF, FBX, textures) and the asset database.
- Editor, first version: object placement, then materials, then lighting.
- Standard material, dynamic lighting, weather.
- Animation system, first-person arms and the full body.
- 3D audio with propagation; voice chat.
- Destruction, glass, doors.
- NPC navigation and behaviour.
- Vegetation, terrain tools, particles.
- Game UI system, text and localisation.
- Replays, load-test bots, profiling tools.
- Network security, packaging, Steam integration.
