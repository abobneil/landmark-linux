//! The shell on a real machine: keyboard, voice, screen and systemd.
//!
//! Settings, all from the environment:
//! - `HEADLAND_AUDIO_DEVICE`: the ALSA device. "default" if not set.
//! - `HEADLAND_SPEECH_TRACE`: a file to record every utterance and key in.
//! - `RUNTIME_DIRECTORY`: from systemd. Remembers the place after a failure.

mod console;
mod systemd;

use std::env;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::keys::Keyboard;
use headland_shell::launcher::Launcher;
use headland_shell::picture::Picture;
use headland_shell::session::{Effect, Session};
use headland_shell::spoken;
use headland_speech::alsa::AlsaSound;
use headland_speech::espeak::Espeak;
use headland_speech::{Speaker, Trace, tones};

use console::{Input, Screen};

const VOICE: &str = "en-us";

/// Ending with this status asks systemd to turn the computer off. The shell
/// runs without the right to do that itself.
const SHUT_DOWN: i32 = 10;

fn main() {
    let device = env::var("HEADLAND_AUDIO_DEVICE").unwrap_or_else(|_| "default".into());
    let speaker = Speaker::start(
        || Espeak::load(VOICE).expect("no voice"),
        AlsaSound::new(&device),
        tones::start(),
        open_trace(),
    );
    console::take_over().expect("no text console on standard input");
    run(speaker, Screen::start());
}

fn run(speaker: Speaker, screen: Screen) {
    let mut shell = Shell {
        session: Session::new(Box::new(Launcher)),
        keyboard: Keyboard::default(),
        speaker,
        screen,
        saved: Saved::new(),
    };
    let greeting = match shell.saved.take() {
        Some(position) => {
            shell.session.restore(&position);
            shell.session.greeting_after_failure()
        }
        None => shell.session.greeting(),
    };
    shell.say(&greeting);

    let (send, inputs) = channel();
    thread::spawn(move || {
        let error = console::read_input(send, |input| input).unwrap_err();
        // Without keys the shell is of no use. A new start may find them again.
        eprintln!("lost the keyboard: {error}");
        exit(1);
    });
    systemd::notify("READY=1");
    let started = Instant::now();
    loop {
        match inputs.recv_timeout(Duration::from_secs(1)) {
            Ok(input) => shell.take(input),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => exit(1),
        }
        // If this or the speech thread hangs, systemd starts the shell again.
        if shell.speaker.is_alive() {
            systemd::notify("WATCHDOG=1");
        }
        // The place has proved safe to come back to, even if no key was pressed.
        if started.elapsed() > Duration::from_secs(10) {
            shell.saved.keep(&shell.session.save());
        }
    }
}

struct Shell {
    session: Session,
    keyboard: Keyboard,
    speaker: Speaker,
    screen: Screen,
    saved: Saved,
}

impl Shell {
    fn take(&mut self, input: Input) {
        let (code, down) = match input {
            Input::Key { code, down } => (code, down),
            Input::Returned => {
                self.keyboard.release_all();
                self.speaker.stop();
                let words = self.session.where_am_i();
                self.say(&words);
                return;
            }
        };
        let Some(press) = self.keyboard.change(code, down) else {
            return;
        };
        // No place takes a secret yet. Once one does, its keys must not be traced.
        self.speaker.trace().key(&press.name());
        self.speaker.stop();
        let reaction = self.session.press(&press);
        if let Some(words) = reaction.say {
            self.say(&words);
        }
        match reaction.effect {
            None => self.saved.keep(&self.session.save()),
            Some(Effect::Console(number)) => {
                if let Err(error) = console::show(number) {
                    eprintln!("cannot show console {number}: {error}");
                }
                self.keyboard.release_all();
            }
            Some(Effect::ShutDown) => {
                self.speaker.wait(Duration::from_secs(5));
                exit(SHUT_DOWN);
            }
        }
    }

    /// Speaks first, then draws.
    fn say(&mut self, words: &str) {
        self.speaker.say(words, self.session.rate());
        let place = self.session.place();
        let cursor = self.session.cursor();
        let hints = spoken::hints(&place, cursor, self.session.can_go_back());
        self.screen
            .show(Picture::new(&place, cursor, &hints, words));
    }
}

fn open_trace() -> Trace {
    let Some(path) = env::var_os("HEADLAND_SPEECH_TRACE") else {
        return Trace::off();
    };
    Trace::to_file(Path::new(&path)).unwrap_or_else(|error| {
        // A missing trace must not keep the shell silent.
        eprintln!("no speech trace in {}: {error}", path.display());
        Trace::off()
    })
}

/// The position to come back to if the shell fails. systemd keeps the file
/// over a failure and removes it when the shell ends normally.
struct Saved {
    path: Option<PathBuf>,
    last: String,
}

impl Saved {
    fn new() -> Self {
        Self {
            path: env::var_os("RUNTIME_DIRECTORY").map(|dir| Path::new(&dir).join("position")),
            last: String::new(),
        }
    }

    /// The position before a failure, or nothing after a normal start. Taking
    /// it empties the file until `keep`: if going back there is what fails, the
    /// next start is at the launcher.
    fn take(&mut self) -> Option<String> {
        let path = self.path.as_ref()?;
        let position = std::fs::read_to_string(path).ok();
        let _ = std::fs::write(path, "");
        position
    }

    fn keep(&mut self, position: &str) {
        if position == self.last {
            return;
        }
        if let Some(path) = &self.path {
            let _ = std::fs::write(path, position);
        }
        self.last = position.into();
    }
}
