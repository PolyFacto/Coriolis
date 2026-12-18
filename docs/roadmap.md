# Roadmap

Build order and status. A step starts only after its plan has been validated with the owner, and ends with something the owner can check.

## Phase 1 — Playable backbone

Goal: two clients connected to a dedicated server, in a grey room, moving and shooting each other with server-validated ballistics.

- **Step 0 — Repository setup.** Workspace, conventions, documentation, CI on Windows and Linux. Owner check: CI is green. Status: done.
- **Step 1 — Window and grey room.** Window, fixed-step loop, minimal Vulkan renderer, a code-generated grey room, free camera, frame time display. Owner check: fly around the test ground. Plan: `docs/plans/step-1-window-and-grey-room.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 2 — Local first-person movement.** Collisions, character controller (walk, sprint, crouch, prone, jump, basic vaulting up to 2 m), tuning values in a hot-reloadable data file. Owner check: walk the room and tune speeds without recompiling. Plan: `docs/plans/step-2-local-movement.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 3a — Server and connection.** ECS, UDP protocol, authoritative fixed-rate server, players blocking each other, the client's internal server for playing alone. Owner check: a server and two clients on one PC, each player sees the other move. Plan: `docs/plans/step-3a-server-and-connection.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 3b — Holding a bad connection.** Bad-connection simulator, prediction of the local character, smoothing of the other players. Owner check: two clients see each other move with 150 ms simulated latency, and the local character answers as it does alone. Plan: `docs/plans/step-3b-holding-a-bad-connection.md`. Status: done, checked by the owner on 2026-12-17.
- **Step 4a — Shooting.** Server-simulated projectiles with drop, drag and travel time, a test weapon with three fire modes and a zeroing distance set in game, hit zones, hit events and simple damage, tracers; the firing lane at 300 m with moving targets. Owner check: alone and with two clients on a perfect connection, ballistics, zones and fire modes behave as set in the data file. Plan: `docs/plans/step-4a-shooting.md`. Status: built on 2026-12-18; asked on 2026-12-18 whether anything was to change after playing it, the owner answered that it was fine and to go on with step 4b.
- **Step 4b — Fair hits despite latency.** Lag compensation with a ceiling, the shooter's tracer and impacts shown at once, figures and drawings that show whether client and server agree. Owner check: with 150 ms simulated latency, shots aimed at a sprinting target count, and two clients shoot each other fairly. Plan: `docs/plans/step-4b-fair-hits.md`. Status: built on 2026-12-18, waiting for the owner's check. `max_rewind` ships at 0.2 s by the owner's decision of 2026-12-18, to be adjusted after playing; at that value shots at 150 ms have to be led until the display delay and the reserve of intents are tightened.

## Later, in rough order

Each gets its own questions and plan, and its own sample scene.

- Asset import from Blender (glTF, FBX, textures) and the asset database.
- Surface types, bullet penetration and ricochets.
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
