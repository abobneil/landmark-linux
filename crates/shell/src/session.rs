//! Where the person is, and what each key press does.

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use headland_speech::Manner;
use headland_speech::alsa::SoundDevice;
use headland_structure::{App, Next, Place};

use crate::commands::{self, Action, Hint, Input, Request, Scope};
use crate::help::{Help, Here};
use crate::keys::{Key, Press, character_name};
use crate::launcher::{Launcher, Shared};
use crate::messages::{SCREEN_NOT_OFF, SCREEN_NOT_ON};
use crate::preferences::{Preferences, QUESTION};
use crate::settings::TypingEcho;
use crate::spoken;

pub struct Session {
    /// The places the person came through. Never empty; the last is current.
    open: Vec<Open>,
    preferences: Shared,
    /// Whether the next Enter says that the person hears the sound device.
    asking: bool,
    /// The setting that the person wants to change as soon as its values are
    /// known.
    beginning: Option<String>,
    /// Whether keys only say what they do.
    learning: bool,
    /// What the person asked for last, to notice when they ask twice.
    last_action: Option<Action>,
    last_words: String,
    /// The text console the shell itself is on.
    own_console: u8,
    /// What the person last asked for. It takes a moment until it is so.
    screen_wanted: bool,
    /// What to say about the screen to somebody who asks where they are.
    /// Nothing if it is on, and nothing while it is not clear.
    screen: Option<&'static str>,
    captions: bool,
}

struct Open {
    app: Box<dyn App>,
    cursor: usize,
    /// For the first place of Help: the last words before it opened, because
    /// the person may ask in Help to have them repeated.
    words_before: Option<String>,
}

impl Open {
    fn new(app: Box<dyn App>) -> Self {
        Self {
            app,
            cursor: 0,
            words_before: None,
        }
    }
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
    /// Hold the words that are being said, or go on with them.
    Pause,
    /// The words come later. They are those of `devices_found`.
    Wait,
    /// Turn the screen on or off. `screen_turned` has the words once it is done.
    Screen(bool),
}

impl Session {
    /// Starts in the launcher.
    pub fn new(preferences: Preferences, own_console: u8) -> Self {
        let preferences: Shared = Rc::new(RefCell::new(preferences));
        Self {
            open: vec![Open::new(Box::new(Launcher {
                preferences: preferences.clone(),
            }))],
            preferences,
            asking: false,
            beginning: None,
            learning: false,
            last_action: None,
            last_words: String::new(),
            own_console,
            screen_wanted: true,
            screen: None,
            captions: false,
        }
    }

    pub fn screen_starts(&mut self, on: bool) {
        self.screen_wanted = on;
    }

    /// What has to come back after a failure. It may not be so yet.
    pub fn is_screen_wanted(&self) -> bool {
        self.screen_wanted
    }

    /// Another console could be seen until now, so the screen has yet to go off
    /// again. `screen_turned` comes once it did.
    pub fn came_back(&mut self) {
        self.screen = None;
    }

    /// Whether the words being spoken are shown to a sighted person.
    pub fn captions(&self) -> bool {
        self.captions
    }

    pub fn set_captions(&mut self, on: bool) {
        self.captions = on;
    }

    pub fn preferences(&self) -> Ref<'_, Preferences> {
        self.preferences.borrow()
    }

    fn change_preferences(&self) -> RefMut<'_, Preferences> {
        self.preferences.borrow_mut()
    }

    /// How words are spoken now.
    pub fn manner(&self) -> Manner {
        let preferences = self.preferences();
        let settings = preferences.now();
        Manner {
            words_per_minute: settings.rate,
            volume: settings.volume,
            pitch: settings.pitch,
        }
    }

    pub fn place(&self) -> Place {
        self.top().app.place()
    }

    pub fn cursor(&self) -> usize {
        self.top().cursor
    }

    fn scope(&self) -> Scope {
        if self.help().is_none() && self.preferences().is_trying() {
            Scope::Value
        } else if self.typed().is_some() {
            Scope::Search
        } else {
            Scope::of(&self.place())
        }
    }

    /// What the person typed in a list that can be searched.
    pub fn typed(&self) -> Option<&str> {
        self.top().app.typed()
    }

    /// The index of the first place of Help, if the person is in Help.
    fn help(&self) -> Option<usize> {
        self.open
            .iter()
            .position(|open| open.words_before.is_some())
    }

    /// The keys of this place.
    pub fn hints(&self) -> Vec<Hint> {
        let place = self.place();
        let enter = place.content.enter(self.cursor());
        commands::hints(self.scope(), enter, self.can_go_back())
    }

    fn can_go_back(&self) -> bool {
        self.open.len() > 1
    }

    /// The first words after the computer starts. With a sound device that the
    /// person never confirmed, they ask for that.
    pub fn greeting(&mut self) -> String {
        self.asking = {
            let preferences = self.preferences();
            !preferences.is_device_known() && preferences.playing() == preferences.device()
        };
        let question = if self.asking { QUESTION } else { "" };
        let words = format!("Headland. {} {question}", self.arrival());
        self.remember(words.trim_end().into())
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

    /// The screen was to be turned on or off, and that did or did not work.
    pub fn screen_turned(&mut self, on: bool, worked: bool) -> &'static str {
        if !worked {
            // Also if it did not go on: then it goes off again, all of it.
            self.screen_wanted = false;
        }
        let (words, later) = match (on, worked) {
            (true, true) => ("Screen on", None),
            (false, true) => ("Screen off", Some("Screen off")),
            (true, false) => (SCREEN_NOT_ON, None),
            (false, false) => (SCREEN_NOT_OFF, Some(SCREEN_NOT_OFF)),
        };
        self.screen = later;
        words
    }

    pub fn press(&mut self, press: &Press) -> Reaction {
        if self.learning {
            let words = self.learn(press);
            return Reaction::say(self.remember(words));
        }
        let Some((_, action)) = commands::find(press, self.scope()) else {
            // Somebody who tries to move on has to know what they are in.
            if self.scope() == Scope::Value && commands::find(press, Scope::List).is_some() {
                let words = self.preferences().still_trying();
                return Reaction::say(self.remember(words));
            }
            return Reaction::default();
        };
        self.perform(Request {
            action,
            from: Input::Keyboard,
        })
    }

    /// Does what the person asked for, however they asked.
    pub fn perform(&mut self, request: Request) -> Reaction {
        let reaction = self.react(request.action);
        if let Some(words) = &reaction.say {
            self.last_words.clone_from(words);
        }
        reaction
    }

    /// Says what a key does, without doing it. Only the key that brings speech
    /// back does its work: a person who cannot hear does not know that they are
    /// in keyboard help.
    fn learn(&mut self, press: &Press) -> String {
        const OFF: &str = "Keyboard help off";
        let action = commands::find(press, self.scope()).map(|(_, action)| action);
        let is_escape = press.key == Key::Escape;
        let before = std::mem::replace(&mut self.last_action, is_escape.then_some(Action::Back));
        if action == Some(Action::LearnKeys) || is_escape && before == Some(Action::Back) {
            self.learning = false;
            self.last_action = None;
            return OFF.into();
        }
        let words = commands::describe(press, self.scope());
        if action == Some(Action::RestoreSpeech) {
            let restored = self.change_preferences().restore_speech();
            return spoken::sentences(&[&words, &restored]);
        }
        if is_escape {
            return spoken::sentences(&[&words, "Press it again to leave keyboard help"]);
        }
        words
    }

    pub fn where_am_i(&mut self) -> String {
        let parent = self.open.iter().rev().nth(1).map(|open| open.app.place());
        let current = self.current();
        let typed = self.typed();
        let mut words = spoken::where_am_i(
            &self.place(),
            self.cursor(),
            parent.as_ref(),
            typed,
            &current,
        );
        if self.learning {
            words = spoken::sentences(&[&words, "Keyboard help is on"]);
        }
        if let Some(screen) = self.screen {
            words = spoken::sentences(&[&words, screen]);
        }
        if self.asking {
            words = spoken::sentences(&[&words, QUESTION]);
        }
        self.remember(words)
    }

    fn react(&mut self, action: Action) -> Reaction {
        match action {
            Action::Stop | Action::Pause | Action::CommandKey | Action::Repeat => {}
            _ if std::mem::take(&mut self.asking) && action == Action::Choose => {
                self.change_preferences().confirm_device();
                return Reaction::say(self.arrival());
            }
            _ => {}
        }
        if !matches!(action, Action::CommandKey | Action::Pause) {
            self.beginning = None;
        }
        if !matches!(action, Action::Faster | Action::Slower | Action::CommandKey) {
            self.change_preferences().rate_is_settled();
        }
        let before = self.last_action;
        if action != Action::CommandKey {
            self.last_action = Some(action);
        }
        let cursor = self.cursor();
        let last = self.place().content.len().saturating_sub(1);
        Reaction::say(match action {
            Action::Previous | Action::Next | Action::First | Action::Last
                if self.place().content.is_empty() =>
            {
                self.current()
            }
            Action::Previous if cursor == 0 => "Top".into(),
            Action::Next if cursor == last => "Bottom".into(),
            Action::Previous => self.move_to(cursor - 1),
            Action::Next => self.move_to(cursor + 1),
            Action::First => self.move_to(0),
            Action::Last => self.move_to(last),
            Action::JumpTo(letter) => self.jump_to(letter),
            Action::Choose => match self.place().content.id(cursor) {
                Some(id) => return self.choose(id),
                None => "Nothing to choose here".into(),
            },
            Action::Back if self.can_go_back() => self.go_back(),
            Action::Back => spoken::sentences(&["Already in the first place", &self.arrival()]),
            Action::WhereAmI => self.where_am_i(),
            Action::WhatCanIDo if before == Some(action) && self.help().is_none() => {
                self.open_help()
            }
            Action::WhatCanIDo => spoken::hints(&self.hints()),
            Action::Help => self.open_help(),
            Action::LearnKeys => {
                self.learning = true;
                self.last_action = None;
                "Keyboard help on. Press a key to hear its use. Command 1 to exit.".into()
            }
            Action::Type(character) => self.type_character(character),
            Action::Erase => self.erase(),
            Action::Repeat if self.last_words.is_empty() => "Nothing to repeat".into(),
            Action::Repeat => self.last_words.clone(),
            Action::Less => self.change_preferences().step(false),
            Action::More => self.change_preferences().step(true),
            Action::Keep => self.change_preferences().keep(),
            Action::Cancel => self.change_preferences().cancel(),
            Action::Faster => self.change_preferences().change_rate(true),
            Action::Slower => self.change_preferences().change_rate(false),
            Action::RestoreSpeech => self.change_preferences().restore_speech(),
            Action::Screen => {
                self.screen_wanted = !self.screen_wanted;
                self.screen = None;
                return Reaction {
                    say: None,
                    effect: Some(Effect::Screen(self.screen_wanted)),
                };
            }
            Action::Captions => {
                self.captions = !self.captions;
                format!("Captions {}", if self.captions { "on" } else { "off" })
            }
            Action::Console(number) => return self.go_to_console(number),
            Action::Pause => {
                return Reaction {
                    say: None,
                    effect: Some(Effect::Pause),
                };
            }
            // Every key press stops speech, and these do nothing more.
            Action::Stop | Action::CommandKey => return Reaction::default(),
        })
    }

    fn choose(&mut self, id: &str) -> Reaction {
        match self.top_mut().app.choose(id) {
            Next::Open(app) => {
                self.open.push(Open::new(app));
                Reaction::say(self.arrival())
            }
            Next::Command(name) => self.carry_out(&name),
            Next::Change => self.begin_change(id),
            Next::Back => Reaction::say(self.go_back()),
            Next::ShutDown => Reaction {
                say: Some("Shutting down".into()),
                effect: Some(Effect::ShutDown),
            },
        }
    }

    fn begin_change(&mut self, id: &str) -> Reaction {
        let begun = self.change_preferences().begin(id);
        begun.map_or_else(
            || {
                self.beginning = Some(id.into());
                Reaction {
                    say: None,
                    effect: Some(Effect::Wait),
                }
            },
            Reaction::say,
        )
    }

    /// These are the sound devices that there are now. Answers with words if
    /// the person waits for them.
    pub fn devices_found(&mut self, devices: Vec<SoundDevice>) -> Option<String> {
        self.change_preferences().devices_found(devices);
        let id = self.beginning.take()?;
        self.change_preferences().begin(&id)
    }

    fn open_help(&mut self) -> String {
        let here = Here {
            scope: self.scope(),
            enter: self.place().content.enter(self.cursor()).map(Into::into),
            can_go_back: self.can_go_back(),
        };
        self.open.push(Open {
            words_before: Some(self.last_words.clone()),
            ..Open::new(Box::new(Help(here)))
        });
        self.arrival()
    }

    /// Does a command from a list, in the place where the person was before
    /// they came to Help. So nobody has to press several keys at once.
    fn carry_out(&mut self, name: &str) -> Reaction {
        let Some(command) = commands::named(name) else {
            return Reaction::say(self.arrival());
        };
        if let Some(help) = self.help() {
            self.last_words = self.open[help].words_before.take().unwrap_or_default();
            self.open.truncate(help);
        }
        let explanation = match command.action {
            _ if command.needs_letter() => "This works by pressing the letter itself",
            Action::CommandKey => "Hold Insert or Caps Lock, and press another key",
            // There are no words to stop any more.
            Action::Stop | Action::Pause => "Nothing is being said",
            // It ended while the person was in Help.
            _ if !command.is_in(self.scope()) => "You are not changing this value any more",
            action => return self.react(action),
        };
        Reaction::say(spoken::sentences(&[explanation, &self.arrival()]))
    }

    fn type_character(&mut self, character: char) -> String {
        let echo = self.preferences().now().typing_echo;
        let top = self.top_mut();
        top.app.type_character(character);
        top.cursor = 0;
        let typed = top.app.typed().unwrap_or_default();
        let word = typed.split_whitespace().next_back().unwrap_or_default();
        let mut phrases = Vec::new();
        if matches!(
            echo,
            TypingEcho::Characters | TypingEcho::CharactersAndWords
        ) {
            phrases.push(character_name(character));
        }
        let speaks_words = matches!(echo, TypingEcho::Words | TypingEcho::CharactersAndWords);
        if character == ' ' && speaks_words && !word.is_empty() {
            phrases.push(word.into());
        }
        phrases.push(self.current());
        spoken::join(&phrases)
    }

    fn erase(&mut self) -> String {
        let top = self.top_mut();
        let Some(character) = top.app.erase() else {
            return "Nothing to delete".into();
        };
        top.cursor = 0;
        let deleted = format!("{} deleted", character_name(character));
        spoken::sentences(&[&deleted, &self.current()])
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
        // The other console will be seen.
        self.screen = None;
        Reaction {
            say: None,
            effect: Some(Effect::Console(number)),
        }
    }

    fn move_to(&mut self, cursor: usize) -> String {
        self.top_mut().cursor = cursor;
        self.current()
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
            None => format!("Nothing starts with {}", character_name(letter)),
        }
    }

    /// Ends a change that the person may not be able to hear, and says so.
    pub fn give_up_change(&mut self) -> String {
        let back = self.change_preferences().cancel();
        self.remember(spoken::sentences(&["No key was pressed", &back]))
    }

    /// The speaker found sound on this device.
    pub fn plays_on(&mut self, device: &str) {
        self.change_preferences().plays_on(device);
        // The question is about the device that the person wants.
        let is_that = self.preferences().device() == device;
        self.asking &= is_that;
    }

    /// The person heard words on this device.
    pub fn heard_on(&mut self, device: &str) {
        self.change_preferences().heard_on(device);
    }

    /// The sound device that is being tried does not play. This one does.
    pub fn device_failed(&mut self, playing: &str) -> String {
        let words = self.change_preferences().device_failed(playing);
        self.remember(words)
    }

    /// The person went to another console in the middle of a change.
    pub fn forget_change(&mut self) {
        self.change_preferences().cancel();
        self.beginning = None;
        self.learning = false;
    }

    /// On coming into a place: its name, then the thing the person is on.
    fn arrival(&self) -> String {
        let name = self.place().name;
        let current = self.current();
        match self.typed() {
            Some("") => spoken::sentences(&[&name, "Type to search", &current]),
            _ => spoken::sentences(&[&name, &current]),
        }
    }

    /// The thing the person is on.
    fn current(&self) -> String {
        let place = self.place();
        if place.content.is_empty() && self.typed().is_some() {
            return "Nothing found".into();
        }
        spoken::current(&place, self.cursor(), self.preferences().now().punctuation)
    }

    /// The words that "repeat" says.
    pub fn last_words(&self) -> &str {
        &self.last_words
    }

    /// What was really said, with what the shell had to add.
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

    /// Where the person is, as text to come back to after a failure: the id
    /// chosen in each place, one a line, and a line before the first of Help.
    pub fn save(&self) -> String {
        let mut lines = Vec::new();
        for open in &self.open {
            if open.words_before.is_some() {
                lines.push(HELP.into());
            }
            let content = open.app.place().content;
            lines.push(content.id(open.cursor).unwrap_or_default().to_string());
        }
        lines.join("\n")
    }

    /// Goes back to a saved position, as far as it still exists.
    pub fn restore(&mut self, saved: &str) {
        // Not lines(), which would drop an empty id at the end.
        let mut ids = saved.split('\n').peekable();
        while let Some(id) = ids.next() {
            let content = self.place().content;
            // In a form the person starts again at the safe first answer.
            if matches!(content, headland_structure::Content::Form(_)) {
                return;
            }
            let found = (0..content.len()).find(|index| content.id(*index) == Some(id));
            self.top_mut().cursor = found.unwrap_or_default();
            if ids.next_if_eq(&HELP).is_some() {
                self.open_help();
                continue;
            }
            if found.is_none() {
                return;
            }
            if ids.peek().is_some() {
                let Next::Open(app) = self.top_mut().app.choose(id) else {
                    return;
                };
                self.open.push(Open::new(app));
            }
        }
    }
}

/// No id is like this.
const HELP: &str = "?";

impl Reaction {
    fn say(words: String) -> Self {
        Self {
            say: Some(words),
            effect: None,
        }
    }
}
