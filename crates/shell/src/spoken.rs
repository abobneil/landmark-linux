//! From structure to words. Every word the shell says is made here or comes
//! from an app's structure.

use headland_structure::{Content, Place};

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

/// A key and what it does here.
pub struct Hint {
    pub keys: &'static str,
    pub does: String,
}

/// What can be done in this place, most useful first.
pub fn hints(place: &Place, cursor: usize, can_go_back: bool) -> Vec<Hint> {
    let mut hints = Vec::new();
    let mut add = |keys, does: &str| {
        hints.push(Hint {
            keys,
            does: does.into(),
        })
    };
    if let Some(enter) = place.content.enter(cursor) {
        add("Enter", enter);
    }
    match place.content {
        Content::List(_) | Content::Form(_) => {
            add("Up or Down", "move");
            add("Home or End", "first or last");
            add("A letter", "next one that starts with it");
        }
        Content::Document(_) => {
            add("Up or Down", "previous or next paragraph");
            add("Home or End", "first or last paragraph");
        }
    }
    if can_go_back {
        add("Escape", "go back");
    }
    hints
}

/// The commands that work in every place.
const EVERYWHERE: &str = "Everywhere: Control, stop speaking. \
    Insert or Caps Lock is the command key. \
    Command Tab, where am I. \
    Command H, or F1, what can I do here. \
    Command R, repeat. \
    Command Control Up or Down, faster or slower.";

pub fn what_can_i_do(place: &Place, cursor: usize, can_go_back: bool) -> String {
    let mut phrases: Vec<String> = hints(place, cursor, can_go_back)
        .iter()
        .map(|hint| format!("{}, {}", hint.keys, hint.does))
        .collect();
    phrases.push(EVERYWHERE.into());
    sentences(&phrases.iter().map(String::as_str).collect::<Vec<_>>())
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
