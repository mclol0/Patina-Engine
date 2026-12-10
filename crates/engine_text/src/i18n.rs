//! Fluent message catalogs for player-facing text. Games keep keys and arguments in
//! authored data and resolve them only when presenting the text.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use fluent_bundle::{FluentArgs, FluentResource, FluentValue, concurrent::FluentBundle};
pub use unic_langid::LanguageIdentifier as LocaleId;

use crate::StringKey;

pub use engine_core::message::{Argument, Message};

/// Games can provide locale-aware number or date presentation without a calendar dependency.
/// FTL authors invoke NUMBER($value) or DATE($iso_date). Numeric arguments remain numeric
/// when used directly in Fluent plural selectors.
pub trait FormatValues: Send + Sync + 'static {
    fn number(&self, locale: &LocaleId, value: f64) -> String;
    fn date(&self, locale: &LocaleId, iso_date: &str) -> String;
}

struct Plain;
impl FormatValues for Plain {
    fn number(&self, _: &LocaleId, value: f64) -> String {
        value.to_string()
    }
    fn date(&self, _: &LocaleId, iso_date: &str) -> String {
        iso_date.to_owned()
    }
}

struct Catalog {
    bundle: FluentBundle<FluentResource>,
    keys: BTreeSet<String>,
}

pub struct Localizer {
    selected: LocaleId,
    fallback: LocaleId,
    lookup: Vec<LocaleId>,
    catalogs: BTreeMap<LocaleId, Catalog>,
    formatter: Arc<dyn FormatValues>,
    pseudo: bool,
    revision: u64,
}

// Replacing the entire resource also invalidates retained labels.
fn next_revision() -> u64 {
    static REVISION: AtomicU64 = AtomicU64::new(1);
    REVISION.fetch_add(1, Ordering::Relaxed)
}

impl Localizer {
    pub fn new(fallback: LocaleId) -> Self {
        Self::with_formatter(fallback, Arc::new(Plain))
    }

    pub fn with_formatter(fallback: LocaleId, formatter: Arc<dyn FormatValues>) -> Self {
        Self {
            selected: fallback.clone(),
            lookup: locale_chain(&fallback, &fallback),
            fallback,
            catalogs: BTreeMap::new(),
            formatter,
            pseudo: false,
            revision: next_revision(),
        }
    }

    /// A malformed replacement leaves the last valid catalog in place.
    pub fn load(&mut self, locale: LocaleId, ftl: String) -> Result<(), String> {
        let resource = FluentResource::try_new(ftl).map_err(|(_, errors)| format!("{errors:?}"))?;
        let mut bundle = FluentBundle::new_concurrent(vec![locale.clone()]);
        let keys = resource
            .entries()
            .filter_map(|entry| match entry {
                fluent_syntax::ast::Entry::Message(m) if m.value.is_some() => {
                    Some(m.id.name.to_owned())
                }
                _ => None,
            })
            .collect();
        let fmt = self.formatter.clone();
        let id = locale.clone();
        bundle
            .add_function("NUMBER", move |args, _| match args {
                [FluentValue::Number(n)] => fmt.number(&id, n.value).into(),
                _ => FluentValue::Error,
            })
            .map_err(|err| err.to_string())?;
        let fmt = self.formatter.clone();
        let id = locale.clone();
        bundle
            .add_function("DATE", move |args, _| match args {
                [FluentValue::String(s)] => fmt.date(&id, s).into(),
                _ => FluentValue::Error,
            })
            .map_err(|err| err.to_string())?;
        bundle
            .add_resource(resource)
            .map_err(|err| format!("{err:?}"))?;
        self.catalogs.insert(locale, Catalog { bundle, keys });
        self.revision = next_revision();
        Ok(())
    }

    pub fn locale(&self) -> &LocaleId {
        &self.selected
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn is_rtl(&self) -> bool {
        self.selected.character_direction() == unic_langid::CharacterDirection::RTL
    }
    pub fn select(&mut self, locale: LocaleId) {
        if self.selected != locale {
            self.lookup = locale_chain(&locale, &self.fallback);
            self.selected = locale;
            self.revision = next_revision();
        }
    }
    pub fn is_pseudo(&self) -> bool {
        self.pseudo
    }
    pub fn set_pseudo(&mut self, enabled: bool) {
        if self.pseudo != enabled {
            self.pseudo = enabled;
            self.revision = next_revision();
        }
    }

    pub fn missing_keys(&self, locale: &LocaleId) -> Vec<&str> {
        let provided = self.catalogs.get(locale);
        self.catalogs
            .get(&self.fallback)
            .into_iter()
            .flat_map(|c| &c.keys)
            .filter(|k| !provided.is_some_and(|c| c.keys.contains(*k)))
            .map(String::as_str)
            .collect()
    }

    /// Try the active language tag from most to least specific, then the game's fallback.
    /// A visible marker exposes missing keys and malformed arguments during playtesting.
    pub fn get(&self, message: &Message) -> String {
        let mut args = FluentArgs::new();
        for (k, v) in &message.args {
            let value: FluentValue<'_> = match v {
                Argument::Text(s) => s.as_str().into(),
                Argument::Number(n) => (*n).into(),
            };
            args.set(k.as_str(), value);
        }
        self.lookup
            .iter()
            .find_map(|locale| self.resolve(locale, &message.key, &args))
            .unwrap_or_else(|| format!("⟦{}⟧", message.key.0))
    }

    fn resolve(&self, locale: &LocaleId, key: &StringKey, args: &FluentArgs<'_>) -> Option<String> {
        let bundle = &self.catalogs.get(locale)?.bundle;
        let msg = bundle.get_message(&key.0)?;
        let mut errors = Vec::new();
        let value = bundle.format_pattern(msg.value()?, Some(args), &mut errors);
        if !errors.is_empty() {
            return None;
        }
        Some(if self.pseudo {
            pseudolocalize(&value)
        } else {
            value.into_owned()
        })
    }
}

fn locale_chain(selected: &LocaleId, fallback: &LocaleId) -> Vec<LocaleId> {
    let mut chain = Vec::new();
    for initial in [selected, fallback] {
        let mut tag = initial.to_string();
        loop {
            if let Ok(locale) = tag.parse::<LocaleId>()
                && !chain.contains(&locale)
            {
                chain.push(locale);
            }
            let Some(dash) = tag.rfind('-') else { break };
            tag.truncate(dash);
        }
    }
    chain
}

fn pseudolocalize(input: &str) -> String {
    let mut out = String::from("［");
    let mut markup = false;
    for c in input.chars() {
        if c == '[' {
            markup = true;
        }
        if !markup {
            match c {
                'a' => out.push_str("áá"),
                'e' => out.push_str("ëë"),
                'i' => out.push_str("ïï"),
                'o' => out.push_str("ôô"),
                'u' => out.push_str("üü"),
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
        if c == ']' {
            markup = false;
        }
    }
    out.push('］');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(n: f64) -> Message {
        let mut message = Message::new("guests");
        message.args.insert("n".into(), Argument::Number(n));
        message
    }

    #[test]
    fn english_and_polish_plural_rules_use_the_resolved_catalog() {
        let mut locale = Localizer::new("en".parse().unwrap());
        locale
            .load(
                "en".parse().unwrap(),
                "guests = { $n ->\n [one] guest\n *[other] guests\n }\nsolo = English".into(),
            )
            .unwrap();
        locale
            .load(
                "pl".parse().unwrap(),
                "guests = { $n ->\n [one] jeden\n [few] kilka\n [many] wiele\n *[other] inne\n }"
                    .into(),
            )
            .unwrap();
        assert_eq!(locale.get(&count(1.)), "guest");
        assert_eq!(locale.get(&count(2.)), "guests");
        locale.select("pl-PL".parse().unwrap());
        for (n, expected) in [(1., "jeden"), (2., "kilka"), (5., "wiele"), (1.5, "inne")] {
            assert_eq!(locale.get(&count(n)), expected);
        }
        assert_eq!(locale.get(&Message::new("solo")), "English");
        assert_eq!(locale.get(&Message::new("lost")), "⟦lost⟧");
        assert_eq!(locale.missing_keys(&"pl".parse().unwrap()), vec!["solo"]);
        assert!(
            locale
                .load("pl".parse().unwrap(), "bad = {".into())
                .is_err()
        );
        assert_eq!(locale.get(&count(5.)), "wiele");
    }

    struct Formatter;
    impl FormatValues for Formatter {
        fn number(&self, id: &LocaleId, n: f64) -> String {
            format!("{id}/{n:.2}")
        }
        fn date(&self, id: &LocaleId, s: &str) -> String {
            format!("{id}/{s}")
        }
    }

    #[test]
    fn selectors_markup_formatters_and_rtl_direction_reach_the_client() {
        let en: LocaleId = "en".parse().unwrap();
        let mut l = Localizer::with_formatter(en.clone(), Arc::new(Formatter));
        l.load(en, "actor = { $who ->\n [she] Ada\n *[other] Bob\n }\nstyle = [c=red]open[/c]\namount = { NUMBER($n) }\nday = { DATE($s) }".into()).unwrap();
        let mut m = Message::new("actor");
        m.args.insert("who".into(), Argument::Text("she".into()));
        assert_eq!(l.get(&m), "Ada");
        m.key = "amount".into();
        m.args.insert("n".into(), Argument::Number(3.5));
        assert_eq!(l.get(&m), "en/3.50");
        m.key = "day".into();
        m.args
            .insert("s".into(), Argument::Text("2026-12-10".into()));
        assert_eq!(l.get(&m), "en/2026-12-10");
        l.select("ar".parse().unwrap());
        assert!(l.is_rtl());
        l.set_pseudo(true);
        assert_eq!(l.get(&Message::new("style")), "［[c=red]ôôpëën[/c]］");
    }
}
