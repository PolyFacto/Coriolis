# World

Maps, physics, destruction and the objects players interact with.

## Requirements

- Maps mix interiors and exteriors, with multi-storey buildings.
- Environments are built from modular kits with trim sheets, seamless textures and triplanar projection.
- Destruction differentiates the game: shooting holes in light walls to see and fire through.
- Glass breaks.
- One loading screen when entering a raid, none afterwards.

## Decisions

- Physics uses Rapier behind our own interface, so the library can be replaced.
- `coriolis_sim` defines the collision queries it needs (shape sweeps, overlap tests); the `coriolis_physics` crate implements them with Rapier and is the only crate that names Rapier types. Characters are moved by our own controller, not by Rapier's.
- For now `coriolis_physics` holds only static scenery, built from boxes and wedges as one compound shape and queried through Parry, the geometry library inside Rapier (`rapier3d::parry`). A Rapier simulation world comes with the first dynamic bodies.
- Three queries exist: sweeping a capsule until it is stopped, testing whether a capsule overlaps the scenery, and casting a ray. A sweep takes the gap to keep from the scenery; its result is checked against the closest points between the capsule and what stopped it, because the sweep alone loses accuracy when it starts very close to a surface.
- The behaviour tests of `coriolis_sim` run against `coriolis_physics` and the test ground of `coriolis_samples`, both development dependencies of `coriolis_sim`. The arrangement proposed in the step 2 plan works as it is.
- The test ground has what movement needs to be judged: 0.5 m and 1 m crates, stacked crates, a staircase, walls of 1.5 m and 2.2 m, ramps of 20 and 55 degrees, passages with 1.3 m and 0.7 m of headroom. A character that falls 20 m below it is put back at its start.
- A fourth query exists since step 4a: casting a ray against the scenery from a point over a length, which gives the distance and the surface normal. Projectiles use it for each segment they travel.
- The firing lane of the test ground is 310 m long and 16 m wide (it was 100 m by 8 m), with a post every 25 m up to 300 m, silhouettes on its west side at 50, 100, 200 and 300 m, and a backstop behind. Three targets driven by the server use the rest of its width: one standing at 25 m, one walking across at 50 m and one sprinting across at 100 m. A sprinting target overshoots its turning point by about a metre, because of inertia.
- The rules of the test ground are sample code in `coriolis_server::test_ground`, marked as leaving for the game's side: life (100, in `data/test_ground.ron`), which a hit lowers by its damage; at zero the character returns to a start point with full life (a target returns to the start of its path) and everyone gets a notice naming who shot whom. Everybody can hit everybody. A target that something blocks for 0.75 s turns around.
- Destruction is limited to head-sized holes in designated light partitions (plasterboard, wood). Load-bearing structure never breaks; no passable breach for now. Destructible walls are grids of removable panels, so breaches remain possible later.
- A hole opens a line of sight and lets sound and light through; the server accounts for it when filtering what each client receives.
- A bullet passes through intact glass, loses a little energy and breaks it. Broken glass lets sound through.
- Scenery props are static. A prop can be made physical and networked with a checkbox in the editor, to be used sparingly.
- A dropped item falls physically, then goes to sleep.
- Surfaces can make noise when walked on (broken glass, branches) without any physical object.
- Doors can be locked and need a key; they open normally or by kicking.
- No swimming; water is visual or shallow.
- Level logic uses triggers and actions wired in the editor, not a scripting language.
- Terrain is sculpted and painted in the editor, later. Early sample scenes use flat ground.

## Open questions

- Panel size and data layout for destructible walls; debris.
- World streaming design for a large map with a single initial load.
- Budget for networked dynamic bodies.
- Collision performance of Rapier on a full-size map: to be measured.

## Status

Step 4a built on 2026-12-18, accepted by the owner the same day: the ray query, the 300 m lane, the moving targets and the rules of the test ground. Step 3a built: static collision against the test ground and collision between characters' capsules, through `coriolis_physics`. The test ground has 16 start points, in a 4 by 4 grid one metre apart behind the firing line, the first one being where a lone player has always started. The other topics get a detailed plan validated with the owner before any code.
