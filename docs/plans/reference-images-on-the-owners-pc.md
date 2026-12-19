# Reference images on the owner's PC

Hand-off for the coding conversation that builds the reference images. Prepared with the owner on 2026-12-19. Read `CLAUDE.md`, `docs/roadmap.md`, `docs/domains/rendering.md`, the end of `docs/plans/step-5b-occlusion-and-reference-images.md` ("Postponed: automatic reference images") and this file, then ask the owner for an explicit go-ahead before writing code.

Since step 5b, nothing automatic watches the picture between steps: a regression is seen only if the owner or the assistant happens to look. This step gives the engine fixed views of its sample scenes, drawn by the owner's graphics card with one command and compared pixel by pixel with images the owner validated. The assistant runs it at the end of every change to code or content and shows the owner every view that changed. It comes before step 7, whose levels of detail and leaving out of small distant objects are exactly the kind of change that is hard to judge by eye.

## Deliverable

One branch, `reference-images`:

- One command that draws the seven views at 1920 by 1080, compares them with the references committed in the repository, and writes a page the owner opens in a browser.
- A second form of the command that turns the views the owner names into the new references.
- The first seven references, validated by the owner, under `docs/reference-images/`, with the card and driver that drew each.
- The rule in `CLAUDE.md` that the command runs at the end of every change to code or content.

## Settled with the owner on 2026-12-19

Every name of a file, argument or folder below is a starting proposal; every number lives in a data file.

### Where it runs

- Decided earlier the same day (`docs/decisions.md`, "Reference images are drawn on the owner's PC, not by CI"): the owner's graphics card draws the views, CI draws none. Nothing blocks a merge on its own; the check rests on the method below.

### Seven views

The six views of step 5b, plus one of the owner's imported models. Vertical field of view 60 degrees; position in metres, yaw and pitch in radians, as in `docs/domains/rendering.md`.

| View | Scene | Mode | X | Y | Z | Yaw | Pitch | What it guards |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Avenue | district | normal | 0 | -142 | 1.7 | 0 | 0 | The sight line of 300 m |
| Overview | district | normal | 55 | -20 | 45 | 1.222 | -0.6555 | The whole district, thousands of objects |
| Street | district | normal | 45 | 0 | 2 | 1.5708 | 0 | Fronts seen close, rooms through the windows |
| Room | district | normal | 24.3 | 53.3 | 8.26 | 2.7 | -0.1 | Where occlusion leaves almost everything out |
| Firing lane | test ground | normal | 0 | 14.7 | 1.7 | 0 | 0 | The other scene, its targets and the panels of step 6b |
| Overview, clusters | district | clusters | 55 | -20 | 45 | 1.222 | -0.6555 | Any change in how models are cut |
| Sample models | test ground | normal | to choose | | | | | The owner's imported models, which steps 7 and 8 change |

- The seventh view is at eye level, close to the three models the owner exported from Blender, placed on the test ground by `content/maps/test_ground/`: the cube at (10, 10, 1), the object with two materials at (16, 10, -0.2), the stairs at (25, 10, 0). All three should be in the picture and fill most of it. The coding conversation chooses the viewpoint, shows the owner its image before it becomes a reference, and writes it in `docs/domains/rendering.md`.
- Chosen by the owner over keeping six views: no view watched imported models, which levels of detail (step 7) and materials (step 8) are about.

### The targets of the firing lane stand still

- In the reference images, each target of the firing lane stands at a fixed point of its track, the same every time, and is compared like everything else. In game nothing changes: they keep walking and sprinting.
- Rejected by the owner: leaving the box where they move out of the comparison, as step 5b did. A defect of the targets themselves (a silhouette gone missing) would pass unseen, and they are what is aimed at.

### No tolerance

- A view differs as soon as one pixel differs. Both thresholds (how much a channel must change, how many pixels must change) stay values of the data file, at zero, so that they can be loosened if noise ever appears.
- Reason: in step 5b the owner's card drew the same view twice with 0 pixel differing out of 2,073,600, and a difference only means that the assistant shows it to the owner. Rejected: the small tolerance planned for CI (8 of 255 per channel, 10 pixels), which existed for GitHub's software Vulkan.
- Before anything is made a reference, the coding conversation checks that several drawings in a row are identical to the pixel; if they are not, it stops and tells the owner.

### A page in the browser

- The command writes a local page under `reports/`, which git ignores. For each view that differs it shows side by side the reference, the new image and the difference (the changed pixels in a bright colour over a dimmed picture), with the count of pixels changed. Views with no reference are shown as new. Views that did not change are listed as identical. The assistant gives the owner the path of the page.
- Rejected: three PNG files per view in a folder, opened one by one.
- The page is a plain HTML file written by the command: no dependency.

### 1920 by 1080

- The views are drawn at the size a replay uses, which is what the owner sees in game. About 5 MB for the seven, kept for ever in the history of a public repository at every validation; acceptable to the owner.
- Rejected: 1280 by 720, planned for CI to keep the repository light; a distant defect, such as a level of detail changing too early, may then fit in a few pixels.

### Run after every change to code or content

- The command runs at the end of every piece of work that changes code or content, whatever it is, not only steps that touch rendering: a change of physics that moves an object by 2 cm changes the picture without looking like it. When nothing moved, the report to the owner says "7 views identical".
- The rule is written in `CLAUDE.md`, beside the other checks, so that every future conversation sees it.
- Rejected: only when the step touches rendering, at the coding conversation's judgement.

### The card and driver are remembered

- Each reference remembers the name of the card and the version of the driver that drew it (today: NVIDIA GeForce RTX 4070 Ti, driver 616.92). When the machine that compares has another card or another driver, the page says so at its top, clearly visible, and the comparison still happens. The owner then knows differences may come from the driver and decides whether to validate again.
- Rejected: showing differences with no explanation, which would make a driver update look like a regression.

### Validated view by view

- The owner validates in the conversation, view by view ("I validate the avenue and the street, not the room"). The assistant then runs the second form of the command with those views only; their new images and the card and driver that drew them replace the old ones, in the same commit as the code of the step. A view not validated is a defect to fix.
- Rejected: validating all views at once, which would record an accidental breakage together with the wanted change.

## Technical choices

These are the preparation's proposals. Depart from one when the code shows a better way, and report it to the owner at the end.

- **Drawing without a window.** The renderer can be created without a surface and draws into an image of the window's colour format and a fixed size, which it copies back to memory. What draws the scene is the same code as on screen; only where the picture goes differs. The window path keeps its swapchain. The picture then depends neither on another window covering the game nor on the display's scaling.
- **The same picture as the window.** Nothing of the district has changed since step 5b (the reports of steps 6a and 6b say both flights are identical), so the five district views drawn without a window must be identical to the window captures of step 5b kept on the owner's PC under `reports/step-5b-after/` (`district_avenue.png`, `district_overview.png`, `district_street.png`, `district_room.png`, `district_overview_clusters.png`). Check it before anything else; if they differ, find why before going on.
- **One launch argument of the client.** Proposal: `--reference-images` draws and compares; `--reference-images --accept <view> <view>...` turns the named views into references; an unknown view name is refused with the list of names. It excludes `--connect`, `--scene` and `--replay`, like them. It loads each scene through the same code as a game, draws each view after the warm-up frames a replay uses (so that what occlusion remembers is settled), and draws the scene alone, without the debug panel or any overlay. The command ends with a failure code when a view differs or has no reference, so that a script can tell, and its last lines say how many views are identical, differ or are new, and where the page is.
- **One line for the owner.** `cargo run --release -p coriolis_client -- --reference-images`, written in `CLAUDE.md` and given to the owner for the check.
- **Still targets.** How the targets are held at a fixed point is the coding conversation's choice (the points live in the data file, as a share of each track); what matters is the same place every time, in the picture, and the game unchanged. Nothing else in the picture may move: check the seven views for anything else that depends on time.
- **Where things live.** The views, the size, the field of view, the points of the targets and the two thresholds in `data/reference_views.ron`. The references under `docs/reference-images/`, one PNG per view, and one small file beside them that records, per view, the card, the driver and the date it was validated. `*.png` marked binary in `.gitattributes`. `CLAUDE.md` lists `docs/reference-images/` beside `docs/reports/`. The page and the images it shows under `reports/reference-images/`; the page holds copies of the references it shows, so that it stays right after a view is accepted.
- **PNG.** `png` is already a dependency of `coriolis_import` and must stay out of what the server compiles (CI checks `cargo tree -p coriolis_server`). Reading and writing reference images goes through what `coriolis_import` already has, or a shared place on the client's side of the workspace, never `coriolis_core`. No dependency is added.
- **Comparing.** Pure functions (the pixels that differ beyond the thresholds, the verdict, the difference image, the text of the page) tested headless on small images built in the tests.

## Build order

1. Drawing without a window, one view; compared with the window captures of step 5b.
2. The views file, the still targets, the seven views drawn several times in a row: identical to the pixel, or stop and tell the owner. The seventh viewpoint chosen and shown to the owner.
3. Comparison, the difference image, the page.
4. The second form that accepts named views, and the record of card and driver.
5. The first seven references, validated by the owner.
6. `CLAUDE.md`, `.gitattributes`, `docs/domains/rendering.md`, `docs/domains/platform.md` for the launch argument if arguments are listed there, `docs/decisions.md` for anything decided while coding, and the roadmap, in the same change as the code.

## Headless tests

- Comparison: identical images pass; one pixel changed differs; with thresholds loosened in a test, differences under them pass and one more fails; images of different sizes are an error that says so; the difference image marks exactly the pixels that differ.
- A PNG written reads back to the same pixels; a damaged or missing reference is an error that names the file, never a crash, and a missing one is shown as a new view.
- The views file: read, validated; an unknown scene or view mode, two views of the same name, a target point outside its track are refused with a clear message.
- The record of card and driver: read and written; a different card or driver is announced at the top of the page.
- The page: lists every view with its verdict and count; shows three images for a view that differs, one for a new view.
- Accepting: only the named views are replaced, with their card and driver; an unknown name is refused and replaces nothing.
- The launch argument: understood, and refused with the other three.
- Every test of the previous steps keeps passing.

## Benchmarks

None: nothing runs in a frame of the game. Measure how long the command takes from launch to page on the owner's PC and give it in the end report.

## Risks

- The picture drawn without a window must be the one the window shows. If a colour format, a conversion to sRGB or the size differs, every reference would guard a picture nobody sees in game. The comparison with the captures of step 5b is the proof.
- Anything that depends on time (targets, an animation added later, a blinking mention) makes a view differ on every run. Look for it in the seven views when checking that drawings in a row are identical.
- A driver update moves pixels without a change of ours; the page says so, the owner decides.
- Only the owner's card and Windows are exercised. The command must build and its tests pass on Linux (CI), but nothing is drawn there.
- Validation layers must stay silent on the path without a window, in a debug build.
- A view that was validated by mistake becomes the reference: say clearly in each report which views were replaced and why.

## Owner check

1. On the page of the first run, all seven views appear as new. Look at each and validate them in the conversation; the assistant makes them the references.
2. Run the command again: seven views identical.
3. Move one of the sample models a few centimetres in its file under `content/maps/test_ground/`, then run the command yourself with the one line given above. The page shows the view of the sample models (and any other view that sees the model) with the difference highlighted.
4. Put the model back and run it again: seven views identical.

## Out of scope

Drawing on CI, given up on 2026-12-19; other cards and Linux on the owner's side; views inside a moving flight or at several times of day (to add with step 9); views of levels of detail and of materials, added by steps 7 and 8 if they need more than the seventh view; making the district denser.
