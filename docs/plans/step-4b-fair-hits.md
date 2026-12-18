# Step 4b — Fair hits despite latency

Hand-off for the coding conversation that builds step 4b. Prepared with the owner on 2026-12-17, together with step 4a and before 4a was played. Read `CLAUDE.md`, `docs/roadmap.md`, `docs/plans/step-4a-shooting.md` and this file. Then go through the section "Settled with the owner" with the owner again, because playing 4a may have changed a choice, and ask for an explicit go-ahead before writing code.

Step 4a made shooting work on a perfect connection: the server simulates bullets and the client draws what it is told. This step makes hits fair on a real connection and makes what the shooter sees immediate.

## Deliverable

- Lag compensation: the server judges a shot against the characters where the shooter saw them, up to a ceiling.
- The shooter's tracer and impacts appear at once, whatever the ping; the server confirms what counts.
- Figures and drawings that let the owner see whether what is seen is what counts.

## Settled with the owner on 2026-12-17

Every number below is a starting value that goes in a data file, not in code.

### The shooter hits what they see

- A player sees the others where they were a moment earlier: the ping, the display delay of the other players (50 ms) and the reserve of intents (about 50 ms). At a ping of 150 ms that is about 250 ms, 1.6 m for a sprinting character.
- The server goes back in time and judges a shot against the characters where the shooter saw them. The bullet then flies in the shooter's time: when the tracer reaches the head the shooter sees, it is a hit on the head. A shooter leads a running target for the bullet's flight time only, never for the ping.
- The price, accepted by the owner as what every online shooter pays: a victim can be hit just after reaching cover on their own screen.
- Ceiling: the server goes back at most 250 ms (`max_rewind` in `data/server.ron`). It covers shooters up to the normal tier of 150 ms. Beyond it the surplus is the shooter's to compensate: a bad connection costs the one who has it. The owner tunes the value by playing both sides with the simulator.
- The client only says which moment it was displaying. The server checks that claim against the connection it measures and bounds it; a client cannot ask for an arbitrary rewind.
- Only characters are rewound. Scenery does not move today; doors and holes in partitions will raise the question in their own steps.
- Rejected: no compensation at all (every shooter leads by their ping; shots pass through running targets from 60 to 80 ms), and drawing the other players in the present by guessing their movement (shooting at a ghost at every change of direction).

### Reducing the delay itself, after this step

Recorded as objectives, not built here:

- For a player at a ping of 40 ms the total delay is about 140 ms, of which 100 ms are our own safety margins (display delay and reserve of intents), sized for a sick connection. On a good connection they should tighten by themselves towards 30 to 40 ms. To be done right after this step, once shooting exists to measure the effect.
- A faster simulation (120 steps per second) halves those margins, at the price of a more expensive server; the rate is already a parameter to benchmark.
- A ping limit to enter a raid and servers per region belong to matchmaking, outside the engine; written down as a requirement.

### Everything visible is immediate

The owner wants shooting to feel very reactive.

- At once, without waiting for the server: the shooter's tracer, the impact on scenery, and the impact mark on a character when the tracer reaches it where it is drawn.
- Confirmed by the server only: the "hit counted" mark in the middle of the screen, damage, life and death.
- Because the server judges against what the shooter saw, client and server compute the same thing and must agree almost always on the normal tier.
- Accepted by the owner: rarely, an impact is shown on a character and the server does not count it (the target was killed or placed in the meantime, the ping exceeds the ceiling, heavy loss). It is only a picture: no damage, no "hit counted" mark. The reverse must not happen silently: a hit the server counts is always real.
- A setting in `data/client.ron` switches impacts on characters between "at once" (default) and "only once the server confirms", so the owner compares the two by playing. The two signals stay visually distinct: the impact where the character was hit, the confirmation in the middle of the screen.
- The tracers of the other players are seen with the same delay as their movement, so they leave from the player as drawn.

### What the owner sees

Debug panel, in addition to step 4a:

- For the last shot, the delay the server compensated, in milliseconds, and whether the ceiling cut it.
- Two counters: impacts on characters the client announced and the server refused, and hits the server counted that the client had not announced.

With F4, in addition to the existing ghosts:

- At each counted hit, the target where the server judged it, kept a few seconds. If it coincides with what was aimed at, compensation is right.
- The path of each of the local player's bullets as the server really simulated it, in another colour than the tracer, to its end point, kept a few seconds. Asked for by the owner.
- Both are only sent while the server allows development requests, never in a real raid.

### Dependencies

None is added.

## Technical choices

- **Record of past states on the server.** In `coriolis_sim`, headless, tested and benchmarked: for each character, the states of the last steps, enough for `max_rewind` plus a margin. A placement by the server (start point, death, fall out of the scene) is a break that is never blended across, and a hit on a state from before a break is refused. This is the separate record that `docs/domains/core.md` announces; `PredictionHistory` stays what it is.
- **One blending function.** The state of a character at a moment between two steps must be computed by the same code on the client, which draws it, and on the server, which rewinds it. Move the blend of two character states out of the client's `remote.rs` into `coriolis_sim` and use it on both sides; do not write a second one.
- **What the client declares.** With each intent, the server time at which it was displaying the other characters during that step. The server computes the rewind as the step at which it applies the intent minus that time, refuses what is impossible (a time in the future), and bounds the rest by `max_rewind` and by what the measured ping, the largest display delay and the intent queue can explain.
- **A projectile keeps its rewind.** The rewind is fixed when the shot is fired. At every step of its flight the projectile is tested against the scenery as it is and against the other characters as they were that much earlier. This is what the shooter's client sees: its own bullet advancing among characters drawn late by a delay that hardly changes during the flight. The adaptive display delay can move a little meanwhile; that difference is accepted and shows in the counters.
- **Prediction of the weapon.** The weapon state of step 4a, zeroing setting included, joins what the client predicts and reconciles, with the same shared function. A replay after a correction must not fire again what was already shown: tracers and impacts are created once per shot number.
- **The shooter's own bullets on the client.** Simulated locally with the shared projectile function from the predicted muzzle point, against the scenery and against the hit zones of the other characters where they are drawn. The server's shot and hit events for those shots are matched by shot number: they feed the confirmation mark, the counters and the F4 drawings, and do not draw a second tracer.
- **Shots of the others.** A shot event carries its server step; the client plays it at its display time, so the tracer leaves from the shooter as drawn.
- **Protocol version 4.** The displayed time in intents; the compensated delay in the confirmation of the shooter's shots; behind the development-request setting, the judged placement of the victim and the start values and end point of the server's projectile.
- **Data files.** `max_rewind` in `data/server.ron`; the immediate-impact switch and how long the F4 drawings stay in `data/client.ron`.

## Open question to settle with the owner in this step

Spread and prediction pull in opposite directions. If the client can compute the deviation of a shot in advance, its tracer is exact, but a cheat can compensate the deviation before firing. If only the server knows it, a cheat cannot, but the tracer shown at once follows the axis and the real bullet deviates. Spread is zero today, so nothing shows yet. The same choice will apply to recoil, which the owner wants computed by the server. Explain both sides to the owner and record the decision; until then the client predicts along the axis and step 4a's server-drawn deviation stays.

## Build order

1. Record of past character states and the shared blending function in `coriolis_sim`, with tests and a benchmark; the client's smoothing switched to the shared function.
2. Protocol version 4; the displayed time declared, checked and bounded.
3. Projectiles tested against rewound characters; the ceiling.
4. Prediction of the weapon state and of the shooter's own bullets; immediate tracers and impacts; the switch.
5. Confirmations matched by shot number; counters; compensated delay in the panel.
6. F4: judged target and server path.
7. Tier tests end to end, then `max_rewind` settled against them.

Update the domain files, `docs/decisions.md` for anything decided while coding, and the roadmap in the same change as the code.

## Headless tests

All through the bad-connection simulator with a fixed seed, on a clock the tests control, as in step 3b.

- Normal tier (150 ms, ±20 ms, 2 % loss): a shot aimed at a sprinting target, led for the flight time only, hits the zone aimed at; client and server agree on every hit over a long run, in each zone and at 25, 50 and 100 m.
- The same shots with no latency give the same hits: compensation changes nothing on a perfect connection.
- Degraded tier (300 ms, ±50 ms, 10 % loss): nothing breaks, no shot is lost and none counts twice; the counters report the disagreements instead of hiding them.
- Beyond the ceiling the server rewinds no further than `max_rewind`.
- Integrity: a displayed time in the future, far in the past, or beyond what the connection explains is refused or bounded; the rate of fire still holds.
- A target killed or placed while a bullet flies is not hit through its past states.
- A correction of the local character while firing shows no shot twice and loses none.
- The switch: with impacts "only once confirmed", no impact on a character is shown before the server's answer.
- The record of past states: blending between steps, the break at a placement, memory bounded.
- The smoothing tests of step 3b pass unchanged on the shared blending function.
- A step 4a client is refused.
- Every test of the previous steps keeps passing.

## Benchmarks

- Rewinding 16 characters for one projectile step.
- One step of a full server with 16 players firing in automatic, with compensation; compare with step 4a.

## Risks

- "Almost fair" is worse than visibly wrong. The agreement test on the normal tier is the guard; do not loosen it to make it pass.
- The estimate of the server's time on the client was built for drawing. Judging hits with it is a stricter use: report any bias it turns out to have.
- Rewinding makes hits possible on players who reached cover; the ceiling and the plausibility bound are what limit abuse. Report what a client could still gain by lying about its displayed time.
- Moving the blending function must not change what step 3b draws.
- This is a large step. If it does not fit one conversation, stop at a point where the checks are green and tell the owner what remains.

## Owner check

1. Alone, simulator off: everything behaves as in step 4a.
2. Alone, simulator at 150 ms: the tracer leaves at the click, as it does with the simulator off.
3. Shoot the sprinting target at 150 ms, aiming for the flight time only: the hits count, and both counters stay at zero.
4. F4: the judged target coincides with what was aimed at; the server's path lies on the tracer.
5. The switch in `data/client.ron`: compare impacts at once and impacts once confirmed, at several pings.
6. Simulator at 400 ms: shots aimed straight at the sprinting target start to miss, and the panel says the ceiling cut the delay.
7. A server and two clients, one at 150 ms: play the shooter, then the victim running behind the wall of the room, and tune `max_rewind`.
8. Loss raised to 10 %: no shot lost or doubled; nothing crashes.

## Out of scope

Tightening the display delay and the reserve of intents on a good connection (recorded as the next objective), a ping limit to enter a raid, rewinding anything but characters, recoil, penetration, rockets, sound, real effects.
