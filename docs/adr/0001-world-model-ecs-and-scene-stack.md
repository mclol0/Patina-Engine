# ADR-0001: World Model — `hecs` ECS, Typed Resources, and Scene Stack

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

The engine needs an ergonomic world and application model supporting:
1. Hundreds to thousands of dynamic world objects (animated sprites, tile entities, particles, followers, triggers) at 60 fps in mid-range mobile browsers.
2. Clean game-state transitions such as `Overworld → Battle → Pause Menu` where underlying scenes can pause simulation while remaining resident in memory (push/pop stack).
3. Fast compile times, small `.wasm` binary size (<5 MB Brotli budget), Rust 2024 stable compatibility, and permissive licensing (`MIT` / `Apache-2.0`).

The three candidates evaluated were:
1. **Standalone `bevy_ecs`:** Powerful parallel scheduler and change detection, but pulls in a large dependency tree (`bevy_tasks`, `bevy_utils`, `bevy_ptr`, heavy proc-macros), significantly increases `.wasm` size (~400–700 KB before game code) and clean compile time, and couples API ergonomics to Bevy's frequent minor-version churn.
2. **`hecs` + lightweight engine `Resources`, `Events<T>`, `Schedule`, and `SceneStack`:** `hecs` provides fast archetypal entity-component storage in ~2,500 lines of pure Rust (`MIT OR Apache-2.0`), compiles in under a second, adds <40 KB to `.wasm`, and works identically on single-threaded `wasm32-unknown-unknown` and native desktop.
3. **Pure OOP / ad-hoc trait scene trees:** Simple for tiny demos, but leads to borrow-checker friction and cache-hostile pointer chasing once sprites, animations, colliders, followers, and debug inspectors interact.

## Decision

We adopt **`hecs`** wrapped in `engine_ecs`, paired with `engine_core`'s:
- **`Resources`:** Type-indexed singleton store (`TypeId -> Box<dyn Any>`) for shared subsystems (`Time`, `Input`, `ActionMap`, `AssetServer`, `Audio`, `Camera2d`, `WsClient`).
- **`Events<T>`:** Double-buffered frame event queues so producers and consumers never fight over mutable borrows and events survive one full frame boundary cleanly.
- **`Schedule`:** Deterministic single-threaded stage runner (`Startup`, `PreUpdate`, `FixedUpdate`, `Update`, `PostUpdate`, `Render`, `Last`) with a configurable fixed-timestep accumulator (`60 Hz` default) and interpolation `alpha`. Single-threaded scheduling avoids `SharedArrayBuffer` / COOP+COEP header lock-in on mobile web hosts while easily saturating >10,000 entities per frame in Rust.
- **`SceneStack`:** Explicit stack of `Box<dyn Scene>` states (`push`, `pop`, `replace`) with `on_enter`, `on_pause`, `on_resume`, `on_exit`, `fixed_update`, and `update` lifecycle hooks. Each scene may use the shared `World` (tagging scene-owned entities for automatic cleanup on pop) or hold scene-local state.

## Consequences

- **Positive:** Tiny `.wasm` footprint, sub-second incremental compiles, zero WebAssembly threading/CORS headaches, effortless ECS entity inspection in `engine_debug`, and natural `Overworld → Battle → Menu` push/pop flows.
- **Negative / Trade-off:** Systems take explicit `&mut World` and `&mut Resources` (or context structs) rather than magic multi-parameter function injection; this keeps compiler errors straightforward and avoids proc-macro bloat.
