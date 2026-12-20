# Coriolis

Coriolis is a custom game engine written in Rust, built for a first-person PvP/PvE extraction shooter with an authoritative dedicated server. It targets Windows x64 and Linux. The code is written by AI engineers; the owner is a 3D artist who validates plans and playable milestones and does not review code line by line. The rules below replace that review, so they are not optional.

## Scope of this repository

- This repository holds the engine, its editor, and sample scenes that exercise each engine system.
- It never holds gameplay specific to the game (weapons, health, inventory, quests, loot, maps). That lives in a separate, private repository that depends on the engine.
- Sample scenes should look like real slices of the target game (a long firing range, a multi-storey building) so the engine does not drift into generality.
- From step 6a, `content/` holds the engine's sample assets as exported from Blender, their settings and the maps of the sample scenes; real game assets live in the game's repository. `imported/` is the cache of converted assets and any folder named `local` under `content/` is for private models: git ignores both.
- The repository is public: never commit purchased assets (sounds, fonts), proprietary binaries (DLSS, XeSS), or anything from `design/`.

## Language

- Everything in the repository is in English: code, comments, docs, commit messages.
- Conversation with the owner is in French, in terms of concrete consequences rather than implementation detail.

## Process

- Always plan before starting anything, so nothing is forgotten: gather the facts, ask the questions, present the plan, then wait.
- A plan is validated by asking the owner questions, one topic at a time. "Ok" means "next question", not "start coding".
- Never create or modify project files without an explicit go-ahead from the owner for that piece of work.
- Each coding task runs in its own conversation, never in one long conversation. A preparation conversation ends with a hand-off written under `docs/plans/`; the coding conversation starts by reading this file, `docs/roadmap.md` and that plan.
- One branch per task; merge only when CI is green. A change made of Markdown files alone runs no CI.
- Every milestone ends with something the owner can launch and judge.
- End each piece of work with a plain report: what is done, what is tested, what is not, what remains.
- Never add an external dependency without the owner's agreement. Approved ones are listed in `docs/domains/core.md`.

## Documentation is the project's memory

Anything that matters to the project is written in this repository's Markdown, in the same session it is decided. Private assistant memory is only for personal working preferences; it is never the reference, because other contributors cannot see it.

- `docs/decisions.md`: structural decisions and their reasons. Do not undo one without the owner's agreement.
- `docs/roadmap.md`: build order and the status of each step.
- `docs/plans/`: one hand-off plan per step, written before its coding conversation.
- `docs/domains/`: one file per engine domain, each with requirements, decisions, open questions and status. Read the one you are about to work on; update it in the same change as the code.
  - `core.md`: units, coordinates, tick rate, ECS, data files, surface types, approved dependencies.
  - `rendering.md`: lighting, materials, weather, vegetation, scopes, performance targets.
  - `world.md`: maps, physics, destruction, doors, streaming, level logic.
  - `characters.md`: body, animation, hit detection, NPCs.
  - `audio.md`: 3D audio, propagation, voice chat.
  - `networking.md`: server model, protocol, replays, anti-cheat, security.
  - `editor.md`: editor, asset import, collaboration.
  - `platform.md`: platforms, input, UI, text, crash reports, distribution.
- `docs/reports/`: the reference flight report of each rendering step, with the card that produced it. Reports of everyday replays go to `reports/`, which git ignores.
- `docs/reference-images/`: the reference images the owner validated, one PNG per view of `data/reference_views.ron`, and `references.ron`, the card, driver and date of validation of each.
- `design/` (git-ignored, French): private game design material. Never committed here.

## Code rules

- No magic numbers: every value has a named constant, or lives in a data file when it is a tuning value.
- No duplication: reuse or extract shared code instead of copying it.
- No dead code, no commented-out code, no deprecated APIs.
- No silent shortcuts: no `todo!`, no stub, no workaround left behind without telling the owner.
- `unsafe` is denied workspace-wide. A crate that wraps a C/C++ library or the GPU may allow it locally; every `unsafe` block then carries a `// SAFETY:` comment.
- No `unwrap`/`expect` outside tests: handle or propagate the error.
- Every public item is documented.
- Lint exceptions use `#[expect(..., reason = "...")]`, never a bare `#[allow]`.

## Architecture

Four programs: client, dedicated server, editor (later), backend (later, outside the engine).

Layers, each depending only on the ones above it in this list:

1. `coriolis_core`: foundation (math, ECS, assets, logging, profiling).
2. `coriolis_sim`: simulation toolkit, identical on client and server (tick loop, movement, projectiles, animation poses). It never depends on rendering, audio or windowing, so it runs headless in tests and on the server.
3. Engine modules (render, audio, physics, net), each isolated behind its own crate. Created when first needed, not before.
4. Programs: `coriolis_client`, `coriolis_server`.

Invariants:

- The client is never trusted. It sends intents; the server decides.
- The server sends a client only what that client is entitled to perceive.
- Only the backend talks to the database; a raid server never does.
- Tuning values are data files, hot-reloadable, not code.

## Checks

Run all of these before declaring work done; CI runs the same on Windows and Linux, except on a change made of Markdown files alone.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
```

Every simulation system has headless tests. Performance-sensitive code gets a benchmark, and CI flags regressions once the first benchmark exists.

At the end of every change to code or content, whatever it touches, also draw the reference images on the owner's PC:

```sh
cargo run --release -p coriolis_client -- --reference-images
```

When nothing moved, the report to the owner says "10 views identical". Otherwise give the owner the path of the page it writes under `reports/reference-images/` and show the views that differ. Only the views the owner validates by name become references, with `--reference-images --accept <view> <view>...`, in the same commit as the change; say in the report which views were replaced and why. A view not validated is a defect to fix.
