# Platform

Platforms, input, text, crash reporting and distribution.

## Requirements

- Steam release in early access, PC only.
- Crash reports and metrics, at no recurring cost.

## Decisions

- Windows x64 is the only officially supported client platform for early access. The client keeps compiling on Linux in CI. No Steam Deck target.
- Keyboard and mouse only. Keys are read by their position on the keyboard, not by the letter printed on them, so default bindings fall under the same fingers on QWERTY and AZERTY layouts.
- Windows are created through `winit` 0.30. The client is windowed and resizable; fullscreen comes later.
- Default bindings, named by their QWERTY letter: W, A, S, D to move, Left Shift held to sprint, Space to jump and vault, C to toggle crouch, X to toggle prone. Development keys: F1 switches between the character and the free camera, F2 asks the server to put the character back at a start point, F3 switches the bad-connection simulator, F4 shows ghosts of what the server last said, F5 starts and ends the recording of a flight, on foot or from the free camera (step 5a), F6 freezes the culling and releases it (step 5b), F7 turns the temporal anti-aliasing off and on, with a framed mention on screen while it is off (fourth branch of step 9), to compare; it is not a player's option.
- Shooting, since step 4a: left mouse button fires, B changes the fire mode, Page Up and Page Down step through the zeroing distances. The left button fires only while the character has the mouse.
- Until a game UI exists, the client draws with the debug overlay a dot in the middle of the screen, a mark around it for a moment when the server confirms a hit, a line with the fire mode, the zeroing distance and the life, and the notices of the rules. Their texts are English in code, as development tools. The whole path of each round also stays drawn as an orange line for `shooting.trajectory_time` (3 s in `data/client.ron`, 0 for none) after the round ended: a development aid asked by the owner on 2026-12-18 to see how rounds fly, at most 48 paths at once. The debug panel shows the weapon, the rounds in flight, the last hit (target, zone, distance, flight time, speed, damage) and the shooting values with the state of their file.
- In the free camera the same keys fly: Space and Left Control go up and down, Left Shift flies faster. The character stays where it was left and keeps being simulated with no key held.
- The client takes one optional argument: `--connect <address>:<port>` to join a dedicated server, `--scene <name>` to play alone on that sample scene, `--replay <file>` to replay a camera flight and write its report (step 5a), or `--reference-images` to draw and compare the reference images, without a window, and close (`--reference-images --accept <view> <view>...` makes the named views the references; see `rendering.md`). They exclude each other. Without any, it plays alone on its internal server, on the scene of `data/server.ron`. While it is not in the raid it says why in the middle of the screen: connecting, no answer, refused and why, or connection lost.
- The first time the dedicated server starts on Windows, the firewall asks whether to let it through: allow private networks to play across a local network; on a single PC the answer does not matter.
- With the character the mouse is captured, as in any first-person game: it turns the view without any button and its cursor is hidden. Escape frees the cursor to reach the debug panel; Escape again, or a click on the scene, gives the mouse back, and that click fires nothing. A window that loses the keyboard frees the cursor until it is clicked. With the free camera, and later in the editor, the cursor stays free and the view turns while the right mouse button is held. Escape no longer quits: the window is closed with its button. Mouse sensitivity is a value in `data/client.ron`. Asked by the owner on 2026-12-18, after trying to shoot while holding the right button.
- Development tools such as the debug panel keep their English text in code; the translation-file rule applies to what players see.
- The text system handles every script from the start, through `cosmic-text`; all strings live in translation files, never in code.
- Launch languages: French, English, Spanish, German, Russian. Right-to-left languages are out of scope.
- Minimum configuration, decided by the owner on 2026-12-18: a graphics card with hardware ray tracing (GeForce RTX 2000, Radeon RX 6000, Intel Arc, or newer), 8 GB of video memory and an SSD. Details and reasons are in `docs/domains/rendering.md` and `docs/decisions.md`.
- On a crash the client writes a local report that the bug report form attaches. Later, reports and metrics go to our own backend, with the player's consent.

## Open questions

- Game UI rendering and layout system.
- Input: raw mouse, sensitivity, key rebinding.
- Packaging, Steam updates and patch size.

## Status

Step 4a built on 2026-12-18, accepted by the owner the same day: firing keys, tracers, impact marks, the dot, the hit mark and the weapon line. Step 3a built: the client opens a resizable window, reads keyboard and mouse for the character and the free camera, joins a server given on the command line or runs its own, and shows the connection in the debug panel. Nothing else exists yet.
