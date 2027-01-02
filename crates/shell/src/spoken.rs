//! From structure to words. Every word the shell says is made here or comes
//! from an app's structure.

use headland_structure::{Content, Place};

use crate::commands::Hint;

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

/// The thing the person is on: "Notes, 1 of 4".
pub fn current(place: &Place, cursor: usize) -> String {
    let Some(name) = place.content.name(cursor) else {
        return "Empty".into();
    };
    match place.content {
        // A paragraph's number would delay nothing but the text. "Where am I" gives it.
        Content::Document(_) => name.into(),
        Content::List(_) | Content::Form(_) => {
            format!("{name}, {} of {}", cursor + 1, place.content.len())
        }
    }
}

/// On coming into a place: its name, then the thing the person is on.
pub fn arrival(place: &Place, cursor: usize) -> String {
    sentences(&[&place.name, &current(place, cursor)])
}

pub fn where_am_i(place: &Place, cursor: usize, parent: Option<&Place>) -> String {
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
    phrases.push(current(place, cursor));
    sentences(&phrases.iter().map(String::as_str).collect::<Vec<_>>())
}

/// What the person can do here: "Enter, open Notes. Up or Down, move."
pub fn hints(hints: &[Hint]) -> String {
    let phrases: Vec<String> = hints
        .iter()
        .map(|hint| format!("{}, {}", hint.keys, hint.does))
        .collect();
    sentences(&phrases.iter().map(String::as_str).collect::<Vec<_>>())
}

pub fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
