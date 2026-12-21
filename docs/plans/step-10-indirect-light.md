# Step 10 — Indirect light (hand-off)

Prepared with the owner on 2026-12-21, after step 9 was judged and its twenty-three reference views validated. Every answer below was validated by the owner, one question at a time; the coding conversation still asks for an explicit go-ahead before writing code.

Read first: `CLAUDE.md`, `docs/roadmap.md`, this file, `docs/domains/rendering.md` (lighting decisions, the decisions of step 9, the open questions on sky occlusion, on dark rooms and on reference images that differ from run to run), `docs/decisions.md` (the 2026-12-17 entry on fully dynamic lighting, the 2026-12-18 entry on hardware ray tracing, the 2026-12-20 and 2026-12-21 entries on sky occlusion and dark rooms, and those of this step), `docs/domains/networking.md` (protocol version), `docs/plans/step-9-direct-light.md` and `docs/plans/step-9-shadow-fixes.md`.

Since step 9 the picture has direct light only: the sun, the moon, the sky and the lamps light what they reach, and nothing bounces. Rooms lit through their windows come out nearly black by day, Sponza's galleries too, and a lamp in a room lights only what it faces. Shiny surfaces indoors reflect the sky darkened by sky occlusion, so nearly black. This step gives the engine its indirect light: a grid of probes updated continuously by hardware ray tracing, as decided on 2026-12-18 ("indirect light comes from a grid of probes updated continuously; it follows the time of day and adapts in about a second when a wall is pierced; to be confirmed by a measured prototype before its step is planned"). In Unreal's words: a Volumetric Lightmap that is computed again all the time, close to NVIDIA's RTXGI plugin (Dynamic Diffuse Global Illumination, DDGI). Nothing is baked.

**The engine offers mechanisms, the game decides.** Which lamps a map has, when they are lit, what a flashlight is, stay the game's. The engine makes every light and every emissive surface bounce, whoever sets them.

## Settled with the owner on 2026-12-21

1. **The prototype is the first branch of the step, followed by a stop point.** The first branch builds the probes for the sun, the moon and the sky, measures them and stops: the owner judges the picture and the figures, and decides with the assistant to go on, to adjust, or to change technique, before the second branch is written. The second branch below is provisional until then (the owner's choice B, over a throwaway prototype before any plan).
2. **What the probes give: the light that bounces, and blurry reflections read from the probes** (choice B). The diffuse light that bounces off walls, floors and ceilings, and a reflection read from the probes for shiny surfaces, as Unreal's Reflection Captures that would update by themselves: right on rough and matt surfaces, a blur of the right colour instead of a sharp image on very smooth ones. Sharp reflections (by ray tracing) are a later step, planned with weather, whose puddles and wet floors need them.
3. **What bounces: the sun, the moon, the sky, every lamp, immobile or mobile, and emissive surfaces** (choice C). An emissive surface (a neon, a screen, a lit window) lights what is around it, softly and without a sharp shadow, as emissive with Lumen; this replaces the rule of step 8 that emissive lights nothing around it. The bounce of a mobile lamp follows it a few tenths of a second late; whether that shows is judged at the stop point. Muzzle flashes are too brief for the probes and do not bounce.
4. **Probes are laid out automatically around the camera** (choice A): nested grids that follow the camera, dense near it (about one probe a metre), wider farther away, as Lumen does. Nobody places anything on a map, as for occlusion. A room seen from far, in a scope, gets a coarser indirect light and may read a little lighter or darker than up close: measured (below). A volume an artist would place to force a finer density somewhere is an open question, to reopen only if measurements on real buildings ask for it.
5. **Leaks through walls: a modelling rule and a measure** (choice C). Walls are closed volumes at least 10 cm thick, never a single plane, the same advice Epic gives for Lumen; the sample scenes' walls are 20 cm. A pair of rooms on the test ground, a dark one against a sunlit one, measures the glow at the foot of their common wall; the owner judges at the stop point whether it is acceptable. The rule that a dark interior stays dark, so that a player hidden in the dark is not shown, is the reason.
6. **Budget: 1 ms at most on the owner's GeForce RTX 4070 Ti** (choice A), about 2 ms on an RTX 3060, for the probes and everything they add to the frame. Over it at the stop point, the assistant shows what fewer probes updated per frame save and what it costs in reaction time before any decision. Video memory is measured too; a few tens of MiB are expected.
7. **Sky occlusion stays, with short rays** (choice B): about a metre, for the detail of contact only (a corner, under a table, behind a crate), as Lumen's Short Range AO; the probes carry the sky's light and its occlusion by walls at large. Kept as today it would darken twice. Removing it altogether (choice A) stays possible at the stop point as a setting to compare.
8. **The search for why reference images differ from run to run opens the first branch, bounded beforehand** (choice B). The probes trace rays through cut-out surfaces, as sky occlusion does, and that is where the differences come from; the step changes nearly every view, so the comparisons must be trusted. If the bounded search does not find it, the assistant redraws changed views three times and tells noise from change, and the question stays open (`rendering.md`).
9. **One new reference view, `leak_rooms`** (twenty-four views): the pair of rooms at a fixed hour. Sponza cannot be a reference view (it sits in a `local` folder only the owner's PC holds); it is judged in game.
10. **Two branches**, the stop point between them (below).

Settled by the assistant and told to the owner: no new library (the probes are written in our shaders, with the ray tracing the engine already requires); the values of the probes are the server's, in `data/lighting.ron`, since they decide whether a player hidden in the dark is seen (protocol version 15); the starting values below are written here and measured in the first branch.

## Branch 1: `step-10-probes`, from `main`

In this order.

1. **Why reference images differ from run to run, bounded.** What is known (`rendering.md`, open questions): the differences come from the passes of sky occlusion whose rays meet thin cut-out surfaces (the fence's wires); with every ray forced opaque the drawings are identical; two builds whose tracing shader differs only by the name of a variable behave one identically, the other not. That points to behaviour the compiler is free to change: a read out of bounds or of something not written, or a hazard. The search tries these, and no more:
   - the synchronisation hazard reported on every frame (the pass of glass and stars reads the depth buffer whose change of layout before the lighting pass is ordered for shaders but not for the depth test): fix it in any case, it is a real defect;
   - GPU-assisted validation of the Vulkan validation layers on the passes that trace rays, for reads out of bounds or uninitialised (`is_drawn_at` in `sky_occlusion.slang`: the tables `cutouts`, `corners`, `vertices`, `materials`, and the texture read with its index);
   - whether a texture still in its fast compression, refined in the background (step 8), can be the one read when a reference view is drawn: the alpha of a cut-out texture near its threshold flips between the two;
   - six drawings in a row of the twenty-three views after each attempt.

   If none of them makes the drawings identical, stop, record what was tried in the open question, and go on; the views that change are then drawn three times before being shown to the owner.
2. **The probe grids.** Nested grids around the camera, each a box of probes on a regular lattice that scrolls by whole cells as the camera moves (a probe keeps its place in the world and its history; the cells uncovered start afresh). Starting values, to measure and tune, in a block `indirect_light` of `data/lighting.ron`:
   - four grids of 24 by 24 probes across and 12 high; spacing 1 m, 3 m, 9 m and 27 m, so 24 m, 72 m, 216 m and 648 m across;
   - beyond the last grid, the sky's light as today (its harmonics), with no bounce;
   - per probe, its irradiance on an octahedral map of 8 by 8 texels and the distance and squared distance of what it sees on one of 16 by 16, each with a border of one texel for filtering, as DDGI;
   - 128 rays per update of a probe, turned randomly at each update;
   - a ceiling of rays per frame (about 500,000 to start), the grids sharing it, the nearest updated most often; the share of each update in a probe's history (DDGI's hysteresis, about 0.97 to start) set so that the light reaches about 90 % of a change in about a second, as decided;
   - probes that stand inside geometry are moved out of it within their cell, or switched off where they cannot be, as DDGI's relocation and classification; a probe that sees no surface within its reach stays at the sky's light.
3. **Lighting what a ray meets.** A probe ray uses the scene of sky occlusion (`acceleration.rs`), cut-out surfaces tested as there, glass left out; it needs what it meets: base colour (from the texture at a coarse level, the material's colour otherwise), normal of the triangle, emissive (read in this branch, lighting through the probes in the second). The surface met is lit by the sun or the moon with their shadow (the cascades where they reach, a shadow ray beyond), by the sky through the probes of the frame before (so light bounces more than once over the frames), never by lamps in this branch. A ray that meets nothing takes the sky's colour in its direction.
4. **Reading the probes.** The lighting pass replaces the sky's ambient light (harmonics times occlusion) by the irradiance of the eight probes around each pixel, weighed by distance, by the visibility test of their distance maps (Chebyshev, as DDGI) and by the surface's normal, with a small shift of the point along the normal and towards the camera against leaks; blended from one grid to the next where they overlap. The same for foliage seen from behind and for the dirt of glass (forward pass). The material's occlusion map still multiplies it.
5. **Short sky occlusion.** `sky_occlusion.max_distance` down to about 1 m to start, its result multiplying the light of the probes for the detail of contact only. A setting to turn it off and compare (choice A at the stop point).
6. **The test ground:**
   - `leak_rooms`: two rooms side by side sharing one wall 20 cm thick, under the same slab; one open to the sun by a wide bay; the other closed, entered by a door through a bent corridor so that no direct light or view of the sky gets in. Place it where the sun of the reference hour enters the bay;
   - a shutter: a panel that slides over the bay of the lit room and back on a cycle (as the searchlight's rail), so that the reaction of indirect light to an opening is measured without destruction.
7. **Views of the debug panel:** `indirect_light` (the light of the probes alone, without the material's colour), `probes` (each probe drawn as a small sphere lit by its irradiance, those switched off marked, the grids told apart, as Unreal's visualisations); the counts of probes, rays and updates in the panel.
8. **Measures**, in the panel, the flight reports and beside `--stability`:
   - time of the probes on the graphics card (rays, update, reading), against the budget of 1 ms, at the fixed hour and at night;
   - video memory of the probes;
   - reaction: the time the light at a fixed point of the lit room takes to reach 90 % of its new value when the shutter opens and when it closes;
   - leak: the brightness of the dark room near the common wall against the middle of the room and against the lit room, at the reference hour and under a low sun; the same seen from 50 m and 150 m away (other grids), for the fairness of a room seen in a scope;
   - the flicker and grain of `--stability` on `room_by_day`, `low_sun_stairs` and `leak_rooms`.
9. **Reference views, reports, documents** (below), then the stop point.

**Owner check at the stop point:** Sponza's galleries and the district's rooms through a day, from morning to night; the pair of rooms and its glow at the foot of the wall; the shutter and how fast the light follows it; the figures against 1 ms; then the decision to go on, adjust or change technique, and the second branch confirmed or re-cut.

## Branch 2: `step-10-bounce-and-reflections`, provisional until the stop point

- Lamps bounce: a ray that meets a surface adds the lamps of the light grid with their shadow (shadow maps where they exist, a shadow ray otherwise; to measure). A mobile lamp's bounce follows it with the probes' reaction.
- Emissive surfaces light through the probes: what a ray meets adds its emissive. The district's lit windows and the gallery's emissive tests show it.
- Blurry reflections read from the probes for the reflections of the sky indoors: a radiance kept per probe or the irradiance in the direction of reflection for rough surfaces, with the sky's cube outdoors; which one is settled at the stop point on the figures of the first branch.
- The district at night under its street lamps, the test ground's room under its wall lamp, the gallery's emissives in a dark corner.

Owner check: the district and the test ground at night; the reflections of shiny surfaces indoors by day.

## Points to watch

- **Reference views and convergence.** The views are drawn from an empty history over a cycle of 16 frames. Probes need more than that to settle: when drawing a reference view, update every probe each frame for a fixed number of frames before the 16 frames of the anti-aliasing, and keep three drawings identical to the pixel.
- **Fairness.** The probes follow each player's camera, so two players looking at one room from different places do not see exactly the same light; the measure from 50 m and 150 m tells how much. The rule that a dark interior stays dark is what is judged.
- **Moving instances** (the targets, the shutter, later characters) are traced whole and block probe rays: a probe near a passing target darkens a little for a moment. To watch, not to fix in this step.
- **The far cascade of shadows** is drawn over four frames; a ray beyond the fine cascades takes a shadow ray instead, to measure against the budget.
- **The planet's ground under the horizon** (decision of 2026-12-20) was kept because there was no indirect light; once probes exist, whether rays that meet nothing below the horizon take it is to show to the owner, not to change silently.
- Frame time: the flights of the district at the fixed hour and at 22:00 are compared with `docs/reports/step-9-district-shadow-fixes.txt` and `step-9-district-night-shadow-fixes.txt`.

## Checks of the coding conversation

- The checks of `CLAUDE.md`.
- Headless tests: the grids scroll by whole cells and keep the probes that stay; a probe inside a wall is moved out or switched off; the octahedral mapping and its borders, CPU twins of the shader functions as for `cascades.rs`; the weighing of the eight probes by visibility (a probe behind a wall weighs nothing); the share of rays among the grids within the ceiling; the reaction of the history to a change within its time; the new values read and refused out of range by field; clients of protocol 14 refused.
- GPU tests ignored on CI, run on the owner's PC: a closed box stays black inside under the sun; a box with an opening lights inside; the shutter's reaction within its time.
- The twenty-four reference views drawn; the views that changed shown to the owner; `leak_rooms` validated by name with the rest.

## Documents to update in the branch

- `docs/decisions.md`: what the search for differences from run to run found or not; the values the probes keep after measurement.
- `docs/domains/rendering.md`: the decisions built, the status with its figures, the open questions on reference images, on dark rooms and on the prototype answered or updated.
- `docs/domains/world.md`: the pair of rooms and the shutter of the test ground; the rule of walls at least 10 cm thick.
- `docs/domains/editor.md`: the rule of walls for artists, until the editor can warn about single planes.
- `docs/domains/networking.md`: protocol version 15.
- `docs/roadmap.md`: the status of step 10.
- `data/lighting.ron` and `data/reference_views.ron`: the new values and the view, commented as the others.

## Where the code is

- `crates/coriolis_render/src/acceleration.rs`: the scene rays meet, one bottom-level structure per mesh, a top-level one per frame around an anchor near the camera; cut-out surfaces as non-opaque instances.
- `crates/coriolis_render/shaders/sky_occlusion.slang`, `src/sky_occlusion.rs`: tracing through cut-outs (`is_drawn_at`, `meets_something`), the history, the blur and the upsample.
- `crates/coriolis_render/shaders/lighting.slang`, `deferred.slang`, `src/shading.rs`: the lighting pass, where the sky's harmonics give ambient light today.
- `crates/coriolis_render/shaders/harmonics.slang`, `sky.slang`, `atmosphere.slang`, `src/sky.rs`: the sky's light and its cube.
- `crates/coriolis_render/shaders/shadow.slang`, `src/cascades.rs`: the cascades a probe ray reads.
- `crates/coriolis_render/shaders/light_grid.slang`, `lights.slang`, `light_shadows.slang`: the lamps, for the second branch.
- `crates/coriolis_render/src/transparency.rs`: the forward pass of glass.
- `crates/coriolis_sim/src/lighting.rs` and `data/lighting.ron`: the server's values, validated by field.
- `crates/coriolis_net/src/packet.rs`: `PROTOCOL_VERSION`.
- `crates/coriolis_samples/src/test_ground.rs`: the test ground, its room, the searchlight's rail.
- `crates/coriolis_client/src/reference/`: the reference images and `--stability`.
