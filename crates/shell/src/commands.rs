//! Everything a person can ask for, in one table.
//!
//! The keys, "what can I do here", Help and "learn the keyboard" are all made
//! from it, so they cannot say different things. A new command is one more
//! entry in the table and one more arm in `Session::perform`.

use headland_structure::{Content, Place};

use crate::keys::{Key, Press};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Choose,
    Previous,
    Next,
    First,
    Last,
    JumpTo(char),
    Back,

    Less,
    More,
    Keep,
    Cancel,

    CommandKey,
    Stop,
    WhereAmI,
    WhatCanIDo,
    Repeat,
    Faster,
    Slower,
    RestoreSpeech,
    Screen,
    Captions,
    Console(u8),
}

/// How a person asked. Spoken commands will be the second way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Keyboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub action: Action,
    pub from: Input,
}

/// What the person is in. It decides what the keys do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    List,
    Document,
    /// Changing a setting.
    Value,
}

impl Scope {
    pub fn of(place: &Place) -> Self {
        match place.content {
            Content::List(_) | Content::Form(_) => Self::List,
            Content::Document(_) => Self::Document,
        }
    }
}

const LIST: &[Scope] = &[Scope::List];
const DOCUMENT: &[Scope] = &[Scope::Document];
const VALUE: &[Scope] = &[Scope::Value];
const PLACES: &[Scope] = &[Scope::List, Scope::Document];
const EVERYWHERE: &[Scope] = &[Scope::List, Scope::Document, Scope::Value];

pub struct Command {
    /// Of a command with a letter or a number, this is an example.
    pub action: Action,
    pub keys: &'static [Keys],
    /// What it does, as the person hears it.
    pub name: &'static str,
    /// The same for "what can I do here", where neighbours with the same words
    /// are said together: "Up or Down, move".
    hint: &'static str,
    scopes: &'static [Scope],
}

pub enum Keys {
    One(Hold, Key),
    /// Any letter or digit.
    Letter,
    /// Control, Alt and one of F1 to F6.
    Console,
}

/// What has to be held down with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Nothing,
    Command,
    CommandControl,
    CommandAlt,
}

use Hold::{Command as Cmd, CommandAlt as CmdAlt, CommandControl as CmdCtrl, Nothing as Plain};
use Keys::One;

const fn command(
    action: Action,
    keys: &'static [Keys],
    name: &'static str,
    hint: &'static str,
    scopes: &'static [Scope],
) -> Command {
    Command {
        action,
        keys,
        name,
        hint,
        scopes,
    }
}

/// In the order in which they are said, most useful first.
pub static COMMANDS: &[Command] = &[
    // The hint is what the place says that Enter does.
    command(
        Action::Choose,
        &[One(Plain, Key::Enter)],
        "Choose",
        "",
        PLACES,
    ),
    command(
        Action::Previous,
        &[One(Plain, Key::Up)],
        "Previous item",
        "move",
        LIST,
    ),
    command(
        Action::Next,
        &[One(Plain, Key::Down)],
        "Next item",
        "move",
        LIST,
    ),
    command(
        Action::First,
        &[One(Plain, Key::Home)],
        "First item",
        "first or last",
        LIST,
    ),
    command(
        Action::Last,
        &[One(Plain, Key::End)],
        "Last item",
        "first or last",
        LIST,
    ),
    command(
        Action::JumpTo('a'),
        &[Keys::Letter],
        "Next item that starts with it",
        "next one that starts with it",
        LIST,
    ),
    command(
        Action::Previous,
        &[One(Plain, Key::Up)],
        "Previous paragraph",
        "previous or next paragraph",
        DOCUMENT,
    ),
    command(
        Action::Next,
        &[One(Plain, Key::Down)],
        "Next paragraph",
        "previous or next paragraph",
        DOCUMENT,
    ),
    command(
        Action::First,
        &[One(Plain, Key::Home)],
        "First paragraph",
        "first or last paragraph",
        DOCUMENT,
    ),
    command(
        Action::Last,
        &[One(Plain, Key::End)],
        "Last paragraph",
        "first or last paragraph",
        DOCUMENT,
    ),
    command(
        Action::Back,
        &[One(Plain, Key::Escape)],
        "Go back",
        "go back",
        PLACES,
    ),
    command(
        Action::Less,
        &[One(Plain, Key::Left)],
        "Lower value",
        "lower or higher",
        VALUE,
    ),
    command(
        Action::More,
        &[One(Plain, Key::Right)],
        "Higher value",
        "lower or higher",
        VALUE,
    ),
    command(
        Action::Keep,
        &[One(Plain, Key::Enter)],
        "Keep",
        "keep",
        VALUE,
    ),
    command(
        Action::Cancel,
        &[One(Plain, Key::Escape)],
        "Cancel",
        "cancel",
        VALUE,
    ),
    command(
        Action::CommandKey,
        &[One(Plain, Key::Insert), One(Plain, Key::CapsLock)],
        "Command key, held with another key",
        "",
        EVERYWHERE,
    ),
    command(
        Action::Stop,
        &[One(Plain, Key::Control)],
        "Stop speaking",
        "",
        EVERYWHERE,
    ),
    command(
        Action::WhereAmI,
        &[One(Cmd, Key::Tab)],
        "Where am I",
        "",
        EVERYWHERE,
    ),
    command(
        Action::WhatCanIDo,
        &[One(Cmd, Key::Character('h')), One(Plain, Key::Function(1))],
        "What can I do here",
        "",
        EVERYWHERE,
    ),
    command(
        Action::Repeat,
        &[One(Cmd, Key::Character('x'))],
        "Repeat last words",
        "",
        EVERYWHERE,
    ),
    command(
        Action::Faster,
        &[One(CmdCtrl, Key::Up)],
        "Faster",
        "",
        EVERYWHERE,
    ),
    command(
        Action::Slower,
        &[One(CmdCtrl, Key::Down)],
        "Slower",
        "",
        EVERYWHERE,
    ),
    command(
        Action::RestoreSpeech,
        &[One(CmdCtrl, Key::Character('r'))],
        "Undo speech changes",
        "",
        EVERYWHERE,
    ),
    command(
        Action::Screen,
        &[One(CmdCtrl, Key::Escape)],
        "Screen off or on",
        "",
        EVERYWHERE,
    ),
    command(
        Action::Captions,
        &[One(CmdAlt, Key::Character('v'))],
        "Captions on or off",
        "",
        EVERYWHERE,
    ),
    command(
        Action::Console(2),
        &[Keys::Console],
        "Text console",
        "",
        EVERYWHERE,
    ),
];

/// The command for a key press in this scope, and what it asks for.
pub fn find(press: &Press, scope: Scope) -> Option<(&'static Command, Action)> {
    COMMANDS.iter().find_map(|command| {
        let action = command.keys.iter().find_map(|keys| {
            let matches = command.scopes.contains(&scope);
            matches
                .then(|| keys.action(press, command.action))
                .flatten()
        })?;
        Some((command, action))
    })
}

impl Keys {
    fn action(&self, press: &Press, action: Action) -> Option<Action> {
        let held = (press.command.is_some(), press.control, press.alt);
        match (self, press.key) {
            (Self::One(hold, key), pressed) => {
                (held == hold.held() && *key == pressed).then_some(action)
            }
            (Self::Letter, Key::Character(letter)) => {
                (held == Plain.held() && letter.is_alphanumeric()).then_some(Action::JumpTo(letter))
            }
            (Self::Console, Key::Function(number @ 1..=6)) => {
                (held == (false, true, true)).then_some(Action::Console(number))
            }
            _ => None,
        }
    }

    fn spoken(&self) -> String {
        match self {
            Self::One(hold, key) => {
                let held = match hold {
                    Plain => "",
                    Cmd => "Command ",
                    CmdCtrl => "Command Control ",
                    CmdAlt => "Command Alt ",
                };
                format!("{held}{}", key.spoken())
            }
            Self::Letter => "A letter".into(),
            Self::Console => "Control Alt F1 to F6".into(),
        }
    }
}

impl Hold {
    /// Whether the command key, Control and Alt are down.
    fn held(self) -> (bool, bool, bool) {
        (self != Plain, self == CmdCtrl, self == CmdAlt)
    }
}

impl Command {
    /// "Command H, or F1".
    pub fn spoken_keys(&self) -> String {
        let keys: Vec<String> = self.keys.iter().map(Keys::spoken).collect();
        keys.join(", or ")
    }
}

/// A key and what it does here.
pub struct Hint {
    pub keys: String,
    pub does: String,
}

/// What can be done in this place and not everywhere, most useful first.
/// `enter` is what Enter does here.
pub fn hints(scope: Scope, enter: Option<&str>, can_go_back: bool) -> Vec<Hint> {
    let mut hints: Vec<Hint> = Vec::new();
    for command in COMMANDS {
        let does = match command.action {
            Action::Choose => enter.unwrap_or_default(),
            Action::Back if !can_go_back => "",
            _ => command.hint,
        };
        if does.is_empty() || !command.scopes.contains(&scope) {
            continue;
        }
        match hints.last_mut() {
            Some(last) if last.does == does => {
                last.keys += " or ";
                last.keys += &command.spoken_keys();
            }
            _ => hints.push(Hint {
                keys: command.spoken_keys(),
                does: does.into(),
            }),
        }
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_has_two_uses_in_one_place() {
        for scope in EVERYWHERE {
            let mut seen = Vec::new();
            for command in COMMANDS.iter().filter(|c| c.scopes.contains(scope)) {
                for keys in command.keys.iter().map(Keys::spoken) {
                    assert!(!seen.contains(&keys), "{keys} in {scope:?}");
                    seen.push(keys);
                }
            }
        }
    }
}
