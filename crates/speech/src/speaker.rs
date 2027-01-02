//! The speech queue.
//!
//! One thread makes and plays all sound. The shell only hands it words, so a
//! slow voice or a missing sound device never holds up the keyboard.
//!
//! The thread keeps the device running and plays silence between utterances.
//! Starting a stopped device costs time, and displays with speakers swallow
//! the first part of a sound that follows a pause.
//!
//! If the device goes away, what it was saying is lost, and so is everything
//! that is asked for until the shell has heard that the device is back. Then
//! the shell says where the person is.
//!
//! The person can choose the device, and a choice can be wrong: unplugged, or
//! in use by something else. So the shell names others too. If a device does not
//! play for 3 seconds, the thread tries the next one, round and round until one
//! does. The shell always names all that the person could hear, also when it
//! only learns something new: the thread keeps no list of its own.
//!
//! Each voice works on a thread of its own, see worker.rs. There can be several,
//! the preferred one first. The first that is ready speaks. One that fails is
//! not used again, and the next one says the same words.
//!
//! # When the shell is started again
//!
//! Two things are watched, and they have nothing to do with each other.
//!
//! Does everything answer? The device answers by playing or by not being there.
//! While it only hangs or gives errors, or no voice has loaded, `health` is
//! `NoAnswer`. systemd hears nothing then, and 10 seconds after the last answer
//! it starts the shell again. If there never was an answer, it does so 15
//! seconds after the start, because a slow computer needs time for the voice.
//!
//! Are words heard? An announcement has failed if the device lost it or the
//! last voice made no sound of it. The shell then says where the person is,
//! which is the next try. After 5 failures in a row `health` is `Broken`, and
//! the shell ends. The count goes back to 0 once words were heard to their end,
//! or were stopped by the person after some sound of them was heard. It stays
//! as it is if the device went away, if words were dropped before they were
//! tried, or if there is another voice to try.
//!
//! Is there a voice? The last one is given up if it does not load, if it hangs,
//! or if the fifth failure in a row was its own. Then the person hears a sound
//! that needs no voice, and after it `health` is `Broken`. While there is no
//! device to play that sound, `health` is `NoAnswer`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use std::vec::IntoIter;

use crate::output::{Output, PIECE, Report};
use crate::progress::{Ahead, Progress};
use crate::worker::{LoadVoice, Piece, Worker};
use crate::{Manner, NoSound, Sound, SpeechEvent, Trace, tones};

/// Quieter than this is silence at the start of an utterance, at half of the
/// loudest volume. With eSpeak NG no word loses more than 5 milliseconds.
const SILENCE: u32 = 64;

/// How long the device may go without an answer. Two seconds more than the
/// watchdog in headland-shell.service makes 10 seconds.
const PATIENCE: Duration = Duration::from_secs(2);

/// So many announcements in a row may fail.
const FAILURES: u32 = 5;

/// How often to see whether the person wants silence, while the voice thinks.
const LOOK_UP: Duration = Duration::from_millis(5);

/// How long to wait before trying a device again.
const RETRY: Duration = Duration::from_millis(20);

/// How long a device may not play before the next one is tried. Less than it
/// takes the watchdog, and more than a sound card needs to appear.
const SEARCH: Duration = if cfg!(any(test, feature = "testing")) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(3)
};

/// Words can be heard again after they could not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Returned {
    /// Of the sound device.
    pub(crate) generation: u64,
    /// The device that plays. Not always the one that was asked for.
    pub device: String,
    /// How often a device had been asked for.
    pub(crate) choice: u64,
}

/// A sound that tells the person something without words. Nothing cuts it short,
/// and after a loss it begins again.
pub struct Signal {
    pub sound: Vec<i16>,
    /// Called once the device has played it to the end.
    pub when_heard: Box<dyn FnOnce() + Send>,
}

impl From<Vec<i16>> for Signal {
    fn from(sound: Vec<i16>) -> Self {
        Self {
            sound,
            when_heard: Box::new(|| {}),
        }
    }
}

/// What is played while the voices load.
pub enum FirstSound {
    /// Begins once at most. Words come next if it is lost, because only words
    /// show whether the person hears anything. The first `stop` cuts it short.
    Chime(Vec<i16>),
    /// Is played until it was heard. A voice that is ready goes first if it has
    /// not begun, or if the device failed too often in the middle of it.
    Signal(Signal),
}

impl From<Vec<i16>> for FirstSound {
    fn from(chime: Vec<i16>) -> Self {
        Self::Chime(chime)
    }
}

enum Message {
    Say(Job),
    Use { devices: Vec<String>, choice: u64 },
}

struct Job {
    id: u64,
    /// Of the sound device, as far as the shell knew.
    generation: u64,
    text: String,
    manner: Manner,
    progress: Arc<Progress>,
}

/// Whether the person can hear anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// There is a voice and the device plays.
    Working,
    /// There is a voice, but there is no device to play on. Starting again
    /// would not help: the thread carries on by itself once there is one.
    NoDevice,
    /// There is no voice or the device does not answer, or not yet.
    NoAnswer,
    /// Words fail again and again. Only starting again can help.
    Broken,
}

pub struct Speaker {
    messages: Sender<Message>,
    shared: Arc<Shared>,
    last_id: u64,
    generation: u64,
    /// The device that plays as far as the shell knows, or that it asked for.
    device: String,
    /// Whether that one has yet to play.
    is_changing: bool,
    /// How often a device was asked for.
    choice: u64,
    /// What the thread knows.
    devices: Vec<String>,
    /// Of the last words.
    volume: u32,
}

struct Shared {
    trace: Trace,
    /// Utterances up to this id must not be heard any more.
    stopped_up_to: AtomicU64,
    /// Utterances up to this id are over.
    done_up_to: AtomicU64,
    has_voice: AtomicBool,
    /// Whether the words wait until the person wants to go on.
    paused: AtomicBool,
    /// The sound for work, while it is wanted.
    working: Mutex<Option<IntoIter<i16>>>,
    /// Whether only starting again can help.
    broken: AtomicBool,
    device: Arc<Report>,
}

impl Speaker {
    /// Starts the thread. It opens the sound device, makes the first sound and
    /// plays it, while the voices load on threads of their own. The preferred
    /// voice comes first.
    ///
    /// `devices` has the names of those to play on. The first is the one to use,
    /// and the others are for when it does not play.
    ///
    /// `failure_sound` is called if no voice is left, once its sound can be
    /// played.
    ///
    /// `on_return` is called each time a device that was lost plays again, and
    /// when the voice made no sound of some words. Pass the answer to
    /// `returned`, or nothing more will be heard, and say something.
    pub fn start<S: Sound>(
        voices: Vec<LoadVoice>,
        open_sound: impl FnOnce(&str) -> S + Send + 'static,
        devices: Vec<String>,
        first_sound: impl FnOnce() -> FirstSound + Send + 'static,
        failure_sound: impl Fn() -> Signal + Send + 'static,
        trace: Trace,
        on_return: impl FnMut(Returned) + Send + 'static,
    ) -> Self {
        let last_id = trace.last_id();
        let shared = Arc::new(Shared {
            trace,
            stopped_up_to: AtomicU64::new(last_id),
            done_up_to: AtomicU64::new(last_id),
            has_voice: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            working: Mutex::default(),
            broken: AtomicBool::new(false),
            device: Arc::default(),
        });
        let (messages, inbox) = channel();
        let for_player = shared.clone();
        let (device, all) = (devices[0].clone(), devices.clone());
        thread::Builder::new()
            .name("speech".into())
            .spawn(move || {
                let voices = voices.into_iter().map(Worker::start).collect();
                let sound = open_sound(&devices[0]);
                let mut player = Player {
                    output: Output::new(sound, &devices[0], for_player.device.clone(), on_return),
                    voices,
                    failures: 0,
                    devices,
                    device: 0,
                    last_played: Instant::now(),
                    shared: for_player,
                    inbox,
                    queue: VecDeque::new(),
                    ahead: Ahead::new(),
                };
                player.run(first_sound(), &failure_sound, last_id);
            })
            .expect("no thread for speech");
        Self {
            messages,
            shared,
            last_id,
            generation: 0,
            device,
            is_changing: false,
            choice: 0,
            devices: all,
            volume: Manner::default().volume,
        }
    }

    pub fn trace(&self) -> &Trace {
        &self.shared.trace
    }

    /// Queues words behind anything that is still to be said. The answer tells
    /// at any time how far the device has played them.
    pub fn say(&mut self, text: &str, manner: Manner) -> Arc<Progress> {
        self.shared.paused.store(false, Ordering::Release);
        self.last_id += 1;
        self.volume = manner.volume;
        self.shared
            .trace
            .speech(SpeechEvent::Queued, self.last_id, text);
        let progress = Arc::new(Progress::default());
        // The thread ends only by a panic, and that ends the whole process.
        let _ = self.messages.send(Message::Say(Job {
            id: self.last_id,
            generation: self.generation,
            text: text.into(),
            manner,
            progress: progress.clone(),
        }));
        progress
    }

    /// Uses these from now on, as in `start`. If the first is not the one that
    /// `device` names, the speaker goes there, and what is said before
    /// `on_return` is called is lost.
    pub fn use_devices(&mut self, devices: Vec<String>) {
        if devices[0] != self.device {
            self.device.clone_from(&devices[0]);
            self.is_changing = true;
            self.choice += 1;
        } else if devices == self.devices {
            return;
        }
        self.devices.clone_from(&devices);
        let choice = self.choice;
        let _ = self.messages.send(Message::Use { devices, choice });
    }

    /// Those given last.
    pub fn devices(&self) -> &[String] {
        &self.devices
    }

    /// The device that plays, or the one that was asked for since.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// Whether the speaker is on its way to that device.
    pub fn is_changing(&self) -> bool {
        self.is_changing
    }

    /// The caller knows that there is sound again. What it says from now on can
    /// be heard. Not so if the answer is no: then another device was asked for
    /// since, and `on_return` is called again for that one.
    #[must_use]
    pub fn returned(&mut self, returned: &Returned) -> bool {
        if returned.choice != self.choice {
            return false;
        }
        self.generation = returned.generation;
        self.device.clone_from(&returned.device);
        self.is_changing = false;
        true
    }

    /// Whether nothing is being said, and nothing waits to be said.
    pub fn is_silent(&self) -> bool {
        let over = self.shared.done_up_to.load(Ordering::Acquire);
        let stopped = self.shared.stopped_up_to.load(Ordering::Acquire);
        over.max(stopped) >= self.last_id
    }

    /// Makes a short sound that says: the key was heard, and the answer takes
    /// a moment. Words and `stop` cut it short, and if the device is not there
    /// it is not made up for. If another device is chosen next, the one before
    /// still plays it.
    pub fn sound_working(&self) {
        let sound = tones::working(self.volume);
        *self.shared.working.lock().unwrap() = Some(sound.into_iter());
    }

    /// Holds the words that are being said, or goes on with them. Does nothing
    /// if nothing is being said. New words and `stop` end a pause.
    pub fn pause_or_go_on(&self) {
        if !self.is_silent() {
            self.shared.paused.fetch_xor(true, Ordering::AcqRel);
        }
    }

    /// Silences everything said so far. Returns at once.
    pub fn stop(&self) {
        self.shared.paused.store(false, Ordering::Release);
        *self.shared.working.lock().unwrap() = None;
        self.shared
            .stopped_up_to
            .store(self.last_id, Ordering::Release);
    }

    /// Waits until everything said so far is over, heard or not. Without a
    /// voice there is nothing to wait for.
    pub fn wait(&self, at_most: Duration) {
        let deadline = Instant::now() + at_most;
        while self.shared.done_up_to.load(Ordering::Acquire) < self.last_id
            && !self.shared.broken.load(Ordering::Acquire)
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn health(&self) -> Health {
        self.health_within(PATIENCE)
    }

    fn health_within(&self, patience: Duration) -> Health {
        if self.shared.broken.load(Ordering::Acquire) {
            Health::Broken
        } else if self.shared.has_voice.load(Ordering::Acquire) {
            self.shared.device.health(patience)
        } else {
            Health::NoAnswer
        }
    }
}

struct Player<S, F> {
    output: Output<S, F>,
    /// The preferred one first.
    voices: Vec<Worker>,
    /// How many announcements have failed in a row.
    failures: u32,
    devices: Vec<String>,
    /// Which of them is in use.
    device: usize,
    last_played: Instant,
    shared: Arc<Shared>,
    inbox: Receiver<Message>,
    queue: VecDeque<Job>,
    ahead: Ahead,
}

impl<S: Sound, F: FnMut(Returned)> Player<S, F> {
    /// `before` is the id of the last utterance before the first one.
    fn run(&mut self, first: FirstSound, failure_sound: &dyn Fn() -> Signal, before: u64) {
        let (chime, mut signal) = match first {
            FirstSound::Chime(sound) => (sound, None),
            FirstSound::Signal(signal) => (Vec::new(), Some(signal)),
        };
        let mut chime = chime.chunks(PIECE);
        let whole = chime.len();
        let mut has_begun = false;
        let mut failures = 0;
        loop {
            let voice = self.voices.iter().position(Worker::is_ready);
            self.shared
                .has_voice
                .store(voice.is_some(), Ordering::Release);
            loop {
                match self.inbox.try_recv() {
                    Ok(Message::Say(job)) => self.queue.push_back(job),
                    Ok(Message::Use { devices, choice }) => self.use_devices(devices, choice),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            self.drop_what_nobody_will_hear();
            let is_lost = chime.len() < whole && !self.output.is_ready();
            let is_stopped = self.shared.stopped_up_to.load(Ordering::Acquire) > before;
            if chime.len() > 0 && (is_lost || is_stopped) {
                chime = [].chunks(PIECE);
                self.output.fade_out();
            }
            let played = if !self.output.is_ready() {
                *self.shared.working.lock().unwrap() = None;
                self.output.idle(&[0; PIECE])
            } else if let Some(piece) = chime.next() {
                self.output.play(piece)
            } else if !self.is_any_voice_left() {
                self.report_failure(failure_sound)
            } else if (voice.is_none() || has_begun && failures < FAILURES)
                && let Some(Signal { sound, .. }) = &signal
            {
                let mut begins = false;
                let played = self.play_whole(sound, &mut begins);
                has_begun |= begins;
                // One that is gone has not failed, unless it took a part before.
                let is_gone = !begins && played == Err(NoSound::Absent);
                failures += u32::from(played.is_err() && !is_gone);
                if played.is_ok()
                    && let Some(signal) = signal.take()
                {
                    (signal.when_heard)();
                }
                played
            } else if let Some(voice) = voice
                && let Some(job) = self.queue.pop_front()
            {
                *self.shared.working.lock().unwrap() = None;
                self.output.fade_out();
                self.say(voice, job);
                self.last_played = Instant::now();
                continue;
            } else if let Some(piece) = self.next_piece() {
                self.output.idle(&piece)
            } else {
                self.output.fade_out();
                self.output.idle(&[0; PIECE])
            };
            if played.is_ok() {
                self.last_played = Instant::now();
                continue;
            }
            if self.devices.len() > 1 && self.last_played.elapsed() > SEARCH {
                self.change_device((self.device + 1) % self.devices.len());
            }
            thread::sleep(RETRY);
        }
    }

    fn use_devices(&mut self, devices: Vec<String>, choice: u64) {
        self.devices = devices;
        let is_chosen = self.output.choose(choice);
        let here = self.output.device();
        match self.devices.iter().position(|device| device == here) {
            // Went there by itself before the shell asked for it.
            Some(0) if is_chosen && self.output.is_ready() => self.output.ask_for_words(),
            Some(0) => {}
            // May have gone on by itself since the shell heard of a device.
            Some(device) if !is_chosen => {
                self.device = device;
                return;
            }
            _ => {
                while self.output.is_ready()
                    && let Some(piece) = self.next_piece()
                    && self.output.idle(&piece).is_ok()
                {}
                self.change_device(0);
            }
        }
        self.device = 0;
    }

    fn change_device(&mut self, device: usize) {
        self.output.change(&self.devices[device]);
        self.device = device;
        self.last_played = Instant::now();
    }

    /// Of the sound for work, if it is wanted.
    fn next_piece(&self) -> Option<[i16; PIECE]> {
        let mut working = self.shared.working.lock().unwrap();
        let left = working.as_mut()?;
        if left.len() == 0 {
            *working = None;
            return None;
        }
        Some(std::array::from_fn(|_| left.next().unwrap_or(0)))
    }

    /// Takes words out of the queue that were stopped or that belong to a
    /// device that was lost. Says so at once, so that nobody waits for them.
    fn drop_what_nobody_will_hear(&mut self) {
        for job in std::mem::take(&mut self.queue) {
            if self.is_stopped(&job) {
                self.end(SpeechEvent::Cancelled, &job);
            } else if self.is_outdated(&job) {
                self.end(SpeechEvent::Failed, &job);
            } else {
                self.queue.push_back(job);
            }
        }
    }

    fn end(&self, event: SpeechEvent, job: &Job) {
        job.progress.end(event == SpeechEvent::Finished);
        self.shared.trace.speech(event, job.id, &job.text);
        self.shared.done_up_to.store(job.id, Ordering::Release);
    }

    fn is_any_voice_left(&self) -> bool {
        !self.voices.iter().all(Worker::has_failed)
    }

    fn report_failure(&mut self, signal: &dyn Fn() -> Signal) -> Result<(), NoSound> {
        if !self.shared.broken.load(Ordering::Acquire) {
            let Signal { sound, when_heard } = signal();
            self.play_whole(&sound, &mut false)?;
            when_heard();
            self.shared.broken.store(true, Ordering::Release);
        }
        self.output.idle(&[0; PIECE])
    }

    /// Returns once the device has played this to the end. `has_begun` is set if
    /// it took any of it.
    fn play_whole(&mut self, sound: &[i16], has_begun: &mut bool) -> Result<(), NoSound> {
        self.output.fade_out();
        for piece in sound.chunks(PIECE) {
            self.output.play(piece)?;
            *has_begun = true;
        }
        let end = self.output.given();
        while self.output.played() <= end {
            self.output.play(&[0; PIECE])?;
        }
        Ok(())
    }

    fn say(&mut self, voice: usize, job: Job) {
        let mut started = false;
        // What the device was given before the first of these words.
        let mut before = 0;
        let sound = self.voices[voice].speak(&job.text, job.manner);
        let (mut played, spoken) = self.play_words(voice, &sound, &job, &mut started, &mut before);
        // A voice that still works on these words can stop.
        drop(sound);
        if started && spoken.is_ok() && played.is_ok() {
            played = self.play_out(&job);
        }
        self.ahead.clear();

        let stopped = self.is_stopped(&job);
        if stopped && started && played.is_ok() {
            self.output.fade_out();
        }
        // Text without a letter or digit may rightly make no sound.
        let mute = spoken.is_err() || !started && job.text.contains(char::is_alphanumeric);
        let voice_failed = mute && !stopped && played.is_ok();
        if voice_failed {
            let problem = spoken.err().unwrap_or("no sound".into());
            eprintln!("could not say {} characters: {problem}", job.text.len());
            let other = |(index, other): (usize, &Worker)| index != voice && !other.has_failed();
            if self.voices.iter().enumerate().any(other) {
                self.voices[voice].give_up();
                if started {
                    self.end(SpeechEvent::Failed, &job);
                    self.output.ask_for_words();
                } else {
                    // Nobody has heard any of it, so nobody has to know.
                    self.queue.push_front(job);
                }
                return;
            }
        }
        let event = match played {
            Err(NoSound::Absent) => SpeechEvent::Failed,
            Err(_) => {
                self.failures += 1;
                SpeechEvent::Failed
            }
            Ok(()) if stopped => {
                if started && self.output.played() > before {
                    self.failures = 0;
                }
                SpeechEvent::Cancelled
            }
            Ok(()) if mute => {
                self.failures += 1;
                SpeechEvent::Failed
            }
            Ok(()) if started => {
                self.failures = 0;
                SpeechEvent::Finished
            }
            Ok(()) => SpeechEvent::Failed,
        };
        let too_often = self.failures >= FAILURES;
        if voice_failed && (too_often || self.voices[voice].has_failed()) {
            self.voices[voice].give_up();
        } else if too_often {
            self.shared.broken.store(true, Ordering::Release);
        }
        self.end(event, &job);
        if voice_failed {
            self.output.ask_for_words();
        }
    }

    /// Gives the device what comes from the voice. Answers whether the device
    /// played, and whether the voice did its part as far as it was asked to.
    fn play_words(
        &mut self,
        voice: usize,
        sound: &Receiver<Piece>,
        job: &Job,
        started: &mut bool,
        before: &mut usize,
    ) -> (Result<(), NoSound>, Result<(), String>) {
        let silence = (SILENCE * job.manner.volume / 50).max(1) as u16;
        let mut next_word = None;
        while !self.is_stopped(job) {
            let samples = match sound.recv_timeout(self.output.spare_time().min(LOOK_UP)) {
                Ok(Piece::Samples(samples)) => samples,
                Ok(Piece::Word(word)) => {
                    next_word = Some(word);
                    continue;
                }
                Ok(Piece::End(result)) => return (Ok(()), result),
                Err(RecvTimeoutError::Disconnected) => {
                    return (Ok(()), Err("the voice is gone".into()));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.voices[voice].has_failed() {
                        return (Ok(()), Err("the voice does not answer".into()));
                    }
                    if !self.output.spare_time().is_zero() {
                        continue;
                    }
                    // Without words in it the device may run dry.
                    let played = if *started {
                        self.output.fade_out();
                        self.output.play(&[0; PIECE])
                    } else {
                        self.output.idle(&[0; PIECE])
                    };
                    if played.is_err() {
                        return (played, Ok(()));
                    }
                    continue;
                }
            };
            let mut samples = &samples[..];
            // Voices begin with silence that the person would have to wait
            // through.
            if !*started {
                let Some(first) = samples.iter().position(|s| s.unsigned_abs() > silence) else {
                    continue;
                };
                samples = &samples[first..];
            }
            for piece in samples.chunks(PIECE) {
                let mut played = self.hold_while_paused(job);
                if self.is_stopped(job) {
                    return (played, Ok(()));
                }
                if !*started {
                    *before = self.output.given();
                }
                if let Some(word) = next_word.take() {
                    self.ahead.add(self.output.given(), &job.text, word);
                }
                if played.is_ok() {
                    played = self.output.play(piece);
                }
                if played.is_err() {
                    return (played, Ok(()));
                }
                self.ahead.played(self.output.played(), &job.progress);
                if !*started {
                    *started = true;
                    self.shared
                        .trace
                        .speech(SpeechEvent::Started, job.id, &job.text);
                }
            }
        }
        (Ok(()), Ok(()))
    }

    /// Plays silence, so that the device is ready when the words go on.
    fn hold_while_paused(&mut self, job: &Job) -> Result<(), NoSound> {
        while self.shared.paused.load(Ordering::Acquire) && !self.is_stopped(job) {
            self.output.fade_out();
            self.output.play(&[0; PIECE])?;
            self.ahead.played(self.output.played(), &job.progress);
        }
        Ok(())
    }

    /// Sends silence behind the last words until nothing but that silence is
    /// waiting in the device. One piece more pushes out what a converter in
    /// front of the device may hold back without counting it.
    fn play_out(&mut self, job: &Job) -> Result<(), NoSound> {
        let mut silence = 0;
        while self.output.waiting() + PIECE > silence && !self.is_stopped(job) {
            self.output.play(&[0; PIECE])?;
            self.ahead.played(self.output.played(), &job.progress);
            silence += PIECE;
        }
        Ok(())
    }

    fn is_outdated(&self, job: &Job) -> bool {
        job.generation != self.output.generation()
    }

    fn is_stopped(&self, job: &Job) -> bool {
        job.id <= self.shared.stopped_up_to.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Device, FakeSound, FakeVoice, LETTER, TempFolder};
    use crate::{Part, Voice};
    use std::ops::ControlFlow;

    struct Rig {
        speaker: Speaker,
        sound: FakeSound,
        folder: TempFolder,
        returns: Arc<Mutex<Vec<Returned>>>,
        /// How often a signal was heard to the end.
        told: Arc<AtomicU64>,
    }

    impl Rig {
        fn new(device: Device) -> Self {
            Self::with_voices(device, vec![FakeVoice::load()])
        }

        fn with_voices(device: Device, voices: Vec<LoadVoice>) -> Self {
            Self::with_first_sound(FakeSound::new(device), voices, |_| Vec::new().into())
        }

        fn with_first_sound(
            sound: FakeSound,
            voices: Vec<LoadVoice>,
            first_sound: impl FnOnce(Signal) -> FirstSound,
        ) -> Self {
            let folder = TempFolder::new();
            let returns = Arc::new(Mutex::new(Vec::new()));
            let all = returns.clone();
            let told = Arc::new(AtomicU64::new(0));
            let signal = {
                let told = told.clone();
                move || Signal {
                    sound: vec![FAILURE; PIECE * 30],
                    when_heard: Box::new({
                        let told = told.clone();
                        move || _ = told.fetch_add(1, Ordering::SeqCst)
                    }),
                }
            };
            let first_sound = first_sound(signal());
            let speaker = Speaker::start(
                voices,
                {
                    let sound = sound.clone();
                    move |name| {
                        let mut sound = sound;
                        sound.select(name);
                        sound
                    }
                },
                vec![FakeSound::USUAL.into()],
                move || first_sound,
                signal,
                Trace::to_file(&folder.join("trace")).unwrap(),
                move |returned| all.lock().unwrap().push(returned),
            );
            Self {
                speaker,
                sound,
                folder,
                returns,
                told,
            }
        }

        /// How often words could be heard again.
        fn returns(&self) -> usize {
            self.returns.lock().unwrap().len()
        }

        /// What the shell does then.
        fn hear_of_return(&mut self) {
            let returned = self.returns.lock().unwrap().last().unwrap().clone();
            assert!(self.speaker.returned(&returned));
        }

        fn use_devices(&mut self, devices: &[&str]) {
            let devices = devices.iter().map(ToString::to_string).collect();
            self.speaker.use_devices(devices);
        }

        /// The trace as "event id", in order.
        fn events(&self) -> Vec<String> {
            let trace = std::fs::read_to_string(self.folder.join("trace")).unwrap();
            trace
                .lines()
                .map(|line| {
                    let after = |label: &str| {
                        let rest = &line[line.find(label).unwrap() + label.len()..];
                        rest[..rest.find(['"', ',']).unwrap()].to_string()
                    };
                    format!("{} {}", after("\"event\":\""), after("\"id\":"))
                })
                .collect()
        }

        fn has(&self, event: &str) -> bool {
            self.events().iter().any(|e| e == event)
        }

        /// Health as seen with little patience, to keep the tests short.
        fn health(&self) -> Health {
            self.speaker.health_within(Duration::from_millis(100))
        }
    }

    /// What the sound for a failure is made of.
    const FAILURE: i16 = 7777;

    /// More than a voice gets to load.
    const LONG: Duration = Duration::from_secs(12);

    fn until(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + LONG;
        while !condition() {
            assert!(Instant::now() < deadline, "waited in vain: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Long enough for the thread to do something it should not do.
    fn a_while() {
        thread::sleep(Duration::from_millis(150));
    }

    #[test]
    fn says_everything_in_order() {
        let mut rig = Rig::new(Device::Playing);
        rig.speaker.say("abc", Manner::default());
        rig.speaker.say("de", Manner::default());
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "abcde");
        let mut events = rig.events();
        // When the second is queued depends on how fast the first is spoken.
        events.retain(|event| event != "queued 2");
        assert_eq!(
            events,
            [
                "queued 1",
                "started 1",
                "finished 1",
                "started 2",
                "finished 2"
            ]
        );
        assert_eq!(rig.health(), Health::Working);
        assert_eq!(rig.returns(), 0);
    }

    #[test]
    fn a_stop_silences_what_came_before_and_nothing_after() {
        // Nothing can be spoken before the voice is there.
        let gate = Arc::new(Mutex::new(()));
        let hold = gate.lock().unwrap();
        let voice_gate = gate.clone();
        let load: LoadVoice = Box::new(move || {
            drop(voice_gate.lock().unwrap());
            Ok(Box::new(FakeVoice))
        });
        let mut rig = Rig::with_voices(Device::Playing, vec![load]);
        rig.speaker.say("abc", Manner::default());
        rig.speaker.say("de", Manner::default());
        rig.speaker.stop();
        rig.speaker.say("fg", Manner::default());
        drop(hold);
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "fg");
        let mut events = rig.events();
        // The thread may drop the first two before or after the third comes.
        events.retain(|event| event != "queued 3");
        assert_eq!(
            events,
            [
                "queued 1",
                "queued 2",
                "cancelled 1",
                "cancelled 2",
                "started 3",
                "finished 3"
            ]
        );
    }

    #[test]
    fn a_stop_cuts_words_short() {
        let mut rig = Rig::new(Device::Playing);
        let hold = rig.sound.hold_words(20);
        rig.speaker.say(&"a".repeat(100), Manner::default());
        hold.wait();
        rig.speaker.stop();
        drop(hold);
        rig.speaker.say("b", Manner::default());
        rig.speaker.wait(LONG);
        assert!(rig.has("cancelled 1"));
        // The piece that the device was about to take is still heard.
        assert_eq!(rig.sound.heard(), "a".repeat(21) + "b");
        // The fade leads down to silence without a jump.
        let (a, b) = (i16::from(b'a') * 100, i16::from(b'b') * 100);
        let mut fade = rig.sound.heard_samples();
        fade.retain(|sample| *sample != a && *sample != b);
        assert!(fade.len() > 30 && fade.is_sorted_by(|x, y| x >= y));
    }

    impl Rig {
        /// Waits for the end of the sound that needs no voice.
        fn hears_of_the_failure(&self) {
            until("the end", || self.speaker.health() == Health::Broken);
            let mut heard = self.sound.heard_samples();
            heard.retain(|sample| *sample == FAILURE);
            assert_eq!(heard.len(), PIECE * 30);
        }
    }

    fn never_loads() -> LoadVoice {
        Box::new(|| {
            loop {
                thread::park();
            }
        })
    }

    #[test]
    fn without_a_voice_the_person_hears_so_and_the_shell_ends() {
        let broken: LoadVoice = Box::new(|| Err("the fake voice is damaged".into()));
        let mut rig = Rig::with_voices(Device::Playing, vec![broken]);
        rig.speaker.say("abc", Manner::default());
        rig.hears_of_the_failure();

        let rig = Rig::with_voices(Device::Playing, vec![never_loads()]);
        until("device", || {
            rig.speaker.shared.device.health(PATIENCE) == Health::Working
        });
        assert_eq!(rig.speaker.health(), Health::NoAnswer);
        rig.hears_of_the_failure();
    }

    #[test]
    fn a_signal_was_heard_only_once_it_was_played_to_the_end() {
        // The one that is owed from the last run, and the one that this run ends
        // with.
        for is_owed in [true, false] {
            let gate = Arc::new(Mutex::new(()));
            let hold = gate.lock().unwrap();
            let voice_gate = gate.clone();
            let voice: LoadVoice = Box::new(move || {
                drop(voice_gate.lock().unwrap());
                Ok(Box::new(FakeVoice))
            });
            let broken: LoadVoice = Box::new(|| Err("the fake voice is damaged".into()));
            let device = FakeSound::new(Device::RunsDryAfter(10));
            let mut rig = if is_owed {
                Rig::with_first_sound(device, vec![voice], FirstSound::Signal)
            } else {
                Rig::with_voices(Device::Playing, vec![broken])
            };
            rig.sound.set(Device::RunsDryAfter(10));
            until("losses", || rig.returns() > 1);
            rig.speaker.say("a", Manner::default());
            rig.speaker.stop();
            a_while();
            assert_eq!(rig.told.load(Ordering::SeqCst), 0);
            rig.sound.set(Device::Playing);
            until("the end", || rig.told.load(Ordering::SeqCst) == 1);
            let heard = rig.sound.heard_samples();
            assert!(heard.ends_with(&[FAILURE; PIECE * 30]));
            drop(hold);
            let health = if is_owed {
                Health::Working
            } else {
                Health::Broken
            };
            until("health", || rig.speaker.health() == health);
            assert_eq!(rig.told.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn a_signal_that_has_begun_is_owed_although_a_voice_is_ready() {
        for begins in [true, false] {
            let gate = Arc::new(Mutex::new(()));
            let hold = gate.lock().unwrap();
            let voice_gate = gate.clone();
            let voice: LoadVoice = Box::new(move || {
                drop(voice_gate.lock().unwrap());
                Ok(Box::new(FakeVoice))
            });
            let sound = FakeSound::new(Device::Absent);
            let piece = sound.hold_words(15);
            let mut rig = Rig::with_first_sound(sound, vec![voice], FirstSound::Signal);
            if begins {
                rig.sound.set(Device::Playing);
                piece.wait();
                rig.sound.set(Device::Absent);
            }
            drop(piece);
            drop(hold);
            until("voice", || rig.health() == Health::NoDevice);
            rig.sound.set(Device::Playing);
            if begins {
                until("return", || rig.returns() == 1);
                rig.hear_of_return();
            }
            rig.speaker.say("a", Manner::default());
            rig.speaker.wait(LONG);
            assert!(rig.sound.heard().ends_with('a'));
            assert_eq!(rig.told.load(Ordering::SeqCst), u64::from(begins));
            let mut heard = rig.sound.heard_samples();
            heard.retain(|sample| *sample == FAILURE);
            let whole = if begins { PIECE * 30 } else { 0 };
            assert!((whole..=whole * 3 / 2).contains(&heard.len()));
        }
    }

    #[test]
    fn a_signal_that_the_device_never_finishes_gives_way_to_words() {
        // In the middle of it, and before any of it.
        for device in [
            Device::RunsDryAfter(15),
            Device::GoneAfter(15),
            Device::RunsDryAfter(0),
        ] {
            let sound = FakeSound::new(device);
            let gate = Arc::new(Mutex::new(()));
            let hold = gate.lock().unwrap();
            let voice_gate = gate.clone();
            let voice: LoadVoice = Box::new(move || {
                drop(voice_gate.lock().unwrap());
                Ok(Box::new(FakeVoice))
            });
            let mut rig = Rig::with_first_sound(sound, vec![voice], FirstSound::Signal);
            until("return", || rig.returns() >= 1);
            drop(hold);
            if device == Device::RunsDryAfter(0) {
                until("voice", || {
                    rig.speaker.shared.has_voice.load(Ordering::SeqCst)
                });
                rig.sound.set(Device::Playing);
            }
            let end = Instant::now() + LONG;
            while !rig.sound.heard().ends_with('a') {
                assert!(Instant::now() < end, "no words");
                rig.hear_of_return();
                rig.speaker.say("a", Manner::default());
                rig.speaker.wait(Duration::from_millis(20));
            }
            assert_eq!(rig.told.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn a_chime_that_is_lost_makes_way_for_words() {
        let sound = FakeSound::new(Device::RunsDryAfter(10));
        let chime = vec![9999; PIECE * 30];
        let mut rig =
            Rig::with_first_sound(sound, vec![FakeVoice::load()], |_| FirstSound::Chime(chime));
        // Words that are too long for this device fail like any others.
        for round in 1..=FAILURES as usize {
            until("return", || rig.returns() == round);
            rig.hear_of_return();
            rig.speaker.say(&"a".repeat(30), Manner::default());
        }
        until("the end", || rig.speaker.health() == Health::Broken);
        let mut heard = rig.sound.heard_samples();
        heard.retain(|sample| *sample == 9999);
        assert!(heard.len() < PIECE * 10);

        // On a device that never played it can still come.
        let sound = FakeSound::new(Device::Absent);
        let chime = vec![9999; PIECE * 30];
        let rig =
            Rig::with_first_sound(sound, vec![FakeVoice::load()], |_| FirstSound::Chime(chime));
        a_while();
        rig.sound.set(Device::Playing);
        until("chime", || rig.sound.heard_samples().len() >= PIECE * 30);
    }

    #[test]
    fn the_sound_for_a_failure_waits_for_the_device_and_is_whole() {
        let broken: LoadVoice = Box::new(|| Err("the fake voice is damaged".into()));
        let rig = Rig::with_voices(Device::Absent, vec![broken]);
        a_while();
        assert_eq!(rig.speaker.health(), Health::NoAnswer);
        rig.sound.set(Device::Playing);
        rig.hears_of_the_failure();
    }

    #[test]
    fn a_voice_that_hangs_holds_up_nobody() {
        let mut rig = Rig::new(Device::Playing);
        until("working", || rig.speaker.health() == Health::Working);
        rig.speaker.say(FakeVoice::HANGS, Manner::default());
        a_while();
        // The device still gets silence, and the person can stop the words.
        assert_eq!(rig.health(), Health::Working);
        let stopped = Instant::now();
        rig.speaker.stop();
        rig.speaker.wait(LONG);
        assert!(stopped.elapsed() < Duration::from_millis(100));
        assert_eq!(rig.events(), ["queued 1", "cancelled 1"]);
        // The next words find out.
        rig.speaker.say("abc", Manner::default());
        rig.hears_of_the_failure();
        assert!(rig.has("failed 2"));
    }

    /// Has no trouble with any text.
    struct Plain;

    impl Voice for Plain {
        fn speak(
            &mut self,
            text: &str,
            _manner: Manner,
            out: &mut dyn FnMut(Part) -> ControlFlow<()>,
        ) -> Result<(), String> {
            for byte in text.bytes() {
                if out(Part::Samples(&[i16::from(byte) * 100; LETTER])).is_break() {
                    break;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn another_voice_says_what_the_preferred_one_cannot() {
        for text in [FakeVoice::FAILS, FakeVoice::MUTE, FakeVoice::HANGS] {
            let plain: LoadVoice = Box::new(|| Ok(Box::new(Plain)));
            let mut rig = Rig::with_voices(Device::Playing, vec![FakeVoice::load(), plain]);
            until("voices", || rig.health() == Health::Working);
            a_while();
            // More often than the last voice may fail.
            for _ in 0..FAILURES + 1 {
                rig.speaker.say(text, Manner::default());
            }
            rig.speaker.wait(LONG);
            assert_eq!(rig.sound.heard(), text.repeat(FAILURES as usize + 1));
            assert_eq!(rig.returns(), 0);
            assert_eq!(rig.health(), Health::Working);
        }
    }

    #[test]
    fn a_voice_that_does_not_load_holds_up_no_other() {
        let damaged: LoadVoice = Box::new(|| Err("the fake voice is damaged".into()));
        for load in [damaged, never_loads()] {
            let mut rig = Rig::with_voices(Device::Playing, vec![load, FakeVoice::load()]);
            rig.speaker.say("abc", Manner::default());
            rig.speaker.wait(Duration::from_secs(1));
            assert_eq!(rig.sound.heard(), "abc");
            assert_eq!(rig.health(), Health::Working);
        }
    }

    #[test]
    fn a_device_that_does_not_play_is_a_failure() {
        let devices = [
            Device::Broken,
            Device::Hung,
            Device::Stalled,
            Device::Unsure,
        ];
        let rigs = devices.map(|_| Rig::new(Device::Playing));
        for (rig, device) in rigs.iter().zip(devices) {
            until("working", || rig.health() == Health::Working);
            rig.sound.set(device);
        }
        for (rig, device) in rigs.iter().zip(devices) {
            until("no answer", || rig.health() == Health::NoAnswer);
            a_while();
            assert_eq!(rig.health(), Health::NoAnswer, "{device:?}");
            rig.sound.set(Device::Playing);
        }
        for rig in &rigs {
            until("working again", || rig.health() == Health::Working);
        }
    }

    #[test]
    fn a_device_that_only_takes_sound_is_not_ready() {
        let rig = Rig::new(Device::Stalled);
        until("voice", || {
            rig.speaker.shared.has_voice.load(Ordering::Acquire)
        });
        a_while();
        assert_eq!(rig.speaker.health(), Health::NoAnswer);
    }

    /// Loses words so many times.
    fn fail(rig: &mut Rig, times: usize) {
        rig.sound.set(Device::RunsDryAfter(1));
        for _ in 0..times {
            let round = rig.returns();
            rig.speaker.say("abc", Manner::default());
            until("return", || rig.returns() > round);
            rig.hear_of_return();
        }
        rig.sound.set(Device::Playing);
    }

    #[test]
    fn so_many_failures_in_a_row_are_the_end() {
        let mut rig = Rig::new(Device::Playing);
        fail(&mut rig, 4);
        assert_eq!(rig.speaker.health(), Health::Working);
        rig.speaker.say("a", Manner::default());
        rig.speaker.wait(LONG);
        fail(&mut rig, 4);
        // That the device goes away is no failure, and clears none.
        let hold = rig.sound.hold_words(12);
        rig.speaker.say(&"a".repeat(100), Manner::default());
        hold.wait();
        rig.sound.set(Device::Absent);
        drop(hold);
        until("no device", || rig.speaker.health() == Health::NoDevice);
        rig.sound.set(Device::Playing);
        until("return", || rig.returns() == 9);
        rig.hear_of_return();
        assert_eq!(rig.speaker.health(), Health::Working);
        fail(&mut rig, 1);
        assert_eq!(rig.speaker.health(), Health::Broken);
    }

    #[test]
    fn stopped_words_count_as_heard_only_if_some_of_them_were() {
        // The device holds 10 pieces before it plays the first.
        for (pieces, health) in [(3, Health::Broken), (12, Health::Working)] {
            let mut rig = Rig::new(Device::Playing);
            fail(&mut rig, 4);
            let hold = rig.sound.hold_words(pieces);
            rig.speaker.say(&"a".repeat(100), Manner::default());
            hold.wait();
            rig.speaker.stop();
            drop(hold);
            rig.speaker.wait(LONG);
            fail(&mut rig, 1);
            assert_eq!(rig.speaker.health(), health, "{pieces} pieces");
        }
    }

    #[test]
    fn a_voice_that_makes_no_sound_is_a_failure() {
        let mut rig = Rig::new(Device::Playing);
        for round in 1..=5 {
            until("working", || rig.speaker.health() == Health::Working);
            rig.speaker.say(
                if round == 2 {
                    FakeVoice::MUTE
                } else {
                    FakeVoice::FAILS
                },
                Manner::default(),
            );
            // The shell hears of it, and its next words are the next try.
            until("return", || rig.returns() == round);
        }
        rig.hears_of_the_failure();
    }

    #[test]
    fn a_stop_cuts_the_first_sound_short() {
        let sound = FakeSound::new(Device::Playing);
        let hold = sound.hold_words(10);
        let tone = vec![9999; PIECE * 1000];
        let mut rig =
            Rig::with_first_sound(sound, vec![FakeVoice::load()], |_| FirstSound::Chime(tone));
        rig.speaker.say("a", Manner::default());
        hold.wait();
        rig.speaker.stop();
        rig.speaker.say("b", Manner::default());
        drop(hold);
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard().trim_start_matches('c'), "b");
        let tone = rig.sound.heard_samples();
        let tone = tone.iter().filter(|sample| **sample == 9999).count();
        assert_eq!(tone, PIECE * 11);
    }

    #[test]
    fn the_sound_for_work_is_played_once_and_whole() {
        let rig = Rig::new(Device::Playing);
        until("voice", || rig.health() == Health::Working);
        rig.speaker.sound_working();
        let sound: Vec<i16> = tones::working(50).into_iter().filter(|s| *s != 0).collect();
        until("sound", || rig.sound.heard_samples().len() >= sound.len());
        a_while();
        assert!(rig.sound.heard_samples().starts_with(&sound));
        // At most a fade to silence.
        assert!(rig.sound.heard_samples().len() < sound.len() + PIECE);
        assert!(rig.events().is_empty());
    }

    #[test]
    fn words_and_a_stop_cut_the_sound_for_work_short() {
        for words in ["a", ""] {
            let mut rig = Rig::new(Device::Playing);
            until("voice", || rig.health() == Health::Working);
            let hold = rig.sound.hold_words(3);
            rig.speaker.sound_working();
            hold.wait();
            if words.is_empty() {
                rig.speaker.stop();
            } else {
                rig.speaker.say(words, Manner::default());
            }
            drop(hold);
            a_while();
            assert_eq!(rig.sound.heard(), words);
            // The piece being played may still come, and the fade.
            let most = PIECE * 5 + words.len() * PIECE;
            assert!(rig.sound.heard_samples().len() <= most, "{words:?}");
        }
    }

    #[test]
    fn a_lost_sound_for_work_counts_for_nothing() {
        let rig = Rig::new(Device::Playing);
        until("voice", || rig.health() == Health::Working);
        rig.sound.set(Device::RunsDryAfter(2));
        for _ in 0..FAILURES + 1 {
            rig.speaker.sound_working();
            until("it ends", || {
                rig.speaker.shared.working.lock().unwrap().is_none()
            });
        }
        assert_eq!(rig.health(), Health::Working);
        assert_eq!(rig.returns(), 0);
        // Nor does it come later, when a missing device is back.
        rig.sound.set(Device::Absent);
        until("device", || rig.health() == Health::NoDevice);
        let before = rig.sound.heard_samples().len();
        rig.speaker.sound_working();
        a_while();
        rig.sound.set(Device::Playing);
        until("working", || rig.health() == Health::Working);
        a_while();
        assert_eq!(rig.sound.heard_samples().len(), before);
    }

    #[test]
    fn a_missing_device_is_waited_for() {
        let rig = Rig::new(Device::Absent);
        until("voice", || rig.health() == Health::NoDevice);
        a_while();
        assert_eq!(rig.health(), Health::NoDevice);
        rig.sound.set(Device::Playing);
        until("working", || rig.health() == Health::Working);
        // The first time is a start, not a return.
        assert_eq!(rig.returns(), 0);
    }

    #[test]
    fn the_first_words_wait_for_the_device() {
        let mut rig = Rig::new(Device::Absent);
        rig.speaker.say("abc", Manner::default());
        a_while();
        assert_eq!(rig.events(), ["queued 1"]);
        rig.sound.set(Device::Playing);
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "abc");
        assert_eq!(rig.events(), ["queued 1", "started 1", "finished 1"]);
    }

    #[test]
    fn a_stop_works_while_the_device_is_missing() {
        let mut rig = Rig::new(Device::Absent);
        rig.speaker.say("abc", Manner::default());
        // By now the thread is busy with the device.
        a_while();
        rig.speaker.stop();
        rig.speaker.wait(LONG);
        assert_eq!(rig.events(), ["queued 1", "cancelled 1"]);
        rig.sound.set(Device::Playing);
        until("working", || rig.health() == Health::Working);
        assert_eq!(rig.sound.heard(), "");
    }

    #[test]
    fn words_cut_off_by_a_lost_device_never_resume() {
        for device in [
            Device::Absent,
            Device::Broken,
            Device::RunsDry,
            Device::Unsure,
        ] {
            let mut rig = Rig::new(Device::Playing);
            let hold = rig.sound.hold_words(20);
            rig.speaker.say(&"a".repeat(100), Manner::default());
            hold.wait();
            rig.sound.set(device);
            drop(hold);
            rig.speaker.wait(LONG);
            assert_eq!(rig.events(), ["queued 1", "started 1", "failed 1"]);

            // Until the shell knows that the device is back, its words may be
            // out of date.
            rig.sound.set(Device::Playing);
            until("return", || rig.returns() == 1);
            rig.speaker.say("b", Manner::default());
            rig.speaker.wait(LONG);
            assert!(rig.has("failed 2") && !rig.has("started 2"));

            rig.hear_of_return();
            rig.speaker.say("c", Manner::default());
            rig.speaker.wait(LONG);
            assert!(rig.has("finished 3"), "{device:?}");
            assert!(rig.sound.heard().trim_start_matches('a') == "c");
            assert_eq!(rig.returns(), 1);
        }
    }

    #[test]
    fn another_device_gets_the_words_after_it_has_proved_itself() {
        let mut rig = Rig::new(Device::Playing);
        rig.speaker.say("a", Manner::default());
        rig.speaker.wait(LONG);
        // The one before answers the key at once.
        rig.speaker.sound_working();
        rig.use_devices(&[FakeSound::OTHER, FakeSound::USUAL]);
        until("return", || rig.returns() == 1);
        assert_eq!(rig.returns.lock().unwrap()[0].device, FakeSound::OTHER);
        assert_eq!(rig.sound.name(), FakeSound::OTHER);
        // Except for what was still in it, which is the end of the fading note.
        let note = tones::working(50).len();
        assert!(rig.sound.heard_samples().len() > note * 3 / 10);
        rig.hear_of_return();
        rig.speaker.say("b", Manner::default());
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "ab");
    }

    #[test]
    fn a_device_that_is_not_there_gives_way_to_the_next_one() {
        let mut rig = Rig::new(Device::Playing);
        rig.use_devices(&[FakeSound::MISSING, "plughw:Gone,0", FakeSound::USUAL]);
        until("return", || rig.returns() == 1);
        assert_eq!(rig.returns.lock().unwrap()[0].device, FakeSound::USUAL);
        rig.hear_of_return();
        rig.speaker.say("a", Manner::default());
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "a");
    }

    #[test]
    fn a_device_that_plays_does_not_count_once_another_is_asked_for() {
        let mut rig = Rig::new(Device::Playing);
        rig.use_devices(&[FakeSound::OTHER]);
        until("return", || rig.returns() == 1);
        let late = rig.returns.lock().unwrap()[0].clone();
        rig.use_devices(&[FakeSound::USUAL]);
        assert!(!rig.speaker.returned(&late));
        until("return", || rig.returns() == 2);
        rig.hear_of_return();
    }

    #[test]
    fn a_new_list_does_not_disturb_a_device_that_plays() {
        let mut rig = Rig::new(Device::Playing);
        let hold = rig.sound.hold_words(20);
        rig.speaker.say(&"a".repeat(30), Manner::default());
        hold.wait();
        rig.use_devices(&[FakeSound::USUAL, FakeSound::OTHER]);
        drop(hold);
        rig.speaker.say("b", Manner::default());
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "a".repeat(30) + "b");
        assert_eq!(rig.returns(), 0);

        // The new device counts.
        rig.sound.unplug(FakeSound::USUAL);
        until("return", || rig.returns() == 1);
        assert_eq!(rig.sound.name(), FakeSound::OTHER);
        // It is asked for before the shell knows that it plays already.
        rig.use_devices(&[FakeSound::OTHER]);
        let late = rig.returns.lock().unwrap()[0].clone();
        assert!(!rig.speaker.returned(&late) && rig.speaker.is_changing());
        until("return", || rig.returns() == 2);
        rig.hear_of_return();
        rig.speaker.say("c", Manner::default());
        rig.speaker.wait(LONG);
        assert!(rig.sound.heard().ends_with('c'));
    }

    #[test]
    fn a_gap_in_silence_is_not_a_loss() {
        let mut rig = Rig::new(Device::Playing);
        rig.speaker.say("a", Manner::default());
        rig.speaker.wait(LONG);
        rig.sound.set(Device::RunsDry);
        a_while();
        rig.sound.set(Device::Playing);
        rig.speaker.say("b", Manner::default());
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "ab");
        assert_eq!(rig.returns(), 0);
    }

    #[test]
    fn words_are_started_only_when_the_device_has_taken_some() {
        let mut rig = Rig::new(Device::Playing);
        let hold = rig.sound.hold_words(0);
        rig.speaker.say("ab", Manner::default());
        hold.wait();
        assert_eq!(rig.events(), ["queued 1"]);
        drop(hold);
        rig.speaker.wait(LONG);
        assert_eq!(rig.events(), ["queued 1", "started 1", "finished 1"]);
    }

    #[test]
    fn words_are_finished_only_when_the_device_has_played_them() {
        let mut rig = Rig::new(Device::Playing);
        // The device has taken both letters and some silence. It plays a letter
        // only after it got ten more pieces.
        let hold = rig.sound.hold_words(5);
        let heard = rig.speaker.say("ab", Manner::default());
        hold.wait();
        assert_eq!(rig.events(), ["queued 1", "started 1"]);
        assert!(!heard.was_heard() && !heard.is_over());
        drop(hold);
        rig.speaker.wait(LONG);
        assert!(rig.has("finished 1"));
        assert!(heard.was_heard() && heard.is_over());
        assert_eq!(rig.sound.heard(), "ab");
    }

    /// Eleven pieces of sound, with a letter of two bytes in each word.
    const WORDS: &str = "éa bü cß";

    #[test]
    fn tells_which_word_is_heard() {
        let mut rig = Rig::new(Device::Playing);
        let progress = rig.speaker.say(WORDS, Manner::default());
        rig.speaker.wait(LONG);
        assert_eq!(&WORDS[progress.reached()..], "cß");
        assert!(progress.is_over() && progress.was_heard());

        // The device holds ten pieces, so it has words that nobody heard yet.
        // The silence before them counts for nothing.
        for (taken, word) in [(8, 0), (14, 0), (16, 4), (20, 8)] {
            let mut rig = Rig::new(Device::Playing);
            let hold = rig.sound.hold_words(taken);
            let progress = rig.speaker.say(WORDS, Manner::default());
            hold.wait();
            assert_eq!(progress.reached(), word, "{taken} pieces taken");
            assert!(!progress.is_over());
            rig.speaker.stop();
            drop(hold);
            rig.speaker.wait(LONG);
            assert!(progress.is_over() && !progress.was_heard());
            assert!(progress.reached() <= word + 4, "{taken} pieces taken");
        }
    }

    #[test]
    fn a_pause_holds_the_words_until_the_person_goes_on() {
        let mut rig = Rig::new(Device::Playing);
        let words = format!("{WORDS} {}", "x".repeat(40));
        // Nothing is being said, so there is nothing to hold.
        rig.speaker.pause_or_go_on();
        rig.speaker.say("a", Manner::default());
        rig.speaker.wait(LONG);

        let hold = rig.sound.hold_words(14);
        let progress = rig.speaker.say(&words, Manner::default());
        hold.wait();
        rig.speaker.pause_or_go_on();
        drop(hold);
        a_while();
        let heard = rig.sound.heard();
        a_while();
        assert_eq!(rig.sound.heard(), heard);
        assert!(!progress.is_over() && progress.reached() == 12);
        assert_eq!(rig.health(), Health::Working);
        rig.speaker.pause_or_go_on();
        rig.speaker.wait(LONG);
        assert!(progress.was_heard());
        // Each letter came once.
        let letters = words.len() * LETTER;
        let (fade, all) = (PIECE, rig.sound.heard_samples().len() - LETTER);
        assert!((letters..letters + fade).contains(&all), "{all}");

        // A stop and new words end a pause.
        for stop in [true, false] {
            let hold = rig.sound.hold_words(5);
            rig.speaker.say(&words, Manner::default());
            hold.wait();
            rig.speaker.pause_or_go_on();
            drop(hold);
            a_while();
            if stop {
                rig.speaker.stop();
            }
            assert!(rig.speaker.say("b", Manner::default()).reached() == 0);
            rig.speaker.wait(LONG);
            assert!(rig.sound.heard().ends_with('b'));
        }
    }

    #[test]
    fn words_that_are_lost_go_no_further() {
        let mut rig = Rig::new(Device::Playing);
        let hold = rig.sound.hold_words(16);
        let progress = rig.speaker.say(WORDS, Manner::default());
        hold.wait();
        rig.sound.set(Device::Absent);
        drop(hold);
        rig.speaker.wait(LONG);
        assert!(progress.is_over() && !progress.was_heard());
        assert_eq!(progress.reached(), 4);
    }

    #[test]
    fn words_that_make_no_sound_have_failed() {
        for text in [FakeVoice::FAILS, FakeVoice::MUTE] {
            let mut rig = Rig::new(Device::Playing);
            rig.speaker.say(text, Manner::default());
            rig.speaker.wait(LONG);
            assert_eq!(rig.events(), ["queued 1", "failed 1"], "{text}");
        }
    }
}
