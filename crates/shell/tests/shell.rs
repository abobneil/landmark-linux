//! The whole shell, with a voice, a sound device and consoles that are not
//! real. What counts here is what was heard and what the trace says.

use std::ops::ControlFlow;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use headland_shell::launcher::Launcher;
use headland_shell::picture::Picture;
use headland_shell::saved::Saved;
use headland_shell::session::Session;
use headland_shell::shell::{Event, Machine, Shell};
use headland_speech::fake::{Device, FakeSound, FakeVoice};
use headland_speech::{Health, Speaker, Trace};

const ESCAPE: u16 = 1;
const ENTER: u16 = 28;
const CONTROL: u16 = 29;
const ALT: u16 = 56;
const R: u16 = 19;
const H: u16 = 35;
const F2: u16 = 60;
const END: u16 = 107;
const DOWN: u16 = 108;
const INSERT: u16 = 110;

/// A folder that lasts as long as the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("headland-shell-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o700)).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Consoles {
    broken: bool,
    shown: Vec<u8>,
    /// How many utterances were queued when the console was asked for.
    queued_before: usize,
}

struct FakeMachine {
    consoles: Arc<Mutex<Consoles>>,
    trace: PathBuf,
}

impl Machine for FakeMachine {
    fn show(&mut self, _picture: Picture) {}

    fn show_console(&mut self, number: u8) -> Result<(), String> {
        let mut consoles = self.consoles.lock().unwrap();
        consoles.queued_before = texts(&self.trace, "queued").len();
        if consoles.broken {
            return Err("broken".into());
        }
        consoles.shown.push(number);
        Ok(())
    }
}

/// The texts of one kind of event, in order.
fn texts(trace: &Path, event: &str) -> Vec<String> {
    let label = format!("\"event\":\"{event}\"");
    std::fs::read_to_string(trace)
        .unwrap()
        .lines()
        .filter(|line| line.contains(&label))
        .map(|line| {
            let text = line.split("\"text\":\"").nth(1).unwrap();
            text.trim_end_matches("\"}").to_string()
        })
        .collect()
}

struct Rig<'a> {
    shell: Shell<FakeMachine>,
    sound: FakeSound,
    consoles: Arc<Mutex<Consoles>>,
    returns: Receiver<Event>,
    folder: &'a Folder,
}

impl<'a> Rig<'a> {
    fn start(folder: &'a Folder, device: Device, in_front: bool) -> Self {
        let trace = folder.0.join("trace");
        let sound = FakeSound::new(device);
        let (send, returns) = channel();
        let speaker = Speaker::start(
            || FakeVoice,
            {
                let sound = sound.clone();
                move || sound
            },
            Vec::new,
            Trace::to_file(&trace).unwrap(),
            move |generation| {
                let _ = send.send(Event::SoundReturned(generation));
            },
        );
        let consoles = Arc::new(Mutex::new(Consoles::default()));
        let machine = FakeMachine {
            consoles: consoles.clone(),
            trace,
        };
        let session = Session::new(Box::new(Launcher), 1);
        let saved = Saved::new(Some(&folder.0));
        Self {
            shell: Shell::start(session, speaker, machine, saved, in_front),
            sound,
            consoles,
            returns,
            folder,
        }
    }

    fn texts(&self, event: &str) -> Vec<String> {
        texts(&self.folder.0.join("trace"), event)
    }

    fn take(&mut self, event: Event) {
        assert_eq!(self.shell.take(event), ControlFlow::Continue(()));
    }

    fn press(&mut self, code: u16) {
        self.take(Event::Key { code, down: true });
        self.take(Event::Key { code, down: false });
    }

    fn until(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition(self) {
            assert!(Instant::now() < deadline, "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Loses the sound device and gets it back. The shell does not know yet.
    fn lose_sound(&mut self) -> Event {
        self.sound.set(Device::Absent);
        self.until("loss", |rig| {
            rig.shell.speaker().health() == Health::NoDevice
        });
        self.sound.set(Device::Playing);
        self.returns.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn hears(&self, words: &str) {
        self.until(words, |rig| {
            rig.texts("finished")
                .last()
                .is_some_and(|last| last == words)
        });
        assert!(self.sound.heard().ends_with(words), "{words} in the sound");
    }
}

const GREETING: &str = "Headland. Launcher. Notes, 1 of 4.";

#[test]
fn greets_and_answers() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.press(DOWN);
    rig.hears("Settings, 2 of 4");
}

#[test]
fn any_key_stops_speech() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    for key in [CONTROL, DOWN] {
        let hold = rig.sound.hold_words(1);
        rig.press(DOWN);
        let words = rig.texts("queued").last().unwrap().clone();
        hold.wait();
        rig.press(key);
        drop(hold);
        rig.until("stop", |rig| rig.texts("cancelled").last() == Some(&words));
        assert!(!rig.texts("finished").contains(&words));
    }
}

#[test]
fn says_where_the_person_is_once_when_sound_returns() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let returned = rig.lose_sound();
    // The device plays again, but the shell has not heard of it. Its answer to
    // a key must not be heard as well as the place.
    rig.press(DOWN);
    rig.take(returned);
    rig.hears("Launcher, list. Settings, 2 of 4.");
    rig.press(DOWN);
    rig.hears("Help, 3 of 4");
    assert_eq!(
        rig.texts("started"),
        [
            GREETING,
            "Launcher, list. Settings, 2 of 4.",
            "Help, 3 of 4"
        ]
    );
    assert_eq!(rig.texts("failed"), ["Settings, 2 of 4"]);
}

#[test]
fn speaks_of_a_console_only_once_it_is_there() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let leave = |rig: &mut Rig| {
        for code in [CONTROL, ALT, F2] {
            rig.take(Event::Key { code, down: true });
        }
    };

    rig.consoles.lock().unwrap().broken = true;
    leave(&mut rig);
    rig.hears("Text console 2 did not open. Launcher. Notes, 1 of 4.");
    assert_eq!(rig.consoles.lock().unwrap().queued_before, 1);
    for code in [CONTROL, ALT, F2] {
        rig.take(Event::Key { code, down: false });
    }

    rig.consoles.lock().unwrap().broken = false;
    leave(&mut rig);
    rig.hears("Text console 2. It does not speak. Press Control Alt F1 to come back.");
    assert_eq!(rig.consoles.lock().unwrap().queued_before, 2);
    assert_eq!(rig.consoles.lock().unwrap().shown, [2]);

    // These were typed before the switch, but come late.
    for code in [CONTROL, ALT, F2] {
        rig.take(Event::Key { code, down: false });
    }
    let keys = std::fs::read_to_string(folder.0.join("trace")).unwrap();
    rig.press(H);
    rig.take(Event::Left);
    rig.press(H);
    assert_eq!(
        std::fs::read_to_string(folder.0.join("trace")).unwrap(),
        keys
    );
    rig.take(Event::Returned);
    rig.hears("Launcher, list. Notes, 1 of 4.");
    rig.press(DOWN);
    rig.hears("Settings, 2 of 4");
}

#[test]
fn says_again_how_to_come_back_if_that_was_cut_off() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let hold = rig.sound.hold_words(2);
    for code in [CONTROL, ALT, F2] {
        rig.take(Event::Key { code, down: true });
    }
    hold.wait();
    rig.sound.set(Device::Absent);
    drop(hold);
    let way_back = "Text console 2. It does not speak. Press Control Alt F1 to come back.";
    rig.until("failure", |rig| rig.texts("failed") == [way_back]);
    let returned = rig.lose_sound();
    rig.take(returned);
    rig.hears(way_back);
    // Once it was heard, a person who works there is left in peace.
    let count = rig.texts("queued").len();
    let returned = rig.lose_sound();
    rig.take(returned);
    assert_eq!(rig.texts("queued").len(), count);
    rig.take(Event::Returned);
    rig.hears("Launcher, list. Notes, 1 of 4.");
}

#[test]
fn keeps_the_greeting_for_a_person_who_is_away() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, false);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(rig.texts("queued"), [""; 0]);
    rig.take(Event::Returned);
    rig.hears(GREETING);
}

#[test]
fn comes_back_after_a_failure_and_says_so() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.press(DOWN);
    drop(rig);
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Headland restarted. Launcher. Settings, 2 of 4.");
}

/// What systemd does when the shell ends, with a `systemctl` that works or not.
fn after_shell(folder: &Folder, status: &str, systemctl: &str) -> bool {
    let fake = folder.0.join("systemctl");
    let called = folder.0.join("called");
    let script = format!(
        "#!/bin/sh\necho \"$@\" > {}\n{systemctl}\n",
        called.display()
    );
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, PermissionsExt::from_mode(0o755)).unwrap();
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../system/usr/lib/headland/after-shell"
    );
    let path = format!("{}:{}", folder.0.display(), std::env::var("PATH").unwrap());
    Command::new("sh")
        .arg(script)
        .env("PATH", path)
        .env("RUNTIME_DIRECTORY", &folder.0)
        .env("SERVICE_RESULT", "success")
        .env("EXIT_STATUS", status)
        .env_remove("HEADLAND_SHUT_DOWN")
        .status()
        .unwrap();
    std::fs::read_to_string(called).is_ok_and(|call| call.contains("start poweroff.target"))
}

#[test]
fn a_failed_shut_down_is_announced() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.press(END);
    rig.press(ENTER);
    rig.press(DOWN);
    let end = rig.shell.take(Event::Key {
        code: ENTER,
        down: true,
    });
    assert_eq!(end, ControlFlow::Break(()));
    assert_eq!(rig.texts("finished").last().unwrap(), "Shutting down");
    drop(rig);
    assert!(after_shell(&folder, "10", "exit 1"));

    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Shutting down failed. Shut down the computer? No, 1 of 2.");
    rig.press(ESCAPE);
    rig.hears("Launcher. Shut down, 4 of 4.");
}

/// A shell whose computer should be off.
fn after_failed_shut_down(folder: &Folder) -> Rig<'_> {
    std::fs::write(folder.0.join("position"), "shutting down\n175\nsettings").unwrap();
    Rig::start(folder, Device::Hung, true)
}

const FAILED: &str = "Shutting down failed. Launcher, list. Settings, 2 of 4.";

#[test]
fn a_failed_shut_down_is_told_until_it_was_heard() {
    let folder = Folder::new();
    let mut rig = after_failed_shut_down(&folder);
    let hold = rig.sound.hold_words(3);
    rig.sound.set(Device::Playing);
    hold.wait();
    rig.sound.set(Device::Absent);
    drop(hold);
    rig.until("failure", |rig| !rig.texts("failed").is_empty());
    let returned = rig.lose_sound();
    rig.take(returned);
    rig.hears(FAILED);
    // Now it was heard.
    let returned = rig.lose_sound();
    rig.take(returned);
    rig.hears("Launcher, list. Settings, 2 of 4.");
    rig.press(DOWN);
    rig.hears("Help, 3 of 4");
}

#[test]
fn a_key_does_not_hide_that_shutting_down_failed() {
    let folder = Folder::new();
    let mut rig = after_failed_shut_down(&folder);
    rig.press(DOWN);
    rig.sound.set(Device::Playing);
    rig.hears("Shutting down failed. Help, 3 of 4");
    rig.press(DOWN);
    rig.hears("Shut down, 4 of 4");
}

#[test]
fn repeat_says_that_shutting_down_failed() {
    let folder = Folder::new();
    let mut rig = after_failed_shut_down(&folder);
    rig.sound.set(Device::Playing);
    let words = "Shutting down failed. Launcher. Settings, 2 of 4.";
    rig.hears(words);
    for _ in 0..2 {
        let before = rig.texts("finished").len();
        rig.take(Event::Key {
            code: INSERT,
            down: true,
        });
        rig.press(R);
        rig.take(Event::Key {
            code: INSERT,
            down: false,
        });
        rig.until("repeat", |rig| rig.texts("finished").len() > before);
        rig.hears(words);
    }
}

#[test]
fn a_crash_does_not_hide_that_shutting_down_failed() {
    let folder = Folder::new();
    drop(after_failed_shut_down(&folder));
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Shutting down failed. Launcher. Notes, 1 of 4.");
}

#[test]
fn systemd_starts_the_shell_again_after_a_failed_shut_down() {
    let unit = include_str!("../../../system/usr/lib/systemd/system/headland-shell.service");
    assert!(unit.contains("\nRestart=always\n"));
    assert!(!unit.contains("RestartPreventExitStatus"));
}

#[test]
fn a_planned_end_is_not_a_failure() {
    let folder = Folder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.press(DOWN);
    drop(rig);
    assert!(!after_shell(&folder, "TERM", "exit 0"));
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
}
