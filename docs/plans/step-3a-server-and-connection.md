# Step 3a — Server and connection

Hand-off for the coding conversation that builds step 3a. Prepared with the owner on 2026-12-17. Read `CLAUDE.md`, `docs/roadmap.md` and this file, then ask the owner for an explicit go-ahead before writing code.

Step 3 of the roadmap was split in two with the owner. This step makes clients and a server talk on a perfect connection. Step 3b adds the bad-connection simulator, prediction of the local character and smoothing of the others; it gets its own preparation once the owner has played 3a.

## Deliverable

- A dedicated server started in a terminal, and clients that connect to it by address: each player sees the others walk, sprint, crouch, go prone, jump and vault in the test ground.
- The client started with no address behaves as in step 2: it starts a server inside itself and plays on it.
- The debug panel shows the state of the connection and what the server costs.

## Settled with the owner on 2026-12-17

Every number below is a starting value that goes in a data file, not in code.

### Starting the programs

- Two players: one command for the server, then one per client with the server's address, for example `coriolis_client --connect 192.168.1.20:<port>`. Both clients can run side by side on one PC, or on two PCs of a local network.
- One player: the client is started with no argument, as today. It runs the same server code inside itself, so there is a single movement path and what is played alone is what runs online. The separate solo path of step 2 is removed, not kept beside the networked one.

### The other players on screen

- A solid capsule of the character's real size (radius 0.3 m, 1.8 m standing), in a bright colour that stands out against the grey.
- Its height follows the stance, so crouching and going prone can be seen.
- A mark at the front, at eye height, shows where the player looks. It follows the yaw and the pitch of the view.
- The local character stays invisible in first person. In the free camera (F1) it keeps its green wireframe volume.

### Players block each other

- A player cannot walk through another one; someone standing in a doorway blocks it.
- Nobody stands on another player's head or vaults onto one.
- A still player is not pushed: whoever walks into them slides along them as along a wall.
- This is built in 3a because it is part of the movement function shared by client and server; adding it after prediction exists would mean reworking both.
- The owner accepts that with latency, in 3b, contact between two moving players can give a small jolt.

### Arriving and leaving

- The client connects when it starts. While the server does not answer, the window shows that it is connecting and keeps trying; after about 10 s it shows a clear error. It never crashes.
- The test ground gets 16 start points. The server gives each newcomer a free one.
- Closing a client removes its character from the other clients at once.
- A client that crashes or loses its link stays frozen in place for the others, then disappears after about 5 s of silence.
- When the server stops, clients show that the connection is lost and stay open on the frozen scene. There is no automatic reconnection: the client is restarted.
- Coming back gives a new character at a start point. Nothing is kept.
- At most 16 players, a value in the server's data file. The next one is refused and told that the server is full.
- F2, return to start, becomes a request to the server, which moves the character to a free start point. The client never moves itself.
- The server notices a character that fell below the test ground and puts it back at a start point.

### Movement values

- The server is the only reference. It reads `data/movement.ron` and sends the values to every client when it connects and each time the file changes.
- Hot reload keeps working: saving the file changes the server and every connected client in under a second.
- Alone nothing changes, since the client's internal server reads the same file.
- A client connected to a remote server ignores its own `data/movement.ron`.
- `data/client.ron` stays local to each client.
- The debug panel keeps showing the values in use and says they come from the server.

### Security in this step

Built now, because adding it later is expensive:

- A client sends only its keys and its view direction, never a position.
- The server checks everything it receives. A malformed message or an impossible value is ignored and never crashes the server.
- The server advances each character by exactly one step per simulation step. A client that sends its keys twice as fast does not move twice as fast.
- Client and server check that they are the same version; otherwise the connection is refused with a clear message.
- A handshake stops someone from connecting under another machine's address.

Postponed, with the owner's agreement:

- No encryption and no player identification. A 3a server is for tests on one PC or a local network and must not be opened to the internet.
- The rule that the server sends a client only what it can perceive is not applied yet: every client receives every player. Filtering needs visibility and hearing rules that do not exist. Write this exception in `docs/domains/networking.md`; it is lifted when those rules are built, and at the latest before any test with real players.

### What the owner sees

Client debug panel, in addition to what exists:

- Connection: internal server or remote address, connected or not, number of players.
- Ping in milliseconds and share of messages lost.
- Data sent and received, in kilobytes per second.
- The server's real step rate and the time one step takes to compute.
- Movement values, marked as coming from the server, with the time of the last reload and the last file error as today.

Server console:

- One line for each arrival, departure and refusal, with the reason.
- A regular summary line: players connected and time per step.

Feel, as explained to the owner: the view stays immediate because the mouse is applied on the client; the character's movement shows what the server decided, about two steps late on one PC. That delay is expected in 3a and is what prediction removes in 3b.

### Dependencies

- `getrandom`, approved by the owner on 2026-12-17 as a direct dependency, for the unpredictable code of the handshake. Version 0.4.4 is already in `Cargo.lock` through other packages; it is licensed MIT or Apache-2.0.
- No asynchronous networking library: the standard library's UDP sockets are enough for 16 players.
- Nothing for a clean stop on Ctrl+C: the server is stopped by closing its terminal and clients notice the silence. Telling clients before stopping can come later.
- Anything else needs the owner's agreement first.

## Technical choices

- **ECS in `coriolis_core`.** Deliberately small: entities, typed component storage behind an interface, systems run in a fixed explicit order. A character is its `CharacterState`, its latest view angles and its pending intents. Recording and replaying past states is not needed before 3b; do not build it now, but do not make it harder.
- **Players as obstacles.** The movement function takes the other characters' volumes into account in its sweeps and overlap tests, each as the capsule of its collision stance. Characters are stepped one after the other in a fixed order, each against where the others are at that moment. Another character is never ground and never a vault target: a character that comes down on one slides off. A character does not rise where it would overlap another, by the same rule as for ceilings. `coriolis_sim` still names no physics library; extend the query interface it defines and its implementation in `coriolis_physics`.
- **`coriolis_net`, a new engine module.** It holds the protocol: packet formats written by hand with explicit byte layouts, the handshake, sequence numbers and acknowledgements for ping and loss, and silence detection. It talks through a transport interface with two implementations: UDP on the standard library's non-blocking sockets, and an in-memory one for headless tests and for the internal server.
- **Server logic is a library.** `coriolis_server` becomes a library with a thin program around it, and the client depends on it to run the internal server. The internal server runs on its own thread and is reached through the in-memory transport, so playing alone opens no network port.
- **Intents.** The client sends the intent of each step, numbered, and repeats the last few in every packet so that one lost packet does not lose a key press. The server keeps a short queue per client and takes exactly one intent per step. With an empty queue it repeats the held keys without the presses; a queue that overflows drops its oldest entries.
- **Snapshots.** In 3a the server sends every character's full state and view angles to every client after each step. No delta compression and no quantisation yet; the debug panel shows the data rate so the cost is known. Movement values travel with a revision number and are resent until the client acknowledges it; no general reliable channel is built.
- **Client display.** The client no longer steps its character. It draws the states the server sent, blended between the last two as it blends simulation steps today, and keeps the smoothing of the eye on stairs. No delay buffer; that is 3b.
- **Version check.** A protocol version number plus the engine build identification from `coriolis_core::build`.
- **Data files.** A new `data/server.ron` (record type in the server library) holds the port, the player limit, the silence timeout, the intent queue length and whether development requests such as return to start are accepted. Client-side connection values (how long to keep trying) go in `data/client.ron`. The built-in copy of `data/movement.ron` moves with the code that reads it.
- **Other players' mesh.** `DrawItem` cannot stretch a mesh, so one capsule mesh per stance is generated, plus a small mark for the view direction.

## Build order

1. ECS in `coriolis_core`, with its benchmark.
2. Players blocking each other in `coriolis_sim` and `coriolis_physics`, with headless tests.
3. 16 start points in the test ground.
4. `coriolis_net`: transports, packet formats, handshake, version check, acknowledgements, silence detection.
5. Server library: fixed-rate loop, intent queues, stepping characters through the ECS, snapshots, start points, fall recovery, movement values read and sent, console lines.
6. Client: `--connect`, sending intents, drawing server states, the other players' capsules, connection messages, F2 as a request.
7. Internal server in the client for playing alone.
8. Debug panel additions.
9. Benchmark of one server step with 16 players.

Update the domain files and the roadmap in the same change as the code.

## Headless tests

- A server and several clients over the in-memory transport: arrival, departure, silence, full server, version mismatch, return to start.
- Malformed, truncated and random packets: ignored, never a panic.
- A client that sends intents faster than the step rate does not move faster.
- A forged connection request that cannot answer the handshake is not admitted.
- A lost packet does not lose a jump or a stance key.
- Players blocking each other: face to face, walking into a still player, coming down on a player, rising next to one, two players in a doorway.
- Movement values: sent on connection, resent on change, a bad file keeps the previous values.
- Two newcomers never get the same start point.
- One test over real UDP on the loopback address.

## Risks

- This is the largest step so far. If it does not fit one conversation, stop at a point where the checks are green and tell the owner what remains, rather than leaving something half built.
- Contact between players has many corner cases: two players pressed together in a corner, a player landing between two others, a start point reached by someone else. Report any case that does not behave well instead of hiding it.
- The server has to wake up 60 times per second on time. The accuracy of sleeping differs between Windows and Linux; measure it and report it, it feeds the open question on hosting cost.
- The first time the dedicated server listens on Windows, the firewall asks the owner for permission. Mention it in the report so it is not a surprise.
- Removing the solo path of step 2 must not change how movement feels alone beyond the delay described above. The step 2 behaviour tests keep passing unchanged.

## Owner check

1. Start the client alone: everything works as in step 2.
2. Start a server and two clients: each sees the other move, change stance and look around.
3. Walk into each other: players block, slide, and do not climb on each other.
4. Close one client: it disappears from the other.
5. Stop the server: both clients show that the connection is lost and do not crash.
6. Change the walking speed in the file: both clients change together.
7. Read the ping, the data rate and the server's step time in the panel.

## Out of scope

Prediction, smoothing of other players and the bad-connection simulator (step 3b), shooting, encryption, Steam sign-in, filtering by perception, automatic reconnection, a clean server stop, delta compression, body and animation.
