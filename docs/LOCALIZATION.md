# Localizing a 2D game

Enable the engine's `i18n` feature. Store an `engine_core::message::Message` containing the Fluent key and named string or number arguments. These types are available without a renderer. At startup, insert an `engine_text::i18n::Localizer` into the game's resources and load the game's FTL text for each language tag.

```rust
use engine_text::i18n::{Argument, Localizer, Message};
let en = "en".parse()?;
let mut locale = Localizer::new(en);
locale.load("en".parse()?, "guests = { $n ->\n [one] One guest\n *[other] { $n } guests\n }".into())?;
let mut message = Message::new("guests");
message.args.insert("n".into(), Argument::Number(4.0));
// Bind once. UiPlugin resolves on initial layout, catalog replacement or locale change.
tree.set_message(label_id, message);
resources.insert(locale);
```

Bind a typewriter line with `DialogueBox::set_message`. Give a world label both `Text2d` and the `Message` component. In Studio and MCP the reflected component ID is `engine.localized_text`. Its `key` and `args` fields support the Inspector, schema discovery, validation, dry-run and undo. A script sends a key to one player with `do patina.show_message(key: "guide-welcome", to: player)`. Clients resolve `DialogueCue::key` using their own locale. Legacy literal dialogue still loads.

`Localizer::select` changes language during play. A more general language tag and then the game's fallback supply missing translations. An unresolved key appears in brackets. Malformed catalog replacements preserve the last valid data. `Localizer::is_rtl` exposes text direction to the layout host. For game-specific date and number formats implement `FormatValues` and use `DATE($value)` and `NUMBER($value)` in FTL. Numeric arguments retain their type in plural selectors.

Run the menu and dialogue example, then press **L** to switch between English and Spanish and **P** to stretch the text. Its fixture checks every command and dialogue line against the actual bitmap font and panel dimensions.

```sh
cargo run -p engine --features i18n --example localized_menu
cargo xtask web-build --release --example localized_menu
cargo xtask loc-check crates/engine/examples/ui_audio_locales en crates/engine/examples/ui_audio_locales/content
```

The checker compares each `<language-tag>.ftl` catalog against the reference catalog and the keys in the content directory. It reports missing messages with their locales and hard-coded JSON UI strings or literal script dialogue with a source location. Supply your game's catalog and content paths to run the same check in CI.
