# Characters

Player and NPC bodies, animation, hit detection and NPC behaviour.

## Requirements

- Advanced first-person animation; the player sees their own legs and body.
- Movement: walk, sprint, crouch, prone, and basic vaulting over a crate or a wall up to 2 m high.
- Precise hit detection, including armour plates.
- Visible equipment made of separate pieces (helmet, vest, backpack, clothing); some equipment is not visible.
- NPCs behave under the same rules as players.

## Decisions

- One full-body model and skeleton per character. The local player sees it with the head hidden and the camera attached to the head; other players see the same body and animations.
- An automatic adjustment layer stabilises the first-person camera and repositions hands and weapon.
- Animation is part of the headless simulation: the server evaluates poses to know where head, chest and plates are when a shot is judged.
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
- No camera effects (head bob, landing shake) before the body and animation exist.

## Open questions

- Animation graph: states, blending, inverse kinematics, procedural recoil and sway, events.
- Animation compression and the cost of server-side pose evaluation.
- Hitbox and armour plate representation on the skeleton.
- Navigation mesh and NPC behaviour model; any library involved needs approval.
- Animator workload: a single full body seen from inside is the heaviest animation burden of the project.
- Clearing a thin wall in one move instead of ending on top of it.
- Leaning, sliding, and slowing down when climbing.

## Status

Not started. Movement is planned in `docs/plans/step-2-local-movement.md`; the other topics get a detailed plan validated with the owner before any code.
