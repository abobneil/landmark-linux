//! Short sounds, made from numbers so that there are no files to lose.

use std::f32::consts::TAU;

use crate::SAMPLE_RATE;

/// Two rising notes: the computer has started and is about to speak.
pub fn start() -> Vec<i16> {
    let mut samples = note(523.25, 0.12);
    samples.extend(note(783.99, 0.18));
    samples
}

/// One soft note that fades out.
fn note(hertz: f32, seconds: f32) -> Vec<i16> {
    const LOUDNESS: f32 = 0.3 * i16::MAX as f32;
    const RISE_SECONDS: f32 = 0.005;
    let count = (seconds * SAMPLE_RATE as f32) as usize;
    (0..count)
        .map(|index| {
            let time = index as f32 / SAMPLE_RATE as f32;
            let rise = (time / RISE_SECONDS).min(1.0);
            let fall = 1.0 - time / seconds;
            ((time * hertz * TAU).sin() * LOUDNESS * rise * fall) as i16
        })
        .collect()
}
