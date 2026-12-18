# Step 4a — Shooting

Hand-off for the coding conversation that builds step 4a. Prepared with the owner on 2026-12-17; zeroing was added with the owner on 2026-12-18. Read `CLAUDE.md`, `docs/roadmap.md` and this file, then ask the owner for an explicit go-ahead before writing code.

Step 4 of the roadmap was split in two with the owner. This step makes shooting work on a perfect connection: the server simulates every bullet and decides every hit, and the client draws what the server says. Step 4b (`docs/plans/step-4b-fair-hits.md`) makes hits fair under latency and makes the shooter's picture immediate.

## Deliverable

- A test weapon, described in a data file, that fires bullets with travel time, drop and air drag, in three fire modes, with a zeroing distance set in game.
- Characters with three hit zones, a hit event, damage, and in the test ground a life counter and a return to a start point.
- The firing lane lengthened to 300 m, with moving targets driven by the server.
- Tracers, impact marks, a dot in the middle of the screen and debug panel figures.

## Settled with the owner on 2026-12-17 and 2026-12-18

Every number below is a starting value that goes in a data file, not in code.

### One projectile system

- Everything that is fired goes through one system. A projectile is a point with a position and a velocity that the server advances every simulation step; each step it tests the whole segment travelled. It is not a physics body and has no mesh on the server.
- A bullet and, later, a rocket differ by their values, by what the client draws (nothing, a tracer, a mesh) and by what happens on impact (damage, an explosion). Rockets, meshes and explosions are not built in this step; nothing in the system may prevent them.
- Instant shots judged along a whole line at the moment of firing are ruled out: the owner wants travel time and drop.

### Ballistics

- Muzzle speed, gravity and air drag. No wind.
- Drag is one value per munition, in its simplest form; no ballistic tables. Set to zero it gives a bullet that keeps its speed, so the owner can compare.
- Values are per munition. The data file separates what belongs to the munition (speed, drag, damage) from what belongs to the weapon (rate of fire, modes, spread, barrel position), so that calibres are added later as entries, without code.
- Starting values, those of a common assault rifle: 900 m/s at the muzzle, about 600 m/s left at 300 m, which is a drag of about 0.00135 per metre with the model below. At 300 m the bullet then flies about 0.4 s and drops about 0.7 m.
- Zeroing is built in this step, see "Zeroing" below. This replaces the first choice of 2026-12-17, which left it for the step that brings sights.

### The bullet leaves from the barrel

The owner decided that a bullet leaves from the barrel and goes where the weapon points, as in realistic shooters. This replaces "shots leave from the eye" in `docs/domains/characters.md`.

- This step builds the simplest form: a simulated muzzle point placed from the eye by three values of the weapon (start with 0.10 m lower, 0.05 m to the right, 0.40 m forward). The bullet leaves from it. Its direction is the view raised by the zeroing angle; with no zeroing it is parallel to the view.
- When something stands between the eye and the muzzle (the character is against a wall or a ledge, or another character is in the way), the bullet hits that.
- Consequence told to the owner: with no zeroing the bullet lands about 10 cm below the dot at every distance, on top of the drop. Setting the three values to zero gives a shot from the eye, to compare.
- Postponed to first-person animation: the weapon being pushed back by walls, and a muzzle that follows stance, aiming and recoil. The first-person arms will follow the simulated muzzle through inverse kinematics, not the reverse, because the server must know where the muzzle is.

### Zeroing

- The zeroing distance is the distance at which the bullet crosses the dot in the middle of the screen. The weapon lists its zeroing distances in the file; the test weapon has 50, 100, 200 and 300 m, those of the lane's silhouettes, and starts at 100 m.
- Two keys step the distance up and down through the list. They stop at both ends and do not wrap around.
- The server holds the setting and applies it. The client sends key presses, never a distance or an angle.
- Zeroing raises the barrel by a small fixed angle for each distance, which makes up for both the 0.10 m between the eye and the muzzle and the drop of the munition at that distance. Before the zeroing distance the bullet passes slightly above the dot, beyond it the bullet falls below. With the starting values: zeroed at 100 m the bullet lands about 30 cm low at 300 m; zeroed at 300 m it lands about 10 cm high at 100 m.
- The angle is the one of a level shot, as on a real rifle: shooting steeply up or down, the bullet lands slightly high.
- Zeroing corrects height only. The muzzle is 0.05 m to the right of the eye and the barrel stays parallel to the view sideways, so the bullet lands 0.05 m to the right of the dot at every distance. Converging sideways as well would put the bullet 25 cm to the left at 300 m with a 50 m zeroing. The sideways offset set to zero removes it. Told to the owner on 2026-12-18.
- An empty list gives a weapon with no zeroing and a barrel parallel to the view, to compare.
- The line of sight is the middle of the screen for now. When sights exist it becomes the line of the sight in use; the mechanism stays.

### The test weapon

- One generic weapon: no model, no name, no magazine, no reloading, no aiming down sights. Ammunition is unlimited.
- Three fire modes, listed per weapon: single shot, automatic, and burst of N rounds. The test weapon has all three, with a burst of 3 and 600 rounds per minute. A key cycles the modes.
- A burst that has started finishes even when the trigger is released; the server runs it.
- The server enforces the rate of fire: a modified client cannot fire faster than the weapon.
- Spread is an angle in the file, zero to start with, so ballistics and hits are judged without chance. The mechanism is built in this step.
- No firing while sprinting or while vaulting, checked by the server. Both are values of the weapon that a game can change.
- Not in this step, because they only make sense with the first-person arms and their animation: recoil, aiming down sights, weapon sway, accuracy penalties while moving. Recorded direction for recoil: it will be a deviation computed by the server, with a random part, so a cheat cannot remove it, only compensate it with the mouse as a player does.

### What is hit

- Until the real body exists, a character has three simple hit zones placed from its stance: head, torso, legs. The server says which zone was hit; the file gives a damage multiplier per zone.
- Accepted by the owner as temporary: the shapes are coarse and follow no animation, and the prone character stays a compact volume 0.6 m high with its zones packed inside. The shapes are thrown away when the body arrives; the chain (zone, multiplier, message, drawing) stays.
- Other players are drawn with their three zones visible, so the owner knows what is aimed at.
- The silhouettes of the lane stay scenery: a hit leaves an impact mark and no damage.
- A bullet stops at the first thing it meets, scenery or character. No penetration, no ricochet, and no bullet going through one character into another. Surface types and penetration are a later roadmap entry; a projectile must be able to carry on after an impact when they arrive, and the speed at impact is already computed and reported for them.

### Damage and death

- The engine provides a hit event raised by the server: who fired, who was hit, which zone, at what distance, at what speed the bullet arrived, and the damage (munition damage times zone multiplier). A game plugs its own health into that event.
- Health itself is not in the engine. The test ground adds a deliberately minimal counter, kept with the code that starts the test ground and meant to be left behind: 100 points per character, held by the server.
- Starting values: 35 damage per bullet; head ×4, torso ×1, legs ×0.6.
- At zero a player is put back on a start point at once with full life, through the placement that F2 already uses. A message on screen says who killed whom.
- Everybody can hit everybody. A shooter's own bullets never hit the shooter.
- Life is shown in the debug panel, not in a game interface.
- Not here: ragdoll, bodies that stay, healing, armour, damage that falls with distance.

### The firing lane and its targets

- The lane goes from 100 m to 300 m, with silhouettes at 50, 100, 200 and 300 m.
- Told to the owner: without a scope a silhouette at 300 m is about 4 pixels high at 1080p. Tracers, impact marks, the debug panel and lowering the muzzle speed in the file (at 200 m/s the drop at 100 m is more than a metre) are how ballistics are judged. No temporary whole-screen zoom: scopes magnify inside the lens only and are a rendering topic of their own.
- Moving targets, so that the owner can judge alone: real characters driven by the server along fixed paths across the lane, with the same movement, the same three zones and the same life as a player. Start with one standing still at 25 m, one walking at 50 m and one sprinting at 100 m; distances and speeds in a data file. A target brought to zero comes back. They are not NPCs: no perception, no decision.

### What the owner sees

- A dot in the middle of the screen.
- A tracer for every bullet, drawn with the existing debug lines, leaving from the muzzle point. The file has "one tracer every N rounds"; start with 1.
- A small cross where a bullet stopped, kept a few seconds.
- A brief mark in the middle of the screen when the server says one of your bullets hit a character.
- Debug panel: life, fire mode, zeroing distance, number of projectiles in flight on the server, and the last shot (zone, distance, flight time, speed at impact, damage).
- No sound: audio is not built.

In this step nothing about shooting is predicted: against a remote server the tracer appears a moment after the click. Alone, on the internal server, it is hardly noticeable. Step 4b removes that delay.

### Dependencies

None is added.

## Technical choices

- **Where the code goes.** Ballistics, the weapon and the hit zones are simulation, identical on client and server, so they live in `coriolis_sim` as pure functions of a state, an intent and tuning values, like `step_character`. Step 4b will run them on the client for prediction; write them for that now.
- **The projectile step.** Each step: acceleration is gravity minus drag, drag being `drag × speed × velocity` (speed falls as `exp(-drag × distance)` on a flat shot); the velocity is updated, then the segment from the old position to the new one is tested. A projectile ends on impact, after a maximum flight time, or below the scene. Bullets do not inherit the shooter's velocity.
- **Rate of fire between steps.** 600 rounds per minute is one shot every six steps, but other rates do not divide evenly. The weapon keeps time finer than a step, so a rate is exact on average, and a bullet fired part-way through a step flies the rest of that step at once.
- **Segment tests.** Scenery through the existing `CollisionWorld::cast_ray`. Hit zones through a new query of the same interface, in the manner of `sweep_capsule_against`, implemented in `coriolis_physics`; `coriolis_sim` still names no Rapier type. The closest of all hits wins.
- **Hit zones.** Shapes and multipliers are tuning values. Each zone stays inside the character's collision capsule in every stance, and follows the stance transitions as the capsule does.
- **Weapon state.** Per character: fire mode, zeroing setting, time until the next shot is allowed, rounds left in a burst, shot counter. `MovementIntent` gains the held trigger, the fire-mode key press and the two zeroing key presses; a press survives lost packets through the existing repetition of intents. The local player's fire mode and zeroing setting reach its client for the debug panel.
- **Zeroing angles.** One angle per zeroing distance, computed in `coriolis_sim` when the tuning values load, not at each shot: the elevation at which a level shot of the weapon's munition, run through the shared projectile function from the muzzle height, crosses the line of sight at that distance, within a stated tolerance. At a shot the barrel direction is the view raised by that angle around the view's right axis; spread is then applied around the barrel direction. A zeroing distance the munition cannot reach makes the file a bad file, which keeps the previous values. Server and client must get the same angles from the same values, because step 4b predicts shots on the client.
- **Spread.** In this step the server draws the deviation itself and sends the direction actually fired. Step 4b has an open question on whether the client may know it in advance.
- **System order on the server.** Intents, characters, weapons, projectiles, rules of the test ground, snapshot: fixed and explicit in the `Schedule`.
- **Tuning file.** A new `data/shooting.ron` whose record type lives in `coriolis_sim`: gravity for projectiles, the munition, the weapon with its zeroing distances and the one it starts on, the hit zones. The server is its only reference and sends it to clients as it does `data/movement.ron`. Generalise that channel to several records instead of copying it; each still has to fit one packet.
- **Shot and hit events.** The server tells every client about each shot (shooter, shot number, step and moment within it, start point, start velocity) and about each end of a projectile (where, what, and for a character the hit event). Clients draw tracers by running the same projectile function. Events must survive lost packets without ever being applied twice: number them and repeat them until the packet acknowledgements that already exist show they arrived. Give them a byte budget per packet and carry the overflow in the next one.
- **Protocol version 3.** New intent fields, events, targets, the second tuning record. A step 3b client is refused by the version check.
- **Targets.** Characters in the ECS that are not players: their intents come from a path instead of a connection. Snapshots must carry characters beyond the 16 player slots, and a target must not take a slot. Players and targets block each other like players do; a target that is blocked must not stay stuck for ever.
- **Rules of the test ground.** Life, death, the kill notice and the targets' paths are sample code, kept beside `start_on_test_ground` in `coriolis_server` and marked as leaving for the game's side. The engine side needs a clean seam for it: the rules receive hit events and may place a character. Showing life and the kill notice on the client needs a small payload the engine carries without knowing what it means. Propose the shape of that seam to the owner before coding it if it grows beyond that.
- **Test ground data.** A data file for the sample values: life, where the targets are, their speeds and how long before one comes back.
- **Client.** The left mouse button fires; check that it is free, and pick a free key for the fire mode and two for zeroing (Page Up and Page Down if they are free). Tracer length, colours and how long an impact mark stays go in `data/client.ron`. Debug lines are limited to 8192 per frame: bound tracers and marks accordingly.
- **Lane.** `coriolis_samples::test_ground`: lane length, silhouettes, distance posts spaced for 300 m. Start points do not move.

## Build order

1. Projectile function, munition values and tests in `coriolis_sim`; benchmark.
2. Hit zones and the new segment query; tests.
3. Weapon state, fire modes, rate of fire, muzzle point, zeroing, spread; tests.
4. `data/shooting.ron` and the generalised tuning channel.
5. Server: intents, weapons, projectiles, hit events; protocol version 3; shot and hit events to clients.
6. Rules of the test ground: life, return to a start point, kill notice, moving targets; the lane at 300 m.
7. Client: firing keys, tracers, impact marks, dot, hit mark, zones drawn on the other characters, debug panel.
8. End-to-end tests and benchmarks.

Update the domain files, `docs/decisions.md` for anything decided while coding, and the roadmap in the same change as the code.

## Headless tests

- A bullet with no drag follows the textbook parabola; with drag its speed and drop at 100, 200 and 300 m match the closed-form values within a stated tolerance; the result does not depend on where step boundaries fall.
- A bullet never passes through a wall or a character, whatever its speed: thin wall, grazing angles, a target right at the muzzle.
- Each zone is hit where it is, in every stance and during stance transitions; the hit event reports the right zone, distance, speed and damage.
- Muzzle point: a wall or a character between the eye and the muzzle takes the bullet; offsets at zero give a shot from the eye.
- Zeroing: for each distance of the list, a level shot crosses the line of sight at that distance within the stated tolerance, passes above it before and below it after; an empty list gives a barrel parallel to the view; the keys step through the list and stop at both ends; a press survives packet loss and is never applied twice; changing the munition's speed or drag in the file changes the angles; a distance the munition cannot reach refuses the file.
- Fire modes: one shot per press; automatic at the exact average rate, also for a rate that does not divide a step; a burst of 3 that finishes after release; the mode key cycles.
- Integrity: intents sent too fast do not raise the rate of fire; no shot while sprinting or vaulting; a shooter is never hit by its own bullet; the number of projectiles is bounded.
- Spread at zero gives identical shots; a non-zero spread stays inside its cone.
- Rules: life goes down by the event's damage, zero puts the player back on a start point with full life, a target comes back, everybody can hit everybody.
- Events: with packet loss every shot and every hit reaches the client exactly once.
- Targets follow their paths, do not take player slots, and do not stay stuck against a player.
- A changed `data/shooting.ron` reaches the server and its clients; a bad file keeps the previous values.
- A step 3b client is refused.
- The movement tests and the raid tests of steps 2 to 3b keep passing.

## Benchmarks

- One step of 1000 projectiles among 16 characters.
- One step of a full server with 16 players firing in automatic; the existing server step benchmark must not regress beyond the noise threshold for players who do not fire.

## Risks

- The seam between engine and test-ground rules is the first piece of the engine/game boundary. Keep it small; do not let life or death leak into `coriolis_sim`.
- Events for 16 players firing in automatic must fit the 1400-byte packet with their repetitions. Measure the worst case and report it.
- Characters that are not players touch snapshots, smoothing and prediction of contact on the client. Report anything that had to change there.
- Step 4b adds prediction of the shooter's own weapon and bullets: anything written here that only works on the server will be rewritten.
- This is a large step. If it does not fit one conversation, stop at a point where the checks are green and tell the owner what remains.

## Owner check

1. Alone: click, a tracer leaves and a cross marks the backstop or a silhouette.
2. The three fire modes, and the rate of fire changed in the file without restarting.
3. Zeroing at 100 m: the bullet lands on the dot on the 100 m silhouette and low on the 300 m one. Step the zeroing to 300 m with the keys: the panel shows it, the bullet lands on the dot at 300 m and a little high at 100 m. Empty the list in the file: the bullet lands low everywhere.
4. Muzzle speed lowered to 200 m/s in the file: the bullet is seen flying and dropping. Drag set to zero, then raised: the difference shows at 300 m.
5. Against a wall or behind a low ledge: the bullet hits the wall although the view is clear.
6. Shoot the standing target in the head, the torso and the legs: the panel names the zone and the damage, and the target comes back after being brought to zero.
7. Shoot the walking and the sprinting targets: aim ahead for the flight time.
8. No shot while sprinting or vaulting.
9. A server and two clients: each sees the other's tracers, loses life when hit, and returns to a start point at zero with the kill message.

## Out of scope

Lag compensation, prediction of tracers and impacts, the server's trajectory and the judged ghost on F4 (all step 4b); rockets, explosions and projectile meshes; penetration, ricochets and surface types; recoil, aiming down sights, sway; magazines and reloading; ragdoll and bodies; sound; real tracer and impact effects; NPC behaviour.
