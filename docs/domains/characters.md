# Characters

Player and NPC bodies, animation, hit detection and NPC behaviour.

## Requirements

- Advanced first-person animation; the player sees their own legs and body.
- Movement: walk, sprint, crouch, prone, and basic vaulting over a crate or a wall up to 2 m high.
- Precise hit detection, including armour plates.
- Visible equipment made of separate pieces (helmet, vest, backpack, clothing); some equipment is not visible.
- NPCs behave under the same rules as players.

## Decisions

- Two animated models per character. First-person arms and weapon are seen only by the local player and animated for that view; they are visual only and stay on the client. A full body is what other players see, what NPCs use and what the server judges hits on.
- The local player sees their own legs: the full body is drawn under the camera without its head and arms, and must join the first-person arms cleanly at the shoulders.
- Full-body animation is part of the headless simulation: the server evaluates poses to know where head, chest and plates are when a shot is judged.
- A bullet leaves from the barrel and goes where the weapon points, as in realistic shooters; this replaces "shots leave from the eye". Consequences: very close, the impact is slightly below the line of sight; behind a ledge a player can see a target and shoot the ledge; the weapon can be blocked by a wall. The server must know where the muzzle is, so its position is computed by the simulation and the first-person arms follow it through inverse kinematics. Step 4a builds the simplest form, a muzzle point offset from the eye by values of the weapon.
- A weapon has zeroing distances, listed in its data, that the player steps through in game. The server holds the setting and raises the barrel by a fixed angle per distance, so that a level shot crosses the line of sight at that distance. It corrects height only. The line of sight is the middle of the screen until sights exist.
- Until the real body exists, a character has three simple hit zones placed from its stance (head, torso, legs), each with a damage multiplier. Temporary: the shapes are replaced by hitboxes on the skeleton.
- Built in step 4a (`coriolis_sim::hit_zones`, `weapon`, `zeroing`): the three zones are upright capsules one above the other, given in `data/shooting.ron` as shares of the height of the body, so they follow the stance and its transitions; a radius is never wider than the character's volume. A round that meets two zones counts for the one it meets first. The client draws the zones of the other characters as three tinted capsules instead of the single collision volume.
- The muzzle of the test weapon is 10 cm below the eye, 5 cm to the right and 40 cm ahead. Whatever stands between the eye and the muzzle takes the round. Because the muzzle is below the eye, a round rises to the line of sight: zeroed at 50 or 100 m it reaches the middle of the screen from below and never goes above it; zeroed at 200 or 300 m it is above the line in between and below after. With the shipped values, zeroed at 100 m a round lands about 33 cm low at 300 m; zeroed at 300 m, about 11 cm high at 100 m. A zeroing distance the munition cannot reach is refused when the file is read, with the distance it can reach.
- The weapon belongs to the character on the server: fire mode, zeroing, time until the next round and rounds left in a burst. A press of the trigger in single shots fires once; a burst runs to its end whatever the trigger does; several rounds can leave in one step at a high rate of fire, each at its own moment within the step. The test weapon does not fire while its holder sprints or vaults.
- Characters that are not players exist on the server (`CharacterId` 16 and above): same movement, same volume, same hit zones, no connection. The targets of the test ground are the first ones.
- Recoil is procedural: each weapon has a vertical and a horizontal recoil value in its data, each shot moves the barrel by an amount the server draws at random from them, and the first-person arms follow the barrel through inverse kinematics (decided on 2026-12-18). Recoil, when it is built with the first-person animation, is a deviation computed by the server with a random part: a cheat cannot remove it, only compensate it with the mouse as a player does, which statistical detection can then measure.
- Animations are hand-keyed in Blender; no motion capture.
- Death is a physical ragdoll. Bodies stay for the whole raid and cannot be moved.
- NPCs use the same body, weapons, ballistics, animations and perception rules as players. Only their behaviour and difficulty settings differ.
- The number of NPCs per raid is set by server benchmarks.
- No lip animation for voice chat for now.
- Movement has inertia, almost no air control, and sprint works forwards only. Starting speeds: walk 4 m/s, sprint 6.5 m/s, crouched 2 m/s, prone 0.8 m/s. Stairs and slopes do not change the speed.
- Crouch and prone are toggles. Sprinting or jumping raises the character; it does not rise when there is no room above it. Transitions take about 0.3 s to crouch and about 1 s to go prone or get up from prone.
- A jump rises about 0.5 m. Vaulting is deliberate, on the jump key while moving towards an obstacle: a quick pass up to about 1.2 m, a slower climb up to 2 m. A vault follows an imposed path and cannot be cancelled; the character ends on top of the obstacle.
- Steps up to about 0.35 m are climbed without jumping; slopes are walkable up to about 45 degrees and the character slides down steeper ones. Going down, the character stays on the ground.
- The engine applies no fall damage; it reports the landing speed for the game to use.
- The character is moved by our own controller in `coriolis_sim`, one step being a function of the previous state, the intent, the tuning values and the collision world, so the movement can be replayed for prediction. Its volume is a capsule per stance; prone is a low compact volume until the real body exists.
- The capsule has a radius of 0.3 m in every stance and is 1.8 m high standing, 1.25 m crouched and 0.6 m prone: a capsule cannot be lower than twice its radius, so prone is 0.6 m and not the 0.5 m first planned. While a stance changes, the taller of the two volumes collides.
- The character keeps a gap of 1 cm from everything, so that rounding errors never put it inside the scenery.
- Obstacles lower than 0.6 m are jumped rather than vaulted. A vault needs the view within 50 degrees of square to the obstacle, the obstacle within 0.6 m, and room to stand on top; otherwise Space is a jump. A vault rises, then moves onto the obstacle, and it starts standing: from crouched or prone, Space first stands the character up.
- Because the bottom of the capsule is round, a jump can end on the edge of an obstacle slightly taller than the jump itself. With the starting values the 0.5 m crate is reached and the 1 m crate is not.
- Characters block each other: none passes through another, stands on one or vaults onto one, and a still character is not pushed; whoever walks into it slides along it as along a wall.
- Every value above is in `data/movement.ron`, together with gravity, the accelerations that make the inertia, and the vault timings.
- The first-person view is smoothed on stairs by the client, not by the simulation: the eye catches up with a step over a short time set in `data/client.ron`.
- No camera effects (head bob, landing shake) before the body and animation exist.

- Characters block each other, in the shared movement function: another character is an obstacle like a wall to slide along, but never ground to stand on and never something to vault onto. A still character is never moved by another.
- A character that comes down on another slides off it at `slide_off_speed` (2 m/s in `data/movement.ron`), away from the characters it rests on, or along the gap between them when it lands between two.
- Until characters have a body, another player is drawn as its collision volume with a mark at eye height that points where the player looks.
- Where a character is between two simulation steps (position, body height, eye height) is computed by one function, `coriolis_sim::rewind::BlendedBody::between`. The client draws the other characters with it and the server finds a character in the past with it, so what a shooter aims at and what the server judges are the same shape at the same place.
- The server remembers the state of every character after each of its last steps (`StateHistory`, enough for `max_rewind` plus two steps). A character the server placed somewhere (start point, return of a target) cannot be found where it was before: its two places are never blended, and a round already in flight does not hit it through its past.
- A round is judged against each character where that character was at the moment the round went by, not where it stood at the end of the simulation step: at a sprint a character covers 11 cm in a step, as much as the radius of a head. The moment is counted as if the round had left when its shooter's view was taken, at the end of the step it was fired in, so a shot led for the time of flight alone hits.
- **Provisional**, decided by the owner on 2026-12-19 while planning step 6b: a round still stops in the first character it meets, while it now crosses scenery. Going through a body comes with the real body, its hitboxes and its armour plates. Damage after a crossing is the game's: the hit event reports what the round went through.

## Open questions

- Animation graph: states, blending, inverse kinematics, procedural recoil and sway, events.
- Animation compression and the cost of server-side pose evaluation.
- Hitbox and armour plate representation on the skeleton.
- Navigation mesh and NPC behaviour model; any library involved needs approval.
- Animator workload: each weapon action is animated twice, once for the first-person arms and once for the full body.
- How the first-person arms and the full body drawn under the camera join at the shoulders.
- What a player sees of themselves differs from what others see, for example a weapon that sticks out past a corner: how far to reduce that.
- Clearing a thin wall in one move instead of ending on top of it.
- Known limits of characters blocking each other, none of them met in normal play: a vault follows a set path, so a player who walks onto that path while it runs can end up inside the vaulter (they can always walk apart); a player dropped exactly on top of three players pressed together could stay up there; a newcomer can overlap someone when every start point is blocked on purpose.
- Leaning, sliding, and slowing down when climbing.
- Vaulting has only been tested on obstacles met square on, on a parapet, and where there is no room on top. Corners, obstacles side by side and a ceiling low above the obstacle have no test of their own yet.

## Status

Step 6b built on 2026-12-19, checked and approved by the owner in game the same day: a round still stops in the first character it meets, after whatever scenery it went through or bounced off, and the hit tells the rules how many surfaces it crossed, how many times it bounced and the speed it lost. Headless tests: a character behind a panel is hit in the same step as the panel is crossed; the hit event of a round that came through a panel carries those figures to every client and to the rules.

Step 4b built on 2026-12-18, checked by the owner the same day: the record of past states and the shared blending function, with headless tests (blending between steps, the break at a placement, bounded memory) and the smoothing tests of step 3b passing unchanged on it.

Step 4a built on 2026-12-18: hit zones, the test weapon with its fire modes, muzzle point and zeroing, each with headless tests (every zone in every stance and during transitions, rates of fire, bursts, the height of the impact at each zeroing distance). Step 3a built: movement in `coriolis_sim::character`, with headless tests of every behaviour on the test ground, and characters blocking each other, with headless tests of face-to-face contact, sliding around, doorways, landing on players, vaulting near players and crowded corners. Movement runs on the server only; the client draws what the server says. No body, no animation yet. The other topics get a detailed plan validated with the owner before any code.
