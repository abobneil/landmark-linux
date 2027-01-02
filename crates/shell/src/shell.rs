//! What the shell does with each thing that happens.

use std::cell::Ref;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use headland_speech::alsa::SoundDevice;
use headland_speech::{Health, Progress, Returned, Speaker};

use crate::captions::Caption;
use crate::keys::Keyboard;
use crate::light::{OFF, Request};
use crate::messages::{
    Messages, NOT_SAVED, OTHER_DEVICE, RESTARTED, SCREEN_NOT_OFF, SCREEN_NOT_ON, SHUT_DOWN_FAILED,
};
use crate::picture::Picture;
use crate::preferences::Preferences;
use crate::saved::{Saved, Start};
use crate::session::{Effect, Session};
use crate::settings::{Keeper, Settings};
use crate::spoken;

/// So long without a key, and a change that may have taken speech away ends.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long another text console has to come to the front.
const SWITCH_TIME: Duration = Duration::from_secs(1);

/// While the computer is to shut down, something has to be heard at least this
/// often. The disk has as long to save the settings.
const QUIET: Duration = Duration::from_secs(5);

/// The computer shuts down after this time in any case. At the slowest rate all
/// messages together take 21 seconds, and a loss of sound may come between.
pub const LAST_WORDS: Duration = Duration::from_secs(28);

/// The parts of the computer the shell acts on, apart from sound.
pub trait Machine {
    /// Without a caption only the picture is shown.
    fn show(&mut self, picture: Picture, caption: Option<Caption>);

    /// What the screen has to be like from now on. Returns at once. The answer
    /// comes as `Event::ScreenTurned` with the number of the request.
    fn ask_screen(&mut self, request: Request);

    /// Brings another text console to the front. Returns at once. `Event::Left`
    /// comes when the console is there.
    fn show_console(&mut self, number: u8);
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
    /// Words were lost, or the sound device was. Now there is sound again.
    SoundReturned(Returned),
    /// What came of writing the settings to the disk.
    SettingsSaved {
        worked: bool,
    },
    /// The sound devices that there are now.
    DevicesFound(Vec<SoundDevice>),
    /// Whether the screen is as this request wants it, or not any more.
    ScreenTurned {
        request: u64,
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
    /// The console the person asked for, and until when it has to be there.
    going_to: Option<(u8, Instant)>,
    keeper: Keeper,
    /// What was given to the keeper last.
    kept: Settings,
    /// The words that wait for another sound device.
    waiting: Option<String>,
    last_key: Instant,
    messages: Messages,
    /// The device that plays in place of the one the person decided on. They are
    /// told once.
    other_device: Option<String>,
    /// How far the last words were heard, and on which sound device.
    progress: Arc<Progress>,
    said_on: String,
    /// The first words in the shell's own console. They wait if the person is
    /// at another one.
    greeting: Option<fn(&mut Session) -> String>,
    ending: Option<Ending>,
    /// "Screen off" never waits behind other words, where it could become
    /// untrue. It is said once they are over, if it is still true then.
    owes_off: bool,
}

/// The person wants to shut down. It waits for what they must hear before.
struct Ending {
    /// What the shell said to it.
    words: String,
    since: Instant,
    /// As long as it writes the settings.
    writer: Option<JoinHandle<bool>>,
    /// All that was said since. Together they tell whether anything is heard.
    spoken: Vec<Arc<Progress>>,
    reached: usize,
    last_heard: Instant,
    is_over: bool,
}

impl<M: Machine> Shell<M> {
    /// Greets the person if the shell's console is the one in front. If not, it
    /// says how to get there, and greets the person then. The speaker uses the
    /// devices that the preferences of the session name.
    pub fn start(
        mut session: Session,
        speaker: Speaker,
        machine: M,
        mut saved: Saved,
        keeper: Keeper,
        in_front: bool,
    ) -> Self {
        let mut messages = Messages::default();
        let failure = match saved.take() {
            Start::Fresh => None,
            Start::AfterFailure(position) => Some((position, RESTARTED)),
            Start::AfterFailedShutDown(position) => Some((position, SHUT_DOWN_FAILED)),
        };
        let mut greeting: fn(&mut Session) -> String = Session::greeting;
        if let Some((position, message)) = failure {
            session.restore(&position);
            messages.add(message);
            greeting = Session::arrive;
        }
        let kept = session.preferences().kept().clone();
        if !session.preferences().is_usual(speaker.device()) {
            saved.begin_device(speaker.device());
        }
        let mut shell = Self {
            session,
            keyboard: Keyboard::default(),
            speaker,
            machine,
            saved,
            away: !in_front,
            going_to: None,
            keeper,
            kept,
            waiting: None,
            last_key: Instant::now(),
            messages,
            other_device: None,
            progress: Arc::default(),
            said_on: String::new(),
            greeting: Some(greeting),
            ending: None,
            owes_off: false,
        };
        shell.session.light.start(in_front, Instant::now());
        shell.ask_screen();
        if in_front {
            shell.greet();
        } else {
            let words = shell.session.is_elsewhere();
            shell.say_after_messages(&words);
        }
        shell
    }

    /// For a person who is at the shell's own console now.
    fn greet(&mut self) {
        let words = self.greeting.take().unwrap_or(Session::where_am_i);
        let words = words(&mut self.session);
        self.say_after_messages(&words);
    }

    pub fn speaker(&self) -> &Speaker {
        &self.speaker
    }

    pub fn preferences(&self) -> Ref<'_, Preferences> {
        self.session.preferences()
    }

    /// Whether the last words were heard to the end.
    pub fn was_heard(&self) -> bool {
        self.progress.was_heard()
    }

    /// Notes the position as one that is safe to come back to.
    pub fn keep_position(&mut self) {
        let shutting_down = self.ending.is_some() || self.messages.contains(SHUT_DOWN_FAILED);
        self.saved.keep(&self.session.save(), shutting_down);
    }

    /// Whether the person wants to shut down. It waits for what they must hear.
    pub fn is_ending(&self) -> bool {
        self.ending.is_some()
    }

    /// Whether the computer should be shut down now.
    pub fn is_over(&self) -> bool {
        self.ending.as_ref().is_some_and(|ending| ending.is_over)
    }

    /// To be called often: some things happen because nothing else does.
    pub fn tick(&mut self, now: Instant) {
        self.note_what_was_heard();
        // Only a device that hangs keeps its note. See `Saved::begin_device`.
        if !self.speaker.is_changing() && self.speaker.health() == Health::Working {
            self.saved.end_device();
        }
        if self.was_heard() {
            self.saved.voice_works();
        }
        if let Some((number, _)) = self.going_to.take_if(|(_, until)| now >= *until) {
            self.show_own_console(true);
            let words = self.session.stayed(number);
            self.say(&words);
        }
        let words = self.session.light.tick(now);
        self.tell_of_screen(words);
        if now.saturating_duration_since(self.last_key) > PATIENCE
            && self.session.preferences().is_risky()
        {
            let words = self.session.give_up_change();
            self.stop_speech();
            self.say(&words);
        }
        self.follow_preferences();
        self.say_screen_off();
        self.end(now);
    }

    /// Looks whether there is anything left to wait for before the computer
    /// shuts down.
    fn end(&mut self, now: Instant) {
        let Some(mut ending) = self.ending.take() else {
            return;
        };
        let heard = |words: &Arc<Progress>| words.reached() + usize::from(words.has_begun());
        let reached = ending.spoken.iter().map(heard).sum();
        if reached != ending.reached {
            ending.reached = reached;
            ending.last_heard = now;
        }
        let is_quiet = |ending: &Ending| now.saturating_duration_since(ending.last_heard) > QUIET;
        let gives_up = is_quiet(&ending);
        let writer = &mut ending.writer;
        if let Some(writer) = writer.take_if(|writer| gives_up || writer.is_finished()) {
            if writer.is_finished() && writer.join().unwrap_or(false) {
                self.messages.remove(NOT_SAVED);
            } else {
                // This gets its own time.
                ending.last_heard = now;
                self.tell(NOT_SAVED);
                ending.spoken.push(self.progress.clone());
            }
        }
        // Only a message is worth waiting for a sound device.
        let is_silent = self.speaker.is_changing() || self.progress.is_over();
        let nothing_left = is_silent && self.messages.is_empty();
        let is_broken = self.speaker.health() == Health::Broken;
        ending.is_over = ending.writer.is_none() && (nothing_left || is_broken)
            || is_quiet(&ending)
            || now.saturating_duration_since(ending.since) > LAST_WORDS;
        self.ending = Some(ending);
    }

    pub fn take(&mut self, event: Event) {
        self.note_what_was_heard();
        self.handle(event);
        self.follow_preferences();
        self.say_screen_off();
    }

    /// A sound device counts only if words were played on that very one.
    fn note_what_was_heard(&mut self) {
        if self.was_heard() || self.progress.reached() > 0 {
            self.session.heard_on(&self.said_on);
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            // Too late for keys, and what comes of the settings is in `end`.
            Event::Key { .. } | Event::SettingsSaved { .. } if self.ending.is_some() => {}
            // The words of the end are the same everywhere.
            Event::Left | Event::Returned if self.ending.is_some() => {
                self.show_own_console(event == Event::Returned);
            }
            // Typed before the switch, or meant for the other console.
            Event::Key { .. } if self.away => {}
            Event::Key { code, down } => self.key(code, down),
            // Only one of the two may come, and late. Keys that were down are
            // let go at the other console in any case.
            Event::Left | Event::Returned => {
                self.keyboard.release_all();
                self.change_console(event == Event::Left);
            }
            Event::ScreenTurned { request, worked } => {
                let words = self.session.light.answer(request, worked, Instant::now());
                self.tell_of_screen(words);
            }
            Event::SettingsSaved { worked: true } => self.messages.remove(NOT_SAVED),
            Event::SettingsSaved { worked: false } => self.tell(NOT_SAVED),
            Event::DevicesFound(devices) => match self.session.devices_found(devices) {
                Some(words) => self.say(&words),
                None => self.draw(),
            },
            Event::SoundReturned(returned) => self.sound_returned(&returned),
        }
    }

    fn sound_returned(&mut self, returned: &Returned) {
        let changed = self.speaker.is_changing();
        if !self.speaker.returned(returned) {
            return;
        }
        // The speaker has dropped all words from before.
        self.messages.speech_ended();
        let mut waiting = self.waiting.take();
        let here = &*returned.device;
        let has_failed = {
            let preferences = self.session.preferences();
            preferences.is_trying_device() && preferences.playing() != here
        };
        if has_failed {
            waiting = Some(self.session.device_failed(here));
        }
        self.session.plays_on(here);
        self.follow_preferences();
        if let Some(words) = waiting {
            self.say(&words);
        } else if let Some(ending) = &self.ending {
            let words = ending.words.clone();
            self.say(&words);
        } else if changed {
            // The person stopped the words, but not these.
            self.tell_the_rest();
        } else if !self.away {
            let words = self.session.where_am_i();
            self.say_after_messages(&words);
        } else if !self.was_heard() {
            // Most likely they say how to come back.
            let words = self.session.last_words().to_string();
            self.say(&words);
        }
    }

    fn change_console(&mut self, away: bool) {
        let asked = self.going_to.take();
        // Also if the shell has not noticed the stay. The kernel cleared the
        // screen.
        self.show_own_console(!away);
        if away == self.away && (away || asked.is_none()) {
            return;
        }
        self.away = away;
        // Words about the place before are out of date.
        self.stop_speech();
        if !away {
            self.greet();
            return;
        }
        self.session.forget_change();
        let words = match asked {
            Some((number, _)) => self.session.went_to_console(number),
            // Somebody else did it, or it took too long.
            None => self.session.is_elsewhere(),
        };
        self.say(&words);
    }

    fn key(&mut self, code: u16, down: bool) {
        let Some(press) = self.keyboard.change(code, down) else {
            return;
        };
        // No place takes a secret yet. Once one does, its keys must not be traced.
        self.speaker.trace().key(&press.name());
        self.last_key = Instant::now();
        let reaction = self.session.press(&press);
        if reaction.effect == Some(Effect::Pause) {
            self.speaker.pause_or_go_on();
            return;
        }
        self.stop_speech();
        if reaction.effect == Some(Effect::ShutDown) {
            // This is another try.
            self.messages.remove(SHUT_DOWN_FAILED);
        }
        if let Some(words) = &reaction.say {
            self.say(words);
        }
        match reaction.effect {
            None | Some(Effect::Pause) => self.keep_position(),
            Some(Effect::Wait) => self.speaker.sound_working(),
            Some(Effect::Screen) => {
                self.messages.remove(SCREEN_NOT_ON);
                self.messages.remove(SCREEN_NOT_OFF);
                self.speaker.sound_working();
                self.ask_screen();
            }
            Some(Effect::Console(number)) => {
                self.speaker.sound_working();
                // Before the switch: nothing may be drawn over the other console.
                self.show_own_console(false);
                self.machine.show_console(number);
                self.going_to = Some((number, Instant::now() + SWITCH_TIME));
            }
            Some(Effect::ShutDown) => {
                self.going_to = None;
                let now = Instant::now();
                self.ending = Some(Ending {
                    words: reaction.say.unwrap_or_default(),
                    since: now,
                    writer: self.keeper.finish(),
                    spoken: vec![self.progress.clone()],
                    reached: 0,
                    last_heard: now,
                    is_over: false,
                });
                self.keep_position();
            }
        }
    }

    /// Hands over what changed in the preferences: the devices to the speaker,
    /// and what the person wants to keep to the disk.
    fn follow_preferences(&mut self) {
        let preferences = self.session.preferences();
        let device = preferences.playing();
        if device != self.speaker.device() {
            if !preferences.is_usual(device) {
                self.saved.begin_device(device);
            }
            // The device that answers has to open first.
            self.speaker.sound_working();
        }
        self.speaker.use_devices(preferences.devices());
        if !preferences.is_trying_device() {
            let other = preferences.is_other_device().then(|| preferences.playing());
            if other != self.other_device.as_deref() {
                self.other_device = other.map(Into::into);
                self.messages.remove(OTHER_DEVICE);
                if other.is_some() {
                    self.messages.add(OTHER_DEVICE);
                }
            }
        }
        if *preferences.kept() != self.kept {
            self.kept = preferences.kept().clone();
            self.keeper.save(&self.kept);
        }
    }

    /// Whether the shell's console is in front of the others from now on.
    fn show_own_console(&mut self, yes: bool) {
        self.session.light.in_front(yes, Instant::now());
        self.ask_screen();
    }

    fn ask_screen(&mut self) {
        self.owes_off = false;
        let request = self.session.light.request();
        // First, so that it also counts if the shell ends here.
        self.saved.keep_screen(request.on);
        self.machine.ask_screen(request);
    }

    fn tell_of_screen(&mut self, words: Option<&'static str>) {
        let Some(words) = words else { return };
        self.messages.remove(SCREEN_NOT_OFF);
        self.owes_off = words == OFF;
        if words == SCREEN_NOT_ON {
            // It goes off again.
            self.ask_screen();
        }
        if matches!(words, SCREEN_NOT_ON | SCREEN_NOT_OFF) {
            self.tell(words);
        } else if !self.owes_off {
            self.say(words);
        }
    }

    fn say_screen_off(&mut self) {
        let can_say = self.speaker.is_silent() && !self.speaker.is_changing();
        if self.owes_off && can_say && self.session.light.known() == Some(OFF) {
            self.say(OFF);
        }
    }

    fn stop_speech(&mut self) {
        self.speaker.stop();
        self.waiting = None;
        self.messages.speech_ended();
    }

    /// Tells the person something they must get, as soon as they can hear it.
    fn tell(&mut self, message: &'static str) {
        self.messages.add(message);
        // Otherwise it comes with the words that are said then.
        if !self.away && !self.speaker.is_changing() {
            self.tell_the_rest();
        }
    }

    fn tell_the_rest(&mut self) {
        let words = self.messages.missing_in("");
        if !words.is_empty() {
            self.speak(words);
        }
    }

    /// Says words, and then what the person still has to get.
    fn say(&mut self, words: &str) {
        self.follow_preferences();
        let messages = self.messages_for(words);
        self.speak(spoken::both(words, &messages));
    }

    /// For words about where the person is. What happened explains them.
    fn say_after_messages(&mut self, words: &str) {
        self.follow_preferences();
        let messages = self.messages_for(words);
        self.speak(spoken::both(&messages, words));
    }

    /// Words that wait for a device get them later.
    fn messages_for(&self, words: &str) -> String {
        if self.speaker.is_changing() {
            return String::new();
        }
        self.messages.missing_in(words)
    }

    /// Speaks first, then draws.
    fn speak(&mut self, words: String) {
        self.session.said(&words);
        self.owes_off &= !words.contains(OFF);
        self.progress = if self.speaker.is_changing() {
            let before = self.waiting.take().unwrap_or_default();
            self.waiting = Some(spoken::both(&before, &words));
            Arc::default()
        } else {
            self.said_on = self.speaker.device().into();
            let progress = self.speaker.say(&words, self.session.manner());
            self.messages.were_said(&words, &progress);
            progress
        };
        if let Some(ending) = &mut self.ending {
            ending.spoken.push(self.progress.clone());
        }
        self.draw();
    }

    fn draw(&mut self) {
        let mut place = self.session.place();
        if let Some(typed) = self.session.typed() {
            place.name = format!("{}: {typed}", place.name);
        }
        let cursor = self.session.cursor();
        let hints = self.session.hints();
        let caption = self.session.captions();
        let caption =
            caption.then(|| Caption::new(self.session.last_words().into(), self.progress.clone()));
        self.machine
            .show(Picture::new(&place, cursor, &hints), caption);
    }
}
