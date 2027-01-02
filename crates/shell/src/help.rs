//! Help: every command, to be found, learned and carried out.

use headland_structure::{App, Content, Item, Next, Place};

use crate::commands::{Action, COMMANDS, Command, Scope};
use crate::spoken::capitalised;

/// Where the person was when they asked for help.
#[derive(Clone)]
pub struct Here {
    pub scope: Scope,
    /// What Enter does there.
    pub enter: Option<String>,
    pub can_go_back: bool,
}

impl Here {
    /// The commands of that place, and not those that work everywhere.
    fn commands(&self) -> impl Iterator<Item = &'static Command> {
        COMMANDS.iter().filter(|command| {
            let is_possible = match command.action {
                Action::Choose => self.enter.is_some(),
                Action::Back => self.can_go_back,
                _ => true,
            };
            is_possible && command.is_in(self.scope) && !command.is_everywhere()
        })
    }

    /// What the command does there: "Open Notes" and not only "Choose".
    fn name(&self, command: &Command) -> String {
        match (&self.enter, command.action) {
            (Some(enter), Action::Choose) => capitalised(enter),
            _ => command.name.into(),
        }
    }

    /// "Where am I, Command Tab". Enter carries the command out.
    fn item(&self, command: &Command) -> Item {
        Item {
            id: command.name.into(),
            name: format!("{}, {}", self.name(command), command.spoken_keys()),
            enter: "do this now".into(),
        }
    }
}

fn list(name: &str, items: impl Iterator<Item = Item>) -> Place {
    Place {
        name: name.into(),
        content: Content::List(items.collect()),
    }
}

fn open(id: &str, name: &str) -> Item {
    Item {
        id: id.into(),
        name: name.into(),
        enter: format!("open {name}"),
    }
}

pub struct Help(pub Here);

impl App for Help {
    fn place(&self) -> Place {
        let learn = Action::LearnKeys.command().name;
        let items = [
            open("find", "Find a command"),
            open("everywhere", "Keys everywhere"),
            open("here", "Keys here"),
            Item {
                id: learn.into(),
                name: learn.into(),
                enter: "hear what each key does".into(),
            },
            open("guides", "Short guides"),
        ];
        list("Help", items.into_iter())
    }

    fn choose(&mut self, id: &str) -> Next {
        let here = self.0.clone();
        Next::Open(match id {
            "find" => Box::new(Find {
                here,
                typed: String::new(),
            }),
            "everywhere" => Box::new(Everywhere(here)),
            "here" => Box::new(KeysHere(here)),
            "guides" => Box::new(Guides),
            command => return Next::Command(command.into()),
        })
    }
}

struct Everywhere(Here);

impl App for Everywhere {
    fn place(&self) -> Place {
        let commands = COMMANDS.iter().filter(|command| command.is_everywhere());
        list("Keys everywhere", commands.map(|c| self.0.item(c)))
    }

    fn choose(&mut self, id: &str) -> Next {
        Next::Command(id.into())
    }
}

struct KeysHere(Here);

impl App for KeysHere {
    fn place(&self) -> Place {
        list("Keys here", self.0.commands().map(|c| self.0.item(c)))
    }

    fn choose(&mut self, id: &str) -> Next {
        Next::Command(id.into())
    }
}

struct Find {
    here: Here,
    typed: String,
}

impl App for Find {
    fn place(&self) -> Place {
        let everywhere = COMMANDS.iter().filter(|command| command.is_everywhere());
        let all = everywhere.chain(self.here.commands());
        let mut found: Vec<_> = all
            .filter_map(|command| Some((self.rank(command)?, command)))
            .collect();
        // Those of one rank stay in the order of the table.
        found.sort_by_key(|(rank, _)| *rank);
        let commands = found.into_iter().map(|(_, command)| command);
        list("Find a command", commands.map(|c| self.here.item(c)))
    }

    fn choose(&mut self, id: &str) -> Next {
        Next::Command(id.into())
    }

    fn typed(&self) -> Option<&str> {
        Some(&self.typed)
    }

    fn type_character(&mut self, character: char) {
        self.typed.push(character);
    }

    fn erase(&mut self) -> Option<char> {
        self.typed.pop()
    }
}

impl Find {
    /// How well a command fits what was typed, from 0. People know the start of
    /// its name best, then words in its name, then something else about it.
    fn rank(&self, command: &Command) -> Option<u8> {
        let name = self.here.name(command);
        if name.to_lowercase().starts_with(&self.typed) {
            Some(0)
        } else if has_words(&name, &self.typed) {
            Some(1)
        } else {
            let all = format!("{name} {}", command.search_words());
            has_words(&all, &self.typed).then_some(2)
        }
    }
}

/// Whether each word that was typed begins a word of the text.
fn has_words(text: &str, typed: &str) -> bool {
    let text = text.to_lowercase();
    typed.split_whitespace().all(|wanted| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(wanted))
    })
}

struct Guides;

const GUIDES: [&str; 3] = ["Moving around", "Listening", "If you hear nothing"];

impl App for Guides {
    fn place(&self) -> Place {
        list("Short guides", GUIDES.iter().map(|name| open(name, name)))
    }

    fn choose(&mut self, id: &str) -> Next {
        let name = GUIDES.iter().find(|name| **name == id);
        Next::Open(Box::new(Guide(name.unwrap_or(&GUIDES[0]))))
    }
}

struct Guide(&'static str);

impl App for Guide {
    /// The keys come from the table of commands, like everywhere.
    fn place(&self) -> Place {
        let key = |action: Action| action.command().first_keys();
        let paragraphs = match self.0 {
            "Listening" => vec![
                format!(
                    "Any key stops what is being said. {} only stops it.",
                    key(Action::Stop)
                ),
                format!(
                    "{} pauses. Press it again to go on from there.",
                    key(Action::Pause)
                ),
                format!("{} says the last words again.", key(Action::Repeat)),
                format!(
                    "{} makes speech faster, and {} slower. \
                     The voice has more choices in Settings.",
                    key(Action::Faster),
                    key(Action::Slower)
                ),
            ],
            "If you hear nothing" => vec![
                "Wait 10 seconds without a key. If you were changing the speech rate, \
                 the speech volume, the pitch or the sound device in Settings, \
                 and did not keep the new value, the old one comes back by itself."
                    .into(),
                format!(
                    "A value that you kept stays, and so does a change with {} or {}. \
                     Press {} to bring back the speech from before your last change. \
                     Press it again for the speech that Headland came with.",
                    key(Action::Faster),
                    key(Action::Slower),
                    key(Action::RestoreSpeech)
                ),
                "Check that your headphones, or the screen that plays the sound, \
                 are connected and on. Headland speaks as soon as they are."
                    .into(),
            ],
            _ => vec![
                "You are always in one place. Most places are lists.".into(),
                format!(
                    "{} and {} go through a list, and {} chooses. \
                     A letter goes to the next item that starts with it.",
                    key(Action::Previous),
                    key(Action::Next),
                    key(Action::Choose)
                ),
                format!("{} goes back to the place before.", key(Action::Back)),
                format!(
                    "{} says where you are. {} says what you can do there.",
                    key(Action::WhereAmI),
                    key(Action::WhatCanIDo)
                ),
                "Command means Insert or Caps Lock. \
                 Hold it down while you press the other keys."
                    .into(),
            ],
        };
        Place {
            name: self.0.into(),
            content: Content::Document(paragraphs),
        }
    }

    fn choose(&mut self, _id: &str) -> Next {
        Next::Back
    }
}
