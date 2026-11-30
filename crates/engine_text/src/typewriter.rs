//! Typewriter reveal for dialogue text, with per-character callbacks for blips.

use serde::{Deserialize, Serialize};

/// Reveal speed and pacing. Deserializable so it can live in a theme or dialogue data file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypewriterConfig {
    /// Characters revealed per second. `0` or less (or infinity) reveals everything at once.
    pub chars_per_second: f32,
    /// Extra pause in seconds after any character in `pause_chars`.
    pub punctuation_pause: f32,
    /// Characters followed by `punctuation_pause` (default `.!?,;:`).
    pub pause_chars: String,
}

impl Default for TypewriterConfig {
    fn default() -> Self {
        Self {
            chars_per_second: 40.0,
            punctuation_pause: 0.0,
            pause_chars: ".!?,;:".to_owned(),
        }
    }
}

/// A character revealed by [`Typewriter::update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypedChar {
    /// Index in the text (spaces and line breaks count).
    pub index: usize,
    /// The character (callers usually skip blips for whitespace).
    pub ch: char,
}

/// Reveals `total` characters over time. Character `0` appears on the first update; character
/// `i` appears `1 / chars_per_second` seconds after character `i - 1` (plus the punctuation
/// pause when character `i - 1` is in `pause_chars`).
#[derive(Debug, Clone, PartialEq)]
pub struct Typewriter {
    config: TypewriterConfig,
    total: usize,
    revealed: usize,
    elapsed: f32,
    next_at: f32,
}

impl Typewriter {
    /// A typewriter for `total` characters at `chars_per_second`.
    pub fn new(total: usize, chars_per_second: f32) -> Self {
        Self::with_config(
            total,
            TypewriterConfig {
                chars_per_second,
                ..TypewriterConfig::default()
            },
        )
    }

    /// A typewriter for `total` characters with full pacing settings.
    pub fn with_config(total: usize, config: TypewriterConfig) -> Self {
        Self {
            config,
            total,
            revealed: 0,
            elapsed: 0.0,
            next_at: 0.0,
        }
    }

    /// Pacing settings.
    pub fn config(&self) -> &TypewriterConfig {
        &self.config
    }

    /// Changes the pacing (takes effect from the next character).
    pub fn set_config(&mut self, config: TypewriterConfig) {
        self.config = config;
    }

    /// Starts over for a new text of `total` characters.
    pub fn restart(&mut self, total: usize) {
        self.total = total;
        self.revealed = 0;
        self.elapsed = 0.0;
        self.next_at = 0.0;
    }

    /// Advances by `dt` seconds. `chars` is the text being revealed (indexable by character
    /// index; missing entries are reported as `' '`). `on_char` is called once per newly
    /// revealed character, in order. Returns how many characters were revealed.
    pub fn update(&mut self, dt: f32, chars: &[char], mut on_char: impl FnMut(TypedChar)) -> usize {
        if self.is_finished() {
            return 0;
        }
        let start = self.revealed;
        let cps = self.config.chars_per_second;
        if cps <= 0.0 || !cps.is_finite() {
            while self.revealed < self.total {
                self.reveal_next(chars, &mut on_char);
            }
            return self.revealed - start;
        }
        self.elapsed += dt.max(0.0);
        let interval = 1.0 / cps;
        while self.revealed < self.total && self.elapsed >= self.next_at {
            let ch = self.reveal_next(chars, &mut on_char);
            let pause = if self.config.pause_chars.contains(ch) {
                self.config.punctuation_pause.max(0.0)
            } else {
                0.0
            };
            self.next_at += interval + pause;
        }
        if self.is_finished() {
            self.elapsed = self.next_at;
        }
        self.revealed - start
    }

    fn reveal_next(&mut self, chars: &[char], on_char: &mut impl FnMut(TypedChar)) -> char {
        let index = self.revealed;
        let ch = chars.get(index).copied().unwrap_or(' ');
        self.revealed += 1;
        on_char(TypedChar { index, ch });
        ch
    }

    /// Reveals every remaining character at once without callbacks (a "skip" press).
    /// Returns how many characters were skipped.
    pub fn skip(&mut self) -> usize {
        let skipped = self.total - self.revealed;
        self.revealed = self.total;
        skipped
    }

    /// Number of characters currently visible.
    pub fn visible_chars(&self) -> usize {
        self.revealed
    }

    /// Total number of characters.
    pub fn total_chars(&self) -> usize {
        self.total
    }

    /// Whether every character is visible.
    pub fn is_finished(&self) -> bool {
        self.revealed >= self.total
    }

    /// Fraction revealed in `[0, 1]` (`1` for empty text).
    pub fn progress(&self) -> f32 {
        if self.total == 0 {
            1.0
        } else {
            self.revealed as f32 / self.total as f32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn reveals_at_the_configured_rate_with_callbacks_in_order() {
        let text = chars("Hello there");
        let mut tw = Typewriter::new(text.len(), 10.0);
        let mut seen = Vec::new();
        // First update reveals the first character immediately.
        assert_eq!(tw.update(0.0, &text, |c| seen.push(c)), 1);
        // 0.25 s later: characters at 0.1 and 0.2 appear.
        assert_eq!(tw.update(0.25, &text, |c| seen.push(c)), 2);
        assert_eq!(tw.visible_chars(), 3);
        // A long frame reveals many characters, each with its own callback.
        tw.update(0.5, &text, |c| seen.push(c));
        assert_eq!(tw.visible_chars(), 8);
        assert_eq!(
            seen.iter().map(|c| c.index).collect::<Vec<_>>(),
            (0..8).collect::<Vec<_>>()
        );
        assert_eq!(seen[5], TypedChar { index: 5, ch: ' ' });
        tw.update(10.0, &text, |c| seen.push(c));
        assert!(tw.is_finished());
        assert_eq!(seen.len(), text.len());
        assert_eq!(tw.update(1.0, &text, |_| panic!("no more chars")), 0);
        assert_eq!(tw.progress(), 1.0);
    }

    #[test]
    fn punctuation_pauses_and_skip() {
        let text = chars("a.bc");
        let mut tw = Typewriter::with_config(
            text.len(),
            TypewriterConfig {
                chars_per_second: 10.0,
                punctuation_pause: 0.3,
                ..TypewriterConfig::default()
            },
        );
        tw.update(0.0, &text, |_| {}); // 'a' at 0.0
        tw.update(0.1, &text, |_| {}); // '.' at 0.1
        assert_eq!(tw.visible_chars(), 2);
        tw.update(0.2, &text, |_| {}); // 'b' is due at 0.5
        assert_eq!(tw.visible_chars(), 2);
        tw.update(0.25, &text, |_| {}); // t = 0.55: 'b' (0.5) but not 'c' (0.6)
        assert_eq!(tw.visible_chars(), 3);

        let mut count = 0;
        assert_eq!(tw.skip(), 1);
        assert!(tw.is_finished());
        tw.update(1.0, &text, |_| count += 1);
        assert_eq!(count, 0);

        tw.restart(2);
        assert_eq!(tw.visible_chars(), 0);
        assert!(!tw.is_finished());
    }

    #[test]
    fn instant_speed_reveals_everything() {
        let text = chars("abc");
        let mut tw = Typewriter::new(3, 0.0);
        let mut n = 0;
        tw.update(0.0, &text, |_| n += 1);
        assert_eq!(n, 3);
        assert!(tw.is_finished());
        assert_eq!(Typewriter::new(0, 30.0).progress(), 1.0);
    }
}
