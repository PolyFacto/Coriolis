# Coriolis

A purpose-built engine for a first-person extraction shooter, written in Rust.

The project is at its very beginning: the workspace, conventions, documentation and CI exist, the engine does not yet.

## Layout

- `crates/coriolis_core`: foundation shared by every program.
- `crates/coriolis_sim`: headless simulation toolkit shared by the client and the dedicated server.
- `crates/coriolis_client`: the client.
- `crates/coriolis_server`: the authoritative dedicated server.
- `docs/decisions.md`: log of structural decisions and their reasons.
- `docs/roadmap.md`: build order and status.
- `docs/domains/`: requirements and decisions for each engine domain.

## Building

```sh
cargo run -p coriolis_client
cargo run -p coriolis_server
cargo test --workspace
```

## License

No license is granted. The source is public for transparency and CI only; all rights are reserved.
