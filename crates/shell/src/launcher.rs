//! The launcher and the places it leads to.

use headland_structure::{App, Content, Control, Field, Item, Next, Place};

pub struct Launcher;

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
        Next::Open(match id {
            "notes" => Box::new(NotBuilt("Notes")),
            "settings" => Box::new(NotBuilt("Settings")),
            "help" => Box::new(NotBuilt("Help")),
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
