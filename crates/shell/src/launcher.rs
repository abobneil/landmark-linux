//! The launcher and the places it leads to.

use std::cell::RefCell;
use std::rc::Rc;

use headland_structure::{App, Content, Control, Field, Item, Next, Place};

use crate::commands::Action;
use crate::preferences::Preferences;

/// The settings, for the shell and for the place that shows them.
pub type Shared = Rc<RefCell<Preferences>>;

pub struct Launcher {
    pub preferences: Shared,
}

impl App for Launcher {
    fn place(&self) -> Place {
        let item = |id: &str, name: &str, enter: &str| Item {
            id: id.into(),
            name: name.into(),
            enter: enter.into(),
        };
        Place {
            name: "Launcher".into(),
            content: Content::List(vec![
                item("notes", "Notes", "open Notes"),
                item("settings", "Settings", "open Settings"),
                item("help", "Help", "open Help"),
                item("shut-down", "Shut down", "choose whether to shut down"),
            ]),
        }
    }

    fn choose(&mut self, id: &str) -> Next {
        if id == "settings" {
            self.preferences.borrow_mut().look_for_devices();
        }
        Next::Open(match id {
            "notes" => Box::new(NotBuilt("Notes")),
            "settings" => Box::new(SettingsList(self.preferences.clone())),
            "help" => return Next::Command(Action::Help.command().name.into()),
            _ => Box::new(ShutDown),
        })
    }
}

/// Stands where an app will be.
struct NotBuilt(&'static str);

impl App for NotBuilt {
    fn place(&self) -> Place {
        Place {
            name: self.0.into(),
            content: Content::Document(vec![
                "This is not built yet. Press Escape to go back.".into(),
            ]),
        }
    }

    fn choose(&mut self, _id: &str) -> Next {
        Next::Back
    }
}

struct SettingsList(Shared);

impl App for SettingsList {
    fn place(&self) -> Place {
        let row = |(id, name): (&str, String)| Item {
            id: id.into(),
            name,
            enter: "change it".into(),
        };
        Place {
            name: "Settings".into(),
            content: Content::List(self.0.borrow().rows().map(row).collect()),
        }
    }

    fn choose(&mut self, _id: &str) -> Next {
        Next::Change
    }
}

struct ShutDown;

impl App for ShutDown {
    fn place(&self) -> Place {
        let answer = |id: &str, label: &str, enter: &str| Field {
            id: id.into(),
            label: label.into(),
            control: Control::Answer {
                enter: enter.into(),
            },
        };
        Place {
            name: "Shut down the computer?".into(),
            content: Content::Form(vec![
                answer("no", "No", "go back without shutting down"),
                answer("yes", "Yes", "shut down the computer"),
            ]),
        }
    }

    fn choose(&mut self, id: &str) -> Next {
        // Only the exact answer shuts down. Anything unexpected does nothing.
        if id == "yes" {
            Next::ShutDown
        } else {
            Next::Back
        }
    }
}
