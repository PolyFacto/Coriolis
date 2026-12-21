# Step 9 — Direct light

Hand-off for the coding conversations that build step 9. Prepared with the owner on 2026-12-20. Read `CLAUDE.md`, `docs/roadmap.md`, `docs/domains/rendering.md`, `docs/domains/networking.md`, `docs/domains/editor.md`, `docs/domains/core.md` and this file, then ask the owner for an explicit go-ahead before writing code.

Since step 8 the picture is lit by one fixed sun without shadows and by a provisional sky gradient used as ambient light and reflection, in an arbitrary scale, and brought to the window by a plain clamp. This step gives the engine its direct light: a world clock kept by the server, a computed atmosphere with the sun, the moon and the stars placed by astronomy, light in physical units, exposure and tone mapping, bloom, cascaded shadows of the sun and the moon, sky occlusion by ray tracing, point and spot lights with shadows, and the temporal anti-aliasing. The provisional sky and the clamp are removed.

**The engine offers mechanisms, the game decides.** How the hour of a raid is chosen and how fast it runs (Tarkov ties it to the real clock, about seven times faster), what a flashlight is and when a lamp is lit, are rules of the game's repository. The engine offers a clock, lights fixed or moving, and a way to mark a light whose shadow matters; the sample scenes set them with test values. Nothing in this step knows about a character holding a light (the owner's correction of 2026-12-20).

## Deliverable

Four branches, in this order, each ending with a check by the owner in game.

1. `step-9-sky-and-exposure`:
   - the world clock: kept by the server, sent to every client, set by the game through code; test values in `data/server.ron` for the sample scenes; a development key that scrolls the hour;
   - the computed atmosphere, as Unreal's Sky Atmosphere, in physical units; the sky as ambient light and reflection follows it; the provisional sky gradient of step 8 is removed;
   - the sun and the moon placed by astronomy from the latitude and the north of the map and the date and hour of the clock; the moon textured, lit according to its phase; the stars of a real catalogue;
   - exposure in two stages, Unreal's filmic tone mapping, the Standard bloom without threshold; the plain clamp is removed and the provisional 1000 nits of a glTF emissive are set with the owner;
   - Sponza in a `local` folder of the content;
   - four new reference views on the district (dawn, dusk, night, a room by day); a new reference report of both district flights.

   Owner check: scroll a whole day, from night to night, on the district and on Sponza: the colour of the sky, dawn and dusk, the moon and its phase, the stars, the exposure that adapts within its range, the emissive of the gallery and its bloom.
2. `step-9-sun-shadows`:
   - shadows of the sun and of the moon: four fine cascades up to about 150 m and one coarse far cascade over the sight lines of the map, about 1 km;
   - contact shadows;
   - sky occlusion by ray tracing, so that interiors stay dark;
   - the `shadow_cascades` view mode; a new reference report.

   Owner check: shadows to the end of the avenue, the rooms of the district and the galleries of Sponza through a day.
3. `step-9-lights`:
   - point lights and spot lights in physical units, declared on a map or in the settings of a model, overridden by a placed object;
   - immobile and mobile lights, all computed in real time; the `priority` mark; two reserves of shadows; the shadows of the scenery of immobile lights kept in memory;
   - the `light_complexity` view mode; a moving spot light marked as priority on the test ground; the street lamps of the district lit at night; a new reference report.

   Owner check: the moving spot light and its shadows; the district at night under its lamps; the figures of the shadow budget in the panel.
4. `step-9-temporal-aa`:
   - our temporal anti-aliasing, sharp in motion at the price of a slight shimmer;
   - a development key that turns it off, to compare;
   - a new reference report.

   Owner check: the dithered fade between levels of detail without grain, the sky occlusion smoothed, fine detail (fences, leaves, the stairs) with and without.

## Settled with the owner on 2026-12-20

Every name of a file, field or folder below is a starting proposal; every number is a starting value the owner tunes.

### The world clock

- The server keeps the date and the hour of the world and a speed: how many hours of the world pass in one real hour. It sends them to every client on connection and whenever they change; each client advances its sky smoothly between two messages. All players see the same sky; a client never sets the hour.
- The game sets the clock through code, at the start of a raid and whenever it wants during one. The engine knows no rule.
- For the sample scenes only, `data/server.ron` holds test values, read again when saved: the date and hour to start from, the speed (for instance 12, a whole day in two real hours), and whether the clock is frozen, to judge a light that does not move. The game's repository replaces them by its own rule.
- A development key scrolls the hour forward and back (for instance a key held with the mouse wheel). The client asks; the server accepts only when development requests are allowed, as for F2 today (`allow_development_requests`): the server inside the client, or a server started for development. A player can never touch the hour.

### Sky, sun, moon and stars

- The sky is computed as Unreal's Sky Atmosphere: the scattering of light in air (Rayleigh and Mie) and ozone give the blue of the day, the orange of dusk, the haze at the horizon. Nothing is painted.
- Light is in physical units, as Unreal's: the sun about 100,000 lux at noon, the full moon about 0.2 lux, a moonless night lit by the stars about 0.001 lux. The sun and the moon go through the atmosphere, so they redden near the horizon.
- The sky lights the scene and is reflected by it as the sky gradient was, Unreal's Sky Light captured in real time: its ambient light and its prefiltered reflection follow the sky whenever the hour changes.
- **The course of the sun and the moon is astronomical.** A map declares its latitude and where its north is; the clock gives the date and the hour. The engine works out the true position of the sun and of the moon, and the phase of the moon follows the date. A map in Europe in winter gets a low sun and short days; a full moon night and a moonless night are two different moods of play, with nothing more to do. The game may change the date from one raid to the next. The latitudes and dates of the sample scenes are test values.
- **The moon** is a real lunar texture (NASA's maps, in principle free of rights), lit according to its phase, reddened near the horizon.
- **The stars** come from a real catalogue of about 9,000 stars visible to the naked eye, with their brightness and colour, a few hundred kilobytes; they turn through the night around the pole of the map's latitude, and show more or less according to exposure and haze.
- The licences of the lunar texture and of the catalogue are checked before they enter the repository, which is public, and written in a credits file beside them. If a licence is unclear, stop and ask the owner.
- Not in this step: the Milky Way, clouds (with the weather), fog beyond the haze of the atmosphere.

### Exposure, tone mapping and bloom

Already decided at the questionnaire: exposure adapts within a limited range; a dark interior seen from outside stays dark and night stays night; it is the same for every player and cannot be turned off; how dark night is remains a setting the owner tunes.

- **Exposure in two stages:**
  - a base that follows the sky: exposure goes down with the light of the day, but makes up only part of the night. One setting, the darkness of night, says how much brightness night keeps, as a "day for night" in film: one sees, but it is dark and bluish;
  - the adaptation of the eye around that base: about ±2 stops (four times brighter or darker), measured on the picture as Unreal's histogram, faster towards light than towards dark, as Unreal's Speed Up and Speed Down. Entering a dark room, the eye gets used to it a little, but the room stays dark.
- **Tone mapping**: Unreal's filmic curve (the approximation of ACES). It gives the nits of emissive their meaning on screen: the provisional value of 1000 nits for a glTF emissive of 1 is set again with the owner on the gallery.
- **Bloom**: Unreal's Standard bloom, several blurs of different sizes added around what is bright, without threshold (Unreal's Threshold at -1 in physical units): everything bright spreads a little, in proportion to its brightness. An intensity and the sizes of the blurs. The Convolution bloom and its drawn star shapes belong to the lens effects, later with post-process volumes.
- These values are in a data file read again when saved, and **the server imposes them on every client**, as the movement values, so that nobody sees better than the others.

### Shadows of the sun and the moon

- Cascaded shadows, as Unreal's Cascaded Shadow Maps, completed by contact shadows for small detail, as the Contact Shadow Length of a Directional Light. The moon uses the same shadows at night.
- **How far shadows reach is a matter of fairness**: Unreal stops at about 200 m by default and everything beyond is lit. A player hidden in the shadow of a building at 400 m would stand in full light in a scope. So: four fine cascades up to about 150 m, and one coarse far cascade over the sight lines of the map, about 1 km, drawn less often. It is too coarse for the shadow of a branch, but a building, a wall or a hedge casts its shadow at any distance, the role of Unreal's Far Shadow Cascades. If measurements show it is not enough, a finer technique is considered, for instance ray-traced shadows in the distance.
- Distances and resolutions are starting values in a file. Quality settings change only the resolution, never the distance nor what casts a shadow: everybody sees the same shadows.

### Sky occlusion until indirect light

- Until the probes of indirect light, the computed sky would light every surface as if it stood outside: a closed room of the district as bright as a street by day, against the rule that a dark interior stays dark.
- Each pixel casts a few rays by hardware ray tracing to know how much of the sky it actually sees, in the role of Unreal's Distance Field Ambient Occlusion. A room gets the sky through its windows and darkens towards its back; a covered passage is dark. The result is somewhat noisy until the temporal anti-aliasing of branch 4 smooths it.
- It is not light that bounces: the patch of sun on the floor does not light the room yet; that is the work of the probes. The scene built for ray tracing here is what the probes will use.

### Lights

- Two kinds, as in Unreal: the **point light** (a bulb) and the **spot light** (a lamp pointed somewhere). Their values are Unreal's in physical units: intensity in **lumens** (a house bulb about 800 lm), a colour or a **temperature in kelvins**, the **attenuation radius**, the inner and outer cone angles of a spot, and whether it casts a shadow. IES profiles and rect lights come later.
- **Where a light is declared:**
  - on a map, as a light actor placed by hand, one file per light in the map's folder, as placed objects;
  - in the settings file of a model, placed relative to it, as a Blueprint holding a mesh and a spot light: every copy of a street lamp brings its light;
  - a placed object can switch off or change the light of its model, as overriding a component of one instance in Unreal.
- **Immobile and mobile, all in real time.** Nothing is baked: there is no lightmap of any kind (decided on 2026-12-17). Unreal's Static is never meant here; the files and documents say immobile and mobile.
  - An immobile light does not move but can be switched on and off and change intensity. The shadow the scenery casts from it is kept in memory during play and drawn again only when something changes; nothing is written to disk, nothing is prepared ahead.
  - A mobile light is moved by the game, and its shadow is drawn every frame.
- Switching a light on or off is a value the engine offers. In the district, the street lamps are lit when the sun goes below the horizon: logic of the sample scene, not of the engine.
- **The priority mark**: a light marked as priority always keeps its shadow, whatever the budget. The game will mark its flashlights, whose shadows are game information (decided at the questionnaire).
- **Shadow budget**, two reserves: priority lights always cast a shadow, up to 16 visible at once; of the other lights the 8 nearest cast a shadow and the next ones light without. Starting values in a file. Quality settings change only the resolution of these shadows, never their number.
- To check without any character, the test ground gets a spot light marked as priority that moves by itself, on a rail along the firing lane as the moving targets, or turning as a searchlight.
- Muzzle flashes, which light without casting shadows, come later with effects and particles.

### Temporal anti-aliasing

- Our own, as decided at the questionnaire: sharp in motion at the price of a slight shimmer. The dithered cross-fade of levels of detail, fine vegetation, the sky occlusion and later the volumetric fog rely on it. It is the only anti-aliasing of this step.
- No FXAA, SMAA or MSAA as a player option: MSAA does not suit the deferred renderer, and what relies on accumulation would flicker without it. DLSS, FSR and XeSS come later, as options on top; they are temporal too.
- A development key turns it off, to compare with and without. It is not a player option.

### Reference images

- The twelve present views are drawn at one fixed hour, an afternoon close to today's sun, and keep watching what they watch (levels of detail, materials, glass).
- Four new views of the district: dawn with a grazing sun; dusk, its orange sky and the street lamps lit (from branch 3); night under the moon; a room by day, for sky occlusion and exposure. Sixteen views.
- Each view carries its date and hour in `data/reference_views.ron`; the latitude is the map's.
- Almost every view changes in each branch (sky, exposure, shadows, smoothing): the owner validates them by name, as in step 8.

### The scene to judge on

- The district: the avenue of 300 m for the far cascade, its rooms for sky occlusion, its street lamps at night, its flights.
- **Sponza**, the courtyard of Crytek in the glTF version Khronos publishes beside the calibration models of step 8 (`glTF-Sample-Assets/Models/Sponza`, about 29 MB): the best known lighting test scene, open to the sky, covered galleries, drapes, long shadows; its look is published by every engine. **Its licence is Crytek's "Cryengine Limited License Agreement", not a free licence**: it never enters this public repository. The owner downloads it into `content/local/`, as the Flight Helmet; a placed object in a `local` folder of the map places it when it is there. It has no reference view, and stands out of sight of every reference view. The owner judges it in game against published pictures.

### Out of the step

Indirect light and its probes; clouds and their shadows; volumetric fog; the Milky Way; reflections of nearby objects beyond the sky; IES profiles and rect lights; light functions; muzzle flashes; depth of field, motion blur and lens effects; post-process volumes; DLSS, FSR and XeSS; output to HDR displays; how the game chooses the hour of a raid.

## Technical choices

These are proposals for the coding conversation; it may change them, and says so in its report, as long as what the owner sees stays as settled above.

### Clock and protocol

- The clock lives in the server's library and its state (date, hour at a given server step, speed, frozen) travels to clients reliably, on connection and on change, with the server step it refers to, so that a client works out the hour of any frame. Protocol version 9.
- The lighting values (exposure, bloom, shadow distances, shadow budget) are a fifth set of tuning values (`TuningRecord`), `data/lighting.ron`, followed by the server while it runs and sent to its clients as the visibility values are. Shadow resolutions are a quality value of the client (`data/client.ron`).
- The request to scroll the hour is a development request, refused unless `allow_development_requests` is set.
- The game's seam: a function of the server's library sets the clock; the sample scenes call it with the values of `data/server.ron`.

### Astronomy

- The positions of the sun and the moon from the date, hour, latitude and north, by the usual low-precision formulas (a fraction of a degree is enough), written in `coriolis_core` or `coriolis_sim` and tested headless; no dependency. The phase of the moon from the angle between the sun and the moon. The hour of the clock is the local solar time of the map, so noon is the sun's highest; time zones are the game's affair.
- Where the map's latitude and north are written: a settings file of the map beside its folder, `content/maps/<map>.ron`, as Unreal's World Settings; the generated scenes have one too. To settle while coding.

### Atmosphere

- Sébastien Hillaire's model (2020), the one Unreal's Sky Atmosphere uses: lookup tables of transmittance and multiple scattering, a sky-view table drawn each frame or when the hour moves, and the aerial perspective over distance. The values of the atmosphere (Rayleigh, Mie, ozone, planet radius) are Earth's, in a data file.
- The sky's irradiance (spherical harmonics) and its prefiltered cube are made again from the computed sky when the hour moves, on the graphics card, in place of the gradient made on the processor at launch. The shading of materials does not change: only the source does.
- The stars and the moon are drawn into the sky behind the atmosphere and dimmed by it; the moon's disc, its lit part and its light are coherent with its phase.

### Exposure, tone mapping and bloom

- A histogram of the picture's luminance on the graphics card, as Unreal's; the eye's adaptation moves at Speed Up / Speed Down and is clamped around the base. The base comes from the illuminance of the sky and the sun on a horizontal surface, with the darkness of night as a floor. The pass that brings the picture to the window applies exposure, bloom and the filmic curve, then writes to the window.
- `PROVISIONAL_SCREEN_NITS` and its clamp go; `GLTF_EMISSIVE_NITS` is set with the owner.
- The panel shows the exposure in EV100, the base and the adaptation, so the owner can tune.

### Shadows

- The shadow views are drawn through the cluster pipeline (task and mesh shaders, culling per view), depth only, into an array of cascades. Cascades snap to texels so they do not shimmer when the camera moves. The far cascade is drawn every few frames. Filtering by percentage-closer filtering with a fixed kernel; softness with the distance to the occluder is not in this step.
- Which level of detail a shadow view draws: the one the camera chooses for the object, so that an object does not shadow itself with a different shape; to verify on the LOD alley.
- Contact shadows: a short march in the depth of the picture towards the light, as Unreal's.
- Sky occlusion: acceleration structures of the scene (one per mesh at a chosen level of detail, one for the placed objects, updated for moving ones), `VK_KHR_acceleration_structure` and `VK_KHR_ray_query` in the lighting pass. The renderer now requires them, which every card it accepts already has (hardware ray tracing is required). A card without them is refused at launch with a message, as for mesh shaders. Measure building the structures for the district and their memory.

### Lights

- Light culling in a grid over the picture (clustered by depth), read by the lighting pass; the `light_complexity` view counts the lights of each pixel, as Unreal's.
- Shadows of spot lights in an atlas, of point lights in cube maps; the reserves fill the priority lights first, by distance, then the nearest others. For an immobile light, the depth of the scenery is kept and the moving objects are drawn over a copy each frame.
- A light declared in a model's settings file is a list `lights`; a placed object overrides one by its index or name; a light placed on a map is a file of the map's folder with `light:` instead of `model:`. The district's street lamp (generated) gets its light through the same record from `coriolis_samples`.
- The renderer takes lights as a list sent each frame for mobile ones and once for immobile ones, as objects are today.

### Temporal anti-aliasing

- A sub-pixel jitter of the projection (Halton sequence), motion vectors for moving objects and for the camera, the history reprojected and clamped in the neighbourhood of colour, a light sharpening. The dithered fade and the sky occlusion use the jitter's frame index.
- Reference images: each view is drawn a fixed number of frames in a row from an empty history with the same sequence, so that two drawings are identical to the pixel.

### Fourth branch: answers of the owner (2026-12-21)

Asked at the start of the coding conversation of `step-9-temporal-aa`, from `main` once the second and third branches were merged (pull requests #50 and #51). The owner judges the whole of step 9 at the end of this branch; the defects listed in the open questions of `rendering.md` (acne and teeth on the edges of shadows, dark interiors) are fixed after it, and the grain of sky occlusion too unless the anti-aliasing removes it by itself.

1. **What changes from frame to frame under the anti-aliasing**: the disc of the shadow filter (already decided), the dither of the fade between levels of detail, the rays of sky occlusion (each pixel casts other rays in each frame, the blur kept over them, as Unreal keeps its denoisers under its TAA) and the march of contact shadows. This replaces the decision of 2026-12-20 that the rays of a pixel stay the same from frame to frame. Turned off with F7, they stand still again.
2. **The values of the anti-aliasing are the server's**, as exposure and bloom: the weight of the history, the sharpening and how far the history may stray from the colours around a pixel decide how clearly a distant player shows when moving. A section `temporal_aa` of `data/lighting.ron`, followed when saved; protocol version 13.
3. **Native resolution only**: no internal resolution below the screen's (Unreal's Screen Percentage); reconstruction from a lower resolution comes with DLSS, FSR and XeSS.
4. **Fine detail to judge on**: a wire fence generated by code by the firing lane, wires of about 3 mm as geometry, and cables stretched between poles against the sky; a reference view `fence` looking along it (twenty-one views).
5. **F7** turns the anti-aliasing off and on, a development key with a mention on screen; a view mode `motion_vectors`, as Unreal's velocity view, colours each pixel by how it moved since the previous frame.

## Build order

First branch:

1. The clock in the server, the protocol, the test values and the development key.
2. Astronomy and its tests; the map's latitude and north.
3. The atmosphere, the sky as ambient and reflection; the provisional sky removed from code, `data/client.ron` and the documents.
4. The moon and the stars, their licences.
5. Exposure, tone mapping, bloom; `data/lighting.ron` sent by the server; the emissive in nits set with the owner.
6. Sponza in `local`; the four new reference views; the reports.

Second branch: the cascades through the cluster pipeline; the far cascade; contact shadows; the acceleration structures and sky occlusion; the `shadow_cascades` view; the reports.

Third branch: the records of lights (map, model, placed object); light culling and the `light_complexity` view; spot and point shadows, the reserves and the cache; the moving spot on the test ground; the street lamps of the district; the dusk view gets its lamps; the reports.

Fourth branch: jitter, motion vectors, history; the development key; reference images drawn deterministically; the reports.

Update `docs/domains/rendering.md`, `networking.md`, `editor.md`, `core.md`, `docs/decisions.md` for anything decided while coding, and the roadmap, in the same change as the code.

## Headless tests

- Clock: the hour advances at its speed, stops when frozen, wraps past midnight to the next date; a client's hour agrees with the server's at any step; the development request is refused when not allowed and accepted otherwise; values out of range in `data/server.ron` are refused with the name of the field; clients of protocols 1 to 8 are refused.
- Astronomy: the sun at its highest at noon; its height at the equinox and the solstices at a few latitudes against published values; sunrise and sunset; the moon's phase on known dates of full and new moon; the north of the map turning everything.
- Atmosphere: the sky bluer up than at the horizon by day, redder at the horizon at sunset, black with the sun far below; transmittance between 0 and 1 and lower through more air; the light of the sky continuous as the sun goes down.
- Exposure: the base follows the illuminance and keeps night darker by the darkness setting; the adaptation stays within ±2 stops of the base and moves at its speeds; the filmic curve monotonic, black to black.
- Lighting values: read, checked, sent to clients, followed when saved, as the visibility values.
- Shadows: cascades cover the view up to their distances without a gap; a texel-snapped cascade does not move when the camera moves less than a texel.
- Lights: the records read and validated (negative lumens, a cone angle out of range, an unknown override refused with the name of the field); the reserves of shadows (priority first up to its limit, then the nearest others); the light grid keeps every light that touches a cell.
- Temporal anti-aliasing: the jitter sequence, the reprojection of a still picture identical to itself.
- Reference images: sixteen views, each with its date and hour; two drawings identical.
- Every test of the previous steps keeps passing.

What only the owner's machine can check: everything on screen.

## Benchmarks

- Flight reports of the district after each branch, against those of step 8 (`docs/reports/step-8-district-glass.txt` and its on-foot report): frame time first, video memory (cascades, acceleration structures, history). The target is 60 fps at 1080p on an RTX 3060 class card, which the owner's RTX 4070 Ti outruns about twice: report the frame time against that.
- Building the acceleration structures of the district, and drawing the shadows of the 24 lights of the reserves.
- The flights replay at a fixed hour, so that their reports stay comparable.

## Risks

- **Size of the step.** Branch 2 brings both cascaded shadows and the first ray tracing; if a branch grows beyond one conversation, stop once its owner check can be made and say what is left.
- **Reference images.** Every view changes in every branch; within a branch they must stay identical from run to run, which the temporal anti-aliasing and the hour make harder.
- **Shadow acne and peter-panning** on the generated scenery and the imported models; the shadow bias values are tuning values.
- **Levels of detail in shadows**: a shadow drawn with another level than the picture shades the object with itself.
- **Ray tracing with clusters and levels of detail**: the acceleration structures use their own level of each mesh; a wall seen at full detail and traced coarser may leak at its edges.
- **Licences** of the lunar texture and the star catalogue.
- **Sponza's place** on the test ground: out of every reference view.
- **One card only**: everything is checked on the owner's GeForce RTX 4070 Ti.

## Owner check

First branch:

1. Scroll a day on the district: night, dawn, noon, dusk, night; the moon and the stars.
2. The same on Sponza.
3. Enter a room and come out: the adaptation of the eye, within its range.
4. Change the darkness of night and the bloom in the file, save, see it at once.
5. The emissive of the gallery by day and by night; set the nits of a glTF emissive.
6. Validate the changed and new reference views by name.

Second branch:

1. The shadows to the end of the avenue, by morning and evening.
2. The `shadow_cascades` view.
3. The rooms of the district and the galleries of Sponza through a day: dark inside, lit through the openings.

Third branch:

1. The moving spot light and its shadows on the firing lane.
2. The district at dusk and at night under its lamps.
3. The `light_complexity` view and the figures of the shadow budget in the panel.

Fourth branch:

1. The LOD alley: the cross-fade without grain.
2. Fences, leaves and stairs with and without the anti-aliasing, still and moving.
3. The new reference report and views.
