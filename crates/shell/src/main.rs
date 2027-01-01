//! The shell on a real machine: keyboard, voice, screen and systemd.
//!
//! Settings, all from the environment:
//! - `HEADLAND_AUDIO_DEVICE`: the ALSA device. "default" if not set.
//! - `HEADLAND_SPEECH_TRACE`: a file to record every utterance and key in.
//! - `RUNTIME_DIRECTORY`: from systemd. Remembers the place after a failure.

mod console;

use std::env;
use std::path::Path;
use std::process::exit;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::launcher::Launcher;
use headland_shell::picture::Picture;
use headland_shell::saved::Saved;
use headland_shell::session::Session;
use headland_shell::shell::{Event, Machine, Shell};
use headland_shell::systemd;
use headland_speech::alsa::AlsaSound;
use headland_speech::espeak::Espeak;
use headland_speech::{Health, Speaker, Trace, tones};

use console::Console;

const VOICE: &str = "en-us";

/// Ending with this status asks systemd to turn the computer off. The shell
/// runs without the right to do that itself.
const SHUT_DOWN: i32 = 10;

fn main() {
    // Instead of a run: greets on the sound device given and ends, without a
    // console. The installer and the speed check use it.
    let option = env::args().nth(1);
    let only_check = option.as_deref() == Some("--check");
    let device = env::var("HEADLAND_AUDIO_DEVICE").unwrap_or_else(|_| "default".into());
    // For the installer too. The sound card itself may come later.
    if option.as_deref() == Some("--check-device") {
        if let Err(problem) = AlsaSound::check_name(&device) {
            eprintln!("HEADLAND_AUDIO_DEVICE={device}: {problem}");
            exit(1);
        }
        return;
    }
    let (events, inbox) = channel();
    let sound_events = events.clone();
    let speaker = Speaker::start(
        || Espeak::load(VOICE).expect("no voice"),
        move || AlsaSound::new(&device),
        tones::start,
        open_trace(),
        move |generation| {
            let _ = sound_events.send(Event::SoundReturned(generation));
        },
    );
    if only_check {
        let session = Session::new(Box::new(Launcher), 1);
        let shell = Shell::start(session, speaker, NoConsole, Saved::new(None), true);
        shell.speaker().wait(Duration::from_secs(15));
        exit(i32::from(!shell.was_heard()));
    }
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
        let health = shell.speaker().health();
        if health == Health::Broken {
            eprintln!("words fail again and again");
            exit(1);
        }
        systemd::notify(systemd::report(health));
        // The place has proved safe to come back to, even if no key was pressed.
        if started.elapsed() > Duration::from_secs(10) {
            shell.keep_position();
        }
    }
}

struct NoConsole;

impl Machine for NoConsole {
    fn show(&mut self, _: Picture) {}

    fn show_console(&mut self, _: u8) -> Result<(), String> {
        Err("there is none".into())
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
