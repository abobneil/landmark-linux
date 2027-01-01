//! Where the person is, and what each key press does.

use headland_structure::{App, Next, Place};

use crate::keys::{Key, Press};
use crate::spoken;

/// Words a minute.
const RATES: std::ops::RangeInclusive<u32> = 100..=450;
const RATE_STEP: u32 = 25;
const DEFAULT_RATE: u32 = 175;

pub struct Session {
    /// The places the person came through. Never empty; the last is current.
    open: Vec<Open>,
    rate: u32,
    last_words: String,
    /// The text console the shell itself is on.
    own_console: u8,
}

struct Open {
    app: Box<dyn App>,
    cursor: usize,
}

/// What a key press leads to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reaction {
    pub say: Option<String>,
    pub effect: Option<Effect>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    ShutDown,
    /// Show another text console. Nothing is said yet, because it may fail:
    /// `went_to_console` and `stayed` have the words for both.
    Console(u8),
}

impl Session {
    pub fn new(first: Box<dyn App>, own_console: u8) -> Self {
        Self {
            open: vec![Open {
                app: first,
                cursor: 0,
            }],
            rate: DEFAULT_RATE,
            last_words: String::new(),
            own_console,
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn place(&self) -> Place {
        self.top().app.place()
    }

    pub fn cursor(&self) -> usize {
        self.top().cursor
    }

    pub fn can_go_back(&self) -> bool {
        self.open.len() > 1
    }

    /// The first words after the computer starts.
    pub fn greeting(&mut self) -> String {
        self.remember(format!("Headland. {}", self.arrival()))
    }

    /// The first words after the shell stopped unexpectedly and came back.
    pub fn greeting_after_failure(&mut self) -> String {
        self.remember(format!("Headland restarted. {}", self.arrival()))
    }

    /// The place alone, when the shell has something else to say first.
    pub fn arrive(&mut self) -> String {
        self.remember(self.arrival())
    }

    pub fn went_to_console(&mut self, number: u8) -> String {
        self.remember(format!(
            "Text console {number}. It does not speak. \
             Press Control Alt F{} to come back.",
            self.own_console
        ))
    }

    /// The first words if another console is in front when the shell starts.
    pub fn is_elsewhere(&mut self) -> String {
        let own = self.own_console;
        self.remember(format!(
            "Headland is on text console {own}. Press Control Alt F{own} to come back."
        ))
    }

    pub fn stayed(&mut self, number: u8) -> String {
        self.remember(format!(
            "Text console {number} did not open. {}",
            self.arrival()
        ))
    }

    pub fn press(&mut self, press: &Press) -> Reaction {
        let reaction = self.react(press);
        if let Some(words) = &reaction.say {
            self.last_words.clone_from(words);
        }
        reaction
    }

    pub fn where_am_i(&mut self) -> String {
        let parent = self.open.iter().rev().nth(1).map(|open| open.app.place());
        let words = spoken::where_am_i(&self.place(), self.cursor(), parent.as_ref());
        self.remember(words)
    }

    fn react(&mut self, press: &Press) -> Reaction {
        let held = (press.command.is_some(), press.control, press.alt);
        let say = match (held, press.key) {
            ((true, false, false), Key::Tab) => self.where_am_i(),
            ((true, false, false), Key::Character('h'))
            | ((false, false, false), Key::Function(1)) => {
                spoken::what_can_i_do(&self.place(), self.cursor(), self.can_go_back())
            }
            ((true, false, false), Key::Character('r')) => self.last_words.clone(),
            ((true, true, false), Key::Up) => self.change_rate(true),
            ((true, true, false), Key::Down) => self.change_rate(false),
            ((false, true, true), Key::Function(number @ 1..=6)) => {
                return self.go_to_console(number);
            }
            ((false, false, false), key) => return self.move_or_choose(key),
            _ => return Reaction::default(),
        };
        Reaction::say(say)
    }

    fn move_or_choose(&mut self, key: Key) -> Reaction {
        let place = self.place();
        let cursor = self.cursor();
        let last = place.content.len().saturating_sub(1);
        Reaction::say(match key {
            Key::Up if cursor == 0 => self.at_the_end("Top"),
            Key::Down if cursor == last => self.at_the_end("Bottom"),
            Key::Up => self.move_to(cursor - 1),
            Key::Down => self.move_to(cursor + 1),
            Key::Home => self.move_to(0),
            Key::End => self.move_to(last),
            Key::Character(letter) => self.jump_to(letter),
            Key::Enter => match place.content.id(cursor) {
                Some(id) => return self.choose(id),
                None => "Nothing to choose here".into(),
            },
            Key::Escape if self.can_go_back() => self.go_back(),
            Key::Escape => spoken::sentences(&["Already in the first place", &self.arrival()]),
            _ => return Reaction::default(),
        })
    }

    fn choose(&mut self, id: &str) -> Reaction {
        match self.top_mut().app.choose(id) {
            Next::Open(app) => {
                self.open.push(Open { app, cursor: 0 });
                Reaction::say(self.arrival())
            }
            Next::Back => Reaction::say(self.go_back()),
            Next::ShutDown => Reaction {
                say: Some("Shutting down".into()),
                effect: Some(Effect::ShutDown),
            },
        }
    }

    fn go_back(&mut self) -> String {
        if self.can_go_back() {
            self.open.pop();
        }
        self.arrival()
    }

    fn go_to_console(&mut self, number: u8) -> Reaction {
        if number == self.own_console {
            return Reaction::say(self.where_am_i());
        }
        Reaction {
            say: None,
            effect: Some(Effect::Console(number)),
        }
    }

    fn move_to(&mut self, cursor: usize) -> String {
        self.top_mut().cursor = cursor;
        self.current()
    }

    /// Says that there is nothing further, and stays.
    fn at_the_end(&self, which: &str) -> String {
        spoken::sentences(&[which, &self.current()])
    }

    /// Goes to the next thing that starts with the letter, round past the end.
    fn jump_to(&mut self, letter: char) -> String {
        let content = self.place().content;
        let count = content.len();
        let found = (1..=count)
            .map(|step| (self.cursor() + step) % count)
            .find(|index| {
                content
                    .name(*index)
                    .and_then(|name| name.chars().next())
                    .is_some_and(|first| first.to_lowercase().eq(letter.to_lowercase()))
            });
        match found {
            Some(index) => self.move_to(index),
            None => format!("Nothing starts with {}", letter.to_uppercase()),
        }
    }

    fn change_rate(&mut self, faster: bool) -> String {
        let (wanted, limit) = if faster {
            (self.rate + RATE_STEP, "Fastest")
        } else {
            (self.rate - RATE_STEP, "Slowest")
        };
        if RATES.contains(&wanted) {
            self.rate = wanted;
            format!("{wanted} words a minute")
        } else {
            format!("{limit}. {} words a minute.", self.rate)
        }
    }

    fn arrival(&self) -> String {
        spoken::arrival(&self.place(), self.cursor())
    }

    fn current(&self) -> String {
        spoken::current(&self.place(), self.cursor())
    }

    /// The words that "repeat" says.
    pub fn last_words(&self) -> &str {
        &self.last_words
    }

    /// What was really said, if the shell put something before the words.
    pub fn said(&mut self, words: &str) {
        self.last_words = words.into();
    }

    fn remember(&mut self, words: String) -> String {
        self.last_words.clone_from(&words);
        words
    }

    fn top(&self) -> &Open {
        self.open.last().expect("there is always a place")
    }

    fn top_mut(&mut self) -> &mut Open {
        self.open.last_mut().expect("there is always a place")
    }

    /// Where the person is, as text to come back to after a failure: the
    /// speech rate, then the id chosen in each place, one a line.
    pub fn save(&self) -> String {
        let mut saved = self.rate.to_string();
        for open in &self.open {
            saved.push('\n');
            saved += open.app.place().content.id(open.cursor).unwrap_or_default();
        }
        saved
    }

    /// Goes back to a saved position, as far as it still exists.
    pub fn restore(&mut self, saved: &str) {
        // Not lines(), which would drop an empty id at the end.
        let mut lines = saved.split('\n');
        if let Some(rate) = lines.next().and_then(|rate| rate.parse().ok())
            && RATES.contains(&rate)
        {
            self.rate = rate;
        }
        let mut ids = lines.peekable();
        while let Some(id) = ids.next() {
            let content = self.place().content;
            // In a form the person starts again at the safe first answer.
            if matches!(content, headland_structure::Content::Form(_)) {
                return;
            }
            let Some(index) = (0..content.len()).find(|index| content.id(*index) == Some(id))
            else {
                return;
            };
            self.top_mut().cursor = index;
            if ids.peek().is_some() {
                let Next::Open(app) = self.top_mut().app.choose(id) else {
                    return;
                };
                self.open.push(Open { app, cursor: 0 });
            }
        }
    }
}

impl Reaction {
    fn say(words: String) -> Self {
        Self {
            say: Some(words),
            effect: None,
        }
    }
}
