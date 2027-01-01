//! What is known about the sound device, all in one place.
//!
//! The device goes round in a circle: it opens, proves that it plays, takes
//! words, and is lost at the first problem. Each loss begins a new generation.
//! Words belong to the generation they were asked for in and are not played in
//! a later one: they were cut off, or they are out of date.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{NoSound, SAMPLE_RATE, Sound};

/// 5 milliseconds. Words can be stopped after each piece.
pub const PIECE: usize = SAMPLE_RATE as usize / 200;

/// A device that was lost must play this much silence before it gets words:
/// 100 milliseconds.
const PROOF: usize = PIECE * 20;

/// A device that has more than this still to play has stopped playing: 1 second.
const STALLED: usize = PIECE * 200;

/// After a problem all is well again once words were heard to their end, or
/// after this time without another problem. Words come sooner than that after
/// the proof. So if they fail every time, all is never well.
const CALM: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Good,
    /// There is no device. That is no fault, and it may come back.
    Absent,
    /// Not yet proved to work since the start or since the last problem.
    Doubtful,
}

/// The condition, for other threads.
pub struct Report(Mutex<(Condition, Instant)>);

impl Report {
    pub fn new() -> Self {
        Self(Mutex::new((Condition::Doubtful, Instant::now())))
    }

    /// A device that has not answered for longer than `patience` hangs.
    pub fn condition(&self, patience: Duration) -> Condition {
        let (condition, answered) = *self.0.lock().unwrap();
        if answered.elapsed() > patience {
            Condition::Doubtful
        } else {
            condition
        }
    }

    fn answered(&self, now: impl FnOnce(Condition) -> Condition) {
        let mut report = self.0.lock().unwrap();
        *report = (now(report.0), Instant::now());
    }
}

/// The device took no sound or lost some. Words in it were not heard.
#[derive(Debug)]
pub struct Lost;

pub struct Output<S, F> {
    sound: S,
    report: Arc<Report>,
    /// Called with the new generation when a lost device plays again.
    on_return: F,
    generation: u64,
    /// Whether the device may get words.
    ready: bool,
    /// Samples given to the device since it opened, and how many of them it
    /// still has to play.
    given: usize,
    waiting: usize,
    /// When it opened.
    opened: Option<Instant>,
    last_sample: i16,
}

impl<S: Sound, F: FnMut(u64)> Output<S, F> {
    pub fn new(sound: S, report: Arc<Report>, on_return: F) -> Self {
        Self {
            sound,
            report,
            on_return,
            generation: 0,
            ready: false,
            given: 0,
            waiting: 0,
            opened: None,
            last_sample: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn waiting(&self) -> usize {
        self.waiting
    }

    /// Words were heard to their end.
    pub fn proved_good(&self) {
        self.report.answered(|_| Condition::Good);
    }

    /// Plays one piece of silence while no words are in the device.
    pub fn idle(&mut self) -> Result<(), Lost> {
        match self.give(&[0; PIECE]) {
            // Nothing but silence is missing. The next piece opens it again.
            Err(NoSound::RanDry) => Ok(()),
            result => result.map_err(|problem| self.lose(problem)),
        }
    }

    /// Plays a part of some words, or the silence right behind them. After any
    /// problem nobody knows how much of the words was heard.
    pub fn play(&mut self, samples: &[i16]) -> Result<(), Lost> {
        self.give(samples).map_err(|problem| self.lose(problem))
    }

    /// Goes to silence in 2 milliseconds. A hard cut would click.
    pub fn fade_out(&mut self) {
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
                self.opened = None;
                self.given = 0;
                return Err(problem.err().unwrap_or(NoSound::Broken));
            }
        };
        self.given += samples.len();
        self.last_sample = samples.last().copied().unwrap_or(self.last_sample);
        let played = self.given.saturating_sub(self.waiting);
        // At the first start every moment counts, and no words were lost yet.
        let returned = !self.ready && self.generation > 0 && played >= PROOF;
        self.ready |= returned || self.generation == 0;

        let calm = self.opened.get_or_insert_with(Instant::now).elapsed() >= CALM;
        self.report.answered(|before| match before {
            _ if self.ready && calm => Condition::Good,
            Condition::Absent => Condition::Doubtful,
            before => before,
        });
        if returned {
            (self.on_return)(self.generation);
        }
        Ok(())
    }

    fn lose(&mut self, problem: NoSound) -> Lost {
        self.report.answered(|_| match problem {
            NoSound::Absent => Condition::Absent,
            NoSound::Broken | NoSound::RanDry => Condition::Doubtful,
        });
        if self.ready {
            self.ready = false;
            self.generation += 1;
        }
        Lost
    }
}
