> **Retired design.** Patina ships as a standalone engine and editor. This document is historical and must not be used to design or integrate engine features. See the [current roadmap](../../TODO.md).

# Patina platform: visual direction

**Owner:** Claude (visual design). **Product brief:** [patina-platform.md](../design/patina-platform.md) (product lead). **Design system:** [Patina Studio design system](../studio-design/design-system.md). **Status:** v1, 2026-11-30. Task T-33.

The Patina platform is the web hub and the desktop client around Patina Studio. Players discover a game, open its page and play it. Creators open the same game in Studio, change it and publish a release to that page. "Patina Hub" is a working name. These mockups use only **Patina** as the brand.

![Contact sheet](preview.png)

| Screen | File | What it proves |
|---|---|---|
| a. Discover (web) | [discover.png](discover.png) | hero, Trending, New and Made in Patina shelves, search and filters, the friends-online rail, the game room, the safety note |
| b. Game page (web) | [game-detail.png](game-detail.png) | Keepkin: Play, **Play in browser** / **Play on desktop**, screenshots, About, tags, creator, release and notes, pinned libraries, forum, guides, game room, ratings, Report |
| c. After Play (web) | [play-launching.png](play-launching.png) | the launch panel: release check, download, server region, the friend's joinable session, chat default, Cancel |
| d. Publish (web) | [creator-publish.png](creator-publish.png) | project content checks, the platform-selected Patina Player, tested targets, release notes, **Public / Unlisted / Private** with plain explanations, content questions, **Publish unlisted**, Save draft, private preview, releases with rollback |
| e. Desktop Library | [desktop-library.png](desktop-library.png) | installed and played games, game updates kept apart from the client's own update, verified sizes, offline play, friends playing, presence panel, forum replies and guides |
| f. Desktop Create | [desktop-create.png](desktop-create.png) | Your projects (Keepkin as the sample, build status, visibility pills), New from template, **Open in Patina Studio**, your libraries, recent activity |

All names, numbers, reviews and links are fictional (`patina.example` is a reserved example domain). The only real art is Keepkin's, from `MonsterGame/assets/art-tests`. The other covers are small pixel scenes drawn by `tools/make_assets.py` to stand in for creator uploads.

## 1. One product, three surfaces

The web hub, the desktop client and Studio share the Studio tokens, type, icons and states. Nothing on the platform introduces a new colour.

- **Verdigris** is for choosing and navigating: the active nav item, selected filters, the chosen visibility, links, focus.
- **Copper** is for the game itself: Play, "playing now", a friend in a game, unread counts, the Unsaved and Draft markers. It is the one warm colour on a cool page, so the Play button is always the first thing you see.
- **Status colours** keep their Studio meaning: green means live or OK, amber means it needs attention, red means it's broken or blocked, and blue is information such as Unlisted.
- **Type:** Inter for the UI and JetBrains Mono for anything a person might type or compare: versions, sizes, paths, links, build IDs. Page titles are 30 px, game titles on their own page are 40 px, and the hero title is 44 px. The body text is 15 px, as in Studio.
- **Chrome:** the web hub has a 64 px top bar (Discover, Library, Create, Community, search, the desktop-app link, notifications, messages, account). The desktop client uses Studio's 44 px title bar, a 248 px left nav (Discover, Library, Create, Community, Friends, then Forums, Guides, Libraries, Messages, and a Patina Studio card) and Studio's status bar. Pages keep the same content and component names across both surfaces.
- **Not a clone.** No storefront prices, no "items" economy, no achievement walls, no avatars in 3D, no dark-red or electric-blue gamer palette. The identity comes from pixel-art covers framed in calm verdigris-grey, copper Play, and the creator credited on every card.

## 2. Voice

Friendly, plain and specific. Talk like a helpful person at a game club, not like a store.

- Say what happens: "Anyone with the link can play. It never appears in Discover." Not "Limited discoverability".
- Use the player's words: "Play", "Join", "Update", "Your projects". Not "Launch instance" or "Sync entitlement".
- Credit people: "by Willowstep Collective", "Guide by fernhollow". The platform is the stage, not the star.
- Numbers are honest and live: "1,284 playing", "2 new replies". No "🔥 HOT" badges, no fake scarcity, no countdowns except real events (a game jam).
- Sentence case, verbs on buttons, one idea per sentence. Errors say what failed and offer another way ("macOS builds are not available yet. Play in the browser instead.").

**Homepage tone.** Discover opens on a person-made game, not an ad. The hero rotates between featured games and community moments (a game jam, a new guide). It always offers Play first, then "View game". The subtitle "Small worlds made by people like you" makes the point that players can become creators, and a **Made in Patina** shelf gives first games from new creators a place on the front page.

## 3. Creators and players

Players and creators use the same pages. Their roles change what's on them.

| | Players see | Creators see |
|---|---|---|
| Game page | Play first, then ways to play, friends here, community, ratings | an **Edit page** / **Open in Studio** bar, and release and visibility status (not shown in the mocks) |
| Library vs Create | **Library**: games they own or played, install and update state, offline play | **Create**: projects (local and linked), build status, visibility pill, Open in Patina Studio, publish |
| Releases | the current release and its notes | every release, draft, private preview, rollback, the tested targets |
| Community | forums, guides, game room, friends | the same, plus moderation of their game's room and forum, and reports |

Rules:
- A creator's name is a link on every card, page and guide. Teams show as one name with a member count, such as "Team of 2".
- Drafts are always private. Publishing has to be chosen, never implied. **Publish** names the visibility it will apply ("Publish unlisted").
- The player's **Library** and Studio's **Files** panel are different things with different icons: `library` (a shelf) for the player's games, `folder` for a project's files. Never call the Studio explorer "Library".
- Every release page advertises only the targets the team has actually tested. A target that isn't available shows its reason and another way to play.
- Creators upload **project content** only: maps, sprites, sounds and `.pscript` files. Patina chooses the player. The publish page shows it as a read-only pill, "Runs on Patina Player 0.4 (selected by Patina)", with a lock. No screen asks for, or suggests uploading, JavaScript, Wasm or a runtime archive.
- A private game never appears in Discover, search, rankings or anyone else's shelves. In these mocks *Paper Skies* is private and appears only in the invited player's Library; Discover shows public games only.

## 4. Cards and grids

**Game card** (the most-repeated element):
- Cover at 16:9 with 12 px corners and a 1 px `border.default` frame. Pixel art is shown with nearest-neighbour scaling, and illustrated art is smoothed. **Nothing is baked into the cover art:** the title, creator and badges are UI, so they stay readable and translatable.
- Overlays only in two corners, on an 82% dark chip: top-left shows **where it plays** (Web, Desktop), and bottom-right shows **live players** with a green dot. An Unlisted or Private game shows its visibility pill instead of live players.
- Under the cover: title (16/650, one line), creator with their avatar (13.5 px, the name in `text.secondary`), then up to three tags. The **age label always comes first** and has an outline instead of a fill (All ages, 10+, 13+, 16+).
- Hover: the border goes to `border.control`, an e2 shadow appears and the card lifts by 2 px. Focus: the 2 px focus ring. The whole card is one link; Play buttons appear on larger cards only.

**Grid:**
- 32 px page margins on the web, 18 px gaps between cards, 28 px between shelf columns.
- A shelf is one row with a header (icon in `accent.text`, title 19/650, a one-line subtitle in `text.tertiary`, "See all" and arrow buttons). At 1920 px a full-width shelf holds 6 cards; New and Made in Patina share a row with 3 each.
- The friends rail is 336 px on Discover and in the desktop client. Below 1440 px it collapses into the Friends button in the header.
- Hero: one featured slot (16 px corners, the art behind a left-to-right shade so the text sits on a solid area) and two side cards for community moments. The pager dots show how many slides exist.
- Lists (Library, releases, activity) use full-width rows with a 112 × 63 cover, rather than cards, when the information is about *state* (installed, update ready, last played).

**Ratings.** One 0–5 star scale with half stars in `warning`, the average in large type, and a 5-bar breakdown. Only players with at least 30 minutes of play can rate, and the page says so.

## 5. Community, trust and safety

The UI makes safety visible and boring: always in the same places, never hidden behind a tiny menu, never framed as a threat.

**Always visible:**
- **Report** (flag icon and text) on every game page, profile, forum post, guide and chat message. It sits at the right end of the action row, in `text.tertiary`, so it is available but not alarming.
- **Block** next to Report on people (a profile, a friend request's ⋯ menu, a chat message). Blocking ends direct messages and invitations and hides presence both ways, as the platform brief says.
- **Mute** in game rooms and chat.
- A one-line **safety footer** in the friends rail and the launch panel that states the current setting in plain words ("Only friends can message you", "Game room chat is set to friends only for you") with a **Change** link.
- Moderated rooms say so ("34 chatting · moderated"). A resolved report shows up in the creator's activity feed.

**Age-appropriate defaults:**
- Accounts under 13 start with: direct messages from friends only, game room chat off (or friends only), presence shown to friends only and without the game name, friend requests from friends of friends only, and the **All ages** filter switched on in Discover (the first filter, shown as on, so it is easy to see and change).
- Accounts 13 to 17: messages from friends, game rooms on in moderated rooms, presence to friends.
- Each game's age label comes from the creator's **content questions** (fights, talking to strangers, scary content, purchases). The answers also set the safety defaults players get and what moderators review against.
- Unlisted and private games are never shown to people who were not sent the link or invited. A friend's "Playing" status hides the game name when that game is private.

**Presence** uses shape and words as well as colour: a filled green dot for Online, a copper dot plus "Playing *game*" in copper for In game, an amber ring for Away, grey for Offline. A friend in a game you can join shows **Join**. A session you can't join shows **Ask to join**. A stale invite shows an actionable message.

**Unlisted links.** The share link exists only after a successful publish. Before that, the publish page shows the link row disabled with "Available after publishing" and offers a separate, clearly labelled **Private preview (collaborators only)** link that only the team can open.

**Joinable sessions.** The launch panel shows when a friend is in the same release's session with room, and offers "Join their session" as a switch that defaults to on only when you were invited.

## 6. Libraries and releases

- A **library** is a named, versioned package of Patina Script behaviours. It always appears with its exact version in the code font, inside a pill (`dialogue-kit 1.2.0`). When a release pins it, the pill shows a lock.
- A newer library version shows as an activity item ("dialogue-kit 1.3.0 is out. Keepkin pins 1.2.0") with **Review the upgrade**. It never upgrades silently.
- A **release** shows its version, age, notes and build ID. The current release has a verdigris **Current** pill and a draft has a copper **Draft** pill. Rollback is a link on older releases.

## 7. Updates

Game updates and the client's own update look and live in different places, so a player never confuses them.

- **Game updates** belong to a game. They sit on the game's row or card in an amber/copper treatment and name the game and version: "Game update: Keepkin 0.4.2 is available. Update before playing". The game's own Play and Update buttons stay next to them.
- **The client update** belongs to Patina. It is one blue (info) card at the bottom of the desktop nav, above the Patina Studio card, plus a status-bar note: "Patina 0.1.1 is ready. Applies the next time Patina restarts. Open drafts and game sessions are kept." It never forces a restart; **Restart now** is a secondary button.
- Every download shows its size and a small green **Verified** check once the digest matches, for example "12 MB · Verified". An update that fails verification is never applied; it shows an error and offers to download again.

## 8. Re-render

```sh
python docs/platform-design/tools/make_assets.py   # Keepkin screenshots, generated covers and avatars
python docs/platform-design/tools/build.py         # pages + all PNGs (headless Edge or Chrome)
python docs/platform-design/tools/build.py render discover.png
```

The build reuses Studio's `tokens.css`, `studio.css`, icons and renderer read-only and adds `mockups/platform.css` and `icons/` (24 platform icons in the Studio style: bell, users, heart, star, flag, shield, globe, link, upload, download, chat, forum, compass, gamepad, filter, share, block, monitor, browser, home, server, trophy, library, calendar). Pages are standalone (CSS and icons inlined). Images are relative files in `mockups/assets`.

## 9. Still open

- Desktop nav: the request said "Home" for the first item. The platform brief names it **Discover**, so the mocks use Discover on both surfaces.
- Mobile and narrow web layouts, the light theme, profiles, a forum thread, the chat window and the moderation queue are not drawn yet.
- The fictional covers are procedural placeholders. Real creator covers will vary a lot more in colour; the card frame and dark overlay chips are designed for that.
- The creator view of the game page (Edit page / Open in Studio bar) is described but not drawn.
