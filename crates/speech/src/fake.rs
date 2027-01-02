//! A voice, a sound device and a folder for tests.

use std::collections::VecDeque;
use std::ops::{ControlFlow, Deref};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::alsa::SoundDevice;
use crate::{LoadVoice, Manner, NoSound, Part, SAMPLE_RATE, Sound, Voice};

/// A new folder that nobody else can use. It is there as long as this is.
pub struct TempFolder(PathBuf);

impl TempFolder {
    #[expect(clippy::new_without_default, reason = "it makes a folder")]
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("headland-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        // Fails if there is anything of that name.
        let made = std::fs::DirBuilder::new().mode(0o700).create(&path);
        made.expect("no folder for the test");
        Self(path)
    }
}

impl Deref for TempFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fake voice makes this many samples for each letter.
pub const LETTER: usize = SAMPLE_RATE as usize / 200;

/// "Speaks" each byte as one value, after some silence.
pub struct FakeVoice;

impl FakeVoice {
    /// The voice fails on this text.
    pub const FAILS: &str = "(fails)";
    /// The voice says it spoke this text, but makes no sound.
    pub const MUTE: &str = "(mute)";
    /// The voice never comes back from this text.
    pub const HANGS: &str = "(hangs)";

    pub fn load() -> LoadVoice {
        Box::new(|| Ok(Box::new(Self)))
    }
}

impl Voice for FakeVoice {
    fn speak(
        &mut self,
        text: &str,
        _manner: Manner,
        out: &mut dyn FnMut(Part) -> ControlFlow<()>,
    ) -> Result<(), String> {
        let mut word = text.len();
        if out(Part::Samples(&[0; LETTER * 2])).is_break() || text == Self::MUTE {
            return Ok(());
        }
        if text == Self::HANGS {
            loop {
                thread::park();
            }
        }
        if text == Self::FAILS {
            return Err("the fake voice fails".into());
        }
        for (index, byte) in text.bytes().enumerate() {
            // A word begins after each space.
            let before = &text.as_bytes()[..index];
            let start = before
                .iter()
                .rposition(|b| *b == b' ')
                .map_or(0, |space| space + 1);
            if start != word {
                word = start;
                let _ = out(Part::Word(word));
            }
            if out(Part::Samples(&[i16::from(byte) * 100; LETTER])).is_break() {
                break;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Playing,
    /// Takes samples, however many, but plays none.
    Stalled,
    /// Takes samples, but cannot say how many it has played.
    Unsure,
    RunsDry,
    /// Runs dry each time it has taken this many pieces of words.
    RunsDryAfter(usize),
    /// The same, but it is gone for a moment.
    GoneAfter(usize),
    Absent,
    Broken,
    /// Never comes back from a call.
    Hung,
}

/// Two devices to choose from, and one that is gone when it is used, unless it
/// is plugged in.
pub fn devices() -> Vec<SoundDevice> {
    let device = |number: u32, name: &str, words: &str| SoundDevice {
        name: name.into(),
        numbered: format!("plughw:0,{number}"),
        words: words.into(),
    };
    vec![
        device(0, FakeSound::USUAL, "Speakers or headphones"),
        device(3, FakeSound::OTHER, "Screen"),
        device(7, FakeSound::MISSING, "Jabra Link 380"),
    ]
}

/// A device that holds some samples before they are heard, like a real one.
#[derive(Clone)]
pub struct FakeSound {
    state: Arc<Mutex<State>>,
}

struct State {
    device: Device,
    name: String,
    /// The names of devices that are not there for now.
    unplugged: Vec<String>,
    buffer: VecDeque<i16>,
    heard: Vec<i16>,
    /// How many pieces of words it has taken since it opened.
    words: usize,
    /// How many more pieces to take before holding.
    hold_after: Option<usize>,
    /// Whether the words have come from which on the pieces count.
    counting: bool,
    holding: bool,
}

const CAPACITY: usize = LETTER * 10;

/// While this exists, the device waits in the middle of some words.
pub struct Hold(FakeSound);

impl Hold {
    /// Returns once the device is holding.
    pub fn wait(&self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.0.lock().holding {
            assert!(Instant::now() < deadline, "the device got no words");
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.hold_after = None;
        state.counting = false;
        state.holding = false;
    }
}

impl FakeSound {
    pub fn new(device: Device) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                device,
                name: String::new(),
                unplugged: vec![Self::MISSING.into()],
                buffer: VecDeque::new(),
                heard: Vec::new(),
                words: 0,
                hold_after: None,
                counting: false,
                holding: false,
            })),
        }
    }

    pub fn set(&self, device: Device) {
        self.lock().device = device;
    }

    pub fn unplug(&self, name: &str) {
        self.lock().unplugged.push(name.into());
    }

    pub fn plug_in(&self, name: &str) {
        self.lock().unplugged.retain(|other| other != name);
    }

    pub const USUAL: &str = "plughw:Fake,0";
    pub const OTHER: &str = "plughw:Fake,3";
    /// Not there at first.
    pub const MISSING: &str = "plughw:Fake,7";

    /// The name of the device in use.
    pub fn name(&self) -> String {
        self.lock().name.clone()
    }

    /// Takes this many pieces of the next words and of what follows them, and
    /// then nothing until the answer is dropped.
    pub fn hold_words(&self, pieces: usize) -> Hold {
        self.lock().hold_after = Some(pieces);
        Hold(self.clone())
    }

    /// The letters that were heard whole.
    pub fn heard(&self) -> String {
        self.lock()
            .heard
            .chunk_by(|a, b| a == b)
            .filter(|run| run[0] != 0 && run.len() % LETTER == 0)
            .flat_map(|run| {
                let letter = (run[0] / 100) as u8 as char;
                std::iter::repeat_n(letter, run.len() / LETTER)
            })
            .collect()
    }

    /// Everything that was heard, without silence.
    pub fn heard_samples(&self) -> Vec<i16> {
        let mut heard = self.lock().heard.clone();
        heard.retain(|sample| *sample != 0);
        heard
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

impl Sound for FakeSound {
    fn write(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        let words = samples.iter().any(|sample| *sample != 0);
        if !words {
            // A real one takes its time. This is enough to spare the processor.
            thread::sleep(Duration::from_micros(50));
        }
        loop {
            let mut state = self.lock();
            state.counting |= words && state.hold_after.is_some();
            if state.counting && state.hold_after == Some(0) {
                state.holding = true;
            } else {
                let all = [FakeSound::USUAL, FakeSound::OTHER, FakeSound::MISSING];
                let is_here = all.contains(&&*state.name) && !state.unplugged.contains(&state.name);
                let device = if !is_here {
                    Device::Absent
                } else {
                    state.device
                };
                match device {
                    Device::Absent => return Err(NoSound::Absent),
                    Device::RunsDry => return Err(NoSound::RanDry),
                    Device::Broken => return Err(NoSound::Broken),
                    Device::RunsDryAfter(most) if words && state.words >= most => {
                        return Err(NoSound::RanDry);
                    }
                    Device::GoneAfter(most) if words && state.words >= most => {
                        return Err(NoSound::Absent);
                    }
                    Device::Hung => {}
                    device => {
                        state.words += usize::from(words);
                        state.take(samples, device != Device::Stalled);
                        return Ok(());
                    }
                }
            }
            drop(state);
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn waiting(&mut self) -> Result<usize, NoSound> {
        let state = self.lock();
        match state.device {
            Device::Unsure => Err(NoSound::Broken),
            _ => Ok(state.buffer.len()),
        }
    }

    fn close(&mut self) {
        let mut state = self.lock();
        state.buffer.clear();
        // Keeps a letter that was cut off apart from the next one.
        state.heard.push(0);
        state.words = 0;
    }

    fn select(&mut self, name: &str) {
        self.close();
        self.lock().name = name.into();
    }
}

impl State {
    fn take(&mut self, samples: &[i16], plays: bool) {
        if self.counting {
            self.hold_after = self.hold_after.map(|left| left - 1);
        }
        self.buffer.extend(samples);
        while plays && self.buffer.len() > CAPACITY {
            self.heard
                .extend(self.buffer.pop_front().filter(|sample| *sample != 0));
        }
    }
}
