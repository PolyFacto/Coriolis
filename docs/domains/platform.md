# Platform

Platforms, input, text, crash reporting and distribution.

## Requirements

- Steam release in early access, PC only.
- Crash reports and metrics, at no recurring cost.

## Decisions

- Windows x64 is the only officially supported client platform for early access. The client keeps compiling on Linux in CI. No Steam Deck target.
- Keyboard and mouse only. Keys are read by their position on the keyboard, not by the letter printed on them, so default bindings fall under the same fingers on QWERTY and AZERTY layouts.
- Windows are created through `winit` 0.30. The client is windowed and resizable; fullscreen comes later.
- Default bindings, named by their QWERTY letter: W, A, S, D to move, Left Shift held to sprint, Space to jump and vault, C to toggle crouch, X to toggle prone. Development keys: F1 switches between the character and the free camera, F2 returns the character to its start.
- Development tools such as the debug panel keep their English text in code; the translation-file rule applies to what players see.
- The text system handles every script from the start, through `cosmic-text`; all strings live in translation files, never in code.
- Launch languages: French, English, Spanish, German, Russian. Right-to-left languages are out of scope.
- On a crash the client writes a local report that the bug report form attaches. Later, reports and metrics go to our own backend, with the player's consent.

## Open questions

- Game UI rendering and layout system.
- Input: raw mouse, sensitivity, key rebinding.
- Packaging, Steam updates and patch size.

## Status

Step 1 built: the client opens a resizable window and reads keyboard and mouse for the free camera. Nothing else exists yet.
