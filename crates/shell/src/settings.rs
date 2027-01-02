//! What the person has chosen, and the file that keeps it.
//!
//! The file is text with one `name=value` a line. Each setting stands alone: a
//! value that is missing or makes no sense means the normal one for that
//! setting and for no other. Names that this version does not know are kept,
//! so that going back to an older version loses nothing.
//!
//! A computer can lose its power at any moment. So the file is written under
//! another name, flushed to the disk and then renamed over the old one. Either
//! the old file or the new one is there, and never half of one.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};

use headland_speech::alsa::AlsaSound;

/// The numbers a setting can have.
#[derive(Debug)]
pub struct Range {
    pub lowest: u32,
    pub highest: u32,
    pub step: u32,
    pub normal: u32,
}

/// Words a minute.
pub const RATE: Range = Range {
    lowest: 100,
    highest: 900,
    step: 25,
    normal: 175,
};

/// Percent of the loudest. There is no zero, because that would be silence.
pub const VOLUME: Range = Range {
    lowest: 5,
    highest: 100,
    step: 5,
    normal: 50,
};

/// From the lowest voice to the highest.
pub const PITCH: Range = Range {
    lowest: 0,
    highest: 100,
    step: 5,
    normal: 50,
};

/// Which punctuation is read out in text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Punctuation {
    None,
    #[default]
    Some,
    Most,
    All,
}

/// What is said while the person types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TypingEcho {
    Off,
    #[default]
    Characters,
    Words,
    CharactersAndWords,
}

impl Punctuation {
    pub const ALL: [(Self, &str); 4] = [
        (Self::None, "none"),
        (Self::Some, "some"),
        (Self::Most, "most"),
        (Self::All, "all"),
    ];
}

impl TypingEcho {
    pub const ALL: [(Self, &str); 4] = [
        (Self::Off, "off"),
        (Self::Characters, "characters"),
        (Self::Words, "words"),
        (Self::CharactersAndWords, "characters and words"),
    ];
}

pub const SWITCH: [(bool, &str); 2] = [(true, "on"), (false, "off")];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub rate: u32,
    pub volume: u32,
    pub pitch: u32,
    pub punctuation: Punctuation,
    pub typing_echo: TypingEcho,
    /// The name of an ALSA device. Without one, the computer's own setting
    /// counts.
    pub sound_device: Option<String>,
    /// The device on which the person last said that they hear the words. With
    /// any other one the shell asks.
    pub heard_device: Option<String>,
    /// Whether the screen is on when the computer starts.
    pub screen_at_startup: bool,
    /// Lines with names that this version does not know.
    unknown: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            rate: RATE.normal,
            volume: VOLUME.normal,
            pitch: PITCH.normal,
            punctuation: Punctuation::default(),
            typing_echo: TypingEcho::default(),
            sound_device: None,
            heard_device: None,
            screen_at_startup: true,
            unknown: Vec::new(),
        }
    }
}

const FILE: &str = "settings";
const NEW_FILE: &str = "settings.new";

/// More than this is not a settings file, and reading it would take time that
/// the first words need.
const LARGEST: u64 = 64 * 1024;

impl Settings {
    /// Reads the file in `folder`. Whatever is wrong with it, there are always
    /// settings to speak with.
    pub fn load(folder: Option<&Path>) -> Self {
        let Some(folder) = folder else {
            return Self::default();
        };
        let bytes = read(&folder.join(FILE)).unwrap_or_else(|error| {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("cannot read the settings: {error}");
            }
            Vec::new()
        });
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Self {
        let mut settings = Self::default();
        for line in bytes.split(|byte| *byte == b'\n') {
            if let Ok(line) = str::from_utf8(line)
                && let Some((name, value)) = line.split_once('=')
            {
                settings.set(name, value, line);
            }
        }
        settings
    }

    fn set(&mut self, name: &str, value: &str, line: &str) {
        match name {
            "rate" => put(&mut self.rate, RATE.read(value)),
            "volume" => put(&mut self.volume, VOLUME.read(value)),
            "pitch" => put(&mut self.pitch, PITCH.read(value)),
            "punctuation" => put(&mut self.punctuation, find(&Punctuation::ALL, value)),
            "typing_echo" => put(&mut self.typing_echo, find(&TypingEcho::ALL, value)),
            "sound_device" | "heard_device" => {
                if AlsaSound::check_name(value).is_ok() {
                    let is_chosen = name == "sound_device";
                    let device = if is_chosen {
                        &mut self.sound_device
                    } else {
                        &mut self.heard_device
                    };
                    *device = Some(value.into());
                }
            }
            "screen_at_startup" => put(&mut self.screen_at_startup, find(&SWITCH, value)),
            _ if name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') && !name.is_empty() => {
                self.unknown.push(line.into());
            }
            // Damage, and not a name.
            _ => {}
        }
    }

    fn to_text(&self) -> String {
        let mut text = format!(
            "rate={}\nvolume={}\npitch={}\npunctuation={}\ntyping_echo={}\nscreen_at_startup={}\n",
            self.rate,
            self.volume,
            self.pitch,
            word(&Punctuation::ALL, self.punctuation),
            word(&TypingEcho::ALL, self.typing_echo),
            word(&SWITCH, self.screen_at_startup),
        );
        for (name, device) in [
            ("sound_device", &self.sound_device),
            ("heard_device", &self.heard_device),
        ] {
            if let Some(device) = device {
                text += &format!("{name}={device}\n");
            }
        }
        for line in &self.unknown {
            text += line;
            text.push('\n');
        }
        text
    }
}

impl Range {
    fn read(&self, value: &str) -> Option<u32> {
        let number = value.parse().ok()?;
        (self.lowest..=self.highest)
            .contains(&number)
            .then_some(number)
    }
}

fn put<T>(setting: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *setting = value;
    }
}

fn find<T: Copy>(all: &[(T, &str)], value: &str) -> Option<T> {
    all.iter()
        .find(|(_, word)| *word == value)
        .map(|(one, _)| *one)
}

/// The word for one of a few values, for the file and for the person.
pub fn word<T: Copy + PartialEq>(all: &[(T, &'static str)], value: T) -> &'static str {
    all.iter()
        .find(|(one, _)| *one == value)
        .map_or("", |(_, word)| word)
}

/// Reads a small file, without waiting in case it is something else than a file.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?
        .take(LARGEST)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Writes the settings on a thread of its own, because a disk can take long.
pub struct Keeper {
    folder: Option<PathBuf>,
    on_result: Option<Box<dyn FnMut(bool) + Send>>,
    writer: Option<(Sender<String>, JoinHandle<bool>)>,
}

impl Keeper {
    /// Without a folder nothing is kept. `on_result` is called each time the
    /// settings were written, with whether that worked.
    pub fn new(folder: Option<&Path>, on_result: impl FnMut(bool) + Send + 'static) -> Self {
        Self {
            folder: folder.map(Path::to_path_buf),
            on_result: Some(Box::new(on_result)),
            writer: None,
        }
    }

    /// Returns at once.
    pub fn save(&mut self, settings: &Settings) {
        // The thread starts with the first change. Most starts have none.
        if let Some(folder) = self.folder.take()
            && let Some(on_result) = self.on_result.take()
        {
            let (sender, texts) = channel();
            let writer = thread::spawn(move || write_all(&folder, &texts, on_result));
            self.writer = Some((sender, writer));
        }
        if let Some((sender, _)) = &self.writer {
            // The thread ends only by a panic, and that ends the whole process.
            let _ = sender.send(settings.to_text());
        }
    }

    /// Nothing can be saved after this. If there was anything to save, the
    /// thread ends once it is done, with whether the last settings are on the
    /// disk.
    pub fn finish(&mut self) -> Option<JoinHandle<bool>> {
        self.folder = None;
        self.writer.take().map(|(_, writer)| writer)
    }
}

/// Answers whether the last text was written.
fn write_all(folder: &Path, texts: &Receiver<String>, mut on_result: impl FnMut(bool)) -> bool {
    let mut worked = true;
    while let Ok(mut text) = texts.recv() {
        // Only the newest counts, if several came while the disk was busy.
        while let Ok(newer) = texts.try_recv() {
            text = newer;
        }
        let result = write(folder, &text);
        if let Err(error) = &result {
            eprintln!("cannot save the settings: {error}");
        }
        worked = result.is_ok();
        on_result(worked);
    }
    worked
}

fn write(folder: &Path, text: &str) -> io::Result<()> {
    let new = folder.join(NEW_FILE);
    let mut file = File::create(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&new, folder.join(FILE))?;
    // The new name is on the disk only once the folder is.
    File::open(folder)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use headland_speech::fake::TempFolder;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn finish(keeper: &mut Keeper) -> bool {
        keeper.finish().unwrap().join().unwrap()
    }

    fn save(folder: &Path, settings: &Settings) {
        let mut keeper = Keeper::new(Some(folder), |worked| assert!(worked));
        keeper.save(settings);
        assert!(finish(&mut keeper));
    }

    #[test]
    fn come_back_as_they_were() {
        let folder = TempFolder::new();
        let settings = Settings {
            rate: 300,
            volume: 5,
            pitch: 0,
            punctuation: Punctuation::All,
            typing_echo: TypingEcho::CharactersAndWords,
            sound_device: Some("plughw:PCH,3".into()),
            heard_device: Some("plughw:0,3".into()),
            screen_at_startup: false,
            unknown: vec!["voice=anna".into()],
        };
        save(&folder, &settings);
        assert_eq!(Settings::load(Some(&folder)), settings);
        save(&folder, &Settings::default());
        assert_eq!(Settings::load(Some(&folder)), Settings::default());
    }

    #[test]
    fn a_missing_file_means_the_normal_values() {
        let folder = TempFolder::new();
        assert_eq!(Settings::load(Some(&folder)), Settings::default());
        assert_eq!(Settings::load(None), Settings::default());
        assert!(Settings::default().screen_at_startup);
        // A folder in place of the file is no reason to fall silent either.
        std::fs::create_dir(folder.join(FILE)).unwrap();
        assert_eq!(Settings::load(Some(&folder)), Settings::default());
    }

    #[test]
    fn damage_to_one_setting_leaves_the_others() {
        let normal = Settings::default();
        for damaged in [
            "rate=",
            "rate=fast",
            "rate=99",
            "rate=901",
            "rate=-175",
            "rate=99999999999",
            "volume=0",
            "volume=101",
            "pitch=101",
            "punctuation=Some",
            "typing_echo=on",
            "sound_device=",
            "sound_device=null",
            "sound_device=hw:0,0",
            "heard_device=null",
            "screen_at_startup=no",
            "screen_at_startup",
            "=5",
            "\0\0\0\0=1",
            "",
        ] {
            let text = format!("{damaged}\npunctuation=most");
            let expected = Settings {
                punctuation: Punctuation::Most,
                ..normal.clone()
            };
            assert_eq!(Settings::parse(text.as_bytes()), expected, "{damaged}");
        }
        assert_eq!(Settings::parse(b"pitch=\xff\nrate=200\n").rate, 200);
        assert_eq!(Settings::parse(&[0; 4096]), normal);
    }

    #[test]
    fn keeps_names_it_does_not_know() {
        let settings = Settings::parse(b"braille_table=en-ueb\nrate=200\nvoice=\n");
        assert_eq!(settings.rate, 200);
        let text = settings.to_text();
        assert!(text.contains("\nbraille_table=en-ueb\n") && text.ends_with("\nvoice=\n"));
    }

    #[test]
    fn a_save_that_was_cut_off_changes_nothing() {
        let folder = TempFolder::new();
        let settings = Settings {
            rate: 300,
            ..Settings::default()
        };
        save(&folder, &settings);
        std::fs::write(folder.join(NEW_FILE), "rate=1").unwrap();
        assert_eq!(Settings::load(Some(&folder)), settings);
        save(&folder, &Settings::default());
        assert_eq!(Settings::load(Some(&folder)).rate, RATE.normal);
    }

    #[test]
    fn the_newest_of_many_is_kept() {
        let folder = TempFolder::new();
        let mut keeper = Keeper::new(Some(&folder), |worked| assert!(worked));
        let mut settings = Settings::default();
        for rate in (RATE.lowest..=RATE.highest).step_by(RATE.step as usize) {
            settings.rate = rate;
            keeper.save(&settings);
        }
        assert!(finish(&mut keeper));
        assert_eq!(Settings::load(Some(&folder)).rate, RATE.highest);
    }

    #[test]
    fn says_that_it_could_not_save() {
        let folder = TempFolder::new();
        let failures = Arc::new(AtomicU32::new(0));
        let count = failures.clone();
        let mut keeper = Keeper::new(Some(&folder.join("not there")), move |worked| {
            assert!(!worked);
            count.fetch_add(1, Ordering::SeqCst);
        });
        keeper.save(&Settings::default());
        assert!(!finish(&mut keeper));
        assert_eq!(failures.load(Ordering::SeqCst), 1);
    }
}
