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
    complained: bool,
    /// The sound device that the note names, while there is one.
    device: Option<String>,
    device_dropped: bool,
    /// Whether the note about a failed voice may still be there.
    voice_note: bool,
}

const SHUTTING_DOWN: &str = "shutting down\n";

impl Saved {
    /// `folder` is where the file goes. Without one nothing is remembered.
    pub fn new(folder: Option<&Path>) -> Self {
        Self {
            path: folder.map(|folder| folder.join("position")),
            last: None,
            complained: false,
            device: None,
            device_dropped: false,
            voice_note: true,
        }
    }

    /// To be called when speech has failed for good in this run. Answers
    /// whether it is the first time since words were heard.
    pub fn voice_failure(&self) -> impl Fn() -> bool + Send + 'static {
        let note = self.voice_note();
        move || {
            let Some(note) = &note else { return true };
            let first = !note.exists();
            let _ = std::fs::write(note, "");
            first
        }
    }

    /// Words were heard.
    pub fn voice_works(&mut self) {
        if std::mem::take(&mut self.voice_note)
            && let Some(path) = self.voice_note()
        {
            let _ = std::fs::remove_file(path);
        }
    }

    fn voice_note(&self) -> Option<PathBuf> {
        self.path.as_ref().map(|path| path.with_file_name("voice"))
    }

    /// Notes which device the shell is about to use. A call to a device can
    /// hang, and then only a new start helps. The note must be there by then,
    /// so that the new start does not do the same again.
    pub fn begin_device(&mut self, name: &str) {
        self.device = Some(name.into());
        if let Some(path) = self.device_note() {
            let _ = std::fs::write(path, name);
        }
    }

    /// The device plays.
    pub fn end_device(&mut self) {
        if self.device.take().is_some()
            && let Some(path) = self.device_note()
        {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Whether the last run ended while it waited for this device. If so, the
    /// caller has to use another one.
    pub fn did_hang(&mut self, device: &str) -> bool {
        let note = self.device_note().and_then(|path| {
            let note = std::fs::read_to_string(&path).ok();
            let _ = std::fs::remove_file(path);
            note
        });
        self.device_dropped = note.as_deref() == Some(device);
        self.device_dropped
    }

    /// Whether `did_hang` said so.
    pub fn is_device_dropped(&self) -> bool {
        self.device_dropped
    }

    fn device_note(&self) -> Option<PathBuf> {
        self.path.as_ref().map(|path| path.with_file_name("device"))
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
        let Some(path) = &self.path else { return };
        if self.last.as_deref() == Some(text) {
            return;
        }
        self.last = None;
        match std::fs::write(path, text) {
            Ok(()) => self.last = Some(text.into()),
            // The shell tries again twice a second. One line is enough.
            Err(error) if !self.complained => {
                eprintln!("cannot remember the position: {error}");
                self.complained = true;
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use headland_speech::fake::TempFolder;

    #[test]
    fn tells_the_first_failure_of_speech_from_the_next_ones() {
        let folder = TempFolder::new();
        for _ in 0..2 {
            assert!(Saved::new(Some(&folder)).voice_failure()());
            assert!(!Saved::new(Some(&folder)).voice_failure()());
            assert!(!Saved::new(Some(&folder)).voice_failure()());
            Saved::new(Some(&folder)).voice_works();
        }
        assert!(Saved::new(None).voice_failure()());
    }

    #[test]
    fn tries_again_after_it_could_not_write() {
        let outer = TempFolder::new();
        let folder = outer.join("not yet there");
        let mut saved = Saved::new(Some(&folder));
        saved.keep("here", false);
        std::fs::create_dir(&folder).unwrap();
        saved.keep("here", false);
        assert_eq!(saved.take(), Start::AfterFailure("here".into()));
    }
}
