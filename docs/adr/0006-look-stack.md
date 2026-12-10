# ADR-0006: Overworld Look Stack — Cast Shadows, 3D-LUT Grade, Sway, and Fused Native Post

- **Status:** Accepted. Amends ADR-0002 §2 (where the sRGB step happens) and §4 (`LightingAndGrade` and the post stack now record work).
  - Amended by [ADR-0007](0007-lighting-v1.md) (§3: silhouettes become optional (`ActiveLook::silhouettes`); `ProxyMask` fills the mask from proxies and contacts, `Lit` uses a contacts-only mask feeding AO; §8: in `Lit`, `PostLights` draws only `LightGlow` halos and surface light comes from `World2d`; each part takes effect with the pass that consumes it, ADR-0007 §7)
- **Date:** 2026-12-03

## Context

Games built on `engine_render` need an optional, zero-feature-flag 2.5D pixel-art look stack (cast shadows with contact ellipses, 3D-LUT colour grading with time-of-day cross-fades, whole-texel foliage sway, tile palette-row cycling, quantised native-resolution point lights, world-anchored dual-filter bloom, drifting region fog, and edge vignette) that preserves `WebGL2` compatibility, keeps integer pixel integrity, and incurs zero GPU allocations or extra render passes when disabled.

## Decisions

### 1. Gating
- Runtime gating through `LookSettings` / `ActiveLook`, with no Cargo features. Off means today's passes and bytes.
- The `Gl` backend caps GPU tiers with `gl_quality_cap`. Browser WebGPU uses the authored quality and negotiates the adapter’s supported limits. CPU effects (`sway`, `palette_cycle`) ignore `gl_quality_cap` and freeze under `ViewportConfig::reduced_motion`.

### 2. Resolution
- Internal effects work in whole `SceneTarget` texels.
- Native effects are evaluated per art texel through `PostView`.
- The bloom chain is the only filtering sampler and the only soft effect.

### 3. Shadows
- The `R8Unorm` mask is non-colour data, written with `BlendOperation::Max` (`One`, `One`) and read with `textureLoad`.
- It is resolved inside `world_2d_pass` between receiver batches (`layer < receivers_below`) and the rest, so sprites at or above `receivers_below` are never darkened.
- Depth stays reserved for Phase 2.

### 4. Grade
- Copy the scene to a scratch texture, then draw it back through the LUT (no feedback loop, no `SceneTarget` format change).
- LUT strips are raw `Rgba8Unorm` bytes, `N <= 45` (fits `2048 px`), with node-byte trilinear interpolation through `textureLoad`.
- Letterbox bars and the UI are never graded.

### 5. Sway
- A CPU shear in extract, pinned at the foot and pre-snapped to whole texels. No `SpriteInstance` or `sprite.wgsl` change.

### 6. PostTarget (amends ADR-0002 §2)
- `Rgba8Unorm` holding raw sRGB bytes at the output size (no margin).
- When it is in use, `CompositeUpscale` writes it with the sRGB flag off and raw letterbox bars, and `PostResolve` applies `srgb_to_linear` for `*Srgb` outputs.
- Integer layouts are byte-exact. Fractional `*Srgb` outputs are within 1 LSB.

### 7. Fused Resolve
- Bloom add, fog, vignette, and the sRGB rule run in one `PostFog` (`post_resolve`) pass. A future DoF must un-fuse the bloom add and add a second `PostTarget` for ping-pong.

### 8. Lights
- Light centres snap to whole scene texels like sprite origins. Radial bands are evaluated at art-texel centres.

### 9. Reserved
- `PostContactShadows` and `PostDepthOfField` stay reserved.
