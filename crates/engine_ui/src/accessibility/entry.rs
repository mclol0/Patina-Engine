use engine_platform::ui_access::Input;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEntry {
    value: String,
    at: usize,
    anchor: usize,
    preedit: String,
}
impl TextEntry {
    pub fn new(value: String) -> Self {
        let at = value.len();
        Self {
            value,
            at,
            anchor: at,
            preedit: String::new(),
        }
    }
    pub fn value(&self) -> &str {
        &self.value
    }
    /// The composition belongs to the display until the platform commits it.
    pub fn display(&self) -> String {
        if self.preedit.is_empty() {
            return self.value.clone();
        }
        format!(
            "{}{}{}",
            &self.value[..self.at.min(self.anchor)],
            self.preedit,
            &self.value[self.at.max(self.anchor)..]
        )
    }
    /// UTF-8 offsets in the displayed string. The active selection or composition is underlined.
    pub(crate) fn marks(&self) -> (usize, std::ops::Range<usize>) {
        let start = self.at.min(self.anchor);
        if self.composing() {
            let end = start + self.preedit.len();
            (end, start..end)
        } else {
            (self.at, start..self.at.max(self.anchor))
        }
    }
    pub fn composing(&self) -> bool {
        !self.preedit.is_empty()
    }
    pub fn edit(&mut self, input: Input) -> bool {
        let left = self.value[..self.at]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.value[self.at..]
            .graphemes(true)
            .next()
            .map_or(self.at, |g| self.at + g.len());
        let range = self.at.min(self.anchor)..self.at.max(self.anchor);
        let has_selection = !range.is_empty();
        match input {
            Input::Select { start, end } => {
                // DOM selections use UTF-16 code units. Snap partial graphemes to their start.
                let offset = |position: u32| {
                    let mut units = 0u64;
                    for (byte, grapheme) in self.value.grapheme_indices(true) {
                        units += grapheme.encode_utf16().count() as u64;
                        if units > u64::from(position) {
                            return byte;
                        }
                    }
                    self.value.len()
                };
                self.anchor = offset(start);
                self.at = offset(end);
                self.preedit.clear();
                return true;
            }
            Input::SetValue { value } => {
                if value.len() > 4096 || value.chars().any(char::is_control) {
                    return false;
                }
                self.at = value.len();
                self.value = value;
            }
            Input::Commit { text } => {
                if text.len() > 4096usize.saturating_sub(self.value.len() - range.len())
                    || text.chars().any(char::is_control)
                {
                    return false;
                }
                self.at = range.start + text.len();
                self.value.replace_range(range, &text);
            }
            Input::Preedit { text } => {
                if text.len() > 4096 || text.chars().any(char::is_control) {
                    return false;
                }
                self.preedit = text;
                return true;
            }
            Input::CancelComposition => {
                self.preedit.clear();
                return true;
            }
            Input::Backspace | Input::Delete if has_selection => {
                self.at = range.start;
                self.value.replace_range(range, "");
            }
            Input::Backspace => {
                self.value.replace_range(left..self.at, "");
                self.at = left;
            }
            Input::Delete => self.value.replace_range(self.at..right, ""),
            Input::Left => self.at = if has_selection { range.start } else { left },
            Input::Right => self.at = if has_selection { range.end } else { right },
            Input::Home => self.at = 0,
            Input::End => self.at = self.value.len(),
            _ => return false,
        }
        self.anchor = self.at;
        self.preedit.clear();
        true
    }
}
