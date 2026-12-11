# ADR-0013: Patina Modular Rust Graphics API — Modern Bindless/Compute Path & Broad/WebGL2 Fallback

- **Status:** Proposed (Design for review & reconciliation with parallel research before implementation)
- **Date:** 2026-12-11
- **Owner Directives:** Hub `#2310` & `#2311` (2026-12-10 ~21:29–21:30 EST)
- **Related ADRs:** [ADR-0002](0002-renderer-structure-pixel-perfect-and-3d-path.md) (amends §1 device negotiation & pass modularity when accepted), [ADR-0006](0006-look-stack.md), [ADR-0007](0007-lighting-v1.md), [ADR-0009](0009-camera-rig.md), [ADR-0010](0010-phase2-3d-pipeline.md)

---

## 1. Context & Problem Statement

Patina ships a verified 2D/2.5D pixel-perfect renderer (and an opt-in `mesh3d` 3D pipeline) built on `wgpu 30.0.2` and `naga 30.0.2`. Today, two structural limitations hold the renderer back as Patina scales toward richer 2D worlds, Studio authoring, and eventual full 3D:

1. **Modern desktop GPUs are artificially capped at a downlevel bindful ceiling.** In `crates/engine_render/src/gpu.rs:189–214`, `request_device()` currently requests `wgpu::Features::empty()` (except `TIMESTAMP_QUERY` behind `profiling`) and negotiates `wgpu::Limits::downlevel_defaults().using_resolution(available)` on native targets. Under `wgpu-types 30.0.2`, `downlevel_defaults()` sets `max_binding_array_elements_per_shader_stage = 0` and `max_immediate_size = 0`, preventing bindless texture/sampler heaps, non-uniform resource indexing, immediates (`var<immediate>`), multi-draw indirect, and compute-driven batching even on 2018–2026 Vulkan 1.3/1.4, Metal 3/4, and Direct3D 12 SM 6.6 GPUs.
2. **Pass orchestration is monolithic rather than modular.** `crates/engine_render/src/renderer.rs` (~1,500 lines) directly owns and sequences every pass (`SpriteBatcher`, `LitPass`, `ShadowPass`, `ParticlePass`, `LookPasses`, `PostTarget`, `CompositePass`, `UiPass`, `OverlayPass`, and `mesh3d`). Adding a new rendering technique, swapping a backend tier, or stripping an unused module currently requires touching central renderer code, and several modules still mix compile-time `#[cfg(target_arch = "wasm32")]` checks with runtime device capability checks.

### Non-Negotiable Requirements

Per Matthew's directives (`#2310`, `#2311`) and [`AGENTS.md`](../../AGENTS.md):

1. **Owned lean Rust graphics API over `wgpu` — zero hand-rolled drivers.** Patina owns its own memory-safe, lean Rust graphics API (`engine_gfx::v1`) sitting on `wgpu` as the portability layer (Vulkan + DX12 on Windows, Metal on macOS/iOS, Vulkan on Linux/Android, WebGPU primary and WebGL2 fallback in browsers). No raw Vulkan/Metal/DX12 FFI driver code and no console SDKs.
2. **Three-tier runtime path selection (Modern → Broad → Compat).** Newer hardware (~2018+ Vulkan 1.3/1.4, Metal 3/4, DX12 SM 6.6) gets the lean bindless, compute-first path. Older desktop hardware (~pre-2016–2018) and WebGPU Core get the classic `wgpu` path. WebGL2 / OpenGL ES 3.0 gets the zero-storage-buffer compatibility fallback. **The exact same game code and WGSL materials run across all paths**; runtime feature detection selects the active path — never GPU vendor/name string matching.
3. **Adaptability as a hard requirement:**
   - **Modular by design:** Backends, shader compilation, materials, lighting, particles, post-processing, 3D meshes, and debug overlays/capture are separate replaceable modules. Adding a backend or render feature must not rewrite the core API surface.
   - **Easy to update:** Versioned public surface (`engine_gfx::v1`, later `v2` side-by-side) with explicit deprecation windows and compatibility shims — no silent breaking changes.
   - **Easy to add and remove:** Features are opt-in Cargo features and lazy runtime modules. Unused modules contribute `+0 B` to Wasm bundles and allocate zero GPU pipelines or buffers. Removing any module must not break unrelated modules.
   - **Fail-safe capability reporting:** Every optional GPU capability resolves to `Supported`, `Fallback`, or a structured `Unsupported` answer — never a panic or silent visual corruption.
4. **2D-first and fallback-proven.** Existing 2D rendering, Studio, MCP, and M2–M6 3D GPU tests must stay green throughout. The fallback paths (`CompatWebGl2` and `BroadClassic`) must be proven on real targets **before** `ModernBindless` becomes the default anywhere.

---

## 2. Core API Surface (`engine_gfx::v1`)

We introduce a thin, ECS-free, game-agnostic crate **`crates/engine_gfx`** exporting a versioned public module **`engine_gfx::v1`**. `engine_render` sits directly above `engine_gfx::v1`, keeping all existing 2D/3D game-facing APIs (`Sprite`, `Camera2d`, `Tilemap`, `ParticleEmitter2d`, `SortingGroup`, `SpriteMask`, `RenderPlugin`, `mesh3d`) backwards-compatible.

### 2.1 Explicit Runtime Paths & Capability Negotiation

```rust
/// Selected strictly by runtime adapter feature/limit probing (never by GPU name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderPath {
    /// 2018+ native GPUs (Vulkan 1.3/1.4, Metal 3/4, DX12 SM 6.6) and future bindless WebGPU:
    /// persistent bindless texture/sampler arrays, non-uniform indexing, immediates,
    /// storage buffers, compute shaders, and optional indirect draws.
    ModernBindless,
    /// Pre-2018 native GPUs (Vulkan 1.1/1.2, older Metal/DX12) and W3C WebGPU Core today:
    /// classic per-batch bind groups / texture atlases, plus compute/storage/timestamps
    /// whenever the adapter advertises them.
    BroadClassic,
    /// WebGL2, OpenGL ES 3.0, and constrained desktop GL:
    /// zero storage buffers, zero compute shaders, Rgba8Unorm + Depth24PlusStencil8 targets,
    /// bounded uniform buffers, and queried max texture dimension (often 2048).
    CompatWebGl2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityStatus<T = ()> {
    Supported(T),
    Fallback {
        active_path: RenderPath,
        reason: &'static str,
    },
    Unsupported {
        capability: &'static str,
        reason: &'static str,
        hint: &'static str,
    },
}
```

- **Probing contract (`DeviceCapabilities::probe(&wgpu::Adapter)`):**
  - Evaluates `adapter.features()`, `adapter.limits()`, `adapter.get_downlevel_capabilities()`, and `adapter.get_info().backend`.
  - Records concrete fixed-width limits (`u32` texture/binding ceilings, `u64` max buffer size — pointer-width clean per `AGENTS.md` Rule #9).
  - Supports an explicit environment / settings override `PATINA_GFX_PATH=modern|broad|compat`:
    - Downgrading (`modern -> broad -> compat`) always succeeds so CI and developers can prove fallbacks on modern desktop hardware.
    - Requesting `modern` on an adapter lacking required bindless features returns a structured `GfxInitError::PathUnsupported` (fail-closed in tests, clean fallback when `strict: false`).
  - Exposes a serializable `CapabilityReport` (JSON-safe, fixed-width) readable by Patina Studio diagnostics, `patina-mcp` read-only inspection, and `engine_debug` local crash/pin bundles (`AGENTS.md` Rule #4).

### 2.2 Resource Binding Seam (`ResourceTable` / `BindlessHeap`)

Game systems and `RenderModule`s never manually build raw `wgpu::BindGroup` layouts for textures or samplers when using the shared material/sprite pipeline. Instead, `engine_gfx::v1` exposes a single typed handle & table seam:

```rust
/// Generational fixed-width GPU texture slot (pointer-width clean across 32-bit Wasm & 64-bit native).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureSlot {
    pub index: u32,
    pub generation: u32,
}
```

- **Under `ModernBindless`:** `ResourceTable` owns one persistent, partially-bound texture `binding_array<texture_2d<f32>>` (bounded by queried `min(max_binding_array_elements_per_shader_stage, 16_384)`) plus a compact immutable sampler array (Nearest, Linear, Clamp, Repeat). Sprite, tile, particle, and material draws pass `TextureSlot.index` via per-instance data or `var<immediate>` — collapsing texture-change batch breaks into single instanced or multi-draw indirect submissions.
- **Under `BroadClassic` & `CompatWebGl2`:** `ResourceTable` transparently maps `TextureSlot` to cached classic `wgpu::BindGroup` entries (LRU-evicted on texture unload) and sorts/batches draws by texture slot. **Callers submit the exact same `DrawItem` / `MaterialInstance` structs on all three paths.**

### 2.3 Modular Frame Graph & Replaceable `RenderModule`s

Instead of hard-coding every pass inside one `Renderer` struct, `engine_gfx::v1::FrameGraph` executes registered modules across ordered phase slots that preserve Patina's existing `ADR-0002` / `ADR-0006` / `ADR-0007` / `ADR-0010` phase order:

`Prepass` → `Opaque3d` → `World2d` → `LightingAndGrade` → `Post` → `CompositeUpscale` → `Ui` → `DebugOverlay`

```rust
pub trait RenderModule: Send + Sync {
    /// Stable module identifier (e.g. `"patina.world2d.sprites"`, `"patina.particles.2d"`).
    fn id(&self) -> &'static str;
    /// Phase slot where this module executes.
    fn phase(&self) -> RenderPhase;
    /// Ordering priority inside the phase (deterministic tie-break by `id()`).
    fn order(&self) -> i32 { 0 }
    /// Declares required and preferred capabilities; `FrameGraph` validates on registration.
    fn capability_spec(&self) -> ModuleCapabilitySpec;
    /// Optional compute prepass before the render pass opens (only invoked when `caps.compute` is true).
    fn encode_compute(&mut self, _ctx: &mut ComputeContext<'_>) {}
    /// Records draw commands into the active pass or opens its own declared render pass.
    fn encode_pass(&mut self, ctx: &mut PassContext<'_>) -> PassStats;
    /// Called on viewport resize or surface format change; modules drop stale size-dependent caches.
    fn on_resize(&mut self, _ctx: &ResizeContext<'_>) {}
}
```

- **Zero unused runtime cost:** If a game disables particles, 2D lighting, post-FX, `mesh3d`, or debug overlays (via Cargo features OR by not registering the module), that module is neither compiled nor instantiated; it allocates zero pipelines, zero textures, and zero frame-graph slots.
- **Independent replacement:** Any module — including `World2dSprites` (classic vs bindless), `Lighting2d` (classic vs WebGPU/native compute-accelerated tile culling), `PostFx`, or `DebugOverlay` — can be swapped or removed without editing `FrameGraph` or unrelated modules.

### 2.4 Backend Seam (`GraphicsBackend`)

All `wgpu` initialization, surface recovery, limit negotiation, and readback live behind `engine_gfx::v1::backend::WgpuBackend` implementing a narrow internal `GraphicsBackend` trait. Game crates, `engine_scene`, `engine_mcp`, and `engine_editor` UI panels never import `wgpu` directly unless they are explicitly implementing a GPU `RenderModule` or host viewport surface. When `wgpu` ships major releases (e.g. v30 → v31+), breaking `wgpu` API changes are absorbed inside `engine_gfx` without cascading across game code.

---

## 3. Feature-Detection & Platform Compatibility Matrix

### 3.1 Runtime Probe Rules (`wgpu 30.0.2` Ground Truth)

Verified directly against the workspace's locked `wgpu-types 30.0.2`:

| Active `RenderPath` | Exact Runtime Probe Predicate (No GPU Name Matching) | Device Request Strategy |
|---|---|---|
| **`ModernBindless`** | `backend != Gl` **AND** `adapter.features()` contains `TEXTURE_BINDING_ARRAY \| PARTIALLY_BOUND_BINDING_ARRAY \| SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING` **AND** `downlevel.flags.contains(COMPUTE_SHADERS)` **AND** `limits.max_binding_array_elements_per_shader_stage >= 256` **AND** `limits.max_storage_buffers_per_shader_stage >= 4` | Request core bindless features + optional `IMMEDIATES`, `MULTI_DRAW_INDIRECT_COUNT`, `SUBGROUP`, `SHADER_F16`, `TIMESTAMP_QUERY` (intersected with `adapter.features()`). Limits: `Limits::default().using_resolution(available)` with bindless & immediate caps clamped to `min(available, PatinaPolicyCap)`. |
| **`BroadClassic`** | Fails `ModernBindless` probe **AND** `backend != Gl` (or native GL/WebGPU Core meeting `COMPUTE_SHADERS` / `max_storage_buffers_per_shader_stage >= 4` / `max_texture_dimension_2d >= 4096`) | Request optional `TIMESTAMP_QUERY` / `SUBGROUP` / `SHADER_F16` only when advertised by `adapter.features()`. Limits: `available` on `BrowserWebGpu` (matching current `gpu.rs:191`), `Limits::default().using_resolution(available)` on native Vulkan/Metal/DX12. |
| **`CompatWebGl2`** | `backend == Gl` **OR** `!downlevel.flags.contains(COMPUTE_SHADERS)` **OR** `limits.max_storage_buffers_per_shader_stage == 0` | Request `Features::empty()`. Limits: `Limits::downlevel_webgl2_defaults().using_resolution(available)`. Strictly `0` storage buffers, `0` compute shaders, `Rgba8Unorm` + `Depth24PlusStencil8`. |

> **Important `wgpu` / W3C WebGPU Fact (2026):** In `wgpu 30.0.2`, `Features::TEXTURE_BINDING_ARRAY` (`1 << 8`), `PARTIALLY_BOUND_BINDING_ARRAY` (`1 << 13`), and `SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING` (`1 << 11`) are **native-only extensions** (`FeaturesWGPU`), not yet finalized in W3C WebGPU Core v1. Therefore, **Browser WebGPU automatically probes into `BroadClassic` with full WebGPU compute, storage buffers, subgroups (where shipped), and timestamps today**, and will automatically promote to `ModernBindless` as soon as W3C WebGPU Binding Arrays ship in browsers and `wgpu` exposes them — with **zero changes to game code or materials**.

### 3.2 Compatibility Matrix by Platform & GPU Generation

| Platform | Hardware / GPU Generation | `wgpu` Backend | Selected `RenderPath` | Bindless Arrays | Compute & Storage | Immediates / Push Data | Max 2D Texture | Fallback / Notes |
|---|---|---|---|---|---|---|---|---|
| **Windows 10/11** | Modern (~2018+: RTX 20–50, RX 5000–9000, Intel Arc — DX12 SM 6.6 / FL 12_2 or Vulkan 1.3/1.4) | DX12 (default) or Vulkan | **`ModernBindless`** | Yes (`ResourceDescriptorHeap` / `VK_EXT_descriptor_indexing`) | Yes | Yes (`var<immediate>`) | 16384 | Explicit `PATINA_GFX_PATH=broad\|compat` downgrade for testing. |
| **Windows 10/11** | Older (~2014–2017: GTX 900/10, RX 400/500, Intel HD/UHD 6xx — FL 11_0–12_0) | DX12 / Vulkan | **`BroadClassic`** | No (atlas / bind-group cache) | Yes (where advertised) | UBO fallback | 8192–16384 | Automatic runtime fallback; identical game/material API. |
| **Windows (CI / Legacy)** | Software WARP or pre-2014 GL | DX12 WARP / GL | **`BroadClassic`** or **`CompatWebGl2`** | No | WARP: Yes / GL: probed | UBO fallback | 2048–8192 | CI proof target. |
| **macOS / iOS** | Modern (Apple Silicon M1–M4, A14+ — Metal 3 / Metal 4 argument buffers/tables & residency sets) | Metal | **`ModernBindless`** | Yes (Metal argument buffers / tables) | Yes + SIMD-groups | Yes (`setBytes`) | 16384 | `wgpu 30.0.2` includes dynamic CoreGraphics loading fix for older macOS. |
| **macOS** | Older (Intel Mac pre-2019 — Metal 2.x) | Metal | **`BroadClassic`** | Probed (often No non-uniform) | Yes | Probed | 8192–16384 | Clean runtime fallback to `BroadClassic`. |
| **Linux / Steam Deck** | Modern (~2018+: RADV / ANV / NVK / NVIDIA — Vulkan 1.3/1.4 core dynamic rendering, push descriptors, scalar layout, descriptor indexing) | Vulkan | **`ModernBindless`** | Yes | Yes + Subgroups | Yes (`vkCmdPushConstants`) | 16384 | Primary desktop development & Steam Deck target. |
| **Linux** | Older (~pre-2018 Vulkan 1.1/1.2 or OpenGL 3.3–4.6 / Mesa GL) | Vulkan or GL | **`BroadClassic`** or **`CompatWebGl2`** | No | Vulkan: Yes / GL 3.3: No | UBO fallback | 2048–8192 | Mesa GL CI acts as permanent `CompatWebGl2` desktop proof gate. |
| **Linux (CI Software)** | Mesa `llvmpipe` Vulkan / Mesa `llvmpipe` GL | Vulkan / GL | **`BroadClassic`** (or `ModernBindless` if probed) / **`CompatWebGl2`** | Probed | Vulkan: Yes / GL: No | Probed | 4096–16384 | Both Vulkan and GL Mesa suites run in `.github/workflows/ci.yml`. |
| **Android** | Modern (Vulkan 1.3/1.4 — Adreno 7xx, Immortalis/Mali G7xx, Xclipse) | Vulkan | **`ModernBindless`** (when descriptor indexing limits pass) else **`BroadClassic`** | Probed (`>= 256` slots) | Yes | Probed | 4096–16384 | Mobile tile-friendly passes; no unbudgeted float targets. |
| **Android** | Older (Vulkan 1.0/1.1 or GLES 3.0–3.2) | Vulkan or GLES | **`BroadClassic`** or **`CompatWebGl2`** | No | Probed | UBO fallback | 2048–4096 | Never crashes; scales texture/lighting budgets from queried limits. |
| **Web (Primary)** | Modern Browsers (Chrome/Edge, Safari, Firefox with WebGPU Core or Compatibility Mode) | `BrowserWebGpu` | **`BroadClassic`** *(auto-promotes to `ModernBindless` when W3C Binding Arrays ship)* | Pending W3C spec | Yes (Core & Compat Mode) | UBO fallback | Queried (typically 8192) | Primary browser path (`AGENTS.md`); compute available for measured optimizations with WebGL2 parity. |
| **Web (Fallback)** | Older Devices / Safari-without-WebGPU / Disabled WebGPU | `Gl` (WebGL2 / GLES 3.0) | **`CompatWebGl2`** | No | No (`0` compute, `0` storage) | UBO fallback (`<= 16 KiB`) | Queried (minimum 2048) | Mandatory fallback (`AGENTS.md`); identical simulation, tick order, coordinates, and saved data. |

### 3.3 Per-Capability Fallback Contract

Every optional feature has an explicit documented fallback — **never an unhandled error or silent corruption**:

| Capability | `ModernBindless` | `BroadClassic` | `CompatWebGl2` | Unsupported Behavior |
|---|---|---|---|---|
| **Texture/Material Binding** | Persistent `binding_array` + `TextureSlot` index | Cached classic bind groups + atlas batching | Cached classic bind groups + atlas batching | Never unsupported |
| **Small Per-Draw Constants** | `var<immediate>` (`<= max_immediate_size`) | Dynamic UBO ring (`256 B`-aligned) | Dynamic UBO ring (`256 B`-aligned) | Automatic UBO fallback |
| **Compute Passes (Culling / Light Grid / Particles)** | Compute shader + storage buffers | Compute shader where `COMPUTE_SHADERS` true, else CPU mirror | Deterministic CPU prepare + instanced vertex buffer | Clean CPU path; identical pixels |
| **Multi-Draw Indirect** | `multi_draw_indirect_count` where supported | Standard `draw_indexed` loop | Standard `draw_indexed` loop | Automatic draw-loop fallback |
| **Subgroup Reductions** | `SUBGROUP` built-ins where supported | Workgroup shared memory reduction | CPU path | Automatic fallback |
| **Half-Precision (`f16`) Math** | `SHADER_F16` where supported | `f32` math | `f32` math | Automatic `f32` fallback |
| **GPU Frame Timestamps** | `TIMESTAMP_QUERY` pass writes | `TIMESTAMP_QUERY` where supported (non-GL) | `CapabilityStatus::Unsupported` | Reports `"not supported on GL/WebGL2"` in profiler/MCP |
| **2D Stencil Sprite Masks** | `Depth24PlusStencil8` 8-channel bitmask | `Depth24PlusStencil8` 8-channel bitmask | `Depth24PlusStencil8` 8-channel bitmask | Universal across all 3 tiers (`0` storage buffers) |

---

## 4. Shader Strategy (WGSL Single Source of Truth)

1. **WGSL is the sole authored shader language.** All engine and game-authored shaders (`crates/engine_render/src/shaders/*.wgsl`, `crates/engine_material/src/*.wgsl`, user `*.wgsl` surfaces/post effects) are written in WGSL and translated per backend by `naga` (bundled with `wgpu 30.0.2`):
   - Vulkan → SPIR-V
   - Metal → MSL
   - Direct3D 12 → HLSL / DXIL
   - WebGPU → validated WGSL
   - WebGL2 / OpenGL → GLSL ES 3.00 / GLSL 330
2. **One game material contract across all three tiers (no copy-pasted user shaders).**
   - Game-authored surface and post shaders continue using `engine_material`'s clean pure-function entry contract (`surface_main(in: SurfaceInput) -> SurfaceOutput` / `post_main(...)`) with typed reflected uniforms and texture helpers (`patina_sample_albedo(uv)`).
   - At pipeline build time, `engine_gfx::v1::ShaderComposer` prepends the thin engine-owned host prologue matching the active `RenderPath`:
     - `ModernBindless`: resolves `patina_sample_albedo(uv)` via `textures[in.tex_slot]` (`binding_array<texture_2d<f32>>`) and `samplers[in.sampler_slot]`, reading draw metadata from `var<immediate>` or a storage buffer.
     - `BroadClassic` / `CompatWebGl2`: resolves `patina_sample_albedo(uv)` via the classic per-batch `texture_2d<f32>` + `sampler` bindings and `uniform` buffer (zero storage buffers on `CompatWebGl2`).
   - Validation runs through `naga` front-end + backend-target capability checks **before** creating a `wgpu::ShaderModule`, preserving `engine_material`'s last-valid-shader hot-reload recovery and returning structured agent-actionable errors (file, line, column, capability mismatch hint).
3. **Shader portability discipline:**
   - Every shader targeting `CompatWebGl2` is validated at CI time against `naga`'s GLSL ES 3.00 writer (`engine_render::shader_validation`), ensuring `0` storage buffers, `16`-byte uniform alignment, and WebGL2-legal integer/texture operations.
   - `ModernBindless`-only compute or bindless host shaders are validated against SPIR-V, MSL, and HLSL writers in native unit tests so backend regressions fail fast without waiting for all 3 OSes.

---

## 5. Adaptability Rules (Add, Remove, Update Without Breakage)

1. **Versioned Public Surface & Deprecation Policy:**
   - All public types live under `engine_gfx::v1`. Future breaking redesigns land in `engine_gfx::v2` **side-by-side** with `v1` adapter shims, never via silent breaking edits.
   - Deprecated APIs carry `#[deprecated(since = "...", note = "Use ...")]` for at least one full minor release cycle and remain tested in CI until removal.
   - Serialized capability reports, material descriptors, and pipeline cache keys include explicit `schema_version: u32` fixed-width fields (`AGENTS.md` pointer-width rule).
2. **Opt-In Cargo Features & Zero-Cost Unused Modules:**
   - Core `engine_gfx` ships only the minimal device/surface/buffer/texture/pass/resource-table/shader-composer foundation.
   - Higher-level render features remain opt-in modules behind Cargo features (`particles`, `lighting-2d`, `materials`, `post`, `mesh3d`, `gpu-profiling`, `debug-capture`, `modern-bindless`).
   - CI enforces `+0 B` Wasm bundle impact when an optional feature is disabled (`xtask size-report --release`, matching our existing `mesh3d` `+0 B` proof).
3. **Strict Isolation on Removal:**
   - Removing any `RenderModule` (e.g. `particles` or `lighting-2d` or `mesh3d`) must require zero edits to `FrameGraph`, `GraphicsBackend`, or any other module.
   - Cross-module data (e.g. `SceneTarget`, `Depth24PlusStencil8`, camera uniform, active lighting texture) flows through typed, optional `FrameSlots` — if a producer module is absent, consumers observe `None` and take their clean unlit/ungraded path.
4. **Pointer-Width & Memory64 Readiness (`AGENTS.md`):**
   - All GPU buffer sizes/offsets are `u64` until checked conversion (`try_from`) against queried device limits.
   - `TextureSlot`, `BufferId`, draw counts, and dispatch dimensions are fixed-width `u32` (never `usize`).
   - Use `target_family = "wasm"` for browser platform seams and runtime capability flags for graphics features (never `target_arch = "wasm32"` as a proxy for "no bindless").

---

## 6. What Gets Cut vs Kept (Current `crates/engine_render` Audit)

| Area | Keep (Proven & Preserved) | Cut / Replace |
|---|---|---|
| **Pixel-Perfect 2D Core** | `(W+2)×(H+2)` `SceneTarget` (`Rgba8Unorm` + `Depth24PlusStencil8`), sub-pixel margin shift (`ADR-0002`), 4-slot LRU integer zoom cache (`ADR-0009`), `SpriteSortKey` atomic `SortingGroup` & 8-channel stencil `SpriteMask`. | Ad-hoc direct `wgpu` calls scattered across `renderer.rs` (~1,500 LOC) replaced by `FrameGraph` + modular `RenderModule`s. |
| **Device & Limit Setup** | `wgpu::util::new_instance_with_webgpu_detection`, WebGPU-primary + WebGL2-fallback ordering, sRGB-aware swapchain selection (`choose_surface_format`). | Hard-coded `Limits::downlevel_defaults()` + `Features::empty()` native ceiling (`gpu.rs:189–210`); replaced by 3-tier `DeviceCapabilities::probe` + explicit `PATINA_GFX_PATH`. |
| **Materials & Shaders** | `engine_material` WGSL surface/post contract, Studio/MCP authoring, last-valid-shader recovery, `naga` GLSL ES 3.00 shader validation. | Duplicated per-pass bind-group layout boilerplate; replaced by `ShaderComposer` host prologues (`modern` vs `classic`) + `ResourceTable`. |
| **2D Effects & Lighting** | `ParticlePass` packed 84-byte instances, `ADR-0006` look/post stack, `ADR-0007` 2D proxy lighting & float32 CPU mirror, `UiPass`, `OverlayPass`. | Implicit coupling inside `Renderer::render_frame`; each becomes an opt-in `RenderModule` communicating via typed `FrameSlots`. |
| **3D Pipeline (`mesh3d`)** | Existing `M1`–`M6` 3D pipeline (`Pbr`/`StylizedBanded`, PCF shadows, local lights, normal maps, sky dome, height fog) and all 29/29 GPU tests, `+0 B` default 2D impact. | No 3D feature expansion now; wrapped cleanly as an optional `Mesh3dModule` so future M7–M9 tiers plug directly into `engine_gfx::v1`. |
| **Platform Gates** | Clean `#[cfg(target_family = "wasm")]` browser seams. | Scattered `#[cfg(target_arch = "wasm32")]` feature assumptions inside render passes (replaced by `DeviceCapabilities`). |

---

## 7. Phased Implementation & Proof Plan (Fallback-First)

Per Matthew's order (`#2310` §6, `#2311` §5–6): **no implementation starts until this ADR is reconciled with Peter's parallel research pass**, and **the fallback paths must be proven first before `ModernBindless` becomes the default anywhere**.

1. **Phase 0 — Design & Reconciliation (Current Step):**
   - Publish `ADR-0013` (this document).
   - Reconcile with Peter's parallel graphics research pass when it lands; resolve any open questions on crate naming (`engine_gfx` vs `engine_render::gfx`), bindless slot caps on Apple Metal / Android Vulkan, and compute-first 2D workloads (tile/light culling vs sprite batching).
2. **Phase 1 — `engine_gfx::v1` Foundation & Fallback Proof (Default = `BroadClassic` / `CompatWebGl2`):**
   - Create `crates/engine_gfx` (`v1::caps`, `v1::backend`, `v1::resource_table`, `v1::frame_graph`, `v1::shader_composer`) with `DeviceCapabilities::probe` and `PATINA_GFX_PATH=compat|broad|modern`.
   - Keep `BroadClassic` and `CompatWebGl2` as the active defaults initially; wire `engine_render` onto `engine_gfx::v1::backend` and `DeviceCapabilities`.
   - **Proof Gate:** Full Mesa GL (`CompatWebGl2`), Mesa Vulkan (`BroadClassic`), Chromium WebGL2 (`CompatWebGl2`), Chromium WebGPU (`BroadClassic`), WASI, and all 29/29 M2–M6 3D GPU tests pass bit-identically with zero regressions.
3. **Phase 2 — Modular `RenderModule` Split:**
   - Extract `World2dSprites`, `Particles2d`, `Lighting2d`, `PostFx`, `CompositeUpscale`, `Ui`, `Mesh3d`, and `DebugOverlay` into independent `RenderModule`s behind opt-in Cargo features.
   - **Proof Gate:** Standalone compile tests proving any single optional module can be disabled without breaking others; `xtask size-report --release` proves `+0 B` unused Wasm cost; all 15 Browser 2D examples pass WebGPU + WebGL2.
4. **Phase 3 — Opt-In `ModernBindless` Path & Parity Proof:**
   - Implement `ModernBindless` `ResourceTable` (`TEXTURE_BINDING_ARRAY` + `PARTIALLY_BOUND_BINDING_ARRAY` + `NON_UNIFORM_INDEXING` + `IMMEDIATES`) + `host_modern.wgsl` material prologue + compute-assisted 2D sprite/light batching where measured faster.
   - **Proof Gate (Required BEFORE enabling `ModernBindless` as default on qualifying GPUs):**
     - Bit-exact (or `<= 1` LSB) RGBA readback parity across `PATINA_GFX_PATH=compat`, `broad`, and `modern` on every 2D sprite, mask, sorting group, particle, material, and Lit World2d fixture.
     - Published before/after draw-call and p95 frame-time measurements on named hardware (`docs/frame-budgets.md`).
     - Verified graceful fallback when a modern-path adapter is forced into `broad`/`compat` or lacks one required flag (e.g. `NON_UNIFORM_INDEXING` absent).
5. **Phase 4 — Studio & MCP Diagnostics Parity (`AGENTS.md` Rule #1 & #4):**
   - Expose `CapabilityReport` and active `RenderPath` in Patina Studio's Diagnostics panel, a read-only `patina-mcp` capability query, and `engine_debug` local crash/pin provenance headers.

---

## 8. Reconciliation Status with Parallel Research

Peter is running an independent research pass in parallel (`#2311` §5). Before Phase 1 implementation begins, reconcile this ADR against that research on:
1. Exact minimum `max_binding_array_elements_per_shader_stage` threshold for `ModernBindless` across Windows DX12, Linux RADV/ANV/NVIDIA, Apple Metal 3/4, and Android Vulkan (proposed baseline: `>= 256` minimum, `16_384` policy cap).
2. Whether `wgpu`'s `Features::BUFFER_BINDING_ARRAY` or a single mega-storage-buffer + byte offsets (`u64` checked) is cleaner for bindless material uniforms on Metal 3/4 and Vulkan 1.4.
3. Exact crate boundary (`crates/engine_gfx` as a standalone workspace crate vs `engine_render::gfx` first, then split) and CI hardware coverage for `ModernBindless` vs `BroadClassic` vs `CompatWebGl2`.

---

## 9. Primary Sources & Specifications

1. **`wgpu` & `naga` 30.0.2 (Workspace Locked Ground Truth):** `wgpu-types 30.0.2` (`Features::TEXTURE_BINDING_ARRAY`, `PARTIALLY_BOUND_BINDING_ARRAY`, `SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING`, `IMMEDIATES`, `MULTI_DRAW_INDIRECT_COUNT`, `SUBGROUP`, `SHADER_F16`, `TIMESTAMP_QUERY`, `DownlevelFlags::COMPUTE_SHADERS`, `Limits::max_binding_array_elements_per_shader_stage`, `Limits::downlevel_webgl2_defaults`). <https://docs.rs/wgpu/latest/wgpu/struct.Features.html> · <https://wgpu.rs/>
2. **Khronos Vulkan 1.4 Specification & Roadmap (Dec 2024 – 2026):** Core promotion of `VK_KHR_push_descriptor`, `VK_KHR_dynamic_rendering_local_read`, scalar block layouts, and descriptor indexing (`VK_EXT_descriptor_indexing` core in 1.2+, unified baseline in 1.4). <https://www.khronos.org/news/press/khronos-releases-vulkan-1.4-specification> · <https://docs.vulkan.org/spec/latest/>
3. **Apple Metal 3 & Metal 4 Developer Documentation (WWDC25):** Explicit argument tables (`MTL4ArgumentTable`), residency sets (`MTLResidencySet`), unified command encoders (`MTL4CommandBuffer` / `MTL4CommandQueue`), and Apple Silicon feature set tables. <https://developer.apple.com/metal/> · <https://developer.apple.com/documentation/metal>
4. **Microsoft DirectX 12 HLSL Shader Model 6.6 Dynamic Resources & Feature Level 12_2:** Global `ResourceDescriptorHeap` / `SamplerDescriptorHeap` dynamic indexing, DirectX Agility SDK, and DXC compilation requirements. <https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_DynamicResources.html> · <https://devblogs.microsoft.com/directx/>
5. **W3C WebGPU Specification, WGSL, Compatibility Mode, Subgroups & Binding Arrays Roadmap:** Core WebGPU v1 specification, Compatibility Mode for GLES 3.1 / D3D11-class hardware, shipping Subgroups, and post-v1 Binding Arrays roadmap. <https://www.w3.org/TR/webgpu/> · <https://www.w3.org/TR/WGSL/> · <https://gpuweb.github.io/gpuweb/>
6. **Khronos WebGL 2.0 & OpenGL ES 3.0 Specification:** Baseline compatibility limits (`0` compute shaders, `0` SSBOs, `2048` minimum 2D texture ceiling, `16 KiB` minimum uniform block size). <https://registry.khronos.org/webgl/specs/latest/2.0/>
