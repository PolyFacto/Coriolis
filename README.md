# Coriolis

A purpose-built engine for a first-person extraction shooter, written in Rust.

The project is at its very beginning: a dedicated server simulates first-person characters on a code-generated test ground, and clients join it to walk around and see each other. See `docs/roadmap.md` for what comes next.

## Layout

- `crates/coriolis_core`: foundation shared by every program.
- `crates/coriolis_sim`: headless simulation toolkit shared by the client and the dedicated server.
- `crates/coriolis_physics`: collision queries against the scenery and between characters, the only crate that uses Rapier.
- `crates/coriolis_net`: the network protocol and both ends of a connection.
- `crates/coriolis_render`: Vulkan renderer; its shaders are in `crates/coriolis_render/shaders`.
- `crates/coriolis_geometry`: cuts meshes into the clusters the renderer draws.
- `crates/coriolis_import`: asset import, as a library and as the command-line program that imports a whole content folder.
- `crates/coriolis_samples`: code-generated sample scenes that exercise the engine.
- `crates/coriolis_client`: the client.
- `crates/coriolis_server`: the authoritative server, as a library and as the dedicated program.
- `data/`: tuning values and settings. Movement values are reloaded by the running server when the file is saved, and sent to its clients.
- `content/`: sample models as exported from Blender, and the maps that place them on the sample scenes. `imported/` is the cache of converted assets, rebuilt by itself.
- `docs/decisions.md`: log of structural decisions and their reasons.
- `docs/roadmap.md`: build order and status.
- `docs/domains/`: requirements and decisions for each engine domain.
- `docs/reports/`: reference flight reports of the renderer, one per rendering step.

## Building

Building needs the Rust toolchain named in `rust-toolchain.toml` and the `slangc` shader compiler, which ships with the Vulkan SDK (1.4.370 at the time of writing). `slangc` is found through the `SLANGC` environment variable, then the `VULKAN_SDK` one, then the `PATH`. Running the client needs a graphics card and driver that support Vulkan 1.3.

```sh
cargo run --release -p coriolis_client
cargo run --release -p coriolis_server
cargo run --release -p coriolis_client -- --connect 127.0.0.1:27015
cargo run --release -p coriolis_client -- --scene district
cargo run --release -p coriolis_client -- --replay data/flights/district.ron
cargo run --release -p coriolis_import
cargo test --workspace
cargo bench --workspace
```

The client alone plays on a server it runs inside itself. To play together, start the dedicated server, then one client per player with `--connect` and the server's address; the port is in `data/server.ron`. Such a server is neither encrypted nor authenticated: keep it on one PC or a local network.

There are two sample scenes, `test_ground` and `district`. A server simulates the one named by `scene` in `data/server.ron` and its clients load the same; `--scene` chooses it for a client that plays alone. `--replay` flies the camera along a recorded flight, writes what drawing it took to `reports/` and closes; F5 records what is seen as a flight, on foot or from the free camera (F1), and F5 again writes it.

A model exported from Blender as glTF into `content/` and named by a file of `content/maps/<scene>/` appears in the running client, and again each time it is exported; `docs/domains/editor.md` has the export settings and the format of a placed object. `coriolis_import` imports the whole content folder without starting the client and lists what is wrong with it.

Run the programs from the root of the repository: they read their files from `data/` and `content/` there, and fall back on the values they were built with when a data file cannot be read.

## License

No license is granted. The source is public for transparency and CI only; all rights are reserved.
