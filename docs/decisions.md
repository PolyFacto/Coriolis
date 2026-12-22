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

## 2026-12-17 — Step 4 split in two

Step 4a builds shooting on a perfect connection: projectiles, the test weapon, hit zones, damage, the lengthened firing lane and its targets. Step 4b adds lag compensation and the immediate display of the shooter's tracer and impacts. Both plans were written together; the 4b plan is gone through again with the owner after 4a has been played.
Reason: the step was about the size of step 3, and the owner gets something to judge halfway.

## 2026-12-17 — One projectile system for everything that is fired

A projectile is a point with a position and a velocity that the server advances every step, testing the whole segment travelled. Bullets and, later, rockets go through it; they differ by their values, by what the client draws (nothing, a tracer, a mesh) and by what happens on impact. Shots judged instantly along a line are ruled out.
Reason: the owner wants travel time and drop. Two systems would double lag compensation, tests and the surface open to cheating for the same result.

## 2026-12-17 — Ballistics: muzzle speed, gravity and simple drag, per munition

A bullet is slowed by the air through one drag value per munition; there is no wind and no ballistic table. Values belong to the munition (speed, drag, damage) or to the weapon (rate of fire, modes, spread, barrel position), in a data file, so calibres are added as data.
Reason: the owner wants it simple, with values per calibre in the end. Drag is what tells calibres apart at distance and gives the speed at impact that damage and penetration will use; adding it later would change every trajectory already tuned and tested.

## 2026-12-17 — The bullet leaves from the barrel

A bullet leaves from the barrel and goes where the weapon points. This replaces "shots leave from the eye". The position of the muzzle is computed by the simulation, and the first-person arms follow it. Step 4a builds a muzzle point offset from the eye by values of the weapon; a bullet whose muzzle is masked by a wall hits that wall.
Reason: the owner's choice, for the behaviour of realistic shooters. Accepted costs: very close the impact is slightly below the line of sight, a player can see a target over a ledge and shoot the ledge, and the muzzle has to exist in the simulation although first-person animation is visual only.

## 2026-12-17 — Temporary hit zones

Until the body and its skeleton exist, a character has three simple hit zones placed from its stance (head, torso, legs), each with a damage multiplier.
Reason: fairness is judged far better on "aimed at the head, counted as the head" than on a whole capsule, and the chain from zone to damage is the one the real body will use. Only the shapes are thrown away.

## 2026-12-17 — The engine reports hits; health stays out of it

The engine raises a hit event (shooter, victim, zone, distance, speed at impact, damage). Health is not in the engine: the test ground keeps a minimal life counter of its own, with a return to a start point at zero, in the code that starts the test ground.
Reason: the game's health (limbs, bleeding, healing) will look nothing like one counter and lives in the game's repository. The owner chose this over a generic health component in the engine.

## 2026-12-17 — Three fire modes, enforced by the server

A weapon lists its fire modes among single shot, automatic and burst of N rounds. The server enforces the rate of fire and runs a burst to its end. Whether a weapon fires while sprinting or vaulting is a value of the weapon; the test weapon does not.
Reason: the owner's list of modes. The rate of fire is enforced from the first day for the same reason movement is: the client is never trusted.

## 2026-12-17 — No penetration or ricochet before surface types exist

In step 4 a bullet stops at the first thing it meets. Surface types, penetration and ricochets get their own roadmap entry after asset import. The list of surface types is open and lives in data, and a projectile is built so that it can carry on after an impact.
Reason: penetration only means something with real materials and thicknesses. The owner accepted the delay provided nothing has to be rewritten.

## 2026-12-17 — The firing lane is 300 m long and has moving targets

The lane of the test ground goes from 100 m to 300 m, with silhouettes at 50, 100, 200 and 300 m. Characters driven by the server walk fixed paths across it, with the movement, hit zones and life of a player. No temporary whole-screen zoom is added.
Reason: at 100 m a rifle bullet drops 6 cm in a tenth of a second, which shows nothing. Moving targets let the owner judge lag compensation alone. Scopes magnify inside the lens only, so a zoom key would be thrown away.

## 2026-12-17 — Lag compensation favours the shooter, up to 250 ms

The server judges a shot against the characters where the shooter saw them, and the bullet flies in the shooter's time. It goes back at most 250 ms (`max_rewind`), which covers a ping of 150 ms; beyond that the shooter compensates the surplus. The client only declares the moment it was displaying, which the server checks and bounds.
Reason: without it every shooter leads by their own ping. Accepted cost, in the owner's words what every online shooter pays: a victim can be hit just after reaching cover on their own screen. The ceiling puts the cost of a bad connection on the one who has it. The real remedies are a ping limit at matchmaking and tighter margins on good connections, both recorded in `docs/domains/networking.md`.

## 2026-12-17 — The shooter's picture is immediate; the server confirms what counts

The client shows the tracer, the impacts on scenery and the impacts on characters at once. Hits, damage and death are announced by the server only. A client setting switches impacts on characters to "only once confirmed", and the debug panel counts the disagreements.
Reason: the owner wants shooting to feel very reactive. Accepted cost: rarely an impact is shown on a character that the server does not count.

## 2026-12-17 — Recoil will be computed by the server

Recoil is not built before first-person animation. When it is, it is a deviation the server adds to where the player aims, with a random part.
Reason: a recoil applied by the client can be removed by a cheat or a mouse macro. Computed by the server it can only be compensated with the mouse, as a good player does, and a compensation too perfect to be human is what statistical detection measures.

## 2026-12-18 — Zeroing is built in step 4a and set in game

A weapon lists its zeroing distances in its data (the test weapon: 50, 100, 200 and 300 m, starting at 100 m) and the player steps through them with two keys. The server holds the setting and raises the barrel by a fixed angle per distance, computed from the munition's values so that a level shot crosses the line of sight at that distance. It corrects height only; the barrel stays parallel to the view sideways. The line of sight is the middle of the screen until sights exist. This replaces the first choice of the step 4a plan, which left zeroing for the step that brings sights.
Reason: asked for by the owner, as in every realistic shooter. It costs one angle at the start of a shot and makes the 300 m lane far easier to judge, since the owner knows where the bullet must land. Keys rather than a single value in the file because it is the final behaviour and uses the mechanism of the fire-mode key; held by the server because the client is never trusted.

## 2026-12-18 — Events are acknowledged by a count, per client

Shots, their ends and notices are numbered separately for each client, and every packet of the client says how many it has received in order. The server resends what is not acknowledged. The step 4a plan asked to rely on the packet acknowledgements that already exist.
Reason: packet acknowledgements say which packets arrived, so the server would have had to remember which events each packet carried. A count gives the same guarantee, exactly once and in order, with less state, and does not depend on how events were split between packets. Reported to the owner at the end of step 4a.

## 2026-12-18 — The rules of a game plug into the server through one object

The server is given a `Rules` object when it starts. It hears arrivals, departures and hits, may drive characters it added, decides what small status each player receives, and acts through a narrow control: read characters, place one, add or remove a character that is not a player, send a notice. Status and notices are bytes the engine carries without reading. The rules of the test ground (life, return to a start point, kill notice, targets) are written against it in `coriolis_server::test_ground`.
Reason: it is the first piece of the boundary between the engine and the game's repository; life and death must not leak into the engine. It grew a little beyond the plan's "receives hit events and may place a character": arrival and departure hooks, because life has to start and end with a player, and placing a character anywhere, because a target returns to the start of its path and not to a start point. Reported to the owner at the end of step 4a.

## 2026-12-18 — The firing lane is 16 m wide and its targets cross it

The lane is 310 m long and 16 m wide instead of 8 m. Silhouettes stand on its west side and the three moving targets use the rest: still at 25 m, walking at 50 m, sprinting at 100 m. Posts stand every 25 m.
Reason: a target crossing 8 m at a sprint is in view for hardly more than a second, too short to judge a lead; and silhouettes in the middle hid the targets behind them.

## 2026-12-18 — A round is judged where each character was when it went by, as if it had left when it was aimed

Within a simulation step a round covers 15 m and a sprinting character 11 cm. The server, and the client for its own rounds, look each character up at the moment the round passes it within the step, not at the end of the step. That moment is counted as if the round had left at the end of the step it was fired in, which is when the view it was aimed with was taken, although the round flies the rest of that step at once.
Reason: found while building the agreement test of step 4b. Judging at the end of the step, a head shot led exactly for the time of flight missed a sprinting target, with no latency at all: the error was as large as the radius of a head. The plan's test asks that a shot led for the flight time only hits the zone aimed at; this is what makes it true. Reported to the owner at the end of step 4b.

## 2026-12-18 — `max_rewind` ships at 0.35 s, not 0.25 s

The ceiling of lag compensation in `data/server.ron` is 0.35 s.
Reason: the plan gave 0.25 s as the value that covers a ping of 150 ms and asked to settle it against the tier tests. Measured, a client at 150 ms displays the others 0.30 to 0.32 s in the past, because the display delay and the reserve of intents add to the ping; at 0.25 s every shot of the normal tier was cut and the agreement test failed. 0.35 s is the smallest round value that covers the normal tier. It is the owner's to tune in the check of step 4b; the objective recorded for after this step (tightening the display delay and the reserve on a good connection) would allow lowering it.

## 2026-12-18 — The server bounds a claimed display moment by what it can explain itself

Besides the ceiling, a rewind is never longer than the measured ping plus `max_display_delay` plus `rewind_tolerance` plus the intents that were waiting and one step. Two settings were added to `data/server.ron` for it.
Reason: the plan asked that a displayed time "beyond what the connection explains" be bounded. The server knows the ping and the queue; it does not know the display delay a client really uses, so it grants the longest one a client may use. What a lying client can still gain is written in `docs/domains/networking.md`.

## 2026-12-18 — What only the shooter needs is sent to the shooter only

How far back a round was judged, and where its target was judged to be, are events sent to the shooter alone; the second only from a server that allows development requests. The path of the server's round shown by F4 is not sent: the client flies it again from the shot event every client already receives.
Reason: the server sends a client only what it is entitled to perceive; where the server judged a target is a development aid and tells more than a player should know. Flying the path again costs no bandwidth and uses the shared function, so it is the server's path.

## 2026-12-18 — A snapshot carries the whole state of the receiver's weapon

Fire mode, zeroing, cooldown, rounds left of a burst, rounds fired and trigger, instead of fire mode and zeroing only.
Reason: the client now predicts its weapon; to be corrected it must be given everything the weapon's step depends on, as for the character.

## 2026-12-18 — Recoil is procedural and random, from a vertical and a horizontal value per weapon

Each weapon has a vertical recoil value and a horizontal recoil value in its data. Each shot moves the barrel by an amount the server draws at random from them; no fixed pattern is stored. Only the server knows the draw, and the client is never told it in advance. The same holds for spread. What the player sees (arms and weapon placed by procedural inverse kinematics) follows the barrel and decides nothing. This completes the decision of 2026-12-17 and settles the open question of the step 4b plan.
Reason: decided by the owner. A cheat that removes recoil on the client changes nothing, since the bullet leaves from the server's barrel; a cheat that compensates with the mouse cannot compensate a draw it does not know. Accepted cost: the tracer and the impact the client shows at once come from its own draw, so they can differ a little from the real bullet; the server's verdict, the counters of the debug panel and the "once confirmed" setting are what tell the truth. How much of each value is steady and how much is random is tuning, set in the weapon's data.

## 2026-12-18 — `max_rewind` ships at 0.2 s, the ceiling of competitive shooters

The ceiling of lag compensation in `data/server.ron` is 0.2 s, to be adjusted after playing. This replaces the 0.35 s of the entry above.
Reason: decided by the owner, who found 0.35 s high: it is the longest a player can be hit after reaching cover, 2.3 m at a sprint. 0.2 s is the default of the Counter-Strike servers and was the ceiling of Valorant before it went down to 0.14 s. Known cost: with the present display delay and reserve of intents, 0.2 s covers a ping of about 50 ms, so at 150 ms a shooter has to lead by about 0.1 s and the promise of the normal tier does not hold for shots; the panel and the counters report it. Tightening those two margins on a good connection, already recorded as the next objective, is what brings the two together. The agreement tests of the normal tier keep running with a ceiling of 0.35 s, and one test covers a shot cut at 0.2 s.

## 2026-12-18 — Rendering comes next, as phase 2

After phase 1 the renderer is rebuilt before anything else, in steps 5a to 9 of `docs/roadmap.md`, run one after the other up to an imported, lit and shadowed environment. Asset import arrives right after the foundations, in a minimal form, so that levels of detail and materials are judged on the owner's models; surface types arrive with it, and penetration and ricochets right behind. Material, light and shadows come before continuous detail.
Reason: decided by the owner, who preferred the large foundation work to a short gameplay step. Import alone felt premature while the step 1 renderer, which draws one mesh per call, is to be replaced. The owner is a 3D artist: a picture that can be judged matters more than finishing geometry first, and the cluster hierarchy was already to wait for real environments to measure it.

## 2026-12-18 — Hardware ray tracing is required

The engine requires a graphics card with hardware ray tracing and has a single lighting path. Lighting is kept isolated so that a mode without it stays possible; adding one is reconsidered with the figures of the beta.
Reason: decided by the owner after seeing the figures. In the Steam survey of November 2026 about 69 % of players have a discrete card with ray tracing, about 18 % a card without (GTX 1000 and 1600 series and older, RX 5000 and older, Intel integrated graphics), about 4 % AMD integrated graphics, and 8.5 % are not detailed. Most of the cards without it are already below the performance target (a GTX 1650 or 1060 has about a third of an RTX 3060); what the requirement alone excludes is the old high end (GTX 1070 to 1080 Ti, RX 5700 XT), a share that shrinks before release. Two paths would double the lighting code nobody reviews and give players different pictures in dark interiors, which is a fairness problem. Indirect light that follows holes shot in walls is far simpler with it.

## 2026-12-18 — Minimum of 8 GB of video memory and an SSD

Textures and meshes are loaded on demand to fit in 8 GB of video memory, from an SSD.
Reason: decided by the owner. 8 GB is what the Radeon RX 6600 of the target class has; 6 GB would constrain every map and 12 GB would exclude most mid-range cards. Loading during a raid with a single loading screen assumes a fast disk.

## 2026-12-18 — Continuous detail stops at the cluster hierarchy

Scenery is authored mid-poly and continuous detail is a hierarchy of clusters drawn through the GPU's ordinary rasteriser, without a special path for pixel-sized triangles. Levels of detail are always generated, never hand-made, and chosen by their error on screen. This makes the rendering entry on cluster-based geometry precise; it does not change it.
Reason: decided by the owner. Raw sculpts would need the special path, far more disk and memory, and several more steps at a high technical risk, for a gain the owner's mid-poly models do not need.

## 2026-12-18 — Occlusion is automatic; nothing is placed by hand

The GPU finds what is hidden from the depth of the picture. Artists place no rooms or portals.
Reason: decided by the owner. It costs artists nothing, works indoors and outdoors, and a hole shot in a wall is accounted for by itself, where portals would have to be redone. Portals come back only if measurements on real buildings ask for them.

## 2026-12-18 — What affects visibility is the same for every player

Small distant objects are left out by one rule for everybody, and never characters or what can hide a character; exposure adapts within a limited range that cannot be turned off; fog is identical for all. This extends the rule that competitive settings cannot be turned off.
Reason: decided by the owner. A quality setting that removes cover or brightens a dark corner is an advantage for whoever lowers it.

## 2026-12-18 — Reference images and a replayed flight guard the renderer

Fixed views of the sample scenes are compared with validated images on every change, and a recorded camera flight produces a performance report compared from step to step. Performance on target hardware stays an estimate until beta testers measure it.
Reason: decided by the owner. Nobody reviews the code, so a discreet regression (a shifted shadow, a level of detail chosen too early) would otherwise go unseen for weeks. The owner chose not to buy a reference card and to rely on beta testers.

## 2026-12-18 — The district is walked on foot from step 5a

The second sample scene, a district of about 300 m by 300 m generated by code, has its collisions and is loaded by the server from the step that creates it, not only flown over. The server chooses the scene and tells the client when it connects.
Reason: decided by the owner. Occlusion, from step 5b, matters at eye level inside a room, which a fly-over does not show. The extra cost is small since walls and floors are the same boxes as the test ground.

## 2026-12-18 — The old renderer is measured, then replaced; the two never coexist

Step 5a first runs the recorded flight of the district on the step 1 renderer and commits its report, then replaces that renderer entirely. There is no switch between the two.
Reason: accepted by the owner. A switch would mean teaching the old path the district and keeping it alive for one step, work thrown away and dead code meanwhile. Same flight, same machine, two reports side by side give the comparison.

## 2026-12-18 — The owner records the flights; reference reports live in `docs/reports/`

A key records a camera flight to a data file and a launch argument replays it identically and writes a report. The reference report of each rendering step is committed under `docs/reports/` with the card that produced it.
Reason: accepted by the owner, who chooses what a flight shows and will need the recorder for imported environments anyway. CI has no graphics card, so the comparison from step to step is made on the owner's machine and the committed reports are its memory.

## 2026-12-18 — `meshopt` is approved for clustering and decimation

Meshes are cut into clusters, and from step 7 decimated, by `meshopt`, the Rust binding of the C++ library meshoptimizer.
Reason: decided by the owner on the preparation's recommendation, after hesitating over C++. It is the reference of the field and covers both needs with one dependency; the quality of clusters conditions culling, levels of detail and the later hierarchy, and nobody reviews an in-house version. The C++ is compiled as is, runs at launch or at import on our own meshes, never on the server nor during a raid. A pure Rust port exists (`meshopt-pure`) but had a single release seven weeks old; it can be reconsidered at step 7.

## 2026-12-18 — Step 5a is built in two branches

The district, the choice of the scene, the flights and the reference report of the step 1 renderer are one branch, merged on its own; clustering, the new renderer, the figures panel and the view modes are a second one, with its own conversation.
Reason: proposed by the coding conversation and accepted by the owner. The plan names that point as one where the checks are green, and a conversation that replaces the renderer starts better from a merged district and a committed reference than from two thousand lines of unmerged scenery.

## 2026-12-18 — A flight is replayed alone, in a fixed window, without overlay

`--replay` excludes `--connect` and `--scene`: the client starts its internal server on the scene the flight names, in a window of 1920 by 1080 pixels that cannot be resized, and draws the scene alone.
Reason: decided while coding. Two reports only compare when they drew the same picture at the same size, and the debug panel would add its own cost to every frame of both renderers. The figures the panel shows live and those of a report still come from the same code.

## 2026-12-18 — A flight records what is seen, on foot or flying

F5 records the view that is drawn, through the eyes of the character as well as from the free camera, and switching between the two does not end the recording.
Reason: asked by the owner at the end of the first branch of step 5a. Walking is simpler to steer than the free camera, and eye level inside rooms and streets is where occlusion will matter in step 5b. A flight stays a list of views, so replays and reports do not change.

## 2026-12-18 — The supplied flight of the district is the owner's

`data/flights/district.ron` is a flight the owner recorded, on foot from a start point and then flying above the roofs. It replaced a first one computed from waypoints before anything was merged, and the reference report of the step 1 renderer was produced with it.
Reason: accepted by the owner on the assistant's recommendation. A flight that walks the streets and then flies over them shows more of what the renderer will be judged on than a smoothed path. Replacing it later means the reports before and after no longer compare.

## 2026-12-18 — Mesh shaders are required

The GPU culls and draws clusters with mesh shaders. A card without them is refused at launch with a message that names what is missing. Culling by a compute pass with ordinary indirect drawing is kept as a fallback, to be decided on the figures of the beta.
Reason: decided by the owner on the preparation's recommendation. One shorter path, on the cards hardware ray tracing already requires, and the natural way to continuous detail. Accepted risk: mesh shaders are reputed slower on Radeon, the RX 6600 is a target card, and it cannot be measured without a reference machine.

## 2026-12-18 — The graphics card judges clusters in runs of 32 of one object

The scene is handed to the graphics card as a list of runs: up to 32 consecutive clusters of one placed object. One task shader judges a run: the object's sphere against the view first, then each cluster (out of view, facing away), and starts one mesh shader per cluster that is left. A batch of objects is one draw call, more only beyond what the card accepts in one call.
Reason: decided while coding. An object out of view costs one test per run instead of one per cluster, and a task shader that starts up to 32 mesh shaders is what cards handle well. The size of a run is a constant shared by the shaders and the renderer.

## 2026-12-18 — An object stretched unevenly is not culled by facing

An object whose placement scales its axes differently (the tubes that draw the hit zones of characters) is still culled when out of view, never because it faces away.
Reason: decided while coding. The cone that says a cluster faces away is computed on the mesh as modelled and stays right under any rotation, move or even scaling, not under an uneven one. Skipping the test on those few objects is exact; correcting the cone for each would be approximate.

## 2026-12-18 — What Rust and the shaders share is written once

Constants, binding numbers and the layout of every record the renderer hands to the shaders are declared in one file of `coriolis_render`, from which the build generates both the Rust types and the Slang source. The build fails when a record would not have the same layout on both sides.
Reason: decided while coding, to keep the rule against duplication: a field added on one side only would otherwise draw garbage without any error.

## 2026-12-18 — The same culling rules run on the CPU, in tests

`coriolis_render::culling` holds in Rust the rules the task shader applies (frustum, sphere, cone). A headless test draws the clusters of real meshes from many points of view and checks that nothing the rules leave out has a triangle that would be seen.
Reason: the plan asks for culling proven without a graphics card, which CI does not have. The shader is a transcription of that module, sharing its constants; the pictures compared on the owner's PC cover the transcription.

## 2026-12-18 — The counters of culling stay in the card's memory and are copied out

The shaders add to counters held in the graphics card's own memory; after the frame these are copied to memory the CPU reads, two frames later. They are counted only while the debug panel is open or a flight is replayed.
Reason: measured while coding. With counters written directly in memory the CPU reads, the replay of the district took 1.2 ms per frame instead of 0.45 ms. Copied out, counting costs 0.01 ms: 0.46 ms with, 0.45 ms without.

## 2026-12-18 — At most 1,024 moving objects

Objects that move (the characters of other players) are sent again each frame, up to 1,024 of them and 8,192 runs; beyond, drawing stops with an error. The scene itself is sent once.
Reason: decided while coding. A fixed size keeps per-frame memory allocated once; 1,024 is far above the hit zones of fifteen players. Animated characters of later steps get their own path.

## 2026-12-18 — Occlusion never leaves an object out

Each frame the renderer draws first what was visible in the previous frame, tests everything else against the depth just obtained, and draws in the same frame what has just come into sight. Objects, then their clusters, moving objects included.
Reason: decided by the owner while planning step 5b. Testing against the previous frame only is simpler and a little cheaper, but an object or a player coming into sight can appear a frame late, exactly when a corner is passed; in a PvP shooter that cannot be made up for, whereas the extra cost is measured by the flight report.

## 2026-12-18 — F6 freezes the culling; what was left out stays absent

F6 freezes the culling at the view of that moment, on foot or from the free camera. The frozen field of view is drawn as a pyramid of lines, a mention on screen says the culling is frozen, and the figures gain the clusters culled because hidden. There is no view mode that draws what was left out as a ghost.
Reason: decided by the owner while planning step 5b. Occlusion is judged at eye level, so the freeze must work on foot; the pyramid tells from afar where the view was. The ghost view is a second drawing path to write and keep, and the world with holes and the figures are enough to judge; it can be added later.

## 2026-12-18 — CI on Linux is the reference for reference images

The fixed views are drawn by CI on Linux with software Vulkan, without a window, and compared with images committed in the repository. A difference fails a required job and hands out the reference, the new image and their difference; the owner validates new images, which are always CI's. CI on Windows draws none.
Reason: decided by the owner while planning step 5b. Two machines do not draw the same pixels, so one must be the reference, and CI is the only one where forgetting is impossible; a driver update on the owner's PC could change images without a change of code. Not verified when decided: that software Vulkan on GitHub's machines runs our mesh shaders. The first branch of step 5b checks it first; the fallback is the owner's PC as the reference, to be decided again by the owner.

## 2026-12-18 — Six reference views at 1280 by 720, with a small tolerance

The avenue, the overview, the street and a room of the district, the firing lane of the test ground, and the overview with coloured clusters. A view fails when more than a few pixels differ visibly; the two thresholds are values of a data file. The references are drawn by the renderer of step 5a before occlusion is built, which must leave them unchanged.
Reason: decided by the owner while planning step 5b. The views cover the long sight line, the mass of objects, interiors, the other scene and the cutting of models. The size keeps a public repository light. An update of software Vulkan on CI may move a few edge pixels, which must not block; a missing object or a changed colour must.

## 2026-12-18 — `png` is approved for image files

Reference images are PNG files read and written by `png` 0.18, which will also read textures at step 6a. It stays out of what the server compiles.
Reason: decided by the owner on the preparation's recommendation. Pure Rust, MIT or Apache-2.0, the reference of the field; GitHub displays the images. A format of our own would weigh about 2.7 MB per image in a public repository and only postpone the same decision by two steps. It brings `crc32fast`, `fdeflate`, `flate2`, `miniz_oxide`, `simd-adler32` and `adler2`, all under licences already allowed.

## 2026-12-18 — The district is not made denser for step 5b; a second flight on foot

The district keeps its constants. The supplied flight is replayed after occlusion, and the owner recorded a second flight entirely on foot, through the avenue, a street, a building and its rooms (`data/flights/district_on_foot.ron`), replayed before and after occlusion.
Reason: decided by the owner while planning step 5b. A denser district would make the reports of step 5a impossible to compare with the next ones; clusters and triangles drawn already show the gain. The supplied flight is mostly a fly-over, where almost nothing hides anything. Density is reconsidered at step 6a with the owner's models.

## 2026-12-18 — Step 5b is built in two branches

The reference images are one branch, merged once the owner has validated them; occlusion and the freeze are a second one, with its own conversation.
Reason: decided by the owner on the preparation's recommendation. Occlusion is then written under a guard already validated, and whether software Vulkan on CI can draw the views is known before anything is built on it.

## 2026-12-18 — Occlusion first; automatic reference images postponed

Step 5b is built in one branch: occlusion, the freeze, the figures and the reports. That it leaves out nothing visible is proven on the owner's PC, by capturing six fixed views before and after and comparing them pixel by pixel. The reference images drawn by CI are postponed and planned again with the owner before step 7 or step 8. This replaces "Step 5b is built in two branches" and puts off, without undoing them, "CI on Linux is the reference for reference images" and "Six reference views at 1280 by 720, with a small tolerance"; `png` stays approved and unused until then.
Reason: decided by the owner on the assistant's recommendation, when the first branch started and the owner asked what the images were for. A whole branch of infrastructure came before anything visible or measurable in game, while the same proof can be had at once on the owner's PC. Accepted cost: until the reference images exist, nothing automatic watches the picture between steps. Learnt before stopping: the software Vulkan device of GitHub's Linux machines (Mesa 26.2.4) offers everything the renderer requires, mesh shaders included; nothing was drawn with it.

## 2026-12-18 — What the scene remembers is one bit per cluster; moving objects are not remembered

The renderer keeps, in graphics memory, one bit per cluster of the scene: whether the latest frame found it visible. The early pass draws those; the late pass judges everything, draws the rest and writes the bits again. Moving objects have no memory: they are all judged by the late pass.
Reason: decided while coding step 5b. Runs of 32 clusters make a bit per cluster one word per run, written by the one task shader that judges it. Moving objects are rebuilt every frame and are few (at most 1,024); judging them against the depth of the scene hides them correctly without remembering anything.

## 2026-12-18 — The pyramid of depths starts at half the size of the image

The first level of the pyramid is half the depth buffer, each next one half of the one before, each texel keeping the farthest depth it covers. A sphere is read in the level where its rectangle on screen fits in two texels by two.
Reason: decided while coding step 5b. A full-size first level would only serve spheres one or two pixels wide and would quadruple the memory (3.4 MiB at 1920 by 1080 as built). The rules are written once more on the CPU in `coriolis_render::occlusion`, apart from the rules of step 5a in `culling`, so that they are tested without a card.

## 2026-12-18 — A frozen frame is one pass against the frozen pyramid

While the culling is frozen, a frame has no early pass, builds no pyramid and remembers nothing: one pass judges everything from the frozen viewpoint against the pyramid of the last frame before the freeze. A replay ignores the freeze.
Reason: decided while coding step 5b. The frozen picture is then exactly what the last live frame judged worth drawing, whatever the camera does afterwards, and the measured path of a replay cannot be altered by a key.

## 2026-12-18 — A flight file may name its view mode

A flight file has an optional `view` field (`"normal"`, `"clusters"`, `"objects"`); a recorded flight never writes it.
Reason: added while coding step 5b, a departure from its plan reported to the owner: the sixth fixed view is the overview with coloured clusters, and a replay was the only way to capture a view without a hand on the keyboard.

## 2026-12-18 — glTF is the only import format

The engine imports glTF 2.0 and nothing else, as `.glb` or as `.gltf` with its files beside it; one file is one placeable object. FBX is given up and OBJ is not added; skeletons and animation will come through glTF. This replaces "import supports glTF and FBX".
Reason: decided by the owner while planning step 6a, after first leaning towards FBX or OBJ. glTF is open, fixes units and axes, carries Blender's Principled material, vertex colours and skeletons, and has a mature reader in Rust. FBX is proprietary without a public specification and its Blender export needs the most care; OBJ carries neither the materials of step 8 nor animation. One format is one path to keep right.

## 2026-12-18 — `gltf` and `serde_json` are approved; `png` enters the project

glTF files are read with `gltf` 1.4 without its default features, so without its own image loading; `serde_json` comes with it and enters a shipped program for the first time (it was only there through `criterion`). Textures are PNG, read with `png` 0.18. None of them is compiled by the server.
Reason: decided by the owner on the preparation's recommendation. Pure Rust, MIT or Apache-2.0, the reference of the field. A reader of our own would still need `serde_json` and add several hundred lines to keep right for a format others already read. Its image loading would bring the `image` crate and formats that are not wanted.

## 2026-12-18 — Models live on the project's side, in a content folder

A project has one content folder organised like Unreal's `Content`, where an asset is named by its path. Real models live in the game's repository; this one holds a few sample models made for the purpose, exported from Blender by the owner.
Reason: decided by the owner while planning step 6a. The repository is public, and the engine must not assume that assets are its own.

## 2026-12-18 — An asset is a source and a small settings file; converted data is a cache

A model is its glTF export plus an optional text file of settings beside it; a material and a placed object are each a small text file. What import produces is a cache git ignores, rebuilt by itself when a source or the format changes. The settings files are final: the editor will read and write them, and its content browser shows one item per asset.
Reason: decided by the owner while planning step 6a, after asking why there is no single asset file as in Unreal. One binary file per asset cannot be compared or merged by git, makes the repository grow at every reimport, and must be saved again when the engine's format changes. The count of files is the same as Unreal's.

## 2026-12-18 — The dedicated server never converts assets

The client imports by itself, at launch and while it runs; `coriolis_import` imports a content folder from the command line. The dedicated server only reads imported content, when it starts, and refuses to start when a model it needs is missing from the cache or changed since. A client says on screen when its content differs from its server's.
Reason: decided by the owner while planning step 6a. The server stays light and compiles neither the glTF reader, nor PNG, nor clustering; in production it never receives source files. A server that imported collisions itself would never show the message, at the price of two import paths to keep identical. Reloading a server with players connected is left to the editor's collaboration work.

## 2026-12-18 — Simple and complex collision, with two channels first

An imported model keeps a simple collision, its convex `UCX_` volumes, and a complex one, its visible triangles. Movement reads the simple one and shots the complex one. A model's settings say per channel whether it blocks or is ignored; by default movement falls back on the visible triangles when there is no `UCX_` volume. More channels come with the step that needs them; a channel system defined by the game is not built now.
Reason: decided by the owner while planning step 6a, correcting a simpler proposal: some models have no collision at all (grass), a staircase is walked on a ramp while feet and bullets need the real steps, and in a shooter a bullet must stop on what is seen. Unreal's model is the one the owner knows. Nothing would use more channels yet.

## 2026-12-18 — A map is a folder with one file per placed object, on top of a generated scene for now

A map is a folder of the content holding one file per placed object, read again when a file changes; the editor will read and write the same files. Provisional: the test ground and the district stay generated by code and the map of the same name is added on top.
Reason: decided by the owner while planning step 6a. A single list per scene, first proposed, was a crutch unlike the format already decided for maps; using the final format now means nothing is thrown away when the editor arrives. The owner asked that the generated scenery under a map be written down as provisional.

## 2026-12-18 — A surface type is set once per material, recognised by its Blender name

The list of surface types is `data/surface_types.ron`. A material is recognised by its name in Blender and has one file in the content that names its type; a material without a file gets the default type and is listed in the debug panel. A view mode and the name of the type aimed at let the owner check before step 6b uses them.
Reason: decided by the owner while planning step 6a. It is Unreal's physical material: set once, shared by every model that uses the material. The file is the seed of the material file of step 8.

## 2026-12-18 — Step 6a is built in two branches; the district is not made denser

First what is seen (import, textures, maps, reimport), then what is touched (collisions, channels, surface types, the dedicated server), each with its own conversation and owner check. The generated district keeps its constants; density is asked again at step 7.
Reason: decided by the owner on the preparation's recommendation. The step grew while it was planned. A district left alone keeps the flight reports comparable with steps 5a and 5b, and step 7 is the one that needs a dense scene of real models.

## 2026-12-19 — The importer reads glTF buffers itself

`gltf` is used to parse and validate the document; the importer reads positions, normals, UVs and indices from the buffers with its own bounds-checked code, without the library's `utils` feature. It also checks the accessor indices of every mesh before the library validates the file.
Reason: found while building the first branch of step 6a. A content file may be half written or damaged, and import must answer with a reason, never a crash. The library's readers assume a valid file, and `gltf-json` 1.4.1 panics in its own validation on a mesh that names a missing accessor. Departs from the plan, which named the `utils` feature; the `KHR_texture_transform` feature was added so that an ignored texture transform is reported.

## 2026-12-19 — The cache is one file per model, textures apart under the fingerprint of their pixels

`imported/models/<asset>.drawing` holds a model's parts ready to draw and the fingerprints of every file it was made from; `imported/textures/<fingerprint>.png` holds each texture once, whatever number of models wear it. Cache files of deleted assets are not removed yet.
Reason: chosen while building the first branch of step 6a, the plan leaving the layout open. A model checks by itself whether it is current, a retouched texture reaches every model that wears it, and graphics memory holds a shared texture once. Pruning is left out because deleting the cache is always safe; it is listed in the open questions of `editor.md`.

## 2026-12-19 — The renderer removes what the content no longer uses

Meshes and textures of models that are replaced or no longer placed leave graphics memory as soon as the scene stops drawing them. The tables the shaders read are closed up and sent again.
Reason: required by the plan of step 6a: an artist exports the same model dozens of times in a session, and memory that only grows would end the session. Closing the tables up keeps the shaders and the culling unchanged, which the unchanged flight reports confirm; the price is a short hitch at each reimport.

## 2026-12-19 — A model's collision is its own cache file, readable without the importer

`imported/models/<asset>.collision` holds the corner points of the simple volumes, the visible triangles with a run per material, and the channel responses of the model's settings file. `coriolis_core::content` reads it; the convex shapes and the triangle mesh are built by `coriolis_physics` when a world is made.
Reason: chosen while building the second branch of step 6a. The server must collide against exactly what was imported without compiling anything that converts assets, and the file must not depend on the version of the physics library, which is behind our own interface so that it can be replaced.

## 2026-12-19 — Placed triangles are baked into one mesh per channel; a world is replaced, never edited

The static world holds the generated solids, the hulls of the placed models, and one triangle mesh for movement and one for shots, each holding every placed model's triangles in world space. Changing the placed models builds a new world from the previous one, off the main thread in the client.
Reason: found while building the second branch of step 6a. Parry refuses a compound that holds triangle meshes, and one mesh per channel keeps a query to three parts whatever the number of models. A world that is never edited can be handed between threads and to the internal server between two steps without anyone seeing half a scene. To revisit with streaming, which will want a mesh per zone.

## 2026-12-19 — A shot's hit is its own type, and the scenery fingerprint travels as an event

`cast_shot_ray` returns a `ShotHit` (the ray hit and its surface type) and movement has its own ray query, instead of one `RayHit` gaining a surface type. The fingerprint of what a server collides against is a reliable event sent on arrival and on change, instead of a field of the answer that admits a client.
Reason: both depart from the plan of step 6a, for reasons found while building. Movement rays and rays against a character's capsule have no surface type to give, and two queries make it impossible to ask the wrong channel. The server inside a client receives new collisions while its client is connected, so the fingerprint must be able to change after admission; an event covers arrival and change with the mechanism that already delivers exactly once.

## 2026-12-19 — Thickness is measured on the mesh, or declared per material as a sheet

A material is solid by default: the matter a round crosses is measured between the face it enters and the face it leaves. A material file may instead declare a sheet of a given thickness, which each face crossed then costs. A solid material with no way out stops the round, and the debug panel lists solid materials worn by an open mesh.
Reason: decided by the owner while planning step 6b, on the preparation's recommendation. Measuring alone counts a hollow crate as full of wood and stops everything on a plane; declaring alone makes a pillar cost as much as a partition of the same material. The artist's rule is short: a solid wall has its two faces, whatever is hollow or thin wears a sheet material.

## 2026-12-19 — Matter slows a round: a speed loss per surface type, a penetration per munition

Each surface type says how much speed a round loses per centimetre crossed, or that it is never crossed; the munition has a penetration that divides the loss. A round comes out slower or stays inside. The default type is never crossed.
Reason: decided by the owner while planning step 6b. A maximal thickness per type was rejected: distance would not count. Speed is what a round already carries and what the owner reads in the panel; the roadmap's "remaining energy" is replaced by it. The munition's value prepares values per calibre.

## 2026-12-19 — The engine reports what a round went through; damage is the game's

The engine does not turn the speed a round has left into damage. The hit event says the speed at impact, what the round crossed, the speed it lost there and whether it ricocheted. The fixed damage of the test ground stays sample code.
Reason: the owner's answer when asked whether damage should follow speed: damage is gameplay, which this repository never holds.

## 2026-12-19 — Ricochets: an angle, a chance both ends compute, a mirror

Each surface type has a ricochet angle, a chance to bounce below it and the share of speed kept. The bounce is a mirror with no random deviation. The chance is worked out from a seed of the raid, the shooter, the number of the shot and the number of the impact, so the server and the clients find the same result; a round has a maximal number of bounces.
Reason: decided by the owner while planning step 6b. The preparation proposed no chance at all, because the shooter's tracer is shown before the server answers; the owner asked for a chance to bounce without deviation, and a draw both ends can compute keeps the tracer right. A modified client can know in advance whether a shot bounces, which gains it almost nothing; spread stays apart, since knowing it lets a cheat compensate.

## 2026-12-19 — Rounds still stop in characters; glass and plasterboard are crossed without breaking

Provisional. A round stops in the first character it meets until the real body, its hitboxes and armour plates exist. Glass and plasterboard are crossed like any matter; breaking and holes come with destruction.
Reason: decided by the owner while planning step 6b. A thickness measured on three temporary capsules would mean nothing, and what is built (a round that carries on after an impact) serves as it is when bodies arrive.

## 2026-12-19 — Test panels are generated by code; generated scenery can name a surface type

The firing lane gains rows of panels per surface type in growing thicknesses, silhouettes behind them and inclined plates for ricochets, all generated. The owner's sample models stay for the real path, the crate's material becoming a sheet. Step 6b is built in one branch.
Reason: decided by the owner while planning step 6b. Generated panels have exact thicknesses, wait for no export and are what the headless tests shoot; imported models prove the path from Blender. Crossing and bouncing share one mechanism, so two branches would change the protocol and the display twice.

## 2026-12-19 — Surface values are the server's and are tuned while it runs

The list of surface types is followed by the server while it runs and sent to its clients like movement and shooting values; a client uses its server's list.
Reason: agreed with the owner while planning step 6b, so that penetration is tuned by saving a file and shooting again, against a dedicated server too. The shooter's client flies its own rounds ahead of the server and must use the same values.

## 2026-12-19 — What a round does where the plan of step 6b was silent

A bounce that would leave a round under its spent speed does not happen: the round tries to go through instead. Matter with no way out within what the round can still cross stops it. Volumes that overlap or touch are one stretch of matter, and one of a type that is never crossed closes the way. A round that stays in matter is reported where it went in, with its depth. A sheet at an angle costs at most ten times its thickness, and a round meets at most 12 surfaces. The time spent in matter is not counted.
Reason: settled by the assistant while building step 6b and told to the owner in its report. Each is the simplest rule the server and the clients compute alike from what both know; none is a tuning value, and each has a test.

## 2026-12-19 — Thicknesses are written in centimetres

A sheet's thickness and the loss of a surface type are written per centimetre in files, with the unit in the name of the field (`sheet_thickness_cm`, `SpeedLossPerCm`). Lengths stay in metres in memory and everywhere else.
Reason: announced to the owner before coding step 6b. Planks and sheet metal are thought of in centimetres and millimetres, and a unit in the name cannot be misread.

## 2026-12-19 — Tuning values travel in parts

Each set of tuning values is sent in as many packets as its text needs, at most 64, and put together by the client. This serves the three sets, so movement and shooting values may outgrow one packet too.
Reason: the list of surface types no longer fits one packet once each type carries its values, and the plan of step 6b asked for this to be solved rather than the list shortened. Announced to the owner before coding.

## 2026-12-19 — A client uses no surface list but its server's

The client no longer reads `data/surface_types.ron`. It waits for the list of its server before it loads the scene, and resolves its generated scenery and its material files against it.
Reason: settled while building step 6b, as the consequence of "surface values are the server's". A client's own rounds must fly through the same matter as the server's; two lists would be two truths, and a type travels as its place in the server's list. With the server inside the client, saving the file still shows at once.

## 2026-12-19 — The fingerprint of the scenery covers what material files declare

The fingerprint a client compares with its server's also changes when a material file names another surface type or another thickness.
Reason: settled while building step 6b. A crate that is a sheet on one side and solid on the other sends rounds through on one side only, which is exactly what the "content differs" mention is for.

## 2026-12-19 — The seed of a raid is not the seed of the spread

The server draws two numbers when it starts: one for the spread, which stays secret, and one for the draws of ricochets, which it tells its clients.
Reason: settled while building step 6b. The owner accepted that a client can compute whether a shot bounces; telling the spread's seed would let a cheat cancel the spread.

## 2026-12-19 — Reference images are drawn on the owner's PC, not by CI

Fixed views of the sample scenes are drawn by the owner's graphics card with one command and compared with images the owner validated. The assistant runs it at the end of every step that touches the picture, before calling the work done, and shows the owner the views that differ with their difference. A wanted change replaces the references once the owner has validated it. CI draws no images. This replaces the choice of 2026-12-18, kept in `docs/plans/step-5b-occlusion-and-reference-images.md`, that made CI on Linux the reference.
Reason: decided by the owner on 2026-12-19, when the reference images came up again before step 7. GitHub's machines have no graphics card: they would draw six views of 13.7 million triangles in software on every change, for a time never measured but likely long. The owner's card draws them in seconds. What is given up: nothing blocks a merge on its own, so the check rests on the method; and a driver update may move pixels, which means validating the images again.

## 2026-12-19 — A change made of Markdown files alone runs no CI

CI ignores pushes and pull requests whose changed files are all Markdown (`paths-ignore` on `**.md`). Any other file in the change runs all of CI.
Reason: asked by the owner on 2026-12-19 so that plans and documentation do not wait for builds, tests and benchmarks they cannot affect; no code reads a Markdown file. It holds because no check is required to merge into `main`: if one ever is, a skipped workflow leaves it waiting, and the skip has to move into the jobs.

## 2026-12-19 — Seven reference views at 1920 by 1080, with no tolerance

The six views of step 5b and a seventh at eye level on the owner's sample models of the test ground, drawn at 1920 by 1080. A view differs as soon as one pixel differs; the two thresholds stay values of a data file, at zero. In the reference images the targets of the firing lane stand at a fixed point of their track; in game they keep moving. This replaces the size and the tolerance of "Six reference views at 1280 by 720, with a small tolerance".
Reason: decided by the owner on 2026-12-19 while planning the reference images (`docs/plans/reference-images-on-the-owners-pc.md`). No view watched imported models, which steps 7 and 8 change. The owner's card drew the same view twice with no pixel differing in step 5b, and a difference only means it is shown to the owner; the tolerance existed for software Vulkan on CI. The size is what is seen in game, where a distant defect is still several pixels wide; about 5 MB per validation of the seven is acceptable. Targets left out of the comparison, as in step 5b, would leave a defect of the targets unseen.

## 2026-12-19 — Reference images are drawn after every change to code or content

The assistant runs the reference images at the end of every piece of work that changes code or content, not only steps that touch rendering, and the rule is written in `CLAUDE.md`. Differences are shown on a local page under `reports/`: the reference, the new image and the difference side by side, with the count of pixels changed. Each reference remembers the card and driver that drew it, and the page says so at its top when the comparing machine differs. The owner validates new images view by view in the conversation; only those views are replaced.
Reason: decided by the owner on 2026-12-19 while planning the reference images. Judging whether a change touches the picture is the kind of oversight the images exist to prevent, and the command takes seconds. Without the card and driver, a driver update would look like a regression. Validating all views at once could record an accidental breakage together with a wanted change.

## 2026-12-19 — The renderer draws into an image as well as a window

The renderer can be created without a window: it then draws into an image of the window's colour format and a depth buffer of its own, and copies the picture back to memory. Everything between the scene and the picture is the code that draws on screen. The reference images use it, loading each scene through the same code as a game (the internal server, the client's networking and its loading of content, gathered in `Stage`), and drawing at the size of a replay with the field of view of the game rather than values of their own.
Reason: decided while coding the reference images. A picture drawn in a window depends on what covers it and on the display's scaling; one drawn by other code would guard a picture nobody sees in game. The five district views drawn without a window are identical to the window captures of step 5b.

## 2026-12-19 — Automatic by default, by hand when wanted

Everything the engine decides by itself (levels of detail, when they change, cross-fades, leaving out small objects, and whatever later steps automate) has an automatic default and a setting that lets the artist take it over: on the model, and on a placed object when it makes sense for one copy.
Reason: decided by the owner on 2026-12-19 while planning step 7 (`docs/plans/step-7-automatic-levels-of-detail.md`). Automatic defaults spare the artist work and cannot be forgotten; a rule that cannot be overridden fails on the one object it does not fit.

## 2026-12-19 — `meshopt` stays for decimation

Levels of detail are generated by `meshopt` 0.7.0, already approved, which embeds meshoptimizer 1.3. The pure Rust port reconsidered at step 7 is not adopted.
Reason: accepted by the owner while planning step 7. The embedded version keeps borders, preserves seams unless allowed otherwise, weighs attributes and reports its error, which is all step 7 needs; the port would add a dependency for nothing.

## 2026-12-19 — Levels of detail cross-fade from step 7, grain included

Every object cross-fades between two levels with a dithered pattern for 0.25 s from step 7. Until the temporal anti-aliasing of step 9 the pattern shows as a grain during the fade.
Reason: decided by the owner over changing level at once until step 9: the fade is judged now, and the grain is temporary.

## 2026-12-19 — What can hide a character is found by size

An object at least 50 cm in its largest dimension is never left out for being small and distant; smaller ones are left out below an angle of about 0.12 degree. Both values are the server's and are sent to its clients. A model or a placed object can say `Never` or `Allowed` instead.
Reason: decided by the owner while planning step 7. A rule by size cannot be forgotten by an artist, where a flag to set by hand would let a piece of cover vanish for everybody without warning; an angle rather than pixels keeps the rule the same at every resolution.

## 2026-12-19 — The level of detail is chosen in the task shader, without a compute pass

Each run of clusters of an object works out the object's level from the same values and draws only if it belongs to that level; the level an object showed is kept in two words, one read by a frame and the other written for the next.
Reason: decided while coding the first branch of step 7. The plan suggested a compute pass before drawing; the task shader already reads every value needed and its passes already exist, so nothing new runs between them. The price is that the runs of every level are started: about 0.03 ms on the light district. Worth reconsidering if a denser scene shows it.

## 2026-12-19 — The error of a level is measured as well as reported

A level's error is the larger of meshoptimizer's figure and the farthest distance measured between the level and the full model.
Reason: on the owner's ice axe meshoptimizer's figure was up to 1.8 times smaller than the distance, its error being a mix of position and attributes; a level could then show more than the 1-pixel threshold.

## 2026-12-19 — `detail` multiplies the error

A model at `detail` 2 keeps each level twice as far, as the plan's example says; its wording "the threshold times `detail`" would have done the opposite and is not followed.
Reason: found while coding the first branch of step 7.

## 2026-12-19 — Import makes the levels of detail, and its benchmark starts over

Importing a model of 100,000 triangles takes about twice as long since step 7 (0.24 s instead of 0.12 s on GitHub's machine), because import now makes its levels of detail. The import benchmark was renamed to say so, so that the comparison starts over from this cost; the levels alone are watched by `coriolis_geometry`'s `levels` benchmark, now compared by CI too.
Reason: accepted by the owner on 2026-12-19 rather than speeding up the generation first. It only costs at import, never in game: the owner's ice axe (229,012 triangles) takes about 2 s more to show after an export. Most of that time goes to measuring the real error of each level; speeding it up stays possible if it gets in the way.

## 2026-12-19 — The fade is chosen in the task shader too, and timed by the renderer

The state of a fade (the level shown, the level left, when the fade started) is kept per object in two words read by a frame and two written for the next, and updated by the task shader that chooses the level; both levels are drawn during the fade with complementary 4 by 4 patterns. The renderer times fades with its own clock.
Reason: decided while coding the second branch of step 7, following the choice of the level in the task shader. No pass is added; the only new cost is a `discard` in the pixel shader, not measurable on the district (0.33 ms on average for the supplied flight, 0.35 ms before).

## 2026-12-19 — A small object leaves at once, judged from the nearest point of its ball

An object left out for being small is neither faded nor given a margin: it is drawn or not according to the angle its largest dimension makes from the nearest point of its ball. The size is the box that holds the whole model, scaled by its placement axis by axis; it is stored in the drawing file of the cache.
Reason: decided while coding the second branch of step 7. At about 0.12 degree the object is a pixel or two; a fade or a margin would cost more than the pop they hide. The box of the whole model is what the artist means by the size of the object.

## 2026-12-19 — The server reads `disappears`

The server reads the settings file of each placed model for `disappears`, and the setting is part of the fingerprint of the scenery the client compares with the server's.
Reason: decided while coding the second branch of step 7: what may be left out of the picture must be the same for every player, so a client whose content says otherwise than its server's shows "content differs".

## 2026-12-19 — Reference images are drawn without fades

The reference views are drawn with a fade time of 0, whatever `data/client.ron` says.
Reason: chosen while coding the second branch of step 7. Warm-up frames drawn without waiting for the display may last less than a fade; drawn without one, three runs in a row gave the same files byte for byte.

## 2026-12-20 — The material file is the material

A material's file under `content/materials/` names its textures, their UV set, its tiling and its mode, besides its surface type and thickness; every model that wears the material gets the same thing, as with a Material Instance in Unreal. When the file names no texture, or there is no file, what the glTF carries for that material is used.
Reason: decided by the owner while planning step 8. A material exists in one place and is shared, and the file is what the editor will write. Taking textures from each glTF would let two models disagree on one material.

## 2026-12-20 — Deferred rendering for what is opaque

Opaque, cutout, foliage and layered surfaces write what each pixel is made of into images apart, then light is computed once per pixel. Glass and transparent surfaces are drawn afterwards, forward.
Reason: decided by the owner while planning step 8. Many flashlights cost per pixel rather than per object and light, the view modes read the images, and the temporal anti-aliasing and contact shadows of step 9 need them. Staying forward would have made step 9 rebuild part of it.

## 2026-12-20 — Textures compressed by `intel_tex_2`, the format chosen by role

Textures are compressed at import by `intel_tex_2` 0.5: base colour BC7 sRGB, normal BC5, ORM BC7 linear, emissive BC7 sRGB, masks and heights BC4; a material file can take the format over. Its fast profile is shown at once, its high-quality one replaces it in the background. It stays out of what the server compiles.
Reason: approved by the owner while planning step 8. No mature pure Rust encoder exists; `rusty_dds` is pre-1.0 and unmeasured. Accepted cost: `intel_tex_2` ships its kernels precompiled.

## 2026-12-20 — A provisional sky until step 9

A fixed gradient serves as the reflection and the ambient light of every material, so that metals and glass can be judged. Step 9 removes it and replaces it with the computed atmosphere; only the source changes.
Reason: decided by the owner while planning step 8, on condition that it is removed and replaced by the real sky. Without it a metal is almost black and glass invisible.

## 2026-12-20 — Emissive intensity in nits

An emissive surface's intensity is a luminance in cd/m². It glows but lights nothing around it.
Reason: decided by the owner while planning step 8. With physical units a sign keeps the right brightness by day and by night once step 9 brings exposure, without touching materials.

## 2026-12-20 — Vertex-painted layers are existing materials

A layered material names three materials; black in the vertex colour shows the first, red the second, green the third, blue is reserved for puddles. Transitions follow each layer's height. The surface type is the layered material's own.
Reason: decided by the owner while planning step 8. Layers stay reusable alone, as Unreal's Material Layers, and penetration does not depend on paint.

## 2026-12-20 — Khronos test models calibrate the material, temporarily

Seven small test models of the Khronos Group's glTF-Sample-Assets (normal maps and tangents, mirrored tangents, metal and roughness spheres, texture coordinates, two UV sets, emissive strength, alpha modes) sit in `content/samples/calibration/` with their credits, and a gallery on the test ground places them. Each is CC0 or CC-BY 4.0; nothing non-commercial (the Damaged Helmet holds some) and nothing bought. The Flight Helmet, CC0 but about 50 MB, stays in a `local` folder. Their materials are renamed `M_<model>_<name>`, since material names are shared by all models.
Reason: decided by the owner on 2026-12-20 at the start of step 8's first branch: models whose correct look is known check the renderer before the owner's own assets do. The rule that sample assets are the owner's own work is the game's, not the engine's test models. They are temporary and can go once rendering no longer changes.

## 2026-12-20 — Step 8 is checked on the calibration models, not on the owner's own

The owner does not import models of their own textured in Substance Painter for step 8: each branch is checked on the Khronos calibration models of the material gallery, and on test material generated by code where those models do not reach (a material file that names its own textures, vertex-painted layers, foliage, glass).
Reason: decided by the owner on 2026-12-20, after seeing the gallery: models whose correct look is published check the renderer better than a new asset whose intended look only its author knows. Accepted cost: the export path from Substance Painter documented in `docs/domains/editor.md` is not tried end to end on a real export.

## 2026-12-20 — Richer vertices make import slower, and its benchmark starts over

Importing a model of 100,000 triangles takes about 28 % longer since step 8 (0.41 s instead of 0.32 s on the owner's PC, about 0.50 s instead of 0.32 s on GitHub's machine), because every vertex now carries its tangent, a second UV set and a colour: the drawing file of that model grows from 11 to 23 MB, and reading, building and writing it take longer. The levels of detail weigh the second UV set and the colour only when a mesh has them, which won back 5 %. The import benchmark was renamed to say so, so that the comparison starts over from this cost; its new name differs from the old one in its first 64 characters, the part `criterion` keeps to name the folder of its measures.
Reason: accepted by the owner on 2026-12-20. It only costs at import, never in game: the owner's ice axe takes about 0.2 s more to show after an export. Storing the second UV set and the colour only when a mesh has them would win back about 4 % more, not worth the complexity for now.

## 2026-12-20 — A glTF emissive of 1 is 1000 nits, and the screen shows 1000 nits as white, both provisional

A glTF file has no unit for emission: an emissive colour of 1, times its strength, is taken as 1000 cd/m². Until step 9's exposure, the picture is a plain clamp in which 1000 cd/m² is full white and the sun and the sky are in the same arbitrary scale as before.
Reason: decided while building step 8's first branch, to be set with the owner once exposure gives nits a meaning on screen. Both are named constants (`GLTF_EMISSIVE_NITS` in `coriolis_import`, `PROVISIONAL_SCREEN_NITS` in `coriolis_render`).

## 2026-12-20 — The view as in game is named `lit`, the normals `world_normal`

The view modes take Unreal's names: `lit` for the picture as in game (it was `normal`), `world_normal` for the normals of the surfaces. Flight files and reference views that named `normal` now name `lit`.
Reason: decided while building step 8's first branch: with a view of normals, a view named `normal` would have been read as that one.

## 2026-12-20 — BC7 shown in Intel's `very_fast` profile, kept in its `basic` one

A texture compressed in BC7 is first made with `intel_tex_2`'s `very_fast` profile, then with its `basic` profile, which replaces it. On the owner's PC, all sixteen threads at work, a texture of 4096 by 4096 with its smaller levels takes 0.73 s then 2.6 s (the benchmark of `coriolis_import`), one of 2048 by 2048 about a quarter of that. BC5 and uncompressed textures have one quality and are made once.
Reason: decided by the owner on 2026-12-20 at the start of step 8's second branch, on measures of the Flight Helmet's textures. `ultra_fast` is immediate but loses about 6 dB on an ORM map, which shows on roughness; `slow` takes three and a half times as long as `basic` for 0.1 to 0.6 dB, which no eye sees.

## 2026-12-20 — A material file takes over compression with `Uncompressed` only

A texture of a material file may say `compression: Uncompressed`, Unreal's UserInterface2D: it is kept as exported, at four times the memory. Nothing else takes the format over: BC5 on a base colour would lose its blue, and nothing needs it. The BC4 of masks and heights comes with the third branch, which uses it.
Reason: decided by the owner on 2026-12-20, narrowing the plan of step 8, which allowed any format per texture.

## 2026-12-20 — Textures made by code are compressed too, at high quality at launch

The prototype grid and the materials of the district are compressed in BC7 and BC5 at high quality when the client starts, as an imported texture finally is. It adds a fraction of a second to the launch.
Reason: decided by the owner on 2026-12-20, so that the flights of the district measure the memory and the cost of compressed textures, and so that every texture follows one rule. The missing-texture pattern stays uncompressed: the renderer compresses nothing.

## 2026-12-20 — `bcdec_rs` is approved, for tests only

`bcdec_rs` 0.2 (MIT, pure Rust) decodes BC5 and BC7 in the tests of `coriolis_import`, to compare a compressed texture with its source. It is a development dependency: nothing that ships compiles it.
Reason: approved by the owner on 2026-12-20. A decoder written for the tests could share the mistakes of what it checks.

## 2026-12-20 — Reference images and the import program compress at high quality at once

A client that draws the reference images, and the import program, compress every texture at high quality before using it, with no fast version first. A client that is played shows the fast version and refines in the background.
Reason: decided while building step 8's second branch. Two drawings of a view must be identical, which a refinement under way would break; the import program prepares a cache, and a cache is better prepared once, as it ends.

## 2026-12-20 — Textures are refined one at a time, by the thread that reads the content

The thread of the client that reads the content compresses one texture at high quality between two looks at the content, so that an export made meanwhile is noticed within the time of one texture (about 2.6 s for a texture of 4096 by 4096 with its levels). The renderer swaps the texture in place, waiting for the card once, as removing a texture does. A texture whose picture changed before its turn is not refined from the new picture: the next reading of the content brings it as a new texture.
Reason: decided while building step 8's second branch. A thread of its own would answer an export faster, at the cost of a second path that reads and writes the cache at the same time as the first.

## 2026-12-20 — The shaders work out the third component of every normal map

The renderer reads only the red and green of a normal map and works out the third from them, a normal being unit length. BC5 keeps two channels; an uncompressed normal map is read the same way.
Reason: decided while building step 8's second branch, so that a normal map is read one way whatever its compression.



## 2026-12-20 — Layers mix by a height lerp, sharpness as a contrast from 1 to 16

A layer laid with a paint `p` (the red or green of the vertex) over what stands at height `b` reaches `clamp((h - b + 1) / 2 + 2p - 1)` where its own height is `h`, then that is sharpened around its middle by a contrast of `1 + 15 × sharpness`. A layer without height map takes the paint as it is, and a material without one stands at mid-grey. The second layer goes over the first, the third over what the first two make. The same rule is written in Rust (`shading.rs`, where it is tested) and in the shader.
Reason: decided while building step 8's third branch. It is Unreal's `HeightLerp` with its contrast: half a paint shows the layer where it stands higher than what it covers, which puts dirt in the joints of a brick first; no paint never shows a layer and full paint always does, whatever the heights.

## 2026-12-20 — A layered material takes four places in the table of materials

A layered material is a head (a flag, its contrast) followed by its three layers, one after the other in the table the shaders read; a layered instance names the head. The same layers with the same sharpness share their four places; a layer that is also worn alone keeps its place apart.
Reason: decided while building step 8's third branch. The shader finds the layers next to the head without a second table, and an instance keeps one material index. Sharing a layer with its own place would need the layers apart from the head, for a few records saved.

## 2026-12-20 — The textures of the sample layers are generated once and committed as PNG

The brick, plaster and dirt of the gallery's layered wall are made by `coriolis_samples`, written once as 512-pixel PNG files under `content/samples/layers/` (2.7 MB) by an example of `coriolis_import`, and read by the engine like textures exported from Substance Painter. A test fails when they no longer match what the code generates. The district's materials stay generated at launch.
Reason: asked by the owner on 2026-12-20, so that the engine generates no texture for imported content and the layered material goes through the same path as the owner's own exports.

## 2026-12-20 — The drawing file goes up a version whenever import makes something else

Any change to what import writes or to how it makes it (levels of detail included) raises the version of the drawing file, so that every cache is rebuilt.
Reason: found while building step 8's third branch. The first branch changed how levels of detail weigh vertex values without raising the version; the owner's cache kept the old levels, and four reference views of the test ground were drawn from them. Raising the version for the layers rebuilt the cache and moved those views, by the same pixels `main` draws from an empty cache.

## 2026-12-20 — Glass is a mode of the engine's material; the material file is its instance

`mode: Glass` is the master material, as a translucent material in Unreal, and a material file that sets it is its Material Instance: the alpha of the base colour map is the dirt that covers the glass, lit as an opaque surface, the ORM map gives its roughness, and the file adds only the tint and the opacity of the clean glass (`glass: (tint, opacity)`). A glTF material exported with `BLEND` becomes glass that its alpha covers, untinted; one exported with `KHR_materials_transmission` becomes glass tinted by its base colour; `KHR_materials_diffuse_transmission` makes foliage, its colour becoming the subsurface colour.
Reason: decided by the owner on 2026-12-20 while preparing step 8's fourth branch: a technical artist builds that logic once in the shader, and an artist only paints the dirt and sets two values.

## 2026-12-20 — Glass is drawn one object at a time, from the farthest to the nearest

What is seen through is drawn after the lighting, in one draw call per transparent object, sorted each frame by the distance from the eye to the centre of its bounds, farthest first, ties keeping their order. The surfaces of one object are drawn in the order the graphics card takes them: two panes of one object, one behind the other, are not sorted between them.
Reason: decided while building step 8's fourth branch. Mesh shaders keep no order between the clusters of one draw call, so sorting has to come from the calls themselves; the district's 20 buildings of windows cost 20 calls and a few hundredths of a millisecond a frame. Sorting the panes of one object would need its triangles sorted on the card each frame, for a case an artist avoids by splitting the object.

## 2026-12-20 — Glass adds its light and filters what is behind it, colour by colour

Each pixel of glass writes two colours: the light it gives (the reflection of the sky and the sun, its lit dirt) is added, and what lies behind is multiplied by a filter per colour (the tint, less what the dirt covers, less what Fresnel reflects, less the opacity). The graphics card does both in one blend, with dual-source blending, which desktop cards offer and the renderer now requires.
Reason: decided while building step 8's fourth branch. A single alpha would tint the light reflected and the light let through the same way: green glass would turn its reflection of the sky green, and dirt would darken instead of lighting up.

## 2026-12-20 — Glass tests depth before its shader runs

The shader of glass declares that depth is tested before it runs. Glass writes no depth, so this changes nothing on screen, but a pane hidden behind a wall no longer runs its shader; the `overdraw` view counts only the layers of glass in front of what is opaque.
Reason: found while building step 8's fourth branch. A shader that writes to memory (the count of the `overdraw` view, the material aimed at) otherwise has its depth tested after it runs: the district's panes, mostly behind walls, took the mean frame from 0.78 to 1.23 ms and its worst frames beyond 6 ms.

## 2026-12-20 — The district's panes are only drawn

Every window of a facade of the district holds a pane, one quad in the middle of the wall's thickness, and the panes of a building are one mesh. Nothing collides with them: characters walk and rounds fly through them as through an open window.
Reason: decided while preparing step 8's fourth branch: the panes are there for the flights to measure what glass costs. Breakable glass comes with destruction (see `world.md`).


## 2026-12-20 — Step 9 in four branches

Step 9 is built in four branches, each checked by the owner in game: sky, clock and picture (atmosphere, sun, moon and stars, exposure, tone mapping, bloom); shadows of the sun and the moon with sky occlusion; lights fixed and mobile with shadows; temporal anti-aliasing.
Reason: decided by the owner while planning step 9. Bloom goes with exposure, where emissive is finally judged; the anti-aliasing comes last because it moves every reference image at once.

## 2026-12-20 — The engine offers mechanisms, the game sets the rules

The engine offers a world clock, lights fixed or mobile and a priority mark for shadows. How the hour of a raid is chosen (Tarkov ties it to the real clock), what a flashlight is and when a lamp is lit belong to the game's repository; the sample scenes set them with test values.
Reason: the owner's correction of 2026-12-20 while planning step 9: the engine is being founded, and nothing in it knows about a character holding a light.

## 2026-12-20 — The server keeps the world clock

The server holds the date, the hour, a speed and whether the clock is frozen, sends them to every client on connection and on change, and the game sets them through code. For the sample scenes, test values in `data/server.ron`. A development key scrolls the hour, accepted only when development requests are.
Reason: decided by the owner while planning step 9. Every player sees the same sky, and a client never sets the hour.

## 2026-12-20 — The sun and the moon follow astronomy

A map declares its latitude and its north; the clock gives the date and the hour; the engine works out the true positions of the sun and the moon and the moon's phase. The moon is a real lunar texture, the stars a real catalogue of about 9,000, their licences checked before they are committed.
Reason: decided by the owner on the preparation's recommendation. It costs almost nothing, an artist sets three readable values instead of angles, and a full-moon night and a moonless night become two moods of play with nothing more to do.

## 2026-12-20 — Exposure in two stages, imposed by the server

A base exposure follows the light of the sky and makes up only part of the night, by one setting, the darkness of night; around it the eye adapts by about ±2 stops. Unreal's filmic tone mapping and Standard bloom without threshold. These values are a set of tuning values the server sends to every client.
Reason: decided by the owner while planning step 9. A single range as Unreal's Min and Max EV100 either lets a room brighten as by day and night turn grey, or makes night pitch black; two stages keep both rules of the questionnaire, that night stays night and a dark interior stays dark.
Amended on 2026-12-21: the eye adapts far towards light and little towards darkness, and measures the lit part of the picture at night (below, "The eye adapts far to light and little to darkness").

## 2026-12-20 — A far shadow cascade over the sight lines

Four fine cascades up to about 150 m and one coarse cascade over the map's sight lines, about 1 km, drawn less often. Quality settings change resolution only.
Reason: decided by the owner while planning step 9. Shadows are game information: with shadows stopping at 200 m, as Unreal by default, a player hidden in the shadow of a building at 400 m would stand in full light in a scope.

## 2026-12-20 — Sky occlusion by ray tracing until indirect light

Each pixel casts a few rays to know how much of the sky it sees, so that interiors are not lit by the sky through their walls until the probes of indirect light exist.
Reason: decided by the owner while planning step 9, over tolerating the leak until the probes: it would contradict the rule that a dark interior stays dark and spoil the check from morning to night. The scene built for ray tracing is the one the probes will need.

## 2026-12-20 — Lights are immobile or mobile, never baked

Point and spot lights in physical units, declared on a map, in a model's settings and overridden by a placed object. An immobile light does not move; the scenery's shadow from it is kept in memory during play. A mobile light is moved by the game. Nothing is precalculated; the word "static" is not used, to avoid Unreal's meaning.
Reason: decided by the owner while planning step 9. A street lamp is set once and all its copies follow, and the fully dynamic lighting of 2026-12-17 holds.

## 2026-12-20 — Two reserves of shadows

Lights marked as priority always keep their shadow, up to 16 visible at once; of the other lights the 8 nearest cast one. Starting values, in a file. Quality changes only resolution.
Reason: decided by the owner while planning step 9. Flashlights' shadows are game information and must never be lost to a lamp; the game marks them.

## 2026-12-20 — Temporal anti-aliasing only

Our temporal anti-aliasing is the only one of step 9, with a development key to turn it off. No FXAA, SMAA or MSAA as a player option; DLSS, FSR and XeSS come later on top.
Reason: confirmed by the owner while planning step 9. MSAA does not suit deferred rendering, and the dithered fade, fine vegetation and sky occlusion rely on accumulation.

## 2026-12-20 — Sponza is checked from a local folder only

The imported environment of step 9's check is Khronos' glTF of Crytek's Sponza. Its licence, the "Cryengine Limited License Agreement", is not free: it is downloaded by the owner into `content/local/`, never committed, and has no reference view.
Reason: chosen by the owner while planning step 9, as a scene whose correct lighting is known. The repository is public: committing it would redistribute it, whatever use is made of it.

## 2026-12-20 — The stars come from HYG, under CC BY-SA 4.0

The 8,880 stars of the sky are those of the HYG database (v4.4, astronexus, https://codeberg.org/astronexus/hyg) to magnitude 6.5, converted to `content/samples/sky/stars.ron`. That file is a derived work under CC BY-SA 4.0: it is credited in `content/samples/sky/CREDITS.md`, and the share-alike binds the file only, not the engine's code.
Reason: chosen by the owner on the assistant's recommendation. The Yale Bright Star Catalogue's terms are unclear (HEASARC says Yale may still hold its copyright and provides it for scientific research only); Hipparcos is CC BY-NC 3.0 IGO, non-commercial; HYG's licence is clear and allows commercial use.

## 2026-12-20 — The moon is NASA's lunar map

The moon's disc carries the colour map of NASA's CGI Moon Kit (Scientific Visualization Studio, LRO), reduced to 2048 by 1024, credited in `content/samples/sky/CREDITS.md`. Its absolute brightness comes from the light and the phase; the map only gives the variation.
Reason: NASA's imagery is generally not subject to copyright in the United States and may be used commercially when NASA is credited and no endorsement is implied.

## 2026-12-20 — The hour is local apparent solar time

The clock's hour is the local apparent solar time of the map: at 12 the sun is at its highest, whatever the date. To place the moon and the stars, the map is taken on the Greenwich meridian: universal time is the hour minus the equation of time. Time zones are the game's affair.
Reason: an artist reads noon as the sun's highest; a map needs no longitude.

## 2026-12-20 — The night sky has its own glow

A faint, slightly blue glow of the sky (3.0e-4 nits above the air, the airglow and the stars too faint to see one by one of a dark site, after Leinert et al. 1998) lights a moonless night with about 0.0007 lux, and `night_darkness` starts at 0.3.
Reason: the owner saw the night pitch black, the screen of an OLED display off: without that glow a moonless night was exactly zero, and with 0.7 even a full-moon night was black.

## 2026-12-20 — The sun and the moon reflect as discs, and turning surfaces shade rougher

The sun and the moon widen the highlight they make as a source of their size, as Unreal's Source Angle of a Directional Light, and a pixel whose normal turns faster than the pixel can show shades rougher, as Unreal's Normal Curvature to Roughness (Tokuyoshi and Kaplanyan 2019).
Reason: the owner saw the sun's highlight flicker on the smooth spheres of the gallery as the camera moved: smaller than a pixel, it fell on a pixel's centre or not, and the bloom spread the difference. The temporal anti-aliasing of the fourth branch will smooth what remains.

## 2026-12-20 — A glTF emissive of 1 is 100 nits

A glTF emissive of 1 stands for 100 cd/m², the reference white of an ordinary screen; a material file that gives `nits` keeps its own value.
Reason: set with the owner on the gallery once exposure gave nits a meaning. 1000 nits blinded the night; in physical units no fixed value reads both by day and by night, as a real screen is dull in the sun and bright at night. 100 is what Khronos means by 1, the white of the display.

## 2026-12-20 — The bloom has no ceiling, for now

The bloom stays as Unreal's Standard bloom without threshold and without a ceiling on what feeds it. At night an emissive of a hundred nits veils the whole picture, as a lit screen dazzles on a moonless night.
Reason: the owner judged it the normal physical behaviour and kept it for now. A ceiling on what feeds the bloom, and a setting by which a material's emissive follows the eye as Unreal's EyeAdaptationInverse, are open questions in `rendering.md`, to decide before flashlights exist.
Replaced on 2026-12-21 by "The bloom is held below a ceiling" (below).

## 2026-12-20 — The planet's ground stays under the horizon

The atmosphere draws the planet's ground under the horizon, with an albedo of 0.4, and it lights the faces turned down, as Unreal's Sky Atmosphere does.
Reason: the owner left the choice to the assistant's recommendation: without indirect light, a black lower hemisphere (Unreal's Sky Light by default) would leave the underside of everything ink black by day, and a real map's terrain hides the ground at the horizon. Reconsidered once indirect light exists.

## 2026-12-20 — Glass casts no shadow and hides no sky

A transparent surface casts no shadow of the sun or the moon and is left out of the scene the rays of sky occlusion meet: the sun draws its patch in a room through its panes, and the room sees the sky through them. Cut-out surfaces, foliage among them, still cast shadows by their alpha test.
Reason: decided by the owner while starting the second branch of step 9. The district has a pane in every window; panes that blocked the light would leave every room dark by day, which is not what clean glass does. As Unreal's translucent materials, which cast no shadow by default.

## 2026-12-21 — Shadow edges are filtered by a turning disc

The edge of a shadow is read through a disc of 16 comparisons, turned by an angle of its own at each pixel, of a radius set in the server's lighting values (`filter_radius`, 2 texels to start), in place of a fixed square of 3 × 3. The angle of a pixel stays the same from frame to frame until the temporal anti-aliasing, which will turn it and smooth the grain away. The disc turns from frame to frame since 2026-12-21 (below).
Reason: the owner saw steps on the edges of shadows in game. The temporal anti-aliasing alone would not remove steps several pixels wide that do not move; a filter that turns them into a fine grain does, and the anti-aliasing then erases the grain, as Unreal's shadows rely on it.

## 2026-12-20 — Sky occlusion is smoothed at once

The few rays per pixel of sky occlusion are smoothed by a blur that depth and normals stop, so a wall is not mixed with the floor, built in the second branch of step 9 rather than left to the temporal anti-aliasing of the fourth. The rays of a pixel stay the same from frame to frame so that the result does not crawl, and the blur stays under the temporal anti-aliasing later, as Unreal's denoisers do. Replaced on 2026-12-21: the rays of a pixel change from frame to frame under the temporal anti-aliasing (below).
Reason: chosen by the owner on the assistant's recommendation, so that the rooms are judged in the second branch without grain, at a cost of a fraction of a millisecond.

## 2026-12-21 — The server switches the lights

A light may name a switch; the server keeps every switch the game sets, on or off with an intensity, and tells every client, as it tells the clock. A client never switches a light. The game decides in a required method of its rules, `Rules::switch_lights`, which the game's repository must add.
Reason: decided by the owner while planning the third branch of step 9. Whether a lamp is lit is information every player must share: a lamp lit for one player and out for another would show one of them what the other cannot see.

## 2026-12-21 — A spot spreads its lumens over its cone, as Unreal's

A spot light's intensity is its lumens over the solid angle of its outer cone, lm / (2π (1 − cos θ)) candela; a point light's over the whole sphere, lm / 4π.
Reason: found against Unreal's documentation while planning the third branch, after the owner had approved a plan that spread a spot's lumens over the sphere as a point light's. Unreal's spot lights work so, and a light set in Unreal then gives the same light here; a narrower spot of the same lumens is brighter along its axis, as a real one.

## 2026-12-21 — A light may make a material of its model glow with it

A light declared in a model's settings may name one of the model's materials (`glow`); the emissive of that material follows the light's switch, at the same share, dark when it is out. The share is a multiplier of each drawn instance, so the acceleration structure of the scene is not built again when a lamp is switched.
Reason: decided by the owner while planning the third branch. A lantern whose bulb stays lit when its light is out reads as a mistake; in Unreal it takes a Blueprint to tie them, here the settings file does.

## 2026-12-21 — The night look of lights is corrected in a conversation of its own

Seen in the third branch's views: under the exposure of a night, what a light falls on burns white and the emissive of lamps veils the picture through the bloom. The owner first left it to the end of step 9, then, after seeing it again in game and the assistant's measurements, asked for the fix in a conversation of its own, prepared by `docs/plans/step-9-night-exposure.md`.
Reason: the owner's choice on 2026-12-21. The cause is mostly the exposure, not the lights: the lights of the third branch cannot be judged at night until it is fixed. A conversation of its own keeps the work out of a conversation about to be compacted.

## 2026-12-21 — The eye adapts far to light and little to darkness

Around the base of the exposure, the eye adapts up to 12 stops towards light, which darkens the picture, and up to 2 stops towards darkness, which brightens it (`light_adaptation_stops` and `dark_adaptation_stops` of `data/lighting.ron`, as Unreal's Max and Min EV100 set from the base). Above dusk it measures the picture as Unreal's histogram by default, leaving out the darkest 10 % and the brightest 10 %; as night falls, between `dusk_ev100` and `night_ev100` (0, about the end of twilight), its measure moves gradually to the lit part of the picture, leaving out the darkest 70 % and the brightest 2 %. These values remain the server's.
Reason: decided by the owner on 2026-12-21 while planning the fix of the night look. A street lamp's pool of light wants 10 to 13 stops more than the base of a moonless night: with ±2 stops it burnt white. Far towards light, a lit place reads among dark ones; little towards darkness, a place without light stays dark and night stays night. At night half of a street is black façades and sky, which pulled the measure down even with a wide range; measured on its lit part only at night, dusk and day keep the measure the owner validated. A player in a dark alley sees a lit street well and the alley darker still; one under a lamp sees little in the shadows around.

## 2026-12-21 — The bloom is held below a ceiling

What feeds the bloom is held to a ceiling, `ceiling_stops` of `data/lighting.ron` (4 stops above the white of the exposed picture, sixteen times it, to tune): below it light spreads in proportion to its brightness as Unreal's Standard bloom, above it no more, its colour kept. The ceiling follows the eye, so it applies to what looks dazzling at any hour.
Reason: decided by the owner on 2026-12-21. Once the exposure is right the halos of the lamps are acceptable, but a very strong emissive still veiled a dark picture (the material gallery's emissive model in the `searchlight` view). Unreal's Standard bloom has no ceiling; this one is a safety beyond it, so that no emissive, nor a lamp shone at the eye, veils the whole screen whatever an artist sets: unbounded glare is also a matter of fairness between players.

## 2026-12-21 — Reference images are drawn with the eye settled

Every reference view is drawn with the eye settled at once where it comes to rest on the view, within its range and without its speeds, instead of frozen at the base; the first frame of a game settles the same way.
Reason: decided by the owner on 2026-12-21. Frozen at the base, every night view showed worse than what a player sees once used to the place; settling at once keeps two drawings of a view identical, since it depends only on the picture; the eye rests on steps of a 64th of a stop, so that a few pixels drawn otherwise do not move it. One rule for every view, rather than a line between night and day views that dusk would fall on.

## 2026-12-21 — What is grainy changes from frame to frame under the temporal anti-aliasing

The dither of the fade between levels of detail, the disc of the shadow filter, the rays of sky occlusion and the start of the march of contact shadows change with the frame of a cycle of 16, so that the temporal anti-aliasing averages them; the blur of sky occlusion stays over its rays. The frame's rank is its number with its four bits reversed, so that any run of frames in a row spreads its ranks evenly. The dither XORs each pixel's place in the Bayer pattern with that rank, which keeps every frame an ordered dither and an arriving and a leaving level exactly complementary; the disc and the start of the march add the rank over 16 to the interleaved gradient noise of the pixel, so that over the cycle a pixel's angles are a sixteenth of a turn apart; the pattern of rays of a tile of sky occlusion is shifted each frame by Roberts's R2 sequence. With the anti-aliasing off (F7) they stand still, as before.
Reason: decided by the owner on 2026-12-21 at the start of the fourth branch of step 9, replacing the decision of 2026-12-20 that the rays of a pixel stay the same from frame to frame. The anti-aliasing can smooth only a grain that changes; one that stands still it keeps. A slight crawl in dark corners while the camera moves fast is the price.

## 2026-12-21 — The values of the temporal anti-aliasing are the server's

The share of each new frame in the picture, the sharpening and how far the history may stray from the colours around a pixel are a block `temporal_aa` of `data/lighting.ron`, imposed by the server as exposure and bloom (protocol version 13). F7 turns the anti-aliasing off to compare; it is a development key, not a player's option.
Reason: decided by the owner on 2026-12-21. They decide how clearly a distant player shows when moving, a trail behind or a sharper pixel: nobody sees better than the others.

## 2026-12-21 — The temporal anti-aliasing works at the resolution of the screen

The picture is drawn at the resolution of the screen and smoothed there: no internal resolution below it, as Unreal's Screen Percentage.
Reason: decided by the owner on 2026-12-21. The renderer is far from its budget (about 2 ms a frame on the owner's card, about 4 estimated on the target card); reconstruction from a lower resolution comes with DLSS, FSR and XeSS.

## 2026-12-21 — A wire fence and an overhead line judge fine detail

The test ground gains a wire fence of 3 mm wires as geometry and three cables between two poles, and a reference view `fence` along them (twenty-one views).
Reason: decided by the owner on 2026-12-21. Nothing in the sample scenes was thinner than a pixel at a distance, the worst case of aliasing and a common sight in an extraction shooter.

## 2026-12-21 — The reference views hold the other characters still

While a reference view is drawn, the other characters stay where its first frame placed them, on a grid of a tenth of a millimetre, and the anti-aliasing starts each view from an empty history at the first frame of its cycle.
Reason: found while building the fourth branch: a target held still by the server settles by a few tenths of a micrometre from step to step, which the history kept as motion, and two drawings of the test ground's views differed by a few pixels. Held so, three drawings of the twenty-one views are identical to the pixel.

## 2026-12-21 — A still pixel keeps its history as far as it varies by nature

Under the temporal anti-aliasing, a pixel that does not move keeps, beside its history, how much it varies from frame to frame. Its history is held to the colours around it, as Unreal's, or, when that is wider, to `still_history_spread` (3) deviations of that variation; a pixel that moves keeps the first rule alone. Two values of `data/lighting.ron`, the server's.
Reason: found while building the fourth branch of step 9. Held to the colours around alone, a wire thinner than a pixel, absent from the neighbourhood in some frames, was thrown out of the history in those frames, and the cables of the `fence` view stayed broken into dashes under a still camera, as the grain of sky occlusion stayed on walls; without that hold, a shadow moving over still ground would trail behind it, and the shadow of a player is game information. A pixel that flickers by nature now keeps its history and settles; a still pixel whose light changes at once is held as before, without trail (a pillar's shadow swinging across a floor is within 12 levels of a fresh picture after 4 frames). Amended on 2026-12-21: the hold is 0, the owner having seen trails with it in game (below, "The history of a still pixel is held to the colours around it again").

## 2026-12-21 — The temporal anti-aliasing is merged before its flicker on shadows is fixed

The fourth branch of step 9 is merged with two defects the owner saw in game: under a still camera the anti-aliasing makes the acne of shadows of a low sun flicker, and the grain of sky occlusion in rooms is worse in motion than before it. They are fixed with the defects of the shadows already listed (acne and teeth on their edges), before the owner judges step 9 and validates its reference views.
Reason: the owner's choice on 2026-12-21. The flicker comes from the acne, which the anti-aliasing turns from a still pattern into a moving one; removing the acne removes most of it, and the shadows are reworked next anyway.

## 2026-12-21 — Rooms stay dark until the probes of indirect light

Rooms lit only through their windows stay as dark as sky occlusion makes them (nearly black by day) until the probes of indirect light: no floor of sky occlusion, as the Min Occlusion of Unreal's Sky Light, and no bounce of light by the rays of sky occlusion.
Reason: chosen by the owner on 2026-12-21 while planning the fix of the shadows, over a floor (which would light a closed room as well, against the rule that a dark interior stays dark, and show a player hidden in the dark) and over one bounce by ray tracing (a larger piece of work, the noisiest to make clean, that the probes would take over). The fix of grain in rooms is `docs/plans/step-9-shadow-fixes.md`.

## 2026-12-21 — Shadows are compared against the plane of the surface, with a normal bias that grows as the light grazes

Each comparison of the disc that softens shadows, of the sun and the moon as of point and spot lights, is made against the plane of the surface where it reads (receiver plane depth bias), worked out from the normal, its slope held to 10 (a surface facing the light at more than about 84 degrees). The normal bias grows with the sine of the angle between the normal and the light, as Unreal's Shadow Slope Bias; the depth bias is the same whatever the angle, as Unreal's Shadow Bias. The disc turns by a hash of each pixel and of the frame instead of interleaved gradient noise, whose diagonal structure drew stripes.
Reason: planned with the owner on 2026-12-21 (`docs/plans/step-9-shadow-fixes.md`, choice A, the cascades repaired as Unreal's). The outer comparisons of the disc were compared with the depth of the point, as if the ground faced the light, and fell under ground the sun grazes: stripes of acne, which the temporal anti-aliasing made flicker. The depth bias is unchanged for a surface facing the light; the normal bias is now none there, where it was 1.5 texels, since nothing grazes. The fine cascades stay at 2048: no teeth were left in the two low-sun views, so the 4096 maps (192 MiB more) were not asked for. Amended on 2026-12-21 after the owner's judgement in game: the depth bias first grew with the slope too, up to eleven times on ground the sun grazes, and in the distance, where a texel of the cascades is wide, light passed under walls into dark rooms; the normal bias alone keeps such ground from shadowing itself (a headless test, from 6 to 89 degrees), so the depth bias no longer grows. The owner still saw steps on the edges of shadows close up under a low sun, sliding as the sun moves; the remedies are in the open questions of `rendering.md`.

## 2026-12-21 — The new frame weighs down to 4 % on a still pixel

Under the temporal anti-aliasing, the share of each new frame goes from `current_frame_weight` (0.1) down to `still_frame_weight` (0.04, as Unreal's) over 16 frames while a pixel stays still, and back at once when it moves, when its history is rejected or when its history is held to the colours around it (the light on it changed). The count of still frames is kept beside the variance of each pixel. A value of the server in `data/lighting.ron`: protocol version 14.
Reason: planned with the owner on 2026-12-21. A tenth of each frame left a tenth of whatever still flickers on a still picture; at 4 % the flicker measured on still views dropped to about a third (`low_sun_ground` 0.353 % to 0.110 % of pixels changing by more than 2 levels from frame to frame, `fence` 3.94 % to 1.12 %), and a shadow swinging across a still floor still leaves no trail (the GPU test of the pillar). Most of that drop came from the 4 % with the history of still pixels held wide (`still_history_spread` at 3); since the owner set that hold to 0 (below), the drop is smaller (`low_sun_ground` 0.290 %, `fence` 3.11 %).

## 2026-12-21 — The history of a still pixel is held to the colours around it again

`still_history_spread` is 0: under the temporal anti-aliasing every pixel's history is held to the colours around it, as Unreal's, still or not; the variance of still pixels is kept and the value can be raised again. A pixel's variance is forgotten as it moves, so that what passes over it no longer widens its history once it stands still.
Reason: chosen by the owner on 2026-12-21 after judging the branch `step-9-shadow-fixes` in game: with the hold at 3 and still pixels at 4 %, an ice axe stepped past against the sky left a long trail, gone once the hold was 0. A pixel counts as still below a tenth of a pixel of motion per frame, fully moving from half a pixel; at the hundreds of frames a second of the owner's PC what moves slowly counts as still, and its edge, changing a little each frame, widened its own history. Forgetting the variance on motion alone did not remove the trail. The price: the cables of the `fence` view break into dashes again under a still camera, and still views flicker more than with the hold (open questions of `rendering.md`). Measuring stillness per second rather than per frame would let the hold come back; not built.

## 2026-12-21 — Sky occlusion keeps a history of its own

At its half resolution, before the blur, each traced pixel gathers its rays over the frames, as the history of Unreal's Distance Field Ambient Occlusion: it finds where its surface was by the motion of the picture pixel it stands on, keeps what was gathered there where the surface is the same (by the blur's thresholds of depth and normal), and weighs the rays of the frame one over the frames gathered, up to `history_frames` (16, a value of the server); a surface just uncovered starts afresh. The history is kept only while the anti-aliasing keeps its own. The blur's radius and 4 rays per pixel are unchanged.
Reason: planned with the owner on 2026-12-21. The blotches of sky occlusion's grain are tens of pixels wide, beyond what the anti-aliasing tells from detail, and grew worse in motion; gathered before the blur, the grain of `room_by_day` while the camera moves fell from 0.886 to 0.758 (worst 1.402 to 1.289). A smaller blur (radius 3 or 4) left more grain still and in motion, and 8 rays brought almost nothing (0.753 in motion for 0.15 ms more). The darkness a surface sees follows a sudden change (a door opened) over about a quarter of a second.

## 2026-12-21 — A measure of stability beside the reference images

`--stability` draws some reference views as the reference images do and measures, with the anti-aliasing on and off, how much the picture changes from frame to frame under a still camera and how grainy it is, still and while the camera moves slowly (`data/stability.ron`, report under `reports/stability/`). It is a development tool that fails nothing: its figures compare a change before and after.
Reason: planned with the owner on 2026-12-21. The reference images accumulate still frames and cannot show flicker, and nothing measured it.

## 2026-12-21 — Two reference views under a low sun

`low_sun_ground` (the open ground of the test ground and the long shadows over it) and `low_sun_stairs` (the stairs of the sample models, lit across), on 2026-08-21 at 18:06, the sun 8 degrees high (twenty-three views).
Reason: planned with the owner on 2026-12-21. No view showed a low sun, where the owner saw acne and teeth in game.

## 2026-12-21 — Indirect light is step 10, its first branch a measured prototype

The probes of indirect light are built as step 10, whose first branch builds them for the sun, the moon and the sky, measures them and stops: the owner judges the picture and the figures and decides to go on, adjust or change technique before the second branch is written.
Reason: chosen by the owner on 2026-12-21 when the order after step 9 was reviewed, over a throwaway prototype before any plan: the stop point gives the confirmation the decision of 2026-12-18 asked for, without building the same thing twice. The reliability of the reference images comes later, but for the part that touches the rays the probes multiply (below).

## 2026-12-21 — What the probes give and what bounces

The probes give the light that bounces and a blurry reflection for shiny surfaces, as Unreal's Reflection Captures that would update by themselves; sharp reflections by ray tracing come later, with weather. The sun, the moon, the sky, every lamp, immobile or mobile, and emissive surfaces bounce; muzzle flashes, too brief for the probes, do not. An emissive surface lights what is around it, softly, through the probes, as emissive with Lumen: this replaces the rule of step 8 that emissive lights nothing around it.
Reason: chosen by the owner on 2026-12-21 while planning step 10 (`docs/plans/step-10-indirect-light.md`). Without reflections from the probes, shiny surfaces indoors would stay nearly black until a later step; without lamps and emissive surfaces bouncing, a lamp in a room lights only what it faces and night interiors stay black behind it. Sharp reflections are what puddles and wet floors need, so they are planned with them. The bounce of a mobile lamp follows it a few tenths of a second late, judged at the stop point.

## 2026-12-21 — Probes are laid out around the camera, nobody places them

Nested grids of probes follow the camera, dense near it (about one a metre) and wider farther away, as Lumen. No volume is placed on a map.
Reason: chosen by the owner on 2026-12-21 while planning step 10, as for occlusion, where artists place nothing either. A volume forcing a finer density somewhere stays an open question, reopened only if measurements on real buildings ask for it. A room seen from far, in a scope, gets coarser indirect light; how much it differs is measured in the first branch.

## 2026-12-21 — Walls are closed volumes at least 10 cm thick

A wall is a closed volume at least 10 cm thick, never a single plane, so that the probes on either side tell its two faces apart. A pair of rooms on the test ground, dark and sunlit side by side, measures the glow that still leaks at the foot of their common wall.
Reason: chosen by the owner on 2026-12-21 while planning step 10, over accepting leaks without a rule and over aiming at no leak at all (probes far denser or rays per pixel, another technique and a far larger cost). Probes about a metre apart can see both sides of a thin wall; the rule that a dark interior stays dark, so that a player hidden in the dark is not shown, is why the leak is measured and judged. Epic gives the same advice for Lumen; the sample scenes' walls are 20 cm.

## 2026-12-21 — Indirect light costs 1 ms at most on the owner's card

The probes and all they add to the frame take at most 1 ms on the GeForce RTX 4070 Ti, about 2 ms on an RTX 3060.
Reason: chosen by the owner on 2026-12-21 while planning step 10. The frame of the district takes 2.2 ms on that card; fog, clouds, vegetation, characters, scopes, particles and the interface are still to come within 16.6 ms on an RTX 3060. Over the budget, what fewer probes updated per frame save, and what it costs in reaction time, is shown to the owner before any decision.

## 2026-12-21 — Sky occlusion keeps short rays once the probes exist

With the probes, sky occlusion traces short rays, about a metre, for the detail of contact only (a corner, under a table, behind a crate), as Lumen's Short Range AO; the probes carry the sky's light and its occlusion by walls at large.
Reason: chosen by the owner on 2026-12-21 while planning step 10. Kept as it is, it would darken twice what the probes already darken; removed, objects would no longer sit on the ground, the probes being about a metre apart. Removing it stays a setting to compare at the stop point, which would also remove its grain.

## 2026-12-21 — Step 10 opens with a bounded search for why reference images differ

The first branch of step 10 starts by looking for why the reference images differ from run to run, among causes listed beforehand (the hazard of the depth buffer, reads out of bounds or uninitialised in the tracing shaders under GPU-assisted validation, a texture read while still in its fast compression), and stops there if none is the cause.
Reason: chosen by the owner on 2026-12-21. The differences come from rays through cut-out surfaces, which the probes trace too, while the step changes nearly every view; a tolerance in the comparison would hide small real changes. If the cause is not found, changed views are drawn three times before being shown, and the question stays open.

## 2026-12-22 — What the bounded search on reference images found

The hazard of the depth buffer is fixed; the reference images still differ from run to run; GPU-assisted validation could not run on the owner's driver; the reference images read textures in their final compression only. The question stays open in `docs/domains/rendering.md`, and views that change are drawn three times before they are shown.
Reason: the search was bounded beforehand by the owner (entry of 2026-12-21); none of the causes listed made the drawings identical.

## 2026-12-22 — Probe grids of 32 by 32 by 12

Each of the four grids of probes holds 32 by 32 by 12 probes (`grid_probes` in `data/lighting.ron`), so the finest reaches 16 m around the camera instead of 12 m.
Reason: chosen by the owner on 2026-12-22, after seeing the far end of a dark corridor lit by the coarser grid. The probes stay within the budget of 1 ms (0.53 to 0.65 ms, the rays per frame being capped) and take about 50 MiB more of video memory. A grid over the whole map was set aside for its memory.

## 2026-12-22 — A probe moves only by its fixed rays

A quarter of a probe's rays go the same way at every update and alone move the probe and decide whether it is inside something; the others turn and alone give its light. A probe moves back towards its point only when what it sees is farther than the way back. Both as RTXGI does.
Reason: seen by the owner on 2026-12-21: probes near walls moved at every frame, their rays turning at random; a test then showed a probe swinging between two places by the floor.

## 2026-12-22 — A light remedy tried and withdrawn: the mean of the probes that see a point

Giving a point that few probes see the mean of those that see it, instead of their weighed sum, was tried and withdrawn.
Reason: the owner judged on 2026-12-22 that it made the far leak more visible; measured, it did not change the rooms seen from 50 and 150 m and darkened the inside of far windows.

## 2026-12-22 — 400,000 rays per frame for the probes

The probes cast at most 400,000 rays per frame instead of 500,000, and their reflections stay on.
Reason: chosen by the owner on 2026-12-22. With lamps, emissive surfaces and reflections, 500,000 rays took about 1.07 ms at night, over the budget of 1 ms; 400,000 take about 0.93 ms, with no added lag measured on the test ground.

## 2026-12-22 — Wicked Engine is a point of comparison, Unreal's code is not used

When our probes are wrong or noisy, they may be compared with those of Wicked Engine (MIT); none of its code is taken without asking the owner first. Unreal's source is not translated into the engine: its published formulas and its vocabulary stay the model.
Reason: the owner asked on 2026-12-22 whether Unreal's rendering could be translated. Its licence lets its source be published since version 5.9 but, by the summaries found (Epic's own text could not be read), code translated from it stays under Epic's terms, royalties included. The owner agreed to the comparison with Wicked Engine.
