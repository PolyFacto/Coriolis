# Step 5b — Occlusion and reference images

Hand-off for the coding conversation that builds step 5b. Prepared with the owner on 2026-12-18 and changed the same day: see "Changed on 2026-12-18" below. Read `CLAUDE.md`, `docs/roadmap.md`, `docs/domains/rendering.md` and this file, then ask the owner for an explicit go-ahead before writing code.

Step 5a left a renderer that culls what is out of view or faces away. On the district it still draws 59,020 of 170,303 clusters on average, most of them behind a wall. This step stops drawing what is hidden behind something else and gives the owner a key to see what was left out.

## Changed on 2026-12-18

The step was first planned in two branches: automatic reference images drawn by CI, then occlusion under their guard. When the first branch started, the owner asked what the images were for and whether the step could do without them. Decided by the owner, on the assistant's recommendation:

- Occlusion and the freeze are built now, in one branch.
- The proof that occlusion leaves out nothing visible is made on the owner's PC, as step 5a did: the six fixed views are captured before and after, and compared pixel by pixel.
- The automatic reference images on CI are postponed, not given up. They are planned again with the owner before step 7 or step 8, when the picture becomes harder to check by eye. What was settled about them is kept at the end of this file.

Reason: a whole branch of infrastructure would have come before anything the owner can see or measure in game, and the same proof can be had at once on the owner's PC. What is lost meanwhile: nothing watches the picture between steps, so a regression is only seen if the owner or the assistant looks.

## Deliverable

- Occlusion by the graphics card, for objects then clusters, moving objects included, with never a missing object.
- F6 freezes the culling.
- The figures panel and the flight report say how many clusters were hidden.
- The reports of both flights before and after occlusion.
- The six fixed views captured before and after on the owner's PC, with the count of pixels that differ.

## Settled with the owner on 2026-12-18

Every number below is a starting value; values that are tuned go in a data file.

### Occlusion never leaves an object out

- Each frame, what was visible in the previous frame is drawn first; everything else is then tested against the depth just obtained, and what has just come into sight is drawn in the same frame. Walking past the corner of a wall or turning fast, whatever must be there is there from the first frame.
- Rejected: testing against the depth of the previous frame only. It is simpler and a little cheaper, but an object or a player coming into sight can appear one frame late, exactly when a corner is passed.
- Occlusion judges whole objects, then their clusters, and applies to moving objects (other players' hit zones) as well.
- Told to the owner: the district is drawn in half a millisecond on the owner's card, so the frame time may not fall and may even rise a little while the triangles drawn drop. Clusters and triangles drawn are what proves occlusion works.

### Freezing the culling

- F6 freezes the culling: the engine keeps deciding what to draw from where the view was when the key was pressed. F6 again brings everything back. F1 to F5 are taken.
- It works on foot as well as from the free camera: the owner freezes at eye level in a street or a room, switches to the free camera with F1 and flies away to look at a world with holes in it.
- The frozen field of view is drawn as lines, a pyramid starting where the view was frozen, so that from afar one still knows where one was looking from.
- A clearly visible mention, "culling frozen", is on screen for as long as it lasts.
- The figures panel gains one line, clusters culled because hidden, beside "out of view" and "facing away". The flight report gains the same line.
- Rejected for this step: a view mode that draws what was left out as a coloured ghost instead of leaving it absent. It is a second drawing path to write and keep; the world with holes and the figures are enough to judge. It can be added later if the owner misses it.

### The proof that nothing visible is left out

Six views, captured on the owner's PC at 1920 by 1080, vertical field of view 60 degrees. Position in metres, yaw and pitch in radians.

| View | Scene | Mode | X | Y | Z | Yaw | Pitch | What it guards |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Avenue | district | normal | 0 | -142 | 1.7 | 0 | 0 | The sight line of 300 m |
| Overview | district | normal | 55 | -20 | 45 | 1.222 | -0.6555 | The whole district, thousands of objects |
| Street | district | normal | 45 | 0 | 2 | 1.5708 | 0 | Fronts seen close, rooms through the windows |
| Room | district | normal | to choose | | | | | Where occlusion leaves almost everything out |
| Firing lane | test ground | normal | to choose | | | | | The other scene, so that it does not break silently |
| Overview, clusters | district | clusters | 55 | -20 | 45 | 1.222 | -0.6555 | Any change in how models are cut |

- The first three are the views captured in step 5a. The coding conversation chooses the room (at eye level, inside a furnished room, looking at a wall with the rest of the building and the district behind it) and the firing lane (from the firing point, down the 300 m), and writes them in `docs/domains/rendering.md`.
- The six views are captured with the renderer of step 5a before any code of this step is written, then again once occlusion is built, the way `docs/plans/step-5a-second-branch.md` describes: a flight file whose views are all the same line, replayed with `--replay`, and a capture of the client's own window. The captures stay outside the repository, under `reports/`, which git ignores.
- Before and after are compared pixel by pixel. Step 5a found at most 5 pixels of 2 million differing visibly between two renderers, on edges; the same order is expected here. A missing object or a changed colour is a defect of occlusion, to fix before the owner's check. The counts are given to the owner in the end report, with the images.
- This proof covers six viewpoints once. The owner's check, walking and turning past corners, covers what the six views do not.

### The district stays as it is; a second flight on foot

- The district is not made denser. That would make the two reports of step 5a impossible to compare with the next ones; the question comes back by itself at step 6a with the owner's models.
- The supplied flight `data/flights/district.ron` is kept and replayed after occlusion, for continuity. It spends most of its time in the air, where almost nothing hides anything, so it will show occlusion little.
- The owner records a second flight, entirely on foot: up the avenue, into a street, into a building, up the storeys, through rooms; one to two minutes. The owner recorded it on 2026-12-18 with the client of step 5a; it is supplied as `data/flights/district_on_foot.ron`, committed with this plan: 6,189 views, about 1 min 45, from the start point up the whole avenue, into a street and a building, up to its second storey (eyes at 8.3 m), through rooms there and back down to the street. It is replayed on the renderer of step 5a before any code of this step is written: the report "before". Do not replace it: the reports before and after would no longer compare.

### One branch

- Occlusion, the freeze, the figures and the reports are one branch and one coding conversation.
- No dependency is added by this step.

## Technical choices

These are the preparation's proposals. Depart from one when the code shows a better way, and report it to the owner at the end.

- **Two passes over a pyramid of depths.** The renderer remembers, for each cluster of each object of the scene, whether it was drawn in the previous frame. First pass: clusters remembered as drawn, still in view and facing the camera, are drawn. A pyramid of depths is then built from the depth buffer, each level keeping the farthest depth of the four texels under it (the smallest value, depth being reversed). Second pass: every object, then every cluster not drawn in the first pass, has its bounding sphere projected to a rectangle on screen and compared with the pyramid at the level where the rectangle covers about two texels by two; what is not hidden is drawn. The second pass also tests again what the first drew, only to update what is remembered. A sphere that crosses the near plane is never hidden.
- **Moving objects.** They are sent again each frame and have no stable place to remember from: all of them are judged in the second pass. They are never missing either.
- **The first frame, and a new scene.** Nothing is remembered, so everything goes through the second pass.
- **The rules proven on the CPU.** The projection of a sphere to its rectangle, the choice of the level and the reduction of the pyramid also exist in `coriolis_render::culling`, tested headless for the property that matters: a sphere with a point nearer than everything in front of it is never judged hidden. The shaders are a transcription, sharing constants through `shader_interface.rs`.
- **Freezing.** While frozen, the viewpoint used for culling, the pyramid and what is remembered stay those of the last frame before the key; the scene draws exactly the clusters that frame drew, from the current camera. Moving objects are judged against the frozen viewpoint and the frozen pyramid. The pyramid of lines goes through the debug lines of step 2. A replay ignores the freeze.
- **Figures.** One more counter, clusters hidden, counted by the shaders like the others; "objects left after culling" now accounts for occlusion. The renderer's description in the report says so.
- **Video memory.** The pyramid and what is remembered add to the figure the panel shows; say by how much.
- **The window changes size.** The pyramid follows the depth buffer.

## Build order

1. Before any code: the owner's flight on foot replayed on the owner's PC with the renderer of step 5a, `docs/reports/step-5b-district-on-foot-before.txt`; the room and the firing lane chosen; the six views captured.
2. The rules of occlusion in Rust, with their tests.
3. The pyramid, the two passes, what is remembered; moving objects.
4. The counter, the panel, the report.
5. F6, the pyramid of lines, the mention on screen.
6. The six views captured again and compared with those of point 1.
7. Both flights replayed on the owner's PC: `docs/reports/step-5b-district-occlusion.txt` and `docs/reports/step-5b-district-on-foot-occlusion.txt`, compared in the end report with `step-5a-district-cluster-renderer.txt` and with the "before" of the flight on foot.

Update `docs/domains/rendering.md`, `docs/domains/platform.md` if the keys are listed there, `docs/decisions.md` for anything decided while coding, and the roadmap, in the same change as the code.

## Headless tests

- Occlusion rules: over many random spheres and depth pyramids, a sphere with a point in front of everything is never hidden; the rectangle of a sphere contains the projection of every point of it; the level chosen covers the rectangle; each level of a pyramid holds the farthest depth of what is under it, for odd sizes too.
- The figures of the panel and of the report with the new counter.
- Every test of the previous steps keeps passing.

What only the owner's machine can check: the picture, the freeze, and the performance. CI draws nothing in this step.

## Benchmarks

None is added: nothing new runs on the CPU in a frame beyond handing the card a few more values. The flight reports are the measure of this step. If building the pyramid or the second pass turns out to need CPU work per object, add its benchmark to the list CI compares.

## Risks

- The picture must not change. If a view captured after differs from the one captured before by more than a few edge pixels, the fault is in occlusion until proven otherwise.
- A sphere test against a pyramid is deliberately cautious: it draws some things that are hidden. Do not sharpen it at the price of ever leaving out something visible.
- Occlusion costs two passes and a pyramid; on a scene this light the frame time may rise. Say so with the reports rather than tuning for the figure.
- Mesh shaders on Radeon and Intel remain unmeasured, as in step 5a. Write down what was not verified.
- Validation layers must stay silent on the new path.
- Two frames in flight: keep it, or the reports no longer measure the same thing.
- With the reference images postponed, nothing automatic watches the picture after this step. Say so again in the end report.

## Owner check

1. Launch the client on the district and on the test ground: nothing looks different, nothing appears late when turning or passing a corner.
2. In a street, at eye level: F6, then F1, fly away and see what the engine left out; the pyramid shows where the view was frozen. F6 again brings everything back.
3. The same from inside a room.
4. Read the figures panel while walking: clusters hidden, clusters drawn, triangles drawn.
5. Compare the four reports: both flights, before and after.
6. Look at the six views before and after, with the count of pixels that differ.

## Out of scope

Automatic reference images on CI, postponed (see below); making the district denser; the ghost view of what was left out; a switch to turn occlusion off; levels of detail and leaving out small distant objects (7); glTF import (6a); materials (8); shadows and anti-aliasing (9); the fallback culling by compute; portals, reconsidered only on measurements of real buildings; hiding from a client the players it cannot see, which is the server's business and belongs to networking.

## Postponed: automatic reference images

**Changed by the owner on 2026-12-19:** the reference images are drawn on the owner's PC, not by CI, because drawing in software on GitHub's machines would lengthen every run (see `docs/decisions.md`). "CI on Linux is the reference", the CI parts of "The six views on CI", "A CI job of its own" and "Replacing references" no longer hold. The six views, the tolerance, `png`, drawing without a window and the comparison remain the starting point of the plan. Planned again with the owner on 2026-12-19: `docs/plans/reference-images-on-the-owners-pc.md`.

Not built by this step. Kept here so that the conversation that plans them again, before step 7 or step 8, starts from what was settled with the owner on 2026-12-18 and asks the owner whether it still holds.

### What was learnt on 2026-12-18

A throwaway job was run once on `ubuntu-latest` (Ubuntu 26.04.1, `mesa-vulkan-drivers` 26.2.4, llvmpipe on LLVM 22.1.2) and removed. It only asked the software device what it offers; it drew nothing.

- Vulkan 1.4, `VK_EXT_mesh_shader` with task and mesh shaders, dynamic rendering and the four features of the table of textures are all offered.
- Its mesh shader limits are above what the renderer asks: 256 vertices and 256 primitives per mesh shader (64 and 124 needed), a task payload of 16,384 bytes, 4,194,304 work groups in total.
- Still not verified: that it draws our scenes correctly, how long six views of 13.7 million triangles take, and whether two runs of the same code give the same pixels.

### CI on Linux is the reference

- Two machines do not draw exactly the same picture, so one must be the reference. It is CI on Linux, drawing with software Vulkan (Mesa's lavapipe), without a window.
- On every change CI redraws the views and compares them with the reference images committed in the repository. A view that differs fails the job, which blocks the merge, and CI offers three images per view for download: the reference, the new one, and the difference highlighted.
- The assistant shows them to the owner in the conversation. If the change is wanted, the owner says so and the new images replace the old ones in the repository; if not, it is a defect to fix.
- CI on Windows keeps building and testing but draws no images: it would need a Mesa built by a third party, for little gain.
- Rejected: the owner's PC as the reference. The images would be exactly what is seen in game, but drawing them would depend on someone remembering to, and a driver update could change them without any change of code.
- What the owner validates is therefore CI's images, not those of the owner's card. What the owner's card shows is still judged by the owner, playing, at the end of each step.
- **Not verified during preparation:** Mesa's software Vulkan lists mesh shaders since Mesa 23.2 (2023), but nobody has run our shaders on GitHub's machines. See "What was learnt on 2026-12-18" above for what has been asked of the device since; drawing with it is the first thing to check. If it cannot be made to work, stop and tell the owner: the fallback is the owner's PC as the reference, which is the owner's decision to take again.

### The six views on CI

- The same six views as above, drawn at 1280 by 720: enough to see a defect, and light for the files a public repository holds for ever, version after version.
- A small tolerance rather than none: when GitHub updates its software Vulkan a few edge pixels may move without our code having changed. A pixel differs visibly when one of its channels differs by more than a threshold; a view fails when more than a given number of pixels differ visibly. Starting values: 8 of 255 per channel, 10 pixels of the 921,600. A handful of edge pixels passes; a missing object or a changed colour blocks. Both values live in a data file. Draw the views several times on CI first: if two runs of the same code already differ, say so to the owner before choosing the values.
- The references would now be drawn by a renderer that already has occlusion; they no longer prove occlusion, they guard what comes after it.

### `png` is approved

- `png` 0.18 is approved: the reference PNG library in Rust (image-rs), pure Rust, MIT or Apache-2.0. Images are compressed without loss and GitHub displays them, so the owner looks at a reference or a difference in one click. It will serve again in step 6a, where textures exported from Blender arrive as PNG.
- Rejected: a format of our own without dependency. About 2.7 MB per image kept for ever in a public repository, not displayed by GitHub, and a PNG library is needed at step 6a anyway.
- What it brings in, checked on 2026-12-18 with `cargo tree` on an empty package: new to `Cargo.lock` are `png` 0.18.1, `crc32fast` 1.5 (MIT or Apache-2.0), `fdeflate` 0.3 (MIT or Apache-2.0), `flate2` 1.1 (MIT or Apache-2.0), `miniz_oxide` (MIT, Zlib or Apache-2.0), `simd-adler32` 0.3 (MIT) and `adler2` 2.0 (0BSD, MIT or Apache-2.0); `bitflags` and `cfg-if` are already there. `miniz_oxide` came in two versions on that day (0.8 through `fdeflate`, 0.9 through `flate2`): `cargo deny` warns about it without failing. Every licence is already allowed by `deny.toml`. Check the list again in the workspace and tell the owner if it differs.
- It must stay out of what the server compiles, as `meshopt`: check with `cargo tree -p coriolis_server`.
- Nothing else is added.

### Technical proposals

- **Software Vulkan on CI, first.** Before anything else, a throwaway change on the branch that makes CI on Linux install Mesa's Vulkan drivers, create the device with the requirements of step 5a (Vulkan 1.3, mesh shaders, the table of 1,024 textures) and log what the device offers. Limits of lavapipe (task payload size, mesh work group counts, descriptor counts) may be lower than those of a graphics card; a limit that the renderer exceeds is told to the owner, not worked around silently. The CI job logs the Mesa version it drew with, so that a difference after an update can be explained.
- **Drawing without a window.** The renderer can be created without a surface and draws into an image of a fixed format and size, which it copies back to memory. What draws the scene is the same code as on screen; only where the picture goes differs. The window path keeps its swapchain.
- **Drawing the views.** A launch argument of the client, handled before any window or event loop is created (CI has no display): it loads each scene through the same code as a game, draws each view once after the warm-up a replay uses, and writes the images. A second argument, or the same one with a directory of references, compares and writes the three images per view under `reports/`, which git ignores, and ends with a failure when a view differs. The CI job uploads that directory when it fails.
- **Where things live.** The views and the two tolerance values in a data file, `data/reference_views.ron`; the reference images under `docs/reference-images/`, one PNG per view, listed in `CLAUDE.md` beside `docs/reports/` and marked binary in `.gitattributes`. Reading and writing PNG stays on the client's side of the workspace, never in `coriolis_core`, which the server compiles; step 6a will move it to where import lives.
- **Comparing.** Pure functions (visibly different pixels, the verdict, the difference image) tested headless on small images built in the tests.
- **A CI job of its own.** "Reference images", on `ubuntu-latest`, beside the three existing jobs; it is required for a merge. The checks of `CLAUDE.md` do not change: on a machine without the references' renderer, nothing is compared.
- **Replacing references.** Wanted changes are committed by drawing the views on CI and taking its images, never by committing images drawn on a graphics card. Give the owner one command or one documented gesture to do it, and say which.

### Tests and risks that go with them

- Comparison of images: identical images pass; differences under the tolerance pass; one pixel more fails; images of different sizes are an error that says so; the difference image marks exactly the pixels that differ visibly.
- A PNG written reads back to the same pixels; a damaged file is an error that names it, never a crash.
- The views file: read, validated, an unknown scene or view mode refused with a clear message.
- Software Vulkan on CI may be too slow to draw 13.7 million triangles six times in a reasonable job. Measure the job's length and tell the owner.
- GitHub may update Mesa and move pixels beyond the tolerance without any change of ours: the job then fails on a change that touched nothing in rendering. The logged Mesa version tells; the owner decides between new references and a wider tolerance.
- The owner's check then: validate the six images, and see a merge blocked by a throwaway change that alters a tint, with the three images its red job hands out.
