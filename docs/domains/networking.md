# Networking and integrity

Server model, protocol, replays and anti-cheat.

## Requirements

- PvP and PvE raids, 16 players to start with.
- Cheating must be hard, detected and visibly punished.
- Projectiles have drop and travel time and are judged fairly despite latency.

## Decisions

- The dedicated server is authoritative. The client sends intents, never positions or results.
- The server sends a client only what that client can perceive.
- Known limit: an enemy who is audible but not visible must still be sent, so a cheat can locate audible players. Server-side detection compensates.
- Official servers only, on Linux. Matchmaking starts one server process per raid; it is destroyed when the raid ends.
- In-house protocol over UDP, with client prediction, reconciliation, interpolation of others and lag compensation.
- The server simulates each projectile along its whole trajectory and tests the full segment travelled each step. One system serves everything that is fired: a bullet and a rocket differ by their values, by what the client draws and by what happens on impact.
- Lag compensation favours the shooter up to a ceiling: the server judges a shot against the characters where the shooter saw them, going back at most 250 ms (`max_rewind`). Beyond that the shooter compensates the surplus. The client only declares the moment it was displaying; the server checks and bounds it. Accepted cost: a victim can be hit just after reaching cover on their own screen.
- What the shooter sees is immediate: tracer, impacts on scenery and impacts on characters are shown by the client at once; the server alone confirms hits, damage and death. Rarely an impact is shown that the server does not count. A client setting switches impacts on characters to "only once confirmed".
- Matchmaking must limit the ping to enter a raid and offer servers per region: it is the only real remedy to the delay between two players.
- A local mode runs the server inside the client, for development and training. It gives no progression. It also places server code on players' machines. From step 3a on it is how the client plays alone: started with no address, it runs the server's library on its own thread and opens no network port.
- A client connects by address when it starts, keeps trying for about 10 s, then shows an error. A server refuses a client of another version and a client beyond its player limit, each with a clear message.
- A client that closes disappears at once; one that falls silent stays frozen for about 5 s, then disappears. When the server stops, clients show that the connection is lost; there is no automatic reconnection yet.
- The server checks every received value, ignores what is malformed, and advances each character by exactly one step per simulation step whatever a client sends.
- A handshake with an unpredictable code stops a connection under a forged address.
- The server is the only reference for movement values: it reads `data/movement.ron` and sends the values to its clients on connection and on every change.
- Development requests such as returning to the start are requests to the server, which can be set to refuse them.
- Temporary exceptions accepted for step 3a: no encryption, no player identification, and every client receives every player instead of only what it can perceive. Such a server is for one PC or a local network, never the internet. Filtering is built with the visibility and hearing rules, at the latest before any test with real players.
- The protocol lives in `coriolis_net` and is written by hand on `std` UDP sockets. Every packet starts with the four bytes `CORI` and is at most 1400 bytes. A connection takes two round trips: the client's request and proof are padded to be larger than the server's answers, so a forged address cannot make a server send more than it received. Before the proof the server only remembers a short-lived request, at most 64 of them at a time.
- Every packet of a connection says which packets of the other side arrived. Ping and loss are measured from that; nothing is resent by the transport itself.
- A client sends one packet per simulation step, carrying the intent of that step after the intents of the four steps before it (`network.intent_repeats` in `data/client.ron`), so that losing up to four packets in a row loses no key press. The server keeps at most sixteen intents waiting per player (`intent_queue_length` in `data/server.ron`) and drops the oldest beyond that. Packets arrive in any order: an intent brought by a packet that was overtaken still takes its place in the queue as long as no later intent has been used. A player the server has nothing from keeps its held keys, without any press, for twelve steps (`intent_repeat_limit`), then stands still.
- The server sends every client the state of every player after every step. No delta compression yet.
- Movement values travel as the RON text of the record, in one packet, with a version number that the client sends back in every packet; the server sends them again four times a second until then. Values whose text would not fit in one packet (1336 bytes) are refused by the server, which keeps the previous ones.
- When the server puts a character somewhere (arrival, return to a start point, fall out of the scene) it tells the client which way to look. Otherwise the view belongs to the client and travels in its intents.
- A newcomer gets the first start point with nobody on it; when all are taken, the one farthest from everybody.
- Server settings are `data/server.ron`, read once when the server starts: port (27015), player limit (16), silence timeout, intent queue, whether development requests are allowed, and the interval of the console summary.
- The server's console says who arrives, who leaves and why, who is refused and why, and every ten seconds how many players are connected, the real step rate, the time one step costs and how late the operating system woke it up at worst.
- Quality tiers, each a headless test: up to a ping of 150 ms with ±20 ms of irregularity and 2 % loss the local character moves exactly as with no latency and is never corrected; up to 300 ms, ±50 ms and 10 % no key press is lost and the game stays playable; beyond that nothing is promised except that no program crashes.
- Protocol version 2: every snapshot tells its receiver the number of the last intent the server applied to its character and how many intents were waiting when it took it. A client of step 3a is refused by the version check.
- The local character is predicted (`predicted.rs` in the client, `coriolis_sim::prediction` for the history). Each step the client applies its intent at once with the shared movement function, against the same scenery as the server and against the other players where they are drawn, and remembers the intent and the state it led to. When a snapshot arrives it compares the server's state with the one it predicted for the acknowledged intent. A real difference restarts from the server's state and replays the intents not yet acknowledged; the picture then glides to the new place in `view.correction_time` (0.1 s), or goes there at once beyond `view.correction_snap_distance` (2 m) and when the server placed the character. A difference that only rounding explains is not a correction, but the remaining intents are replayed all the same so it cannot last and grow.
- Intents sent between admission and the first snapshot are kept and applied to the character when that snapshot arrives.
- Prediction limit: once more than `network.prediction_limit` (1 s) of intents are unacknowledged, the client stops sending what the keys ask and sends intents that ask nothing but the view, which it predicts like any other. The character therefore stops on both sides, and resumes when the server is heard again. After such a silence the server's place usually differs by more than the snap distance: the character is put there at once.
- Pace of the client (`pace.rs`): from the queue length the server reports, the client keeps the worst moment of the last three seconds and runs its whole clock up to `network.pace_range` (5 %) faster or slower until that worst moment still leaves `network.intent_margin` (3) intents in reserve. The free camera follows the same clock.
- The other players are smoothed (`remote.rs` in the client). The client keeps, per player, the states received with their server step, in whatever order they arrive, and estimates the server's time from step numbers and arrival times. It draws everybody at that time less a delay: `other_players.display_delay` (50 ms), plus the spread between the fastest and slowest recent arrivals, up to `other_players.max_display_delay` (150 ms). The delay moves by playing at most 10 % faster or slower, never by jumping, except after a stall of more than a second. Position, body height and view (yaw by the shortest way) are blended between the two states around that moment. Beyond the newest state a player is carried on along its velocity for `other_players.extrapolation_limit` (0.1 s), then held. When a state changes what is being drawn the picture glides to it, or goes at once beyond `other_players.teleport_distance` (3 m). The eye mark of another player has no stair smoothing.
- The bad-connection simulator is `coriolis_net::SimulatedTransport`, wrapped around the client's transport, internal server included. Its values are the `simulator` block of `data/client.ron` (added ping, irregularity, loss), applied half to each direction; F3 switches it, and saving the file applies new values while it is on. Its randomness is a small seeded generator written here, so tests are reproducible. It is a development tool: packaging must make sure it does not exist in a build distributed to players.
- The debug panel shows the simulator's state and values, how many steps the local character is ahead of the server, the current pace, the corrections of the last five seconds with the largest one, how far in the past the other players are drawn and the share of time one had to be carried on without news. F4 draws ghosts of what the server last said, without smoothing: the other players, and the local character when seen from the free camera.
- Players sign in through Steam only.
- The server records replays. They serve moderation and free-camera capture; players do not get replays.
- Anti-cheat has three layers: the authoritative, filtering server; statistical detection with reports and replays; a commercial anti-cheat in standard mode. No BIOS-level requirement.
- Only the backend talks to the database.

## Open questions

- Delta compression, sending less often than every step, encryption and authentication with Steam tickets.
- Hiding server addresses against denial-of-service attacks.
- A clean server stop that tells clients, and automatic reconnection.
- Movement values that outgrow one packet: the text then has to be split or sent in a compact form.
- Server settings are not reloaded while the server runs.
- A dedicated server only stops when its terminal is closed, without telling its clients; they notice after the silence timeout.
- Load-test bots.
- The display delay of the other players and the reserve of intents add about 100 ms to what lag compensation has to cover, whatever the ping. Objective after step 4b: on a good connection they tighten by themselves towards 30 to 40 ms.
- Spread and recoil against prediction: a deviation the client can compute in advance gives an exact tracer but lets a cheat compensate it; one only the server knows cannot be compensated but makes the tracer shown at once differ from the real bullet. To be settled with the owner in step 4b.
- Nothing removes the simulator from a build for players yet: there is no packaging step. It has to be compiled out when packaging exists.
- No dedicated test makes the server refuse a vault the client predicted: other players do not block a vault, so the case only arises through an earlier disagreement, which the other correction tests cover.
- Two players walking into each other each see the other where it was a moment earlier: both walk a little too far and are pushed back by the server, as a short glide. Accepted for now; judged again with real play.
- With the display delay following the measured irregularity, a single very late packet lengthens the delay for two seconds. No oscillation was seen in tests; a fixed delay remains the fallback.
- Hosting cost of one process per raid at 60 steps per second.
- This repository should become private before any test with real players.
- Whether to allow Proton, given weaker anti-cheat on Linux.

## Status

Step 3a built and checked by the owner on 2026-12-17 (a dedicated server and two clients on one PC). `coriolis_net` holds the protocol, the in-memory and UDP transports and both ends of a connection. `coriolis_server` is a library (fixed-rate server, intent queues, start points, snapshots) with a thin dedicated program; the client runs the same library on a thread to play alone. Headless tests cover arrival, departure, silence, a full server, a version mismatch, forged and malformed packets, intents sent too fast, lost packets, movement values, and one exchange over real UDP. Measured on the owner's PC (Windows 11): one step of a full server of 16 players costs about 0.24 ms, and the server is woken up at most about 1.5 ms late while holding 60 steps per second. Step 3b built and checked by the owner on 2026-12-17. `coriolis_net` gained the simulator transport and protocol version 2; `coriolis_sim` the prediction history; the client predicts its character, paces its steps and smooths the other players. Headless tests run a real server and real clients through the simulator on a clock they control: the same course (walk, vault, sprint, jump, crouch, prone) gives the same states at 150 ms as with no latency, with no correction; at 300 ms with 10 % loss no jump or stance key is lost; contact between predicted players, values changed while moving, placement, a starved server, a silent server, switching the simulator while sprinting, and the smoothing and delay of the other players on every tier. Measured over eight random seeds of one minute each with the values shipped: no correction on either tier. Building these tests found that the server dropped the intents of a packet overtaken by a later one, which lost key presses on an irregular connection; fixed. Benchmarks on the owner's PC: one correction that replays 20 steps among 15 players costs about 0.4 ms; one step of a full server still costs about 0.24 ms.
