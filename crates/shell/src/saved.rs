//! What the shell remembers from one start to the next.
//!
//! The files are in memory, so they are gone once the computer is off. systemd's
//! after-shell script removes them when the shell ends as planned.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::settings;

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
    /// Whether the note about the voice is there.
    voice_note: bool,
}

const SHUTTING_DOWN: &str = "shutting down\n";

/// What the note about the voice can say: that the person was told of a
/// failure, and that a run has begun and nobody has heard a word of it yet.
const SAID: &str = "said\n";
const TRYING: &str = "trying\n";

/// How to tell the person that there is no voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The first time since words were heard.
    First,
    /// They were told, and it goes on.
    Again,
}

fn failure_after(note: &str) -> Failure {
    if note.starts_with(SAID) {
        Failure::Again
    } else {
        Failure::First
    }
}

fn read(path: &Path) -> Option<String> {
    String::from_utf8(settings::read(path).ok()?).ok()
}

/// Without waiting, in case it is something else than a file.
fn write(path: &Path, text: &str) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?
        .write_all(text.as_bytes())
}

impl Saved {
    /// `folder` is where the file goes. Without one nothing is remembered.
    pub fn new(folder: Option<&Path>) -> Self {
        Self {
            path: folder.map(|folder| folder.join("position")),
            last: None,
            complained: false,
            device: None,
            device_dropped: false,
            voice_note: false,
        }
    }

    /// Notes that the voice is about to load. A damaged one can end the whole
    /// shell before anyone hears a word, and then only the next start can say
    /// so. If that happened, this answers how to say it.
    pub fn begin_voice(&mut self) -> Option<Failure> {
        let path = self.voice_note()?;
        self.voice_note = true;
        let note = read(&path).unwrap_or_default();
        let said = if note.starts_with(SAID) { SAID } else { "" };
        let _ = write(&path, &format!("{said}{TRYING}"));
        note.ends_with(TRYING).then(|| failure_after(&note))
    }

    /// How to say that this run has no voice left.
    pub fn voice_failure(&self) -> impl Fn() -> Failure + Send + 'static {
        let path = self.voice_note();
        move || {
            let note = path.as_ref().and_then(|path| read(path));
            failure_after(&note.unwrap_or_default())
        }
    }

    /// To be called once the person has heard of the failure. `goes_on` is
    /// whether this run still tries its voice.
    pub fn failure_was_heard(&self, goes_on: bool) -> impl Fn() + Clone + Send + 'static {
        let path = self.voice_note();
        move || {
            if let Some(path) = &path {
                let trying = if goes_on { TRYING } else { "" };
                let _ = write(path, &format!("{SAID}{trying}"));
            }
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
            let _ = write(&path, name);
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
            let note = read(&path);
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
        let saved = read(path);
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

    /// Whether the person wanted the screen on when the shell failed. If that
    /// cannot be read it counts as off: what was on it may be private. At any
    /// other start it is `usual`, and that is then what the next failure comes
    /// back to. Has to come before `take`.
    pub fn screen(&mut self, usual: bool) -> bool {
        let path = self.path.as_ref().map(|path| path.with_file_name("screen"));
        let saved = path.and_then(|path| read(&path));
        // The position is there from the first moment of a run to its planned end.
        let has_failed = self.path.as_ref().is_some_and(|path| path.exists());
        let on = saved.map_or(usual && !has_failed, |saved| saved == "on");
        self.keep_screen(on);
        on
    }

    pub fn keep_screen(&mut self, on: bool) {
        let Some(path) = &self.path else { return };
        let text = if on { "on" } else { "off" };
        let path = path.with_file_name("screen");
        // First, because an old note is worse than none.
        let _ = std::fs::remove_file(&path);
        if let Err(error) = write(&path, text) {
            eprintln!("cannot remember the screen: {error}");
        }
    }

    fn write(&mut self, text: &str) {
        let Some(path) = &self.path else { return };
        if self.last.as_deref() == Some(text) {
            return;
        }
        self.last = None;
        match write(path, text) {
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
        use Failure::{Again, First};
        let folder = TempFolder::new();
        let start = || {
            let mut saved = Saved::new(Some(&folder));
            (saved.begin_voice(), saved)
        };
        for _ in 0..2 {
            // These runs could say so themselves.
            for failure in [First, Again, Again] {
                let (at_start, saved) = start();
                assert_eq!(at_start, None);
                // It is not heard at the first try.
                for _ in 0..2 {
                    assert_eq!(saved.voice_failure()(), failure);
                }
                saved.failure_was_heard(false)();
            }
            let (at_start, mut saved) = start();
            assert_eq!(at_start, None);
            saved.voice_works();
        }
        // And these could not, so the next one does it at its start.
        assert_eq!(start().0, None);
        assert_eq!(start().0, Some(First));
        // There was no sound device then.
        let (at_start, saved) = start();
        assert_eq!(at_start, Some(First));
        saved.failure_was_heard(true)();
        assert_eq!(start().0, Some(Again));
        let (at_start, saved) = start();
        assert_eq!(at_start, Some(Again));
        assert_eq!(saved.voice_failure()(), Again);
        saved.failure_was_heard(false)();
        let (at_start, mut saved) = start();
        assert_eq!(at_start, None);
        saved.voice_works();
        assert_eq!(start().0, None);

        let mut nowhere = Saved::new(None);
        assert_eq!(nowhere.begin_voice(), None);
        assert_eq!(nowhere.voice_failure()(), First);
    }

    #[test]
    fn nothing_in_the_folder_can_hold_up_the_start() {
        let folder = TempFolder::new();
        for name in ["position", "device", "voice", "screen"] {
            let mut pipe = std::process::Command::new("mkfifo");
            assert!(pipe.arg(folder.join(name)).status().unwrap().success());
        }
        let (send, done) = std::sync::mpsc::channel();
        let path = folder.to_path_buf();
        std::thread::spawn(move || {
            let mut saved = Saved::new(Some(&path));
            saved.did_hang("plughw:0,0");
            saved.begin_device("plughw:0,0");
            assert_eq!(saved.begin_voice(), None);
            saved.screen(true);
            saved.take();
            saved.keep("here", false);
            send.send(()).unwrap();
        });
        let waited = done.recv_timeout(std::time::Duration::from_secs(5));
        assert!(waited.is_ok(), "the start waits");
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
