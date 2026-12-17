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
- The server simulates each projectile along its whole trajectory and tests the full segment travelled each step.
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
- A client sends one packet per simulation step, carrying the intent of that step after the intents of the two steps before it (`network.intent_repeats` in `data/client.ron`), so that losing up to two packets in a row loses no key press. The server keeps at most four intents waiting per player (`intent_queue_length` in `data/server.ron`) and drops the oldest beyond that. A player it has nothing from keeps its held keys, without any press, for twelve steps (`intent_repeat_limit`), then stands still.
- The server sends every client the state of every player after every step. No delta compression yet.
- Movement values travel as the RON text of the record, in one packet, with a version number that the client sends back in every packet; the server sends them again four times a second until then. Values whose text would not fit in one packet (1336 bytes) are refused by the server, which keeps the previous ones.
- When the server puts a character somewhere (arrival, return to a start point, fall out of the scene) it tells the client which way to look. Otherwise the view belongs to the client and travels in its intents.
- A newcomer gets the first start point with nobody on it; when all are taken, the one farthest from everybody.
- Server settings are `data/server.ron`, read once when the server starts: port (27015), player limit (16), silence timeout, intent queue, whether development requests are allowed, and the interval of the console summary.
- The server's console says who arrives, who leaves and why, who is refused and why, and every ten seconds how many players are connected, the real step rate, the time one step costs and how late the operating system woke it up at worst.
- The client, in step 3a, draws each character gliding to the newest state the server gave, over `view.snapshot_blend_time` (25 ms). Step 3b replaces this with prediction for the local character and proper smoothing for the others.
- Settled for step 3b, not built yet (details in `docs/plans/step-3b-holding-a-bad-connection.md`): quality tiers at a ping of 150 ms (as alone) and 300 ms (playable); a bad-connection simulator on the client's transport, set in `data/client.ron`, which must never ship in a build for players; prediction of the local character with corrections glided in about 100 ms, applied at once beyond about 2 m, and stopped after 1 s of silence; other players drawn 50 ms in the past, up to 150 ms on an irregular connection; snapshots that acknowledge intents, as protocol version 2; `network.intent_repeats` raised to 4.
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
- Hosting cost of one process per raid at 60 steps per second.
- This repository should become private before any test with real players.
- Whether to allow Proton, given weaker anti-cheat on Linux.

## Status

Step 3a built and checked by the owner on 2026-12-17 (a dedicated server and two clients on one PC). `coriolis_net` holds the protocol, the in-memory and UDP transports and both ends of a connection. `coriolis_server` is a library (fixed-rate server, intent queues, start points, snapshots) with a thin dedicated program; the client runs the same library on a thread to play alone. Headless tests cover arrival, departure, silence, a full server, a version mismatch, forged and malformed packets, intents sent too fast, lost packets, movement values, and one exchange over real UDP. Measured on the owner's PC (Windows 11): one step of a full server of 16 players costs about 0.24 ms, and the server is woken up at most about 1.5 ms late while holding 60 steps per second. Step 3b (bad-connection simulator, prediction, smoothing) has its plan, validated with the owner on 2026-12-17, and is not built yet.
