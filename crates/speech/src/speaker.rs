//! The speech queue.
//!
//! One thread makes and plays all sound. The shell only hands it words, so a
//! slow voice or a missing sound device never holds up the keyboard.
//!
//! The thread keeps the device running and plays silence between utterances.
//! Starting a stopped device costs time, and displays with speakers swallow
//! the first part of a sound that follows a pause.
//!
//! If the device goes away, what it was saying is lost. The thread does not
//! pick up in the middle of a sentence when the device returns. It tells the
//! shell, and the shell says where the person is.

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::trace::monotonic_ms;
use crate::{NoSound, SAMPLE_RATE, Sound, SpeechEvent, Trace, Voice};

/// The thread looks for a stop after this many samples: 5 milliseconds.
const PIECE: usize = SAMPLE_RATE as usize / 200;

/// Quieter than this is silence at the start of an utterance.
const SILENCE: u16 = 32;

/// How long the thread may go without a sign that sound works.
const PATIENCE: Duration = Duration::from_secs(2);

/// How long to wait before trying a device again: short at first, because at
/// startup every moment counts, and longer once it has been away for a while.
const RETRY: Duration = Duration::from_millis(10);
const RETRY_LATER: Duration = Duration::from_millis(100);
const TRIES_BEFORE_LATER: u32 = 500;

enum Job {
    Say {
        id: u64,
        text: String,
        words_per_minute: u32,
    },
    Play(Vec<i16>),
}

/// Whether the person can hear anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// The voice is loaded and the device is taking sound.
    Working,
    /// The voice is loaded, but there is no device to play on. Starting again
    /// would not help: the thread carries on by itself once there is one.
    NoDevice,
    /// The voice or the device is not ready, hangs or keeps failing.
    Failing,
}

pub struct Speaker {
    jobs: Sender<Job>,
    shared: Arc<Shared>,
    last_id: u64,
}

struct Shared {
    trace: Trace,
    /// Utterances up to this id must not be heard any more.
    stopped_up_to: AtomicU64,
    /// Utterances up to this id are over.
    done_up_to: AtomicU64,
    /// Whether the voice is loaded and the last words did not fail.
    voice_works: AtomicBool,
    /// When the device last took sound, and when it was last found absent.
    /// Zero is never.
    played_ms: AtomicU64,
    absent_ms: AtomicU64,
}

impl Speaker {
    /// Starts the thread. The voice loads while the first sound plays.
    /// `on_return` is called when a device that went away takes sound again.
    pub fn start<V: Voice + 'static>(
        load_voice: impl FnOnce() -> V + Send + 'static,
        sound: impl Sound + 'static,
        first_sound: Vec<i16>,
        trace: Trace,
        on_return: impl FnMut() + Send + 'static,
    ) -> Self {
        let last_id = trace.last_id();
        let shared = Arc::new(Shared {
            trace,
            stopped_up_to: AtomicU64::new(last_id),
            done_up_to: AtomicU64::new(last_id),
            voice_works: AtomicBool::new(false),
            played_ms: AtomicU64::new(0),
            absent_ms: AtomicU64::new(0),
        });
        let (jobs, inbox) = channel();
        let mut player = Player {
            sound,
            shared: shared.clone(),
            inbox,
            queue: VecDeque::from([Job::Play(first_sound)]),
            device: DeviceState::NotYet,
            on_return,
            last_sample: 0,
        };
        thread::Builder::new()
            .name("speech".into())
            .spawn(move || player.run(thread::spawn(load_voice)))
            .expect("no thread for speech");
        Self {
            jobs,
            shared,
            last_id,
        }
    }

    pub fn trace(&self) -> &Trace {
        &self.shared.trace
    }

    /// Queues words behind anything that is still to be said.
    pub fn say(&mut self, text: &str, words_per_minute: u32) {
        self.last_id += 1;
        self.shared
            .trace
            .speech(SpeechEvent::Queued, self.last_id, text);
        // The thread ends only by a panic, and that ends the whole process.
        let _ = self.jobs.send(Job::Say {
            id: self.last_id,
            text: text.into(),
            words_per_minute,
        });
    }

    /// Silences everything said so far. Returns at once.
    pub fn stop(&self) {
        self.shared
            .stopped_up_to
            .store(self.last_id, Ordering::Release);
    }

    /// Waits until everything said so far is over, heard or not.
    pub fn wait(&self, at_most: Duration) {
        let deadline = Instant::now() + at_most;
        while self.shared.done_up_to.load(Ordering::Acquire) < self.last_id
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn health(&self) -> Health {
        self.health_within(PATIENCE)
    }

    fn health_within(&self, patience: Duration) -> Health {
        let recent = |time: &AtomicU64| {
            let time = time.load(Ordering::Relaxed);
            time != 0 && monotonic_ms().saturating_sub(time) < patience.as_millis() as u64
        };
        if !self.shared.voice_works.load(Ordering::Relaxed) {
            Health::Failing
        } else if recent(&self.shared.played_ms) {
            Health::Working
        } else if recent(&self.shared.absent_ms) {
            Health::NoDevice
        } else {
            Health::Failing
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeviceState {
    /// Nothing has been played since the start. Words wait for the device.
    NotYet,
    Playing,
    /// It worked before. Words fail until it is back.
    Lost,
}

struct Player<S, F> {
    sound: S,
    shared: Arc<Shared>,
    inbox: Receiver<Job>,
    queue: VecDeque<Job>,
    device: DeviceState,
    on_return: F,
    last_sample: i16,
}

impl<S: Sound, F: FnMut()> Player<S, F> {
    fn run<V: Voice>(&mut self, loading: JoinHandle<V>) {
        let mut loading = Some(loading);
        let mut voice = None;
        let mut tries = 0;
        loop {
            if loading.as_ref().is_some_and(JoinHandle::is_finished) {
                voice = loading.take().map(|done| done.join().expect("no voice"));
                self.shared.voice_works.store(true, Ordering::Relaxed);
            }
            loop {
                match self.inbox.try_recv() {
                    Ok(job) => self.queue.push_back(job),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            self.drop_what_nobody_will_hear();
            // Words start only once the device has shown that it takes sound.
            if self.device != DeviceState::Playing {
                if self.write(&[0; PIECE]).is_ok() {
                    tries = 0;
                } else {
                    tries += 1;
                    thread::sleep(if tries < TRIES_BEFORE_LATER {
                        RETRY
                    } else {
                        RETRY_LATER
                    });
                }
                continue;
            }
            let words_first = matches!(self.queue.front(), Some(Job::Say { .. }));
            let next = if words_first && voice.is_none() {
                None
            } else {
                self.queue.pop_front()
            };
            match (next, &mut voice) {
                (Some(Job::Play(samples)), _) => {
                    let _ = samples
                        .chunks(PIECE)
                        .try_for_each(|piece| self.write(piece));
                }
                (
                    Some(Job::Say {
                        id,
                        text,
                        words_per_minute,
                    }),
                    Some(voice),
                ) => {
                    let end = self.say(voice, id, &text, words_per_minute);
                    self.end(end, id, &text);
                }
                _ => {
                    let _ = self.write(&[0; PIECE]);
                }
            }
        }
    }

    /// Takes words out of the queue that were stopped, or that come while the
    /// device is lost. Says so at once, so that nobody waits for them.
    fn drop_what_nobody_will_hear(&mut self) {
        let lost = self.device == DeviceState::Lost;
        for job in std::mem::take(&mut self.queue) {
            match job {
                Job::Say { id, text, .. } if self.is_stopped(id) => {
                    self.end(SpeechEvent::Cancelled, id, &text);
                }
                Job::Say { id, text, .. } if lost => self.end(SpeechEvent::Failed, id, &text),
                Job::Play(_) if lost => {}
                job => self.queue.push_back(job),
            }
        }
    }

    fn end(&self, event: SpeechEvent, id: u64, text: &str) {
        self.shared.trace.speech(event, id, text);
        self.shared.done_up_to.store(id, Ordering::Release);
    }

    fn say(&mut self, voice: &mut impl Voice, id: u64, text: &str, speed: u32) -> SpeechEvent {
        // Voices begin with silence that the person would have to wait through.
        let mut started = false;
        let mut lost = false;
        let result = voice.speak(text, speed, &mut |mut samples| {
            if !started {
                let Some(first) = samples.iter().position(|s| s.unsigned_abs() > SILENCE) else {
                    return self.unless_stopped(id);
                };
                samples = &samples[first..];
            }
            for piece in samples.chunks(PIECE) {
                self.unless_stopped(id)?;
                if self.write(piece).is_err() {
                    lost = true;
                    return ControlFlow::Break(());
                }
                if !started {
                    started = true;
                    self.shared.trace.speech(SpeechEvent::Started, id, text);
                }
            }
            ControlFlow::Continue(())
        });
        if self.is_stopped(id) {
            if started && !lost {
                self.fade_out();
            }
            return SpeechEvent::Cancelled;
        }
        if lost {
            return SpeechEvent::Failed;
        }
        if let Err(problem) = &result {
            eprintln!("could not say {} characters: {problem}", text.len());
        }
        // Text without a letter or digit may rightly make no sound.
        let mute = !started && text.contains(char::is_alphanumeric);
        self.shared
            .voice_works
            .store(result.is_ok() && !mute, Ordering::Relaxed);
        if result.is_err() || !started {
            return SpeechEvent::Failed;
        }
        self.play_out(id)
    }

    /// Sends silence behind the last words until nothing but that silence is
    /// waiting in the device.
    fn play_out(&mut self, id: u64) -> SpeechEvent {
        let mut silence = 0;
        loop {
            match self.sound.waiting() {
                Ok(waiting) if waiting <= silence => return SpeechEvent::Finished,
                Ok(_) => {}
                Err(_) => return SpeechEvent::Failed,
            }
            if self.is_stopped(id) {
                return SpeechEvent::Cancelled;
            }
            if self.write(&[0; PIECE]).is_err() {
                return SpeechEvent::Failed;
            }
            silence += PIECE;
        }
    }

    /// Goes to silence in 2 milliseconds. A hard cut would click.
    fn fade_out(&mut self) {
        let from = i32::from(self.last_sample);
        let steps = PIECE as i32 * 2 / 5;
        let ramp: Vec<i16> = (1..=steps)
            .map(|step| (from * (steps - step) / steps) as i16)
            .collect();
        let _ = self.write(&ramp);
    }

    /// Gives the samples to the device and notes how it is.
    fn write(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        let result = self.sound.write(samples);
        match result {
            Ok(()) => {
                self.shared
                    .played_ms
                    .store(monotonic_ms(), Ordering::Relaxed);
                self.last_sample = samples.last().copied().unwrap_or(self.last_sample);
                if self.device == DeviceState::Lost {
                    (self.on_return)();
                }
                self.device = DeviceState::Playing;
            }
            Err(problem) => {
                if problem == NoSound::Absent {
                    self.shared
                        .absent_ms
                        .store(monotonic_ms(), Ordering::Relaxed);
                }
                if self.device == DeviceState::Playing {
                    self.device = DeviceState::Lost;
                }
            }
        }
        result
    }

    fn is_stopped(&self, id: u64) -> bool {
        id <= self.shared.stopped_up_to.load(Ordering::Acquire)
    }

    fn unless_stopped(&self, id: u64) -> ControlFlow<()> {
        if self.is_stopped(id) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Device, FakeSound, FakeVoice};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    struct Rig {
        speaker: Speaker,
        sound: FakeSound,
        trace: PathBuf,
        returns: Arc<AtomicUsize>,
    }

    impl Rig {
        fn new(name: &str, device: Device) -> Self {
            Self::with_voice(name, device, || FakeVoice)
        }

        fn with_voice(
            name: &str,
            device: Device,
            load: impl FnOnce() -> FakeVoice + Send + 'static,
        ) -> Self {
            let trace = std::env::temp_dir()
                .join(format!("headland-speaker-{}-{name}", std::process::id()));
            let sound = FakeSound::new(device);
            let returns = Arc::new(AtomicUsize::new(0));
            let count = returns.clone();
            let speaker = Speaker::start(
                load,
                sound.clone(),
                Vec::new(),
                Trace::to_file(&trace).unwrap(),
                move || {
                    count.fetch_add(1, Ordering::SeqCst);
                },
            );
            Self {
                speaker,
                sound,
                trace,
                returns,
            }
        }

        /// The trace as "event id", in order.
        fn events(&self) -> Vec<String> {
            let trace = std::fs::read_to_string(&self.trace).unwrap();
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

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.trace);
        }
    }

    const LONG: Duration = Duration::from_secs(5);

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
        let mut rig = Rig::new("order", Device::Playing);
        rig.speaker.say("abc", 175);
        rig.speaker.say("de", 175);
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
        assert_eq!(rig.returns.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_stop_silences_what_came_before_and_nothing_after() {
        // Nothing can be spoken before the voice is there.
        let gate = Arc::new(Mutex::new(()));
        let hold = gate.lock().unwrap();
        let voice_gate = gate.clone();
        let mut rig = Rig::with_voice("stop", Device::Playing, move || {
            drop(voice_gate.lock().unwrap());
            FakeVoice
        });
        rig.speaker.say("abc", 175);
        rig.speaker.say("de", 175);
        rig.speaker.stop();
        rig.speaker.say("fg", 175);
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
        let mut rig = Rig::new("cut", Device::Playing);
        let long = "a".repeat(100_000);
        rig.speaker.say(&long, 175);
        until("first sound", || !rig.sound.heard_samples().is_empty());
        rig.speaker.stop();
        rig.speaker.say("b", 175);
        rig.speaker.wait(LONG);
        assert!(rig.has("cancelled 1"));
        assert!(rig.sound.heard().ends_with('b'));
        assert!(rig.sound.heard().len() < long.len());
        // The fade leads down to silence without a jump.
        let (a, b) = (i16::from(b'a') * 100, i16::from(b'b') * 100);
        let mut fade = rig.sound.heard_samples();
        fade.retain(|sample| *sample != a && *sample != b);
        assert!(fade.len() > 30 && fade.is_sorted_by(|x, y| x >= y));
    }

    #[test]
    fn a_voice_that_never_loads_is_a_failure() {
        let gate = Arc::new(Mutex::new(()));
        let _hold = gate.lock().unwrap();
        let voice_gate = gate.clone();
        let rig = Rig::with_voice("no-voice", Device::Playing, move || {
            drop(voice_gate.lock().unwrap());
            FakeVoice
        });
        a_while();
        assert_eq!(rig.health(), Health::Failing);
    }

    #[test]
    fn a_device_that_fails_or_hangs_is_a_failure() {
        for device in [Device::Broken, Device::Hung] {
            let rig = Rig::new("failing", Device::Playing);
            until("working", || rig.health() == Health::Working);
            rig.sound.set(device);
            until("failing", || rig.health() == Health::Failing);
            a_while();
            assert_eq!(rig.health(), Health::Failing, "{device:?}");
            rig.sound.set(Device::Playing);
            until("working again", || rig.health() == Health::Working);
        }
    }

    #[test]
    fn a_missing_device_is_waited_for() {
        let rig = Rig::new("missing", Device::Absent);
        until("voice", || rig.health() == Health::NoDevice);
        a_while();
        assert_eq!(rig.health(), Health::NoDevice);
        rig.sound.set(Device::Playing);
        until("working", || rig.health() == Health::Working);
        // The first time is a start, not a return.
        assert_eq!(rig.returns.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_first_words_wait_for_the_device() {
        let mut rig = Rig::new("first", Device::Absent);
        rig.speaker.say("abc", 175);
        a_while();
        assert_eq!(rig.events(), ["queued 1"]);
        rig.sound.set(Device::Playing);
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "abc");
        assert_eq!(rig.events(), ["queued 1", "started 1", "finished 1"]);
    }

    #[test]
    fn a_stop_works_while_the_device_is_missing() {
        let mut rig = Rig::new("stop-missing", Device::Absent);
        rig.speaker.say("abc", 175);
        // By now the thread is busy with the device.
        a_while();
        rig.speaker.stop();
        rig.speaker.wait(LONG);
        assert_eq!(rig.events(), ["queued 1", "cancelled 1"]);
        rig.sound.set(Device::Playing);
        until("working", || rig.health() == Health::Working);
        a_while();
        assert_eq!(rig.sound.heard(), "");
    }

    #[test]
    fn words_cut_off_by_a_lost_device_never_resume() {
        let mut rig = Rig::new("lost", Device::Playing);
        rig.speaker.say(&"a".repeat(200_000), 175);
        until("first sound", || !rig.sound.heard_samples().is_empty());
        rig.sound.set(Device::Absent);
        rig.speaker.wait(LONG);
        assert_eq!(rig.events(), ["queued 1", "started 1", "failed 1"]);
        let heard = rig.sound.heard();
        // Nobody can hear these, and they would be out of date later.
        rig.speaker.say("b", 175);
        rig.speaker.wait(LONG);
        assert!(rig.has("failed 2") && !rig.has("started 2"));

        rig.sound.set(Device::Playing);
        until("return", || rig.returns.load(Ordering::SeqCst) == 1);
        rig.speaker.say("c", 175);
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), heard + "c");
        assert_eq!(rig.returns.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn words_are_finished_only_when_the_device_has_played_them() {
        let mut rig = Rig::new("finished", Device::Playing);
        until("working", || rig.health() == Health::Working);
        rig.sound.set(Device::Paused);
        rig.speaker.say("ab", 175);
        until("start", || rig.has("started 1"));
        a_while();
        assert!(!rig.has("finished 1"), "{:?}", rig.events());
        rig.sound.set(Device::Playing);
        rig.speaker.wait(LONG);
        assert!(rig.has("finished 1"));
        assert_eq!(rig.sound.heard(), "ab");
    }

    #[test]
    fn words_that_make_no_sound_have_failed() {
        for text in [FakeVoice::FAILS, FakeVoice::MUTE] {
            let mut rig = Rig::new("mute", Device::Playing);
            rig.speaker.say(text, 175);
            rig.speaker.wait(LONG);
            assert_eq!(rig.events(), ["queued 1", "failed 1"], "{text}");
            assert_eq!(rig.health(), Health::Failing);
            rig.speaker.say("a", 175);
            rig.speaker.wait(LONG);
            assert_eq!(rig.health(), Health::Working);
        }
    }
}
