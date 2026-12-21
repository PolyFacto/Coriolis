# Step 9 — Shadow fixes, flicker and grain (hand-off)

Prepared with the owner on 2026-12-21, after the fourth branch of step 9 (`step-9-temporal-aa`, pull request #52) was merged with defects the owner saw in game. Every answer below was validated by the owner, one question at a time; the coding conversation still asks for an explicit go-ahead before writing code.

Read first: `CLAUDE.md`, `docs/roadmap.md`, this file, `docs/domains/rendering.md` (decisions of step 9, open questions on shadows, sky occlusion and the temporal anti-aliasing, status of the fourth branch), `docs/decisions.md` (2026-12-20 and 2026-12-21 entries on shadows, sky occlusion and the temporal anti-aliasing), `docs/plans/step-9-direct-light.md`.

At the end of this branch, and only then, the owner judges the whole of step 9 in game and validates its reference views by name.

## What the owner saw (in game, 2026-12-21)

1. Shadows of a low sun: large teeth along the edges of shadows and diagonal stripes of acne on lit ground, which slide as the hour moves.
2. With the anti-aliasing on, the stripes flicker under a still camera; with F7 they stop.
3. The grain of sky occlusion in rooms (blotches), worse while the camera moves.
4. Very dark interiors, which make all of the above stand out.

The owner's goal: shadows clean at every hour, no flicker, rooms without grain still and in motion, with Unreal as the reference of quality.

## What the assistant measured (on `main` at `da3f615`)

The twenty-one views drawn on the owner's PC: none identical to its reference, as expected (the references predate step 9).

- **No view watches the defect.** The views at 13:42 have a sun 46 degrees high and show clean shadows. Only `dawn` has a low sun: diagonal stripes on lit roofs and fine teeth along the shadows of the pavements. No view shows the test ground under a low sun, where the owner saw it.
- **Cause of the stripes** (`shaders/shadow.slang`, `cascade_visibility`): the 16 comparisons of the disc reach up to about 3 texels around the point (`filter_radius` 2 plus the bilinear texel), but all are compared with the depth of the point itself, as if the ground faced the light. Under a sun 10 degrees high the depth of flat ground towards the light changes by about 5.7 texels per texel across the map, about 17 texels at 3 texels away; the constant `depth_bias` (1 texel) and `normal_bias` (1.5 texels along the normal, about 8.6 texels of clearance at that angle) cover at most about 9. The outer comparisons fall under the ground: stripes along the rows of texels. Neither bias grows as the sun goes down, unlike Unreal's. The shadow casting pipeline uses no rasteriser depth bias.
- **Cause of the teeth**: under a grazing sun a texel of the map stretches on the ground by 1 / sin(elevation), about 6 times at 10 degrees. Estimated texels of the fine cascades at 2048 with the game's 60-degree vertical field of view: about 4 mm, 1.3 cm, 4 cm and 12 cm, so about 7.5 cm along the light for the second cascade. On the owner's last screenshot the teeth continue the stripes; on the first, they are the staircase of the map itself, enlarged. The cascades are already snapped to their texels (`cascades.rs`), so they do not swim when the camera moves.
- **Flicker**: the reference images accumulate 16 still frames, so they cannot show it, and nothing measures it. Each striped pixel switches between lit and shadowed from frame to frame as the disc turns; the history mixes each new frame at 10 % (`current_frame_weight`; Unreal 4 %), and about a tenth of the swing stays visible. Removing the acne removes most of it.
- **Grain of sky occlusion**: brightened 6 times, `room` and `room_by_day` keep cloud-like blotches 20 to 60 pixels wide on their walls even in the still references. The blotches are wider than the 3 by 3 neighbourhood the anti-aliasing uses to tell noise from detail, so in motion it keeps them as detail. Unreal's Distance Field Ambient Occlusion keeps a history of its own for this.
- **Dark interiors**: inside `room_by_day` the mean is 8 of 255, 31 % of pixels under 5; `room` 5 of 255, 53 % under 5. No light bounces until the probes, and the eye brightens by 2 stops at most.

The contact sheets and crops of this measurement were left in the scratchpad of the preparation conversation; they are cheap to make again from `reports/reference-images/`.

## Settled with the owner on 2026-12-21

1. **Shadows of the sun: repair the cascades, as Unreal's Cascaded Shadow Maps** (the owner's choice A). Ray-traced shadows of the sun near the camera, using the acceleration structure of sky occlusion, are kept in reserve if teeth remain once the cascades are repaired; they would be a new decision, asked again. Virtual shadow maps are out of scope.
2. **Measure first.** Two new reference views of the test ground under a low sun, and a measure of flicker and of grain, still and in motion, run on the owner's PC beside the reference images (below).
3. **Temporal anti-aliasing on still pixels**: each new frame weighs 10 % where the pixel moves, as today, and its share goes down to 4 % as the pixel stays still, over about 15 to 20 frames. A value of the server in `data/lighting.ron`, 4 % to start, tuned on the measure.
4. **Sky occlusion gets a history of its own**, accumulated before the blur. 4 rays per pixel stay; 8 only if the measure still shows blotches (about 0.15 ms more).
5. **Interiors stay dark until the probes of indirect light**: neither a floor of sky occlusion (Unreal's Min Occlusion) nor a bounce of light by ray tracing (see `docs/decisions.md`, 2026-12-21).
6. **One branch, `step-9-shadow-fixes`, from `main`**, built in the main conversation without agents: the steps follow one another and are measured one after the other.

## Deliverable, in this order

1. **Measure.**
   - Two views in `data/reference_views.ron` (twenty-three views), names and places as starting proposals: `low_sun_ground`, the tiled ground of the test ground and the shadow of a block or wall under a sun about 8 degrees high (the owner's screenshots); `low_sun_stairs`, the stairs of the sample models against a grazing sun (teeth on diagonal edges). Pick the date and hour that give the elevation from `celestial.rs` at the test ground's latitude.
   - A measure beside `--reference-images` (for instance `--stability`), its report under `reports/`:
     - still camera: once the picture has settled, 64 more frames; the share of pixels whose value changes from one frame to the next by more than a few levels (for instance 2 and 8 of 255), mean and worst, with the anti-aliasing on and off, on `low_sun_ground`, `low_sun_stairs`, `dawn`, `room_by_day` and `fence`;
     - in motion: a short slow camera move through the room of `room_by_day` and over the ground of `low_sun_ground`; for each frame, the grain of flat surfaces as the deviation of the picture from its own blur over 17 by 17 pixels (the measure used in preparation: 1.19 in `room_by_day` and 0.92 in `room`, still), mean and worst over the move.
   - Record the starting figures before changing anything.
2. **Acne and teeth.**
   - Each comparison of the disc is made against the plane of the receiving surface (receiver plane depth bias): the gradient of light-space depth over the map, worked out from the G-buffer's normal in the cascade's basis, added for each tap's offset, held to a maximum slope near grazing.
   - The biases grow as the light grazes the surface, as Unreal's: the normal bias with the sine of the angle between the normal and the light, the depth bias with its slope.
   - The turn of the disc without the diagonal structure of interleaved gradient noise, keeping the turn from frame to frame of the cycle (decision of 2026-12-21); the CPU twin in `cascades.rs` and its tests follow.
   - The same for the shadows of point and spot lights, which use the same disc.
   - Measure.
3. **If teeth remain**: a wider `filter_radius` first; the fine cascades at 4096 only with the owner's agreement (192 MiB more video memory: four layers of 32 bits go from 64 to 256 MiB). If neither is enough, come back to the owner with ray-traced shadows of the sun (point 1 above).
4. **Still pixels at 4 %.** A count of frames a pixel has stayed still, kept in the history; the share of the new frame goes from `current_frame_weight` towards the new value (name to propose, for instance `still_frame_weight`, 0.04) as it grows, and back at once when the pixel moves or the history is rejected. Check again that a shadow passing over a still floor leaves no trail (the GPU test of the swinging pillar, within 12 levels after 4 frames). A new value of the server: protocol version 14 (`networking.md`). Measure.
5. **The history of sky occlusion.** At the half resolution of the traced image, before the blur: the previous result is reprojected by the motion of the picture pixel each traced pixel stands on, kept only where the surface is the same (depth within a share of its distance, normal within an angle), and mixed with the new rays over a number of frames (about 16 to start, a quarter of a second at 60 frames a second, matching the cycle of 16 the rays turn over); a surface just uncovered starts afresh. Not held to the values around it, since occlusion changes slowly by nature. The blur then smooths an already clean result; tune its radius again. Values of the server in the `sky_occlusion` block. Then 8 rays only if the measure asks. Measure.
6. **Reference views, reports, documents** (below), then the owner's judgement in game.

## Points to watch

- The reference views draw one cycle of 16 frames from an empty history. With new frames weighing down to 4 % and a history of sky occlusion, 16 frames may not settle the picture: check, and draw more frames per view if needed, keeping three drawings identical to the pixel.
- The history of sky occlusion lags when the sky a surface sees changes at once (a door opened, later a wall destroyed): about a quarter of a second of fade. Told to the owner, accepted with the plan.
- The renderer's run-to-run differences of a few pixels (open question of `rendering.md`) may show in the new measure; tell them apart from flicker.
- Frame time: the flights of the district at the fixed hour and at 22:00 are compared with `docs/reports/step-9-district-temporal-aa.txt` and `step-9-district-night-temporal-aa.txt`.

## Checks of the coding conversation

- The checks of `CLAUDE.md`.
- Headless tests: the depth of a tap against a sloped plane under a grazing light never self-shadows within the disc; the biases grow with the angle and match at normal incidence the values of today; the new noise spreads its turns evenly over the cycle; the share of a still pixel's new frame falls to its floor and returns at once on motion or rejection; the history of sky occlusion kept on the same surface, dropped on a jump of depth or normal, starting afresh where uncovered; the new values read and refused out of range by field; clients of protocol 13 refused.
- The GPU tests ignored on CI, run on the owner's PC, including the swinging pillar.
- The measure before and after each step, its figures in the final report.
- The twenty-three reference views drawn; the views that changed shown to the owner.
- The owner's judgement in game: a low sun scrolled through the hours on the test ground and the district, F7 to compare, rooms walked through; then the whole of step 9 and its twenty-three views validated by name.

## Documents to update in the branch

- `docs/decisions.md`: the receiver plane and the biases growing with the angle, the share of still pixels, the history of sky occlusion, the measure of stability, the two views.
- `docs/domains/rendering.md`: the open questions on acne, teeth, flicker and grain answered or updated; the status of the branch with its figures.
- `docs/domains/networking.md`: protocol version 14.
- `docs/roadmap.md`: the status of step 9.
- `data/lighting.ron` and `data/reference_views.ron`: the new values and views, commented as the others.

## Where the code is

- `crates/coriolis_render/shaders/shadow.slang`: `cascade_visibility` (the disc, the biases), `cascade_shadow` (the turn), `contact_shadow`.
- `crates/coriolis_render/shaders/sampling.slang`: `gradient_noise`, `temporal_noise`, `temporal_rank`.
- `crates/coriolis_render/src/cascades.rs`: the CPU twin of the filter and the noise, the fitting and snapping of cascades, `ShadowSettings`; `src/shadow.rs`: the shadow uniforms (`biases`, `cascade_texels`).
- `crates/coriolis_render/shaders/light_shadows.slang`, `lights.slang`: the shadows of point and spot lights.
- `crates/coriolis_render/shaders/temporal_aa.slang`, `src/temporal_aa.rs`, `src/temporal.rs`: the resolve, the history and its variance.
- `crates/coriolis_render/shaders/sky_occlusion.slang`, `src/sky_occlusion.rs`: trace, blur and upsample passes.
- `crates/coriolis_sim/src/lighting.rs` and `data/lighting.ron`: the server's values, validated by field.
- `crates/coriolis_client/src/reference/`: the reference images, where the measure of stability belongs.
