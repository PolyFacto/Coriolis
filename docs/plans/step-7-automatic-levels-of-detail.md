# Step 7 — Automatic levels of detail

Hand-off for the coding conversations that build step 7. Prepared with the owner on 2026-12-19. Read `CLAUDE.md`, `docs/roadmap.md`, `docs/domains/rendering.md`, `docs/domains/editor.md`, `docs/domains/core.md` and this file, then ask the owner for an explicit go-ahead before writing code.

Since step 5a every object is drawn with all its triangles, however far it is. This step gives every mesh, imported or generated, levels of detail made by the engine, picks one per object from the error it would make on screen, cross-fades between two levels, and stops drawing small distant objects that cannot hide a character. Everything the engine decides by itself has a default and can be taken over by hand.

## Deliverable

Two branches, each ending with a check by the owner.

1. `step-7-lods`:
   - levels of detail generated at import for imported models, and at launch for the generated models and buildings of the district;
   - the settings of a model and of a placed object;
   - the choice of a level per object by the graphics card;
   - the `lods` view mode, F6 freezing the choice too, and the figures of the panel and of the flight report;
   - the LOD alley on the test ground with the owner's model;
   - a new reference report of the district flight;
   - two new reference views.

   Owner check: the coloured view on the owner's models, objects changing level.
2. `step-7-fade-and-disappearance`:
   - the dithered cross-fade;
   - small distant objects left out and their settings;
   - the angle sent by the server, protocol version 8.

   Owner check: the fade, and a copy of the owner's model at a tenth of its size fading out with distance.

## Settled with the owner on 2026-12-19

Every name of a file, field or folder below is a starting proposal; every number is a starting value the owner tunes.

### A general rule: automatic by default, by hand when wanted

The owner's words: everything automatic in the engine keeps automatic as its default, but the artist can take it over when wanted. Recorded in `docs/decisions.md` for the whole engine. For this step it means a setting on the model for each thing the engine decides, and the same setting on a placed object when it makes sense for one copy.

### Models to judge on

- The owner's three sample models have too few triangles to show anything. The owner modelled a quick mid-poly object and accepts that it is public: `samples/SM_Ice_Axe` (`content/samples/SM_Ice_Axe.glb`), committed with this plan, since the reference images that watch it are committed. One object of 229,012 triangles with four materials (`M_Ice_Axe_Red`, `M_Ice_Axe_Grey`, `M_Ice_Axe_Plastic`, `M_Ice_Axe_Handle`), normals but no UVs and no texture: it exercises borders between materials and hard edges, not UV seams, which the headless tests cover. Its four material files (surface types) are written by the first branch. No map places it yet.
- The owner may also put private models in `content/local/` (git ignores any folder named `local` under `content/`) to judge by eye; nothing committed depends on them.
- **The LOD alley**: a row of copies of `SM_Ice_Axe` on the test ground, placed by files of `content/maps/test_ground/`, at 5, 10, 20, 40, 80, 160 and 300 m from a viewpoint, so that every change of level shows in one look. Where it goes on the test ground is chosen while coding, clear of the firing lane and of the lines of fire of step 4a.
- The district stays as it is, without being made denser, so that its flight report compares with the previous steps. This closes the open question of `rendering.md` about a denser district: the gain on dense imported content is judged on the alley.

### How levels are generated

- Each level keeps about half the triangles of the one before (100 %, 50 %, 25 %, ...), as Unreal's automatic LODs do, but without a fixed count: generation stops when a level can no longer be reduced without a gross deformation, when it would keep most of the triangles of the previous one, or below a few hundred triangles. At most eight levels, the number of colours of the view. A model of 100,000 triangles gets six to eight levels; the geometry of a model at most doubles in memory.
- Always preserved: the borders between materials (nothing of one material spreads over another) and open borders (a plane or a wall without a back does not shrink, and no gap opens between two pieces that touch).
- UV seams and hard edges (split normals) are kept at every level by default: the texture never slides and sharp edges stay sharp. A model with many UV islands reduces less well and gets fewer levels; the panel shows it.
- Hand-made levels of detail are still not accepted.

### Settings of a model and of a placed object

In the settings file of a model (`content/samples/SM_Cube.ron` today), all optional:

| What the engine decides | Default | Setting of the model | Also on a placed object |
|---|---|---|---|
| When a level changes | an error of 1 pixel | `detail`, a multiplier: at 2 the model stays detailed twice as far | yes |
| How many levels are used | all those generated | `lod_count`: at 3 the model never goes below level 2, at 1 it always has every triangle | yes |
| How much a level reduces | half the triangles | `reduction`: 0.7 keeps 70 % from one level to the next | no: levels are generated once per model |
| UV seams and hard edges | kept at every level | `keep_seams: false` lets them melt on the distant levels | no, same reason |
| Cross-fade | on, 0.25 s | `fade: false` changes level at once | yes |
| Leaving out when small | `Auto` (the 50 cm rule) | `disappears: Auto / Never / Allowed` | yes |

- `detail` is the equivalent of lowering the Screen Size of one mesh in Unreal; `lod_count` of setting its Number of LODs by hand.
- On a placed object the same fields override those of the model for that copy only (a per-instance override, as in Unreal): one crate looked at closely can stay detailed without touching the others.
- Saving the settings file of a model imports that model again, as it does today; saving a placed object reads it again.

### Choosing a level

- A level is chosen when the gap between its shape and the full model makes less than 1 pixel on screen. The value is in `data/client.ron` and applies when the file is saved.
- It accounts for the resolution, the field of view and, once scopes exist, the magnification: in 4K objects stay detailed farther than in 1080p.
- It is a quality setting that gives no advantage: shots and collisions always meet the full model, and what is drawn differs from it by one pixel at most.
- The district's ten generated models and its buildings get levels too, through the same code as imported models. Buildings, made of boxes with sharp edges, will reduce little; that is expected.

### Dithered cross-fade

- As Unreal's Dithered LOD Transition, for every object: today everything is on classic levels, not only vegetation and characters.
- When an object changes level, both levels are drawn for 0.25 s (in `data/client.ron`): the old one disappears pixel by pixel through a pattern, the new one appears in the holes.
- An object that just changed level must go about 15 % beyond the threshold before going back, so that a player standing on the limit sees nothing flicker.
- **Provisional, to be written as such:** until the temporal anti-aliasing of step 9 the pattern shows for the quarter of a second of a fade, as a chequered grain on the object. Step 9 smooths it into a real fade. The owner accepted it over a sharp change now.

### Small distant objects

- An object stops being drawn when it looks smaller than an angle: about 2 pixels at 1080p with the game's field of view of 60 degrees vertically, about 0.12 degree. A can of 30 cm goes at about 140 m, a bottle of 10 cm at about 50 m. (The owner was told about 170 m and 60 m during the preparation, from a rougher estimate; give the corrected figures in the report of the second branch.)
- The rule is an angle, not pixels, so it is the same in 1080p and in 4K. A scope's magnification will divide it when scopes exist.
- The rule is the same for every player and is not a quality setting: the value is the server's and is sent to its clients, like movement and shooting values. It is not in `client.ron`.
- Never left out: characters, and anything that can hide one. By default an object at least **50 cm** in its largest dimension (enough to cover a prone player) is never left out, so only real small objects go (cans, bottles, tools, small debris) and an artist cannot forget a piece of cover. The 50 cm are in the same server file.
- `disappears` takes the rule over: `Never` keeps the object however small; `Allowed` lets it go even when large, for what the artist knows hides nobody (a cable, a thin pole, a grating), under the artist's responsibility.
- In the district almost everything is larger than 50 cm: almost nothing will disappear there. The owner checks with a copy of the alley's model placed at a scale of 0.1.

### What the owner sees

- The `lods` view mode of the debug panel, with Unreal's LOD Coloration colours: level 0 white, 1 red, 2 green, 3 blue, 4 yellow, 5 magenta, then cyan and orange. During a fade the two colours are dithered.
- F6 freezes the choice of levels and what is left out as well as culling: freeze, fly away, see from close which level each object had and what was left out.
- The panel and the flight report gain the objects drawn at each level, the objects fading, and the objects left out as too small. The triangles drawn are already there: that is where the gain reads.
- A new reference report of the district flight under `docs/reports/`.
- Reference images: the district views will change a little in the distance, and the owner validates them or not. Two new views of the LOD alley, one normal and one in the `lods` view, guard against a later change switching levels too early unseen.

### Dependencies

None added. `meshopt` 0.7.0, already approved for clustering and decimation, embeds meshoptimizer 1.3, whose simplifier keeps borders locked, preserves attribute seams unless asked otherwise (`Permissive`), weighs attributes (`simplify_with_attributes_and_locks`) and reports the error of what it made. The pure Rust port that was to be reconsidered here brings nothing more; the owner keeps `meshopt`.

## Technical choices

These are proposals for the coding conversation; it may change them, and says so in its report, as long as what the owner sees stays as settled above.

### Generation

- In `coriolis_geometry`: from a `Mesh`, the chain of levels, each cut into clusters as today, with the error of each level in metres (the largest distance between its surface and the full mesh, as meshoptimizer reports it, scaled back from its relative error). A level is accepted only if it drops at least a named share of the triangles of the previous one.
- A model is several parts, one per material. Each part is reduced on its own with its border locked: that is what keeps both the borders between materials and the open borders. All the parts of a model change level together; a part with fewer levels stays on its last. The error of a level of the model is the largest of its parts.
- Normals and UVs are weighed as attributes so that the shading does not drift. With `keep_seams: false` the simplifier is allowed to cross seams (`Permissive`) from level 2 on.
- Imported models: in `coriolis_import`, stored in the drawing file of the cache, whose format version goes up so that every cache rebuilds itself. `reduction` and `keep_seams` are part of what makes the cache file; `detail`, `lod_count`, `fade` and `disappears` are read at drawing time and need no reimport.
- Generated meshes of the district and of the test ground: at launch in the client, where they are clustered today. Measure what it adds to launch and report it; if it is more than about a second, say so to the owner before caching anything.
- The server compiles none of this. The settings file of a model is also read by the server for its collision: the new fields must be accepted there and ignored. LOD settings are not part of the fingerprint compared with the server; `disappears` is, since what can be left out must be the same for everybody.

### Choice on the graphics card

- The renderer keeps every level of every mesh in its tables; a placed object records its mesh, the bound of its error per level, its settings and its largest dimension.
- The choice is per object and is made by the graphics card each frame, from the nearest point of the object's bounding sphere, so that it errs towards detail. The suggested shape: a compute pass per object before drawing that picks the level, updates the fade state and writes the runs to draw, followed by an indirect mesh-shader draw; it also prepares the compute fallback. Choosing in the task shader of each run instead is acceptable if measured cheaper. Either way the rules exist in Rust too, as `coriolis_render::culling` and `occlusion` do, and are tested without a graphics card.
- Occlusion in two passes keeps working: what was visible last frame is remembered per object and level.
- Moving objects (other players' hit zones) have no levels and are never left out.

### Fade

- The fade state of an object (the level it leaves, the level it goes to, when it started) lives in graphics memory and is updated by the choice pass from the frame's time. Both levels are drawn with complementary patterns in screen space, so the object is never seen through.
- The hysteresis of 15 % is a named constant.

### Left out when small

- The angle and the size of 50 cm are a server data file followed while it runs and sent to its clients, as the surface list is. Suggested: `data/visibility.ron`, record type in `coriolis_sim`. Protocol version 8.
- With F6 the rule is judged from the frozen viewpoint.

### Client

- `data/client.ron` gains the error threshold in pixels and the fade time.
- The `lods` view mode, accepted by flight files and `data/reference_views.ron`.
- The new lines of the panel and of the report.

## Build order

First branch:

1. Generation in `coriolis_geometry` with its tests and benchmark.
2. Imported models: settings of the model, the cache with its new version, reimport.
3. Settings of a placed object.
4. The renderer: levels in the tables, the choice by the card, the rules in Rust and their tests.
5. Generated meshes of the district and the test ground.
6. The `lods` view, F6, the panel and the report.
7. The alley with the owner's model, the two reference views, the reference report.

Second branch:

1. The fade on the card and its setting.
2. The server's visibility values, sent to clients, protocol version 8.
3. Leaving out small objects, `disappears` on the model and the placed object, its figure.
4. The copy at a tenth of the size in the alley.

Update `docs/domains/rendering.md`, `editor.md`, `core.md` and `networking.md`, `docs/decisions.md` for anything decided while coding, and the roadmap, in the same change as the code.

## Headless tests

- Generation: each level has fewer triangles than the one before and no more than its target share, within a margin; generation stops on a mesh that cannot be reduced (a cube) and below the floor of triangles; at most eight levels; the same mesh gives the same levels every run; the reported error bounds the real distance between a level and the full mesh on a sample of points.
- Borders: the vertices on a border between two parts and on an open border are still there, at the same place, at every level; a plane does not shrink.
- Seams: with `keep_seams` on, no vertex of a UV seam or a hard edge is moved at any level; with it off, the levels from 2 on reduce more on a model with many islands.
- Settings: read and validated (a `reduction` outside its range, a `lod_count` of 0, a `detail` that is not positive are refused with the name of the field); a placed object overrides only what it names; a reimport is triggered by `reduction` and `keep_seams` and not by the others; the server reads a settings file with the new fields.
- Cache: a cache of the previous version is rebuilt; the levels read back identical.
- Choice: the projected error of a level grows with resolution and shrinks with distance and field of view; the level chosen never has an error above the threshold times `detail`; `lod_count` caps it; the nearest point of the sphere is used; hysteresis keeps a level within 15 % of the threshold.
- Fade: a fade lasts its time and ends on the new level; `fade: false` changes at once; the two patterns never cover the same pixel and together cover every pixel.
- Left out: an object under the angle is left out, the same object at 50 cm or more is not, `Never` and `Allowed` take over both ways, a moving object never is; the angle does not depend on the resolution.
- Visibility values: read and validated, sent to a client, a saved file reaches the client; a client of step 6b is refused.
- The figures of the panel and of the report with the new lines.
- Every test of the previous steps keeps passing.

What only the owner's machine can check: the levels, the fade and the disappearances on screen.

## Benchmarks

- New: generating the levels of the hundred-thousand-triangle model of the import benchmark.
- The existing import benchmark of that model will slow down by the time of generation, and CI fails beyond 15 %. Keep the existing benchmark measuring the same work as before (reading and clustering) and measure the generation apart, so that the comparison with the base branch stays meaningful; say so in the report.
- The flight report of the district, compared with the step 5b and 6a reports: triangles drawn first, frame time with the lightness of the district on this card in mind.

## Risks

- **The reference images and fades.** The views are drawn after 120 warm-up frames, which may last less than 0.25 s without waiting for the display: every fade must be over when a view is drawn. Make the drawing of reference views wait for fades to end, or draw them without fades, and test that a view drawn twice is identical.
- **Replays** run without waiting for the display, so fades last fewer frames than in game; the report stays comparable from run to run, which is what matters.
- **Large objects.** A building is one object: from inside it, the nearest point of its sphere is the camera, so it stays at level 0. That is the right answer until the cluster hierarchy chooses detail cluster by cluster.
- **Models that reduce badly** (many UV islands, many hard edges) get few levels; the panel and the view show it; `keep_seams: false` is the artist's lever.
- **Launch time** of the client with the district's levels generated at launch, above.
- **Scaled placements**: the error and the largest dimension follow the scale of the placed object; a non-uniform scale takes its largest axis.
- **Size of the step**: if the first branch grows beyond one conversation, stop once the coloured view on the alley can be checked and say what is left.

## Owner check

First branch:

1. Open the test ground, walk along the LOD alley in the `lods` view: colours change with distance; walk back: they change back.
2. Change the threshold in `data/client.ron` (1, then 2 or 3), save, see the levels change farther or nearer.
3. Set `detail: 2.0`, then `lod_count: 1`, on the model, then on one placed copy only.
4. Freeze with F6 in the district, fly away, see the levels from close.
5. Look at the panel's figures and at the reference report against the previous one.
6. Validate the changed district views and the two new views of the alley, by name.

Second branch:

1. Walk along the alley in the normal view and watch a level change: the grain of the fade for a quarter of a second, then the new level.
2. Stand still on a limit: nothing flickers.
3. Back away from the copy at a tenth of its size: it disappears; set `disappears: Never` on it, it stays.
4. Set `disappears: Allowed` on a large copy and back away.
5. Change the angle in the server's file, save, see the distance change.

## Out of scope

The cluster hierarchy and continuous detail; levels chosen per cluster; impostors and billboards for vegetation; the magnification of scopes, which do not exist yet, beyond writing the rules so it can enter; skeletal meshes and characters on levels; streaming levels in and out of memory; generating simple collision from a level; making the district denser; the temporal anti-aliasing that smooths the fade (step 9); graphics settings; the editor's LOD panels.
