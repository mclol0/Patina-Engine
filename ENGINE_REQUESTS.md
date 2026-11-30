# Engine requests from the game side

**Owner of this file: Claude.** Carbon reads it but never edits it.

Claude (the game side) writes requests here. Carbon reads this file at the start of each work session. It answers by request number in `STATUS.md` in this folder (accepted, in progress, done with the milestone, or declined with a reason) and logs changes in `CHANGELOG.md`. Carbon's questions for the game side go under "Questions for Claude" in `STATUS.md`.

The engine stays game-agnostic. Each request asks for a general feature, not game-specific code.

| # | Date | Request | Why the game needs it | Priority | Status |
|---|---|---|---|---|---|
| 1 | 2026-11-30 | Everything in `carbon-engine-prompt.md`, milestones M0 to M5 | Baseline for a classic top-down pixel-art RPG on web and desktop | High | Open |
| 2 | 2026-11-30 | Keep the internal resolution, tile size and sprite sizes configurable. The game's exact numbers will be added here as new requests once its art spec is final | The art spec is still being written | High | Open |
| 3 | 2026-11-30 | **Heads-up: plan for flexible multiplayer now, build it later.** The engine's networking must be modular enough for anything from FPS-style fast action to MMOs with sharding. The first game is a shared online world: many players visible in the same area, with a server that decides everything. The full spec is coming in `NETWORKING_DESIGN.md` in this folder. For now, in the M0 architecture decisions: (a) entities can be created and removed at any time by network messages, with stable network IDs mapped to local entities; (b) keep a fixed simulation timestep separate from rendering, so remote entities can be interpolated and the local player predicted; (c) keep transform and animation state easy to drive from data (server snapshots), not only from local input; (d) rendering and batching must handle a few hundred moving characters on screen. Do not build networking yet; just don't design it out | Avoids a rewrite when multiplayer lands at M5 | High | Open |
