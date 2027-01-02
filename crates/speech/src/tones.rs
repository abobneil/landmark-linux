//! Short sounds, made from numbers so that there are no files to lose.

use std::f32::consts::TAU;

use crate::SAMPLE_RATE;

/// Two rising notes: the computer has started and is about to speak.
pub fn start() -> Vec<i16> {
    let mut samples = note(523.25, 0.12, 0.3);
    samples.extend(note(783.99, 0.18, 0.3));
    samples
}

/// One short, low and quiet note: the key was heard, and the answer takes a
/// moment.
pub fn working() -> Vec<i16> {
    note(349.23, 0.09, 0.15)
}

/// One soft note that fades out. `loudness` is a part of the loudest possible.
fn note(hertz: f32, seconds: f32, loudness: f32) -> Vec<i16> {
    const RISE_SECONDS: f32 = 0.005;
    let count = (seconds * SAMPLE_RATE as f32) as usize;
    (0..count)
        .map(|index| {
            let time = index as f32 / SAMPLE_RATE as f32;
            let rise = (time / RISE_SECONDS).min(1.0);
            let fall = 1.0 - time / seconds;
            ((time * hertz * TAU).sin() * loudness * rise * fall * f32::from(i16::MAX)) as i16
        })
        .collect()
}
