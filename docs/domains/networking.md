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
- A local mode runs the server inside the client, for development and training. It gives no progression. It also places server code on players' machines.
- Players sign in through Steam only.
- The server records replays. They serve moderation and free-camera capture; players do not get replays.
- Anti-cheat has three layers: the authoritative, filtering server; statistical detection with reports and replays; a commercial anti-cheat in standard mode. No BIOS-level requirement.
- Only the backend talks to the database.

## Open questions

- Protocol details, send rates, encryption and authentication with Steam tickets.
- Hiding server addresses against denial-of-service attacks.
- Client and server version check.
- Load-test bots.
- Hosting cost of one process per raid at 60 steps per second.
- This repository should become private before any test with real players.
- Whether to allow Proton, given weaker anti-cheat on Linux.

## Status

Not started. Requirements and decisions above were gathered on 2026-12-17; a detailed plan is validated with the owner before any code.
