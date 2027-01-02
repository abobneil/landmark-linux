//! The whole shell, with a voice, a sound device and consoles that are not
//! real. What counts here is what was heard and what the trace says.

use std::ops::ControlFlow;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use headland_shell::captions::Caption;
use headland_shell::light::Request;
use headland_shell::picture::Picture;
use headland_shell::preferences::Preferences;
use headland_shell::saved::Saved;
use headland_shell::session::Session;
use headland_shell::settings::{Keeper, Settings};
use headland_shell::shell::{Event, LAST_WORDS, Machine, Shell};
use headland_speech::fake::{Device, FakeSound, FakeVoice, TempFolder, devices};
use headland_speech::{Health, Sound, Speaker, Trace};

const USUAL: &str = FakeSound::USUAL;
const OTHER: &str = FakeSound::OTHER;

const ESCAPE: u16 = 1;
const ONE: u16 = 2;
const ENTER: u16 = 28;
const CONTROL: u16 = 29;
const SHIFT: u16 = 42;
const ALT: u16 = 56;
const X: u16 = 45;
const V: u16 = 47;
const H: u16 = 35;
const F1: u16 = 59;
const F2: u16 = 60;
const HOME: u16 = 102;
const END: u16 = 107;
const UP: u16 = 103;
const DOWN: u16 = 108;
const R: u16 = 19;
const S: u16 = 31;
const TAB: u16 = 15;
const INSERT: u16 = 110;

#[derive(Default)]
struct Consoles {
    shown: Vec<u8>,
    /// What the screen was told.
    captions: Vec<Option<String>>,
    requests: Vec<Request>,
}

struct FakeMachine {
    consoles: Arc<Mutex<Consoles>>,
}

impl Machine for FakeMachine {
    fn show(&mut self, _picture: Picture, caption: Option<Caption>) {
        let words = caption.map(|caption| caption.lines(usize::MAX).concat());
        self.consoles.lock().unwrap().captions.push(words);
    }

    fn ask_screen(&mut self, request: Request) {
        self.consoles.lock().unwrap().requests.push(request);
    }

    fn show_console(&mut self, number: u8) {
        self.consoles.lock().unwrap().shown.push(number);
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
    folder: &'a TempFolder,
}

impl<'a> Rig<'a> {
    fn start(folder: &'a TempFolder, device: Device, in_front: bool) -> Self {
        Self::start_on(folder, FakeSound::new(device), in_front)
    }

    fn start_on(folder: &'a TempFolder, sound: FakeSound, in_front: bool) -> Self {
        let trace = folder.join("trace");
        let (send, returns) = channel();
        let mut saved = Saved::new(Some(folder));
        let mut settings = Settings::load(Some(folder));
        if !folder.join("settings").exists() {
            settings.heard_device = Some(USUAL.into());
        }
        let mut preferences = Preferences::new(settings, USUAL, {
            let send = send.clone();
            move || _ = send.send(Event::DevicesFound(devices()))
        });
        if let Some(device) = saved.hung_device() {
            preferences.drop_device(&device);
        }
        let save_events = send.clone();
        let keeper = Keeper::new(Some(folder), move |worked| {
            let _ = save_events.send(Event::SettingsSaved { worked });
        });
        let speaker = Speaker::start(
            vec![FakeVoice::load()],
            {
                let sound = sound.clone();
                move |name| {
                    let mut sound = sound;
                    sound.select(name);
                    sound
                }
            },
            preferences.devices(),
            || Vec::new().into(),
            || Vec::new().into(),
            Trace::to_file(&trace).unwrap(),
            move |returned| {
                let _ = send.send(Event::SoundReturned(returned));
            },
        );
        let consoles = Arc::new(Mutex::new(Consoles::default()));
        let machine = FakeMachine {
            consoles: consoles.clone(),
        };
        let session = Session::new(preferences, 1);
        Self {
            shell: Shell::start(session, speaker, machine, saved, keeper, in_front),
            sound,
            consoles,
            returns,
            folder,
        }
    }

    fn texts(&self, event: &str) -> Vec<String> {
        texts(&self.folder.join("trace"), event)
    }

    fn take(&mut self, event: Event) {
        self.shell.take(event);
    }

    fn press(&mut self, code: u16) {
        self.take(Event::Key { code, down: true });
        self.take(Event::Key { code, down: false });
    }

    fn turn_screen(&mut self) {
        press_all(self, &[INSERT, CONTROL, ESCAPE]);
    }

    /// What the screen was asked for last: to be on, and to be in front.
    fn screen(&self) -> (bool, bool) {
        let request = *self.consoles.lock().unwrap().requests.last().unwrap();
        (request.on, request.in_front)
    }

    fn screen_answers(&mut self, worked: bool) {
        let request = self
            .consoles
            .lock()
            .unwrap()
            .requests
            .last()
            .unwrap()
            .number;
        self.take(Event::ScreenTurned { request, worked });
    }

    fn go_to_console_2(&mut self) {
        for code in [CONTROL, ALT, F2] {
            self.take(Event::Key { code, down: true });
        }
        self.take(Event::Left);
    }

    fn until(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition(self) {
            assert!(
                Instant::now() < deadline,
                "waited in vain: {what}\nheard: {:#?}",
                self.texts("finished")
            );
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
        self.sound_returns()
    }

    /// Waits until there is sound again. The shell does not know it yet.
    fn sound_returns(&mut self) -> Event {
        loop {
            match self.returns.recv_timeout(Duration::from_secs(5)).unwrap() {
                event @ Event::SoundReturned(_) => return event,
                other => self.take(other),
            }
        }
    }

    fn hears(&self, words: &str) {
        self.until(words, |rig| {
            rig.texts("finished")
                .last()
                .is_some_and(|last| last == words)
        });
        let heard = self.sound.heard();
        assert!(heard.ends_with(words), "{words} in the sound {heard}");
    }
}

/// How many pieces of words the device takes before it starts to play them.
const BUFFER: usize = 10;

impl Rig<'_> {
    /// Lets the shell hear of each time the sound is back, until there is
    /// nothing more to hear or the shell would end.
    fn settle(&mut self) {
        while let Ok(event) = self.returns.recv_timeout(Duration::from_millis(200))
            && !self.ends()
        {
            self.take(event);
        }
    }

    /// Has something long said. Asking twice in a row would open Help.
    fn ask_for_keys(&mut self) {
        self.press(CONTROL);
        self.press(F1);
    }

    fn ends(&self) -> bool {
        self.shell.speaker().health() == Health::Broken
    }

    /// Loses the help in the middle, and nothing after it. The shell does not
    /// know yet that the sound is back.
    fn lose_words(&mut self) {
        let count = self.texts("failed").len();
        self.sound.set(Device::RunsDryAfter(20));
        self.ask_for_keys();
        self.until("loss", |rig| rig.texts("failed").len() > count);
        self.sound.set(Device::Playing);
    }
}

const HERE: &str = "Launcher, list. Notes, 1 of 4.";
const ELSEWHERE: &str = "Headland is on text console 1. Press Control Alt F1 to come back.";
const WAY_BACK: &str = "Text console 2. It does not speak. Press Control Alt F1 to come back.";

const GREETING: &str = "Headland. Launcher. Notes, 1 of 4.";

#[test]
fn greets_and_answers() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.press(DOWN);
    rig.hears("Settings, 2 of 4");
}

#[test]
fn any_key_stops_speech() {
    let folder = TempFolder::new();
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
fn shift_holds_the_words_and_any_other_key_drops_them() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    for goes_on in [true, false] {
        let hold = rig.sound.hold_words(BUFFER + 5);
        rig.ask_for_keys();
        let words = rig.texts("queued").last().unwrap().clone();
        hold.wait();
        rig.press(SHIFT);
        drop(hold);
        std::thread::sleep(Duration::from_millis(100));
        let finished = |rig: &Rig| {
            rig.texts("finished")
                .iter()
                .filter(|w| **w == words)
                .count()
        };
        let before = usize::from(!goes_on);
        assert_eq!(finished(&rig), before);
        if goes_on {
            rig.press(SHIFT);
            rig.until("the rest", |rig| finished(rig) == before + 1);
            assert!(rig.texts("cancelled").is_empty());
        } else {
            rig.press(DOWN);
            rig.hears("Settings, 2 of 4");
            assert_eq!(rig.texts("cancelled"), [words]);
        }
    }
}

#[test]
fn says_where_the_person_is_once_when_sound_returns() {
    let folder = TempFolder::new();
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
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let before = rig.sound.heard_samples().len();
    press_all(&mut rig, &[CONTROL, ALT, F2]);
    // The key is answered at once, and nothing waits for the kernel.
    rig.until("sound", |rig| rig.sound.heard_samples().len() > before);
    rig.shell.tick(Instant::now());
    assert_eq!(rig.texts("queued"), [GREETING]);
    assert_eq!(rig.screen(), (true, false));
    rig.press(DOWN);
    rig.hears("Settings, 2 of 4");

    rig.shell.tick(Instant::now() + Duration::from_secs(2));
    rig.hears("Text console 2 did not open. Launcher. Settings, 2 of 4.");
    rig.press(UP);
    assert_eq!(rig.screen(), (true, true));

    for code in [CONTROL, ALT, F2] {
        rig.take(Event::Key { code, down: true });
    }
    rig.take(Event::Left);
    rig.hears(WAY_BACK);
    rig.shell.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(rig.texts("queued").last().unwrap(), WAY_BACK);
    assert_eq!(rig.consoles.lock().unwrap().shown, [2, 2]);

    // These were typed before the switch, but come late.
    for code in [CONTROL, ALT, F2] {
        rig.take(Event::Key { code, down: false });
    }
    let keys = std::fs::read_to_string(folder.join("trace")).unwrap();
    rig.press(H);
    rig.take(Event::Left);
    rig.press(H);
    assert_eq!(std::fs::read_to_string(folder.join("trace")).unwrap(), keys);
    rig.take(Event::Returned);
    rig.hears("Launcher, list. Notes, 1 of 4.");
    rig.press(DOWN);
    rig.hears("Settings, 2 of 4");
}

#[test]
fn says_again_how_to_come_back_if_that_was_cut_off() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let hold = rig.sound.hold_words(2);
    rig.go_to_console_2();
    hold.wait();
    rig.sound.set(Device::Absent);
    drop(hold);
    rig.until("failure", |rig| rig.texts("failed") == [WAY_BACK]);
    let returned = rig.lose_sound();
    rig.take(returned);
    rig.hears(WAY_BACK);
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
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, false);
    rig.hears(ELSEWHERE);
    // Once it was heard, a person who works there is left in peace.
    let returned = rig.lose_sound();
    rig.take(returned);
    assert_eq!(rig.texts("queued"), [ELSEWHERE]);
    rig.take(Event::Returned);
    rig.hears(GREETING);
    rig.take(Event::Key {
        code: INSERT,
        down: true,
    });
    rig.press(X);
    rig.until("repeat", |rig| rig.texts("finished").len() == 3);
    rig.hears(GREETING);
}

#[test]
fn greets_at_once_if_the_person_comes_back_before_they_heard_how() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, false);
    rig.take(Event::Returned);
    rig.hears(GREETING);
    let returned = rig.lose_sound();
    rig.take(returned);
    rig.hears(HERE);
}

#[test]
fn comes_back_after_a_failure_and_says_so() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.press(DOWN);
    rig.hears("Settings, 2 of 4");
    drop(rig);
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Headland restarted. Launcher. Settings, 2 of 4.");
}

#[test]
fn says_that_it_was_restarted_until_it_was_heard() {
    let folder = TempFolder::new();
    drop(Rig::start(&folder, Device::Playing, true));
    std::fs::write(folder.join("position"), "settings").unwrap();
    // The person is at another console, and comes back while there is no sound.
    let mut rig = Rig::start(&folder, Device::Absent, false);
    rig.until("loss", |rig| {
        rig.shell.speaker().health() == Health::NoDevice
    });
    rig.take(Event::Returned);
    rig.press(DOWN);
    rig.sound.set(Device::Playing);
    rig.settle();
    rig.hears("Help, 3 of 4. Headland restarted.");
    rig.press(DOWN);
    rig.hears("Shut down, 4 of 4");
}

/// What systemd does when the shell ends, with a `systemctl` that works or not.
fn after_shell(folder: &TempFolder, status: &str, systemctl: &str) -> bool {
    let fake = folder.join("systemctl");
    let called = folder.join("called");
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
    let path = format!("{}:{}", folder.display(), std::env::var("PATH").unwrap());
    Command::new("sh")
        .arg(script)
        .env("PATH", path)
        .env("RUNTIME_DIRECTORY", &**folder)
        .env("SERVICE_RESULT", "success")
        .env("EXIT_STATUS", status)
        .env_remove("HEADLAND_SHUT_DOWN")
        .status()
        .unwrap();
    std::fs::read_to_string(called).is_ok_and(|call| call.contains("start poweroff.target"))
}

/// Presses them together and lets them go.
fn press_all(rig: &mut Rig, codes: &[u16]) {
    for down in [true, false] {
        for code in codes {
            rig.take(Event::Key { code: *code, down });
        }
    }
}

#[test]
fn turning_the_screen_off_answers_at_once_and_says_so_when_it_is_true() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let before = rig.sound.heard_samples().len();
    rig.turn_screen();
    assert_eq!(rig.screen(), (false, true));
    rig.until("sound", |rig| rig.sound.heard_samples().len() > before);
    assert_eq!(rig.texts("queued"), [GREETING]);

    // The answer does not cut off what the person does meanwhile.
    rig.press(DOWN);
    rig.screen_answers(true);
    rig.hears("Settings, 2 of 4");
    rig.after(0);
    rig.hears("Screen off");
    assert_eq!(
        rig.texts("finished"),
        [GREETING, "Settings, 2 of 4", "Screen off"]
    );
}

#[test]
fn a_failure_keeps_the_screen_as_the_person_wants_it() {
    let folder = TempFolder::new();
    let screen = |usual| Saved::new(Some(&folder)).screen(usual);
    assert!(!screen(false));
    // The usual state does not count again until the shell has ended as planned.
    assert!(!screen(true));
    let mut rig = Rig::start(&folder, Device::Playing, true);
    assert!(screen(false));
    // From the key press on, and not only once it is off.
    rig.turn_screen();
    assert!(!screen(true));
    rig.after(4);
    assert!(!screen(true));
    rig.turn_screen();
    assert_eq!(rig.screen(), (true, true));
    assert!(screen(false));
    // It did not go on, so it goes off again.
    rig.after(4);
    assert_eq!(rig.screen(), (false, true));
    assert!(!screen(true));
    // A note that was cut short.
    std::fs::write(folder.join("screen"), "").unwrap();
    assert!(!screen(true));
    // One that could not be written takes the old one with it.
    std::fs::write(folder.join("screen"), "on").unwrap();
    std::fs::remove_file(folder.join("screen")).unwrap();
    assert!(!screen(true));
    std::fs::write(folder.join("screen"), "on").unwrap();
    let rights = |mode| PermissionsExt::from_mode(mode);
    std::fs::set_permissions(folder.join("screen"), rights(0o400)).unwrap();
    Saved::new(Some(&folder)).keep_screen(false);
    assert!(!screen(true));
    assert!(!after_shell(&folder, "0", "true"));
    assert!(!screen(false));
}

#[test]
fn captions_go_with_the_words_while_they_are_on() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    press_all(&mut rig, &[INSERT, ALT, V]);
    rig.press(DOWN);
    press_all(&mut rig, &[INSERT, ALT, V]);
    rig.press(DOWN);
    let on = |words: &str| Some(words.to_string());
    assert_eq!(
        rig.consoles.lock().unwrap().captions,
        [None, on("Captions on"), on("Settings, 2 of 4"), None, None]
    );
}

#[test]
fn the_screen_knows_which_console_is_in_front() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    for _ in 0..2 {
        rig.go_to_console_2();
        assert_eq!(rig.screen(), (true, false));
        rig.take(Event::Returned);
        assert_eq!(rig.screen(), (true, true));
    }
    // Also after a stay that the shell did not notice.
    let count = rig.consoles.lock().unwrap().requests.len();
    rig.take(Event::Returned);
    assert_eq!(rig.consoles.lock().unwrap().requests.len(), count + 1);
}

#[test]
fn an_old_answer_about_the_screen_is_not_said() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.turn_screen();
    let request = rig.consoles.lock().unwrap().requests.last().unwrap().number;
    let late = |worked| Event::ScreenTurned { request, worked };
    rig.turn_screen();
    rig.take(late(false));
    rig.screen_answers(true);
    rig.hears("Screen on");
    assert_eq!(rig.texts("queued"), [GREETING, "Screen on"]);
    // Without an answer it did not work, and a key does the opposite.
    rig.turn_screen();
    rig.after(4);
    rig.hears(SCREEN_ON);
    rig.turn_screen();
    assert_eq!(rig.screen(), (true, true));
    // Nobody can trust the screen at another console.
    rig.turn_screen();
    let request = rig.consoles.lock().unwrap().requests.last().unwrap().number;
    rig.go_to_console_2();
    rig.take(Event::ScreenTurned {
        request,
        worked: true,
    });
    rig.hears(WAY_BACK);
    rig.take(Event::Returned);
    rig.hears(HERE);
    rig.screen_answers(true);
    rig.hears("Screen off");
}

#[test]
fn where_am_i_does_not_call_the_screen_off_once_that_is_not_certain() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.turn_screen();
    rig.screen_answers(true);
    rig.hears("Screen off");
    rig.screen_answers(false);
    press_all(&mut rig, &[INSERT, TAB]);
    rig.hears(HERE);
    // Dark again in time: true again, and nothing new.
    rig.screen_answers(true);
    rig.after(4);
    press_all(&mut rig, &[INSERT, TAB]);
    rig.hears(&format!("{HERE} Screen off."));
    rig.screen_answers(false);
    rig.after(4);
    rig.hears(SCREEN_ON);
}

#[test]
fn the_way_back_is_said_however_late_the_console_comes() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let hold = rig.sound.hold_words(5);
    for code in [CONTROL, ALT, F2] {
        rig.take(Event::Key { code, down: true });
    }
    rig.after(2);
    hold.wait();
    // That it did not open is no longer true.
    rig.take(Event::Left);
    drop(hold);
    rig.hears(ELSEWHERE);
    assert_eq!(rig.texts("finished"), [GREETING, ELSEWHERE]);
    // Once is enough.
    rig.take(Event::Left);
    rig.take(Event::Returned);
    rig.hears(HERE);
    assert_eq!(rig.texts("queued").len(), 4);
}

#[test]
fn no_key_stays_down_after_a_stay_at_another_console() {
    for (late, left) in [(false, false), (true, false), (false, true), (true, true)] {
        let folder = TempFolder::new();
        let mut rig = Rig::start(&folder, Device::Playing, true);
        for code in [CONTROL, ALT, F2] {
            rig.take(Event::Key { code, down: true });
        }
        if late {
            rig.after(2);
        }
        if left {
            rig.take(Event::Left);
        }
        rig.take(Event::Returned);
        rig.press(DOWN);
        rig.hears("Settings, 2 of 4");
    }
}

#[test]
fn a_very_short_stay_at_another_console_is_a_return() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    press_all(&mut rig, &[CONTROL, ALT, F2]);
    rig.take(Event::Returned);
    rig.hears(HERE);
    rig.shell.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(rig.texts("queued"), [GREETING, HERE]);
    assert_eq!(rig.screen(), (true, true));
}

#[test]
fn a_failed_shut_down_is_announced() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.ask_to_shut_down();
    // This is done again and again. The note has to stay.
    rig.shell.keep_position();
    rig.shuts_down();
    assert_eq!(rig.texts("finished").last().unwrap(), "Shutting down");
    drop(rig);
    assert!(after_shell(&folder, "10", "exit 1"));

    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Shutting down failed. Shut down the computer? No, 1 of 2.");
    rig.press(ESCAPE);
    rig.hears("Launcher. Shut down, 4 of 4.");
}

/// A shell whose computer should be off.
fn after_failed_shut_down(folder: &TempFolder) -> Rig<'_> {
    std::fs::write(folder.join("position"), "shutting down\nsettings").unwrap();
    Rig::start(folder, Device::Hung, true)
}

const FAILED: &str = "Shutting down failed. Launcher, list. Settings, 2 of 4.";

#[test]
fn a_failed_shut_down_is_told_until_it_was_heard() {
    let folder = TempFolder::new();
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
fn a_failed_shut_down_is_told_at_another_console_too() {
    let folder = TempFolder::new();
    let position = folder.join("position");
    std::fs::write(&position, "shutting down\nsettings").unwrap();
    let mut rig = Rig::start(&folder, Device::Playing, false);
    rig.hears(&format!("Shutting down failed. {ELSEWHERE}"));
    rig.take(Event::Returned);
    rig.hears("Launcher. Settings, 2 of 4.");
    drop(rig);

    // If the person comes back before that was heard, the greeting has it.
    std::fs::write(&position, "shutting down\nsettings").unwrap();
    let mut rig = Rig::start(&folder, Device::Hung, false);
    rig.take(Event::Returned);
    rig.sound.set(Device::Playing);
    rig.hears("Shutting down failed. Launcher. Settings, 2 of 4.");
}

#[test]
fn a_key_does_not_hide_that_shutting_down_failed() {
    let folder = TempFolder::new();
    let mut rig = after_failed_shut_down(&folder);
    rig.press(DOWN);
    rig.sound.set(Device::Playing);
    rig.hears("Help, 3 of 4. Shutting down failed.");
    rig.press(DOWN);
    rig.hears("Shut down, 4 of 4");
}

#[test]
fn repeat_says_that_shutting_down_failed() {
    let folder = TempFolder::new();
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
        rig.press(X);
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
    let folder = TempFolder::new();
    drop(after_failed_shut_down(&folder));
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Shutting down failed. Launcher. Notes, 1 of 4.");
}

#[test]
fn systemd_starts_the_shell_again_after_a_failed_shut_down() {
    let unit = include_str!("../../../system/usr/lib/systemd/system/headland-shell.service");
    assert!(unit.contains("\nRestart=always\n"));
    assert!(!unit.contains("RestartPreventExitStatus"));
    // However often that is.
    assert!(unit.contains("\nStartLimitIntervalSec=0\n"));
}

// What happens when words are lost. The rule is at the top of speaker.rs. A
// letter is one piece, so most words are shorter than 50 pieces and the help is
// longer. The device that hangs and the voice that fails are in speaker.rs.

#[test]
fn ends_if_no_words_come_through_and_says_that_it_was_started_again() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::RunsDryAfter(20), true);
    rig.settle();
    assert!(rig.ends());
    assert_eq!(rig.texts("failed"), [GREETING, HERE, HERE, HERE, HERE]);
    drop(rig);
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Headland restarted. Launcher. Notes, 1 of 4.");
}

#[test]
fn a_loss_right_after_the_start_is_like_any_other() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::RunsDryAfter(20), true);
    rig.until("loss", |rig| rig.texts("failed") == [GREETING]);
    rig.sound.set(Device::Playing);
    rig.settle();
    rig.hears(HERE);
    assert!(!rig.ends());
}

#[test]
fn goes_on_if_only_long_words_are_lost() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::RunsDryAfter(50), true);
    rig.hears(GREETING);
    for round in 1..=7 {
        rig.ask_for_keys();
        rig.until("loss", |rig| rig.texts("failed").len() == round);
        rig.settle();
        rig.hears(HERE);
    }
    assert!(!rig.ends());
}

#[test]
fn says_once_where_the_person_is_after_a_loss() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.lose_words();
    rig.settle();
    rig.hears(HERE);
    rig.settle();
    assert_eq!(rig.texts("queued").len(), 3);
    assert_eq!(rig.shell.speaker().health(), Health::Working);
}

#[test]
fn all_is_well_as_soon_as_a_broken_device_plays_again() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.sound.set(Device::Broken);
    rig.until("no answer", |rig| {
        rig.shell.speaker().health() == Health::NoAnswer
    });
    // Nobody hears these. They were never tried, so they do not count.
    for _ in 0..8 {
        rig.press(DOWN);
    }
    rig.sound.set(Device::Playing);
    let returned = rig.sound_returns();
    rig.until("answer", |rig| {
        rig.shell.speaker().health() == Health::Working
    });
    rig.take(returned);
    rig.hears("Launcher, list. Shut down, 4 of 4.");
    assert!(!rig.ends());
}

#[test]
fn goes_on_if_the_person_stops_the_words_after_each_loss() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    for round in 1..=7 {
        rig.lose_words();
        let hold = rig.sound.hold_words(BUFFER + 2);
        let returned = rig.sound_returns();
        rig.take(returned);
        hold.wait();
        rig.press(CONTROL);
        drop(hold);
        rig.until("stop", |rig| rig.texts("cancelled").len() == round);
        // The person wants silence, and gets it.
        rig.settle();
        assert_eq!(rig.texts("queued").len(), 1 + 2 * round);
        assert!(!rig.ends());
    }
}

#[test]
fn a_loss_does_not_hinder_a_person_who_goes_through_a_list() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.lose_words();
    rig.settle();
    for _ in 0..41 {
        rig.press(DOWN);
        assert_eq!(rig.shell.speaker().health(), Health::Working);
    }
    rig.press(HOME);
    rig.hears("Notes, 1 of 4");
    assert_eq!(rig.texts("failed").len(), 1);
}

#[test]
fn says_long_words_to_the_end_after_a_loss() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.lose_words();
    rig.settle();
    rig.ask_for_keys();
    let help = rig.texts("failed").remove(0);
    rig.hears(&help);
    assert!(!rig.ends());
}

#[test]
fn waits_for_a_device_however_often_it_goes_away() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let mut hold = rig.sound.hold_words(BUFFER + 2);
    rig.ask_for_keys();
    for round in 1..=7 {
        hold.wait();
        rig.sound.set(Device::Absent);
        drop(hold);
        rig.until("loss", |rig| rig.texts("failed").len() == round);
        let returned = rig.lose_sound();
        // What it says now is what gets lost in the next round.
        hold = rig.sound.hold_words(BUFFER + 2);
        rig.take(returned);
    }
    drop(hold);
    assert!(!rig.ends());
    rig.press(DOWN);
    rig.hears("Settings, 2 of 4");
}

#[test]
fn ends_as_well_if_the_way_back_from_a_console_does_not_come_through() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.sound.set(Device::RunsDryAfter(20));
    rig.go_to_console_2();
    rig.settle();
    assert!(rig.ends());
    assert_eq!(rig.texts("failed"), [WAY_BACK; 5]);
    drop(rig);

    // The other console is still in front at the next start, and the one after.
    let mut rig = Rig::start(&folder, Device::RunsDryAfter(20), false);
    rig.settle();
    assert!(rig.ends());
    let restarted = format!("Headland restarted. {ELSEWHERE}");
    assert_eq!(rig.texts("failed")[5..], [restarted.as_str(); 5]);
    drop(rig);

    let mut rig = Rig::start(&folder, Device::RunsDryAfter(20), false);
    rig.until("loss", |rig| rig.texts("failed").len() == 11);
    rig.sound.set(Device::Playing);
    rig.settle();
    rig.hears(&restarted);
    assert!(!rig.ends());
    rig.take(Event::Returned);
    rig.hears("Launcher. Notes, 1 of 4.");
}

// Settings that could take speech away.

const LEFT: u16 = 105;
const RIGHT: u16 = 106;

impl Rig<'_> {
    /// Opens the row of Settings that is so many below the first.
    fn change_setting(&mut self, row: usize) {
        self.press(DOWN);
        self.press(ENTER);
        while let Ok(event) = self.returns.try_recv() {
            self.take(event);
        }
        (0..row).for_each(|_| self.press(DOWN));
        self.press(ENTER);
    }

    /// The shell after so many seconds without a key.
    fn after(&mut self, seconds: u64) {
        self.shell
            .tick(Instant::now() + Duration::from_secs(seconds));
    }

    /// Lets the shell hear that there is sound on another device.
    fn change_device(&mut self, name: &str) {
        let event = self.sound_returns();
        self.take(event);
        assert_eq!(self.sound.name(), name);
    }

    fn saved_settings(&self, contains: &str) {
        self.until(contains, |rig| {
            std::fs::read_to_string(rig.folder.join("settings"))
                .is_ok_and(|text| text.contains(contains))
        });
    }
}

#[test]
fn a_change_nobody_confirms_goes_away_by_itself() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.change_setting(1);
    rig.press(LEFT);
    rig.hears("45 percent");
    rig.after(9);
    rig.press(LEFT);
    rig.after(9);
    rig.hears("40 percent");
    rig.after(11);
    rig.hears("No key was pressed. Back to 50 percent.");
    // Only once, and the list is as before.
    rig.after(30);
    rig.press(DOWN);
    rig.hears("Pitch, 50 percent, 3 of 7");
    // A setting that leaves speech as it is stays open.
    rig.press(DOWN);
    rig.press(ENTER);
    rig.press(RIGHT);
    rig.after(60);
    rig.hears("Most");
}

#[test]
fn a_change_goes_away_by_itself_in_help_too() {
    const BACK: &str = "No key was pressed. Back to 50 percent.";
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.change_setting(1);
    rig.press(LEFT);
    // Keyboard help.
    press_all(&mut rig, &[INSERT, ONE]);
    rig.after(11);
    rig.hears(BACK);
    press_all(&mut rig, &[INSERT, ONE]);

    rig.press(ENTER);
    rig.press(LEFT);
    rig.hears("45 percent");
    rig.press(F1);
    rig.press(F1);
    rig.hears("Help. Find a command, 1 of 5.");
    rig.after(11);
    rig.hears(BACK);
}

#[test]
fn what_is_kept_is_there_after_a_restart() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.change_setting(1);
    rig.press(RIGHT);
    rig.press(ENTER);
    rig.saved_settings("volume=55\n");
    // This one is only tried.
    rig.press(ENTER);
    rig.press(RIGHT);
    rig.hears("60 percent");
    drop(rig);
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears("Headland restarted. Settings. Speech volume, 55 percent, 2 of 7.");
}

#[test]
fn words_wait_for_a_new_sound_device() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.change_setting(5);
    rig.press(RIGHT);
    rig.change_device(OTHER);
    rig.hears("Screen. If you hear these words clearly, press Enter.");
    // Nobody hears it there.
    rig.after(11);
    rig.change_device(USUAL);
    rig.hears("No key was pressed. Back to Speakers or headphones.");
    assert!(rig.texts("failed").is_empty());

    rig.press(ENTER);
    rig.press(RIGHT);
    rig.change_device(OTHER);
    rig.hears("Screen. If you hear these words clearly, press Enter.");
    rig.press(ENTER);
    rig.hears("Kept. Screen.");
    rig.saved_settings(&format!("sound_device={OTHER}\nheard_device={OTHER}\n"));
    rig.after(0);
    drop(rig);
    let rig = Rig::start(&folder, Device::Playing, true);
    // The first words do not wait until the device has been looked up.
    rig.hears("Headland restarted. Settings. Sound device, 6 of 7.");
    assert_eq!(rig.sound.name(), OTHER);
}

#[test]
fn a_sound_device_that_does_not_play_is_left_again() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.change_setting(5);
    rig.press(LEFT);
    rig.change_device(USUAL);
    rig.hears("That sound device does not play. Back to Speakers or headphones.");
    rig.press(DOWN);
    rig.hears("Screen at startup, on, 7 of 7");
}

#[test]
fn says_so_if_the_chosen_sound_device_is_gone() {
    const WORDS: &str = "Your sound device does not play. This is another one.";
    let folder = TempFolder::new();
    std::fs::write(folder.join("settings"), format!("sound_device={OTHER}")).unwrap();
    // The last start ended before the device played, so it is not tried again.
    std::fs::write(folder.join("device"), OTHER).unwrap();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    let question = "If you hear these words clearly, press Enter.";
    rig.hears(&format!("{WORDS} {GREETING} {question}"));
    assert_eq!(rig.sound.name(), USUAL);
    assert!(!folder.join("device").exists());
    drop(rig);

    // A device that was unplugged is waited for, but not for long.
    let missing = FakeSound::MISSING;
    std::fs::write(folder.join("settings"), format!("sound_device={missing}")).unwrap();
    rig = Rig::start(&folder, Device::Playing, true);
    rig.change_device(USUAL);
    rig.hears(&format!(
        "Headland restarted. {WORDS} Launcher, list. Notes, 1 of 4."
    ));
}

#[test]
fn the_question_about_a_device_is_said_on_that_device() {
    let folder = TempFolder::new();
    let missing = FakeSound::MISSING;
    std::fs::write(folder.join("settings"), format!("sound_device={missing}")).unwrap();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.change_device(USUAL);
    rig.press(ENTER);
    rig.hears(
        "Notes. This is not built yet. Press Escape to go back. \
         Your sound device does not play. This is another one.",
    );
    assert!(
        rig.returns
            .recv_timeout(Duration::from_millis(100))
            .is_err()
    );
    drop(rig);

    // Here it is the right one, but the question was lost.
    let folder = TempFolder::new();
    std::fs::write(folder.join("settings"), "").unwrap();
    let mut rig = Rig::start(&folder, Device::RunsDryAfter(20), true);
    rig.until("loss", |rig| rig.texts("failed").len() == 1);
    rig.sound.set(Device::Playing);
    rig.settle();
    rig.hears(&format!(
        "{HERE} If you hear these words clearly, press Enter."
    ));
    rig.press(ENTER);
    rig.saved_settings(&format!("heard_device={USUAL}\n"));
}

#[test]
fn nothing_waits_while_the_shell_looks_for_sound_devices() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.press(DOWN);
    rig.press(ENTER);
    rig.hears("Settings. Speech rate, 175 words a minute, 1 of 7.");
    (0..5).for_each(|_| rig.press(DOWN));
    rig.hears("Sound device, 6 of 7");
    let found = rig.returns.try_recv().unwrap();
    // It looks only once at a time.
    assert!(rig.returns.try_recv().is_err());

    // The sound for work says that the key was heard.
    let count = rig.texts("queued").len();
    let before = rig.sound.heard_samples().len();
    rig.press(ENTER);
    rig.until("sound", |rig| rig.sound.heard_samples().len() > before);
    assert_eq!(rig.texts("queued").len(), count);
    rig.take(found);
    rig.hears("Sound device, Speakers or headphones. Enter to keep. Escape to cancel.");
    rig.press(ESCAPE);
    rig.hears("Back to Speakers or headphones");
}

#[test]
fn a_key_ends_the_wait_for_the_sound_devices() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.press(DOWN);
    rig.press(ENTER);
    (0..5).for_each(|_| rig.press(DOWN));
    rig.press(ENTER);
    rig.press(ESCAPE);
    let found = rig.returns.try_recv().unwrap();
    rig.take(found);
    rig.hears("Launcher. Settings, 2 of 4.");
    rig.press(ENTER);
    rig.press(DOWN);
    rig.hears("Speech volume, 50 percent, 2 of 7");
}

#[test]
fn a_stop_drops_words_that_wait_for_a_device() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.change_setting(5);
    rig.hears("Sound device, Speakers or headphones. Enter to keep. Escape to cancel.");
    rig.press(RIGHT);
    rig.take(settings_saved(false));
    rig.press(CONTROL);
    rig.change_device(OTHER);
    rig.hears(NOT_SAVED);
    let count = rig.texts("queued").len();
    rig.press(RIGHT);
    rig.press(CONTROL);
    rig.press(LEFT);
    rig.press(CONTROL);
    rig.change_device(OTHER);
    rig.settle();
    assert_eq!(rig.texts("queued").len(), count);
    // Nobody has to guess how this ends.
    rig.after(11);
    rig.change_device(USUAL);
    rig.hears("No key was pressed. Back to Speakers or headphones.");
}

#[test]
fn what_happens_meanwhile_does_not_replace_the_words_for_a_new_device() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.turn_screen();
    rig.change_setting(5);
    rig.press(RIGHT);
    rig.screen_answers(true);
    rig.change_device(OTHER);
    rig.hears("Screen. If you hear these words clearly, press Enter.");
    rig.after(0);
    rig.hears("Screen off");
}

#[test]
fn off_is_not_said_once_it_is_no_longer_sure() {
    // Before the words in front of it are over, something happens.
    let changes: [fn(&mut Rig); 3] = [
        |rig| rig.screen_answers(false),
        |rig| rig.take(Event::Left),
        |rig| press_all(rig, &[INSERT, CONTROL, ESCAPE]),
    ];
    for (change, is_ending) in [(0, false), (1, false), (2, false), (0, true), (1, true)] {
        let folder = TempFolder::new();
        let mut rig = Rig::start(&folder, Device::Playing, true);
        rig.hears(GREETING);
        rig.turn_screen();
        let hold = rig.sound.hold_words(2);
        if is_ending {
            rig.ask_to_shut_down();
        } else {
            rig.press(DOWN);
        }
        rig.screen_answers(true);
        rig.after(0);
        changes[change](&mut rig);
        drop(hold);
        rig.is_over_in(SHORT * 3, 0);
        assert_eq!(rig.shell.is_over(), is_ending);
        assert!(!rig.sound.heard().contains("Screen off"), "{change}");
    }
}

#[test]
fn nobody_is_left_silent_while_any_device_plays() {
    let folder = TempFolder::new();
    let missing = FakeSound::MISSING;
    std::fs::write(folder.join("settings"), format!("sound_device={missing}")).unwrap();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.change_device(USUAL);
    let other = "Your sound device does not play. This is another one.";
    rig.hears(&format!("{other} {HERE}"));
    // What does not play is never the one to go back to.
    rig.change_setting(5);
    let returned = rig.lose_sound();
    rig.take(returned);
    rig.hears("Settings, list, opened from Launcher. Sound device, Jabra Link 380, 6 of 7.");
    rig.press(LEFT);
    rig.change_device(OTHER);
    rig.after(11);
    rig.change_device(USUAL);
    rig.hears("No key was pressed. Back to Speakers or headphones.");

    rig.press(ENTER);
    rig.press(LEFT);
    rig.change_device(OTHER);
    rig.hears("Screen. If you hear these words clearly, press Enter.");
    rig.after(11);
    rig.change_device(USUAL);
    // That another one plays was told already.
    rig.hears("No key was pressed. Back to Speakers or headphones.");

    rig.press(ENTER);
    rig.press(LEFT);
    rig.change_device(OTHER);
    rig.press(ENTER);
    rig.hears("Kept. Screen.");
    rig.sound.unplug(OTHER);
    rig.change_device(USUAL);
    let here = "Settings, list, opened from Launcher. Sound device, Screen, 6 of 7.";
    rig.hears(&format!("{other} {here}"));
    // Nor is this one the end of it.
    rig.sound.plug_in(OTHER);
    rig.sound.unplug(USUAL);
    rig.change_device(OTHER);
    rig.hears(here);
}

#[test]
fn a_trial_that_fails_leaves_the_chosen_sound_device_in_reach() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.change_setting(5);
    rig.press(RIGHT);
    rig.change_device(OTHER);
    rig.hears("Screen. If you hear these words clearly, press Enter.");
    rig.press(ENTER);
    rig.sound.unplug(OTHER);
    rig.change_device(USUAL);
    rig.hears(
        "Your sound device does not play. This is another one. \
         Settings, list, opened from Launcher. Sound device, Screen, 6 of 7.",
    );
    rig.press(ENTER);
    rig.press(RIGHT);
    rig.change_device(USUAL);
    rig.hears("That sound device does not play. Back to Speakers or headphones.");
    rig.sound.plug_in(OTHER);
    rig.sound.unplug(USUAL);
    rig.change_device(OTHER);
    rig.hears("Settings, list, opened from Launcher. Sound device, Screen, 6 of 7.");
}

#[test]
fn a_restart_finds_the_sound_device_that_was_confirmed_last() {
    let folder = TempFolder::new();
    let missing = FakeSound::MISSING;
    let settings = format!("sound_device={missing}\nheard_device={OTHER}");
    std::fs::write(folder.join("settings"), settings).unwrap();
    let sound = FakeSound::new(Device::Playing);
    sound.unplug(USUAL);
    let mut rig = Rig::start_on(&folder, sound, true);
    rig.change_device(OTHER);
    let other = "Your sound device does not play. This is another one.";
    rig.hears(&format!("{other} {HERE}"));
    // Nor does the way back to the first settings take it away.
    press_all(&mut rig, &[INSERT, CONTROL, R]);
    rig.change_device(OTHER);
    rig.hears(&format!("Speech reset to what it was at first. {other}"));
}

#[test]
fn a_device_that_hung_is_not_the_one_that_was_confirmed_last() {
    let folder = TempFolder::new();
    let missing = FakeSound::MISSING;
    let settings = format!("sound_device={missing}\nheard_device={OTHER}");
    std::fs::write(folder.join("settings"), settings).unwrap();
    std::fs::write(folder.join("device"), OTHER).unwrap();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    assert_eq!(rig.shell.preferences().devices(), [missing, USUAL]);
    rig.change_device(USUAL);
    press_all(&mut rig, &[INSERT, CONTROL, R]);
    let devices = rig.shell.preferences().devices();
    assert!(!devices.contains(&OTHER.into()), "{devices:?}");
}

#[test]
fn only_a_sound_device_that_was_heard_can_be_confirmed() {
    let missing = FakeSound::MISSING;
    let settings = format!("sound_device={missing}");
    let is_confirmed = |folder: &TempFolder| {
        let text = std::fs::read_to_string(folder.join("settings")).unwrap();
        text.contains(&format!("heard_device={missing}"))
    };
    // On coming back from another console.
    let folder = TempFolder::new();
    std::fs::write(folder.join("settings"), &settings).unwrap();
    let mut rig = Rig::start(&folder, Device::Playing, false);
    rig.change_device(USUAL);
    rig.take(Event::Returned);
    rig.hears(&format!(
        "Your sound device does not play. This is another one. {GREETING}"
    ));
    rig.press(ENTER);
    rig.hears("Notes. This is not built yet. Press Escape to go back.");
    // By keeping it as it is.
    rig.press(ESCAPE);
    rig.change_setting(5);
    rig.hears("Sound device, Jabra Link 380. Enter to keep. Escape to cancel.");
    rig.press(ENTER);
    rig.hears("Kept. Jabra Link 380.");
    // Before it had the time to speak.
    rig.press(ENTER);
    rig.press(RIGHT);
    rig.press(LEFT);
    rig.press(ENTER);
    rig.change_device(USUAL);
    rig.hears("Kept. Jabra Link 380. Your sound device does not play. This is another one.");
    rig.press(DOWN);
    rig.press(ENTER);
    rig.press(RIGHT);
    rig.press(ENTER);
    rig.saved_settings("screen_at_startup=off");
    assert!(!is_confirmed(&folder));
}

#[test]
fn says_if_the_settings_were_not_saved() {
    let folder = TempFolder::new();
    std::fs::create_dir(folder.join("settings")).unwrap();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.press(DOWN);
    rig.take(Event::Key {
        code: INSERT,
        down: true,
    });
    rig.take(Event::Key {
        code: CONTROL,
        down: true,
    });
    rig.press(103);
    rig.settle();
    rig.hears("Your settings could not be saved.");
}

#[test]
fn says_before_it_shuts_down_if_the_settings_were_not_saved() {
    for works in [true, false] {
        let folder = TempFolder::new();
        if !works {
            std::fs::create_dir(folder.join("settings")).unwrap();
        }
        let mut rig = Rig::start(&folder, Device::Playing, true);
        press_all(&mut rig, &[INSERT, CONTROL, UP]);
        rig.ask_to_shut_down();
        rig.shuts_down();
        let heard = rig.sound.heard();
        let words = if works { "Shutting down" } else { NOT_SAVED };
        assert!(heard.ends_with(words), "{heard}");
        assert!(heard.contains("Shutting down"));
    }
}

// Shutting down.

impl Rig<'_> {
    fn ask_to_shut_down(&mut self) {
        for code in [ESCAPE, ESCAPE, ESCAPE, END, ENTER, DOWN, ENTER] {
            self.press(code);
        }
        assert!(self.shell.is_ending());
    }

    /// Lets the shell hear of everything that happens, so many seconds later,
    /// until the computer would be shut down or that time is over.
    fn is_over_in(&mut self, time: Duration, later: u64) -> bool {
        let end = Instant::now() + time;
        while !self.shell.is_over() && Instant::now() < end {
            if let Ok(event) = self.returns.recv_timeout(Duration::from_millis(1)) {
                self.take(event);
            }
            self.after(later);
        }
        self.shell.is_over()
    }

    fn shuts_down(&mut self) {
        // Less than it takes to give up.
        assert!(self.is_over_in(Duration::from_secs(4), 0));
    }
}

const SHORT: Duration = Duration::from_millis(30);

/// A shell that shuts down and has to say that the settings were not saved.
fn with_last_words(folder: &TempFolder) -> Rig<'_> {
    std::fs::create_dir(folder.join("settings.new")).unwrap();
    let mut rig = Rig::start(folder, Device::Playing, true);
    rig.hears(GREETING);
    press_all(&mut rig, &[INSERT, CONTROL, UP]);
    rig
}

#[test]
fn the_last_words_are_said_again_if_they_were_lost() {
    let folder = TempFolder::new();
    let mut rig = with_last_words(&folder);
    let hold = rig.sound.hold_words("Shutting down. Your".len() + BUFFER);
    rig.ask_to_shut_down();
    assert!(!rig.is_over_in(SHORT, 0));
    hold.wait();
    rig.sound.set(Device::Absent);
    drop(hold);
    assert!(!rig.is_over_in(SHORT, 4));
    rig.sound.set(Device::Playing);
    rig.shuts_down();
    rig.hears(&format!("Shutting down. {NOT_SAVED}"));
}

#[test]
fn the_last_words_wait_for_another_sound_device() {
    let folder = TempFolder::new();
    let mut rig = with_last_words(&folder);
    rig.change_setting(5);
    rig.hears(&format!(
        "Sound device, Speakers or headphones. Enter to keep. Escape to cancel. {NOT_SAVED}"
    ));
    rig.press(RIGHT);
    rig.change_device(OTHER);
    // Back to the first one, and it does not play yet.
    rig.ask_to_shut_down();
    assert!(rig.shell.speaker().is_changing());
    rig.shuts_down();
    rig.hears(&format!("Shutting down. {NOT_SAVED}"));
    assert_eq!(rig.sound.name(), USUAL);
}

#[test]
fn the_last_words_go_on_if_sound_returns_just_in_time() {
    let folder = TempFolder::new();
    let mut rig = with_last_words(&folder);
    rig.without_sound();
    rig.ask_to_shut_down();
    assert!(!rig.is_over_in(SHORT, 0));
    // The device has the first letters, and not the second word.
    let hold = rig.sound.hold_words(BUFFER + 3);
    rig.with_sound();
    hold.wait();
    assert!(!rig.is_over_in(SHORT, 4));
    assert!(!rig.is_over_in(SHORT, 8));
    drop(hold);
    rig.shuts_down();
    assert!(rig.sound.heard().ends_with(NOT_SAVED));
}

#[test]
fn failed_speech_does_not_cut_off_the_saving() {
    let folder = TempFolder::new();
    // The writer waits until somebody reads.
    let pipe = folder.join("settings.new");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    press_all(&mut rig, &[INSERT, CONTROL, UP]);
    rig.sound.set(Device::RunsDryAfter(3));
    rig.ask_to_shut_down();
    while !rig.ends() {
        assert!(!rig.is_over_in(SHORT, 0));
    }
    assert!(!rig.is_over_in(SHORT, 4));
    std::fs::read(&pipe).unwrap();
    rig.shuts_down();
}

#[test]
fn without_sound_it_shuts_down_after_a_while() {
    let folder = TempFolder::new();
    let mut rig = with_last_words(&folder);
    rig.without_sound();
    rig.ask_to_shut_down();
    assert!(!rig.is_over_in(SHORT, 0));
    assert!(!rig.is_over_in(SHORT, 4));
    assert!(rig.is_over_in(SHORT, 6));
}

#[test]
fn with_nothing_to_tell_it_does_not_wait_for_sound() {
    for is_changing in [true, false] {
        let folder = TempFolder::new();
        let mut rig = Rig::start(&folder, Device::Playing, true);
        rig.hears(GREETING);
        if is_changing {
            rig.change_setting(5);
            rig.press(RIGHT);
            rig.change_device(OTHER);
        }
        rig.without_sound();
        rig.ask_to_shut_down();
        assert!(rig.is_over_in(SHORT * 10, 0));
    }
}

#[test]
fn it_shuts_down_although_the_sound_is_lost_again_and_again() {
    let folder = TempFolder::new();
    let mut rig = with_last_words(&folder);
    rig.ask_to_shut_down();
    let most = LAST_WORDS.as_secs();
    for seconds in (0..=most).step_by(4) {
        rig.without_sound();
        let _hold = rig
            .sound
            .hold_words("Shutting down. Your settings".len() + BUFFER);
        rig.with_sound();
        let is_over = rig.is_over_in(SHORT, seconds);
        assert_eq!(is_over, seconds == most, "after {seconds} seconds");
    }
}

#[test]
fn it_shuts_down_although_speech_has_failed() {
    let folder = TempFolder::new();
    let mut rig = with_last_words(&folder);
    rig.sound.set(Device::RunsDryAfter(3));
    rig.ask_to_shut_down();
    rig.shuts_down();
    assert!(rig.ends());
}

#[test]
fn nothing_else_cuts_the_last_words_short() {
    let folder = TempFolder::new();
    let mut rig = with_last_words(&folder);
    rig.ask_to_shut_down();
    rig.press(DOWN);
    rig.take(Event::Left);
    assert_eq!(rig.screen(), (true, false));
    rig.shuts_down();
    assert!(
        rig.texts("cancelled")
            .iter()
            .all(|words| words != "Shutting down")
    );
    assert!(
        rig.sound
            .heard()
            .ends_with(&format!("Shutting down{NOT_SAVED}"))
    );
}

// What the person must get.

const NOT_SAVED: &str = "Your settings could not be saved.";
const SCREEN_ON: &str = "The screen could not be turned off.";

const fn settings_saved(worked: bool) -> Event {
    Event::SettingsSaved { worked }
}

impl Rig<'_> {
    fn repeat(&mut self) {
        press_all(self, &[INSERT, X]);
    }

    fn without_sound(&mut self) {
        self.sound.set(Device::Absent);
        self.until("loss", |rig| {
            rig.shell.speaker().health() == Health::NoDevice
        });
    }

    /// Lets the shell know of it too.
    fn with_sound(&mut self) {
        self.sound.set(Device::Playing);
        let returned = self.sound_returns();
        self.take(returned);
    }
}

#[test]
fn a_message_that_came_without_sound_is_said_when_sound_returns() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.turn_screen();
    rig.without_sound();
    rig.after(4);
    rig.take(settings_saved(false));
    rig.with_sound();
    let words = format!("{NOT_SAVED} {HERE} {SCREEN_ON}");
    rig.hears(&words);
    rig.repeat();
    rig.until("repeat", |rig| rig.texts("finished").len() == 3);
    rig.hears(&words);
    // Once is enough.
    let returned = rig.lose_sound();
    rig.take(returned);
    rig.hears(&format!("{HERE} {SCREEN_ON}"));
}

#[test]
fn that_the_screen_did_not_go_on_is_said_although_it_goes_off_again() {
    for asks_again in [false, true] {
        let folder = TempFolder::new();
        let mut rig = Rig::start(&folder, Device::Playing, true);
        rig.until("greeting", |rig| !rig.texts("finished").is_empty());
        rig.turn_screen();
        rig.turn_screen();
        rig.without_sound();
        rig.after(4);
        rig.screen_answers(true);
        if asks_again {
            rig.turn_screen();
        }
        rig.with_sound();
        let words = if asks_again {
            HERE.into()
        } else {
            format!("The screen could not be turned on. {HERE} Screen off.")
        };
        rig.hears(&words);
        after_shell(&folder, "TERM", "true");
    }
}

#[test]
fn a_message_that_a_key_cut_off_comes_after_the_answer() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let hold = rig.sound.hold_words(1);
    rig.take(settings_saved(false));
    hold.wait();
    rig.press(DOWN);
    // Nobody heard that one either.
    rig.press(CONTROL);
    rig.press(DOWN);
    drop(hold);
    let words = format!("Help, 3 of 4. {NOT_SAVED}");
    rig.hears(&words);
    rig.repeat();
    rig.until("repeat", |rig| rig.texts("finished").len() == 3);
    rig.hears(&words);
    rig.press(DOWN);
    rig.hears("Shut down, 4 of 4");
}

#[test]
fn a_message_is_heard_once_later_words_are() {
    let folder = TempFolder::new();
    std::fs::write(folder.join("position"), "settings").unwrap();
    let mut rig = Rig::start(&folder, Device::Hung, true);
    let hold = rig
        .sound
        .hold_words("Headland restarted. Launcher. ".len() + BUFFER);
    rig.sound.set(Device::Playing);
    hold.wait();
    rig.press(DOWN);
    drop(hold);
    rig.hears("Help, 3 of 4");
    assert_eq!(
        rig.texts("cancelled"),
        ["Headland restarted. Launcher. Settings, 2 of 4."]
    );
}

#[test]
fn a_message_waits_for_a_person_at_another_console() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.go_to_console_2();
    rig.hears(WAY_BACK);
    rig.take(settings_saved(false));
    let returned = rig.lose_sound();
    rig.take(returned);
    assert_eq!(rig.texts("queued").last().unwrap(), WAY_BACK);
    rig.take(Event::Returned);
    rig.hears(&format!("{NOT_SAVED} {HERE}"));
}

#[test]
fn a_message_is_not_lost_on_the_way_to_another_console() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    let hold = rig.sound.hold_words(1);
    rig.take(settings_saved(false));
    hold.wait();
    // The keys cut it off.
    rig.go_to_console_2();
    drop(hold);
    rig.hears(&format!("{WAY_BACK} {NOT_SAVED}"));
    rig.take(Event::Returned);
    rig.hears(HERE);

    // This one comes before the other console is there, or it never is.
    for code in [CONTROL, ALT, F2] {
        rig.take(Event::Key { code, down: true });
    }
    rig.take(settings_saved(false));
    rig.hears(NOT_SAVED);
    rig.after(2);
    rig.hears("Text console 2 did not open. Launcher. Notes, 1 of 4.");
}

#[test]
fn a_message_that_is_no_longer_true_is_not_said() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
    rig.turn_screen();
    rig.without_sound();
    rig.after(4);
    rig.take(settings_saved(false));
    rig.take(settings_saved(true));
    rig.screen_answers(true);
    rig.with_sound();
    rig.hears("Launcher, list. Notes, 1 of 4. Screen off.");
}

#[test]
fn a_planned_end_is_not_a_failure() {
    let folder = TempFolder::new();
    let mut rig = Rig::start(&folder, Device::Playing, true);
    rig.press(DOWN);
    drop(rig);
    assert!(!after_shell(&folder, "TERM", "exit 0"));
    let rig = Rig::start(&folder, Device::Playing, true);
    rig.hears(GREETING);
}

/// Does things in an order that nobody thought of, and keeps account of what
/// the person has to hear in the end.
struct Chance<'a> {
    rig: Rig<'a>,
    random: u64,
    /// What happened, to be shown if it goes wrong.
    done: Vec<String>,
    /// What the shell has yet to hear of.
    coming: Vec<Event>,
    plugged: Vec<&'static str>,
    /// How often the screen was asked for something.
    screen_asked: usize,
    /// What it was asked for last.
    screen_on: bool,
    away: bool,
    /// How much was heard before the last thing happened.
    before: usize,
    /// Messages that are true, and how much had been heard when they became so.
    owed: Vec<(String, usize)>,
    kept_at_first: Settings,
    /// The device that is kept and the other one that plays.
    other_device: Option<(String, String)>,
}

const DEVICES: [&str; 3] = [USUAL, OTHER, FakeSound::MISSING];
const OTHER_DEVICE: &str = "Your sound device does not play. This is another one.";
const COME_BACK: &str = "Press Control Alt F1 to come back.";
const SCREEN_NOT_ON: &str = "The screen could not be turned on.";

impl Chance<'_> {
    fn below(&mut self, count: usize) -> usize {
        // Any numbers do, as long as they are the same each time.
        self.random = self
            .random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.random >> 33) as usize % count
    }

    fn one_of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }

    fn heard(&self) -> String {
        self.rig.sound.heard()
    }

    fn owe(&mut self, message: &str) {
        // Once is enough, as long as it stays true.
        if self.owed.iter().all(|(other, _)| other != message) {
            self.owed.push((message.into(), self.before));
        }
    }

    fn forgive(&mut self, message: &str) {
        self.owed.retain(|(other, _)| other != message);
    }

    fn give(&mut self, event: Event) -> ControlFlow<()> {
        self.done.push(format!("{event:?}"));
        self.before = self.heard().len();
        match &event {
            Event::SettingsSaved { worked } => {
                self.forgive(NOT_SAVED);
                if !worked {
                    self.owe(NOT_SAVED);
                }
            }
            Event::ScreenTurned { request, worked } => {
                let last = self.rig.consoles.lock().unwrap().requests[self.screen_asked - 1];
                // Another one came too late. That it did not go on is in `look`.
                if *request == last.number && !last.on {
                    if *worked {
                        self.forgive(SCREEN_ON);
                    } else {
                        self.owe(SCREEN_ON);
                    }
                }
            }
            Event::Left if !self.away => {
                self.away = true;
                self.owe(COME_BACK);
            }
            Event::Returned => {
                self.away = false;
                self.forgive(COME_BACK);
            }
            _ => {}
        }
        let is_doubt = matches!(event, Event::ScreenTurned { worked: false, .. });
        self.rig.shell.take(event);
        if is_doubt {
            // Only a doubt that lasts is told.
            self.rig.after(4);
        }
        self.look();
        if self.rig.shell.is_ending() {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    /// Lets so many seconds go by, for the shell.
    fn wait(&mut self, seconds: u64) {
        let what = format!("{seconds} seconds");
        if self.done.last() != Some(&what) {
            self.done.push(what);
        }
        self.before = self.heard().len();
        self.rig.after(seconds);
        self.look();
    }

    /// What has to be so after each event, and what came of it.
    fn look(&mut self) {
        let (devices, other) = {
            let preferences = self.rig.shell.preferences();
            let other = preferences.is_other_device().then(|| {
                let kept = preferences.kept().sound_device.clone();
                (kept.unwrap_or_default(), preferences.playing().to_string())
            });
            let other = if preferences.is_trying_device() {
                self.other_device.clone()
            } else {
                other
            };
            (preferences.devices(), other)
        };
        assert_eq!(self.rig.shell.speaker().devices(), devices);
        assert_ne!(self.rig.shell.speaker().health(), Health::Broken);
        if other != self.other_device {
            self.forgive(OTHER_DEVICE);
            if other.is_some() {
                self.owe(OTHER_DEVICE);
            }
            self.other_device = other;
        }
        let requests = self.rig.consoles.lock().unwrap().requests.clone();
        for request in &requests[self.screen_asked..] {
            if request.on != self.screen_on {
                self.forgive(SCREEN_NOT_ON);
                self.forgive(SCREEN_ON);
                // Without a key it goes off because it did not go on.
                if !self.done.last().unwrap().starts_with("Key") {
                    self.owe(SCREEN_NOT_ON);
                }
                self.screen_on = request.on;
            }
            // Nobody asks about a console that is not in front. Some answers
            // never come.
            if request.in_front && self.below(5) > 0 {
                let answer = Event::ScreenTurned {
                    request: request.number,
                    worked: self.below(2) == 0,
                };
                let place = self.below(self.coming.len() + 1);
                self.coming.insert(place, answer);
            }
        }
        self.screen_asked = requests.len();
    }

    fn press(&mut self, codes: &[u16]) -> ControlFlow<()> {
        for code in codes {
            self.give(Event::Key {
                code: *code,
                down: true,
            })?;
        }
        if codes.contains(&F2) && !self.away {
            // Another console comes, and the keys are let go there. The shell
            // may miss that it came, or that it is gone again.
            match self.below(4) {
                0 => return self.give(Event::Left),
                1 => return self.give(Event::Returned),
                2 => {
                    self.give(Event::Left)?;
                    return self.give(Event::Returned);
                }
                _ => {}
            }
        }
        // At another console the shell does not see that they are let go.
        for code in codes {
            if !self.away {
                self.give(Event::Key {
                    code: *code,
                    down: false,
                })?;
            }
        }
        ControlFlow::Continue(())
    }

    fn plug_in_only(&mut self, devices: &[&'static str]) {
        self.done.push(format!("plugged in: {devices:?}"));
        for device in DEVICES {
            self.rig.sound.plug_in(device);
            if !devices.contains(&device) {
                self.rig.sound.unplug(device);
            }
        }
        self.plugged = devices.to_vec();
    }

    fn can_save(&mut self, yes: bool) {
        self.done.push(format!("can save: {yes}"));
        let in_the_way = self.rig.folder.join("settings.new");
        let _ = std::fs::remove_file(&in_the_way);
        let _ = if yes {
            std::fs::remove_dir(&in_the_way)
        } else {
            std::fs::create_dir(&in_the_way)
        };
    }

    /// One thing happens.
    fn go_on(&mut self) -> ControlFlow<()> {
        const KEYS: [&[u16]; 26] = [
            &[DOWN],
            &[DOWN],
            &[UP],
            &[LEFT],
            &[LEFT],
            &[RIGHT],
            &[RIGHT],
            &[HOME],
            &[END],
            &[ENTER],
            &[ENTER],
            &[ENTER],
            &[ESCAPE],
            &[S],
            &[S],
            &[F1],
            &[CONTROL],
            &[SHIFT],
            &[INSERT, ONE],
            &[INSERT, X],
            &[INSERT, CONTROL, UP],
            &[INSERT, CONTROL, R],
            &[INSERT, CONTROL, ESCAPE],
            &[INSERT, CONTROL, ESCAPE],
            &[CONTROL, ALT, F2],
            &[CONTROL, ALT, F2],
        ];
        match self.below(20) {
            0..=8 if !self.away => {
                let keys = self.one_of(&KEYS);
                self.press(keys)?;
            }
            9 if !self.away => {
                // Straight to the list of sound devices.
                for code in [ESCAPE, ESCAPE, S, ENTER, S, S, S, ENTER] {
                    self.press(&[code])?;
                    self.hear_of(8)?;
                }
            }
            10 if !self.away && self.below(3) == 0 => {
                self.press(&[INSERT, CONTROL, UP])?;
                for code in [ESCAPE, ESCAPE, ESCAPE, END, ENTER, DOWN, ENTER] {
                    self.press(&[code])?;
                }
            }
            10..=11 => {
                let count = self.below(DEVICES.len() + 1);
                let first = self.below(DEVICES.len());
                let some: Vec<_> = DEVICES
                    .iter()
                    .cycle()
                    .skip(first)
                    .take(count)
                    .copied()
                    .collect();
                self.plug_in_only(&some);
            }
            12 => {
                let yes = self.below(2) == 0;
                self.can_save(yes);
            }
            13 => self.give(Event::Left)?,
            14 => self.give(Event::Returned)?,
            15 => {
                let seconds = self.one_of(&[0, 2, 4, 11]);
                self.wait(seconds);
            }
            16 => {
                let mut devices = devices();
                devices.remove(self.below(3));
                self.give(Event::DevicesFound(devices))?;
            }
            _ => {
                let time = self.one_of(&[1, 5, 30, 400]);
                self.done.push(format!("{time} milliseconds"));
                std::thread::sleep(Duration::from_millis(time));
            }
        }
        let count = self.below(4);
        self.hear_of(count)
    }

    /// Lets the shell hear of so many things that happened.
    fn hear_of(&mut self, count: usize) -> ControlFlow<()> {
        self.coming.extend(self.rig.returns.try_iter());
        for _ in 0..count.min(self.coming.len()) {
            let event = self.coming.remove(0);
            self.give(event)?;
        }
        ControlFlow::Continue(())
    }

    /// Waits until this device plays and the last words were heard to the end.
    fn until_heard_on(&mut self, device: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(self.hear_of(usize::MAX).is_continue());
            self.wait(0);
            let shell = &self.rig.shell;
            let plays = self.rig.sound.name() == device
                && !shell.speaker().is_changing()
                && shell.speaker().health() == Health::Working;
            if plays && shell.was_heard() && self.coming.is_empty() {
                return;
            }
            assert!(Instant::now() < deadline, "silence on {device}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn known_devices(&self) -> Vec<&'static str> {
        let preferences = self.rig.shell.preferences();
        let kept = preferences.kept().sound_device.as_deref();
        let known = [
            USUAL,
            kept.unwrap_or(USUAL),
            preferences.device(),
            preferences.heard().unwrap_or(USUAL),
        ];
        let is_known = |device: &&str| known.contains(device);
        DEVICES.iter().copied().filter(is_known).collect()
    }

    /// Now things are quiet. Speech has to come, and all that is still true.
    fn settles(&mut self) {
        self.done.push("settles".into());
        if self.below(3) > 0 {
            assert!(self.give(Event::Returned).is_continue());
        }
        let (device, is_lost, before) = loop {
            let heard_on = |rig: &Rig| rig.shell.preferences().heard().map(str::to_string);
            let last = heard_on(&self.rig);
            // One that the person could hear is enough.
            let known = self.known_devices();
            let device = self.one_of(&known);
            let playing = self.rig.sound.name();
            let speaker = self.rig.shell.speaker();
            let is_lost = self.plugged.iter().any(|name| *name == playing)
                && playing != device
                && speaker.health() == Health::Working
                && !speaker.is_changing()
                && self.coming.is_empty();
            let before = self.heard().len();
            self.plug_in_only(&[device]);
            std::thread::sleep(Duration::from_millis(5));
            self.wait(0);
            // Unless words just came to an end, and another one counts now.
            if heard_on(&self.rig) == last {
                break (device, is_lost, before);
            }
        };
        if is_lost && !self.away {
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.heard().len() < before + 10 {
                assert!(Instant::now() < deadline, "no words on {device}");
                self.until_heard_on(device);
            }
        }
        if !self.away {
            assert!(self.press(&[DOWN]).is_continue());
            let trace = std::fs::read_to_string(self.rig.folder.join("trace")).unwrap();
            let last = trace.lines().rfind(|line| line.contains("\"key\":"));
            assert!(last.unwrap().contains("\"down\""), "{last:?}");
        }
        self.until_heard_on(device);
        if self.away {
            self.was_told(|message| message == COME_BACK);
            // The others wait until the person is back.
            assert!(self.give(Event::Returned).is_continue());
            self.until_heard_on(device);
        }
        // The time limits of the screen run out: that of "on", then of "off".
        for seconds in [15, 20] {
            self.wait(seconds);
            self.until_heard_on(device);
        }
        self.was_told(|_| true);
    }

    fn was_told(&self, which: impl Fn(&str) -> bool) {
        let heard = self.heard();
        for (message, since) in self.owed.iter().filter(|(message, _)| which(message)) {
            // It may have been at its last letters when it became true again.
            let heard = &heard[since.saturating_sub(message.len())..];
            assert!(heard.contains(message), "not heard: {message}");
        }
    }

    /// The person wants to shut down.
    fn shuts_down(&mut self) {
        self.done.push("shuts down".into());
        let began = self.heard().len();
        // A doubt that is younger than three seconds is not told any more.
        let words = self.rig.texts("queued").pop().unwrap_or_default();
        if !words.contains(SCREEN_ON) {
            self.forgive(SCREEN_ON);
        }
        if self.below(2) == 0 {
            // In the middle of it another device has to be found.
            let known = self.known_devices();
            let device = self.one_of(&known);
            self.plug_in_only(&[device]);
        }
        let devices = self.rig.shell.speaker().devices().to_vec();
        let can_hear = self
            .plugged
            .iter()
            .any(|name| devices.contains(&(*name).into()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.rig.shell.is_over() {
            assert!(Instant::now() < deadline, "it does not end");
            // A doubt about the screen would have to last for seconds.
            let is_doubt =
                |event: &Event| matches!(event, Event::ScreenTurned { worked: false, .. });
            self.coming.retain(|event| !is_doubt(event));
            let _ = self.hear_of(usize::MAX);
            self.wait(if can_hear { 0 } else { 6 });
            std::thread::sleep(Duration::from_millis(1));
        }
        // What counts is what is on the disk in the end.
        self.forgive(NOT_SAVED);
        let file = Settings::load(Some(self.rig.folder));
        let kept = self.rig.shell.preferences().kept().clone();
        if kept != self.kept_at_first && kept != file {
            self.owed.push((NOT_SAVED.into(), began));
        }
        if can_hear {
            self.was_told(|_| true);
        }
        self.starts_again(&file);
    }

    /// The next day, only one of the devices is there that the person knows.
    fn starts_again(&mut self, file: &Settings) {
        let known = |name: &&str| {
            let is = |device: &Option<String>| device.as_deref() == Some(name);
            *name == USUAL || is(&file.sound_device) || is(&file.heard_device)
        };
        let known: Vec<_> = DEVICES.iter().copied().filter(known).collect();
        let device = self.one_of(&known);
        self.done.push(format!("starts again with {device}"));
        // These do not last until then.
        for note in ["device", "position"] {
            let _ = std::fs::remove_file(self.rig.folder.join(note));
        }
        let sound = FakeSound::new(Device::Playing);
        for name in DEVICES {
            sound.unplug(name);
        }
        sound.plug_in(device);
        self.rig = Rig::start_on(self.rig.folder, sound, true);
        self.owed.clear();
        self.coming.clear();
        self.screen_asked = 0;
        self.screen_on = true;
        self.other_device = None;
        self.plugged = vec![device];
        self.until_heard_on(device);
    }
}

impl Drop for Chance<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let trace = std::fs::read_to_string(self.rig.folder.join("trace")).unwrap();
            eprintln!(
                "{:#?}\n{trace}\nheard: {}\nowed: {:?}\n{:?}",
                self.done,
                self.heard(),
                self.owed,
                self.rig.shell.speaker().health()
            );
        }
    }
}

fn leave_it_to_chance(seed: u64) {
    let folder = TempFolder::new();
    let mut random = seed * 7919;
    let mut next = |count| {
        random = random / 3 + seed * 31;
        random % count
    };
    let settings = [
        "",
        "sound_device=plughw:Fake,3\nheard_device=plughw:Fake,3\n",
        "sound_device=plughw:Fake,7\nheard_device=plughw:Fake,3\n",
    ];
    std::fs::write(folder.join("settings"), settings[next(3) as usize]).unwrap();
    let restarted = next(2) == 0;
    if restarted {
        std::fs::write(folder.join("position"), "").unwrap();
    }
    if next(4) == 0 {
        std::fs::write(folder.join("device"), OTHER).unwrap();
    }
    let in_front = next(4) > 0;
    let rig = Rig::start(&folder, Device::Playing, in_front);
    let kept_at_first = rig.shell.preferences().kept().clone();
    let mut chance = Chance {
        rig,
        random: seed,
        done: vec![format!("seed {seed}, in front: {in_front}")],
        coming: Vec::new(),
        plugged: vec![USUAL, OTHER],
        screen_asked: 0,
        screen_on: true,
        away: !in_front,
        before: 0,
        owed: Vec::new(),
        kept_at_first,
        other_device: None,
    };
    if !in_front {
        chance.owed.push((COME_BACK.into(), 0));
    }
    if restarted {
        chance.owed.push(("Headland restarted.".into(), 0));
    }
    chance.look();
    for _ in 0..30 {
        if chance.go_on().is_break() {
            return chance.shuts_down();
        }
    }
    chance.settles();
    if chance
        .press(&[ESCAPE, ESCAPE, ESCAPE, END, ENTER, DOWN, ENTER])
        .is_break()
    {
        chance.shuts_down();
    }
}

#[test]
fn speech_and_messages_come_through_whatever_happens() {
    // For a long search: HEADLAND_ROUNDS=500 cargo test whatever_happens
    // And for a few of its orders: HEADLAND_SEEDS="1757 1834"
    if let Ok(seeds) = std::env::var("HEADLAND_SEEDS") {
        let seeds = seeds.split(' ').map(|seed| seed.parse().unwrap());
        return seeds.for_each(leave_it_to_chance);
    }
    let rounds = std::env::var("HEADLAND_ROUNDS").map_or(2, |rounds| rounds.parse().unwrap());
    std::thread::scope(|scope| {
        for thread in 0..32 {
            scope.spawn(move || {
                for round in 0..rounds {
                    leave_it_to_chance(round * 32 + thread + 1);
                }
            });
        }
    });
}
