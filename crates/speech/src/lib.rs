//! Everything between words and the sound device.

pub mod alsa;
pub mod espeak;
pub mod speaker;
pub mod tones;
pub mod trace;

use std::ops::ControlFlow;

pub use speaker::Speaker;
pub use trace::{SpeechEvent, Trace};

/// Samples a second, in one channel, everywhere between voice and device.
pub const SAMPLE_RATE: u32 = 22_050;

/// Turns words into sound. Implement this to replace the voice.
pub trait Voice: Send {
    /// Hands over the sound of `text` piece by piece, as early as it can, and
    /// stops as soon as `out` answers `Break`.
    fn speak(
        &mut self,
        text: &str,
        words_per_minute: u32,
        out: &mut dyn FnMut(&[i16]) -> ControlFlow<()>,
    );
}

/// Plays samples. Implement this to replace the sound device.
pub trait Sound: Send {
    /// Plays the samples after those already given. Waits while the device has
    /// enough to play. An error means they were not taken and that the caller
    /// should try again soon: the device may be missing or not ready.
    fn write(&mut self, samples: &[i16]) -> Result<(), String>;

    /// How many samples can be waiting inside the device.
    fn delay(&self) -> usize;
}
