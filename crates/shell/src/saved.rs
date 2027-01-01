//! What the shell remembers from one start to the next.
//!
//! The file is in memory, so it is gone once the computer is off. systemd's
//! after-shell script removes it when the shell ends as planned.

use std::path::{Path, PathBuf};

/// Why the shell is starting.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    /// The computer started, or someone restarted the shell on purpose.
    Fresh,
    /// The shell failed, and was at this position.
    AfterFailure(String),
    /// The computer was told to shut down, and is still on.
    AfterFailedShutDown(String),
}

pub struct Saved {
    path: Option<PathBuf>,
    last: String,
}

const SHUTTING_DOWN: &str = "shutting down\n";

impl Saved {
    /// `folder` is where the file goes. Without one nothing is remembered.
    pub fn new(folder: Option<&Path>) -> Self {
        Self {
            path: folder.map(|folder| folder.join("position")),
            last: String::new(),
        }
    }

    /// Reads the file and empties it until the next `keep`: if going back to
    /// that position is what fails, the next start is at the launcher.
    pub fn take(&mut self) -> Start {
        let Some(path) = &self.path else {
            return Start::Fresh;
        };
        let saved = std::fs::read_to_string(path).ok();
        self.write("");
        match saved {
            None => Start::Fresh,
            Some(saved) => match saved.strip_prefix(SHUTTING_DOWN) {
                Some(position) => Start::AfterFailedShutDown(position.into()),
                None => Start::AfterFailure(saved),
            },
        }
    }

    pub fn keep(&mut self, position: &str) {
        if position != self.last {
            self.write(position);
        }
    }

    /// Notes that the shell ends because the computer should go off.
    pub fn shutting_down(&mut self, position: &str) {
        self.write(&format!("{SHUTTING_DOWN}{position}"));
    }

    fn write(&mut self, text: &str) {
        if let Some(path) = &self.path
            && let Err(error) = std::fs::write(path, text)
        {
            eprintln!("cannot remember the position: {error}");
        }
        self.last = text.into();
    }
}
