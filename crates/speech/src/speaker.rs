//! The speech queue.
//!
//! One thread makes and plays all sound. The shell only hands it words, so a
//! slow voice or a missing sound device never holds up the keyboard.
//!
//! The thread keeps the device running and plays silence between utterances.
//! Starting a stopped device costs time, and displays with speakers swallow
//! the first part of a sound that follows a pause.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::trace::monotonic_ms;
use crate::{SAMPLE_RATE, Sound, SpeechEvent, Trace, Voice};

/// The thread looks for a stop after this many samples: 5 milliseconds.
const PIECE: usize = SAMPLE_RATE as usize / 200;

/// Quieter than this is silence at the start of an utterance.
const SILENCE: u16 = 32;

enum Job {
    Say {
        id: u64,
        text: String,
        words_per_minute: u32,
    },
    Play(Vec<i16>),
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
    /// When the thread last showed a sign of life.
    alive_ms: AtomicU64,
}

impl Speaker {
    /// Starts the thread. The voice loads while the first sound plays.
    pub fn start<V: Voice + 'static>(
        make_voice: impl FnOnce() -> V + Send + 'static,
        sound: impl Sound + 'static,
        first_sound: Vec<i16>,
        trace: Trace,
    ) -> Self {
        let last_id = trace.last_id();
        let shared = Arc::new(Shared {
            trace,
            stopped_up_to: AtomicU64::new(last_id),
            done_up_to: AtomicU64::new(last_id),
            alive_ms: AtomicU64::new(monotonic_ms()),
        });
        let (jobs, inbox) = channel();
        let mut player = Player {
            sound,
            shared: shared.clone(),
            last_sample: 0,
        };
        thread::Builder::new()
            .name("speech".into())
            .spawn(move || {
                let voice = thread::spawn(make_voice);
                player.play(&first_sound);
                while !voice.is_finished() {
                    player.write(&[0; PIECE]);
                }
                player.run(voice.join().expect("no voice"), inbox);
            })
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
        self.send(Job::Say {
            id: self.last_id,
            text: text.into(),
            words_per_minute,
        });
    }

    /// Queues a sound that is not speech.
    pub fn play(&self, samples: Vec<i16>) {
        self.send(Job::Play(samples));
    }

    /// Silences everything said so far. Returns at once.
    pub fn stop(&self) {
        self.shared
            .stopped_up_to
            .store(self.last_id, Ordering::Release);
    }

    /// Waits until everything said so far has been heard or stopped.
    pub fn wait(&self, at_most: Duration) {
        let deadline = Instant::now() + at_most;
        while self.shared.done_up_to.load(Ordering::Acquire) < self.last_id
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whether the speech thread is still going round.
    pub fn is_alive(&self) -> bool {
        let silent_for =
            monotonic_ms().saturating_sub(self.shared.alive_ms.load(Ordering::Relaxed));
        silent_for < 2000
    }

    fn send(&self, job: Job) {
        // The thread ends only by a panic, and that ends the whole process.
        let _ = self.jobs.send(job);
    }
}

struct Player<S> {
    sound: S,
    shared: Arc<Shared>,
    last_sample: i16,
}

impl<S: Sound> Player<S> {
    fn run(&mut self, mut voice: impl Voice, inbox: Receiver<Job>) {
        loop {
            match inbox.try_recv() {
                Ok(Job::Say {
                    id,
                    text,
                    words_per_minute,
                }) => {
                    let end = self.say(&mut voice, id, &text, words_per_minute);
                    self.shared.trace.speech(end, id, &text);
                    self.shared.done_up_to.store(id, Ordering::Release);
                }
                Ok(Job::Play(samples)) => self.play(&samples),
                Err(TryRecvError::Empty) => self.write(&[0; PIECE]),
                Err(TryRecvError::Disconnected) => return,
            }
        }
    }

    fn say(&mut self, voice: &mut impl Voice, id: u64, text: &str, speed: u32) -> SpeechEvent {
        if self.is_stopped(id) {
            return SpeechEvent::Cancelled;
        }
        // Voices begin with silence that the person would have to wait through.
        let mut in_leading_silence = true;
        voice.speak(text, speed, &mut |mut samples| {
            if in_leading_silence {
                let Some(first) = samples.iter().position(|s| s.unsigned_abs() > SILENCE) else {
                    return self.unless_stopped(id);
                };
                samples = &samples[first..];
                in_leading_silence = false;
                if self.is_stopped(id) {
                    return ControlFlow::Break(());
                }
                self.shared.trace.speech(SpeechEvent::Started, id, text);
            }
            for piece in samples.chunks(PIECE) {
                self.unless_stopped(id)?;
                self.write(piece);
            }
            ControlFlow::Continue(())
        });
        if self.is_stopped(id) {
            self.fade_out();
            return SpeechEvent::Cancelled;
        }
        // Push the last words out of the device before calling them heard.
        let mut left = self.sound.delay();
        while left > 0 && !self.is_stopped(id) {
            self.write(&[0; PIECE]);
            left = left.saturating_sub(PIECE);
        }
        SpeechEvent::Finished
    }

    fn play(&mut self, samples: &[i16]) {
        samples.chunks(PIECE).for_each(|piece| self.write(piece));
    }

    /// Goes to silence in 2 milliseconds. A hard cut would click.
    fn fade_out(&mut self) {
        let from = i32::from(self.last_sample);
        let steps = PIECE as i32 * 2 / 5;
        let ramp: Vec<i16> = (1..=steps)
            .map(|step| (from * (steps - step) / steps) as i16)
            .collect();
        self.write(&ramp);
    }

    /// Gives the samples to the device, however long it takes to be ready.
    fn write(&mut self, samples: &[i16]) {
        loop {
            self.shared
                .alive_ms
                .store(monotonic_ms(), Ordering::Relaxed);
            if self.sound.write(samples).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.last_sample = samples.last().copied().unwrap_or(self.last_sample);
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
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// Keeps what it was given. While `gate` is locked it takes nothing.
    #[derive(Clone, Default)]
    struct FakeSound {
        played: Arc<Mutex<Vec<i16>>>,
        gate: Arc<Mutex<()>>,
    }

    impl Sound for FakeSound {
        fn write(&mut self, samples: &[i16]) -> Result<(), String> {
            drop(self.gate.lock().unwrap());
            let loud = samples.iter().filter(|sample| **sample != 0);
            self.played.lock().unwrap().extend(loud);
            Ok(())
        }

        fn delay(&self) -> usize {
            PIECE
        }
    }

    /// "Speaks" each character as one piece of one value, after some silence.
    struct FakeVoice;

    impl Voice for FakeVoice {
        fn speak(
            &mut self,
            text: &str,
            _speed: u32,
            out: &mut dyn FnMut(&[i16]) -> ControlFlow<()>,
        ) {
            let silence = [0; PIECE * 2];
            let _ = out(&silence).is_continue()
                && text
                    .bytes()
                    .all(|byte| out(&[i16::from(byte) * 100; PIECE]).is_continue());
        }
    }

    struct Rig {
        speaker: Speaker,
        sound: FakeSound,
        trace: PathBuf,
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let trace = std::env::temp_dir()
                .join(format!("headland-speaker-{}-{name}", std::process::id()));
            let sound = FakeSound::default();
            let speaker = Speaker::start(
                || FakeVoice,
                sound.clone(),
                Vec::new(),
                Trace::to_file(&trace).unwrap(),
            );
            Self {
                speaker,
                sound,
                trace,
            }
        }

        /// The characters that were played whole.
        fn heard(&self) -> String {
            self.sound
                .played
                .lock()
                .unwrap()
                .chunk_by(|a, b| a == b)
                .filter(|run| run.len() == PIECE)
                .map(|run| (run[0] / 100) as u8 as char)
                .collect()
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
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.trace);
        }
    }

    #[test]
    fn says_everything_in_order() {
        let mut rig = Rig::new("order");
        rig.speaker.say("abc", 175);
        rig.speaker.say("de", 175);
        rig.speaker.wait(Duration::from_secs(5));
        assert_eq!(rig.heard(), "abcde");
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
        assert!(rig.speaker.is_alive());
    }

    #[test]
    fn a_stop_silences_what_came_before_and_nothing_after() {
        let mut rig = Rig::new("stop");
        let gate = rig.sound.gate.clone();
        let hold = gate.lock().unwrap();
        rig.speaker.say("abc", 175);
        rig.speaker.say("de", 175);
        rig.speaker.stop();
        rig.speaker.say("fg", 175);
        drop(hold);
        rig.speaker.wait(Duration::from_secs(5));
        assert_eq!(rig.heard(), "fg");
        assert_eq!(
            rig.events(),
            [
                "queued 1",
                "queued 2",
                "queued 3",
                "cancelled 1",
                "cancelled 2",
                "started 3",
                "finished 3"
            ]
        );
    }

    #[test]
    fn a_stop_cuts_words_short() {
        let mut rig = Rig::new("cut");
        let long = "a".repeat(100_000);
        rig.speaker.say(&long, 175);
        while rig.sound.played.lock().unwrap().is_empty() {
            thread::yield_now();
        }
        rig.speaker.stop();
        rig.speaker.say("b", 175);
        rig.speaker.wait(Duration::from_secs(5));
        assert!(rig.events().contains(&"cancelled 1".into()));
        assert!(rig.heard().ends_with('b'));
        let samples = rig.sound.played.lock().unwrap();
        assert!(samples.len() < long.len() * PIECE);
        // The fade leads down to silence without a jump.
        let a = i16::from(b'a') * 100;
        let fade: Vec<i16> = samples
            .iter()
            .copied()
            .filter(|sample| *sample != a && *sample != i16::from(b'b') * 100)
            .collect();
        assert!(fade.len() > 30 && fade.is_sorted_by(|x, y| x >= y));
    }
}
