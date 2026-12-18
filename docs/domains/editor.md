# Editor and assets

The editor application, asset import and collaboration between artists.

## Requirements

- A full editor usable by people: placement, materials, lighting, terrain, collisions, shaders, animation, performance analysis.
- Source tools are Blender and Substance Painter.
- Several artists will work on the same map at the same time without overwriting each other.

## Decisions

- One application, laid out like Unreal: 3D view, content browser, object list, properties panel, and a button to play in the open scene. English only. Built with `egui`.
- Tools arrive in this order: object placement, materials, lighting, then the rest.
- Import reads glTF 2.0 only, as `.glb` or as `.gltf` with its files beside it: static objects first, skeletons and animation later. FBX is given up and OBJ is not added, the owner's decision of 2026-12-18.
- Assets reimport automatically when their source file changes; this can be turned off.
- Simple collisions come from Blender using the `UCX_` prefix convention and can be edited in the editor. A model without them collides through its visible triangles unless its settings say otherwise (see `world.md`); generating simple collision automatically is not planned yet.
- Prefabs: reusable assemblies that update everywhere when the original changes.
- A map is stored as one file per placed object and split into zones. Locks are visible in the editor.
- View modes: lit wireframe, texel density, LOD colouring, light complexity, overdraw. Plain wireframe is not wanted.
- The view modes the renderer needs to be judged (coloured clusters, LOD colouring, overdraw, light complexity, frozen culling) exist first in the client's debug panel, each delivered by its rendering step; the editor reuses them.
- Import starts before the editor, in step 6a, with static glTF objects: base texture, simple and complex collisions, automatic reimport, and a surface type per material.
- Levels of detail are generated at import and never authored by hand; an asset has a setting to ask for more detail or to forbid the lowest levels.
- Data records are edited through forms.
- A game builds its own editor executable: the engine editor plus the game's types. Adding a type means rebuilding; editing values or placing objects does not.
- Game UI is described in files first; a visual UI editor comes later.

Decided by the owner on 2026-12-18 while planning step 6a (`docs/plans/step-6a-minimal-gltf-import.md`). None of it is built yet.

- A project has one content folder, organised in sub-folders like Unreal's `Content`; an asset is named by its path in it. Real models live in the game's repository; this one holds a few sample models made for the purpose.
- An asset is its source as exported from Blender plus its settings in a small text file beside it; the converted data is a cache git ignores, rebuilt by itself. There is no single binary asset file: git could neither show nor merge its changes, and a change of format would mean saving everything again.
- The settings files (a model's, a material's, a placed object's) are final: they are where the editor will save what is set up in its windows. Editing them by hand is the temporary part. All are optional; a model exported with nothing beside it works with the defaults.
- The content browser shows one item per asset, never its files.
- One glTF file is one placeable object. Textures are PNG in step 6a.
- A material is recognised by its name in Blender and has one file in the content, which holds its surface type first and the rest from step 8.
- A map is a folder of the content with one file per placed object, read again when a file changes. Zones are its sub-folders, later.
- The client imports by itself, at launch and while running; `coriolis_import` imports a whole content folder from the command line; the dedicated server never converts anything.

## Open questions

- Asset database: stable identifiers, renaming or moving an asset without breaking what refers to it, cooking.
- Generating simple collision when a model has no `UCX_` volume.
- Integration of `egui` with the Vulkan renderer.
- Storage tool for game assets (Perforce or self-hosted Git with large files), to decide when the first artist joins.
- Terrain, shader graph, animation graph and effects editors.

## Status

Not started. Requirements and decisions above were gathered on 2026-12-17 and completed on 2026-12-18; a detailed plan is validated with the owner before any code. Import, step 6a, was planned with the owner on 2026-12-18 and is not built.
