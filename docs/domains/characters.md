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

## Open questions

- Animation graph: states, blending, inverse kinematics, procedural recoil and sway, events.
- Animation compression and the cost of server-side pose evaluation.
- Hitbox and armour plate representation on the skeleton.
- Navigation mesh and NPC behaviour model; any library involved needs approval.
- Animator workload: a single full body seen from inside is the heaviest animation burden of the project.

## Status

Not started. Requirements and decisions above were gathered on 2026-12-17; a detailed plan is validated with the owner before any code.
