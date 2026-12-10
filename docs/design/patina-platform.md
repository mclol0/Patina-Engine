> **Retired design.** Patina ships as a standalone engine and editor. This document is historical and must not be used to design or integrate engine features. See the [current roadmap](../../TODO.md).

# Patina's game hub and desktop client

**Product direction · 2026-11-30.** A player discovers a game, opens its page, and plays it. A creator opens the same game's project in Patina Studio, changes a behavior in Patina Script, tests it, and publishes an update to that page. Guides, reusable libraries and a community around each game let players become creators. “Patina Hub” is a working name.

## The first playable release

1. A creator signs in, creates a game page and opens a project in Studio. Working drafts are private. The creator edits a character's greeting in Cards or Text, presses Play, then stops the preview.
2. **Publish** shows the game, proposed version, release notes, tested targets and visibility. Studio uploads typed project content into a private draft. The service binds it to a compatible operator-built player. The creator previews this release, selects **Publish unlisted**, and receives one shareable link.
3. A second person opens that link in a fresh browser. The page credits the creator, describes the game and offers **Play in browser** when the release supports that browser. A supported installed desktop client offers **Play on desktop**. Each player sees the greeting from the selected release.
4. The creator makes the game public. It appears in Discover and on the creator's public profile. A second release changes the greeting. A rollback directs new launches to the previous release. Both release records retain their notes and build identities.

Use a tiny original talking-character project as the first publishing fixture. Repeat the acceptance flow with Keepkin when its player client is ready. This lets the platform and game advance independently.

## Visibility, identity and launch

Publication selects a current release. Visibility controls who can find the game and retrieve that release. The owner and authorized collaborators can preview drafts. A studio role gives a collaborator publishing rights explicitly.

| Game visibility | Discovery | Page, build and new-session access |
| --- | --- | --- |
| Private | Creator dashboard and explicit invitees' libraries | Check the signed-in account's membership or invitation on each request. The creator decides which releases collaborators can preview. |
| Unlisted | Omit from public profiles, search, rankings, feeds and sitemaps | Anyone holding the share link can reach the published release. The publish screen explains that recipients can share the link. |
| Public | Include the published page in Discover, search and eligible creator profiles | Visitors can view and play the published release. A game can require an account for multiplayer or synced saves. |

Use stable account, game and release IDs. Display names and page titles can change. The game page, Studio and the desktop library show the same current release. On a change to private or a withdrawal, enforce the new decision on fresh page, artifact and session requests, including old links. Use short-lived authorizations for private builds. Previously downloaded copies can remain on a player's device. Show an unavailable target with its reason and another supported way to play.

## What the desktop client adds

**Discover**, **Library**, **Friends** and **Create** share accounts and game pages with the web. A player can install, verify, repair, update or remove a compatible game. The library shows the installed release and whether offline play is supported. A creator sees local and linked projects and can open the selected project directly in Studio. Installing a game and acquiring its editable source are separate choices made by the publisher.

Use a game/release identifier for browser-to-desktop handoff. The client resolves a validated artifact for its own OS and architecture, checks its digest and starts the installed runtime. It can offer a normal install path if no desktop client responds. Studio remains usable for local creation without a hub account. Validate the native flow first on Windows and mark each additional target ready when its own package and launch have been exercised.

## Community and reusable work

| Surface | What a member can do | Acceptance example |
| --- | --- | --- |
| Friends | Request, accept, remove, block, choose presence and invite a friend to a session | Two accounts accept a request and join the same eligible session. A stale invite produces an actionable message. Blocking ends direct chat and invitations. Hidden presence keeps the current game private. |
| Forums and chat | Open a game discussion, reply to a thread, or use a game room for live conversation. Friends can exchange direct messages according to their contact settings. | Conversation history survives reconnect, preserves authors and reply order, and displays one copy of each message. Game moderators can act on reports in their own community. |
| Guides | Publish illustrated tutorials linked to a game, library or Patina Script version. Discover them from that item's page and Studio Help. | A reader follows the talking-character tutorial from the game page. After an edit, the original link shows the revision and applicable version. Built-in F1 language help remains available offline. |
| Libraries | Publish a named, versioned package of Patina Script behaviors, docs, examples and optional assets. Declare engine/language compatibility, dependencies and license. | Pin a library in a project, use its behavior in Cards and Text, publish a newer library, then reproduce the old game. An explicit upgrade changes the preview. Incompatible upgrades explain the conflict and preserve the working version. |

Separate game ownership, forum moderation and platform administration. Apply the same membership and block decisions across search, presence, game invitations and chat delivery. Include report, mute, block, rate limits and a moderation queue with the first shared community release. Keep published games on an execution origin separate from account pages, and expose only the engine capabilities the host grants.

## Implementation boundaries

| Owner of the data | First implementation seam |
| --- | --- |
| Studio and exporter | A generic authored-project exporter emits validated maps, prefabs, scripts and media. The service selects a tested runtime for each supported target. Record build ID, project ID, engine and script versions, canonical entry scene, target/architecture, required capabilities, size, digest and pinned packages. Keep account credentials out of project files. |
| Hub service | Own accounts, team roles, pages, immutable releases and the current release pointer. Start with one service, relational data and artifact storage. Upload and validate completely before switching the pointer. Repeating a publish after a dropped response must return the same release. |
| Web and desktop launchers | Resolve an allowed release through the same service. Select a compatible target and verify the build. A 2D game, hybrid diorama and future full 3D game use this contract. This preserves the [3D Studio roadmap](studio-map-editor.md) and [renderer design](../adr/0002-renderer-structure-pixel-perfect-and-3d-path.md). |
| Multiplayer host | A release can declare its server protocol and request a session. A session directory returns an endpoint and expiring join ticket for that release. The game's server owns simulation, saves and admission. Add process supervision and compatible-session routing before offering managed multiplayer. |
| Community and registry | Start as modules of the hub service with their own records and permissions. Guides reference stable IDs, library versions are immutable, and project lockfiles pin exact content. Project-local game code stays independent of the public community service. |

**Existing implementation.** The native editor accepts `--scene`, `--start-screen` and workspace options. The engine can run standalone examples and package a named browser example through `cargo xtask web-build`. The existing asset manifest resolves resource files and bundles. Keepkin has a session-aware authoritative server library with in-process transport. The project exporter, account service, release catalog, desktop client and persistent multiplayer host are new work. [Studio entry point](../../crates/engine_editor/src/main.rs) · [Web build tool](../../tools/xtask/src/main.rs) · [Asset resolver](../../crates/engine_assets/src/lib.rs)

## Milestones and evidence

| Milestone | Demonstration that closes it |
| --- | --- |
| P1 · Web publishing | On a local service, two independent browser sessions exercise account sign-in, draft/preview, publish by link, discovery and privacy changes. A real exported interactive project runs in the browser. Verify old links after withdrawal, a retried upload, a failed replacement and rollback. |
| P2 · Desktop | From the same release page open a compatible installed game and verify the running build ID and greeting. Then reopen the creator's authorized local project in Studio. Test a cancelled handoff, interrupted update, unsupported platform and offline launch of an installed offline-capable game. |
| P3 · Social and hosting | Two friends join the same authorized game session. Reconnect chat, reply in a forum, update a guide, block an account and process a report. A private session stays private even if a friend forwards an invite link. |
| P4 · Libraries | Publish two library versions, build with the first pinned, upgrade explicitly, and replay the previous published release. Verify deterministic dependency resolution and a useful compatibility error from Studio. |

The first local service and sample can use development accounts and local artifact storage. A public deployment is a separate milestone with a chosen host, domain, identity provider, operational recovery and community moderation ownership. Every shared public, unlisted or private preview follows the same execution policy. Only the operator build channel supplies executable web players. Each release page should advertise only targets that the team has actually run. [Public browser entry and release gates](patina-web-entry.md)
