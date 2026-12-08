# Proxy-fit fixtures (ADR-0007 L2, milestone L2a-1)

Generic, numeric-only fixtures for `tools/proxy_fit` (`patina-proxy-fit`), checked by the crate's tests.

## Provenance

- Written by the L2 fixture exporter `export_l2_fixtures.py` (exporter sha256 6badf93522ee31046546f6b24e899abc7462007015f6232c908670866fcb9e71), kept outside this
  repository (art-inbox `lighting_v1/L2/ref/`) and run on the L0 machine with `python -I -B export_l2_fixtures.py --check`.
  It imports the L0 reference read-only:
  - `lighting_proxies.py` sha256 `7b56af0b3fd54ce5c4eb87f6d8c8495fd0f58cb501621304c56745e2ef98f5d7`
  - reviewed proxy table r2 sha256 `504294fb126295cf3e8ab587dee81598312d039a568da65e01b16140dd572c69`
  - the L1 exporter `export_l1_fixtures.py` sha256 `667b43a1b262353ad571442695865103d425f4859390d7372ed773122440a37c` (its numpy probes, `generic_objects`,
    `h32` and `rle`)
- numpy 2.5.4, Python 3.12.10, Pillow 12.3.0. The exporter refuses to export unless the L1 numpy probes pass, the
  reference re-derives the L0 screen-fit report on all 18 objects, the L1 art recipe reproduces the L1 `objects.plf`
  art hashes, and every near-miss variant flips the check it targets.
- Every `.plf` file repeats these hashes in its header comment.

## Files

| file | content |
|---|---|
| `screenfit.plf` | generic objects and near-miss variants: parts, authored rows, alpha (run-length), the reference's screen-fit values |
| `mask.plf` | boundary-byte RGBA and the reference's receiver-mask rule output; greyscale reader bytes; one coloured texel |
| `r2_generic.json` | an r2-shaped proxy table for the generic objects (every r2 object, part and light field) |
| `presets_generic.json` | a generic light preset table: kind to colour, radius, intensity and bands |

## Objects

`tree_round`, `tree_drape`, `gable_house`, `figure`, `post_slab`, `flat_patch`, `hut_y`, `shed_x` and `bollard` are the
L1 synthetic proxies (L1 `objects.plf`); `block` and `block_odd` are L1's `block`. Changes from L1, all for the
attachment rule: `hut_y`'s porch box, `shed_x`'s lean-to box and both `block` boxes end at Y = 0 (L1 kept these fronts at
Y = -1, off the mirror's decision edges). `block_odd` has X spans [-8, 7] and [-4, 3], so its opaque bbox has an odd
x0 + x1. Buildings carry authored rows equal to their gable's projected rows.

Near misses use their base object's art and change the proxy or the object data:

| case | base | change | target |
|---|---|---|---|
| `nm_bbox2` | `gable_house` | west overhang 2 px past the art | (i) passes at the limit |
| `nm_bbox3` | `gable_house` | west overhang 3 px past the art | (i) fails |
| `nm_eave12` | `gable_house` | eave 12 rows high | (iv) fails |
| `nm_front1` | `tree_round` | trunk and root box 1 px back | attachment fails |
| `nm_front1_exc` | `tree_round` | the same, with an exception | attachment passes (echoed) |
| `nm_below1_exc` | `tree_round` | trunk and root box 1 px forward, with an exception | attachment fails (never excused) |
| `nm_carved_overhang` | `post_slab` | carved slab 4 px past the art | (i) passes on alpha-gated coverage |
| `nm_outside` | `tree_round` | uncarved trunk widened | (ii) fails; count in (1% of opaque px, 1% of bbox area] |

## Art recipe

Alpha is shipped (run-length), so the tests need no recipe; it was made from the reference's camera-ray coverage C of
the parts at the object's pivot: 255 on C; 255 on fringe texels inside C's bbox, outside C, 4-adjacent to C, where
`(x + 2y) % 5 == 0`; on texels of C whose four neighbours are in C: 8 where `(3x + 5y) % 401 == 0`, 9 where
`(5x + 3y) % 409 == 0`, `1 + (x + y) % 7` where `(7x + y) % 419 == 0` (later rules win). RGB is the low three bytes
of the L1 hash `h32(x, y, seed)`, zero where alpha is 0. A flat object's coverage is the ellipse inscribed in its image.
`figure_crop` in `r2_generic.json` is `figure`'s art padded by transparent margins (left 9, top 5, right 7, bottom 6)
with `crop_to_bbox`.

## Rules

- **Generic names only.** The test `fixtures_are_small_generic_and_provenanced` checks every word of every fixture
  against an allowlist, the provenance hashes and the size cap (300 KB including this README).
- **No image bytes**: alpha only, run-length; numbers are f32-exact (decimal, or `f:` f32 bits); reference values the
  tool must reproduce exactly are `d:` f64 bits.

## Format "plf 1"

UTF-8 lines of whitespace-separated tokens. `#` starts a comment line; a line starting with `+` continues the record
above; `f:<hex>` is an f32 bit pattern, `d:<hex>` an f64 bit pattern, other numbers are decimal; a trailing `\r` (CR)
is ignored. `rle <stream> <count> v*n ...` is run-length data in row-major texel order.

`screenfit.plf` records: `object <name> w h class px py exception seed`; `part <name> <i> <type> <numbers> carve casts
group`; `rows <name> wall_base eave apex back_ridge`; `case <name> kind base|near [base target flips changed]`;
`rle alpha_<name>` (base objects); `art <name> alpha_sha256 [from <base>]` (a near miss uses its base's alpha); `want` (opaque px, pivot, art bbox, caster, pass), `want_i`, `want_ii`,
`want_iii`, `want_att`, `want_iv` (the reference's values; `none` where it has none).

`mask.plf` records: `mask_rule <tokens>`; `grid w h`; `rle grid_r|grid_g|grid_b|grid_a`; `rle rule_inside`;
`reader w h bytes ... inside ...`; `coloured rgb r g b luma l`.

## Regenerating

Run the exporter where the reference lives (`python -I -B export_l2_fixtures.py --check`), copy the five files here
byte for byte, and run `cargo test -p patina_proxy_fit`.
