# Decision log

Structural decisions, newest last. Each entry states the decision and the reason, so later work does not undo it by accident. Details live in `docs/domains/`.

## 2026-12-17 — Custom engine

Build a purpose-built engine instead of using Unreal, Unity or Godot, assembled from proven libraries rather than written from scratch.
Reason: full control over netcode, anti-cheat and audio, no royalties, and a codebase shaped for AI maintenance.

## 2026-12-17 — Rust

Rust rather than C++.
Reason: the owner does not review code, so compile-time rejection of memory and concurrency errors, uniform tooling and enforceable lints matter more than C++'s larger game ecosystem. Accepted costs: console ports, hiring, C/C++ middleware through FFI, slower compilation, no code hot reload.

## 2026-12-17 — Engine and game in separate repositories

This repository holds the engine, its editor and sample scenes. Game-specific gameplay lives in a separate private repository that depends on the engine. The game builds its own editor executable from the engine's editor plus its own types.
Reason: the engine is public, the game is not. Rust cannot reliably load game code into a prebuilt editor at run time, so the game links the editor instead.

## 2026-12-17 — Public repository, no license

The engine repository is public on GitHub with no license granted.
Reason: free CI. To be made private before any test with real players, because public netcode helps cheat authors; revisit when the project can pay for private CI.

## 2026-12-17 — Program and layer split

Client, dedicated server, editor and backend are separate programs. Shared code is layered: core, headless simulation toolkit, engine modules. Tuning values live in data files.
Reason: simulation must be identical on client and server and testable headless; the server must be authoritative from day one because retrofitting it means a rewrite.

## 2026-12-17 — Base libraries

Vulkan through `ash`; Rapier for physics behind our own interface; Steam Audio; Opus for voice; in-house UDP protocol; in-house ECS; `winit`; `egui` for the editor; Steamworks through bindings; `glam`, `serde`, `ron`, `tracing`, `notify`, `criterion`, `cosmic-text`.
Reason: buy what is solved, write what differentiates (netcode, simulation). Jolt was the first choice for physics but its Rust bindings are either abandoned since 2024 or two months old. Each library is confirmed and pinned when its module is first built.

## 2026-12-17 — Simulation foundations

Metres, Z up as in Blender, maps centred on the origin and at most 8 km by 8 km. Fixed simulation rate of 60 steps per second, configurable and confirmed by benchmark. In-house ECS with a fixed system order and the ability to replay past character state.
Reason: single-precision floats stay finer than half a millimetre within 4 km of the origin; 60 Hz balances shooting responsiveness against server cost; prediction and lag compensation need a fixed order and replayable state.

## 2026-12-17 — Fully dynamic lighting

Time of day and weather change during a raid, driven by the server. Nothing is baked.
Reason: required by the game. Accepted cost: indirect lighting is simpler than in a baked game, and ray tracing cannot be mandatory on the target hardware.

## 2026-12-17 — Limited destruction

Head-sized holes in light partitions, to see and shoot through; no passable breach. Walls are built from removable panels so breaches can be added later.
Reason: keeps navigation and player collision static during a raid, which removes the two most expensive consequences of destruction, while keeping the differentiating feature.

## 2026-12-17 — One full body per character

A single model and skeleton serves the local first-person view, the view of other players, and the server's hit detection. Animation is therefore part of the headless simulation.
Reason: what a player sees matches what others see, one animation set instead of two, and the server needs poses to judge hits.

## 2026-12-17 — Anti-cheat in three layers

Authoritative server with interest filtering; server-side statistical detection backed by replays; a commercial anti-cheat in standard mode. No BIOS-level requirement.
Reason: the first layer is the most effective and invisible to players; no single layer stops everything.

## 2026-12-17 — Slang for shaders

Shaders are written in Slang and compiled to SPIR-V with the `slangc` command-line tool.
Reason: Slang is the modern shading language backed by Khronos, with modules that suit a large shader base. Its Rust bindings are young, so the tool is called instead of linking them.

## 2026-12-17 — Documentation is the project's memory

Every decision is written in this repository's Markdown in the session it is made.
Reason: contributors, human or AI, must share the same information; private assistant memory is invisible to others.
