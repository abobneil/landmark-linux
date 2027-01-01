//! From structure to a picture for a sighted helper.
//!
//! The picture is rows of text, so that any display can show it. It holds the
//! same things in the same order as speech, marks the thing the person is on,
//! and always shows the words being spoken.

use headland_structure::{Content, Place};

use crate::spoken::Hint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    /// The thing the person is on.
    Current,
    /// The words being spoken.
    Caption,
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
    caption: String,
}

impl Picture {
    pub fn new(place: &Place, cursor: usize, hints: &[Hint], caption: &str) -> Self {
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
            caption: caption.into(),
        }
    }

    /// Lays the picture out in exactly `height` rows. When there is too little
    /// room, the keys go first, then things far from the current one. The
    /// caption and the current thing stay.
    pub fn rows(&self, width: usize, height: usize) -> Vec<Row> {
        let plain = |text: String| Row {
            text,
            style: Style::Plain,
        };
        let mut caption = wrap(&self.caption, width, "");
        caption.truncate(height.saturating_sub(4).max(1));

        let mut things = Vec::new();
        let mut current = 0..0;
        for (text, is_current) in &self.things {
            let start = things.len();
            let marker = if *is_current { "> " } else { "  " };
            let style = if *is_current {
                Style::Current
            } else {
                Style::Plain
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

        // The name and a blank row above, a rule above the caption.
        let room = height.saturating_sub(3 + caption.len());
        let hints = wrap(&self.hints, width, "");
        let show_hints = things.len() + 1 + hints.len() <= room;
        if things.len() > room {
            let first = current.end.saturating_sub(room).min(current.start);
            things = things.into_iter().skip(first).take(room).collect();
        }

        let mut rows = vec![plain(self.name.clone()), plain(String::new())];
        rows.append(&mut things);
        let hint_rows = if show_hints { hints.len() } else { 0 };
        let above_caption = height.saturating_sub(caption.len() + 1);
        rows.resize(
            above_caption.saturating_sub(hint_rows),
            plain(String::new()),
        );
        if show_hints {
            rows.extend(hints.into_iter().map(plain));
        }
        rows.push(plain("-".repeat(width)));
        rows.extend(caption.into_iter().map(|text| Row {
            text,
            style: Style::Caption,
        }));
        for row in &mut rows {
            row.text = row.text.chars().take(width).collect();
        }
        rows
    }
}

/// Breaks text into rows at spaces. The first row starts with `marker`, the
/// others are indented to match. Control characters are left out, so that no
/// text can take over the display.
fn wrap(text: &str, width: usize, marker: &str) -> Vec<String> {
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
mod tests {
    use super::*;
    use crate::launcher::Launcher;
    use crate::spoken;
    use headland_structure::App;

    fn launcher(caption: &str, width: usize, height: usize) -> Vec<Row> {
        let place = Launcher.place();
        let hints = spoken::hints(&place, 1, false);
        Picture::new(&place, 1, &hints, caption).rows(width, height)
    }

    fn texts(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.text.trim_end()).collect()
    }

    #[test]
    fn shows_the_place_the_keys_and_the_words() {
        let rows = launcher("Settings, 2 of 4", 60, 16);
        let rule = "-".repeat(60);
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
                "",
                "",
                "Enter: open Settings. Up or Down: move. Home or End: first",
                "or last. A letter: next one that starts with it",
                &rule,
                "Settings, 2 of 4",
            ]
        );
    }

    #[test]
    fn keeps_the_caption_and_the_current_thing_when_room_is_short() {
        let rows = launcher("one two three four five six", 12, 8);
        assert_eq!(rows.len(), 8);
        assert_eq!(
            texts(&rows),
            [
                "Launcher",
                "",
                "  1 Notes",
                "> 2 Settings",
                "------------",
                "one two",
                "three four",
                "five six"
            ]
        );
        assert_eq!(rows[3].style, Style::Current);
        assert_eq!(rows[7].style, Style::Caption);
    }

    #[test]
    fn text_cannot_control_the_display() {
        assert_eq!(wrap("a\u{1b}[2Jb c", 20, ""), ["a[2Jb c"]);
    }

    #[test]
    fn cuts_a_word_that_is_too_long() {
        assert_eq!(
            wrap("abcdefgh ij", 5, "> "),
            ["> abc", "  def", "  gh", "  ij"]
        );
    }
}
