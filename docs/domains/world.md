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

Not started. Static collision is planned in `docs/plans/step-2-local-movement.md`; the other topics get a detailed plan validated with the owner before any code.
