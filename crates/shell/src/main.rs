//! The shell on a real machine: keyboard, voice, screen and systemd.
//!
//! Settings, all from the environment:
//! - `HEADLAND_AUDIO_DEVICE`: the ALSA device. "default" if not set.
//! - `HEADLAND_SPEECH_TRACE`: a file to record every utterance and key in.
//! - `RUNTIME_DIRECTORY`: from systemd. Remembers the place after a failure.

mod console;
mod systemd;

use std::env;
use std::path::Path;
use std::process::exit;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::launcher::Launcher;
use headland_shell::saved::Saved;
use headland_shell::session::Session;
use headland_shell::shell::{Event, Shell};
use headland_speech::alsa::AlsaSound;
use headland_speech::espeak::Espeak;
use headland_speech::{Health, Speaker, Trace, tones};

use console::Console;

const VOICE: &str = "en-us";

/// Ending with this status asks systemd to turn the computer off. The shell
/// runs without the right to do that itself.
const SHUT_DOWN: i32 = 10;

fn main() {
    let device = env::var("HEADLAND_AUDIO_DEVICE").unwrap_or_else(|_| "default".into());
    let (events, inbox) = channel();
    let sound_events = events.clone();
    let speaker = Speaker::start(
        || Espeak::load(VOICE).expect("no voice"),
        AlsaSound::new(&device),
        tones::start(),
        open_trace(),
        move || {
            let _ = sound_events.send(Event::SoundReturned);
        },
    );
    let console = Console::take_over().expect("no text console on standard input");
    let number = console.number();
    let in_front = console.is_in_front();
    let session = Session::new(Box::new(Launcher), number);
    thread::spawn(move || {
        let error = console::read_input(number, in_front, &events).unwrap_err();
        // Without keys the shell is of no use. A new start may find them again.
        eprintln!("lost the keyboard: {error}");
        exit(1);
    });
    let folder = env::var_os("RUNTIME_DIRECTORY");
    let saved = Saved::new(folder.as_deref().map(Path::new));
    let mut shell = Shell::start(session, speaker, console, saved, in_front);

    let started = Instant::now();
    loop {
        match inbox.recv_timeout(Duration::from_millis(500)) {
            Ok(event) => {
                if shell.take(event).is_break() {
                    exit(SHUT_DOWN);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => exit(1),
        }
        // Without these messages systemd starts the shell again: at first
        // after TimeoutStartSec, later after WatchdogSec.
        match shell.speaker().health() {
            Health::Working => systemd::notify("READY=1\nWATCHDOG=1\nSTATUS=Speaking"),
            Health::NoDevice => {
                systemd::notify("READY=1\nWATCHDOG=1\nSTATUS=Silent: waiting for a sound device");
            }
            Health::Failing => systemd::notify("STATUS=Silent: the voice or sound is failing"),
        }
        // The place has proved safe to come back to, even if no key was pressed.
        if started.elapsed() > Duration::from_secs(10) {
            shell.keep_position();
        }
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
