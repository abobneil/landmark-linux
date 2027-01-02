//! Everything a person can ask for, in one table.
//!
//! The keys, "what can I do here", Help and "learn the keyboard" are all made
//! from it, so they cannot say different things. A new command is one more
//! entry in the table and one more arm in `Session::perform`.

use headland_structure::{Content, Place};

use crate::keys::{Key, Press};
use crate::spoken::sentences;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Choose,
    Previous,
    Next,
    First,
    Last,
    JumpTo(char),
    Back,
    Type(char),
    Erase,

    Less,
    More,
    Keep,
    Cancel,

    CommandKey,
    Stop,
    Pause,
    WhereAmI,
    WhatCanIDo,
    Help,
    LearnKeys,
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
    /// A list that shows what fits the text typed so far.
    Search,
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
const SEARCH: &[Scope] = &[Scope::Search];
const LISTS: &[Scope] = &[Scope::List, Scope::Search];
const PLACES: &[Scope] = &[Scope::List, Scope::Search, Scope::Document];
pub const EVERYWHERE: &[Scope] = &[Scope::List, Scope::Search, Scope::Document, Scope::Value];

pub struct Command {
    /// Of a command with a letter or a number, this is an example.
    pub action: Action,
    pub keys: &'static [Keys],
    /// What it does, as the person hears it.
    pub name: &'static str,
    /// The same for "what can I do here", where neighbours with the same words
    /// are said together: "Up or Down, move".
    hint: &'static str,
    /// Other words that people may look for it with.
    also: &'static str,
    scopes: &'static [Scope],
}

pub enum Keys {
    One(Hold, Key),
    /// The same key twice in a row. `Session` looks after that.
    Twice(Hold, Key),
    /// Any letter or digit.
    Letter,
    /// Anything that can be typed.
    Typing,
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

/// A row of the table: the action, its keys, its name, its hint, other words to
/// find it with, and where it works.
const fn row(
    action: Action,
    keys: &'static [Keys],
    name: &'static str,
    hint: &'static str,
    also: &'static str,
    scopes: &'static [Scope],
) -> Command {
    Command {
        action,
        keys,
        name,
        hint,
        also,
        scopes,
    }
}

/// In the order in which they are said, most useful first.
#[rustfmt::skip]
pub static COMMANDS: &[Command] = &[
    // The hint is what the place says that Enter does.
    row(Action::Choose, &[One(Plain, Key::Enter)],
        "Choose", "", "open select ok press click", PLACES),
    row(Action::Previous, &[One(Plain, Key::Up)],
        "Previous item", "move", "back before above", LISTS),
    row(Action::Next, &[One(Plain, Key::Down)],
        "Next item", "move", "forward after below", LISTS),
    row(Action::First, &[One(Plain, Key::Home)],
        "First item", "first or last", "top start beginning", LISTS),
    row(Action::Last, &[One(Plain, Key::End)],
        "Last item", "first or last", "bottom end", LISTS),
    row(Action::JumpTo('a'), &[Keys::Letter],
        "Next item that starts with a letter", "next one that starts with it", "jump find search first", LIST),
    row(Action::Type('a'), &[Keys::Typing],
        "Type to search", "search", "find filter", SEARCH),
    row(Action::Erase, &[One(Plain, Key::Backspace)],
        "Delete the last letter", "delete the last letter", "erase correct remove", SEARCH),
    row(Action::Previous, &[One(Plain, Key::Up)],
        "Previous paragraph", "previous or next paragraph", "back before above read", DOCUMENT),
    row(Action::Next, &[One(Plain, Key::Down)],
        "Next paragraph", "previous or next paragraph", "forward after below read", DOCUMENT),
    row(Action::First, &[One(Plain, Key::Home)],
        "First paragraph", "first or last paragraph", "top start beginning", DOCUMENT),
    row(Action::Last, &[One(Plain, Key::End)],
        "Last paragraph", "first or last paragraph", "bottom end", DOCUMENT),
    row(Action::Back, &[One(Plain, Key::Escape)],
        "Go back", "go back", "close leave exit cancel", PLACES),
    row(Action::Less, &[One(Plain, Key::Left)],
        "Lower value", "lower or higher", "less decrease previous", VALUE),
    row(Action::More, &[One(Plain, Key::Right)],
        "Higher value", "lower or higher", "more increase next", VALUE),
    row(Action::Keep, &[One(Plain, Key::Enter)],
        "Keep this value", "keep", "save ok accept", VALUE),
    row(Action::Cancel, &[One(Plain, Key::Escape)],
        "Go back to the old value", "go back to the old value", "cancel undo leave", VALUE),
    row(Action::CommandKey, &[One(Plain, Key::Insert), One(Plain, Key::CapsLock)],
        "Command key", "", "modifier nvda jaws", EVERYWHERE),
    row(Action::Stop, &[One(Plain, Key::Control)],
        "Stop speaking", "", "quiet silence shut up interrupt", EVERYWHERE),
    row(Action::Pause, &[One(Plain, Key::Shift)],
        "Pause, and go on", "", "resume continue wait hold", EVERYWHERE),
    row(Action::WhereAmI, &[One(Cmd, Key::Tab)],
        "Where am I", "", "title focus position place location", EVERYWHERE),
    row(Action::WhatCanIDo, &[One(Cmd, Key::Character('h')), One(Plain, Key::Function(1))],
        "What can I do here", "", "keys help shortcuts hints", EVERYWHERE),
    row(Action::Help, &[Keys::Twice(Cmd, Key::Character('h')), Keys::Twice(Plain, Key::Function(1))],
        "Open Help", "", "manual guide support commands", EVERYWHERE),
    row(Action::LearnKeys, &[One(Cmd, Key::Character('1'))],
        "Learn the keyboard", "", "input help practice describe teach", EVERYWHERE),
    row(Action::Repeat, &[One(Cmd, Key::Character('x'))],
        "Repeat last words", "", "again say what", EVERYWHERE),
    row(Action::Faster, &[One(CmdCtrl, Key::Up)],
        "Faster", "", "speed rate quick speech voice", EVERYWHERE),
    row(Action::Slower, &[One(CmdCtrl, Key::Down)],
        "Slower", "", "speed rate slow speech voice", EVERYWHERE),
    row(Action::RestoreSpeech, &[One(CmdCtrl, Key::Character('r'))],
        "Undo speech changes", "", "restore revert reset voice volume rate sound", EVERYWHERE),
    row(Action::Screen, &[One(CmdCtrl, Key::Escape)],
        "Screen off or on", "", "curtain display dark black private light battery", EVERYWHERE),
    row(Action::Captions, &[One(CmdAlt, Key::Character('v'))],
        "Captions on or off", "", "subtitles text show words viewer", EVERYWHERE),
    row(Action::Console(2), &[Keys::Console],
        "Text console", "", "terminal command line login linux", EVERYWHERE),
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
            (Self::Typing, Key::Character(character)) => {
                (held == Plain.held()).then_some(Action::Type(character))
            }
            (Self::Typing, Key::Space) => (held == Plain.held()).then_some(Action::Type(' ')),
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
            Self::Twice(hold, key) => format!("{} twice", One(*hold, *key).spoken()),
            Self::Letter | Self::Typing => "A letter".into(),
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
    pub fn is_in(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }

    pub fn is_everywhere(&self) -> bool {
        self.scopes.len() == EVERYWHERE.len()
    }

    /// Whether it needs a letter with it, and cannot be chosen from a list.
    pub fn needs_letter(&self) -> bool {
        matches!(self.keys, [Keys::Letter | Keys::Typing])
    }

    /// "Command H, or F1".
    pub fn spoken_keys(&self) -> String {
        let keys: Vec<String> = self.keys.iter().map(Keys::spoken).collect();
        keys.join(", or ")
    }

    /// "Command H".
    pub fn first_keys(&self) -> String {
        self.keys[0].spoken()
    }

    /// All words to find it with. Command stands for two keys, and people look
    /// for these as well.
    pub fn search_words(&self) -> String {
        let keys = self.spoken_keys();
        let both = if keys.contains("Command") {
            "Insert Caps Lock"
        } else {
            ""
        };
        format!("{} {} {keys} {both}", self.name, self.also)
    }
}

impl Action {
    /// The first command in the table for it.
    pub fn command(self) -> &'static Command {
        let found = COMMANDS.iter().find(|command| command.action == self);
        found.expect("every action is in the table")
    }
}

/// The command with this name.
pub fn named(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// What a key press does, for a person who learns the keyboard.
pub fn describe(press: &Press, scope: Scope) -> String {
    let keys = press.spoken();
    if let Some((command, _)) = find(press, scope) {
        return sentences(&[&keys, command.name]);
    }
    let elsewhere = EVERYWHERE
        .iter()
        .find_map(|other| Some((other, find(press, *other)?.0)));
    match elsewhere {
        Some((other, command)) => {
            let place = match other {
                Scope::List => "a list",
                Scope::Search => "a search",
                Scope::Document => "a text",
                Scope::Value => "a setting",
            };
            let there = format!("In {place}: {}", command.name);
            sentences(&[&keys, "Not used here", &there])
        }
        // The person is on the way to a combination.
        None if press.is_modifier() => keys,
        None => sentences(&[&keys, "Not used"]),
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
    fn names_are_unique() {
        for (index, command) in COMMANDS.iter().enumerate() {
            let first = COMMANDS.iter().position(|other| other.name == command.name);
            assert_eq!(first, Some(index), "{}", command.name);
        }
    }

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
