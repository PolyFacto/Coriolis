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
- Fixed views of the sample scenes are redrawn and compared with validated reference images. When the change is wanted, the owner validates the new images. Changed by the owner on 2026-12-19: they are drawn on the owner's PC at the end of every step that touches the picture, not by CI on every change.
- A recorded flight through each sample scene is replayed identically and produces a report: mean and worst frame times, video memory, triangles drawn. Each step is compared with the one before.

Decided by the owner on 2026-12-18 while planning step 5a (`docs/plans/step-5a-rendering-foundations.md`). Built in the two branches of step 5a, except the fallback.

- Mesh shaders are required, on the same cards as hardware ray tracing. Clusters are culled (out of view, facing away) and drawn through them. A card without them is refused at launch with a clear message. Culling by a compute pass with indirect drawing is the fallback, decided on the figures of the beta.
- Meshes are cut into clusters by `meshopt`; the same library will decimate them in step 7.
- The district is about 300 m by 300 m: an avenue of 300 m, about twenty buildings of 3 to 6 storeys with rooms and stairs, about 5,000 repeated objects of about ten models of a few thousand triangles. It is walked on foot and loaded by the server.
- The step 1 renderer is measured on the district, then replaced entirely; the two do not coexist.
- The figures panel shows frame time, video memory, objects, clusters (total, culled by cause, drawn), triangles and draw calls; the flight report holds the same figures. Counters read back from the GPU are only read while the panel is open or a flight is replayed.
- View modes of step 5a: normal, clusters, objects.
- The owner records flights with a key; a launch argument replays one identically, without waiting for the display, and writes a text report. Reference reports are committed under `docs/reports/`.

Built in the first branch of step 5a (2026-12-18), on the step 1 renderer:

- The district is `coriolis_samples::District`: an avenue 16 m wide and 300 m long, three streets across it, eight blocks holding twenty buildings of 3 to 6 storeys (rooms either side of a corridor, a staircase per building, door and window openings), and 5,072 repeated objects of ten models (street lamp, barrel, bollard, bench, skip, table, chair, bed, cabinet, shelf) of 1,000 to 6,000 triangles each, 13.7 million triangles in all. Every size is a named constant of the generator. Kinds of blocks and models of objects each have a tint in the client (`scene.rs`); nothing is a material yet.
- On the step 1 renderer every repeated object is one draw item, so one draw call: 5,078 for the district.
- A flight is a data file under `data/flights/`: the name of its scene and one view per line (position, yaw, pitch). F5 starts a recording of what is seen, on foot through the eyes of the character or from the free camera, and switching between the two with F1 carries on with the same flight (asked by the owner on 2026-12-18: walking is simpler to steer and is the point of view occlusion will be judged from). One view is recorded per frame in which the simulation advanced, so about sixty a second. F5 again writes it to `data/flights/<scene>_recorded.ron`, which git ignores; renaming it keeps it. `data/flights/district.ron` is supplied: the owner recorded it on 2026-12-18, 6,168 views, from a start point on foot and then flying up to 53 m above the district.
- `--replay <file>` starts the client alone on the scene of the flight, in a window of 1920 by 1080 pixels that does not wait for the display (`Pacing::Unpaced`: immediate presentation, else mailbox, else the display's pace). It draws the first view for 120 frames that are not measured, then one frame per view, the scene alone without overlay, writes `reports/<flight>.txt` and closes. Escape gives up without a report.
- A frame time in a report is the time from the start of a frame to the start of the next, on the CPU. The renderer lets two frames be in flight, so over a flight the mean cannot be shorter than what the GPU takes per frame. Video memory is what the renderer's allocator holds (meshes, textures, depth buffer, overlay); the images of the window are the driver's and are not counted. Draw calls and triangles count the meshes of the scene, not the debug lines nor the overlay.
- Reference of the step 1 renderer, `docs/reports/step-5a-district-phase-1-renderer.txt` (GeForce RTX 4070 Ti, 1920 by 1080): mean 0.89 ms, worst 2.3 ms, 1.4 ms without the slowest 1 %, 5,078 draw calls and 13.67 million triangles every frame, 24 MiB. The district is light for this card: the new renderer is to be judged on draw calls and triangles drawn first, and on frame time with that in mind.
- Three fixed views of the district drawn by the step 1 renderer were captured for the owner, outside the repository, to compare by eye with the new renderer. Their views are in `docs/plans/step-5a-second-branch.md`.

Built in the second branch of step 5a (2026-12-18), which replaced the step 1 renderer:

- `coriolis_geometry` cuts a mesh into clusters of at most 64 vertices and 124 triangles with `meshopt`, each with a bounding sphere and the cone that says from where it faces away. The client does it at launch: the ten models and the buildings of the district, 170,303 clusters, take about 0.12 s (0.23 s in a development build). The server does not compile the crate.
- The renderer keeps every mesh added to it in video memory (vertices, clusters, their triangles) and the scene as a list of placed objects sent once with `set_scene`. An object is a mesh, a texture, a tint and a placement; a repeated object costs one record, not a copy of its mesh. Moving objects (other players' hit zones) are sent each frame, at most 1,024.
- Drawing is done by the graphics card: a task shader judges runs of 32 clusters of one object (object out of view, cluster out of view, cluster facing away), a mesh shader emits the triangles of each cluster left. The scene is one draw call, moving objects a second one. Objects stretched unevenly are not culled by facing. Nothing is culled for being hidden behind something else yet: that is step 5b.
- A card without mesh shaders is refused at launch with a message that names the card and what it lacks. Textures are reached through one table of at most 1,024, filled as they are added.
- The rules of culling also exist in Rust (`coriolis_render::culling`) and are tested without a graphics card; what Rust and the shaders share is declared once (`shader_interface.rs`) and generated for both.
- The debug panel shows, while it is open: frame time over the last second (mean and worst), video memory used by the engine and offered by the card, objects in the scene and left after culling, clusters in the scene, out of view, facing away and drawn, triangles in the scene and drawn, draw calls. It chooses what the scene is drawn as: normal, one colour per cluster, one colour per object. The flight report holds the same figures.
- What the card culls is counted by the shaders and read back two frames late, only while the panel is open or a flight is replayed. Counting costs about 0.01 ms per frame on the district.
- Tracers, impact marks and the other debug drawings stay lines, drawn by the line pipeline of step 2 after the scene.
- Second report, `docs/reports/step-5a-district-cluster-renderer.txt`, same flight, card and resolution as the reference: mean 0.49 ms (0.89 before), worst 2.0 ms (2.3), 1.3 ms without the slowest 1 % (1.4), 1 draw call (5,078), 4.7 million triangles drawn on average and 12.2 million at most (13.67 million every frame), 26 MiB (24). On average 1,965 of the 5,078 objects are left after culling; of 170,303 clusters, 104,882 are out of view, 6,401 face away and 59,020 are drawn.
- The three fixed views drawn by the new renderer were compared with those of the step 1 renderer, pixel by pixel: at most 5 pixels of 2 million differ visibly, on edges.

Decided by the owner on 2026-12-18 while planning step 5b (`docs/plans/step-5b-occlusion-and-reference-images.md`), and changed the same day: occlusion is built first, in one branch, and the automatic reference images are postponed. Occlusion, the freeze, the figures and the reports are built (see below); the reference images are not.

- Occlusion never leaves an object out: what was visible in the previous frame is drawn first, the rest is tested against the depth just obtained, and what has just come into sight is drawn in the same frame. It judges objects, then clusters, moving objects included.
- F6 freezes the culling, on foot or from the free camera. The frozen field of view is drawn as a pyramid of lines and a mention on screen says the culling is frozen. What was left out stays absent; there is no ghost view.
- The figures panel and the flight report gain the clusters culled because hidden.
- Step 5b proves that occlusion leaves out nothing visible on the owner's PC: six fixed views are captured before and after and compared pixel by pixel, as step 5a did with three.
- Postponed, then planned with the owner on 2026-12-19 (`docs/plans/reference-images-on-the-owners-pc.md`), to be built before step 7. Reference images are drawn by the owner's graphics card with one command, without a window, and compared with PNG files committed in the repository. CI draws none: in software on GitHub's machines it would lengthen every run.
- Seven views at 1920 by 1080: the six of step 5b (the avenue, the overview, the street and a room of the district, the firing lane of the test ground, the overview with coloured clusters) and the owner's sample models on the test ground, at eye level. In them the targets of the firing lane stand at a fixed point of their track.
- A view differs as soon as one pixel differs; the two thresholds are values of a data file, at zero.
- The assistant runs the command at the end of every change to code or content, a rule written in `CLAUDE.md`. A local page under `reports/` shows the reference, the new image and their difference for each view that differs, and says at its top when the card or driver differs from the one that drew the references. The owner validates new images view by view.
- The district is not made denser for this step. A second flight, entirely on foot, is replayed before and after occlusion beside the first one: `data/flights/district_on_foot.ron`, recorded by the owner on 2026-12-18, 6,189 views, up the avenue, into a street and a building, up to its second storey and through its rooms.
- The step is built in one branch: occlusion, the freeze, the figures and the reports.

Built in the branch of step 5b (2026-12-18), on the cluster renderer of step 5a:

- The scene is drawn in two passes each frame. The early pass draws the clusters the previous frame found visible, if they are still in view and facing the viewer. A pyramid of depths is then built from the depth buffer: its first level is half the size of the image and each next one half of the one before, down to one texel, each texel keeping the farthest depth of what it covers. The late pass judges every object, then every cluster (out of view, facing away, hidden), draws those that are visible and were not drawn by the early pass, and writes down what is visible for the next frame. Nothing waits a frame to appear.
- "Hidden" is judged on the sphere that holds an object or a cluster: the rectangle it covers on screen is read in the level of the pyramid where it fits in two texels by two, and the sphere is hidden when its nearest point is farther than the farthest depth read there. A sphere that reaches the near plane is never hidden. A margin of one pixel is added around the rectangle.
- What the scene remembers is one bit per cluster, kept in graphics memory. Moving objects are not remembered: all of them are judged by the late pass against the pyramid, so they are hidden behind the scene but never hide anything in the test.
- The same rules run on the CPU in `coriolis_render::occlusion`, where headless tests prove them; the shader is a second writing of the same formulas, checked by the six views below, not by an automatic test.
- F6 freezes the culling. A frozen frame has no early pass and builds no pyramid: its single pass judges everything from the viewpoint and against the pyramid of the last frame before the freeze, and remembers nothing. The view still moves freely; moving objects are judged from the frozen viewpoint too. The frozen field of view is an orange pyramid of lines 25 m long, and a framed mention at the top of the screen says the culling is frozen. A replay ignores the key, like every other key. Resizing the window while frozen keeps the frozen pyramid of depths; it is rebuilt when the freeze ends.
- The figures panel and the flight report gained "hidden" among the culled clusters; "objects left after culling" now leaves out the objects hidden entirely. A frame is two draw calls (one when frozen).
- A flight file may ask for the view mode it is replayed in (`view: Some("clusters")`, or `"objects"`); without it the replay is drawn normally. Added while coding, to capture the coloured-clusters view through a replay.
- The six fixed views, captured through flight files that repeat one view (X, Y, Z in metres, yaw and pitch in radians): the avenue, district (0, -142, 1.7, 0, 0); the overview, district (55, -20, 45, 1.222, -0.6555); the street, district (45, 0, 2, 1.5708, 0); the room, district (24.3, 53.3, 8.26, 2.7, -0.1), a furnished room of a second storey seen across a partition with a building behind; the firing lane, test ground (0, 14.7, 1.7, 0, 0), just behind the firing line; the overview with coloured clusters.
- Before and after occlusion, at 1920 by 1080 on the owner's PC: the avenue, the overview, the street, the room and the coloured-clusters overview are identical, 0 pixel of 2,073,600 differing. On the firing lane the moving targets are never at the same place twice (two captures of the same renderer differ there as well); outside the box that holds them, (860, 525) to (1100, 585), 0 pixel differs. Three more replays that alternate two of the views every frame, so that each frame starts from the memory of a completely different view, were captured four times each: every capture is identical to one of the two views.
- Reports, GeForce RTX 4070 Ti, 1920 by 1080, median of three replays. The supplied flight, `docs/reports/step-5b-district-occlusion.txt` against `step-5a-district-cluster-renderer.txt`: mean 0.31 ms (0.49 before), worst 1.5 ms (2.0), 0.90 ms without the slowest 1 % (1.3), 0.77 million triangles drawn on average and 4.6 million at most (4.7 and 12.2), 452 objects left on average (1,965), 54,199 clusters hidden and 10,102 drawn on average (59,020 drawn). The flight on foot, `docs/reports/step-5b-district-on-foot-occlusion.txt` against `step-5b-district-on-foot-before.txt`: mean 0.27 ms (0.45), worst 1.4 ms (2.1), 0.76 ms without the slowest 1 % (1.1), 0.45 million triangles drawn on average and 1.6 million at most (4.3 and 10.2), 300 objects left on average (1,774), 52,335 clusters hidden and 6,091 drawn on average (53,265 drawn).
- Video memory: 29.1 MiB at most against 25.7, that is 3.4 MiB for the pyramid of depths at this resolution and what the scene remembers.

Decided by the owner on 2026-12-18 while planning step 6a (`docs/plans/step-6a-minimal-gltf-import.md`). Built by its two branches on 2026-12-19.

- An imported model is drawn as one object per material, each with its base colour texture; textures are PNG until step 8 and identical ones are held once in video memory.
- A fourth view mode, "surface types", draws each surface in the colour of its type; the debug panel names the type at the centre of the screen. Built as the view named `surfaces` in the panel's list and in flight files: the renderer draws it exactly as the normal view, and the client hands it the same objects with a plain white texture and the colour of the type as tint, so no shader changed. Generated scenery shows the default colour. Saving `data/surface_types.ron` or a material file recolours the view without restarting.
- Meshes and textures leave video memory when a reimport replaces them.

- Since step 6a the renderer can let go of meshes and textures (`remove_meshes`, `remove_texture`), for content that is imported again while the client runs. A removed mesh leaves the shared tables, what follows moves up and the tables are sent again at the next frame; the place of a removed texture shows the missing-texture pattern until another texture takes it. Removing what the scene still draws is refused. Removal waits for the card to be idle: it costs a hitch of a frame or so, acceptable for a development feature and to revisit with streaming.

Built in the branch `reference-images` (2026-12-19), from `docs/plans/reference-images-on-the-owners-pc.md`:

- `cargo run --release -p coriolis_client -- --reference-images` draws the views of `data/reference_views.ron` without a window, compares each with `docs/reference-images/<view>.png` and writes `reports/reference-images/index.html`: for each view that differs, the reference, the new image and the difference (changed pixels in magenta over the picture dimmed to a third, in grey) with the count of pixels changed; new views with their image alone; identical views listed. Its last lines give the counts and the path of the page; it ends with a failure code when a view differs or is new. On the owner's PC it takes about 6 seconds from launch to page, once built.
- `--reference-images --accept <view> <view>...` draws the named views again and makes them the references, and records in `docs/reference-images/references.ron` the card, the driver and the day. An unknown name is refused with the list of names, before anything is drawn or replaced. The page says at its top, in a warning frame, when a reference was drawn by another card or driver than the one comparing.
- The renderer draws either into a window or into an image of the window's colour format (`B8G8R8A8_SRGB`) with its own depth buffer, which it copies back to memory (`Renderer::without_window`, `Renderer::picture`). Everything else is the code that draws on screen. Without a window the instance asks for no surface extension and the device for no swapchain.
- Each scene is loaded by the code of a game, the internal server and the client's networking included (`Stage`, shared with the window), and each view is drawn for the 120 warm-up frames of a replay and once more, the scene alone, without overlay. The scene is drawn only once it is loaded with its imported content and has run 2 seconds, so that the server's world has settled.
- The targets of the firing lane are held by the server at a share of their track (`target_points` of the data file, `[0.0, 0.3, 0.7]`), facing the way they would walk; in game they keep moving.
- The size and the field of view are not in the data file, a departure from the plan: the views are drawn at the size of a replay (`REPLAY_RESOLUTION`, 1920 by 1080) with the field of view of the game, so that the references cannot drift from what is seen in game.
- The seven views (X, Y, Z in metres, yaw and pitch in radians): the five of the district and the firing lane as in step 5b; the sample models, test ground (26, 0, 1.7, 0.45, -0.05), at eye level from the south-east, looking north-west: the stairs on the right, the object with two materials and the cube to the left, the firing lane far behind them. Chosen while coding among eleven viewpoints, as the one that shows all three models whole without a wall of the test ground in front of them.
- Checked on the owner's PC: the five district views drawn without a window are identical to the window captures of step 5b, 0 pixel of 2,073,600 differing; the firing lane differs from its capture of step 5b, as expected, since the panels of step 6b and the still targets changed it. Three runs in a row drew the seven views identically to the pixel. The cube moved 5 cm east made the sample models differ by 1,197 pixels, and nothing else; put back, the seven views were identical. In a debug build the validation layers stay silent.

Decided by the owner on 2026-12-19 while planning step 7 (`docs/plans/step-7-automatic-levels-of-detail.md`). The first branch, `step-7-lods`, built the levels, their choice and the `lods` view; the second, `step-7-fade-and-disappearance`, the cross-fade and leaving out small objects.

- Every mesh, imported or generated by code (the district included), gets levels of detail: each keeps about half the triangles of the one before, until it can no longer be reduced cleanly or falls under a few hundred triangles, at most eight. Borders between materials and open borders are always kept; UV seams and hard edges are kept by default.
- A level is chosen per object when its error on screen is under 1 pixel, a value of `data/client.ron`; shots and collisions always meet the full model.
- Every object cross-fades between two levels with a dithered pattern for 0.25 s, with a margin of about 15 % against flicker. The pattern shows as a grain until the temporal anti-aliasing of step 9.
- An object smaller than about 0.12 degree on screen (2 pixels at 1080p with the vertical field of view of 60 degrees) is left out, unless it is at least 50 cm in its largest dimension. Both values are the server's and are sent to its clients. Moving objects are never left out.
- Each automatic choice can be taken over on the model and on a placed object (see `editor.md`).
- The `lods` view mode uses Unreal's LOD Coloration colours. F6 freezes the choice of levels and what is left out with culling. The panel and the flight report gain the objects per level, fading and left out.
- The district is not made denser; levels of detail on dense imported content are judged on a LOD alley of the owner's model on the test ground, watched by two new reference views.

Built in the first branch of step 7, and decided while coding it:

- Each part of a model (one per material) is reduced on its own with its borders locked, so that parts never open between them; every part of a model shares the errors of the model and the ball that holds it, so they all change level together. A part that can no longer be reduced stays on its last level while the others go on. The levels stop when a level would keep more than 75 % of the triangles of the one before (half of the asked reduction not reached), under 256 triangles, at 8 levels, or when the error would pass 5 % of the size of the model.
- The error of a level is the larger of what meshoptimizer reports and the farthest distance measured between the level and the full model, vertex by vertex and triangle centre by triangle centre. On the owner's ice axe meshoptimizer's figure alone was up to 1.8 times too small, which would have let a level show more than its pixel.
- The level is chosen by the task shader of each run of clusters, without a compute pass of its own: each run of an object works out the same level from the same values and draws only if it belongs to it. The level an object showed is kept in two words per object, one read by a frame and the other written for the next, so that the 15 % margin needs no pass between them. Moving objects (the players) have a single level. The cost is that the runs of every level are started each frame: on the light district the mean frame takes about 0.03 ms more than at step 6a (see the reports below).
- `detail` multiplies the error of each level before it is compared: at 2 a model keeps each level twice as far. (The plan wrote "the threshold times `detail`", which would have done the opposite of its own example.)
- Seen from inside the ball of a model, the model is as near as anything is and shows its full level: the district's merged blocks of each kind (all the facades, all the roads) are each one mesh and so always show their full level. Their levels are generated all the same.
- The threshold is `rendering.level_error_pixels` in `data/client.ron`, 1 pixel. It counts the resolution and the field of view: in 4K levels change twice as far as in 1080p.
- The panel and the flight report count the objects drawn at each level. "Clusters in the scene" and "Triangles in the scene" stay those of every object at its full level; the clusters culled out of view, facing away or hidden count only those of the level each object shows.
- The LOD alley: seven copies of `samples/SM_Ice_Axe` at 5, 10, 20, 40, 80, 160 and 300 m from (-20, 20) looking north, west of the firing lane, in a fan so that none hides another. The axe has 229,012 triangles and 8 levels (229,012 to 1,786); it is so dense that it shows level 4 already at 5 m, so levels 0 to 3 only show nearer.

Built in the second branch of step 7, and decided while coding it:

- The fade is worked out by the same task shader that chooses the level, without a pass of its own. Each object keeps, in two words read by a frame and two written for the next, the level it shows, the level it leaves and when the fade started. While it fades both levels are drawn: the one it goes to keeps the pixels of a 4 by 4 ordered pattern below the share of the fade, the one it leaves the others, so the object is never seen through and no pixel is drawn twice. A change of level during a fade starts a new fade from the level it was going to.
- The fade time is `rendering.fade_time` in `data/client.ron`, 0.25 s, from 0 (change at once) to 2 s. It is timed by the renderer's own clock, so a replay, which does not wait for the display, fades over more frames than a game does. `fade: false` on a model or a placed object changes level at once. Moving objects never fade.
- The reference images are drawn without fades, so that two drawings of a view are identical: three runs in a row gave the same files byte for byte.
- An object is left out when its largest dimension, scaled by its placement axis by axis, looks smaller than the angle from the nearest point of its ball, and it is under 50 cm, unless it says `Never`; `Allowed` drops the 50 cm. There is no margin and no fade when it leaves: at about 0.12 degree the difference is a pixel or two. With F6 the rule is judged from the frozen viewpoint.
- The distances: a can of 30 cm goes at about 143 m, a bottle of 10 cm at about 48 m (the preparation had said 170 and 60 m). The copy of the ice axe at a tenth of its size, 37 cm, goes at about 180 m.
- The size of a model, the box that holds all its parts, is stored in the drawing file of the cache, whose version went up: every cache rebuilds itself once.
- The panel and the flight report count the objects fading, at the level they go to, and the objects in view left out as too small. A level an object leaves does not count it again.
- The district leaves out nothing: every one of its objects is at least 50 cm.


Decided by the owner on 2026-12-20 while planning step 8 (`docs/plans/step-8-standard-material.md`), in four branches: the opaque material, texture compression, vertex-painted layers, foliage and glass. None of it is built yet.

- The material file is the material: it names its textures (base colour, normal, ORM, emissive), their UV set and its tiling; the glTF's textures are used when it names none (see `editor.md`).
- Opaque surfaces are drawn deferred: what each pixel is made of goes into images apart, then light is computed once per pixel. Glass and transparent surfaces are drawn afterwards, forward.
- Shading follows Unreal's Default Lit (GGX specular, Lambert diffuse). Occlusion darkens only the ambient light and the sky's reflection.
- Emissive is a map times a colour times an intensity in nits (cd/m²). It lights nothing around it. Until step 9's exposure, strong values saturate to white.
- Alpha cutout with a threshold of 0.5 by default; two-sided surfaces turn the normal of the back face around and are never culled for facing away.
- A second UV set: each texture of a material file may read UV 1, typically for a unique occlusion or dirt mask over tiling layers.
- Texture compression by `intel_tex_2`, the format chosen by role: base colour BC7 sRGB, normal BC5, ORM BC7 linear, emissive BC7 sRGB, masks and heights BC4, with an override per texture. The fast profile is shown at once, the high-quality one replaces it in the background. A 4K texture goes from about 85 MB to about 21 MB with its mips.
- Three vertex-painted layers: a layered material names three existing materials; black shows layer 1, red layer 2, green layer 3, blue is reserved for puddles; transitions follow each layer's height with a sharpness value.
- Translucent foliage as Unreal's Two Sided Foliage: a subsurface colour, with an optional map, lights up when the sun is behind. The alpha's mip levels keep the covered area, so vegetation does not thin out in the distance.
- Glass: a tint, a Fresnel reflection, an optional dirt or mist texture set lit as opaque; no distortion. The same mode serves other transparent surfaces. Transparent objects are sorted by object, farthest first; two panes of one object may be drawn in the wrong order in places, the known limit Unreal shares, to be judged in the gallery.
- **Provisional:** a fixed sky gradient serves as reflection and ambient light until step 9 removes it and replaces it with the computed atmosphere; the picture is brought to the window by a plain clamp until step 9's exposure and tone mapping.
- View modes: `base_colour`, `normal`, `roughness`, `metal`, `occlusion`, `emissive`, `lighting_only`, `unlit`, `texel_density` (target 1024 texels per metre, in `data/client.ron`), then `layers` and `overdraw`. The panel names the material aimed at.
- The district gets a few materials generated by code and windows of glass, so that its flights measure the cost of the material. A material gallery on the test ground shows the owner's assets, with a reference view.
- Left out of step 8: triplanar projection, parallax occlusion mapping, weather layers, decals, loading mips on demand, image formats other than PNG.

## Open questions

- The prototype that confirms probe-based indirect light on the target class of card, and how the probes are laid out across interiors and open terrain.
- Shadow budget: how many lights, flashlights and muzzle flashes cast shadows.
- Shader variants, and how long preparing them before a raid takes.
- The new renderer was run on one card only, a GeForce RTX 4070 Ti. Nothing is known of Radeon or Intel cards, nor of the message a card without mesh shaders gets, which no machine at hand could show.
- The occlusion rules of the shader and those tested on the CPU are two writings of the same formulas; only the reference images tie them together.
- A change of the window's colour format while running (for instance moving to an HDR display) stops the client with an error instead of being handled.
- Whether automatic occlusion is enough inside real buildings: to be measured once they exist.
- The reference images are drawn by one card only, the owner's; a driver update may move pixels without a change of ours, and the owner then validates the views again.
- How mesh shaders perform on Radeon, the RX 6600 being a target card: not measurable without a reference machine, left to beta testers.
- Texture and mesh streaming: mandatory, since 4K textures on a large map exceed mid-range video memory.
- Sky, atmosphere, clouds, volumetric fog, visual-only water.
- Particles and effects, and their editor.
- Worst case to measure early: scope, dense vegetation and long distance in the same view.
- No reference machine is available: performance on target hardware is estimated from a development GPU about twice as fast, until beta testers measure it.

## Status

Step 1 built in `coriolis_render`: window surface, swapchain that follows resizes and minimising, one mesh pipeline lit by a sun and an ambient light without shadows, textures with mip levels and anisotropic filtering, the missing-texture fallback, and the `egui` debug overlay. Step 2 added debug lines. Everything else above is still to come. The decisions of the questionnaire of 2026-12-18 are built step by step in phase 2 of `docs/roadmap.md`.

First branch of step 5a built on 2026-12-18: the district, the choice of the scene, flights, replays and reports, and the reference report of the step 1 renderer. The renderer gained what a report needs: presentation that does not wait for the display, the name of the card and of its driver, the draw calls and triangles of a frame, the memory its allocator holds. Headless tests: a recorded flight reads back to the same views; a damaged file is an error that names what is wrong; a replay draws each view once, in order, after the warm-up, and gives each measure to its frame; the figures of a report from known frame times, and every field of its text; the choice of a presentation mode. Checked on the owner's PC by the assistant: the replay of the supplied flight three times in a row (mean 0.81 to 0.89 ms), and the three captured views, which show the avenue, the buildings, the rooms through the windows and the repeated objects. Checked by the owner: walking and flying in the district and recording a flight with F5, which became the supplied flight. 

Second branch of step 5a built on 2026-12-18: `coriolis_geometry`, the cluster renderer that replaced the step 1 renderer entirely, the figures panel, the view modes and the second report. Headless tests: clustering keeps every triangle once, within the size limits, identically from run to run, with spheres that contain their cluster and cones that never hide a triangle facing the viewer; the culling rules never leave out a visible triangle of the district's models; the tables the renderer hands the card (meshes one after the other, runs of an object, totals); the layouts shared with the shaders; the figures of the panel and of the report, with and without what the card counts; frame statistics over one second. Checked on the owner's PC by the assistant, on a GeForce RTX 4070 Ti with validation layers on and silent: the test ground and the district played alone, the three view modes, the panel's figures, the replay of the supplied flight three times in a row (mean 0.48 to 0.49 ms), and the three fixed views against those of the step 1 renderer. Not checked: another player's hit zones seen through two windows, any other card, Linux outside CI. Step 5a is done: the owner checked the district, the figures and the view modes, and merged it on 2026-12-18.

Step 5b built on 2026-12-18: occlusion in two passes around a pyramid of depths, the freeze on F6, the "hidden" figure in the panel and the reports, the optional view mode of a flight file. Headless tests: the screen rectangle of a sphere holds every point of it; a sphere at the near plane is never hidden; the level read holds the rectangle in two texels by two; each level of the pyramid keeps the farthest depth of what it covers; a sphere with a point in front of what the pyramid holds is never hidden; frozen culling judges from the frozen viewpoint while the camera draws; the outline of a frozen field of view; the panel and report lines with the new figure; a flight file that asks for its view mode. Checked on the owner's PC by the assistant, on a GeForce RTX 4070 Ti with validation layers on and silent: replays of both flights and of the firing lane, the six views before and after, the alternating views, both flights three times in a row (0.29 to 0.33 ms and 0.27 to 0.28 ms), and F6 driven by simulated key presses in the district (freeze on foot, fly away, resize the window, release). Checked by the owner on 2026-12-18: the freeze by hand. Not checked: any other card, Linux outside CI. Step 5b is done: the owner merged it on 2026-12-18.

Second branch of step 6a built on 2026-12-19: the `surfaces` view. Headless test: the names of the views. Checked on the owner's PC by the assistant: both flights of the district identical to step 5b apart from timing (0.24 and 0.21 ms). Not checked: the view on screen, which is the owner's check.

First branch of step 6a built on 2026-12-19: removal of meshes and textures. Headless test: removing a mesh leaves the tables exactly as if it had never been added, the handles of the others still draw them, and its own draws nothing. Checked on the owner's PC by the assistant: graphics memory flat over forty reimports, validation layers silent, both flights unchanged (see `editor.md`).

First branch of step 7 built on 2026-12-19 in the branch `step-7-lods`: levels of detail for every mesh, their choice by the graphics card, the `lods` view, the counts per level, the LOD alley. Headless tests: in `coriolis_geometry`, each level keeps about the asked share and stops on each rule (a cube, a strip of boxes, a floor, a large grid to eight levels); the same model gives the same levels; the error of a level bounds the distance to the full model, measured on 200 points of a grid, islands and a rounded box; open borders and the extent of a plane are kept; seams are kept unless allowed to melt; a part stays on its last level; a refused part names its place; levels read back from stored parts are checked; the grid search of distances agrees with a search of every triangle. In `coriolis_render`: the error on screen grows with resolution and shrinks with distance and field of view (twice as far in 4K); the level chosen never makes more than the threshold, and the next one would; `detail` and `lod_count`; the nearest point of the ball, inside the ball the full level; a level is kept until the object goes 15 % beyond, and swaying on the limit changes it once; the runs of each level, the totals of the full level, the errors scaled and capped in the tables; the values the frame hands the shaders, frozen or not. In the client: the panel and report lines. Checked on the owner's PC by the assistant, on a GeForce RTX 4070 Ti: the two new views of the alley (white, red... by distance, levels 4 to 7 between 5 and 300 m), the seven other views (they differ only on the objects that go to lighter levels, and on the test ground by the alley), both flights three times in a row. Reports, median of three: the supplied flight, `docs/reports/step-7-district-lods.txt`: mean 0.345 ms (0.31 at step 5b), worst 1.38 ms (1.5), 0.78 ms without the slowest 1 % (0.90), 0.15 million triangles drawn on average and 0.74 million at most (0.77 and 4.6). On foot, `docs/reports/step-7-district-on-foot-lods.txt`: mean 0.364 ms (0.27), worst 1.30 ms (1.4), 0.81 ms without the slowest 1 % (0.76), 0.10 million triangles drawn on average and 0.30 million at most (0.45 and 1.6). Benchmarks: the levels of a model of 100,000 triangles take 0.74 s; of a skip 35 ms; of every mesh of the district 0.68 s, against 0.10 s to cut them into clusters alone, so the district takes about 0.6 s longer to load. Checked by the owner on 2026-12-19: walking along the alley in the `lods` view, the colours change with distance and change back; F6 freezes the levels. The owner validated the nine views the same day: the five district views and the two of the test ground, which changed with the levels and the alley, and the two new views of the alley. Not checked: any other card, Linux outside CI.

Second branch of step 7 built on 2026-12-19 in the branch `step-7-fade-and-disappearance`: the cross-fade between levels, small distant objects left out, the server's visibility values, the copy of the ice axe at a tenth of its size. Headless tests: in `coriolis_render`, a fade lasts its time and ends on the new level, `fade: false` and a fade time of 0 change at once, both levels are drawn during a fade, a change during a fade starts from the level it was going to; the two patterns never cover the same pixel and cover every pixel together; the order of the pattern holds every cell once; the can and the bottle at their distances, the 50 cm, `Never` and `Allowed` both ways, the scale of a placement; the flags of an instance (fades, may or may never vanish, a moving object never does); the values the frame hands the shaders. In `coriolis_geometry` every part knows the size of the whole model. In the client: the fade time read and refused out of range, the panel and report lines. Checked on the owner's PC by the assistant, on a GeForce RTX 4070 Ti: seven views identical, the two views of the alley changed only by the small copy (352 pixels), three runs in a row identical byte for byte. Reports: the supplied flight, `docs/reports/step-7-district-fade.txt`: mean 0.328 ms (0.345 at the first branch), worst 1.16 ms (1.38), 0.50 ms without the slowest 1 % (0.78), 0.19 million triangles drawn on average and 1.06 million at most (0.15 and 0.74), 88 objects fading on average; on foot, `docs/reports/step-7-district-on-foot-fade.txt`: mean 0.319 ms (0.364), worst 1.32 ms (1.30), 0.50 ms without the slowest 1 % (0.81), 0.11 million triangles on average and 0.31 million at most (0.10 and 0.30). Fades draw two levels for a quarter of a second, hence more triangles at most, without a measurable cost on this card. The owner validated the two new views of the alley on 2026-12-19, changed only by the copy at a tenth of the size, and saw in game that levels change early but only show in the `lods` view. Merged by the owner on 2026-12-19; step 7 is done. Not checked: any other card, Linux outside CI.

Reference images built on 2026-12-19 in the branch `reference-images`. Headless tests: the views file is read and validated (unknown scene or view mode, two views of the same name, a target point outside its track, a name that cannot be a file are refused); comparison (identical images, one pixel changed, loosened thresholds, images of different sizes, the difference image); a PNG written reads back to the same pixels; a damaged or missing reference names its file and a missing one is a new view; the record of card and driver read and written, accepting replaces only the named views, another card or driver is announced; the page and its counts; pixels read back from the card are put in order and made opaque; held targets stand at their point and look the way they would walk; the launch arguments. Checked on the owner's PC by the assistant: see the list above. The owner validated the seven views on 2026-12-19; they are the first references, drawn by a GeForce RTX 4070 Ti, driver 616.92. Checked by the owner on 2026-12-19: the cube moved 5 cm made the sample models differ, and put back, the seven views were identical. Done: the owner merged it on 2026-12-19. Not checked: any other card, Linux outside CI, where it builds and its tests pass but nothing is drawn.
