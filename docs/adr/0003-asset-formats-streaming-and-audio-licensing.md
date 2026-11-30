# ADR-0003: Asset Contract, Streaming Bundles, and Permissive Audio Stack

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

1. **Zero-conversion asset contract:** Art and audio produced by the game side arrive directly as:
   - PNG (`RGBA8`, straight alpha) + Aseprite JSON (`frames` as Hash or Array, `meta.frameTags`, durations).
   - PNG palette strips (`N` colours wide × `M` palette rows tall; row `0` = reference/default palette, rows `1..M` = alternate palettes).
   - LDtk `.ldtk` JSON maps + PNG tilesets.
   - AngelCode BMFont `.fnt` (text/XML/JSON) + PNG font pages, plus fixed-grid PNG sheets.
   - OGG Vorbis (`.ogg`) and WAV (`.wav`) audio with optional sidecar `.meta.json` loop points (`loop_start_secs` / `loop_end_secs` or sample indices).
   - PNG 9-slice frames + JSON theme definitions for UI skins.
2. **Web streaming & caching:** Mobile browsers cannot block the main thread on filesystem reads and should not download every zone's art upfront. Assets need async loading (`fetch` on web), reference-counted handles, per-area bundle manifests, and content-hash cache-busting filenames.
3. **Strict permissive licensing:** Hard Constraint #3 restricts dependencies to `MIT`, `Apache-2.0`, `BSD`, `Zlib`, `ISC`, and `Unicode` (enforced by `cargo-deny`). Notably, `kira` depends on `symphonia` for OGG/WAV decoding, and **`symphonia` is licensed under `MPL-2.0`** (copyleft file-level license outside the allowed set).

## Decisions

### 1. Asset Server, Manifests & Per-Area Bundles (`engine_assets`)
- `Handle<T>` wraps a generational `AssetId` + atomic reference count so unused zone assets can be evicted cleanly when leaving an area.
- `AssetServer` abstracts over `AssetIo`:
  - **Desktop:** Reads from configurable `assets/` root, tracks file modification timestamps, and emits `AssetEvent::Modified` for live hot-reload of textures, spritesheets, LDtk maps, and UI themes.
  - **Web (`wasm32`):** Uses `web_sys` `fetch` via `wasm-bindgen-futures` into an in-memory byte cache, resolving logical paths (`"zones/forest/tiles.png"`) through `AssetManifest` to cache-busted URLs (`"zones/forest/tiles.8f3a1c2d.png"`) or packed `.bundle` archives fetched per area when the player approaches a zone boundary.

### 2. Indexed Palette-Swap Asset Preparation Contract
- To support zero-extra-art alternate colourings while keeping normal full-colour sprites simple, `PaletteRemap` supports **two modes** documented for artists/tools:
  1. **Indexed Red-Channel Mode:** Sprite PNG stores palette column index `i ∈ 0..W-1` in `R` (`R = i`), alpha in `A`. Shader samples `palette_tex` at texel `(i, palette_row)`.
  2. **Reference-Row Match Mode (Zero preprocessing required!):** Artist exports a normal RGBA pixel-art PNG alongside a small `W × M` palette strip PNG where **row `0` contains the sprite's original base colours** and **rows `1..M-1` contain alternate palettes** in matching columns. At texture upload (or in the fragment shader for small palettes ≤ 64 colours), base colours map directly to column index `i` and look up `(i, palette_row)`. This works directly on standard PixelLab/Aseprite RGBA outputs with zero manual channel packing.

### 3. Permissive Audio Engine (`engine_audio`)
- Instead of `kira` + `symphonia` (`MPL-2.0`), `engine_audio` builds a lightweight real-time mixer directly on:
  - **`cpal`** (`Apache-2.0`) for native desktop audio output and WebAudio stream output, supplemented on `wasm32` with explicit `web_sys::AudioContext::resume()` hooked to the first user key/pointer/touch input so browser autoplay policies unlock deterministically.
  - **`lewton`** (`MIT OR Apache-2.0`) for pure-Rust OGG Vorbis decoding.
  - **`hound`** (`Apache-2.0`) for pure-Rust WAV decoding.
- Supports sample-accurate music loop points (`loop_start` → `loop_end` from optional `<track>.meta.json`), smooth linear/equal-power crossfades, stingers (duck/pause active music), 4 hierarchical volume buses (`Master`, `Music`, `Sfx`, `Voice`), per-SFX polyphony caps, and linear-interpolated pitch variation.

## Consequences

- **Positive:** 100% `MIT` / `Apache-2.0` compliance verified by `cargo-deny`, smaller `.wasm` binary than `symphonia`, direct zero-conversion loading of Claude's assets, and effortless palette swaps on standard RGBA sprites.
- **Negative / Trade-off:** MP3/FLAC are intentionally omitted (the asset contract specifies OGG Vorbis and WAV only).
