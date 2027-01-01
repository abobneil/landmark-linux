//! A voice and a sound device for tests.

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::{NoSound, SAMPLE_RATE, Sound, Voice};

/// The fake voice makes this many samples for each letter.
const LETTER: usize = SAMPLE_RATE as usize / 200;

/// "Speaks" each letter as one value, after some silence.
pub struct FakeVoice;

impl FakeVoice {
    /// The voice fails on this text.
    pub const FAILS: &str = "(fails)";
    /// The voice says it spoke this text, but makes no sound.
    pub const MUTE: &str = "(mute)";
}

impl Voice for FakeVoice {
    fn speak(
        &mut self,
        text: &str,
        _words_per_minute: u32,
        out: &mut dyn FnMut(&[i16]) -> ControlFlow<()>,
    ) -> Result<(), String> {
        if out(&[0; LETTER * 2]).is_break() || text == Self::MUTE {
            return Ok(());
        }
        if text == Self::FAILS {
            return Err("the fake voice fails".into());
        }
        for byte in text.bytes() {
            if out(&[i16::from(byte) * 100; LETTER]).is_break() {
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
    Paused,
    Absent,
    Broken,
    /// Never comes back from a call.
    Hung,
}

/// A device that holds some samples before they are heard, like a real one.
#[derive(Clone)]
pub struct FakeSound {
    state: Arc<Mutex<State>>,
}

struct State {
    device: Device,
    buffer: VecDeque<i16>,
    heard: Vec<i16>,
}

const CAPACITY: usize = LETTER * 10;

impl FakeSound {
    pub fn new(device: Device) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                device,
                buffer: VecDeque::new(),
                heard: Vec::new(),
            })),
        }
    }

    pub fn set(&self, device: Device) {
        let mut state = self.lock();
        if matches!(device, Device::Absent | Device::Broken) {
            // What the device held is gone with it.
            state.buffer.clear();
        }
        state.device = device;
    }

    /// The letters that were heard whole.
    pub fn heard(&self) -> String {
        self.heard_samples()
            .chunk_by(|a, b| a == b)
            .filter(|run| run.len() % LETTER == 0)
            .flat_map(|run| {
                let letter = (run[0] / 100) as u8 as char;
                std::iter::repeat_n(letter, run.len() / LETTER)
            })
            .collect()
    }

    /// Everything that was heard, without silence.
    pub fn heard_samples(&self) -> Vec<i16> {
        self.lock().heard.clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

impl Sound for FakeSound {
    fn write(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        loop {
            let mut state = self.lock();
            let full = state.buffer.len() + samples.len() > CAPACITY;
            match state.device {
                Device::Absent => return Err(NoSound::Absent),
                Device::Broken => return Err(NoSound::Broken),
                Device::Playing if !full => {
                    state.buffer.extend(samples);
                    return Ok(());
                }
                Device::Paused => {
                    state.buffer.extend(samples);
                    drop(state);
                    thread::sleep(Duration::from_millis(1));
                    return Ok(());
                }
                Device::Playing => {
                    let played: Vec<i16> = state.buffer.drain(..samples.len()).collect();
                    state.heard.extend(played.iter().filter(|s| **s != 0));
                }
                Device::Hung => {
                    drop(state);
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    fn waiting(&self) -> Result<usize, NoSound> {
        Ok(self.lock().buffer.len())
    }
}
