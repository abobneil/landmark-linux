//! From structure to words. Every word the shell says is made here or comes
//! from an app's structure.

use headland_structure::{Content, Place};

use crate::commands::Hint;
use crate::keys::{SIGNS, SIGNS_BETWEEN_WORDS, SIGNS_WITH_MEANING};
use crate::settings::Punctuation;

/// Joins phrases into one utterance. One phrase stands alone without a full
/// stop; several become sentences.
pub fn sentences(phrases: &[&str]) -> String {
    if let [only] = phrases {
        return (*only).into();
    }
    let mut out = String::new();
    for phrase in phrases {
        if !out.is_empty() {
            out.push(' ');
        }
        out += phrase;
        if !phrase.ends_with(['.', '?', '!']) {
            out.push('.');
        }
    }
    out
}

/// The same for two, of which one or both may be empty.
pub fn both(first: &str, second: &str) -> String {
    match (first, second) {
        ("", only) | (only, "") => only.into(),
        _ => sentences(&[first, second]),
    }
}

pub fn join(phrases: &[String]) -> String {
    sentences(&phrases.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Text with its signs in words, as many as the person wants to hear.
fn read_signs(text: &str, punctuation: Punctuation) -> String {
    let spoken = match punctuation {
        Punctuation::None => 0,
        Punctuation::Some => SIGNS_WITH_MEANING,
        Punctuation::Most => SIGNS_WITH_MEANING + SIGNS_BETWEEN_WORDS,
        Punctuation::All => SIGNS.len(),
    };
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match SIGNS.iter().position(|(sign, _)| *sign == character) {
            Some(index) if index < spoken => {
                out.push(' ');
                out += SIGNS[index].1;
                out.push(' ');
            }
            // The voice would say these by itself.
            Some(index) if index < SIGNS_WITH_MEANING => out.push(' '),
            _ => out.push(character),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The thing the person is on: "Notes, 1 of 4".
pub fn current(place: &Place, cursor: usize, punctuation: Punctuation) -> String {
    let Some(name) = place.content.name(cursor) else {
        return "Empty".into();
    };
    match place.content {
        // A paragraph's number would delay nothing but the text. "Where am I" gives it.
        Content::Document(_) => read_signs(name, punctuation),
        Content::List(_) | Content::Form(_) => {
            format!("{name}, {} of {}", cursor + 1, place.content.len())
        }
    }
}

/// `typed` is the text that a search is for, and `current` what the person is on.
pub fn where_am_i(
    place: &Place,
    cursor: usize,
    parent: Option<&Place>,
    typed: Option<&str>,
    current: &str,
) -> String {
    let kind = match place.content {
        Content::List(_) => "list",
        Content::Document(_) => "document",
        Content::Form(_) => "form",
    };
    let name = match parent {
        Some(parent) => format!("{kind}, opened from {}", parent.name),
        None => kind.into(),
    };
    // A name that is a question ends its own sentence.
    let mut phrases = if place.name.ends_with('?') {
        vec![place.name.clone(), capitalised(&name)]
    } else {
        vec![format!("{}, {name}", place.name)]
    };
    if let Content::Document(paragraphs) = &place.content {
        phrases.push(format!("Paragraph {} of {}", cursor + 1, paragraphs.len()));
    }
    if let Some(typed) = typed.filter(|typed| !typed.is_empty()) {
        phrases.push(format!("Typed {typed}"));
    }
    phrases.push(current.into());
    join(&phrases)
}

/// What the person can do here: "Enter, open Notes. Up or Down, move."
pub fn hints(hints: &[Hint]) -> String {
    let phrases: Vec<String> = hints
        .iter()
        .map(|hint| format!("{}, {}", hint.keys, hint.does))
        .collect();
    join(&phrases)
}

pub fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_as_many_signs_as_wanted() {
        let text = "50% (or so): a&b, c-d. Why?";
        for (punctuation, words) in [
            (Punctuation::None, "50 (or so): a b, c-d. Why?"),
            (Punctuation::Some, "50 percent (or so): a and b, c-d. Why?"),
            (
                Punctuation::Most,
                "50 percent left paren or so right paren colon a and b, c dash d. Why?",
            ),
            (
                Punctuation::All,
                "50 percent left paren or so right paren colon a and b comma c dash d dot \
                 Why question mark",
            ),
        ] {
            assert_eq!(read_signs(text, punctuation), words);
        }
    }
}
