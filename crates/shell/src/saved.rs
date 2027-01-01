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
    /// What is in the file, as far as known.
    last: Option<String>,
}

const SHUTTING_DOWN: &str = "shutting down\n";

impl Saved {
    /// `folder` is where the file goes. Without one nothing is remembered.
    pub fn new(folder: Option<&Path>) -> Self {
        Self {
            path: folder.map(|folder| folder.join("position")),
            last: None,
        }
    }

    /// Reads the file and takes the position out of it until the next `keep`:
    /// if going back there is what fails, the next start is at the launcher.
    /// That shutting down failed stays in it.
    pub fn take(&mut self) -> Start {
        let Some(path) = &self.path else {
            return Start::Fresh;
        };
        let saved = std::fs::read_to_string(path).ok();
        let (start, rest) = match saved {
            None => (Start::Fresh, ""),
            Some(saved) => match saved.strip_prefix(SHUTTING_DOWN) {
                Some(position) => (Start::AfterFailedShutDown(position.into()), SHUTTING_DOWN),
                None => (Start::AfterFailure(saved), ""),
            },
        };
        self.write(rest);
        start
    }

    /// `shutting_down` is whether the shell ends because the computer should go
    /// off, or the person does not know yet that this failed.
    pub fn keep(&mut self, position: &str, shutting_down: bool) {
        let mark = if shutting_down { SHUTTING_DOWN } else { "" };
        self.write(&format!("{mark}{position}"));
    }

    fn write(&mut self, text: &str) {
        if self.last.as_deref() != Some(text)
            && let Some(path) = &self.path
            && let Err(error) = std::fs::write(path, text)
        {
            eprintln!("cannot remember the position: {error}");
        }
        self.last = Some(text.into());
    }
}
