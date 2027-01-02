//! Press these keys, expect these exact spoken words.
//!
//! These tests stop at the words. `shell.rs` tests what then happens to them.

use headland_shell::keys::Keyboard;
use headland_shell::launcher::Launcher;
use headland_shell::session::{Effect, Reaction, Session};

struct Person {
    keyboard: Keyboard,
    session: Session,
}

/// Linux key codes, as a keyboard sends them.
fn code(key: &str) -> u16 {
    match key {
        "escape" => 1,
        "1" => 2,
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
        "end" => 107,
        "down" => 108,
        "insert" => 110,
        other => panic!("no key code for {other}"),
    }
}

impl Person {
    fn at_the_launcher() -> Self {
        let mut session = Session::new(Box::new(Launcher), 1);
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
        .press("down", "Settings, 2 of 4")
        .press("enter", &format!("Settings. {words}"))
        .press("escape", "Launcher. Settings, 2 of 4.")
        .press("down", "Help, 3 of 4")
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
    assert_eq!(person.session.rate(), 100);
    for rate in (125..=450).step_by(25) {
        person.press("insert+control+up", &format!("{rate} words a minute"));
    }
    person.press("insert+control+up", "Fastest. 450 words a minute.");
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
        let mut session = Session::new(Box::new(Launcher), 1);
        session.restore(saved);
        (session.greeting_after_failure(), session.rate())
    };
    let words = "This is not built yet. Press Escape to go back.";

    let mut person = Person::at_the_launcher();
    person
        .press("insert+control+up", "200 words a minute")
        .press("down", "Settings, 2 of 4");
    assert_eq!(
        after_failure(&person.session.save()),
        (
            "Headland restarted. Launcher. Settings, 2 of 4.".into(),
            200
        )
    );
    person.press("enter", &format!("Settings. {words}"));
    assert_eq!(
        after_failure(&person.session.save()).0,
        format!("Headland restarted. Settings. {words}")
    );

    // A question starts again on the answer that does nothing.
    person
        .press("escape", "Launcher. Settings, 2 of 4.")
        .press("end", "Shut down, 4 of 4")
        .press("enter", "Shut down the computer? No, 1 of 2.")
        .press("down", "Yes, 2 of 2");
    assert_eq!(
        after_failure(&person.session.save()).0,
        "Headland restarted. Shut down the computer? No, 1 of 2."
    );

    // A damaged or outdated record leads as far as it still makes sense.
    let launcher = "Headland restarted. Launcher. Notes, 1 of 4.";
    let notes = format!("Headland restarted. Notes. {words}");
    for (damaged, expected) in [
        ("", launcher),
        ("fast", launcher),
        ("9999\nmail", launcher),
        ("175\nmail\nx", launcher),
        ("175\nnotes\nx\ny", &notes),
    ] {
        assert_eq!(after_failure(damaged), (expected.into(), 175), "{damaged}");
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
