# Audio

3D audio, sound propagation and voice chat.

## Requirements

- Players must tell precisely where a sound comes from: upstairs, left, right, behind a wall. This is a known weakness of comparable games and a priority here.
- Precise and performant.
- Proximity voice chat.

## Decisions

- Steam Audio provides propagation, occlusion and binaural rendering; the mixer around it is ours.
- Occlusion by surface type and reverberation from room shape are computed automatically. Manual volumes can be placed where more precision is wanted.
- Holes in walls, broken glass and open doors change what is heard.
- Sound takes time to travel: a distant shot is heard after it is seen, and a player killed at long range never hears it.
- Voice chat uses Opus, travels over our own network, and is spatialised and occluded like any world sound. The server relays voice only to those in range.
- Game sounds come from purchased libraries, which cannot be committed to this public repository; sample scenes use self-made or freely licensed sounds.

## Open questions

- Mixer design and voice limits.
- Gunshot tails depending on the environment (indoor, outdoor).
- CPU budget for real-time propagation on the client.
- Bindings to use for Steam Audio and Opus, confirmed when the module is built.

## Status

Not started. Requirements and decisions above were gathered on 2026-12-17; a detailed plan is validated with the owner before any code.
