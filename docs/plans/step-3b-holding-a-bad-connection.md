# Step 3b — Holding a bad connection

Hand-off for the coding conversation that builds step 3b. Prepared with the owner on 2026-12-17, after step 3a was played. Read `CLAUDE.md`, `docs/roadmap.md` and this file, then ask the owner for an explicit go-ahead before writing code.

Step 3a made clients and a server talk on a perfect connection: the client computes nothing and draws what the server answers. This step makes that hold on a real connection.

## Deliverable

- A bad-connection simulator on the client, usable alone or with a dedicated server.
- Prediction of the local character: with a ping of 150 ms it answers the keys as it does alone.
- Smoothing of the other players: they move fluidly although packets arrive late, irregularly or not at all.
- Debug panel figures and on-screen ghosts that let the owner see all of this work.

## Settled with the owner on 2026-12-17

Every number below is a starting value that goes in a data file, not in code.

### The simulator

- Set in a new block of `data/client.ron`, hot-reloaded like the rest: added ping, irregularity of the delay, and share of packets lost. Durations are in seconds, as elsewhere in that file.
- F3 switches it on and off on that client, so the owner compares with and without in a second. Switching must not make the picture jump.
- It acts on the client, in both directions, so it also works when playing alone on the internal server.
- Two clients started on one PC read the same file and so get the same values; F3 still lets one be good and the other bad. The owner accepted this; no command-line setting.
- It is a development tool. It must not exist in a build distributed to players; no such build exists yet, so record this in `docs/domains/networking.md` as something packaging has to enforce.

### How bad a connection has to hold

Ping means the round trip, the figure the debug panel already shows. The three tiers become headless tests.

| Tier | Conditions | Guarantee |
|---|---|---|
| Normal | ping up to 150 ms, irregularity of ±20 ms, 2 % loss | the local character answers as it does alone, the others move fluidly, no key press is lost |
| Degraded | ping up to 300 ms, irregularity of ±50 ms, 10 % loss | playable and nothing breaks; small hitches of the other players are accepted |
| Beyond | worse, or a complete cut | no comfort guaranteed, never a crash |

- The owner asked whether 100 ms should be the normal tier. 150 ms was kept because it is the stricter promise and contains 100 ms.
- Where the numbers come from, as told to the owner: 20 to 60 ms is a usual ping on a regional server, 100 ms is the top of what players call normal, 150 ms is another continent; a healthy wired link loses under 1 %, an average Wi-Fi about 2 %, and 10 % is a sick connection. The exact tier values are our choice within those ranges, not a standard.
- `network.intent_repeats` in `data/client.ron` goes from 2 to 4: at 10 % loss, three packets lost in a row happen about every 15 to 20 seconds, and a key press must survive that.

### The other players

- They are drawn slightly in the past, gliding between the states received.
- The base delay is 50 ms, three simulation steps, which hides two packets lost in a row.
- The delay adapts: it grows by itself when arrivals become irregular, up to 150 ms, and comes back down when they calm down. It changes gradually, never with a jump.
- When states are missing, a player carries on along its movement for about 100 ms, then freezes. When states come back it glides to its place; it is only moved at once when the gap is large (start with 3 m).
- Told to the owner: with a ping of 150 ms another player is seen where it was about 125 ms earlier, about 80 cm when sprinting. Lag compensation in step 4 makes the server judge shots by what the shooter saw.

### When the client was wrong

The server is always right. The cases where prediction and server disagree:

- Contact with another player. The client collides the local character with the others where it draws them, so slightly in the past. Against a still player this is exact; between two moving players it gives the small jolt the owner accepted in step 3a. Not predicting the contact was rejected: the player would walk into the other and be pulled back.
- The server places the character (F2, fall out of the scene): applied at once, no glide.
- A vault the server refuses because a player stepped into its path: the character is brought back to the foot of the obstacle.
- A movement value changed in the file while moving: one small correction at that moment.
- A connection worse than the degraded tier, where key presses end up lost.

How a correction looks:

- A small error: the real position is corrected at once, and the picture glides to it in about 100 ms. Never a jump.
- A large error, beyond about 2 m: the picture jumps at once, because gliding that far would show it going through walls.
- When the server says nothing, the character keeps being predicted for at most 1 s, then stands still, instead of running for 5 s and being pulled far back.
- The mouse view stays immediate and is never corrected, as in step 3a.

### What the owner sees

Client debug panel, in addition to what exists:

- Simulator: on or off, and the values in use.
- Prediction: how many steps the client runs ahead of the server, the number of corrections over the last seconds, and the size of the largest one in centimetres. Walking alone in the room it must stay at zero whatever the ping.
- Other players: the current display delay in milliseconds, and the share of time a player had to carry on without states.
- Ping and loss as today; with the simulator on they must reflect its values, which also checks the simulator.

In the scene, switched by F4 and off by default:

- A wireframe ghost of the local character, in another colour, at the last position the server confirmed. Seen in the free camera (F1).
- A ghost of each other player at the last state received, without smoothing.

No graphs: figures only. Curves belong with the profiling tools later in the roadmap.

### Dependencies

None is added. The simulator's randomness comes from a small generator written here, seeded, so that tests give the same losses and delays on every run. `getrandom` stays reserved for the handshake.

## Technical choices

- **Simulator as a transport.** In `coriolis_net`, a `Transport` that wraps another one: it holds each datagram back for half the added ping, give or take the irregularity, and drops the configured share, independently in each direction. Irregular delays reorder datagrams by themselves; that is wanted. The `Transport` interface has no notion of time today: give the wrapper its time explicitly so that headless tests control it, without making the server depend on a clock it does not need. The client wraps its transport, in-memory or UDP, in it; the server never does.
- **Protocol version 2.** Each snapshot tells its receiver the number of the last intent the server applied to its character, and how many of its intents were waiting. A 3a client is refused by a 3b server through the existing version check.
- **Recording and replay of character state**, the open question left in `docs/domains/core.md`. In `coriolis_sim`: a bounded history of the numbered intents not yet acknowledged, each with the state predicted after it. It is headless, tested and benchmarked there, and is the piece lag compensation will look at in step 4. Write down the mechanism in `core.md` and close the open question.
- **Prediction.** The client steps its own character with `step_character`, the server's tuning values and its scenery, once per simulation step, as it sends the intent. On each snapshot it compares the server's state with the one it predicted for the acknowledged intent. When they differ beyond a tiny tolerance it restarts from the server's state and replays the intents not yet acknowledged. The other players are obstacles at the places they are drawn. The server steps characters one after the other in a fixed order, which the client cannot reproduce exactly: that is the accepted jolt.
- **What the server did when it had no intent.** With an empty queue the server repeats held keys; the acknowledged number then does not advance while the state does. The comparison above must treat that correctly, with a test.
- **Display of a correction.** The difference between the picture before and after a correction is kept as an offset that fades over `correction_time`; beyond `correction_snap_distance` it is dropped. A placement by the server empties the history and the offset. The smoothing of the eye on stairs is kept on top.
- **Pace of the client.** The client speeds up or slows down its simulation steps by a few percent, from the queue length the server reports, so that its intents arrive just in time: early enough never to leave the server without one, not so early that they wait. With irregular delays intents arrive in bursts; revisit `intent_queue_length` (4) and `intent_repeat_limit` in `data/server.ron` against the two tiers and report the values chosen.
- **Prediction limit.** At most 1 s of unacknowledged intents are kept (`prediction_limit`); beyond that the character is no longer stepped until the server is heard again.
- **Smoothing of the others.** The client keeps, per player, the states received with their server step, and estimates the server's time from step numbers and arrival times. It draws each player at that time minus the display delay, blending position, stance height and view angles (yaw by the shortest way). The delay follows the measured irregularity between its base and its ceiling and moves by playing slightly faster or slower. Beyond the newest state the player is carried on by its velocity for `extrapolation_limit`, then held. This replaces `view.snapshot_blend_time` and the glide of `replica.rs`, which are removed, not kept beside it.
- **Movement values.** A new revision is applied to the prediction when it is received. Nothing more precise is needed: the correction it causes is one of the accepted cases.
- **Data files.** New values in `data/client.ron`: the simulator block; correction time and snap distance; prediction limit; base and ceiling of the display delay, extrapolation limit and teleport distance of the other players.
- **Ghosts.** Drawn with the existing debug lines.

## Build order

1. The simulator transport in `coriolis_net`, with its seeded generator and tests.
2. Protocol version 2: acknowledged intent and queue length in snapshots.
3. History and replay of character state in `coriolis_sim`, with tests and a benchmark.
4. Prediction, correction and its display, pace of the client, prediction limit.
5. Smoothing of the other players, replacing the 3a glide.
6. Simulator settings, F3, debug panel figures, ghosts on F4.
7. Tier tests end to end, then the values of `data/server.ron` and `data/client.ron` settled against them.

Update the domain files, `docs/decisions.md` for anything decided while coding, and the roadmap in the same change as the code.

## Headless tests

All over the in-memory transport wrapped in the simulator, with a fixed seed.

- Simulator: measured delay, irregularity and loss match the settings; switching it off delivers what was held back; same seed, same outcome.
- Normal tier, alone: walking, sprinting, jumping, crouching, going prone and vaulting give the same states as with no latency, and not one correction.
- Normal tier: no key press lost; the measured ping and loss reflect the simulator.
- Degraded tier: no jump or stance key lost; the predicted character never ends far from the server's.
- A wrong prediction is corrected: contact with a moving player, a refused vault, values changed while moving. The drawn position never jumps below the snap distance and jumps above it.
- A placement by the server is applied at once and leaves no offset behind.
- The server repeating held keys for lack of an intent does not leave the client permanently off.
- Silence of the server: prediction stops after the limit and resumes cleanly.
- Other players: drawn positions are continuous under loss and irregular arrival; the delay grows and shrinks within its bounds; extrapolation stops at its limit; a large gap moves the player at once.
- Two predicted players walking into each other never end inside one another on the server.
- A 3a-version client is refused.
- The step 2 behaviour tests and the step 3a raid tests keep passing.

## Benchmarks

- Replaying 20 steps of one character among 15 others, the cost of a correction at a ping of 300 ms.
- The server step benchmark must not regress with the larger snapshot.

## Risks

- Contact between moving players is the delicate part. Report every case that behaves badly instead of hiding it.
- A prediction that is almost right is worse than one that is wrong: tiny differences between client and server (order of stepping, floating point, a value applied one step apart) show as constant small corrections. The zero-correction test alone on the normal tier is the guard; do not loosen its tolerance to make it pass.
- Changing the client's pace must not be felt, and must not fight the fixed-step clock's protection against stalls (at most 8 steps replayed in a frame).
- The adaptive delay can oscillate. If it does, say so and propose a fixed delay to the owner rather than tuning it blindly.
- This is a large step. If it does not fit one conversation, stop at a point where the checks are green and tell the owner what remains.

## Owner check

1. Alone, simulator off: everything behaves as in step 3a.
2. Alone, simulator at 150 ms: walk, sprint, jump, crouch, vault. The character answers as before and the panel shows no correction.
3. Press F3 while walking: no jump of the picture.
4. F4 and the free camera: the ghost follows the character a moment late and joins it when it stops.
5. A server and two clients at 150 ms: each sees the other move fluidly, change stance and look around.
6. Loss raised to 10 % in the file: the other player stays readable, small hitches accepted; no jump and no lost crouch on the local side.
7. Walk into each other at 150 ms: a still player stops the other dead; two moving players may give a small jolt, nobody passes through anybody.
8. F2 at 150 ms: a clean move to the start point, no glide.
9. Change the walking speed in the file: both clients change together, with no lasting shake.
10. Close the server: the character stops after a second, then the loss of connection is shown. Nothing crashes.

## Out of scope

Shooting and lag compensation (step 4), delta compression and sending less often than every step, encryption, player identification, filtering by perception, automatic reconnection, a clean server stop, graphs in the debug panel, body and animation.
