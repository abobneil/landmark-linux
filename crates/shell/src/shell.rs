//! What the shell does with each thing that happens.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use headland_speech::Speaker;

use crate::captions::Caption;
use crate::keys::Keyboard;
use crate::picture::Picture;
use crate::saved::{Saved, Start};
use crate::session::{Effect, Session};

/// The parts of the computer the shell acts on, apart from sound.
pub trait Machine {
    /// Without a caption only the picture is shown.
    fn show(&mut self, picture: Picture, caption: Option<Caption>);

    /// Returns at once. The answer comes as `Event::ScreenTurned`.
    fn turn_screen(&mut self, on: bool);

    /// Whether the shell's console is in front of the others from now on. What
    /// they show can be seen even if the shell's screen is off.
    fn in_front(&mut self, yes: bool);

    /// Brings another text console to the front. Returns once it is there.
    fn show_console(&mut self, number: u8) -> Result<(), String>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Key {
        code: u16,
        down: bool,
    },
    /// Another console came to the front. Its keys do not reach the shell.
    Left,
    /// The shell's console is in front again after another one was.
    Returned,
    /// Words were lost, or the sound device was. Now there is sound again. The
    /// number is for the speaker.
    SoundReturned(u64),
    /// What came of turning the screen on or off.
    ScreenTurned {
        on: bool,
        worked: bool,
    },
}

pub struct Shell<M> {
    session: Session,
    keyboard: Keyboard,
    speaker: Speaker,
    machine: M,
    saved: Saved,
    /// Whether another console is in front. Keys are then not for the shell.
    away: bool,
    /// Something the person must know. It comes before all other words until
    /// they were heard to the end once.
    notice: Option<&'static str>,
    /// Whether the last words were heard to the end.
    heard: Arc<AtomicBool>,
    /// How to greet a person who was away at the start, once they come back.
    greeting: Option<Greeting>,
}

type Greeting = fn(&mut Session) -> String;

impl<M: Machine> Shell<M> {
    /// Greets the person if the shell's console is the one in front. If not, it
    /// says how to get there, and greets the person then.
    pub fn start(
        mut session: Session,
        speaker: Speaker,
        machine: M,
        mut saved: Saved,
        in_front: bool,
    ) -> Self {
        let mut notice = None;
        let greeting: Greeting = match saved.take() {
            Start::Fresh => Session::greeting,
            Start::AfterFailure(position) => {
                session.restore(&position);
                Session::greeting_after_failure
            }
            Start::AfterFailedShutDown(position) => {
                session.restore(&position);
                notice = Some("Shutting down failed.");
                Session::arrive
            }
        };
        let mut shell = Self {
            session,
            keyboard: Keyboard::default(),
            speaker,
            machine,
            saved,
            away: !in_front,
            notice,
            heard: Arc::default(),
            greeting: (!in_front).then_some(greeting),
        };
        let first = if in_front {
            greeting
        } else {
            Session::is_elsewhere
        };
        let words = first(&mut shell.session);
        shell.say(&words);
        shell
    }

    pub fn speaker(&self) -> &Speaker {
        &self.speaker
    }

    /// Whether the last words were heard to the end.
    pub fn was_heard(&self) -> bool {
        self.heard.load(Ordering::Acquire)
    }

    /// Notes the position as one that is safe to come back to.
    pub fn keep_position(&mut self) {
        let unheard = self.unheard().is_some();
        self.saved.keep(&self.session.save(), unheard);
    }

    /// Breaks when the computer should be shut down.
    pub fn take(&mut self, event: Event) -> ControlFlow<()> {
        match event {
            // Typed before the switch, or meant for the other console.
            Event::Key { .. } if self.away => {}
            Event::Key { code, down } => return self.key(code, down),
            Event::Left => self.leave(),
            Event::Returned if !self.away => {}
            Event::Returned => {
                self.away = false;
                self.machine.in_front(true);
                self.speaker.stop();
                let first = self.greeting.take().unwrap_or(Session::where_am_i);
                let words = first(&mut self.session);
                self.say(&words);
            }
            Event::ScreenTurned { on, worked } => {
                let words = self.session.screen_turned(on, worked);
                self.saved.keep_screen(self.session.is_screen_on());
                self.say(&words);
            }
            Event::SoundReturned(generation) => {
                // The speaker has dropped all words from before.
                self.speaker.returned(generation);
                if !self.away {
                    let words = self.session.where_am_i();
                    self.say(&words);
                } else if !self.was_heard() {
                    // Most likely they say how to come back.
                    let words = self.session.last_words().to_string();
                    self.say(&words);
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn key(&mut self, code: u16, down: bool) -> ControlFlow<()> {
        let Some(press) = self.keyboard.change(code, down) else {
            return ControlFlow::Continue(());
        };
        // No place takes a secret yet. Once one does, its keys must not be traced.
        self.speaker.trace().key(&press.name());
        self.speaker.stop();
        let reaction = self.session.press(&press);
        if reaction.effect == Some(Effect::ShutDown) {
            // This is another try.
            self.notice = None;
        }
        if let Some(words) = reaction.say {
            self.say(&words);
        }
        match reaction.effect {
            None => self.keep_position(),
            Some(Effect::Screen(on)) => {
                self.speaker.sound_working();
                self.machine.turn_screen(on);
            }
            Some(Effect::Console(number)) => {
                let words = match self.machine.show_console(number) {
                    Ok(()) => {
                        self.leave();
                        self.session.went_to_console(number)
                    }
                    Err(problem) => {
                        eprintln!("cannot show console {number}: {problem}");
                        self.session.stayed(number)
                    }
                };
                self.say(&words);
            }
            Some(Effect::ShutDown) => {
                self.saved.keep(&self.session.save(), true);
                self.speaker.wait(Duration::from_secs(5));
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    fn leave(&mut self) {
        self.away = true;
        self.machine.in_front(false);
        // The keys are let go at the other console.
        self.keyboard.release_all();
    }

    fn unheard(&mut self) -> Option<&'static str> {
        if self.was_heard() {
            self.notice = None;
        }
        self.notice
    }

    /// Speaks first, then draws.
    fn say(&mut self, words: &str) {
        let with_notice;
        let words = match self.unheard() {
            // When words are repeated, it may be part of them.
            Some(notice) if !words.starts_with(notice) => {
                with_notice = format!("{notice} {words}");
                self.session.said(&with_notice);
                &with_notice
            }
            _ => words,
        };
        self.heard = self.speaker.say(words, self.session.rate());
        let place = self.session.place();
        let cursor = self.session.cursor();
        let hints = self.session.hints();
        let caption = self.session.captions();
        let caption = caption.then(|| Caption::new(words, self.heard.clone()));
        self.machine
            .show(Picture::new(&place, cursor, &hints), caption);
    }
}
