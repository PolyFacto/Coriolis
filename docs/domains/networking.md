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
- Players sign in through Steam only.
- The server records replays. They serve moderation and free-camera capture; players do not get replays.
- Anti-cheat has three layers: the authoritative, filtering server; statistical detection with reports and replays; a commercial anti-cheat in standard mode. No BIOS-level requirement.
- Only the backend talks to the database.

## Open questions

- Send rates, delta compression, encryption and authentication with Steam tickets.
- Hiding server addresses against denial-of-service attacks.
- A clean server stop that tells clients, and automatic reconnection.
- Load-test bots.
- Hosting cost of one process per raid at 60 steps per second.
- This repository should become private before any test with real players.
- Whether to allow Proton, given weaker anti-cheat on Linux.

## Status

Nothing built. Step 3a (server and connection) has a plan validated by the owner on 2026-12-17: `docs/plans/step-3a-server-and-connection.md`. Step 3b (bad-connection simulator, prediction, smoothing) is prepared after 3a has been played.
