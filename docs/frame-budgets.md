# Measuring a World2d frame

The diagnostic builds of Navigation Town, Town Day, Dynamics Depot and Echo Quarry publish a JSON report after 125 presented frames. Each game exercises its normal window, update schedule and renderer. Ordinary game builds keep profiling disabled.

## Reproduce a capture

From the repository root, build and run the scene you want to measure. This example captures the 200-agent towpath scene on a Linux desktop.

```sh
cargo build --locked -p engine --features nav,profiling --example navigation_town
python3 tools/performance_verify/native.py target/debug/examples/navigation_town target/performance-proof
```

Build the same scene for a browser with `cargo xtask web-build --example navigation_town --profile-frames`. The Chromium runner accepts the output directory and either `webgpu` or `webgl2`. Set `PATINA_PLAYWRIGHT_ROOT` to the directory containing the pinned Playwright installation. The hosted workflow defines the dependency versions, browser environment and exact commands used for each scene. [Workflow](../.github/workflows/performance-2d.yml)

## Read a report

- CPU frame timing covers work performed by the engine during the last 60 completed frames. Each system has a stage, slot, call count and distribution across its active frames. An absent required system, omitted measurements or a p95 beyond its platform limit fails the capture.
- GPU timestamps bracket the work in the main World2d command encoder when the adapter supports timestamp queries. The report includes the latest measurement and the p95 of up to 60 completed asynchronous samples. WebGL2 reports this field as null.
- The report includes draw calls, submitted sprites and UI quads. The sprite-area estimate divides the transformed area of submitted RGBA source rectangles by logical viewport area. Clipping, alpha coverage and individual fragment invocations are outside that estimate.
- Memory figures count unique submitted RGBA source bytes, cached RGBA scene targets, proxy occlusion textures and resident decoded audio when available. Driver allocations and total process memory require separate tools.

The desktop limits are 16.667 ms for CPU and GPU frames and 6 ms per required system. The Chromium CPU limits are 33.334 ms per frame and 9 ms per required system. The software WebGPU limit is 66.667 ms per GPU frame. A regression test deliberately slows a required system and checks that its name appears in the breach report. The hosted workflow archives the complete measurements, including browser version and adapter identity. [Machine profiles](../testdata/budgets/platforms.json)

## Local measurements

Linux llvmpipe ran the native Vulkan scenes. Chromium used Dawn SwiftShader for WebGPU and ANGLE on Mesa for WebGL2. Each table entry is a p95 in milliseconds.

| Game | Desktop CPU | Desktop GPU | WebGPU CPU | WebGPU GPU | WebGL2 CPU |
|---|---:|---:|---:|---:|---:|
| Navigation Town | 3.222 | 2.614 | 6.100 | 31.020 | 1.700 |
| Town Day | 2.508 | 1.479 | 0.800 | 10.143 | 1.000 |
| Dynamics Depot | 0.778 | 0.598 | 0.800 | 8.896 | 0.900 |
| Echo Quarry | 0.615 | 0.470 | 0.700 | 10.217 | 2.300 |

These software-adapter measurements provide a repeatable regression baseline. Representative desktop and physical mobile timing remain separate acceptance gates.
