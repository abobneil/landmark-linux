//! What the shell does with each thing that happens.

use std::ops::ControlFlow;
use std::time::Duration;

use headland_speech::Speaker;

use crate::keys::Keyboard;
use crate::picture::Picture;
use crate::saved::{Saved, Start};
use crate::session::{Effect, Session};
use crate::spoken;

/// The parts of the computer the shell acts on, apart from sound.
pub trait Machine {
    fn show(&mut self, picture: Picture);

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
    /// The sound device went away, and is back.
    SoundReturned,
}

pub struct Shell<M> {
    session: Session,
    keyboard: Keyboard,
    speaker: Speaker,
    machine: M,
    saved: Saved,
    /// Whether another console is in front.
    away: bool,
    /// The first words, if the person was away at the start.
    greeting: Option<String>,
}

impl<M: Machine> Shell<M> {
    /// Greets the person, if the shell's console is the one in front.
    pub fn start(
        mut session: Session,
        speaker: Speaker,
        machine: M,
        mut saved: Saved,
        in_front: bool,
    ) -> Self {
        let greeting = match saved.take() {
            Start::Fresh => session.greeting(),
            Start::AfterFailure(position) => {
                session.restore(&position);
                session.greeting_after_failure()
            }
            Start::AfterFailedShutDown(position) => {
                session.restore(&position);
                session.greeting_after_failed_shut_down()
            }
        };
        let mut shell = Self {
            session,
            keyboard: Keyboard::default(),
            speaker,
            machine,
            saved,
            away: !in_front,
            greeting: None,
        };
        if in_front {
            shell.say(&greeting);
        } else {
            shell.greeting = Some(greeting);
        }
        shell
    }

    pub fn speaker(&self) -> &Speaker {
        &self.speaker
    }

    /// Notes the position as one that is safe to come back to.
    pub fn keep_position(&mut self) {
        self.saved.keep(&self.session.save());
    }

    /// Breaks when the computer should be shut down.
    pub fn take(&mut self, event: Event) -> ControlFlow<()> {
        match event {
            Event::Key { code, down } => return self.key(code, down),
            Event::Left => {
                self.away = true;
                // The keys are let go at the other console.
                self.keyboard.release_all();
            }
            Event::Returned => {
                self.away = false;
                self.speaker.stop();
                let words = match self.greeting.take() {
                    Some(greeting) => greeting,
                    None => self.session.where_am_i(),
                };
                self.say(&words);
            }
            Event::SoundReturned => {
                // Nobody heard the last words. They may be out of date, too.
                self.speaker.stop();
                if !self.away {
                    let words = self.session.where_am_i();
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
        if let Some(words) = reaction.say {
            self.say(&words);
        }
        match reaction.effect {
            None => self.keep_position(),
            Some(Effect::Console(number)) => {
                let words = match self.machine.show_console(number) {
                    Ok(()) => self.session.went_to_console(number),
                    Err(problem) => {
                        eprintln!("cannot show console {number}: {problem}");
                        self.session.stayed(number)
                    }
                };
                self.say(&words);
            }
            Some(Effect::ShutDown) => {
                self.saved.shutting_down(&self.session.save());
                self.speaker.wait(Duration::from_secs(5));
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// Speaks first, then draws.
    fn say(&mut self, words: &str) {
        self.speaker.say(words, self.session.rate());
        let place = self.session.place();
        let cursor = self.session.cursor();
        let hints = spoken::hints(&place, cursor, self.session.can_go_back());
        self.machine
            .show(Picture::new(&place, cursor, &hints, words));
    }
}
