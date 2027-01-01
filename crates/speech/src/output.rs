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

/// After a problem in silence all is well again after this time without
/// another one.
const CALM: Duration = Duration::from_secs(1);

/// After a problem in the middle of words, silence proves nothing. All is well
/// once some words were heard to their end, or once this much of them was
/// played without another problem: 5 seconds. Without the second way, systemd
/// would restart a good shell while it says something long, or while a person
/// goes through a list so fast that no words reach their end.
const PROVING: usize = SAMPLE_RATE as usize * 5;

/// If nothing is said for this long although words have something to prove, the
/// shell is asked to speak. systemd waits 10 seconds before it restarts it.
const QUIET: Duration = Duration::from_secs(2);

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
    /// Called with the generation when a lost device plays again, and when
    /// words have something to prove and there are none.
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
    /// How many samples of words must still play before all is well.
    to_prove: usize,
    /// When words were last played or asked for.
    last_words: Instant,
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
            to_prove: 0,
            last_words: Instant::now(),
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
    pub fn proved_good(&mut self) {
        self.to_prove = 0;
        self.report.answered(|_| Condition::Good);
    }

    /// Plays one piece of silence while no words are in the device.
    pub fn idle(&mut self) -> Result<(), Lost> {
        if self.ready && self.to_prove > 0 && self.last_words.elapsed() >= QUIET {
            self.ask_for_words();
        }
        match self.give(&[0; PIECE]) {
            // Nothing but silence is missing. The next piece opens it again.
            Err(NoSound::RanDry) => Ok(()),
            result => result.map_err(|problem| self.lose(problem)),
        }
    }

    /// Plays a part of some words, or the silence right behind them. After any
    /// problem nobody knows how much of the words was heard.
    pub fn words(&mut self, samples: &[i16]) -> Result<(), Lost> {
        self.last_words = Instant::now();
        let result = self.play(samples);
        self.to_prove = match result {
            Ok(()) => self.to_prove.saturating_sub(samples.len()),
            Err(Lost) => PROVING,
        };
        result
    }

    /// Plays a sound that is no words.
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
            _ if self.ready && calm && self.to_prove == 0 => Condition::Good,
            Condition::Absent => Condition::Doubtful,
            before => before,
        });
        if returned {
            self.ask_for_words();
        }
        Ok(())
    }

    fn ask_for_words(&mut self) {
        self.last_words = Instant::now();
        (self.on_return)(self.generation);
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
