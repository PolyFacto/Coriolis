# Step 9 — Night exposure and the ceiling of the bloom (hand-off)

Prepared on 2026-12-21 at the end of the coding conversation of `step-9-lights`, when the owner judged the night look of the lights wrong and asked for the fix in a conversation of its own. Nothing below is validated yet: the coding conversation starts by asking the owner the questions at the end, one topic at a time, and waits for the go-ahead.

Read first: `CLAUDE.md`, `docs/roadmap.md`, this file, `docs/plans/step-9-direct-light.md` (exposure and bloom), `docs/domains/rendering.md` (the decisions of step 9, the open questions on the bloom and the night look) and `docs/decisions.md` (2026-12-20, "Exposure in two stages, imposed by the server" and "The bloom has no ceiling, for now").

## What the owner saw

In the views of the third branch, and in game on the district: at night the lights are not right. What a light falls on burns white, the emissive of lamps and its bloom veil the whole picture, and the sky over a lit street turns brown. The owner suspected the bloom.

## What the assistant found

Measured on copies of `step-9-lights` (at `4804d4b`'s parent, `c689cf7`), with `data/lighting.ron` changed and, where said, `crates/coriolis_client/src/reference/drawing.rs` drawing with the eye adapted. Two night views were added for it in the copy: the district's `avenue` and `street` at 2027-01-08 22:00 (no moon), and the test ground's room at the same hour, looking south at the two wall lamps from (0, 3.5, 1.7). A contact sheet of the main result was left at `C:\Users\Thybaut\AppData\Local\Temp\claude\s\912909298678\scratchpad\nuit_comparaison.png`, with every run in `scratchpad\exp-out\` beside it; the scratchpad may be cleared, the runs are cheap to repeat.

1. **Exposure is the main cause.** The base of a moonless night is about EV100 −6 (the sky gives 0.0007 lux, `night_darkness` 0.3 makes up 70 % of the fall below `dusk_ev100` 8), and the eye adapts by 2 stops at most. The ground under a street lamp (8000 lm, 4.4 m up, about 100 lux, about 13 nits) wants about EV100 +7, 10 to 13 stops above what the eye may reach: it burns. The searchlight's patch (about 500 lux) the same.
2. **The eye measures the whole picture.** With 10 stops of adaptation the streets still burned: the meter keeps 10 to 90 % of the picture (Unreal's Low and High Percent defaults), and in a street at night half of it is black façades and sky, which pull the measure down. Measured on the brighter part (`low_percent` 70, `high_percent` 98) with 10 stops each way, the streets and the room under its wall lamps look like a night: pools of light, dark façades, moderate halos around the lamps (run `e9_eye10_bright_8000lm`).
3. **The bloom makes it worse but is not the cause.** Without bloom the burnt areas stay burnt. With the exposure right, the halos of the street lamps are acceptable; but very strong emissive still veils a dark picture: the blue veil of the `searchlight` view is the emissive of a model of the material gallery (the square at its top right without bloom). A ceiling on what feeds the bloom is the open question of `rendering.md`. The bloom's weights are Unreal's tints divided by six (`exposure.rs`, test of the passes), a reading of Unreal not checked against its source.
4. **The reference images freeze the eye at its base** (`eye_adapts: false` in `reference/drawing.rs`, so that two drawings are identical): every night view shows worse than what a player sees. In game the eye adapts within its ±2 stops.
5. **The power of the street lamps is not the cause.** At 2000 lm the adapted pictures are the same (the eye compensates). 8000 lm at 4.4 m gives about 100 lux at a lamp's foot, several times a real residential street; it matters only against other lights (a flashlight would look weak beside it). To raise with the owner, not to change silently.
6. **Side effects seen with the trial values:** the `dusk` view turns much darker (the meter now follows the bright sky), and the `searchlight` view, mostly dark, brightened when the eye could adapt 10 stops towards the dark: a moonless field without lights would turn grey, against "night stays night".

## Proposal to put to the owner

- **An eye that adapts asymmetrically**, as Unreal's Min EV100 and Max EV100 set apart: far towards the light (about 10 to 12 stops darker than the base, so that lit places read), little towards the dark (2 stops, as now, so that a place without light stays dark). Two values in `data/lighting.ron` in place of `adaptation_stops`, still the server's.
- **A meter that weighs the lit part of the picture** at night: `low_percent` raised (about 70), `high_percent` about 98; or a weighting that follows the base, so that dusk and day keep today's look. To tune on `dusk`, `night`, the night street views and the room.
- **A ceiling on what feeds the bloom**: proportional below it, so a lamp keeps its halo, held above it, so no emissive veils the picture (the open question of `rendering.md`). Check the share of Unreal's tints against Unreal's source at the same time.
- **Reference images drawn with the eye settled**: the warm-up lets the eye reach its equilibrium deterministically (for example adapting at once, without speed, during warm-up), so the night views show what a player sees.
- **Two night views of the district** among the reference views (a street and the avenue under their lamps, no moon), and a view of the test ground's room under its wall lamps, if the owner wants them.

## Questions for the owner, one at a time

1. Is the fix built on `step-9-lights` before it is merged, or in a branch of its own from it (recommended: a branch `step-9-night-exposure` from `step-9-lights`, merged into it, so the third branch is judged with lights that read)?
2. The eye: far towards the light and little towards the dark, as above? How many stops each way to start?
3. The meter: weigh the lit part at night only, or always?
4. The bloom: a ceiling now, at what brightness (in stops above the exposed white)?
5. The reference images: drawn with the eye settled, all of them or the night ones only (every view moves once either way)?
6. New views: the district at night in a street and on the avenue, the room under its wall lamps?
7. The street lamps: keep 8000 lm, or lower them towards a residential street (about 2000 to 3000 lm at 4.4 m)?

## Answers of the owner (2026-12-21)

1. A branch `step-9-night-exposure` from `step-9-lights`, merged into it.
2. The eye: 12 stops towards light, 2 towards darkness, to refine on the views.
3. The meter: the lit part at night only, moving gradually from the day's measure (10/90) to the night's (70/98) as night falls; day and dusk keep their measure.
4. The bloom: a ceiling now, at 4 stops above the exposed white, to refine. Asked whether Unreal would show the same burnt picture: no; with its default range of some thirty stops a night street would read but night would turn grey, which is why Unreal's artists narrow Min and Max EV100 at night; its bloom would give the same halos once the exposure is right, and has no ceiling. The owner chose the assistant's recommendation, the ceiling.
5. The reference images: all of them drawn with the eye settled.
6. New views: the three, a street and the avenue of the district and the room of the test ground at night.
7. The street lamps: lowered to 3000 lm.

## Checks of the coding conversation

The checks of `CLAUDE.md`; headless tests of the asymmetric adaptation, of the meter's percentiles and of the bloom's ceiling in `coriolis_render::exposure`, and of the new values read and refused by field in `coriolis_sim::lighting`; the reference images (every view is expected to move); the flights at the fixed hour and at 22:00 (`--hour 22`); the owner's judgement in game on the district at night and in the test ground's room.

## Where the code is

- `crates/coriolis_render/src/exposure.rs`: `ExposureSettings`, `base_ev100`, `adapted_ev100` (the meter and the adaptation), the histogram's span (`HISTOGRAM_STOPS` 32 centred on the base, in `shader_interface.rs`), the bloom's passes and weights.
- `crates/coriolis_render/src/post.rs` and `shaders/post.slang`: the histogram, the adaptation, the bloom's chain and the combination.
- `crates/coriolis_sim/src/lighting.rs`: `LightingTuning.exposure` and `.bloom`, validated by field; `data/lighting.ron`.
- `crates/coriolis_client/src/reference/drawing.rs`: `eye_adapts: false` while drawing a view.
