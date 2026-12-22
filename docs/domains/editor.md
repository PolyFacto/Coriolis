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

Decided by the owner on 2026-12-18 while planning step 6a (`docs/plans/step-6a-minimal-gltf-import.md`). The first branch built what concerns seeing; the second, collisions, material files and the dedicated server.

- A project has one content folder, organised in sub-folders like Unreal's `Content`; an asset is named by its path in it. Real models live in the game's repository; this one holds a few sample models made for the purpose.
- An asset is its source as exported from Blender plus its settings in a small text file beside it; the converted data is a cache git ignores, rebuilt by itself. There is no single binary asset file: git could neither show nor merge its changes, and a change of format would mean saving everything again.
- The settings files (a model's, a material's, a placed object's) are final: they are where the editor will save what is set up in its windows. Editing them by hand is the temporary part. All are optional; a model exported with nothing beside it works with the defaults.
- The content browser shows one item per asset, never its files.
- One glTF file is one placeable object. Textures are PNG in step 6a.
- A material is recognised by its name in Blender and has one file in the content, which holds its surface type first and the rest from step 8.
- A map is a folder of the content with one file per placed object, read again when a file changes. Zones are its sub-folders, later.
- The client imports by itself, at launch and while running; `coriolis_import` imports a whole content folder from the command line; the dedicated server never converts anything.

Built by the second branch of step 6a (2026-12-19):

- The settings file of a model has the model's name and the extension `.ron`, beside it: `content/samples/SM_Cube.ron` for `SM_Cube.glb`. Today it holds `collision: (movement: Block, shots: Block)`, each being `Block` or `Ignore`; a field left out keeps its default. The model is imported again when the file appears, changes or goes away; a badly written one is an import error that names it and keeps what the cache held.
- A material file is `content/materials/<name in Blender>.ron` and holds `surface: "<a type of data/surface_types.ron>"`. A material without a file has the default type and is listed in the debug panel; a file that names an unknown type, or cannot be read, is listed there as a problem and the material keeps the default type. Material files are read again with the content; they are not part of the cache.
- The three sample materials have their file (`M_Cube` wood, `M_Stairs` concrete, `M_Sphere` metal) and `SM_Cube` has a commented settings file with the defaults, as a model to copy.
- A `UCX_` object must enclose a volume; one that is not convex is replaced by its hull with a warning (see `world.md`).
- The drawing file of the cache moved to version 2 and a collision file joined it, so a cache of the first branch is rebuilt by itself.

Built by the first branch of step 6a (2026-12-19), where the plan left the detail open:

- Crates: `coriolis_core::content` holds what every program may read without converting anything (content paths, listing, fingerprints, the cache file envelope, placed objects, maps); `coriolis_import` is the importer, as a library the client uses and as the command-line program.
- Blender export, checked against Blender 4.5 (glTF exporter 4.5.48): File > Export > glTF 2.0; format "glTF Binary (.glb)" or "glTF Separate (.gltf + .bin + textures)"; Include > Selected Objects, since one file is one placeable object; Transform > +Y Up on; Mesh > Apply Modifiers, UVs and Normals on; Material > Materials "Export", Images "Automatic" so that textures stay PNG; Compression off. The `UCX_` objects are selected and exported with their model.
- A file name of the content is checked the same way on every platform: lowercase `.glb` or `.gltf` extension, no character Windows refuses, and the exact upper and lower case when another file refers to it, so that what works on Windows works on Linux.
- A model that exists both as `.glb` and as `.gltf` under the same name is an error naming both, not a silent choice.
- Coordinates: Coriolis (x, y, z) is glTF (x, -z, y). The transforms of the objects in the file are applied, mirrored objects included; normals are computed flat when the file has none. Each material of a model becomes one part; triangles without material form a last part named `default`.
- Read today of a material: its name, its base colour and its base colour texture (first UV set only). Double-sided, the other maps, a second UV set and texture transforms are ignored, the last two with a warning; all of it waits for step 8.
- A texture is PNG, at most 4096 texels a side, stored in the cache under the fingerprint of its pixels, so two models that wear the same picture share it. A texture that is missing, not PNG or damaged does not stop the model: that part shows the missing-texture pattern and a warning says why.
- The cache: `imported/models/<path of the asset>.drawing`, with the list of files the model was made from and their fingerprints, and `imported/textures/<fingerprint>.png`. A model is imported again when one of those files changed, appeared or disappeared, or when the format version changed. Files are written under a temporary name then renamed, so a reader never sees half a file. Cache files of assets that were deleted are not removed yet; deleting `imported/` is always safe.
- A file that cannot be imported never crashes anything: the reason names the file, and the previous version stays in the cache and on screen. The importer is tested against files cut at every length and with flipped bits.
- `gltf-json` 1.4.1 panics while validating a file whose mesh names an accessor that does not exist. The importer checks those indices itself before handing the file over; to remove when the library is fixed.
- A placed object file: `(model: "samples/SM_Cube", position: (x, y, z), rotation: (x, y, z), scale: (x, y, z))`, position in metres, rotation in degrees in Blender's default XYZ Euler order, rotation and scale optional. A file that cannot be read keeps the object where it was; one that names an unknown model places nothing; both are listed in the panel.
- The client reads the map named after its scene on a thread of its own, at load and again 0.3 s after the last change under `content/`; the frame loop only receives finished models between two frames. `content.auto_reimport` in `data/client.ron` turns the automatic part off; changes then wait until it is turned back on. A replayed flight does not read the content, so its report stays comparable.
- Only the models the map places are loaded in the client, though the whole content is kept imported.
- The debug panel shows the number of placed objects, of imported models, of their parts and of their textures, when the content was last read and how long it took, and every problem with its file and its reason.

Decided by the owner on 2026-12-19 while planning step 6b (`docs/plans/step-6b-penetration-and-ricochets.md`) and built the same day.

- A material file gains an optional line that declares the material a sheet of a given thickness. Without it the material is solid and its thickness is measured on the mesh (see `world.md`). `M_Cube` becomes a sheet of wood.
- The debug panel lists the solid materials worn by an open mesh. A closed hollow shell is not caught: giving it a sheet material is the artist's rule.
- The line is `sheet_thickness_cm: <centimetres>`, a positive number; `content/materials/M_Cube.ron` carries it with the rule for whoever models. A material is open when one of its triangles has an edge no other triangle shares, vertices at the same place counting as one; the panel lists those materials in red in its content section.
- The client no longer reads `data/surface_types.ron` itself: it uses the list its server sent, so the "surfaces" view, the type aimed at and the problems of material files follow the server. With the server inside the client, saving the file still shows at once. The "surfaces" view also tints the generated panels and plates with the colour of their type.
- What material files declare (type and thickness) is part of the fingerprint compared with the server's: a client whose material file differs gets the "Content differs from the server's" mention.

Decided by the owner on 2026-12-19 while planning step 7 (`docs/plans/step-7-automatic-levels-of-detail.md`). The first branch built `detail`, `lod_count`, `reduction` and `keep_seams`; the second, `fade` (`true` by default) and `disappears` (`Auto` by default). Neither imports the model again. `disappears` is read by the server too and is part of the scenery compared with it, since what may be left out must be the same for everybody: a client and a server that disagree on it show "content differs". On a placed object they are written `fade: Some(false)` and `disappears: Some(Never)`.

- Everything automatic keeps a setting to take it over (see `docs/decisions.md`). The settings file of a model gains, all optional: `detail` (a multiplier on the distance at which detail is kept), `lod_count` (how many levels are used), `reduction` (the share of triangles a level keeps from the one before), `keep_seams` (whether UV seams and hard edges are kept at every level), `fade` (cross-fade or change at once) and `disappears` (`Auto`, `Never` or `Allowed`).
- A placed object can override `detail`, `lod_count`, `fade` and `disappears` for that copy only. `reduction` and `keep_seams` belong to the model, whose levels are generated once.
- Levels of detail are stored in the cache with the model; `reduction` and `keep_seams` trigger a reimport, the others are read when drawing.
- The owner models a quick public mid-poly sample in `content/samples/` for the LOD alley; private models to judge by eye go in `content/local/`.
- Built: `reduction` is between 0.1 and 0.9 (0.5 by default), `detail` positive (1 by default), `lod_count` from 1 to 8 (all by default). The cache records which way it read the settings file: by the fields import uses (collision, `reduction`, `keep_seams`) only, so changing `detail` or `lod_count`, adding a comment, or writing a file of the defaults where there was none imports nothing again; the next reading of the map applies them. A settings file that cannot be read keeps the last good draw settings. The drawing file of the cache moved to version 3 (each part stores its levels, the model their errors and its ball), the collision file to version 2; older caches are rebuilt by themselves.
- The four materials of `SM_Ice_Axe` have their file: `M_Ice_Axe_Red`, `M_Ice_Axe_Grey` and `M_Ice_Axe_Handle` are metal, `M_Ice_Axe_Plastic` is wood, the list having no plastic.

Decided by the owner on 2026-12-20 while planning step 8 (`docs/plans/step-8-standard-material.md`). Built by its four branches, below.

- A material file is the material, as a Material Instance in Unreal: besides `surface` and `sheet_thickness_cm`, it names its textures (a path relative to the content folder, the UV set, the green channel flipped or not, the compression format taken over or not), constant values that stand in for or multiply its maps, its tiling, its mode (opaque, cutout, foliage, glass), its cutout threshold, two-sided, and its emissive colour and intensity in nits. A layered material names three materials instead of maps.
- A material without a file, or whose file names no texture, takes what the glTF carries: base colour, metallic-roughness, occlusion, normal and emissive textures and factors, the emissive strength, the alpha mode (`MASK` cutout, `BLEND` glass) and double-sided. When two models disagree on such a material, the first read wins and the panel lists the conflict.
- Only the surface type and the thickness are compared with the server; what is drawn is not. The server reads material files and ignores the fields it does not use.
- Import reads the tangents, the second UV set and the first vertex colour. A mesh without tangents gets computed ones and a warning, since a normal map baked in MikkTSpace may then show seams.
- Export from Substance Painter: the predefined template "glTF PBR Metal Roughness" (base colour, occlusion-roughness-metallic, normal in the OpenGL convention, emissive), PNG. A material used as a layer adds a height map: in the export template, an output named `$textureSet_Height` that takes the Height channel in grey, 8 bits, PNG. Export from Blender adds to the procedure of step 6a: Data > Mesh > Tangents on; Data > Mesh > Vertex Color "Active" when the model is painted for layers; both UV maps exported when the second is used.
- Layers are painted in Blender in a Color Attribute of type Color (floating point, on vertices), not Byte Color: the engine reads the exported values as linear, and a Byte Color attribute is stored in sRGB, which moves the middle of a transition. Black shows the first layer, red brings the second, green the third; blue is left for puddles.
- Sample assets committed to the repository have textures of 2K at most; 4K is tested from a `local` folder.

Built in step 8's first branch (`step-8-opaque-material`): every field below is optional, and whatever a file leaves out comes from the glTF.

```ron
(
    surface: "wood",
    sheet_thickness_cm: 2.0,
    mode: Cutout,                     // Opaque, Cutout, Foliage or Glass (fourth branch, below)
    base_colour: (texture: "textures/T_Crate_BaseColor.png", uv: 1, colour: (1.0, 1.0, 1.0)),
    normal: (texture: "textures/T_Crate_Normal.png", flip_green: true),
    orm: (texture: "textures/T_Crate_OcclusionRoughnessMetallic.png", occlusion: 1.0, roughness: 0.8, metal: 0.0),
    emissive: (texture: "textures/T_Crate_Emissive.png", colour: (1.0, 0.2, 0.1), nits: 800.0),
    tiling: (2.0, 2.0),
    cutout_threshold: 0.5,
    two_sided: true,
)
```

- A texture is a PNG file named by its path in the content folder. `uv: 1` reads the second UV map; a model without one reads its first and the panel says so. `flip_green` reads a normal map in the DirectX convention (Unreal's own); glTF, Blender and Substance Painter's glTF template use OpenGL's.
- A value stands in for a missing map and multiplies a present one, as glTF factors do. `orm` names one packed map for occlusion (red), roughness (green) and metal (blue); without it, the glTF's separate occlusion and metallic-roughness maps are used. Occlusion only darkens the light of the sky, never the sun's.
- `nits` is the intensity of an emissive colour of 1, in cd/m²; without it a glTF emissive of 1 is 100 cd/m², the reference white of a screen (set with the owner on 2026-12-20, see `docs/decisions.md`). `tiling` repeats the maps read through the first UV map.
- `mode: Cutout` discards what is under `cutout_threshold` (0.5 by default, Unreal's Opacity Mask Clip Value) and keeps the outline in the smaller versions of the texture, so that a cut-out surface does not thin out in the distance. A glTF exported with Blend is drawn as glass since the fourth branch.
- The drawing file of the cache moved to version 5: it keeps each part's glTF material, tangents, second UV map and vertex colour; older caches are rebuilt by themselves. Version 6, with the third branch, also keeps whether a part was painted. The material is laid together when the map is read, so editing a material file or one of its textures imports no model again.
- The panel lists, besides the problems of steps 6a and 6b: a texture a material file names that cannot be read, a model that wears a material with a normal map but was exported without tangents, a second UV map asked for and missing, two models exporting the same material differently (the first in the order of their paths wins), and a glTF material that cannot be drawn yet. It names the material at the centre of the screen.
- Khronos test models in `content/samples/calibration/` (see `CREDITS.md` there and `docs/decisions.md`) are placed in a gallery on the test ground, north-east of the sample models, seen from (24, 10) above the front row, looking north and a little east.

Built in step 8's second branch (`step-8-texture-compression`), checked and validated by the owner in game on 2026-12-20:

- Every texture is compressed for the graphics card when the map that uses it is read, in the format its role calls for: base colour, ORM and emissive in BC7, normal maps in BC5. A map of a material file may say `compression: Uncompressed` to keep its texture as exported, for small text or pixel-sharp patterns, at four times the memory: `base_colour: (texture: "textures/T_Sign.png", compression: Uncompressed)`. Nothing else takes the format over.
- A texture in BC7 is shown at once in a fast compression (about 0.2 s for 2048 by 2048 with its levels on the owner's PC), then compressed again at high quality (about 0.65 s) by the thread that reads the content, one texture at a time, and swapped in place. BC5 and uncompressed textures are made once.
- The cache holds each compressed texture in `imported/textures/<fingerprint>.fast.texture` or `.high.texture`, the fingerprint covering the picture, its role, its cutout threshold and its format. The fast file goes once the high-quality one is written. A launch finds the high-quality one and shows it at once, without decoding the PNG or making its smaller levels; a launch before the refinement finished finds the fast one and refines it. A damaged file is made again; deleting `imported/` is still always safe.
- A picture saved again while its texture waits to be refined is not refined from the new picture: the next reading of the content brings it as a new texture, shown fast and refined in turn.
- The import program compresses at high quality every texture the maps of the content use, after importing the models, so that a client started afterwards shows them at once in their final form. The reference images do the same.

Built in step 8's third branch (`step-8-vertex-layers`):

```ron
(
    surface: "concrete",              // what a round meets, whichever layer it hits
    layers: (
        materials: ("M_Layer_Brick", "M_Layer_Plaster", "M_Layer_Dirt"),
        sharpness: 0.5,               // 0 soft to 1 sharp; 0.5 when left out
    ),
)
```

- A layered material file names exactly three material files, close to Unreal's Material Layers; besides them it holds only its surface type and sheet thickness. Each layer keeps its own textures and tiling and stays usable alone on other models.
- A material that can be a layer may name a height map: `height: (texture: "textures/T_Brick_Height.png")`, white high, black low, compressed in BC4. A layer comes first in the low places of the one under it (paint in the joints of a brick); a layer without height map mixes as painted.
- A layer that is missing, unreadable or layered itself makes the whole material show the missing-texture pattern; a layer that is cut out or two-sided is drawn opaque and from one side. The panel says both, and names a model that wears a layered material without vertex colour, which then shows its third layer everywhere.
- Editing a layer's file, or one of its textures, shows at once on every layered material that names it, without importing a model again.
- The wall of the gallery, `content/samples/SM_Wall_Layers.glb` (4 m by 3 m, a window, a grid of 10 cm so the paint has vertices to sit on), was made by the assistant in Blender 4.5 at the owner's request. Its three layers, brick, plaster and dirt, wear textures generated by code (`coriolis_samples`) and written once as PNG files in `content/samples/layers/` by `cargo run -p coriolis_import --example sample_textures`; they are imported like any exported texture, and a test fails if they no longer match what the code generates. Their material files are `content/materials/M_Layer_*.ron` and `M_Wall_Layers.ron`.

Built in step 8's fourth branch (`step-8-foliage-and-glass`):

```ron
(
    surface: "glass",
    sheet_thickness_cm: 0.6,
    mode: Glass,
    // Its alpha is the dirt that covers the glass, its colour the dirt's.
    base_colour: (texture: "samples/window/T_Window_Glass_BaseColor.png"),
    // Its roughness: smooth where the glass is clean, rough under the dirt.
    orm: (texture: "samples/window/T_Window_Glass_OcclusionRoughnessMetallic.png", occlusion: 1.0, roughness: 1.0, metal: 1.0),
    // The colour clean glass gives what is seen through it, and how much of
    // it it hides, from 0 to 1.
    glass: (tint: (0.92, 0.97, 0.95), opacity: 0.05),
)
```

```ron
(
    surface: "grass",
    mode: Foliage,
    // The colour the leaf lets through when the sun is behind it, times its
    // map if it names one.
    subsurface: (texture: "textures/T_Leaf_Subsurface.png", colour: (0.6, 0.8, 0.2)),
)
```

- `mode: Glass` is Unreal's translucent material: drawn after the opaque scene, it reflects the sky and the sun, lets through what lies behind it tinted, and lights its dirt as an opaque surface. A cut-out threshold cuts holes in it by the alpha of its map, which is then no longer dirt. `mode: Foliage` is Unreal's Two Sided Foliage: always two-sided, cut out when the glTF or the file says so, lit from behind in its subsurface colour. `subsurface` without `mode: Foliage`, or `glass` without `mode: Glass`, is a problem in the panel.
- Without a file, a glTF material becomes glass when it is exported with Blend or with a transmission (Blender's Principled BSDF Transmission, which the exporter writes as `KHR_materials_transmission`), and foliage when it carries `KHR_materials_diffuse_transmission`, whose colour and map become the subsurface colour. Its transmission map, its diffuse transmission map and a volume (`KHR_materials_volume`) are not read and the panel says so: the glass is a thin pane.
- The drawing file moved to version 7: it keeps the transmission and the diffuse transmission of each part's glTF material.
- The north row of the gallery, seen against the sun by the reference view `foliage_and_glass`, holds four more Khronos models (`DiffuseTransmissionPlant`, `CompareAlphaCoverage`, `GlassBrokenWindow`, `TransmissionOrderTest`, see `content/samples/calibration/CREDITS.md`) and `content/samples/SM_Window_Panes.glb`, made by the assistant in Blender 4.5: a frame of 1.2 m by 1.5 m and two dirty panes 12 cm apart in one object, the second one's texture mirrored. Its dirt is generated by `coriolis_samples` and written once in `content/samples/window/` by `cargo run -p coriolis_import --example sample_textures` (the example that writes the layers too, renamed from `layer_textures`); its material files are `M_Window_Glass.ron` and `M_Window_Frame.ron`.
- A light is declared as in Unreal, in physical units, in three places (built in the third branch of step 9). On a map, as a light actor: a file of the map's folder whose content is `(light: (...))` instead of an object's, its position and rotation in the world (`content/maps/test_ground/room_bulb.ron` is a commented example). In the settings file of a model, as a list `lights: [...]` placed relative to the model, as a Blueprint holding a mesh and its lights: every copy brings them, turned and scaled with it (scale changes neither lumens nor reach). On one placed copy, as an override of a component of one instance: `lights: [(light: Name("bulb"), on: Some(false)), (light: Index(1), lumens: Some(500.0))]` changes only what it names of the light it names, by its `name` or its place in the model's list. A light has a `shape` (`Point`, or `Spot(inner_angle, outer_angle)` in degrees as Unreal's cone angles, the outer at most 80), `position`, `rotation` (Blender's XYZ Euler in degrees; a spot points down its local −Z, as a Blender spot), `lumens` (up to 1,000,000), `colour` (`Rgb` in linear light, or `Temperature` from 1,667 to 25,000 K), `attenuation_radius` (10 m by default, at most 200), `casts_shadow` (yes by default), `mobility` (`Immobile` by default, or `Mobile`), `priority`, an optional `switch` the server sets (see `networking.md`), `on` as declared, and for a model's light an optional `glow`, the name of one of the model's materials whose emissive follows the light: lit with it, dark when it is out. A wrong value is refused with its field and the place of the light in its list: a broken light file keeps the light as it was, and a copy whose override cannot apply brings no light, each a problem in the panel. Lights are read again with the map, nothing is imported for them, and they change nothing of what the server collides against. A map declares its latitude and north in a settings file, as Unreal's World Settings, and a model in a `local` folder may be placed by a file in a `local` folder of the map (Sponza): both built in the first branch of step 9 (see Status).

Decided by the owner on 2026-12-21 while planning step 10 (`docs/plans/step-10-indirect-light.md`):

- Walls, floors and ceilings are modelled as closed volumes at least 10 cm thick, never a single plane, as Epic advises for Lumen: indirect light comes from probes about a metre apart, and a thinner wall lets the light of one side glow on the other, so a dark room beside a sunlit one would show a player hidden in it. The walls of the engine's sample scenes are 20 cm. Until the editor can warn about single planes nothing checks it: in Blender, a wall is a box, or a plane given its thickness by a Solidify modifier applied at export (Mesh > Apply Modifiers). See `world.md` for the pair of rooms of the test ground that measures the leak.

## Open questions

- A dense model without a UCX_ volume makes characters collide with every drawn triangle, which can freeze a server: walking into the ice axe of the LOD alley (229,012 triangles) took up to 0.25 s per step of simulation, and into its copy at a tenth of the size up to 1.4 s. Until it is planned (for instance a convex hull made at import above a number of triangles, with a mention in the panel), `content/samples/SM_Ice_Axe.ron` sets the axe's movement channel to `Ignore`, at the owner's choice on 2026-12-19.
- Removing from `imported/` the cache files of assets that no longer exist.
- Asset database: stable identifiers, renaming or moving an asset without breaking what refers to it, cooking.
- Generating simple collision when a model has no `UCX_` volume.
- Making levels of detail faster at import: the ice axe takes about 2 s, mostly to measure the real error of each level (see `docs/decisions.md`).
- Integration of `egui` with the Vulkan renderer.
- Storage tool for game assets (Perforce or self-hosted Git with large files), to decide when the first artist joins. Asked again by the owner on 2026-12-20, as asset files grow: the assistant's recommendation is Git with LFS for the game's repository (Unreal-style file locking exists in LFS), Perforce later if the team or the binary volume outgrows it; the engine's repository holds only small sample assets.
- Terrain, shader graph, animation graph and effects editors.
- Warning about a wall, a floor or a ceiling modelled as a single plane or thinner than 10 cm, at import or in the editor.
- Telling the artist that a texture is still in its fast compression, as Unreal's "Compiling Shaders" counter does, so that a picture about to sharpen is not judged final. Asked by the owner on 2026-12-20 for the editor; the client shows nothing of it for now.

## Status

Third branch of step 9 built on 2026-12-21 in the branch `step-9-lights`: lights on maps, in the settings of models and overridden by placed copies, as above (`coriolis_core::content::light`: `LightSettings`, `LightShape`, `LightColour`, `Mobility`, `LightOverride`, `LightTarget`, `PlacedLight`; `MapEntry` tells an object's file from a light's). `coriolis_import` hands the client the lights of a map and those of each placed copy with its update (`MapUpdate.lights`, `PlacedModel.lights`); nothing is imported again for a light. Headless tests: a light read with its defaults; each value out of range refused with its field, its place and its line; a map light naming its fields under `light` and refusing `glow`; a copy placing the lights of its model turned and scaled with it; an override changing only what it names, and one that cannot apply (an unknown name or index, a cone on a point light, cones out of order) refused with its field; a narrower spot giving more candela for the same lumens; the colour of a temperature of luminance one; in `coriolis_import`, a map handing over its own lights and those each copy brings, overridden, read again without importing anything, the scenery's fingerprint unchanged, a broken light file keeping its light and a copy overriding a light its model lost bringing none. Added afterwards at the owner's request: `content/samples/SM_WallLamp.glb`, made by the assistant in Blender 4.5 (a script, not kept, built it from primitives: plate, arm, stem, socket, a cone shade given a thickness, a bulb, joined in one object with two materials, triangulated, exported with tangents, 1,868 triangles), its settings file `SM_WallLamp.ron` with its light, its materials `M_WallLamp_Metal.ron` and `M_WallLamp_Bulb.ron`, and its two copies on the test ground (`wall_lamp_west.ron`, `wall_lamp_east.ron`, the second overriding its light to follow `street_lamps`).

First branch of step 9 built on 2026-12-20 in the branch `step-9-sky-and-exposure`. A map's place on Earth is a settings file beside its folder, `content/maps/<map>.ron`, as Unreal's World Settings: `latitude` in degrees (−90 to 90) and `north`, the bearing of the map's +Y axis clockwise from true north seen from above, in degrees (0: +Y is north and +X east; 90: +Y is east). A missing file gives latitude 45 and north 0, a bad one is reported and the defaults are used; it is neither a map nor a placed object. The test ground stands at 48.86 degrees (Paris) and the generated district at 50.45 (Kyiv), north 0 for both, test values. Placed objects in any subfolder of a map were already read, so a file in `content/maps/test_ground/local/` places a private model for the client and the server alike. Sponza (Khronos' glTF of Crytek's, under Crytek's licence) is checked that way, never committed: downloaded into `content/local/Sponza/`, its 65 JPEG textures converted to PNG with its `.gltf` naming them, since the engine reads PNG only, and its 25 unnamed materials named after their base colour texture (`M_Sponza_<number>`), since import refuses two materials of one name; then placed at (86, 21, 0) east of the test ground, out of sight of every reference view, reached with the free camera (35 m of void separate it from the ground). Imported in 14.1 s in release (about 4 s for its 262,000 triangles and their levels, 10 s to compress its textures), 32 MB of cache. Its complex collision on the movement channel was not walked. A glTF emissive of 1 now stands for 100 nits (see `rendering.md`), applied when a map is read, so nothing is imported again. Headless test: a map's settings file read and refused with the name of the field.

Not started. Requirements and decisions above were gathered on 2026-12-17 and completed on 2026-12-18; a detailed plan is validated with the owner before any code. Import, step 6a, was planned with the owner on 2026-12-18. The sheet line of a material file and the list of open meshes were built with step 6b on 2026-12-19 (tests in `core.md` and `world.md`); checked and approved by the owner in game the same day.

First branch of step 6a built on 2026-12-19: the content folder and its cache, glTF import with several materials and their base texture, `coriolis_import`, maps of placed objects drawn on top of the generated scene, automatic reimport and its switch, the panel lines. Three sample models exported by the owner (`content/samples/`) are placed on the test ground (`content/maps/test_ground/`); none of them has a texture, so textures were only exercised with generated files. Tests without a window: paths and exact case; fingerprints; the cache envelope; reading `.glb` and `.gltf`, axes, transforms, mirrored objects, materials, missing normals; files cut at every length and with flipped bits; the cache reused, invalidated by each kind of change and kept on failure; textures shared, missing, damaged, too large; the three sample models; the command-line program run twice; a map read again and again (a bad file keeps the placement, an unknown model, a model exported again, half an export, a retouched texture, an object removed). Checked on the owner's PC by the assistant, on a GeForce RTX 4070 Ti: the three models read in 3 ms at launch; forty simulated exports in a row of a model, a 1024 texture and a placed object, with graphics memory flat (14.72 to 14.79 MB throughout, back to 9.13 MB once the textured model is removed); a broken model and a broken placed object keeping what was shown; validation layers on and silent in a debug build; both flights of the district identical to step 5b apart from timing noise. Benchmark: a model of a hundred thousand triangles imports in 0.12 s, a 4096 texture decodes in 0.05 s. Not checked: the look of the models on screen (the owner's check), real textured exports from Blender, Linux outside CI. Models were drawn but nothing collided with them until the second branch.

Fourth branch of step 8 built on 2026-12-20 in the branch `step-8-foliage-and-glass`: the modes `Foliage` and `Glass` of material files, the glTF extensions of transmission, the drawing file in version 7, the north row of the gallery. Headless tests in `coriolis_import`: a blended or transmissive glTF material drawn as glass and a diffuse transmissive one as foliage; glass a file sets up clear but where its map is dirty; foliage taking the subsurface map and colour of its file; the extensions read from a glTF file, with the warnings for what is not read; the panel's problems of the test ground with the new models; the window's textures matching what the samples generate.

Third branch of step 8 built on 2026-12-20 in the branch `step-8-vertex-layers`: layered material files, height maps, the drawing file in version 6, the layered wall of the gallery. Headless tests in `coriolis_import`: three layers resolved with their height maps, a layer missing, unreadable or layered showing the missing pattern with the problem said, a cut-out or two-sided layer drawn opaque from one side; a map read again with a layered material, a model without paint named, a layer file removed; the wall imported painted and the size it was made; the committed layer textures equal to the generated ones; vertex colour present or not on import; a BC4 height map at an eighth of the memory, decoded close to its source. Checked and validated by the owner in game on 2026-12-20. Not checked: an export with a height map from Substance Painter, a wall painted by hand by the owner.

Second branch of step 6a built on 2026-12-19: the settings file of a model, material files and surface types, collisions that follow a reimport in the client, the panel lines (the surface type aimed at, the materials without a file, whether the server collides against the same placed models). Tests are listed in `world.md`, `core.md` and `networking.md`. Checked on the owner's PC by the assistant: `coriolis_import`, the dedicated server refusing to start after a settings file was added and starting once import had run, a client connecting to it, both flights of the district identical to step 5b apart from timing. Checked and approved by the owner in game on 2026-12-19. Not checked by the assistant: everything on screen (the "surfaces" view, the panel lines, the mention); a reimport from a real Blender with the dedicated server running.
