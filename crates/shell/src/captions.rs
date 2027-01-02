//! The words being spoken, for a sighted person. A few lines at a time follow
//! the voice and go away a few seconds after it ends.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::picture::wrap;

/// How many lines are shown at a time.
const LINES: usize = 3;

/// How long a caption stays when the speech is over.
pub const STAYS: Duration = Duration::from_secs(4);

/// Words that are being spoken, and how far the voice has got.
pub struct Caption {
    words: String,
    heard: Arc<AtomicBool>,
}

impl Caption {
    pub fn new(words: &str, heard: Arc<AtomicBool>) -> Self {
        let words = words.into();
        Self { words, heard }
    }

    pub fn is_over(&self) -> bool {
        self.heard.load(Ordering::Acquire)
    }

    pub fn lines(&self, columns: usize) -> Vec<String> {
        lines(&self.words, 0, columns)
    }
}

/// The lines to show when the voice has reached this place in the words, given
/// in bytes. They change only when the voice has read all of them.
fn lines(words: &str, reached: usize, columns: usize) -> Vec<String> {
    let letters = |text: &str| {
        let shown = |c: &char| !c.is_whitespace() && !c.is_control();
        text.chars().filter(shown).count()
    };
    let mut before = letters(words.get(..reached).unwrap_or(words));
    let all = wrap(words, columns, "");
    let mut pages = all.chunks(LINES);
    let page = pages.find(|page| {
        let length = page.iter().map(|line| letters(line)).sum();
        let found = before < length;
        before = before.saturating_sub(length);
        found
    });
    page.or(all.chunks(LINES).last())
        .unwrap_or_default()
        .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: &str = "one two three four five six seven eight nine ten";

    #[test]
    fn follows_the_voice_a_few_lines_at_a_time() {
        let at = |word: &str| lines(WORDS, WORDS.find(word).unwrap(), 9);
        let first = ["one two", "three", "four five"];
        let second = ["six seven", "eight", "nine ten"];
        for word in ["one", "two", "three", "four", "five"] {
            assert_eq!(at(word), first, "{word}");
        }
        for word in ["six", "seven", "ten"] {
            assert_eq!(at(word), second, "{word}");
        }
        assert_eq!(lines(WORDS, WORDS.len(), 9), second);
    }

    #[test]
    fn odd_words_do_no_harm() {
        assert_eq!(lines("a\u{1b}[2Jb", 0, 20), ["a[2Jb"]);
        // Words longer than a line, and a place in the middle of a letter.
        assert_eq!(lines("éééééé", 1, 2), ["éé", "éé", "éé"]);
        assert_eq!(lines("", 0, 20), [""]);
        assert!(!lines(WORDS, 3, 0).is_empty());
    }
}
