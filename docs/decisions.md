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

Replaced on 2026-12-17 by "Two models per character" below.

A single model and skeleton serves the local first-person view, the view of other players, and the server's hit detection. Animation is therefore part of the headless simulation.
Reason: what a player sees matches what others see, one animation set instead of two, and the server needs poses to judge hits.

## 2026-12-17 — Anti-cheat in three layers

Authoritative server with interest filtering; server-side statistical detection backed by replays; a commercial anti-cheat in standard mode. No BIOS-level requirement.
Reason: the first layer is the most effective and invisible to players; no single layer stops everything.

## 2026-12-17 — Slang for shaders

Shaders are written in Slang and compiled to SPIR-V with the `slangc` command-line tool.
Reason: Slang is the modern shading language backed by Khronos, with modules that suit a large shader base. Its Rust bindings are young, so the tool is called instead of linking them.

## 2026-12-17 — Vulkan 1.3 as the baseline

The renderer requires Vulkan 1.3 and relies on dynamic rendering.
Reason: every graphics card of the target class supports it, and it removes a layer of bookkeeping that older Vulkan versions need.

## 2026-12-17 — Sample scenes in their own headless crate

Sample scenes are generated by code in `coriolis_samples`, which depends only on `coriolis_core`.
Reason: the same scene is drawn by the client and, from step 3, simulated by the server, so it cannot live in the client or depend on rendering.

## 2026-12-17 — `egui` follows its Vulkan renderer

`egui` and `egui-winit` are pinned to 0.36, not the latest 0.38.
Reason: `egui-ash-renderer`, which draws `egui` through our Vulkan renderer, supports nothing newer. The step 1 plan assumed 0.38; this was found when building.

## 2026-12-17 — Console logs through `tracing-subscriber`

`tracing-subscriber` is an approved dependency and prints the engine's logs to the console.
Reason: `tracing` only produces log events; its companion library is the standard way to display them, and writing our own would be code to maintain for a solved problem.

## 2026-12-17 — Font licences allowed for development tools only

The fonts bundled with `egui` (OFL-1.1 and Ubuntu Font Licence 1.0) are accepted through an exception limited to the `epaint_default_fonts` package in `deny.toml`.
Reason: they are only used by development tools, the debug panel and later the editor, and both licences allow use and redistribution with their notices. The exception is not a general approval: game UI fonts are chosen separately. While the debug panel is part of the client, these fonts are embedded in the client program, so their notices must accompany any distributed build.

## 2026-12-17 — Documentation is the project's memory

Every decision is written in this repository's Markdown in the session it is made.
Reason: contributors, human or AI, must share the same information; private assistant memory is invisible to others.

## 2026-12-17 — Our own character controller

Rapier answers collision queries; our code in `coriolis_sim` moves characters. Rapier's built-in character controller is not used.
Reason: client prediction replays character movement from step 3 on, which needs every detail of that movement under our control and identical on client and server.

## 2026-12-17 — ECS built in step 3

Step 2 moves a single character without the ECS; the ECS is built in step 3.
Reason: with one character it would bring nothing, and its design is better driven by the first real need, several networked players. The character state and step function are written to plug into it.

## 2026-12-17 — CC0-1.0 allowed for `notify` only

`notify`, which watches data files for hot reload, is licensed CC0-1.0 and is accepted through an exception in `deny.toml` limited to that package.
Reason: CC0 is a public-domain dedication with no obligation, more permissive than every licence already allowed. The exception stays targeted so that any other CC0 package is still looked at.

## 2026-12-17 — Tuning through the file only

Until the editor exists, tuning values are changed by editing the data file; the debug panel only displays them.
Reason: sliders in the debug panel would duplicate the editor's forms and be thrown away.

## 2026-12-17 — Collision queries through Parry, without a Rapier world

`coriolis_physics` builds the static scenery as one compound shape and queries it with Parry, the geometry library inside `rapier3d`, reached through `rapier3d::parry`. No Rapier simulation world is created yet.
Reason: step 2 only needs sweeps, overlap tests and rays against scenery that never moves. A simulation world arrives with the first dynamic bodies; the interface `coriolis_sim` defines does not change when it does.

## 2026-12-17 — Simulation tuning and client settings in separate files

Movement values are in `data/movement.ron`, whose record type lives in `coriolis_sim`. The free camera speed, the mouse sensitivity and the smoothing of the view on stairs are in `data/client.ron`, whose record type lives in the client. The step 2 plan put everything in one file.
Reason: the movement record is shared with the dedicated server from step 3 on, and the simulation must not know about cameras or mice. Both files use the same loading and hot-reload mechanism.

## 2026-12-17 — Prone volume 0.6 m high, vaulting from 0.6 m

The prone capsule is 0.6 m high instead of the 0.5 m of the plan, and obstacles lower than 0.6 m are jumped, not vaulted (`vault.min_height`).
Reason: a capsule cannot be lower than twice its radius, and the radius is 0.3 m in every stance; the 0.7 m passage still only lets a prone character through. A jump already gets onto anything lower than 0.6 m, so vaulting it would only take longer. Both are values in the tuning file.

## 2026-12-17 — Behaviour tests run on the shipped tuning file

The headless movement tests load `data/movement.ron` and the real test ground.
Reason: what is tested is what the owner plays. The price is that changing a shipped value can fail a test that checks it (a speed, a jump height, what can be climbed); the test is then updated in the same change, which keeps the two in step.

## 2026-12-17 — Benchmark regressions fail pull requests

On a pull request, CI measures the benchmarks on the base branch and on the change, in the same job on the same machine, and fails when one is slower beyond a 15 % noise threshold.
Reason: shared CI machines differ too much from one run to the next to compare against stored numbers; measuring both sides together is the comparison that means something. The threshold is to be adjusted if it proves too noisy or too lax.

## 2026-12-17 — Two models per character

A character has two animated models: first-person arms and weapon, seen only by the local player and animated for that view, and a full body used for other players, NPCs and the server's hit detection. The local player also sees their own legs: the full body is drawn under the camera without its head and arms. This replaces "One full body per character".
Reason: the owner's choice. First-person animation can be made to look right without having to be correct from outside, which removes the heaviest animation burden of the project, and first-person animation leaves the simulation. Accepted costs: each weapon action is animated twice, the two models must join cleanly at the shoulders, and what a player sees of themselves no longer matches exactly what others see. Full-body animation stays part of the headless simulation, because the server needs poses to judge hits.

## 2026-12-17 — Step 3 split in two

Step 3a builds the ECS, the protocol, the server and the connection on a perfect link. Step 3b adds the bad-connection simulator, prediction and smoothing, and is prepared after 3a has been played.
Reason: the step was about twice the size of step 2, and the owner gets something to judge halfway.

## 2026-12-17 — Playing alone goes through an internal server

A client started with no address runs the server inside itself, from step 3a on. The server's logic is therefore a library that both the server program and the client use, and the solo movement path of step 2 is removed.
Reason: a single movement path, so what is tested alone is what runs online, and nothing to throw away when the local mode already decided arrives.

## 2026-12-17 — Players block each other

A character cannot pass through another one, stand on one or vault onto one, and a still character is not pushed. This is part of the shared movement function.
Reason: expected of a tactical shooter. Built in step 3a because adding it after prediction would mean reworking movement and prediction. Accepted costs: a player can deliberately get in another's way, and with latency contact between two moving players can give a small jolt.

## 2026-12-17 — The server is the only reference for movement values

The server reads `data/movement.ron` and sends the values to its clients, on connection and on every change. A client connected to a remote server ignores its own copy.
Reason: client and server must compute with the same values, and a difference between two files would show up as characters jumping about with no visible cause. Hot reload keeps working for every connected client.

## 2026-12-17 — `getrandom` approved

`getrandom` is an approved direct dependency, used for the unpredictable code of the connection handshake.
Reason: good randomness comes from the operating system, differently on Windows and Linux, which is what this small standard library does. It was already in the dependency tree through other packages.

## 2026-12-17 — Security scope of step 3a

Built from the start: intents only, every received value checked, one character step per simulation step whatever a client sends, a version check, and a handshake against forged addresses. Postponed: encryption, player identification, and sending a client only what it can perceive.
Reason: the first group is expensive to add afterwards. Filtering needs visibility and hearing rules that do not exist yet. Until the postponed parts exist a server is for one PC or a local network only, never the internet; filtering is in place at the latest before any test with real players.

## 2026-12-17 — Coming down on a player slides off

A character that lands on another one does not stay there: it slides off at `slide_off_speed`, a new value in `data/movement.ron` (2 m/s). Between two players it slides along the gap rather than bouncing from one to the other.
Reason: the owner decided nobody stands on a player, and the plan left open how one gets off. Added during the coding of step 3a and reported to the owner with it; the value is theirs to tune.

## 2026-12-17 — Movement values travel as text

The server sends its movement values as the RON text of the record, in a single packet, instead of a hand-written binary layout.
Reason: a new tuning value then needs no protocol change, and the client checks what it receives with the very code that checks the file. Accepted cost: about 1 kB per sending, which only happens on connection and on change, and a ceiling of 1336 bytes after which the values have to be split.

## 2026-12-17 — The server says which way to look only when it places a character

The direction a player looks in belongs to the client and travels in its intents. The server overrides it only when it puts the character somewhere, and counts those placements so the client applies each one once.
Reason: the view has to answer the mouse at once, whatever the latency, and a start point still has to face the right way.

## 2026-12-17 — A player the server hears nothing from keeps walking briefly

With no intent to use for a player, the server repeats the held keys of the last one, without any key press, for twelve steps (0.2 s), then stands the character still.
Reason: a late packet should not make a running character stutter, and a crashed client should not run into a wall for five seconds.

## 2026-12-17 — One start code for the dedicated and the internal server

`coriolis_server` depends on `coriolis_samples` and offers the function that starts a server on the test ground; the dedicated program and the client's internal server both call it.
Reason: no duplication, and the two cannot drift apart. It moves to the game's side when real maps exist.

## 2026-12-17 — Quality tiers for a bad connection

Up to a ping of 150 ms with ±20 ms of irregularity and 2 % loss, the local character answers as it does alone, the others move fluidly and no key press is lost. Up to 300 ms, ±50 ms and 10 % the game stays playable with small hitches. Beyond that nothing is promised except that no program crashes. The tiers are headless tests.
Reason: prediction and smoothing need a stated target to be tested against. The owner asked about 100 ms as the normal tier; 150 ms was kept as the stricter promise. The values sit in the usual ranges of online shooters and are ours to move.

## 2026-12-17 — The bad-connection simulator lives on the client

The simulator is set in `data/client.ron`, switched by a key, and acts on the client's transport in both directions. It also works on the internal server. It never ships in a build for players.
Reason: the owner can judge prediction alone, without starting a server, and compare with and without in a second. Accepted limit: two clients on one PC share the file's values.

## 2026-12-17 — Other players are drawn in the past

Other players are drawn 50 ms behind the newest state received, a delay that grows by itself up to 150 ms on an irregular connection. Without states a player carries on for about 100 ms, then freezes.
Reason: gliding between known states is the only way to move fluidly when packets are late or lost. Accepted cost: another player is seen where it was half a ping plus that delay earlier; lag compensation in step 4 judges shots accordingly.

## 2026-12-17 — The local character is predicted, contact with players included

The client moves its own character at once with the shared movement function and corrects itself when the server disagrees. A small correction glides in about 100 ms, one beyond about 2 m is applied at once, and prediction stops after 1 s without the server. The other players block the predicted character where they are drawn.
Reason: keys must answer at once whatever the ping. Not predicting contact would let a player walk into another and be pulled back, which is worse than the small jolt between two moving players already accepted.

## 2026-12-17 — Snapshots acknowledge intents; protocol version 2

Each snapshot tells its receiver the last intent the server applied to its character and how many were waiting. Clients of step 3a are refused by the version check.
Reason: the client needs the first to know from where to replay its prediction, and the second to send its intents just in time.

## 2026-12-17 — Past the prediction limit the client asks for nothing

Once more than one second of intents are unacknowledged, the client keeps sending and predicting intents, but ones that ask nothing except the view. The plan said the character would simply no longer be stepped.
Reason: the client and the server then keep describing the same thing. Keys pressed during the silence are not played back in a burst when the server returns, and the character stops on the server as it does on screen. Decided while coding step 3b and reported to the owner with it.

## 2026-12-17 — The client paces its whole clock to keep a reserve of intents

The client runs its simulation clock up to 5 % faster or slower so that, at the worst moment of the last three seconds, three intents still wait on the server (`network.intent_margin`, `network.pace_range` in `data/client.ron`). The server keeps up to sixteen (`intent_queue_length` in `data/server.ron`, was four).
Reason: an intent that arrives late makes the server repeat the held keys, which shows as a correction. Measured over eight random seeds of one minute each: a reserve of three leaves no correction at a ping of 300 ms with ±50 ms and 10 % loss, two leaves about one every two minutes, and a queue of eight is too short for the bursts of that connection. Accepted cost: the other players see this player about 50 ms later than the ping alone would give.

## 2026-12-17 — The server takes intents from packets that were overtaken

An intent brought by a packet that arrives after a later one is still queued in its place, as long as no later intent has been used.
Reason: each packet repeats only the last four intents. On an irregular connection a packet can overtake several others; the server then skipped the intents only they carried, and key presses were lost. Found by the tier tests of step 3b.

## 2026-12-17 — Rounding differences are resynchronised without counting as corrections

When the server's state differs from the predicted one by less than the fixed tolerances, the client reports no correction but still restarts from the server's state and replays. The tolerances were not loosened.
Reason: a difference of a fraction of a micrometre, left alone, lasts for the whole raid, and one landing turned it into a visible correction on the normal tier. After one silent replay the two computations are identical again.
