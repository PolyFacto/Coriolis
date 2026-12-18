# Rendering

Everything drawn on screen, and the performance budget it must fit in.

## Requirements

- PBR with albedo, normal and ORM textures, decals, post-process volumes, parallax occlusion mapping.
- Time of day and weather change during a raid: sun, rain, fog, storm, snow. Surfaces get wet; snow covers the map.
- Vegetation is essential: forest and tall grass players can hide in.
- Scopes magnify inside the lens only, not the whole screen.
- Night vision and thermal vision.
- Interiors and exteriors in the same map; long sight lines.
- Optimisation is a first-class concern: texture compression, levels of detail, and Nanite-style geometry where the engine picks detail continuously.
- Ultrawide up to 4K; field of view adjustable within a limited range.
- Target: at least 60 fps at 1080p on an RTX 3060 / RX 6600 class card, 90 fps as the goal, more when possible.

## Decisions

- Vulkan through `ash` 0.38. Its last release dates from April 2024 but the repository was still active in December 2026, and the crates around it (`ash-window`, `gpu-allocator`, `egui-ash-renderer`) all target that version.
- The renderer requires Vulkan 1.3 and uses dynamic rendering. Every card of the target class supports it.
- Depth is reversed with the far plane at infinity, in a 32-bit float buffer, so precision holds over kilometres.
- Positions are sent to the GPU relative to the camera.
- Presentation waits for the display's refresh (no tearing). An uncapped mode for measurements comes with the graphics settings.
- Validation layers are on in development builds when the Vulkan SDK is installed; their messages go to the log.
- Shaders are compiled when the renderer crate is built and embedded in the program.
- Shaders are written in Slang and compiled to SPIR-V with the `slangc` tool.
- A clearly visible default texture is used for any mesh without one.
- The renderer draws debug lines of a plain colour, one pixel wide, hidden by what stands in front of them; at most 8192 per frame. The client uses them for the character's volume seen from the free camera; later debug drawing reuses them.
- Lighting is fully dynamic; nothing is baked. Time and weather are dictated by the server so all players see the same thing.
- ORM is packed as occlusion (R), roughness (G), metallic (B). Normal maps use the OpenGL convention, as Blender and glTF do; import has an option to flip the green channel.
- One standard material first, with tiling, triplanar projection, parallax occlusion mapping, vertex-painted blending, and wetness and snow layers driven by weather. A node-based shader editor comes later.
- Both projected decals and mesh decals.
- Vegetation is drawn far enough that a prone player is not exposed at distance.
- Scopes render the scene a second time inside the lens. This is the most expensive single feature and is benchmarked early.
- Thermal vision requires a heat value per surface type and per character.
- Textures are at most 4K. They are converted at import to GPU-compressed formats, with mip levels loaded on demand.
- Levels of detail are generated automatically at import; artists do not author them by hand.
- Rendering is GPU-driven and organised around small clusters of triangles from the start, so that Nanite-style continuous detail can be introduced later without a rewrite. It starts with automatic discrete LODs; the cluster hierarchy is added once real environments exist to measure it. Vegetation and animated characters are expected to stay on classic LODs.
- DLSS, FSR and XeSS are offered. Proprietary binaries are not committed to this repository.
- Settings that give a competitive advantage (shadows, grass, fog) cannot be turned off, even at low quality. To be revisited with playtests.
- How dark night is remains a lighting setting tuned by the owner.

Decided by the owner on 2026-12-18, through a questionnaire held before the rendering steps were cut. None of it is built yet unless the status says so.

Geometry and levels of detail:

- Scenery is authored mid-poly: bevels and modelled detail, a few thousand to a few hundred thousand triangles per object, normal maps for the fine detail. Raw sculpts of millions of triangles are not a supported input.
- Continuous detail is a hierarchy of clusters, chosen cluster by cluster and drawn through the GPU's ordinary rasteriser. There is no special path for pixel-sized triangles.
- Levels of detail are always generated; hand-made ones are not accepted. An asset keeps a setting of its own to ask for more detail or to forbid the lowest levels.
- A level is chosen by the size of its error on screen, never by distance alone, so that resolution, field of view and magnification are accounted for. The threshold is one quality value in a data file.
- Objects on classic levels of detail (vegetation, characters) change level through a dithered cross-fade.

Visibility:

- Occlusion is automatic and done by the GPU from the depth of the picture. Artists place no rooms or portals, and a hole shot in a wall is accounted for by itself. Portals are reconsidered only if measurements on real buildings show the automatic way is not enough.
- A small distant object stops being drawn below a size on screen. Characters, and anything that can hide a character (cover, tall vegetation), are always drawn. The rule is the same for every player and is not a quality setting.
- A scope decides detail and disappearance from what the lens shows: a distant object is drawn and detailed inside the lens even when it is absent around it.

Materials and textures:

- Vertex-painted blending mixes three layers, using height for the transitions.
- The first material comes with alpha cutout and two-sided surfaces, translucent foliage, emissive surfaces, and glass and other transparent surfaces.
- Glass is transparency with reflections of the sky and surroundings and a layer of dirt or mist. It does not distort what is behind it.
- An imported texture is shown at once in a fast compression, then replaced in the background by the high-quality one.

Lighting:

- Hardware ray tracing is required (GeForce RTX 2000, Radeon RX 6000, Intel Arc, and newer). There is one lighting path. Lighting stays isolated enough that a mode without ray tracing could be added; whether to add one is reconsidered with the figures of the beta.
- Indirect light comes from a grid of probes updated continuously. It follows the time of day and adapts in about a second when a wall is pierced. To be confirmed by a measured prototype before its step is planned.
- The sun and the moon cast cascaded shadows, completed by contact shadows for small detail. A finer technique is considered after measuring.
- Every player's flashlight casts shadows, since they are game information, and so do the nearest fixed lamps. Muzzle flashes light the scene without casting shadows.

Sky, weather and fog:

- The sky is a computed atmosphere: its colour, dawn, dusk, the moon and the stars follow the time sent by the server. Nothing is painted.
- Clouds start as simple layers that already cast their shadow on the ground and follow the weather. Volumetric clouds come later, once the budget is measured.
- Fog is volumetric near the camera, where it reacts to lights (flashlight beams, shafts through windows and trees), and a plain distance and height fog beyond. It is the same for every player.
- Wetness, puddles and snow build up and recede progressively during a raid, as the server dictates. Nothing falls indoors.

Picture:

- The base anti-aliasing is our own temporal one, tuned to stay sharp in motion at the price of a slight shimmer. The dithered cross-fade, fine vegetation and volumetric fog rely on it. DLSS, FSR and XeSS remain options on top.
- Post-processing has bloom, depth of field (the weapon while aiming, inspection, menus; never the scene in normal play), motion blur (the player can turn it off, and it is off by default) and lens effects (vignette, grain, chromatic aberration, flares), the last mostly for post-process volumes.
- Exposure adapts to brightness within a limited range: a dark interior seen from outside stays dark and night stays night. It is the same for every player and cannot be turned off.
- Lighting is computed in high dynamic range; output to HDR displays comes later, with the graphics settings.

Scopes, night vision and thermal vision:

- While aiming through a scope, the lens is drawn at full quality every frame and what surrounds it at reduced quality, slightly blurred.
- A scope has a scope shadow that follows the position of the eye (movement, recoil) and a slight distortion at the edge of the lens.
- Night vision amplifies the real light of the scene: grain, blooming from lamps, a field limited by the tubes, green or white phosphor. Infrared lasers and lamps are seen only through it.
- In thermal vision the barrel heats up when firing, glass blocks the picture, rain and fog degrade it. Heat traces that fade (footprints, cases, impacts) are a later addition.

Budgets and checking:

- The minimum is 8 GB of video memory and an SSD. Textures load on demand to fit in it; more memory only keeps more detail loaded.
- Shaders are prepared before a raid, at first launch and after a driver update, behind a progress bar. None is compiled during a raid.
- Performance on target hardware stays an estimate from the development machine; checking on real hardware is left to beta testers.
- A second sample scene, a district generated by code, judges the renderer: a few streets, multi-storey buildings with their rooms, a long sight line, thousands of repeated objects. The test ground is kept beside it.
- Each rendering step brings its view mode to the client's debug panel, before the editor exists: coloured clusters, coloured levels of detail, overdraw, light complexity, and freezing the culling to fly around what was left out. The editor reuses them.
- Fixed views of the sample scenes are redrawn on every change and compared with validated reference images. A difference blocks the merge; when the change is wanted, the owner validates the new images.
- A recorded flight through each sample scene is replayed identically and produces a report: mean and worst frame times, video memory, triangles drawn. Each step is compared with the one before.

Decided by the owner on 2026-12-18 while planning step 5a (`docs/plans/step-5a-rendering-foundations.md`). Not built yet.

- Mesh shaders are required, on the same cards as hardware ray tracing. Clusters are culled (out of view, facing away) and drawn through them. A card without them is refused at launch with a clear message. Culling by a compute pass with indirect drawing is the fallback, decided on the figures of the beta.
- Meshes are cut into clusters by `meshopt`; the same library will decimate them in step 7.
- The district is about 300 m by 300 m: an avenue of 300 m, about twenty buildings of 3 to 6 storeys with rooms and stairs, about 5,000 repeated objects of about ten models of a few thousand triangles. It is walked on foot and loaded by the server.
- The step 1 renderer is measured on the district, then replaced entirely; the two do not coexist.
- The figures panel shows frame time, video memory, objects, clusters (total, culled by cause, drawn), triangles and draw calls; the flight report holds the same figures. Counters read back from the GPU are only read while the panel is open or a flight is replayed.
- View modes of step 5a: normal, clusters, objects.
- The owner records flights with a key; a launch argument replays one identically, without waiting for the display, and writes a text report. Reference reports are committed under `docs/reports/`.

## Open questions

- The prototype that confirms probe-based indirect light on the target class of card, and how the probes are laid out across interiors and open terrain.
- Shadow budget: how many lights, flashlights and muzzle flashes cast shadows.
- Shader variants, and how long preparing them before a raid takes.
- The step 1 renderer draws one mesh per draw call with per-draw constants. The GPU-driven, cluster-based organisation decided above is not built yet; it comes with real assets.
- A change of the window's colour format while running (for instance moving to an HDR display) stops the client with an error instead of being handled.
- Whether automatic occlusion is enough inside real buildings: to be measured once they exist.
- How the engine is told that an object can hide a character, so that it is never left out at a distance.
- How the reference images are drawn in CI, which has no graphics card, and whether software Vulkan there can run mesh shaders. To settle in the plan of step 5b.
- How mesh shaders perform on Radeon, the RX 6600 being a target card: not measurable without a reference machine, left to beta testers.
- Library for texture compression: to be approved when import is built.
- Texture and mesh streaming: mandatory, since 4K textures on a large map exceed mid-range video memory.
- Sky, atmosphere, clouds, volumetric fog, visual-only water.
- Particles and effects, and their editor.
- Worst case to measure early: scope, dense vegetation and long distance in the same view.
- No reference machine is available: performance on target hardware is estimated from a development GPU about twice as fast, until beta testers measure it.

## Status

Step 1 built in `coriolis_render`: window surface, swapchain that follows resizes and minimising, one mesh pipeline lit by a sun and an ambient light without shadows, textures with mip levels and anisotropic filtering, the missing-texture fallback, and the `egui` debug overlay. Step 2 added debug lines. Everything else above is still to come. The decisions of the questionnaire of 2026-12-18 are built step by step in phase 2 of `docs/roadmap.md`.
