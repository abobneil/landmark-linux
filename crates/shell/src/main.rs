//! The shell on a real machine: keyboard, voice, screen and systemd.
//!
//! What the person chose is in a file, see settings.rs. Settings of the computer
//! are in the environment:
//! - `HEADLAND_AUDIO_DEVICE`: the ALSA device, unless the person chose one.
//!   "default" if not set.
//! - `HEADLAND_SPEECH_TRACE`: a file to record every utterance and key in.
//! - `HEADLAND_CAPTIONS`: "always" starts with captions on, for development.
//! - `RUNTIME_DIRECTORY`: from systemd. Remembers the place after a failure.
//! - `STATE_DIRECTORY`: from the unit file. Has the file with the person's settings.

mod console;
mod display;
mod screen;

use std::env;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::captions::Caption;
use headland_shell::light::{Light, Request};
use headland_shell::picture::Picture;
use headland_shell::preferences::Preferences;
use headland_shell::saved::{Failure, Saved};
use headland_shell::session::Session;
use headland_shell::settings::{Keeper, Settings};
use headland_shell::shell::{Event, Machine, Shell};
use headland_shell::systemd;
use headland_speech::alsa::{AlsaSound, SoundDevice};
use headland_speech::espeak::Espeak;
use headland_speech::{FirstSound, Health, Signal, Speaker, Trace, tones};

use console::Console;

const VOICE: &str = "en-us";

/// How long a voice that ended the last run waits until the person knows. Enough
/// to find a sound device that plays, and less than a voice may take to load.
const TELLING: Duration = Duration::from_secs(6);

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
    let folder = |name| env::var_os(name).map(PathBuf::from);
    let mut saved = Saved::new(folder("RUNTIME_DIRECTORY").as_deref());
    let state = folder("STATE_DIRECTORY");
    let settings = Settings::load(state.as_deref());
    let screen_at_startup = settings.screen_at_startup;
    let mut preferences = Preferences::new(settings, &device, {
        let events = events.clone();
        move || {
            let events = events.clone();
            thread::spawn(move || events.send(Event::DevicesFound(SoundDevice::all())));
        }
    });
    if !preferences.is_usual(preferences.device()) && saved.did_hang(preferences.device()) {
        preferences.drop_device();
    }
    let volume = preferences.now().volume;
    let sound_of = move |failure| match failure {
        Failure::First => tones::speech_failed(volume),
        Failure::Again => tones::speech_still_fails(volume),
    };
    // A voice that ends the shell must not do so before the person knows.
    let (told, was_told) = channel::<()>();
    let owed = saved.begin_voice().map(|failure| {
        let was_heard = saved.failure_was_heard(true);
        Signal {
            sound: sound_of(failure),
            when_heard: Box::new(move || {
                was_heard();
                drop(told);
            }),
        }
    });
    let failure = saved.voice_failure();
    let failure_was_heard = saved.failure_was_heard(false);
    let sound_events = events.clone();
    let speaker = Speaker::start(
        vec![Box::new(move || {
            // Ends at once if there was nothing to tell.
            let _ = was_told.recv_timeout(TELLING);
            Ok(Box::new(Espeak::load(VOICE)?))
        })],
        AlsaSound::new,
        preferences.devices(),
        move || match owed {
            Some(signal) => FirstSound::Signal(signal),
            None => tones::start(volume).into(),
        },
        move || Signal {
            sound: sound_of(failure()),
            when_heard: Box::new(failure_was_heard.clone()),
        },
        open_trace(),
        move |returned| {
            let _ = sound_events.send(Event::SoundReturned(returned));
        },
    );
    if only_check {
        preferences.heard_on(&device);
        preferences.confirm_device();
        let session = Session::new(preferences, 1);
        let keeper = Keeper::new(None, |_| {});
        let shell = Shell::start(session, speaker, NoConsole, saved, keeper, true);
        shell.speaker().wait(Duration::from_secs(15));
        exit(i32::from(!shell.was_heard()));
    }
    let screen_on = saved.screen(screen_at_startup);
    let console = Console::take_over(events.clone());
    let console = console.expect("no text console on standard input");
    let number = console.number();
    let in_front = console.is_in_front();
    let mut session = Session::new(preferences, number);
    session.light = Light::new(screen_on);
    session.set_captions(env::var_os("HEADLAND_CAPTIONS").is_some_and(|when| when == "always"));
    let save_events = events.clone();
    let keeper = Keeper::new(state.as_deref(), move |worked| {
        let _ = save_events.send(Event::SettingsSaved { worked });
    });
    thread::spawn(move || {
        let error = console::read_input(number, in_front, &events).unwrap_err();
        // Without keys the shell is of no use. A new start may find them again.
        eprintln!("lost the keyboard: {error}");
        exit(1);
    });
    let mut shell = Shell::start(session, speaker, console, saved, keeper, in_front);

    let started = Instant::now();
    loop {
        // The computer shuts down as soon as the last words were heard.
        let at_most = if shell.is_ending() { 1 } else { 500 };
        match inbox.recv_timeout(Duration::from_millis(at_most)) {
            Ok(event) => shell.take(event),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => exit(1),
        }
        shell.tick(Instant::now());
        if shell.is_over() {
            exit(SHUT_DOWN);
        }
        // The end has limits of its own. Starting again would undo it.
        let health = if shell.is_ending() {
            Health::Working
        } else {
            shell.speaker().health()
        };
        if health == Health::Broken {
            eprintln!("speech fails again and again");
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
    fn show(&mut self, _: Picture, _: Option<Caption>) {}

    fn ask_screen(&mut self, _: Request) {}

    fn show_console(&mut self, _: u8) {}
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
