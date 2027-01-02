//! Short sounds, made from numbers so that there are no files to lose.

use std::f32::consts::TAU;
use std::time::Duration;

use crate::{Manner, SAMPLE_RATE};

/// Two rising notes: the computer has started and is about to speak. They tell
/// a person who set the volume too low that the computer is not dead, so they
/// never get quieter than about a third of their normal loudness.
pub fn start(volume: u32) -> Vec<i16> {
    let loudness = 0.3 * part_of_normal(volume).max(0.33);
    let mut samples = note(523.25, 0.12, loudness);
    samples.extend(note(783.99, 0.18, loudness));
    samples
}

/// `Manner::volume` as a part of what it is at first.
fn part_of_normal(volume: u32) -> f32 {
    volume as f32 / Manner::default().volume as f32
}

/// One short, low and quiet note: the key was heard, and the answer takes a
/// moment.
pub fn working(volume: u32) -> Vec<i16> {
    note(349.23, 0.09, 0.15 * part_of_normal(volume).max(0.2))
}

/// "Speech failed. Trying again." A recording of the voice, which
/// tools/libraries.sh makes. It gets no quieter than the sound at the start.
pub fn speech_failed(volume: u32) -> Vec<i16> {
    // The recording is as loud as words are at first, and can get a third
    // louder before it is cut off.
    let loudness = part_of_normal(volume).clamp(0.33, 1.3);
    include_bytes!(concat!(env!("HEADLAND_LIBRARIES"), "/speech-failed"))
        .chunks_exact(2)
        .map(|sample| (f32::from(i16::from_le_bytes([sample[0], sample[1]])) * loudness) as i16)
        .collect()
}

/// Three falling notes, twice, and then silence: speech fails again and again.
/// The silence keeps them from becoming a noise without end.
pub fn speech_still_fails(volume: u32) -> Vec<i16> {
    let loudness = 0.3 * part_of_normal(volume).max(0.33);
    let fall = [392.0, 311.13, 233.08].map(|hertz| note(hertz, 0.25, loudness));
    let mut samples = fall.concat();
    samples.extend([0; SAMPLE_RATE as usize / 5]);
    samples.extend(fall.concat());
    samples.extend([0; SAMPLE_RATE as usize * 3]);
    samples
}

/// How long it takes to play them.
pub fn length(samples: &[i16]) -> Duration {
    Duration::from_secs(1) * samples.len() as u32 / SAMPLE_RATE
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
