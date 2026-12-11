# Patina Engine

Patina is a general-purpose Rust game engine for Windows, macOS, Linux and the web, with Patina Studio as its desktop editor. 2D is the current focus — with strong pixel-art support — and early 3D rendering is already in tree, with full 3D support coming after 2D and Studio are complete. The same scene, script and game code can run on desktop or in a browser using WebGPU, with a WebGL2 fallback.

![The Meadowbrook scene open in Patina Studio, with a tile brush selected and its script alongside the map](docs/screenshots/patina-studio-files-map.png)

In Studio you can paint tilemaps, import sprites, edit prefabs, attach dialogue and play the result. The 2D runtime includes fixed-tick collision, area streaming, positional audio, weather, particles and sprite lighting. The examples include a playable overworld, an animated gatehouse and a menu that switches language during play.

## Download Patina Studio

Preview 1 includes Studio, the engine SDK, project tools and a starter scene for Windows x86-64, macOS Apple Silicon and Linux x86-64. Each archive has a matching SHA-256 checksum. [Download preview 1](https://github.com/mclol0/Patina-Engine/releases/tag/v0.1.0-preview.1)

## Run from source

Install Rust 1.95 or later. On Ubuntu or Debian, install the desktop build libraries first.

```sh
sudo apt-get install pkg-config libx11-dev libxi-dev libxcursor-dev libxrandr-dev libxkbcommon-dev libwayland-dev libasound2-dev libudev-dev
```

Run the overworld or open its editor.

```sh
cargo run -p engine --example overworld
cargo run -p engine_editor --bin patina-studio
```

To play the example in a browser, start the local web server and open the address it prints.

```sh
rustup target add wasm32-unknown-unknown
cargo xtask web-serve --example overworld --release
```

## Project guides

- Build, use and verify the combined Studio and SDK download. [Distribution guide](tools/distribution/README.md)
- Choose runtime crates and features, or inspect the frame lifecycle. [Architecture](ARCHITECTURE.md)
- Import PNG, native Aseprite, and layered PSD sprites with hitboxes, particles, audio and unified export. [Sprite import & export](docs/sprite-import.md)
- Rig 2D skeletal characters (FK, 2-bone IK, skinning, sprite swaps) and sculpt 2D spline terrain. [2D rigging](docs/rig2d.md) · [Spline terrain](docs/spline-terrain.md)
- Build co-op, rollback, lockstep, or dedicated-server multiplayer over native QUIC TLS 1.3 and a WebSocket fallback. Browser players join a dedicated server over WebTransport, or over the WebSocket fallback when UDP is dropped; verified on loopback in Chromium and Firefox. [Networking](docs/networking.md)
- Automate tile and property edits with the local MCP server. [Command interface](docs/adr/0012-local-scene-command-transport.md)
- Capture a local Rust panic and replay the last completed fixed tick. [Crash replay](docs/crash-replay.md)
- Author translated menus, map labels and dialogue. [Localization](docs/LOCALIZATION.md)
- See supported platforms, test coverage and measured web download sizes. [Status](STATUS.md)
- Follow active development and contribute. [Roadmap](TODO.md) · [Contributor guide](CONTRIBUTING.md)

Patina is available under either the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE).
