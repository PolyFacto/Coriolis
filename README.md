# Coriolis

A purpose-built engine for a first-person extraction shooter, written in Rust.

The project is at its very beginning: the client opens a window on a code-generated test ground that a first-person character can walk, with a free camera to look at it from outside. See `docs/roadmap.md` for what comes next.

## Layout

- `crates/coriolis_core`: foundation shared by every program.
- `crates/coriolis_sim`: headless simulation toolkit shared by the client and the dedicated server.
- `crates/coriolis_physics`: collision queries against the scenery, the only crate that uses Rapier.
- `crates/coriolis_render`: Vulkan renderer; its shaders are in `crates/coriolis_render/shaders`.
- `crates/coriolis_samples`: code-generated sample scenes that exercise the engine.
- `crates/coriolis_client`: the client.
- `crates/coriolis_server`: the authoritative dedicated server.
- `data/`: tuning values, reloaded by the running client when a file is saved.
- `docs/decisions.md`: log of structural decisions and their reasons.
- `docs/roadmap.md`: build order and status.
- `docs/domains/`: requirements and decisions for each engine domain.

## Building

Building needs the Rust toolchain named in `rust-toolchain.toml` and the `slangc` shader compiler, which ships with the Vulkan SDK (1.4.370 at the time of writing). `slangc` is found through the `SLANGC` environment variable, then the `VULKAN_SDK` one, then the `PATH`. Running the client needs a graphics card and driver that support Vulkan 1.3.

```sh
cargo run -p coriolis_client
cargo run -p coriolis_server
cargo test --workspace
cargo bench -p coriolis_sim
```

Run the client from the root of the repository: it reads its tuning files from `data/` there, and falls back on the values it was built with when it cannot.

## License

No license is granted. The source is public for transparency and CI only; all rights are reserved.
