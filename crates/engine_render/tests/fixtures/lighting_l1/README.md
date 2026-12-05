# Lighting CPU-mirror fixtures (ADR-0007 §10, milestone L1)

Generic, numeric-only fixtures for `engine_render::lighting::cpu`, checked by
`tests/lighting_mirror.rs` and `tests/lighting_connectivity.rs`.

## Provenance

- Written by the lighting reference exporter (sha256 `667b43a1b262353ad571442695865103d425f4859390d7372ed773122440a37c`), which is kept outside this
  repository next to the float32 lighting reference it imports read-only:
  - `lighting_ref.py` sha256 `48b3bdceeaf0f9e4a14e5762518cb7a0d3ed0db7e233b132a047ad65e818cbc5`
  - `lighting_proxies.py` sha256 `7b56af0b3fd54ce5c4eb87f6d8c8495fd0f58cb501621304c56745e2ef98f5d7`
  - reviewed proxy table r2 sha256 `504294fb126295cf3e8ab587dee81598312d039a568da65e01b16140dd572c69`; calibration sha256 `efa796108a8dc393b946086bb8f0cd147d454029015ff72eb29a8c21c33dd760`
- numpy 2.5.3, Python 3.12.10, Pillow 12.3.0. The exporter re-probes the numpy reduction and
  matmul order the reference relies on (left to right, no fused multiply-add) and refuses to
  export if it changed.
- Every fixture file repeats these hashes in its header comment.

## Files

| file | content |
|---|---|
| `srgb.plf` | sRGB decode table and encode thresholds (f32 bits); the f32 constants the mirror uses |
| `rigs.plf` | four rigs as f32 bits: `rig_ref` (reference hour; shadow 14 deg below horizontal, light at 60 deg), `rig_s25` (25/50), `rig_s05` (5/50), `rig_m30` (30/50, moon); k and exposure; the calibration closing-formula inputs |
| `shapes.plf` | part-interval outputs (hit, t0, t1, exit normal, coverage) on quarter-px ray lattices for every shape variant and ray family, hashed |
| `objects.plf` | generic objects: numeric proxies, the synthetic-art recipe inputs, coverage and receiver masks (run-length) and art hashes |
| `case_drape.plf`, `case_house.plf`, `case_yard.plf` | per case and rig: the occlusion map, the ProxyMask mask, every ground and sprite receiver texel, tie flags |
| `connectivity.plf` | connectivity (a)-(d) metrics of tree_round, tree_drape, gable_house and figure, every rig, both tiers |

## Rules

- **Generic names only** (objects `tree_round`, `tree_drape`, `gable_house`, `figure`, `figure_lit`,
  `post_slab`, `flat_patch`, `hut_y`, `shed_x`, `bollard`; rigs and cases as above). The test
  `lighting_fixtures_are_small_generic_and_provenanced` checks every word of every fixture against
  an allowlist, the provenance hashes and the size cap (300 KB).
- **No image bytes.** Proxy numbers are kept, art is synthetic: the coverage mask is the
  reference's camera-ray hit of all parts (run-length); alpha over it is 0 where
  `(7x + 3y) % 11 == 0`, 6 where `(5x + y) % 13 == 0`, `1 + (13x + 7y) % 255` where
  `(x + 3y) % 7 == 0`, 128 where `(3x + 5y) % 17 == 0`, else 255 (first rule wins), plus opaque
  fringe texels outside the coverage where `(x + 2y) % 5 == 0`; RGB is the low three bytes of a
  32-bit integer hash `h32(x, y, seed)`, zero where alpha is 0. Ground albedo is `h32(x, y, 7)`
  with, per case, the bytes listed in `exclude` records skipped (bytes whose decode x ratio would
  sit on an encode threshold on flat ground).
- **Data off decision edges.** Synthetic objects use integer extents with front faces where the
  contact ellipse rows do not change, so no texel centre or row edge sits on a decision edge.

## Pass rule

`lighting_cpu_mirror_matches_reference_fixtures` (ADR-0007 §10): reference and mirror are equal on
every texel, ties included. The occlusion map (id, zq, raw zmax) and its tie mask are equal on every
texel; outside the tie band every receiver word is equal (group hashes); inside it the decision code,
bytes, lamp share and H are equal (texels in clear); the tie codes are equal on every texel; and tie
texels are at most 0.1% of each run. A reference quirk the mirror must not copy would be listed per
texel with its reason; there is none. The exporter refuses one-texel sprite receivers (numpy's
single-row matmul is not left to right) and negative-zero plane constants.

## Format "plf 1"

UTF-8 lines of whitespace-separated tokens. `#` starts a comment line; a line starting with `+`
continues the record above; `f:<hex>` is an f32 bit pattern, `d:<hex>` an f64 bit pattern, other
numbers are decimal; a trailing `\r` (CR) is ignored. `rle <stream> <count> v*n ...` is run-length data in row-major
texel order. `hash <stream> <g0> <g1> ...` holds one 64-bit hash per 32-row group: the wrapping sum,
over the group's texels outside the tie band, of `splitmix64((index << 40) ^ (slot << 32) ^ word)`
for every 32-bit word of the texel. `clear <stream> index:word:...` lists the tie-band texels.

## Regenerating

Run the exporter where the reference lives (`python -B export_l1_fixtures.py --check`), copy the
eight `.plf` files and this README here, and run
`cargo test -p engine_render --test lighting_mirror --test lighting_connectivity`.
