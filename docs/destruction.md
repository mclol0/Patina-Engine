# Structural destruction (optional): Phase 0 seams

Status: **Phase 0 (seams) only. There is no playable destruction feature yet.** This page covers the optional crate boundary, the data model, the support-and-stress graph, budgets, the command shapes Studio and MCP will share, and the journal and save-diff model. It also reviews those seams against the 3D scene and networking code at HEAD. The plan is `patina-destruction-plan-2026-12-11.md` (Matthew's order to start, hub #2574). The decisions in its section 11 are still open, and nothing here settles them.

## Optional, off by default, zero cost when unused

- **Crate:** `engine_destruction`, the shared core. It has no dependencies beyond `serde`, uses no solver and renders nothing. Its `side-view-2d` and `structure-3d` features name the per-dimension budget tables; the 2D and 3D runtimes join them in later phases.
- **Engine feature:** `engine/destruction`, off by default and in no other feature. A game that does not enable it does not compile, link, ship, load or step any destruction code.
- **CI gate:** the default `engine` dependency graph, native and `wasm32-unknown-unknown`, must not contain `engine_destruction`. The check is `tools/check_destruction_off.sh`, run in CI. The web examples' Brotli sizes are already reported by `cargo xtask size-report`. They cannot change, because the crate is not linked unless the feature is on.
- **At runtime:** a world with no destructible structures has an empty `StructureSet`, whose `tick` does no work. A structure that is not dirty is never analysed.

## Data model

All IDs and counts are fixed-width. Nothing stored or sent is `usize`.

- `StructureId(u64)` is the owning scene entity's stable ID. `PieceId(u32)` and `BondId(u32)` are assigned at cook time and are unique within their structure. Saves, the journal, late join and replays use these IDs, never indices or allocation order.
- A **material** has a density and compressive, tensile and shear strength in pascals. The presets are concrete, brick, rock, wood, metal and glass. They are game numbers near real values, and every one can be overridden.
- **`StructureDef`** is the cooked structure:
  - Gravity, as a vector, so there is no up axis and 2D and 3D share the model.
  - Materials.
  - **Pieces:** an ID, a role (`anchor`: ground, foundation or indestructible; or `structural`), a material, a mass and a centre of mass.
  - **Bonds:** an ID, the two pieces, the contact centre, a unit normal from `a` to `b`, the contact area and the joint material.
  - Unknown fields are refused.
- **Limits** are named policy constants (`MAX_PIECES`, `MAX_BONDS`, `MAX_BONDS_PER_PIECE`, and the mass range), not accidental overflow.
- **Validation** returns `Issue { code, path, expected, got, hint }` with stable `destruction.*` codes:
  - data issues: bad gravity, too many pieces or bonds, bad material, duplicate piece or bond, unknown material or piece, self bond, non-finite values, absurd mass, bad area, bad bond geometry, too many bonds on one piece;
  - load issues: `destruction.no_anchor`, `destruction.unsupported_piece`, and `destruction.overloaded_at_rest`. The last means the structure would fall down when it loads, so it is an authoring error with a fix hint rather than a surprise.

## The support-and-stress graph

`engine_destruction::graph` computes the analysis without a solver, so it does not foreclose the 3D solver decision. It has three passes.

1. **Support paths.** Breadth-first search from the anchors over intact bonds. A piece's supports are its bonds to pieces one step closer to an anchor. Pieces with no path are unsupported. They are grouped into connected islands, and each island comes loose as one body first.
2. **Load.** Pieces are visited farthest first. Each piece carries its own weight at its centre of mass, plus whatever the pieces it holds up pass to it at their contact points. The load is split between its supports as a rigid plate on springs, with stiffness equal to contact area. Each support gets an equal-pressure share plus a share of the moment about the supports' centroid. A negative share is uplift, carried in tension. Eccentricity the supports cannot balance between them (a single support, or supports in a line with the load off that line) becomes bending, which each support must carry itself.
3. **Stress.** Each support's force is split along the bond normal into compression or tension, plus shear across the contact. Bending is checked against the contact's section modulus: tensile strength × area × side / 6. Utilisation is the worst of force over capacity across these modes; above 1 the bond is overloaded.

**One corner pillar does not cheat.** A 6 m × 6 m × 0.2 m concrete floor on four corner pillars puts a quarter of its weight on each, in compression. On one corner pillar, the floor is still connected to the ground, but that pillar's joint would have to carry the floor's weight times about 4 m in bending. That is roughly 50 times what the joint can take, so the bond is overloaded. A light wooden tabletop on one leg does hold, because the numbers say it can. Tests: `crates/engine_destruction/tests/support_graph.rs`.

**Budgeted and dirty-only.** `Analyzer::step(structure, units)` advances by a budget of work units, where one unit is one piece visited by one pass. Budgets are counts, not time, so they behave the same on every target. A budgeted run gives exactly the one-shot result, compared by value and by digest. If the structure changes during an analysis, the analysis restarts on the new revision. `StructureSet::tick(budget)` analyses dirty structures, lowest ID first. Breaking a bond marks only that structure dirty.

**Deterministic.** Sums run in a fixed order, using only `+ - * /` and `sqrt`. `Analysis::digest` hashes IDs and counts at fixed widths and floats by their bits. A pinned digest test runs native and on `wasm32-wasip1`.

**Measured, one machine only.** `tests/measure.rs` is ignored by default; run it in release. It analyses a brick wall in which each brick is bonded below and beside, with one bottom bond broken. Native release on an AMD Ryzen 7 9700X (Homebase), on 2026-12-12, two runs:

| Wall | Whole analysis (best) | At 4,096 units per tick |
|---|---|---|
| 256 pieces | 0.009 ms | |
| 4,096 pieces | 0.135 ms | worst tick 0.10 ms over 3 ticks |
| 16,384 pieces | 0.54 ms | worst tick 0.29–0.34 ms over 9 ticks |

A quiet tick costs about 2 ns. These are under the 1.0 ms normal-tick gate on this desktop. Wasm, browsers, weak devices and other machines are not measured. One ground anchor holds at most `MAX_BONDS_PER_PIECE` (64) bonds, so wide foundations need several anchor pieces; that cap is open to review.

**Limits, on purpose.** This is game physics, not civil engineering.
- Load follows shortest support paths, counted in bonds. Neighbours at the same distance from an anchor do not share load.
- A joint's bending is checked at that joint, not passed further down a column.
- Phase 2 may refine both, and stress cues, sag and progressive failure are built on top. A deliberate design can always pin or reinforce a structure.

## Budgets and gates

- **Body caps:** `Preset::{Cosmetic, Cover, Structural, FullCollapse, MultiplayerSafe, Custom}` carry the plan's caps.
  - 3D: Cover 128, Structural 512, Full Collapse 1,024.
  - 2D: Structural 256, Full Collapse 512.
  - Weak devices get half.
  - Caps the plan leaves to an open decision are `None`, not guesses: Multiplayer Safe (decision 3), the 2D Cover cap, and Custom.
- **Analysis units per tick** (4,096, or 2,048 on weak devices) are provisional until they are measured against the time gates.
- **Gates:** `preset::gates` holds the plan's target gates (idle check, analysis normal and cap, physics share, draws, Multiplayer Safe bandwidth). Reference scenes are measured against these on named hardware. None of them is a claim about current Patina.

**Reference scenes**, defined now and built as their phases land:

| Scene | Phase |
|---|---|
| One wall | 1 |
| One house | 2 |
| A tower falling into a house | 3 |
| A multiplayer collapse with a late joiner | 4 |
| A street of several structures | 5 |
| 2D: a two-storey dollhouse support cut | 2D A |
| 2D: a tunnel through mask terrain | 2D B |

The Phase 0 corner-pillar house is in the tests.

## Command shapes (Studio and MCP), planned

None of these exist yet. They will be shared, undoable commands on the scene command bus. Studio panels and MCP tools call the same commands, and each command declares a tier, an inverse, dry-run support and an audit actor. Reflected data goes through the generic reflected tools; domain verbs exist only where an agent needs a verb.

| Shape | Tier | Inverse and notes |
|---|---|---|
| `engine.destructible` component: preset, material, cooked-structure reference, network class | write, via generic reflected tools | Removing the component is the inverse. "Make Destructible" adds it. |
| `destruction_cook` (cook a structure from its pieces; seeded, deterministic) | write (asset) | Restores the previous cooked data. |
| `destruction_validate` (the issues above, for a structure or a scene) | read | |
| `destruction_report` (supports, load paths, weak points, cost, budget use) | read | |
| `destruction_preview` (collapse preview in a sandbox copy) | read | Never dirties the scene. |
| `destruction_damage` (typed damage at a fixed tick) | execute | Journaled; server-validated in multiplayer. |
| `destruction_reset` (structure back to cooked state) | destructive | Journaled; the inverse restores the diff. |

## Journal and save diff, model

- **Journal events** are fixed-width and ordered by tick and then sequence:
  - `damage { tick: u64, structure: u64, piece: u32, kind: u16, amount: f32, position: [f32; 3], direction: [f32; 3], source: u64 }`
  - `bond_broken { tick, structure, bond: u32 }`
  - `detached { tick, structure, island: [u32] with a u32 count }`
  - `settled { tick, structure, island, transform }`
  - `reset { tick, structure }`

  Their cost scales with events, not with building size.
- **Network fit:** the journal rides `Lane::GameplayReliable`. Authoritative moving chunks ride `Lane::StateUnreliable` with the existing interest filtering. Settled rubble sends one reliable final record and then nothing. Cosmetic debris is not replicated; the event's seed is enough. There is no second network stack.
- **Save diff and late join**, per damaged structure:
  - a cooked content hash (`u64`), so an intact structure costs a version check;
  - broken bond IDs, sorted, with a `u32` count;
  - detached islands with their settled transforms;
  - the journal tail.

- **Built (`engine_destruction::journal`):**
  - `JournalEvent` covers damage, bond broken, detached and reset. `encode_journal` and `decode_journal` use the fixed-width little-endian form, with the magic `PDJ1`, a version byte and `u32` counts.
  - `SaveDiff` (`PDS1`) holds the structure, the cooked content hash, the sorted broken bonds and the journal position. `Structure::save_diff` and `apply_diff` produce and apply it; `apply_diff` refuses other cooked data or unknown bonds and then changes nothing.
  - `StructureDef::content_hash` ignores listing order.
  - Decoding is bounded. Counts are checked against named caps and the bytes left before anything is allocated (a `u32::MAX` count is refused at once), and truncated, trailing, unknown or unsorted data is refused with structured issues.
  - Golden bytes are pinned in `tests/journal.rs`. The journal golden was written independently from this layout with Python `struct`, and it is identical native and on `wasm32-wasip1`.
- **Not built yet:** the `settled` record (it needs the 3D transform seam) and the journal tail with resume-after-ack (it comes with Phase 4 networking).

## Render seam (Antigravity's debris proof, hub #2581)

Antigravity's instanced debris proof is on the `lean-graphics-first-slice` branch at `4cc21a4`, not on main. It takes `DebrisChunkInput3d { stable_piece_id: u64, class, material_slot: u16, position_world: [f64; 3], rotation_quat: [f32; 4], scale, tint, bounding_radius_local }`, with three classes kept apart (`StructuralPiece`, `SettledRubble`, `CosmeticShard`) and cosmetic shards shed first. These match the plan's debris lifecycle, with one correction:

- A piece is named by the pair `(StructureId u64, PieceId u32)`, and that pair cannot be packed into one `u64` without loss. The render input should carry both IDs, for example `structure: u64, piece: u32`.
- Cosmetic shards have no stable piece ID. They are seeded from the journal event and are never saved or sent.

## Seams at HEAD, reviewed

- **3D scene:** `engine.transform` is 2D (`xy`, `z` for depth). There is no 3D transform or rotation component, no 3D scene component set, no Studio 3D editing and no MCP 3D tools. `engine_render`'s `mesh3d` feature renders meshes, but nothing drives it from scenes. The destruction model is dimension-agnostic and needs none of these to be tested. The 3D runtime needs all of them.
- **Physics:** optional `engine_physics_rapier2d` (rapier2d 0.36.1, enhanced determinism, `solver` feature) is the 2D seam for 2D A. There is no 3D physics, and no `rapier3d` in any `Cargo.toml`.
- **Networking:** the dedicated server is authoritative, the lanes match the journal and chunk split above, interest filtering exists, and the QUIC, WebTransport and WebSocket transports are shared. Destruction adds events and records, not a transport.
- **Save:** `engine_save::SaveArchive` stores game sections within `MAX_SAVE_BYTES`. The destruction save diff is one such section.

## 3D prerequisites that do not exist yet

These need to exist before any 3D destruction can be played:

- 3D scene components and transforms
- Studio and MCP 3D authoring
- a 3D rigid-body layer behind a Patina API (decision 1: Rapier 3D or our own)
- character collision in 3D
- cooked 3D assets (convex colliders and fracture hierarchies)

Phase 0 claims none of these.
