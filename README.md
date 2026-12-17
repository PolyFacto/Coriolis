# Coriolis

A purpose-built engine for a first-person extraction shooter, written in Rust.

The project is at its very beginning: the client opens a window on a code-generated test ground that a free camera can fly through. See `docs/roadmap.md` for what comes next.

## Layout

- `crates/coriolis_core`: foundation shared by every program.
- `crates/coriolis_sim`: headless simulation toolkit shared by the client and the dedicated server.
- `crates/coriolis_render`: Vulkan renderer; its shaders are in `crates/coriolis_render/shaders`.
- `crates/coriolis_samples`: code-generated sample scenes that exercise the engine.
- `crates/coriolis_client`: the client.
- `crates/coriolis_server`: the authoritative dedicated server.
- `docs/decisions.md`: log of structural decisions and their reasons.
- `docs/roadmap.md`: build order and status.
- `docs/domains/`: requirements and decisions for each engine domain.

## Building

Building needs the Rust toolchain named in `rust-toolchain.toml` and the `slangc` shader compiler, which ships with the Vulkan SDK (1.4.370 at the time of writing). `slangc` is found through the `SLANGC` environment variable, then the `VULKAN_SDK` one, then the `PATH`. Running the client needs a graphics card and driver that support Vulkan 1.3.

```sh
cargo run -p coriolis_client
cargo run -p coriolis_server
cargo test --workspace
```

## License

No license is granted. The source is public for transparency and CI only; all rights are reserved.
