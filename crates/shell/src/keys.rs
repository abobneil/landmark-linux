//! From key codes to key presses with names.

use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Enter,
    Escape,
    Tab,
    Space,
    Control,
    Shift,
    Alt,
    Insert,
    CapsLock,
    Function(u8),
    /// A letter in lower case, or a digit.
    Character(char),
    /// A key Headland has no use for yet, by its Linux key code.
    Other(u16),
}

impl Key {
    /// Key codes are those of linux/input-event-codes.h. Letters follow the US
    /// layout. The number pad acts as if Num Lock were off, because NVDA users
    /// reach for its Insert and arrows.
    pub fn from_code(code: u16) -> Self {
        const ROWS: [(u16, &str); 4] = [
            (2, "1234567890"),
            (16, "qwertyuiop"),
            (30, "asdfghjkl"),
            (44, "zxcvbnm"),
        ];
        for (first, row) in ROWS {
            let place = code.wrapping_sub(first) as usize;
            if let Some(character) = row.chars().nth(place) {
                return Self::Character(character);
            }
        }
        match code {
            1 => Self::Escape,
            15 => Self::Tab,
            28 | 96 => Self::Enter,
            29 | 97 => Self::Control,
            42 | 54 => Self::Shift,
            56 | 100 => Self::Alt,
            57 => Self::Space,
            58 => Self::CapsLock,
            59..=68 => Self::Function((code - 58) as u8),
            87 | 88 => Self::Function((code - 76) as u8),
            71 | 102 => Self::Home,
            72 | 103 => Self::Up,
            75 | 105 => Self::Left,
            77 | 106 => Self::Right,
            79 | 107 => Self::End,
            80 | 108 => Self::Down,
            82 | 110 => Self::Insert,
            other => Self::Other(other),
        }
    }

    fn name(self) -> String {
        match self {
            Self::Function(number) => format!("f{number}"),
            Self::Character(character) => character.to_string(),
            Self::Other(code) => format!("code{code}"),
            named => format!("{named:?}").to_lowercase(),
        }
    }

    /// Whether holding the key down goes on acting.
    fn repeats(self) -> bool {
        matches!(self, Self::Up | Self::Down)
    }
}

/// A key going down, with the keys held at that moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub key: Key,
    /// Insert or Caps Lock, if one is held: Headland's command key.
    pub command: Option<Key>,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Press {
    /// The name in the speech trace: "down", "insert+control+up".
    pub fn name(&self) -> String {
        let mut name = String::new();
        if let Some(command) = self.command {
            name += &command.name();
            name.push('+');
        }
        for (held, word) in [
            (self.control, "control+"),
            (self.alt, "alt+"),
            (self.shift, "shift+"),
        ] {
            if held {
                name += word;
            }
        }
        name + &self.key.name()
    }
}

/// Remembers which keys are down.
#[derive(Default)]
pub struct Keyboard {
    held: HashSet<u16>,
}

impl Keyboard {
    /// Takes one key code going down or up. Returns a press if it is one to
    /// act on. Keys that repeat while held do so only if that is useful.
    pub fn change(&mut self, code: u16, down: bool) -> Option<Press> {
        if !down {
            self.held.remove(&code);
            return None;
        }
        let key = Key::from_code(code);
        // Read before this key joins them, so that Control alone is "control".
        let press = Press {
            key,
            command: self
                .holds(Key::Insert)
                .or(self.holds(Key::CapsLock))
                .filter(|held| *held != key),
            control: key != Key::Control && self.holds(Key::Control).is_some(),
            alt: key != Key::Alt && self.holds(Key::Alt).is_some(),
            shift: key != Key::Shift && self.holds(Key::Shift).is_some(),
        };
        let repeat = !self.held.insert(code);
        (!repeat || key.repeats()).then_some(press)
    }

    /// Forgets what is held. Needed when key releases went to another console.
    pub fn release_all(&mut self) {
        self.held.clear();
    }

    fn holds(&self, key: Key) -> Option<Key> {
        self.held
            .iter()
            .any(|code| Key::from_code(*code) == key)
            .then_some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(changes: &[(u16, bool)]) -> Vec<String> {
        let mut keyboard = Keyboard::default();
        changes
            .iter()
            .filter_map(|(code, down)| keyboard.change(*code, *down))
            .map(|press| press.name())
            .collect()
    }

    #[test]
    fn names_keys_and_combinations() {
        assert_eq!(
            names(&[
                (108, true),
                (108, false),
                (110, true),
                (29, true),
                (103, true),
                (103, false),
                (29, false),
                (110, false),
                (58, true),
                (15, true),
            ]),
            [
                "down",
                "insert",
                "insert+control",
                "insert+control+up",
                "capslock",
                "capslock+tab"
            ]
        );
    }

    #[test]
    fn only_arrows_repeat() {
        assert_eq!(
            names(&[(108, true), (108, true), (28, true), (28, true)]),
            ["down", "down", "enter"]
        );
    }

    #[test]
    fn knows_every_letter() {
        let letters: HashSet<char> = (0..=255)
            .filter_map(|code| match Key::from_code(code) {
                Key::Character(c) if c.is_alphabetic() => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(letters.len(), 26);
        assert_eq!(Key::from_code(87), Key::Function(11));
        assert_eq!(Key::from_code(68), Key::Function(10));
    }
}
