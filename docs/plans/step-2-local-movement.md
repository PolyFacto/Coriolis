# Step 2 — Local first-person movement

Hand-off for the coding conversation that builds step 2. Prepared with the owner on 2026-12-17. Read `CLAUDE.md`, `docs/roadmap.md` and this file, then ask the owner for an explicit go-ahead before writing code.

## Deliverable

- The client starts on a first-person character standing in the test ground, with collisions.
- Walk, sprint, crouch, prone, jump and vaulting up to 2 m.
- Every movement value lives in a data file that is reloaded when it is saved, without restarting the client.
- A key switches to the step 1 free camera and back; another returns the character to its start.

## Settled with the owner on 2026-12-17

Every number below is a starting value that goes in the tuning file, not in code.

### Feel

- Movement has inertia: the character takes a short time to reach its speed and to stop.
- Almost no change of direction while airborne.
- Sprint works forwards only.
- Speeds: walk 4 m/s, sprint 6.5 m/s, crouched 2 m/s, prone 0.8 m/s.
- The same speed on stairs and slopes as on flat ground.

### Stances and keys

Keys are read by position, named here by their QWERTY letter.

| Action | Key | Behaviour |
|---|---|---|
| Move | W, A, S, D | Held |
| Sprint | Left Shift | Held |
| Jump and vault | Space | Pressed |
| Crouch | C | Toggle |
| Prone | X | Toggle |
| Character / free camera | F1 | Toggle |
| Return to start | F2 | Pressed |

- Sprinting from crouched stands the character up. Jumping from prone goes to crouched, then standing.
- Transitions take time: about 0.3 s between standing and crouched, about 1 s to go prone or to get up from prone.
- The character does not rise when there is no room above it; it stays crouched or prone.
- Eye height: 1.7 m standing, about 1.15 m crouched, about 0.35 m prone.
- Prone is a low, compact volume for now, not a 1.8 m lying body. The lying body comes with the real body and animation.
- The free camera keeps its step 1 keys, including Left Control to go down.

### Jump and vaulting

- A jump rises about 0.5 m: enough for the 0.5 m crate, not for the 1 m crate. No jump while airborne or while vaulting.
- Vaulting is deliberate and uses the jump key: facing an obstacle and moving towards it, Space vaults instead of jumping. Nothing is automatic; running into an obstacle never climbs it.
- Obstacles up to about 1.2 m: quick pass, about 0.6 s. From about 1.2 m to 2 m: slower climb, about 1.2 s.
- Above 2 m, or when there is no room to stand on top, nothing happens and Space is a normal jump.
- A vault follows an imposed path. It cannot be cancelled or steered; the view can still turn.
- The character always ends on top of the obstacle. Clearing a thin wall in one move is an open question for later.
- No animation: the camera glides over the obstacle.

### Steps and slopes

- Steps up to about 0.35 m are climbed without jumping. The staircase steps are 0.2 m.
- The view rises smoothly on stairs instead of jumping at each step.
- Going down stairs or a slope, the character stays on the ground; it only becomes airborne when it leaves a real edge.
- Slopes up to about 45 degrees are walkable. Steeper slopes cannot be climbed and the character slides down them.
- No fall damage: that is game code. The engine reports the landing speed so a game can use it.

### Tuning file

- The file is the only way to tune in this step. Sliders were considered and dropped: the editor's forms will do that job later.
- Saving the file applies the new values in under a second.
- A syntax error or an out-of-range value keeps the previous values and shows the error, with its line, in the debug panel. The client never crashes on a bad file.
- The debug panel shows, read-only: the values in use, the time of the last reload, and the last error.
- The file holds: speeds, inertia, jump height, transition and vault durations, eye heights, character volume per stance, step and slope limits, plus the free camera speed and the mouse sensitivity that are constants in the client today.

### On screen

- First person with no visible body.
- In free camera, the character stays where it was left and is drawn as a wireframe volume, so its real size in each stance can be seen.
- The character is put back at its start automatically when it falls below the ground.
- The debug panel adds: current speed in m/s, stance, state (grounded, airborne, vaulting).
- No camera effects: no head bob, no landing shake. They depend on the body and animation.

### Dependencies and licences

- No new dependency. This step uses `rapier3d`, `ron`, `serde`, `notify` and `criterion`, all already approved.
- `notify` 9.0.0 is licensed CC0-1.0, which `deny.toml` does not allow. The owner agreed to an exception limited to `notify`, to be added to `deny.toml` when the dependency is added.

## Technical choices

- **Our own character controller.** Rapier answers collision queries (shape sweeps and overlap tests against the static scene); our code moves the character. Rapier's built-in character controller is not used, because step 3 replays character movement for client prediction and needs every detail of that movement under our control.
- **Movement lives in `coriolis_sim`.** One step is a function of the previous character state, the intent for that step, the tuning values and the collision world. The state is a small plain value that can be copied, stored and replayed. View angles are part of the intent.
- **Layering.** `coriolis_sim` cannot depend on an engine module, so it defines the collision query interface it needs. A new crate, `coriolis_physics`, implements it with Rapier and is the only crate that names Rapier types. Behaviour tests run against the real implementation and the real test ground, with `coriolis_physics` and `coriolis_samples` as development dependencies of `coriolis_sim`; if that arrangement turns out to be a problem, choose another and record it in `docs/domains/world.md`.
- **No ECS yet.** With a single character it would bring nothing. It is built in step 3, when several players exist. The character state and step function are written so they plug into it without a rewrite.
- **Data files.** The loading, validation and hot-reload mechanism lives in `coriolis_core` and knows nothing about movement; the movement record type lives in `coriolis_sim`. Proposed location of the file: `data/movement.ron`. Reloads are applied between simulation steps, never during one.
- **Character volume.** A capsule per stance. Starting values: radius 0.3 m; height 1.8 m standing, 1.25 m crouched, 0.5 m prone.

## Test ground additions

- An outdoor wall 1.5 m high and one 2.2 m high, for the climb and its upper limit.
- A gentle ramp of about 20 degrees and a steep one of about 55 degrees. The test ground is made of boxes today, so it and the renderer learn an inclined shape.
- A low passage with about 1.3 m of headroom and one with about 0.7 m, where only prone fits.

Existing obstacles already cover the rest: 0.5 m and 1 m crates, two stacked crates (2 m), the 0.5 m lane walls, the staircase.

## Build order

1. Data files in `coriolis_core`: typed RON loading, validation, hot reload, readable errors.
2. `coriolis_physics`: Rapier behind the collision interface, loaded with the test ground as static scenery.
3. Test ground additions.
4. Character: walking with inertia, sprint, sliding along walls, steps, slopes, gravity, jump.
5. Stances: crouch, prone, transitions, refusal to rise without room.
6. Vaulting: obstacle detection, quick pass and climb.
7. Client: smoothed first-person view, bindings, F1 and F2, wireframe volume (the renderer learns to draw lines, reused later for debug drawing), debug panel additions.
8. Benchmark of one character step with `criterion`. It is the first benchmark of the project, so CI starts flagging regressions with it.

Headless tests cover every behaviour in the owner check: collisions, speeds, stances, jump, vaulting, steps, slopes and file reload. Update the domain files in the same change as the code.

## Risks

- Vaulting is the most delicate part: corners, low ceilings above the obstacle, obstacles next to each other. Report any case that does not behave well instead of hiding it.
- The licences of the packages that Rapier and `notify` pull in have not been checked; they are only visible once installed. If one is not allowed by `deny.toml`, ask the owner before going on.
- Versions seen on 2026-12-17: `rapier3d` 0.36.1, `ron` 0.12.3, `serde` 1.0.230, `notify` 9.0.0. Rapier brings its own math types; convert at the boundary inside `coriolis_physics`.

## Owner check

Movement
1. Walk the room: no wall, crate or silhouette can be crossed.
2. Walk along a wall at an angle: the character slides without sticking or shaking.
3. Go through the doors and the corridor without catching on the frames.
4. Sprint down the firing lane: the displayed speed matches the file.
5. Stop and start: the inertia can be felt.

Stances
6. Crouch, go prone, get up: the view moves smoothly.
7. Try to get up under the low passages: the character refuses.

Jump, vaulting, relief
8. Jump onto the small crate, but not onto the large one.
9. Vault the 1 m crate, climb the 1.5 m wall, fail on the 2.2 m wall.
10. Go up and down the staircase to the terrace without jolts.
11. Walk up the gentle ramp, slide down the steep one.

Tuning
12. Change the walking speed in the file and save: the effect is immediate.
13. Write an invalid value: the client keeps running and the panel shows the error.

Tools
14. F1: see the character's volume from the free camera, in each stance.
15. F2: return to the start.

## Out of scope

Networking, shooting, body and animation, footstep sounds, stamina, fall damage, leaning, sliding, clearing an obstacle in one move, tuning sliders, the ECS.
