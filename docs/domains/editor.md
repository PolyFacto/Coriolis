# Editor and assets

The editor application, asset import and collaboration between artists.

## Requirements

- A full editor usable by people: placement, materials, lighting, terrain, collisions, shaders, animation, performance analysis.
- Source tools are Blender and Substance Painter.
- Several artists will work on the same map at the same time without overwriting each other.

## Decisions

- One application, laid out like Unreal: 3D view, content browser, object list, properties panel, and a button to play in the open scene. English only. Built with `egui`.
- Tools arrive in this order: object placement, materials, lighting, then the rest.
- Import supports glTF and FBX. An FBX reading library must be approved when import is built.
- Assets reimport automatically when their source file changes; this can be turned off.
- Collisions come from Blender using the `UCX_` prefix convention, are generated automatically when missing, and can be edited in the editor.
- Prefabs: reusable assemblies that update everywhere when the original changes.
- A map is stored as one file per placed object and split into zones. Locks are visible in the editor.
- View modes: lit wireframe, texel density, LOD colouring, light complexity, overdraw. Plain wireframe is not wanted.
- The view modes the renderer needs to be judged (coloured clusters, LOD colouring, overdraw, light complexity, frozen culling) exist first in the client's debug panel, each delivered by its rendering step; the editor reuses them.
- Import starts before the editor, in step 6a, with static glTF objects: base texture, `UCX_` collisions, automatic reimport, and a surface type per material. Until the editor places objects, a sample scene lists them in a data file.
- Levels of detail are generated at import and never authored by hand; an asset has a setting to ask for more detail or to forbid the lowest levels.
- Data records are edited through forms.
- A game builds its own editor executable: the engine editor plus the game's types. Adding a type means rebuilding; editing values or placing objects does not.
- Game UI is described in files first; a visual UI editor comes later.

## Open questions

- Asset database: stable identifiers, cooking.
- Integration of `egui` with the Vulkan renderer.
- Storage tool for game assets (Perforce or self-hosted Git with large files), to decide when the first artist joins.
- Terrain, shader graph, animation graph and effects editors.

## Status

Not started. Requirements and decisions above were gathered on 2026-12-17 and completed on 2026-12-18; a detailed plan is validated with the owner before any code.
