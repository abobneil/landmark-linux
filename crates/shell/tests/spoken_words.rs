//! Press these keys, expect these exact spoken words.
//!
//! These tests stop at the words. `shell.rs` tests what then happens to them.

use headland_shell::keys::Keyboard;
use headland_shell::preferences::Preferences;
use headland_shell::session::{Effect, Reaction, Session};
use headland_shell::settings::{RATE, Settings};
use headland_speech::fake::{FakeSound, devices};

const USUAL: &str = FakeSound::USUAL;
const OTHER: &str = FakeSound::OTHER;

struct Person {
    keyboard: Keyboard,
    session: Session,
}

/// Linux key codes, as a keyboard sends them.
fn code(key: &str) -> u16 {
    match key {
        "escape" => 1,
        "1" => 2,
        "r" => 19,
        "tab" => 15,
        "enter" => 28,
        "control" => 29,
        "s" => 31,
        "h" => 35,
        "x" => 45,
        "v" => 47,
        "n" => 49,
        "alt" => 56,
        "capslock" => 58,
        "f1" => 59,
        "f2" => 60,
        "numpad-insert" => 82,
        "home" => 102,
        "up" => 103,
        "left" => 105,
        "right" => 106,
        "end" => 107,
        "down" => 108,
        "insert" => 110,
        other => panic!("no key code for {other}"),
    }
}

/// A session whose sound device the person knows.
fn session(settings: Settings) -> Session {
    let mut preferences = Preferences::new(settings, USUAL, devices);
    preferences.device_was_heard();
    Session::new(preferences, 1)
}

impl Person {
    fn at_the_launcher() -> Self {
        Self::with(Settings::default())
    }

    fn with(settings: Settings) -> Self {
        let mut session = session(settings);
        assert_eq!(session.greeting(), "Headland. Launcher. Notes, 1 of 4.");
        Self {
            keyboard: Keyboard::default(),
            session,
        }
    }

    /// Presses keys together, in order, and lets them go. Only the last one
    /// may do anything.
    fn react(&mut self, keys: &str) -> Reaction {
        let codes: Vec<u16> = keys.split('+').map(code).collect();
        let mut reaction = Reaction::default();
        for code in &codes {
            if let Some(press) = self.keyboard.change(*code, true) {
                assert_eq!(reaction, Reaction::default(), "too early in {keys}");
                reaction = self.session.press(&press);
            }
        }
        for code in codes.iter().rev() {
            self.keyboard.change(*code, false);
        }
        reaction
    }

    fn press(&mut self, keys: &str, expected: &str) -> &mut Self {
        let reaction = self.react(keys);
        assert_eq!(reaction.say.as_deref(), Some(expected), "after {keys}");
        assert_eq!(reaction.effect, None, "after {keys}");
        self
    }

    fn press_in_silence(&mut self, keys: &str) -> &mut Self {
        assert_eq!(self.react(keys), Reaction::default(), "after {keys}");
        self
    }
}

#[test]
fn moving_through_the_launcher() {
    Person::at_the_launcher()
        .press("down", "Settings, 2 of 4")
        .press("down", "Help, 3 of 4")
        .press("down", "Shut down, 4 of 4")
        .press("down", "Bottom")
        .press("up", "Help, 3 of 4")
        .press("home", "Notes, 1 of 4")
        .press("up", "Top")
        .press("end", "Shut down, 4 of 4");
}

#[test]
fn first_letters() {
    Person::at_the_launcher()
        .press("s", "Settings, 2 of 4")
        .press("s", "Shut down, 4 of 4")
        .press("s", "Settings, 2 of 4")
        .press("h", "Help, 3 of 4")
        .press("h", "Help, 3 of 4")
        .press("n", "Notes, 1 of 4")
        .press("x", "Nothing starts with X")
        .press("down", "Settings, 2 of 4");
}

#[test]
fn places_that_are_not_built_say_so() {
    let words = "This is not built yet. Press Escape to go back.";
    Person::at_the_launcher()
        .press("enter", &format!("Notes. {words}"))
        .press("down", "Bottom")
        .press("enter", "Nothing to choose here")
        .press("escape", "Launcher. Notes, 1 of 4.")
        .press("end", "Shut down, 4 of 4")
        .press("up", "Help, 3 of 4")
        .press("enter", &format!("Help. {words}"))
        .press("escape", "Launcher. Help, 3 of 4.")
        .press(
            "escape",
            "Already in the first place. Launcher. Help, 3 of 4.",
        );
}

#[test]
fn shutting_down_asks_first_and_starts_on_no() {
    let mut person = Person::at_the_launcher();
    person
        .press("end", "Shut down, 4 of 4")
        .press("enter", "Shut down the computer? No, 1 of 2.")
        .press("enter", "Launcher. Shut down, 4 of 4.")
        .press("enter", "Shut down the computer? No, 1 of 2.")
        .press("escape", "Launcher. Shut down, 4 of 4.")
        .press("enter", "Shut down the computer? No, 1 of 2.")
        .press("down", "Yes, 2 of 2");
    assert_eq!(
        person.react("enter"),
        Reaction {
            say: Some("Shutting down".into()),
            effect: Some(Effect::ShutDown)
        }
    );
}

#[test]
fn where_am_i() {
    Person::at_the_launcher()
        .press("insert+tab", "Launcher, list. Notes, 1 of 4.")
        .press("capslock+tab", "Launcher, list. Notes, 1 of 4.")
        .press("numpad-insert+tab", "Launcher, list. Notes, 1 of 4.")
        .press(
            "enter",
            "Notes. This is not built yet. Press Escape to go back.",
        )
        .press(
            "insert+tab",
            "Notes, document, opened from Launcher. Paragraph 1 of 1. \
             This is not built yet. Press Escape to go back.",
        )
        .press("escape", "Launcher. Notes, 1 of 4.")
        .press("end", "Shut down, 4 of 4")
        .press("enter", "Shut down the computer? No, 1 of 2.")
        .press(
            "insert+tab",
            "Shut down the computer? Form, opened from Launcher. No, 1 of 2.",
        );
}

#[test]
fn what_can_i_do_here() {
    let launcher = "Enter, open Notes. Up or Down, move. Home or End, first or last. \
        A letter, next one that starts with it.";
    for keys in ["insert+h", "capslock+h", "f1"] {
        Person::at_the_launcher().press(keys, launcher);
    }
    Person::at_the_launcher()
        .press(
            "enter",
            "Notes. This is not built yet. Press Escape to go back.",
        )
        .press(
            "f1",
            "Up or Down, previous or next paragraph. \
             Home or End, first or last paragraph. Escape, go back.",
        );
}

#[test]
fn repeat_and_stop() {
    Person::at_the_launcher()
        .press("insert+x", "Headland. Launcher. Notes, 1 of 4.")
        .press("down", "Settings, 2 of 4")
        .press_in_silence("control")
        .press("capslock+x", "Settings, 2 of 4")
        .press("insert+x", "Settings, 2 of 4");
}

#[test]
fn faster_and_slower() {
    let mut person = Person::at_the_launcher();
    person
        .press("insert+control+up", "200 words a minute")
        .press("capslock+control+down", "175 words a minute")
        .press("insert+control+down", "150 words a minute")
        .press("insert+control+down", "125 words a minute")
        .press("insert+control+down", "100 words a minute")
        .press("insert+control+down", "Slowest. 100 words a minute.");
    assert_eq!(person.session.manner().words_per_minute, 100);
    for rate in (125..=RATE.highest).step_by(25) {
        person.press("insert+control+up", &format!("{rate} words a minute"));
    }
    let fastest = format!("Fastest. {} words a minute.", RATE.highest);
    person.press("insert+control+up", &fastest);
}

#[test]
fn settings_are_a_list_with_values() {
    Person::at_the_launcher()
        .press("s", "Settings, 2 of 4")
        .press(
            "enter",
            "Settings. Speech rate, 175 words a minute, 1 of 7.",
        )
        .press("down", "Speech volume, 50 percent, 2 of 7")
        .press("down", "Pitch, 50 percent, 3 of 7")
        .press("down", "Punctuation, some, 4 of 7")
        .press("down", "Typing echo, characters, 5 of 7")
        .press("down", "Sound device, Speakers or headphones, 6 of 7")
        .press("down", "Screen at startup, on, 7 of 7")
        .press("down", "Bottom")
        .press(
            "f1",
            "Enter, change it. Up or Down, move. Home or End, first or last. \
             A letter, next one that starts with it. Escape, go back.",
        )
        .press("escape", "Launcher. Settings, 2 of 4.");
}

const KEEP: &str = "Enter to keep. Escape to cancel.";

impl Person {
    /// In Settings, with the setting of this name open.
    fn changing(name: &str, value: &str) -> Self {
        let mut person = Self::at_the_launcher();
        person.react("s");
        person.react("enter");
        while !person.session.last_words().contains(name) {
            person.react("down");
        }
        person.press("enter", &format!("{name}, {value}. {KEEP}"));
        person
    }
}

#[test]
fn a_change_is_kept_or_taken_back() {
    let mut person = Person::changing("Speech rate", "175 words a minute");
    person
        .press("right", "200 words a minute")
        .press("right", "225 words a minute")
        .press("left", "200 words a minute");
    // It is heard at once, and not yet kept.
    assert_eq!(person.session.manner().words_per_minute, 200);
    assert_eq!(person.session.preferences().kept().rate, 175);
    person
        .press("down", &format!("200 words a minute. {KEEP}"))
        .press(
            "f1",
            "Left or Right, lower or higher. Enter, keep. Escape, cancel.",
        )
        .press("enter", "Kept. 200 words a minute.")
        .press("down", "Speech volume, 50 percent, 2 of 7")
        .press("up", "Speech rate, 200 words a minute, 1 of 7")
        .press("enter", &format!("Speech rate, 200 words a minute. {KEEP}"))
        .press("left", "175 words a minute")
        .press("escape", "Back to 200 words a minute")
        .press("escape", "Launcher. Settings, 2 of 4.");
    assert_eq!(person.session.manner().words_per_minute, 200);
    assert_eq!(person.session.preferences().kept().rate, 200);
}

#[test]
fn every_setting_has_its_words() {
    for (name, first, key, steps) in [
        (
            "Speech volume",
            "50 percent",
            "left",
            vec!["45 percent", "40 percent"],
        ),
        (
            "Pitch",
            "50 percent",
            "right",
            vec!["55 percent", "60 percent"],
        ),
        (
            "Punctuation",
            "some",
            "right",
            vec!["Most", "All", "None", "Some"],
        ),
        (
            "Typing echo",
            "characters",
            "left",
            vec!["Off", "Characters and words", "Words", "Characters"],
        ),
        ("Screen at startup", "on", "right", vec!["Off", "On"]),
    ] {
        let mut person = Person::changing(name, first);
        for words in steps {
            person.press(key, words);
        }
    }
    let mut person = Person::changing("Speech volume", "50 percent");
    (0..9).for_each(|_| drop(person.react("left")));
    person.press("left", "Quietest. 5 percent.");
    (0..19).for_each(|_| drop(person.react("right")));
    person.press("right", "Loudest. 100 percent.");
    let mut person = Person::changing("Pitch", "50 percent");
    (0..10).for_each(|_| drop(person.react("left")));
    person.press("left", "Lowest. 0 percent.");
    (0..20).for_each(|_| drop(person.react("right")));
    person.press("right", "Highest. 100 percent.");
}

const QUESTION: &str = "If you hear these words clearly, press Enter.";

#[test]
fn another_sound_device_has_to_be_heard() {
    let mut person = Person::changing("Sound device", "Speakers or headphones");
    person
        .press("right", &format!("Screen. {QUESTION}"))
        .press("right", &format!("Jabra Link 380. {QUESTION}"))
        .press("right", &format!("Speakers or headphones. {QUESTION}"))
        .press("right", &format!("Screen. {QUESTION}"));
    assert_eq!(person.session.preferences().devices().wanted, OTHER);
    assert_eq!(person.session.preferences().devices().safe, USUAL);
    person.press("enter", "Kept. Screen.").press(
        "insert+tab",
        "Settings, list, opened from Launcher. Sound device, Screen, 6 of 7.",
    );
    assert!(person.session.preferences().is_device_known());
    let kept = person.session.preferences().kept().clone();
    assert_eq!(kept.sound_device.as_deref(), Some(OTHER));
}

#[test]
fn asks_once_whether_a_new_sound_device_is_heard() {
    let new = || Session::new(Preferences::new(Settings::default(), USUAL, devices), 1);
    let mut person = Person {
        keyboard: Keyboard::default(),
        session: new(),
    };
    let words = format!("Headland. Launcher. Notes, 1 of 4. {QUESTION}");
    assert_eq!(person.session.greeting(), words);
    person
        .press_in_silence("control")
        .press("insert+x", &words)
        .press("enter", "Launcher. Notes, 1 of 4.")
        .press(
            "enter",
            "Notes. This is not built yet. Press Escape to go back.",
        );
    let kept = person.session.preferences().kept().clone();
    assert_eq!(kept.heard_device.as_deref(), Some(USUAL));

    // Any other use of the shell goes on as always, and it asks again next time.
    person.session = new();
    person.session.greeting();
    person.press("down", "Settings, 2 of 4").press(
        "enter",
        "Settings. Speech rate, 175 words a minute, 1 of 7.",
    );
    assert!(!person.session.preferences().is_device_known());
}

#[test]
fn speech_can_be_brought_back_without_hearing_anything() {
    const RESTORED: &str = "Speech restored.";
    const RESET: &str = "Speech reset to what it was at first.";
    let mut own = Settings::default();
    own.rate = 300;
    let rate = |person: &Person| person.session.manner().words_per_minute;
    let mut person = Person::with(own);
    for _ in 0..3 {
        person.react("insert+control+up");
    }
    assert_eq!(rate(&person), 375);
    // All steps in a row are one change, and other keys do not hide it.
    person
        .press("down", "Settings, 2 of 4")
        .press("insert+control+r", RESTORED);
    assert_eq!(rate(&person), 300);
    // Again: what was there at first. Once more: back, so nothing is lost.
    person.press("insert+control+r", RESET);
    assert_eq!(rate(&person), 175);
    person.press("insert+control+r", RESTORED);
    assert_eq!(rate(&person), 300);

    // In the middle of a change, and after it was kept.
    let mut person = Person::changing("Speech volume", "50 percent");
    (0..9).for_each(|_| drop(person.react("left")));
    assert_eq!(person.session.manner().volume, 5);
    person.press("insert+control+r", RESTORED);
    assert_eq!(person.session.manner().volume, 50);
    person.react("enter");
    person.press("right", "55 percent");
    person.press("enter", "Kept. 55 percent.");
    person.press("insert+control+r", RESTORED);
    assert_eq!(person.session.manner().volume, 50);

    // A wrong sound device.
    let mut person = Person::changing("Sound device", "Speakers or headphones");
    person.react("right");
    person.react("enter");
    assert_eq!(person.session.preferences().devices().wanted, OTHER);
    person.press("insert+control+r", RESTORED);
    assert_eq!(person.session.preferences().devices().wanted, USUAL);

    // Other settings stay as they are.
    let mut person = Person::changing("Punctuation", "some");
    person.react("right");
    person.react("enter");
    person.press("insert+control+r", RESET);
    person.press(
        "insert+tab",
        "Settings, list, opened from Launcher. Punctuation, most, 4 of 7.",
    );
}

#[test]
fn keys_without_a_use_change_nothing() {
    Person::at_the_launcher()
        .press_in_silence("insert")
        .press_in_silence("capslock")
        .press_in_silence("alt")
        .press_in_silence("tab")
        .press_in_silence("alt+enter")
        .press_in_silence("control+down")
        .press_in_silence("insert+down")
        .press("insert+tab", "Launcher, list. Notes, 1 of 4.");
}

#[test]
fn text_consoles() {
    let mut person = Person::at_the_launcher();
    // Nothing is said before the console is really there.
    assert_eq!(
        person.react("control+alt+f2"),
        Reaction {
            say: None,
            effect: Some(Effect::Console(2))
        }
    );
    assert_eq!(
        person.session.went_to_console(2),
        "Text console 2. It does not speak. Press Control Alt F1 to come back."
    );
    assert_eq!(
        person.session.is_elsewhere(),
        "Headland is on text console 1. Press Control Alt F1 to come back."
    );
    assert_eq!(
        person.session.stayed(2),
        "Text console 2 did not open. Launcher. Notes, 1 of 4."
    );
    person.press("control+alt+f1", "Launcher, list. Notes, 1 of 4.");
}

#[test]
fn a_failure_brings_the_person_back_to_the_same_place() {
    let after_failure = |saved: &str| {
        let mut session = session(Settings::default());
        session.restore(saved);
        session.arrive()
    };
    let words = "This is not built yet. Press Escape to go back.";

    let mut person = Person::at_the_launcher();
    person
        .press("down", "Settings, 2 of 4")
        .press(
            "enter",
            "Settings. Speech rate, 175 words a minute, 1 of 7.",
        )
        .press("down", "Speech volume, 50 percent, 2 of 7");
    assert_eq!(
        after_failure(&person.session.save()),
        "Settings. Speech volume, 50 percent, 2 of 7."
    );

    // A question starts again on the answer that does nothing.
    person
        .press("escape", "Launcher. Settings, 2 of 4.")
        .press("end", "Shut down, 4 of 4")
        .press("enter", "Shut down the computer? No, 1 of 2.")
        .press("down", "Yes, 2 of 2");
    assert_eq!(
        after_failure(&person.session.save()),
        "Shut down the computer? No, 1 of 2."
    );

    // A damaged or outdated record leads as far as it still makes sense.
    let launcher = "Launcher. Notes, 1 of 4.";
    let notes = format!("Notes. {words}");
    for (damaged, expected) in [
        ("", launcher),
        ("fast", launcher),
        ("mail", launcher),
        ("mail\nx", launcher),
        ("notes\nx\ny", &notes),
    ] {
        assert_eq!(after_failure(damaged), expected, "{damaged}");
    }
}

#[test]
fn screen_off_and_on() {
    let mut person = Person::at_the_launcher();
    let turn = |person: &mut Person, on| {
        let reaction = person.react("insert+control+escape");
        // Nothing is said until it is true.
        assert_eq!(
            (reaction.say, reaction.effect),
            (None, Some(Effect::Screen(on)))
        );
    };
    turn(&mut person, false);
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4.");
    assert_eq!(person.session.screen_turned(false, true), "Screen off");
    person.press("insert+x", "Screen off");
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4. Screen off.");

    turn(&mut person, true);
    assert_eq!(
        person.session.screen_turned(true, false),
        "The screen could not be turned on."
    );
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4. Screen off.");
    turn(&mut person, true);
    assert_eq!(person.session.screen_turned(true, true), "Screen on");

    // Twice before the first is done means back to how it was.
    turn(&mut person, false);
    turn(&mut person, true);
    assert_eq!(person.session.screen_turned(false, true), "Screen off");
    assert_eq!(person.session.screen_turned(true, true), "Screen on");

    turn(&mut person, false);
    assert_eq!(
        person.session.screen_turned(false, false),
        "The screen could not be turned off."
    );
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4.");
}

#[test]
fn captions() {
    let mut person = Person::at_the_launcher();
    assert!(!person.session.captions());
    person.press("insert+alt+v", "Captions on");
    assert!(person.session.captions());
    person.press("capslock+alt+v", "Captions off");
    assert!(!person.session.captions());
}
