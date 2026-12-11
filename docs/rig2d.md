# 2D Skeletal Bones, Linear-Blend Skinning, Analytic 2-Bone IK & Sprite Swapping

Patina provides deterministic 2D skeletal rigging (`engine_core::rig2d` / `Rig2dConfig`) shared across Rust gameplay, Patina Studio, MCP stdio authoring, and exported Web/Desktop builds with zero WebGL2 storage-buffer dependencies.

## Features

- **Topologically ordered 2D bone hierarchies (`Bone2d`):** up to 64 bones per rig with acyclic parent validation (`parent < index`), local TRS rest pose, and fixed-width 2×3 affine forward kinematics (`Affine2d`).
- **Analytic 2-bone IK (`IkConstraint2d`):** law-of-cosines `root -> mid -> tip` solver with configurable bend sign (`bend_positive`), FK-to-IK blend `weight` (`0.0..=1.0`), clamped reach bounds (zero NaN on unreachable or folded targets), and descendant FK refresh.
- **4-bone linear-blend mesh skinning (`SkinMesh2d`):** indexed 2D triangle meshes weighted up to 4 bones per vertex (`world_matrix * inv_bind_matrix`), submitted through `World2d`'s `ObliqueMesh2d` pass with exact pixel-aligned `(Y, H)` depth ordering on WebGPU, WebGL2, Mesa Vulkan, and Mesa GL.
- **Live sprite swapping (`RigSlot2d` / `SpriteAttachment2d`):** named bone slots with multiple image/sub-rect/tint variants switched at runtime (`set_slot_variant`), by keyframed clip `slot_tracks`, or via Studio/MCP edits.
- **Fixed-tick keyframed clips (`RigClip2d`):** deterministic bone TRS interpolation, IK target/weight curves, stepped slot-swap keys, and fixed-width IEEE-754 SHA-256 pose digests (`RigPose2d::canonical_digest`) identical on 64-bit native and `wasm32-wasip1`.

## Authoring in Studio & MCP

- **Reflection:** `engine.rig_2d` is registered in `ComponentRegistry::with_engine_defaults()` with validated JSON schema (`rig2d.schema.json`). Discover via `docs_search("skeletal rig")` and `schema_describe({"component":"engine.rig_2d"})`, spawn via `entity.spawn`, edit bones/IK/slots/meshes via `transaction_apply`, and undo/redo cleanly.
- **Patina Studio:** `View → Rig gizmos` draws skinned mesh fills/wireframes, active sprite-swap quads, bone shafts/joints, and magenta 2-bone IK target reticles in both Edit and Play-In-Editor (`F5`) modes, advancing clips at 60 Hz without mutating the authored scene.
- **MCP debugger & export:** `debug_session` advances rig clips, hashes rig poses into `state_digest` for `debug_pins` `verify_replay`, and renders bones, IK reticles, skinned meshes, and active slot attachments into `capture` PNGs. Unified `scene_export` bundles project-relative slot and skin PNGs into Web and desktop exports with `Rig2dPlugin` wired in `authored_scene`.

## Repeat the checks

```sh
cargo test --locked -p engine_core rig2d
CARGO_TARGET_WASM32_WASIP1_RUNNER=wasmtime cargo test --locked -p engine_core --target wasm32-wasip1 rig2d
cargo test --locked -p engine_scene rig2d
cargo test --locked -p engine_render rig2d
RUSTFLAGS="--cfg engine_gpu_tests" WGPU_BACKEND=vulkan PATINA_EXPECT_GPU_BACKEND=vulkan cargo test --locked -p engine_render --test rig2d_gpu -- --test-threads=1
RUSTFLAGS="--cfg engine_gpu_tests" WGPU_BACKEND=gl PATINA_EXPECT_GPU_BACKEND=gl cargo test --locked -p engine_render --test rig2d_gpu -- --test-threads=1
cargo test --locked -p engine_editor rig_gizmos
cargo test --locked -p engine_mcp --test stdio rig2d
cargo run --locked -p xtask -- web-build --release --example puppet_workshop
xvfb-run -a --server-args="-screen 0 1280x800x24" node tools/rig_verify/puppet.mjs target/web-dist/puppet_workshop webgpu
xvfb-run -a --server-args="-screen 0 1280x800x24" node tools/rig_verify/puppet.mjs target/web-dist/puppet_workshop webgl2
```
