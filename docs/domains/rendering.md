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

- Vulkan through `ash`. Its last release dates from April 2024: confirm it is still maintained before step 1 and re-evaluate if not.
- Shaders are written in Slang and compiled to SPIR-V with the `slangc` tool.
- A clearly visible default texture is used for any mesh without one.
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

## Open questions

- Dynamic global illumination technique that fits the target hardware and tolerates holes appearing in walls.
- Shadow budget: how many lights, flashlights and muzzle flashes cast shadows.
- Shader variants, and precompilation to avoid in-game stutter.
- Occlusion culling that handles both room interiors and open terrain.
- Libraries for mesh simplification and clustering and for texture compression: to be approved when import is built.
- Texture and mesh streaming: mandatory, since 4K textures on a large map exceed mid-range video memory.
- Sky, atmosphere, clouds, volumetric fog, visual-only water.
- Particles and effects, and their editor.
- Worst case to measure early: scope, dense vegetation and long distance in the same view.
- No reference machine is available: performance on target hardware is estimated from a development GPU about twice as fast.

## Status

Not started. Requirements and decisions above were gathered on 2026-12-17; a detailed plan is validated with the owner before any code.
