//! What is known about the sound device, all in one place.
//!
//! The device goes round in a circle: it opens, proves that it plays, takes
//! words, and is lost at the first problem. Each loss begins a new generation.
//! Words belong to the generation they were asked for in and are not played in
//! a later one: they were cut off, or they are out of date.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{Health, NoSound, Returned, SAMPLE_RATE, Sound};

/// 5 milliseconds. Words can be stopped after each piece.
pub const PIECE: usize = SAMPLE_RATE as usize / 200;

/// A device that was lost must play this much silence before it gets words:
/// 100 milliseconds.
const PROOF: usize = PIECE * 20;

/// While the device has this much to play, it can do without more for now.
const ENOUGH: usize = PIECE * 2;

/// A device that has more than this still to play has stopped playing: 1 second.
const STALLED: usize = PIECE * 200;

/// The last answer of the device, for other threads: it plays, or it is not
/// there. Errors are no answer.
#[derive(Default)]
pub struct Report(Mutex<Option<(Health, Instant)>>);

impl Report {
    pub fn health(&self, patience: Duration) -> Health {
        match *self.0.lock().unwrap() {
            Some((health, at)) if at.elapsed() <= patience => health,
            _ => Health::NoAnswer,
        }
    }

    fn answer(&self, health: Health) {
        *self.0.lock().unwrap() = Some((health, Instant::now()));
    }
}

pub struct Output<S, F> {
    sound: S,
    report: Arc<Report>,
    /// Called when words were lost and can be said again.
    on_return: F,
    generation: u64,
    /// The name of the device.
    device: String,
    /// How often the shell asked for a device.
    choice: u64,
    /// Whether the device may get words.
    ready: bool,
    /// Samples given to the device since it opened, and how many of them it
    /// still has to play.
    given: usize,
    waiting: usize,
    /// When that was so.
    looked_at: Instant,
    last_sample: i16,
}

impl<S: Sound, F: FnMut(Returned)> Output<S, F> {
    pub fn new(sound: S, device: &str, report: Arc<Report>, on_return: F) -> Self {
        Self {
            sound,
            report,
            on_return,
            generation: 0,
            device: device.into(),
            choice: 0,
            ready: false,
            given: 0,
            waiting: 0,
            looked_at: Instant::now(),
            last_sample: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn given(&self) -> usize {
        self.given
    }

    pub fn waiting(&self) -> usize {
        self.waiting
    }

    /// How long the device can do without more.
    pub fn spare_time(&self) -> Duration {
        let spare = self.waiting.saturating_sub(ENOUGH) as u32;
        (Duration::from_secs(1) * spare / SAMPLE_RATE).saturating_sub(self.looked_at.elapsed())
    }

    /// How many of the samples given were heard.
    pub fn played(&self) -> usize {
        self.given.saturating_sub(self.waiting)
    }

    pub fn ask_for_words(&mut self) {
        (self.on_return)(Returned {
            generation: self.generation,
            device: self.device.clone(),
            choice: self.choice,
        });
    }

    /// The shell asked for a device so many times. Answers whether it did so
    /// since the last call.
    pub fn choose(&mut self, choice: u64) -> bool {
        std::mem::replace(&mut self.choice, choice) != choice
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    /// Goes to another device. It has to prove itself like one that was lost.
    pub fn change(&mut self, name: &str) {
        self.sound.select(name);
        self.device = name.into();
        self.given = 0;
        self.waiting = 0;
        self.last_sample = 0;
        self.ready = false;
        self.generation += 1;
    }

    /// Plays silence, or another sound that may be lost, while no words are in
    /// the device.
    pub fn idle(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        match self.give(samples) {
            // No words are missing. The next piece opens it again.
            Err(NoSound::RanDry) => Ok(()),
            result => result.inspect_err(|_| self.lose()),
        }
    }

    /// After any problem nobody knows how much of the sound was heard.
    pub fn play(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        self.give(samples).inspect_err(|_| self.lose())
    }

    /// Goes to silence in 2 milliseconds. A hard cut would click.
    pub fn fade_out(&mut self) {
        if self.last_sample == 0 {
            return;
        }
        let from = i32::from(self.last_sample);
        let steps = PIECE as i32 * 2 / 5;
        let ramp: Vec<i16> = (1..=steps)
            .map(|step| (from * (steps - step) / steps) as i16)
            .collect();
        let _ = self.play(&ramp);
    }

    fn give(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        let waiting = match self.sound.write(samples) {
            Ok(()) => self.sound.waiting(),
            Err(problem) => Err(problem),
        };
        self.waiting = match waiting {
            Ok(waiting) if waiting <= STALLED => waiting,
            problem => {
                self.sound.close();
                self.given = 0;
                self.waiting = 0;
                self.last_sample = 0;
                let problem = problem.err().unwrap_or(NoSound::Broken);
                if problem == NoSound::Absent {
                    self.report.answer(Health::NoDevice);
                }
                return Err(problem);
            }
        };
        self.looked_at = Instant::now();
        self.given += samples.len();
        self.last_sample = samples.last().copied().unwrap_or(self.last_sample);
        // At the first start every moment counts, and no words were lost yet.
        let first = self.generation == 0;
        if !self.ready && (first || self.played() >= PROOF) {
            self.ready = true;
            if !first {
                self.ask_for_words();
            }
        }
        if self.ready && self.played() > 0 {
            self.report.answer(Health::Working);
        }
        Ok(())
    }

    fn lose(&mut self) {
        if self.ready {
            self.ready = false;
            self.generation += 1;
        }
    }
}
