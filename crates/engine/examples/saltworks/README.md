# Saltworks

Run `cargo run -p engine --features materials --example saltworks`. To run in a browser, use `cargo xtask web-serve --example saltworks --release`.

Walk along the quay with the arrow keys. Press **1** to displace the reflected pilings, **2** for a heat shimmer over the warehouses, **3** for a steady damage tint, or **0** to see the original pixel art. **Space** freezes or resumes the displacement phase.

The three effects are game-side WGSL hooks in `testdata/materials/`. Saltworks loads and warms all three before selecting a pass. The build count stays at three as you switch effects. On desktop, editing a watched definition or shader rebuilds the affected program. A malformed edit leaves the last valid program visible and reports the source error. The web version embeds the same authored files.

To work with a copy of the shaders, pass its directory after the argument separator, for example `cargo run -p engine --features materials --example saltworks -- my-materials`.

![Saltworks showing the reflected wharf under its water material](../../../../docs/screenshots/saltworks.png)

The Chromium pixel test compares original, water, heat and damage on the actual canvas. Build the web example, set `PATINA_PLAYWRIGHT_ROOT` to a Playwright package directory, and run `node tools/material_verify/saltworks.mjs target/web-dist/saltworks webgpu` and again with `webgl2`. Set `PATINA_SOFTWARE_GPU=1` to run using Chromium software adapters.

The Linux live-edit test copies the shaders to a temporary directory, applies a valid edit, introduces a WGSL error, and corrects it. It checks the reported line and each displayed pixel on the native surface. After building the debug example, run `xvfb-run -a --server-args='-screen 0 800x390x24' python3 tools/material_verify/reload.py` with Vulkan, ffmpeg and XTest installed.
