//! Press these keys, expect these exact spoken words.
//!
//! These tests stop at the words. `shell.rs` tests what then happens to them.

use headland_shell::keys::Keyboard;
use headland_shell::preferences::Preferences;
use headland_shell::session::{Effect, Reaction, Session};
use headland_shell::settings::{RATE, Settings, TypingEcho};
use headland_speech::fake::{FakeSound, devices};

const USUAL: &str = FakeSound::USUAL;
const OTHER: &str = FakeSound::OTHER;

struct Person {
    keyboard: Keyboard,
    session: Session,
    /// Whether keys only say what they do. Then every one of them speaks.
    learning: bool,
}

const KEYS: [&str; 26] = [
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z",
];

/// Linux key codes, as a keyboard sends them.
fn code(key: &str) -> u16 {
    match key {
        "escape" => 1,
        "1" => 2,
        "tab" => 15,
        "enter" => 28,
        "control" => 29,
        "backspace" => 14,
        "shift" => 42,
        "space" => 57,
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
        letter => {
            let rows = [(16, "qwertyuiop"), (30, "asdfghjkl"), (44, "zxcvbnm")];
            let place = rows
                .iter()
                .find_map(|(first, row)| Some(first + row.find(letter)?));
            place.unwrap_or_else(|| panic!("no key code for {letter}")) as u16
        }
    }
}

/// A session whose sound device the person knows.
fn session(settings: Settings) -> Session {
    let mut preferences = Preferences::new(settings, USUAL, || {});
    preferences.heard_on(USUAL);
    preferences.confirm_device();
    preferences.devices_found(devices());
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
            learning: false,
        }
    }

    /// Presses keys together, in order, and lets them go. Only the last one
    /// may do anything.
    fn react(&mut self, keys: &str) -> Reaction {
        let codes: Vec<u16> = keys.split('+').map(code).collect();
        let mut reaction = Reaction::default();
        for code in &codes {
            if let Some(press) = self.keyboard.change(*code, true) {
                let is_early = reaction != Reaction::default();
                assert!(!is_early || self.learning, "too early in {keys}");
                reaction = self.session.press(&press);
            }
        }
        for code in codes.iter().rev() {
            self.keyboard.change(*code, false);
        }
        match reaction.say.as_deref() {
            Some(LEARN) => self.learning = true,
            Some("Keyboard help off") => self.learning = false,
            _ => {}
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
        .press("h", "Help, 3 of 4")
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
            "Left or Right, lower or higher. Enter, keep. Escape, go back to the old value.",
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
    assert_eq!(person.session.preferences().playing(), OTHER);
    assert_eq!(person.session.preferences().devices(), [OTHER, USUAL]);
    person.session.heard_on(OTHER);
    person.press("enter", "Kept. Screen.").press(
        "insert+tab",
        "Settings, list, opened from Launcher. Sound device, Screen, 6 of 7.",
    );
    assert!(person.session.preferences().is_device_known());
    let kept = person.session.preferences().kept().clone();
    assert_eq!(kept.sound_device.as_deref(), Some(OTHER));

    // The one that is kept and the one that was heard last stay in reach.
    let missing = FakeSound::MISSING;
    person.react("enter");
    person.press("right", &format!("Jabra Link 380. {QUESTION}"));
    let all = |person: &Person| person.session.preferences().devices();
    assert_eq!(all(&person), [missing, OTHER, USUAL]);
    person.react("escape");
    person.press("insert+control+r", "Speech restored.");
    assert_eq!(all(&person), [USUAL, OTHER]);
}

#[test]
fn the_list_of_sound_devices_stays_while_the_person_chooses() {
    let mut person = Person::changing("Sound device", "Speakers or headphones");
    // Before the first step a new list is welcome.
    let mut all = devices();
    all.remove(2);
    person.session.devices_found(all.clone());
    person.press("right", &format!("Screen. {QUESTION}"));
    all.remove(1);
    person.session.devices_found(all.clone());
    person.session.heard_on(OTHER);
    person.press("enter", "Kept. Screen.");
    person.session.devices_found(all);
    person.press(
        "insert+tab",
        "Settings, list, opened from Launcher. Sound device, not connected, 6 of 7.",
    );
}

#[test]
fn asks_once_whether_a_new_sound_device_is_heard() {
    let new = || Session::new(Preferences::new(Settings::default(), USUAL, || {}), 1);
    let mut person = Person {
        keyboard: Keyboard::default(),
        session: new(),
        learning: false,
    };
    let words = format!("Headland. Launcher. Notes, 1 of 4. {QUESTION}");
    assert_eq!(person.session.greeting(), words);
    person.session.heard_on(USUAL);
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
    assert_eq!(person.session.preferences().playing(), OTHER);
    person.press("insert+control+r", RESTORED);
    assert_eq!(person.session.preferences().playing(), USUAL);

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

const LAUNCHER_KEYS: &str = "Enter, open Notes. Up or Down, move. Home or End, first or last. \
    A letter, next one that starts with it.";

#[test]
fn asking_twice_opens_help_and_escape_leads_back() {
    Person::at_the_launcher()
        .press("insert+h", LAUNCHER_KEYS)
        .press("insert+h", "Help. Find a command, 1 of 5.")
        .press("down", "Keys everywhere, 2 of 5")
        .press("down", "Keys here, 3 of 5")
        .press("down", "Learn the keyboard, 4 of 5")
        .press("down", "Short guides, 5 of 5")
        .press("escape", "Launcher. Notes, 1 of 4.")
        // Not twice, with another key in between.
        .press("f1", LAUNCHER_KEYS)
        .press("down", "Settings, 2 of 4")
        .press("up", "Notes, 1 of 4")
        .press("f1", LAUNCHER_KEYS)
        .press(
            "enter",
            "Notes. This is not built yet. Press Escape to go back.",
        );

    // From the middle of a change, which waits.
    let mut person = Person::changing("Speech volume", "50 percent");
    person.press("right", "55 percent");
    person.react("f1");
    person
        .press("f1", "Help. Find a command, 1 of 5.")
        .press("h", "Nothing starts with H")
        .press("escape", "Settings. Speech volume, 55 percent, 2 of 7.")
        .press("left", "50 percent")
        .press("escape", "Back to 50 percent");
}

#[test]
fn help_from_the_launcher() {
    Person::at_the_launcher()
        .press("h", "Help, 3 of 4")
        .press("enter", "Help. Find a command, 1 of 5.")
        .press(
            "insert+tab",
            "Help, list, opened from Launcher. Find a command, 1 of 5.",
        )
        .press("down", "Keys everywhere, 2 of 5")
        .press(
            "enter",
            "Keys everywhere. Command key, Insert, or Caps Lock, 1 of 14.",
        )
        .press("down", "Stop speaking, Control, 2 of 14")
        .press("down", "Pause, and go on, Shift, 3 of 14")
        .press("down", "Where am I, Command Tab, 4 of 14")
        .press("down", "What can I do here, Command H, or F1, 5 of 14")
        .press("down", "Open Help, Command H twice, or F1 twice, 6 of 14")
        .press("down", "Learn the keyboard, Command 1, 7 of 14")
        .press("down", "Repeat last words, Command X, 8 of 14")
        .press("down", "Faster, Command Control Up, 9 of 14")
        .press("down", "Slower, Command Control Down, 10 of 14")
        .press("down", "Undo speech changes, Command Control R, 11 of 14")
        .press("down", "Screen off or on, Command Control Escape, 12 of 14")
        .press("down", "Captions on or off, Command Alt V, 13 of 14")
        .press("down", "Text console, Control Alt F1 to F6, 14 of 14")
        .press("escape", "Help. Keys everywhere, 2 of 5.")
        .press("down", "Keys here, 3 of 5")
        .press("enter", "Keys here. Open Help, Enter, 1 of 6.")
        .press("escape", "Help. Keys here, 3 of 5.")
        .press("escape", "Launcher. Help, 3 of 4.");
}

impl Person {
    /// In the search for a command, after help was asked for in the launcher.
    fn finding() -> Self {
        let mut person = Self::at_the_launcher();
        person.react("down");
        person.react("insert+h");
        person.react("insert+h");
        person.press(
            "enter",
            "Find a command. Type to search. Command key, Insert, or Caps Lock, 1 of 20.",
        );
        person
    }

    fn type_keys(&mut self, keys: &str) -> &mut Self {
        for key in keys.chars() {
            self.react(if key == ' ' {
                "space"
            } else {
                KEYS[KEYS.iter().position(|k| k.starts_with(key)).unwrap()]
            });
        }
        self
    }
}

#[test]
fn finds_a_command_by_its_name_by_other_words_and_by_its_keys() {
    let mut person = Person::finding();
    person
        .press("t", "T. Text console, Control Alt F1 to F6, 1 of 7.")
        .press(
            "backspace",
            "T deleted. Command key, Insert, or Caps Lock, 1 of 20.",
        )
        .press("backspace", "Nothing to delete")
        .press("q", "Q. Stop speaking, Control, 1 of 2.")
        .press("down", "Faster, Command Control Up, 2 of 2")
        .press(
            "insert+tab",
            "Find a command, list, opened from Help. Typed q. Faster, Command Control Up, 2 of 2.",
        )
        .press("q", "Q. Nothing found.")
        .press("down", "Nothing found")
        .press("enter", "Nothing to choose here")
        .press(
            "f1",
            "Up or Down, move. Home or End, first or last. A letter, search. Backspace, delete the last letter. Escape, go back.",
        );
    for (typed, found) in [
        ("undo", "Undo speech changes, Command Control R, 1 of 1"),
        (
            "curtain",
            "Screen off or on, Command Control Escape, 1 of 1",
        ),
        ("volume", "Undo speech changes, Command Control R, 1 of 1"),
        ("caps x", "Repeat last words, Command X, 1 of 1"),
        ("again", "Repeat last words, Command X, 1 of 1"),
    ] {
        let mut person = Person::finding();
        person.type_keys(typed).press("home", found);
    }
}

#[test]
fn typing_is_echoed_as_the_person_wants() {
    for (echo, letter, space) in [
        (
            "off",
            "Undo speech changes, Command Control R, 1 of 1",
            "Undo speech changes, Command Control R, 1 of 1",
        ),
        (
            "words",
            "Undo speech changes, Command Control R, 1 of 1",
            "und. Undo speech changes, Command Control R, 1 of 1.",
        ),
        (
            "characters and words",
            "D. Undo speech changes, Command Control R, 1 of 1.",
            "Space. und. Undo speech changes, Command Control R, 1 of 1.",
        ),
    ] {
        let mut settings = Settings::default();
        settings.typing_echo = TypingEcho::ALL
            .iter()
            .find(|(_, word)| *word == echo)
            .unwrap()
            .0;
        let mut person = Person::with(settings);
        person.type_keys("h");
        person.react("enter");
        person.react("enter");
        person
            .type_keys("un")
            .press("d", letter)
            .press("space", space);
    }
}

#[test]
fn a_command_from_help_is_carried_out_where_the_person_was() {
    Person::finding()
        .type_keys("where")
        .press("enter", "Launcher, list. Settings, 2 of 4.");
    Person::finding()
        .type_keys("faster")
        .press("enter", "200 words a minute")
        .press("down", "Help, 3 of 4");
    Person::finding()
        .type_keys("next item")
        .press("enter", "Help, 3 of 4");
    Person::finding().type_keys("open settings").press(
        "enter",
        "Settings. Speech rate, 175 words a minute, 1 of 7.",
    );
    // Not the words of Help.
    Person::finding().type_keys("repeat").press(
        "enter",
        "Enter, open Settings. Up or Down, move. Home or End, first or last. \
         A letter, next one that starts with it.",
    );
    // These have nothing to act on from a list, and say so.
    for (typed, words) in [
        ("starts", "This works by pressing the letter itself"),
        (
            "command key",
            "Hold Insert or Caps Lock, and press another key",
        ),
        ("stop", "Nothing is being said"),
        ("pause", "Nothing is being said"),
    ] {
        Person::finding()
            .type_keys(typed)
            .press("enter", &format!("{words}. Launcher. Settings, 2 of 4."));
    }
    let mut person = Person::finding();
    assert_eq!(
        person.type_keys("terminal").react("enter").effect,
        Some(Effect::Console(2))
    );
}

const LEARN: &str = "Keyboard help on. Press a key to hear its use. Command 1 to exit.";

#[test]
fn learning_the_keyboard() {
    Person::at_the_launcher()
        .press("insert+1", LEARN)
        .press("insert", "Insert. Command key.")
        .press("control", "Control. Stop speaking.")
        .press("shift", "Shift. Pause, and go on.")
        .press("alt", "Alt")
        .press("down", "Down. Next item.")
        .press("enter", "Enter. Choose.")
        .press("s", "S. Next item that starts with a letter.")
        .press("left", "Left. Not used here. In a setting: Lower value.")
        .press("tab", "Tab. Not used.")
        .press("f1", "F1. What can I do here.")
        .press("f1", "F1. What can I do here.")
        .press("insert+tab", "Command Tab. Where am I.")
        .press("insert+control+up", "Command Control Up. Faster.")
        .press("control+alt+f2", "Control Alt F2. Text console.")
        .press(
            "escape",
            "Escape. Go back. Press it again to leave keyboard help.",
        )
        .press("down", "Down. Next item.")
        .press(
            "escape",
            "Escape. Go back. Press it again to leave keyboard help.",
        )
        .press("escape", "Keyboard help off")
        // None of that did anything.
        .press("insert+tab", "Launcher, list. Notes, 1 of 4.")
        .press("insert+1", LEARN)
        .press("insert+1", "Keyboard help off")
        .press("insert+x", "Keyboard help off");

    // From Help it starts where the person was before.
    Person::finding()
        .press("escape", "Help. Find a command, 1 of 5.")
        .press("l", "Learn the keyboard, 4 of 5")
        .press("enter", LEARN)
        .press(
            "escape",
            "Escape. Go back. Press it again to leave keyboard help.",
        )
        .press("escape", "Keyboard help off")
        .press("insert+tab", "Launcher, list. Settings, 2 of 4.");
}

#[test]
fn every_key_says_something_while_learning() {
    let mut person = Person::at_the_launcher();
    person.press("insert+1", LEARN);
    for code in (2..=250).filter(|code| *code != 1) {
        let press = person.keyboard.change(code, true).unwrap();
        assert!(person.session.press(&press).say.is_some(), "key {code}");
        person.keyboard.change(code, false);
    }
}

#[test]
fn short_guides_name_the_keys_of_the_table() {
    let mut person = Person::finding();
    person
        .press("escape", "Help. Find a command, 1 of 5.")
        .press("end", "Short guides, 5 of 5")
        .press("enter", "Short guides. Moving around, 1 of 3.")
        .press(
            "enter",
            "Moving around. You are always in one place. Most places are lists.",
        )
        .press(
            "down",
            "Up and Down go through a list, and Enter chooses. \
             A letter goes to the next item that starts with it.",
        )
        .press("down", "Escape goes back to the place before.")
        .press(
            "down",
            "Command Tab says where you are. Command H says what you can do there.",
        )
        .press(
            "down",
            "Command means Insert or Caps Lock. Hold it down while you press the other keys.",
        )
        .press("escape", "Short guides. Moving around, 1 of 3.")
        .press("down", "Listening, 2 of 3")
        .press(
            "enter",
            "Listening. Any key stops what is being said. Control only stops it.",
        )
        .press("down", "Shift pauses. Press it again to go on from there.")
        .press("down", "Command X says the last words again.")
        .press(
            "down",
            "Command Control Up makes speech faster, and Command Control Down slower. \
             The voice has more choices in Settings.",
        )
        .press("escape", "Short guides. Listening, 2 of 3.")
        .press("down", "If you hear nothing, 3 of 3")
        .press(
            "enter",
            "If you hear nothing. Wait 10 seconds without a key. If you were changing the speech \
             rate, the speech volume, the pitch or the sound device in Settings, and did not keep \
             the new value, the old one comes back by itself.",
        )
        .press(
            "down",
            "A value that you kept stays, and so does a change with Command Control Up or Command \
             Control Down. Press Command Control R to bring back the speech from before your last \
             change. Press it again for the speech that Headland came with.",
        )
        .press(
            "down",
            "Check that your headphones, or the screen that plays the sound, are connected and \
             on. Headland speaks as soon as they are.",
        );
}

#[test]
fn pause_is_for_the_speaker() {
    let mut person = Person::at_the_launcher();
    let pause = Reaction {
        say: None,
        effect: Some(Effect::Pause),
    };
    assert_eq!(person.react("shift"), pause);
    person.press("insert+x", "Headland. Launcher. Notes, 1 of 4.");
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

    // Help over a place, and the place under it.
    person.react("f1");
    person.react("f1");
    person
        .press("down", "Keys everywhere, 2 of 5")
        .press(
            "enter",
            "Keys everywhere. Command key, Insert, or Caps Lock, 1 of 14.",
        )
        .press("down", "Stop speaking, Control, 2 of 14");
    let mut back = session(Settings::default());
    back.restore(&person.session.save());
    assert_eq!(
        back.arrive(),
        "Keys everywhere. Stop speaking, Control, 2 of 14."
    );
    assert_eq!(back.save(), person.session.save());
    person
        .press("escape", "Help. Keys everywhere, 2 of 5.")
        .press("escape", "Settings. Speech volume, 50 percent, 2 of 7.");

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

/// In the middle of a change of the speech volume, from 50 percent.
fn trying_a_volume() -> Person {
    let mut person = Person::at_the_launcher();
    for keys in ["down", "enter", "down", "enter"] {
        person.react(keys);
    }
    person.press("left", "45 percent");
    person
}

#[test]
fn speech_can_be_restored_in_keyboard_help() {
    let mut person = trying_a_volume();
    person
        .press("insert+1", LEARN)
        .press("down", "Down. Not used here. In a list: Next item.");
    let words = "Command Control R. Undo speech changes. Speech restored.";
    assert_eq!(person.react("insert+control+r").say.as_deref(), Some(words));
    assert_eq!(person.session.manner().volume, 50);
    person
        .press("down", "Down. Next item.")
        .press("insert+1", "Keyboard help off")
        .press("insert+x", "Keyboard help off");
}

#[test]
fn a_change_that_ended_in_help_cannot_be_kept() {
    for (row, name) in ["Lower", "Higher", "Keep", "Go back"].iter().enumerate() {
        let mut person = trying_a_volume();
        for keys in ["f1", "f1", "down", "down", "enter"] {
            person.react(keys);
        }
        (0..row).for_each(|_| _ = person.react("down"));
        let words = person.session.last_words();
        assert!(words.contains(name), "{words}");
        person.session.give_up_change();
        person.press(
            "enter",
            "You are not changing this value any more. Settings. \
             Speech volume, 50 percent, 2 of 7.",
        );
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
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4. Screen off.");

    turn(&mut person, true);
    assert_eq!(
        person.session.screen_turned(true, false),
        "The screen could not be turned on."
    );
    // Whether it is off is not clear until the next answer.
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4.");
    assert_eq!(person.session.screen_turned(false, true), "Screen off");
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
    person.press(
        "insert+tab",
        "Launcher, list. Notes, 1 of 4. The screen could not be turned off.",
    );
    // It can still get there by itself.
    assert_eq!(person.session.screen_turned(false, true), "Screen off");
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4. Screen off.");
    // The other consoles are always shown.
    person.react("control+alt+f2");
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4.");
    person.session.screen_turned(false, true);
    person.session.came_back();
    person.press("insert+tab", "Launcher, list. Notes, 1 of 4.");
    person.session.screen_turned(false, false);
    turn(&mut person, true);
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
