# Platform

Platforms, input, text, crash reporting and distribution.

## Requirements

- Steam release in early access, PC only.
- Crash reports and metrics, at no recurring cost.

## Decisions

- Windows x64 is the only officially supported client platform for early access. The client keeps compiling on Linux in CI. No Steam Deck target.
- Keyboard and mouse only. Keys are read by their position on the keyboard, not by the letter printed on them, so default bindings fall under the same fingers on QWERTY and AZERTY layouts.
- Windows are created through `winit` 0.30. The client is windowed and resizable; fullscreen comes later.
- Default bindings, named by their QWERTY letter: W, A, S, D to move, Left Shift held to sprint, Space to jump and vault, C to toggle crouch, X to toggle prone. Development keys: F1 switches between the character and the free camera, F2 asks the server to put the character back at a start point, F3 switches the bad-connection simulator, F4 shows ghosts of what the server last said.
- In the free camera the same keys fly: Space and Left Control go up and down, Left Shift flies faster. The character stays where it was left and keeps being simulated with no key held.
- The client takes one optional argument, `--connect <address>:<port>`, to join a dedicated server; without it, it plays alone on its internal server. While it is not in the raid it says why in the middle of the screen: connecting, no answer, refused and why, or connection lost.
- The first time the dedicated server starts on Windows, the firewall asks whether to let it through: allow private networks to play across a local network; on a single PC the answer does not matter.
- The view turns while the right mouse button is held. Mouse sensitivity is a value in `data/client.ron`.
- Development tools such as the debug panel keep their English text in code; the translation-file rule applies to what players see.
- The text system handles every script from the start, through `cosmic-text`; all strings live in translation files, never in code.
- Launch languages: French, English, Spanish, German, Russian. Right-to-left languages are out of scope.
- On a crash the client writes a local report that the bug report form attaches. Later, reports and metrics go to our own backend, with the player's consent.

## Open questions

- Game UI rendering and layout system.
- Input: raw mouse, sensitivity, key rebinding.
- Packaging, Steam updates and patch size.

## Status

Step 3a built: the client opens a resizable window, reads keyboard and mouse for the character and the free camera, joins a server given on the command line or runs its own, and shows the connection in the debug panel. Nothing else exists yet.
