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
- For now `coriolis_physics` holds only static scenery, queried through Parry, the geometry library inside Rapier (`rapier3d::parry`): the boxes and wedges of the generated scenery as one compound shape, and since step 6a the models a map places (see below). A Rapier simulation world comes with the first dynamic bodies.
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

Decided by the owner on 2026-12-18 while planning step 6a (`docs/plans/step-6a-minimal-gltf-import.md`). Built by its second branch on 2026-12-19.

- An imported model keeps two collisions, as in Unreal: a simple one, its convex `UCX_` volumes, and a complex one, the triangles of the visible model.
- Two channels exist first. Movement (characters) reads the simple collision; shots (projectiles) read the complex one, so that a bullet stops on what is seen and passes where it visibly can. More channels (foot placement, what NPCs see, sound occlusion, the camera) come with the step that needs them.
- A model's settings say, per channel, whether it blocks or is ignored. By default movement uses the `UCX_` volumes when there are some, else the visible triangles, and shots use the visible triangles. A model can have no collision at all (grass).
- A map is a folder with one file per placed object (see `editor.md`).
- **Provisional:** the test ground and the district stay generated by code, and the map of the same name is added on top of them. In time a whole map is made of placed objects; generated scenery only remains in the engine's test scenes.
- The dedicated server reads the content when it starts and refuses to start when a model it needs was not imported or changed since. A client says on screen when its content differs from its server's.

Built by the second branch of step 6a (2026-12-19), where the plan left the detail open:

- Import writes, beside the drawing file of a model, a collision file (`imported/models/<asset>.collision`): the corner points of each `UCX_` volume, the triangles of the visible model with positions welded and one run per material, and the model's two channel responses. `coriolis_core::content` reads it without converting anything, so the server can.
- A `UCX_` object that is not convex is replaced by its convex hull, with a warning in the panel that names it; one that encloses no volume (a plane) is an import error. The owner's three sample models import without a warning.
- The world of `coriolis_physics` holds the generated solids, the hulls of the placed models, and all placed triangles baked in world space into one triangle mesh per channel (one for movement, one for shots). Parry refuses a compound of triangle meshes, hence a short list of parts each asked in turn. The surface type is found from the number of the triangle hit.
- The queries of `coriolis_sim::collision`: the capsule sweep, the overlap test and `cast_movement_ray` ask what stops movement; `cast_shot_ray` asks what stops shots and returns a `ShotHit`, the ray hit with its surface type. Triangles stop a ray and a capsule from both sides.
- A new world is built from the previous one and the list of placed models (`with_models`), sharing the generated scenery; nothing is edited in place. In the client the content thread builds it, so a reimport never holds a frame; the internal server is handed the same placed models and takes them between two steps.
- A character caught inside geometry that appears is neither dropped through the floor nor thrown: it walks out. Tested with a volume and with triangles, on the server and in the shared movement function.
- A placement that squashes a model flat is refused where the world is built; the map file already refuses a scale of zero.
- The sample models rest on the ground of the test ground since this branch (the stairs at height 0, the two-material object slightly sunk) so that they can be walked on.

Decided by the owner on 2026-12-19 while planning step 6b (`docs/plans/step-6b-penetration-and-ricochets.md`) and built the same day.

- A round no longer stops at the first surface: it crosses matter and loses speed in it, stays inside, or ricochets, according to the surface type, the thickness and the speed it has left.
- Thickness is measured on the complex collision, between the face a round enters and the face it leaves, for a material that is solid, which is the default. A material declared a sheet of a given thickness in its file costs that thickness at each face crossed. A solid material with no way out (the ground, a plane, an open mesh) stops the round.
- The rule for whoever models: a solid wall has its two faces; whatever is hollow or thin (a crate, sheet metal, a pane, a partition) wears a sheet material. The sample crate becomes a sheet of wood.
- The default surface type is never crossed and never ricochets: generated scenery behaves as before unless it names a type.
- Generated scenery can name a surface type. The firing lane gains rows of test panels per type in growing thicknesses, each with a silhouette behind, and inclined plates for ricochets.
- **Provisional:** glass is crossed without breaking and plasterboard without a hole; both come with destruction. The decision above ("a bullet passes through intact glass, loses a little energy and breaks it") stands, its first half arriving with step 6b.
- **Provisional:** the panes of the district's windows, added in step 8's fourth branch, are only drawn: characters and rounds go through them as through an open window, until breakable glass comes with destruction (see `docs/decisions.md`).

Settled while building step 6b, where the plan was silent; told to the owner in the report of the step.

- The law: the speed a round leaves matter with is the speed it entered with, less the loss per centimetre of the surface type times the centimetres crossed, divided by the penetration of the munition. A round that would come out under `spent_speed` stays inside: it ends where it went in, and the event says how deep it stopped.
- A sheet met at an angle costs its thickness along the way of the round, at most ten times its thickness (`MAX_SHEET_SLANT`), so a grazing shot does not meet matter without end.
- A round bounces when it meets the surface under the angle of the type, its draw is under the chance, it has bounces left and it would keep at least `spent_speed`; otherwise it tries to go through, and stops when it can do neither. A bounce that would leave it spent therefore does not happen.
- Volumes that overlap or touch are one stretch of matter, whatever their types; the loss is that of the type the round entered by. A volume of a type that is never crossed met inside that stretch closes the way: the round stops.
- Matter with no way out within what the round can still cross stops it, at the depth it could reach.
- The time a round spends in matter is not counted, and it flies what is left of the step from where it came out. It goes through or bounces off at most 12 surfaces of the scenery (`MAX_SCENERY_IMPACTS`), then stops on the next.
- Thicknesses are written in centimetres in files, with the unit in the name of the field (`sheet_thickness_cm`, `SpeedLossPerCm`), and held in metres in memory.
- The test panels: west of the middle of the lane, rows of wood (2, 10, 40 and 60 cm), plasterboard (1.25 cm, 12.5 cm, 1 m and 2.2 m) and glass (6 mm, 5 cm and 1 m); east of it, concrete (5, 10, 15 and 20 cm), metal (3, 6, 10 and 15 mm) and two plasterboards 10 cm apart, as a partition. They stand 10 m from the firing line, each with a silhouette 50 cm behind, and leave the middle of the lane clear. A 10 cm concrete panel stands again at 255 m: it is crossed from near and not from the firing line. Four plates stand at 16 m, behind the outer rows: metal at 15 and 25 degrees, concrete at 8 and 16 degrees, one under and one above the angle of its type, each with a wall behind that catches what bounces.

- The world clock is the engine's mechanism, built in the first branch of step 9: the server keeps the date, the hour, a speed and whether it is frozen, and every client draws the same sky from it (see `networking.md`). How the hour of a raid is chosen and how fast it runs are the game's rule, set through `Server::set_clock`; the sample scenes start from test values in `data/server.ron`. Each map declares its latitude and north (see `editor.md`), from which the sun, the moon and the stars are placed.

## Open questions

- Panel size and data layout for destructible walls; debris.
- A full collision channel system as in Unreal (channels defined by the game, collision profiles, overlaps): to design when the first need beyond movement and shots appears.
- Whether a simple collision volume carries a surface type, or footsteps read the complex collision under the foot.
- A server reloading content while players are connected, and sending a map over the network.
- World streaming design for a large map with a single initial load.
- Budget for networked dynamic bodies.
- Collision performance of Rapier on a full-size map: to be measured.
- Walking on visible triangles costs about fifteen times a step on boxes or hulls (about 52 µs against 3.5 µs per character step on a model of a hundred thousand triangles, on the owner's PC). It is sound in the tests, but anything walked on a lot should get `UCX_` volumes; whether to require them is the owner's decision, to take when real maps exist.
- A hollow shell that wears a solid material (a room modelled as a box without wall thickness) is closed, so nothing warns about it and it counts as full of matter. Planned as such in step 6b; to be judged on real maps.
- A thick panel shot at from the side of the lane is left through its side, not its back: the matter crossed is then less than its thickness. This is what the law says; whether test panels should be wider is the owner's call after the check of step 6b.
- A round keeps its direction through matter and leaves at the moment it entered. Deviation in matter, and the time spent in it, are not modelled.
- What a round goes through costs about 0.5 µs per surface on generated volumes and 1.2 µs on a sheet of a hundred thousand triangles (see Status). To be measured again on real maps.
- All placed triangles are rebuilt into one mesh at each reimport: instant for three models, to be measured on a full map, where streaming will split it anyway.

## Status

Step 6b (penetration and ricochets) built on 2026-12-19 in the branch `step-6b-penetration-and-ricochets`, checked and approved by the owner in game the same day. `coriolis_sim` gained `penetration` (the law, as pure functions) and a projectile step that goes through matter and bounces; `coriolis_physics` the thickness of matter along a way, on generated volumes and on the triangles of placed models, and surface types on generated volumes; `coriolis_samples` the panels and the plates of the firing lane. The question of thin and open meshes left by step 6a is answered by the sheet materials above. Headless tests. The law: the loss per centimetre, a round that stays inside, the matter a round can still cross, a sheet at an angle, the angle and the mirror of a bounce, the same draw for the same round and impact, the share that bounces over many shots. Thickness: a box, a wedge, a closed mesh, a seam and an edge counted once, a sheet from either side, matter with no way out, volumes that overlap or touch, a type that is never crossed, a mirrored placement, a round that starts inside. The flight: the same panel crossed from near and not from far; a crossing that does not depend on where the steps fall; two partitions adding up; a round that crossed dropping sooner; a character behind a panel hit in the same step; bounces bounded; a row of panes ending the round at the bound; the default type stopping a round as before; each row of the test ground with a panel crossed and one that stops; the plates bouncing under their angle only. On the sample crate, as imported: a round goes through both planks and loses about 30 m/s in each, and stops in the first when its material is made solid. Tests with a server and with a client are listed in `networking.md`. Benchmarks on the owner's PC, one step of a thousand projectiles: 0.25 ms among sixteen characters down the lane (0.21 ms before this step, measured back to back) and 0.28 ms over a model of a hundred thousand triangles (0.24 ms); 0.77 ms when each goes through a panel, 1.41 ms when each goes through a sheet of a hundred thousand triangles. Of the 0.04 ms the first two gained, about 0.01 ms is the step itself, measured on the lane without its panels; the rest is the panels now standing in the lane, which some of the thousand rounds meet. That is 19 % and 15 % more than before, at or beyond what CI lets through: how to treat it is asked to the owner, who has not answered yet. Not checked by the assistant: everything on screen, which the owner judged.

Step 4a built on 2026-12-18, accepted by the owner the same day: the ray query, the 300 m lane, the moving targets and the rules of the test ground. Step 3a built: static collision against the test ground and collision between characters' capsules, through `coriolis_physics`. The test ground has 16 start points, in a 4 by 4 grid one metre apart behind the firing line, the first one being where a lone player has always started. The other topics get a detailed plan validated with the owner before any code. Collisions of imported models, channels and maps were planned with the owner on 2026-12-18 for step 6a. Its first branch, built on 2026-12-19, reads maps and draws their objects in the client (see `editor.md`); nothing collided with them and the server did not know them until the second branch.

Second branch of step 6a built on 2026-12-19: hulls and triangles at import, the collision file, the settings file of a model, the two channels in `coriolis_physics`, the surface type in a shot's hit, the server reading the cache. Headless tests: `UCX_` objects become volumes and are not drawn; the settings file sets each channel, is followed when it appears, changes or goes away, and a bad one keeps the cache; a volume that is not convex or is flat; a capsule against placed triangles from either side and landing on them; each channel meeting its own shape or nothing; a shot naming the type of the triangle it meets; position, rotation and scale honoured by both collisions; on the owner's sample models, a character climbing the stairs on their ramp without leaving the ground while a shot stops on the riser of a step, standing on the crate while a shot reaches its set-back panel, stopped by the object without volumes whose two materials name two types; a model ignoring one or both channels; geometry appearing around a character. Benchmarks on the owner's PC: one step of a thousand projectiles over a model of a hundred thousand triangles costs about 0.23 ms (0.20 ms without it); one character step on those triangles about 52 µs; the existing measures did not move against `main` measured back to back. Checked and approved by the owner in game on 2026-12-19. Not checked: a full-size map.
