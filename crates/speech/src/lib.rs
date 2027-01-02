//! Everything between words and the sound device.

pub mod alsa;
pub mod espeak;
#[cfg(any(test, feature = "testing"))]
pub mod fake;
mod output;
mod progress;
pub mod speaker;
pub mod tones;
pub mod trace;
mod worker;

use std::ops::ControlFlow;

pub use progress::Progress;
pub use speaker::{FirstSound, Health, Returned, Signal, Speaker};
pub use trace::{SpeechEvent, Trace};
pub use worker::LoadVoice;

/// Samples a second, in one channel, everywhere between voice and device.
pub const SAMPLE_RATE: u32 = 22_050;

/// How words are to be spoken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manner {
    pub words_per_minute: u32,
    /// Percent of the loudest.
    pub volume: u32,
    /// 0 is the lowest and 100 the highest.
    pub pitch: u32,
}

impl Default for Manner {
    fn default() -> Self {
        Self {
            words_per_minute: 175,
            volume: 50,
            pitch: 50,
        }
    }
}

/// What a voice hands over.
#[derive(Clone, Copy, Debug)]
pub enum Part<'a> {
    /// The samples that follow are those of the word that begins at this byte
    /// of the text. A voice that cannot tell leaves it out.
    Word(usize),
    Samples(&'a [i16]),
}

/// Turns words into sound. Implement this to replace the voice.
pub trait Voice: Send {
    /// Hands over the sound of `text` piece by piece, as early as it can, and
    /// stops as soon as `out` answers `Break`. Being stopped is not an error.
    fn speak(
        &mut self,
        text: &str,
        manner: Manner,
        out: &mut dyn FnMut(Part) -> ControlFlow<()>,
    ) -> Result<(), String>;
}

/// Why no sound can be played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSound {
    /// There is nothing to play on: no such device yet, unplugged, or an HDMI
    /// screen that is off. All one can do is wait for it.
    Absent,
    /// The device had nothing left to play, because the computer was too busy
    /// to give it more in time. Some of what it was given may be lost.
    RanDry,
    /// The device is there and does not work.
    Broken,
}

/// Plays samples. Implement this to replace the sound device.
pub trait Sound {
    /// Plays the samples after those already given. Opens the device first if
    /// it is closed. Waits while the device has enough to play.
    fn write(&mut self, samples: &[i16]) -> Result<(), NoSound>;

    /// How many of the samples already given have not been played yet.
    fn waiting(&mut self) -> Result<usize, NoSound>;

    /// Forgets the device and all sound in it. Called after every problem.
    fn close(&mut self);

    /// Leaves this device for another one, which opens with the next `write`.
    fn select(&mut self, name: &str);
}
