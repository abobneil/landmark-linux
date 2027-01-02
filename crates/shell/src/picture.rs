//! From structure to a picture for a sighted helper.
//!
//! The picture is rows of text, which `drawing.rs` turns into dots. It holds
//! the same things in the same order as speech and marks the thing the person
//! is on. The words being spoken are not part of it: captions float over it.

use headland_structure::{Content, Place};

use crate::commands::Hint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    /// The thing the person is on.
    Current,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub style: Style,
}

/// What to draw, before its size is known.
#[derive(Clone, Debug)]
pub struct Picture {
    name: String,
    /// Each thing in the place, and whether the person is on it.
    things: Vec<(String, bool)>,
    hints: String,
}

impl Picture {
    pub fn new(place: &Place, cursor: usize, hints: &[Hint]) -> Self {
        let things = (0..place.content.len())
            .map(|index| {
                let name = place.content.name(index).unwrap_or_default();
                let text = match place.content {
                    Content::Document(_) => name.into(),
                    // The number gives the helper and the person a name for the same thing.
                    Content::List(_) | Content::Form(_) => format!("{} {name}", index + 1),
                };
                (text, index == cursor)
            })
            .collect();
        let hints: Vec<String> = hints
            .iter()
            .map(|hint| format!("{}: {}", hint.keys, hint.does))
            .collect();
        Self {
            name: place.name.clone(),
            things,
            hints: hints.join(". "),
        }
    }

    /// Lays the picture out in exactly `height` rows. When there is too little
    /// room, the keys go first, then things far from the current one. The name
    /// and the current thing stay.
    pub fn rows(&self, width: usize, height: usize) -> Vec<Row> {
        let plain = |text: String| Row {
            text,
            style: Style::Plain,
        };
        let mut things = Vec::new();
        let mut current = 0..0;
        for (text, is_current) in &self.things {
            let start = things.len();
            let (marker, style) = if *is_current {
                ("> ", Style::Current)
            } else {
                ("  ", Style::Plain)
            };
            things.extend(
                wrap(text, width, marker)
                    .into_iter()
                    .map(|text| Row { text, style }),
            );
            if *is_current {
                current = start..things.len();
            }
        }

        // The name and a blank row.
        let room = height.saturating_sub(2);
        let hints = wrap(&self.hints, width, "");
        let show_hints = things.len() + 1 + hints.len() <= room;
        if things.len() > room {
            let first = current.end.saturating_sub(room).min(current.start);
            things = things.into_iter().skip(first).take(room).collect();
        }

        let mut rows = vec![
            plain(wrap(&self.name, width, "").remove(0)),
            plain(String::new()),
        ];
        rows.append(&mut things);
        if show_hints {
            rows.resize(height - hints.len(), plain(String::new()));
            rows.extend(hints.into_iter().map(plain));
        }
        rows.resize(height, plain(String::new()));
        for row in &mut rows {
            row.text = row.text.chars().take(width).collect();
        }
        rows
    }
}

/// Breaks text into rows at spaces. The first row starts with `marker`, the
/// others are indented to match. Leaves out what is not a letter to show.
pub fn wrap(text: &str, width: usize, marker: &str) -> Vec<String> {
    let indent = " ".repeat(marker.chars().count());
    let room = width.saturating_sub(indent.len()).max(1);
    let mut rows = Vec::new();
    let mut row = String::new();
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().filter(|c| !c.is_control()).collect();
        let used = row.chars().count();
        if used > 0 && used + 1 + word.len() > room {
            rows.push(std::mem::take(&mut row));
        }
        // A word longer than a whole row has to be cut.
        while word.len() > room {
            let rest = word.split_off(room);
            rows.push(word.into_iter().collect());
            word = rest;
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.extend(word);
    }
    if !row.is_empty() || rows.is_empty() {
        rows.push(row);
    }
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| format!("{}{row}", if index == 0 { marker } else { &indent }))
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::commands::{self, Scope};
    use crate::launcher::Launcher;
    use crate::preferences::Preferences;
    use crate::settings::Settings;
    use headland_structure::App;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The launcher, with the person on Settings.
    pub fn launcher() -> Picture {
        let preferences = Preferences::new(Settings::default(), "default", Vec::new);
        let launcher = Launcher {
            preferences: Rc::new(RefCell::new(preferences)),
        };
        let place = launcher.place();
        let hints = commands::hints(Scope::List, place.content.enter(1), false);
        Picture::new(&place, 1, &hints)
    }

    fn texts(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.text.as_str()).collect()
    }

    #[test]
    fn shows_the_place_and_the_keys() {
        let rows = launcher().rows(60, 12);
        assert_eq!(
            texts(&rows),
            [
                "Launcher",
                "",
                "  1 Notes",
                "> 2 Settings",
                "  3 Help",
                "  4 Shut down",
                "",
                "",
                "",
                "",
                "Enter: open Settings. Up or Down: move. Home or End: first",
                "or last. A letter: next one that starts with it",
            ]
        );
        let marked: Vec<_> = rows.iter().filter(|r| r.style == Style::Current).collect();
        assert_eq!(marked, [&rows[3]]);
    }

    #[test]
    fn keeps_the_current_thing_when_room_is_short() {
        assert_eq!(
            texts(&launcher().rows(14, 4)),
            ["Launcher", "", "  1 Notes", "> 2 Settings"]
        );
        // Too little even for that. Nothing may fail.
        for (width, height) in [(0, 0), (1, 1), (3, 2), (1, 3)] {
            assert_eq!(launcher().rows(width, height).len(), height);
        }
    }

    #[test]
    fn shows_only_letters() {
        let evil = "a\u{1b}[2Jb\u{7}";
        let place = Place {
            name: evil.into(),
            content: Content::Document(vec![evil.into()]),
        };
        let hints = [Hint {
            keys: "Enter".into(),
            does: evil.into(),
        }];
        let rows = Picture::new(&place, 0, &hints).rows(40, 12);
        assert_eq!(rows[0].text, "a[2Jb");
        assert!(rows.iter().all(|row| !row.text.contains(char::is_control)));
    }

    #[test]
    fn cuts_a_word_that_is_too_long() {
        assert_eq!(
            wrap("abcdefgh ij", 5, "> "),
            ["> abc", "  def", "  gh", "  ij"]
        );
    }
}
