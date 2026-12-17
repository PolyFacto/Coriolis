# Platform

Platforms, input, text, crash reporting and distribution.

## Requirements

- Steam release in early access, PC only.
- Crash reports and metrics, at no recurring cost.

## Decisions

- Windows x64 is the only officially supported client platform for early access. The client keeps compiling on Linux in CI. No Steam Deck target.
- Keyboard and mouse only.
- The text system handles every script from the start, through `cosmic-text`; all strings live in translation files, never in code.
- Launch languages: French, English, Spanish, German, Russian. Right-to-left languages are out of scope.
- On a crash the client writes a local report that the bug report form attaches. Later, reports and metrics go to our own backend, with the player's consent.

## Open questions

- Game UI rendering and layout system.
- Input: raw mouse, sensitivity, key rebinding.
- Packaging, Steam updates and patch size.

## Status

Not started. Requirements and decisions above were gathered on 2026-12-17; a detailed plan is validated with the owner before any code.
