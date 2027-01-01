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

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::output::{Condition, Output, PIECE, Report};
use crate::{Sound, SpeechEvent, Trace, Voice};

/// Quieter than this is silence at the start of an utterance.
const SILENCE: u16 = 32;

/// How long the device may go without an answer.
const PATIENCE: Duration = Duration::from_secs(2);

/// How long to wait before trying a device again.
const RETRY: Duration = Duration::from_millis(20);

struct Job {
    id: u64,
    /// Of the sound device, as far as the shell knew.
    generation: u64,
    text: String,
    words_per_minute: u32,
    heard: Arc<AtomicBool>,
}

/// Whether the person can hear anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// The voice is loaded and the device plays.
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
    generation: u64,
}

struct Shared {
    trace: Trace,
    /// Utterances up to this id must not be heard any more.
    stopped_up_to: AtomicU64,
    /// Utterances up to this id are over.
    done_up_to: AtomicU64,
    /// Whether the voice is loaded and made sound the last time.
    voice_works: AtomicBool,
    device: Arc<Report>,
}

impl Speaker {
    /// Starts the thread. It opens the sound device, makes the first sound and
    /// plays it, while the voice loads on a thread of its own. The first `stop`
    /// cuts the first sound short.
    ///
    /// `on_return` is called each time a device that was lost plays again. Pass
    /// its number to `returned`, or nothing more will be heard. It is called
    /// once more if nothing was said since and words have failed before: only
    /// other words can show that they work again.
    pub fn start<V: Voice + 'static, S: Sound>(
        load_voice: impl FnOnce() -> V + Send + 'static,
        open_sound: impl FnOnce() -> S + Send + 'static,
        first_sound: impl FnOnce() -> Vec<i16> + Send + 'static,
        trace: Trace,
        on_return: impl FnMut(u64) + Send + 'static,
    ) -> Self {
        let last_id = trace.last_id();
        let shared = Arc::new(Shared {
            trace,
            stopped_up_to: AtomicU64::new(last_id),
            done_up_to: AtomicU64::new(last_id),
            voice_works: AtomicBool::new(false),
            device: Arc::new(Report::new()),
        });
        let (jobs, inbox) = channel();
        let for_player = shared.clone();
        thread::Builder::new()
            .name("speech".into())
            .spawn(move || {
                let loading = thread::spawn(load_voice);
                let mut player = Player {
                    output: Output::new(open_sound(), for_player.device.clone(), on_return),
                    shared: for_player,
                    inbox,
                    queue: VecDeque::new(),
                };
                player.run(loading, &first_sound(), last_id);
            })
            .expect("no thread for speech");
        Self {
            jobs,
            shared,
            last_id,
            generation: 0,
        }
    }

    pub fn trace(&self) -> &Trace {
        &self.shared.trace
    }

    /// Queues words behind anything that is still to be said. The answer turns
    /// true once the device has played them to the end.
    pub fn say(&mut self, text: &str, words_per_minute: u32) -> Arc<AtomicBool> {
        self.last_id += 1;
        self.shared
            .trace
            .speech(SpeechEvent::Queued, self.last_id, text);
        let heard = Arc::new(AtomicBool::new(false));
        // The thread ends only by a panic, and that ends the whole process.
        let _ = self.jobs.send(Job {
            id: self.last_id,
            generation: self.generation,
            text: text.into(),
            words_per_minute,
            heard: heard.clone(),
        });
        heard
    }

    /// The caller knows that a lost device is back. What it says from now on
    /// can be heard.
    pub fn returned(&mut self, generation: u64) {
        self.generation = generation;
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
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn health(&self) -> Health {
        self.health_within(PATIENCE)
    }

    fn health_within(&self, patience: Duration) -> Health {
        if !self.shared.voice_works.load(Ordering::Relaxed) {
            return Health::Failing;
        }
        match self.shared.device.condition(patience) {
            Condition::Good => Health::Working,
            Condition::Absent => Health::NoDevice,
            Condition::Doubtful => Health::Failing,
        }
    }
}

struct Player<S, F> {
    output: Output<S, F>,
    shared: Arc<Shared>,
    inbox: Receiver<Job>,
    queue: VecDeque<Job>,
}

impl<S: Sound, F: FnMut(u64)> Player<S, F> {
    /// `before` is the id of the last utterance before the first one.
    fn run<V: Voice>(&mut self, loading: JoinHandle<V>, first_sound: &[i16], before: u64) {
        let mut first_sound = first_sound.chunks(PIECE);
        let mut loading = Some(loading);
        let mut voice = None;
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
            if first_sound.len() > 0 && self.shared.stopped_up_to.load(Ordering::Acquire) > before {
                first_sound = [].chunks(PIECE);
                self.output.fade_out();
            }
            let played = if !self.output.is_ready() {
                self.output.idle()
            } else if let Some(piece) = first_sound.next() {
                self.output.play(piece)
            } else if let Some(voice) = &mut voice
                && let Some(job) = self.queue.pop_front()
            {
                let end = self.say(voice, &job);
                self.end(end, &job);
                continue;
            } else {
                self.output.idle()
            };
            if played.is_err() {
                thread::sleep(RETRY);
            }
        }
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

    fn end(&mut self, event: SpeechEvent, job: &Job) {
        if event == SpeechEvent::Finished {
            self.output.proved_good();
            job.heard.store(true, Ordering::Release);
        }
        self.shared.trace.speech(event, job.id, &job.text);
        self.shared.done_up_to.store(job.id, Ordering::Release);
    }

    fn say(&mut self, voice: &mut impl Voice, job: &Job) -> SpeechEvent {
        // Voices begin with silence that the person would have to wait through.
        let mut started = false;
        let result = voice.speak(&job.text, job.words_per_minute, &mut |mut samples| {
            if !started {
                let Some(first) = samples.iter().position(|s| s.unsigned_abs() > SILENCE) else {
                    return self.unless_stopped(job);
                };
                samples = &samples[first..];
            }
            for piece in samples.chunks(PIECE) {
                self.unless_stopped(job)?;
                if self.output.words(piece).is_err() {
                    return ControlFlow::Break(());
                }
                if !started {
                    started = true;
                    self.shared.voice_works.store(true, Ordering::Relaxed);
                    self.shared
                        .trace
                        .speech(SpeechEvent::Started, job.id, &job.text);
                }
            }
            ControlFlow::Continue(())
        });
        if self.is_stopped(job) {
            if started && !self.is_outdated(job) {
                self.output.fade_out();
            }
            return SpeechEvent::Cancelled;
        }
        if self.is_outdated(job) {
            return SpeechEvent::Failed;
        }
        if let Err(problem) = &result {
            eprintln!("could not say {} characters: {problem}", job.text.len());
        }
        // Text without a letter or digit may rightly make no sound.
        let mute = !started && job.text.contains(char::is_alphanumeric);
        self.shared
            .voice_works
            .store(result.is_ok() && !mute, Ordering::Relaxed);
        if result.is_err() || !started {
            return SpeechEvent::Failed;
        }
        self.play_out(job)
    }

    /// Sends silence behind the last words until nothing but that silence is
    /// waiting in the device. One piece more pushes out what a converter in
    /// front of the device may hold back without counting it.
    fn play_out(&mut self, job: &Job) -> SpeechEvent {
        let mut silence = 0;
        while self.output.waiting() + PIECE > silence {
            if self.is_stopped(job) {
                return SpeechEvent::Cancelled;
            }
            if self.output.words(&[0; PIECE]).is_err() {
                return SpeechEvent::Failed;
            }
            silence += PIECE;
        }
        SpeechEvent::Finished
    }

    fn is_outdated(&self, job: &Job) -> bool {
        job.generation != self.output.generation()
    }

    fn is_stopped(&self, job: &Job) -> bool {
        job.id <= self.shared.stopped_up_to.load(Ordering::Acquire)
    }

    fn unless_stopped(&self, job: &Job) -> ControlFlow<()> {
        if self.is_stopped(job) {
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
    use std::os::unix::fs::PermissionsExt;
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
            Self::with_first_sound(name, FakeSound::new(device), load, Vec::new())
        }

        fn with_first_sound(
            name: &str,
            sound: FakeSound,
            load: impl FnOnce() -> FakeVoice + Send + 'static,
            first_sound: Vec<i16>,
        ) -> Self {
            let folder = format!("headland-speaker-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            std::fs::create_dir(&folder).unwrap();
            std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o700)).unwrap();
            let trace = folder.join("trace");
            let returns = Arc::new(AtomicUsize::new(0));
            let count = returns.clone();
            let speaker = Speaker::start(
                load,
                {
                    let sound = sound.clone();
                    move || sound
                },
                || first_sound,
                Trace::to_file(&trace).unwrap(),
                move |_| {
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
            let _ = std::fs::remove_dir_all(self.trace.parent().unwrap());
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
        let hold = rig.sound.hold_words(20);
        rig.speaker.say(&"a".repeat(100), 175);
        hold.wait();
        rig.speaker.stop();
        drop(hold);
        rig.speaker.say("b", 175);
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

    #[test]
    fn a_voice_that_never_loads_is_a_failure() {
        let gate = Arc::new(Mutex::new(()));
        let _hold = gate.lock().unwrap();
        let voice_gate = gate.clone();
        let rig = Rig::with_voice("no-voice", Device::Playing, move || {
            drop(voice_gate.lock().unwrap());
            FakeVoice
        });
        until("good", || {
            rig.speaker.shared.device.condition(PATIENCE) == Condition::Good
        });
        assert_eq!(rig.health(), Health::Failing);
    }

    #[test]
    fn a_device_that_does_not_play_is_a_failure() {
        let devices = [
            Device::Broken,
            Device::Hung,
            Device::Stalled,
            Device::Unsure,
        ];
        let rigs = devices.map(|device| Rig::new(&format!("{device:?}"), Device::Playing));
        for (rig, device) in rigs.iter().zip(devices) {
            until("working", || rig.health() == Health::Working);
            rig.sound.set(device);
        }
        for (rig, device) in rigs.iter().zip(devices) {
            until("failing", || rig.health() == Health::Failing);
            a_while();
            assert_eq!(rig.health(), Health::Failing, "{device:?}");
            rig.sound.set(Device::Playing);
        }
        for rig in &rigs {
            until("working again", || rig.health() == Health::Working);
        }
    }

    #[test]
    fn silence_alone_does_not_make_up_for_words_that_fail() {
        let mut rig = Rig::new("refuses", Device::RefusesWords);
        until("working", || rig.health() == Health::Working);
        rig.speaker.say("a", 175);
        for round in 1..=100 {
            until("return", || rig.returns.load(Ordering::SeqCst) == round);
            assert_eq!(rig.health(), Health::Failing, "round {round}");
            rig.speaker.returned(round as u64);
            rig.speaker.say("a", 175);
        }
        assert_eq!(rig.sound.heard(), "");
    }

    /// Words fail, and the device plays silence again for longer than it takes
    /// to trust it after a problem in silence.
    fn after_failed_words(name: &str) -> Rig {
        let mut rig = Rig::new(name, Device::Playing);
        until("working", || rig.health() == Health::Working);
        let hold = rig.sound.hold_words(1);
        rig.speaker.say("abc", 175);
        hold.wait();
        rig.sound.set(Device::RunsDry);
        drop(hold);
        until("failure", || rig.has("failed 1"));
        rig.sound.set(Device::Playing);
        until("return", || rig.returns.load(Ordering::SeqCst) == 1);
        rig.speaker.returned(1);
        thread::sleep(Duration::from_millis(1200));
        assert_eq!(rig.health(), Health::Failing);
        rig
    }

    #[test]
    fn after_words_failed_only_words_show_that_all_is_well() {
        let mut rig = after_failed_words("owed");
        // Nobody says anything, so the speaker asks for words.
        until("question", || rig.returns.load(Ordering::SeqCst) == 2);
        assert_eq!(rig.health(), Health::Failing);
        rig.speaker.say("d", 175);
        rig.speaker.wait(LONG);
        assert_eq!(rig.health(), Health::Working);
        thread::sleep(Duration::from_millis(2200));
        assert_eq!(rig.returns.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn words_that_play_for_long_need_not_end_to_show_that_all_is_well() {
        let mut rig = after_failed_words("long");
        // A letter is one piece, and 1000 pieces are 5 seconds.
        for (words, condition) in [(990, Condition::Doubtful), (20, Condition::Good)] {
            let hold = rig.sound.hold_words(words);
            rig.speaker.say(&"a".repeat(2000), 175);
            hold.wait();
            assert_eq!(rig.speaker.shared.device.condition(PATIENCE), condition);
            rig.speaker.stop();
            drop(hold);
        }
        assert!(!rig.events().iter().any(|e| e.starts_with("finished")));
    }

    #[test]
    fn a_stop_cuts_the_first_sound_short() {
        let sound = FakeSound::new(Device::Playing);
        let hold = sound.hold_words(10);
        let tone = vec![9999; PIECE * 1000];
        let mut rig = Rig::with_first_sound("tone", sound, || FakeVoice, tone);
        rig.speaker.say("a", 175);
        hold.wait();
        rig.speaker.stop();
        rig.speaker.say("b", 175);
        drop(hold);
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard().trim_start_matches('c'), "b");
        let tone = rig.sound.heard_samples();
        let tone = tone.iter().filter(|sample| **sample == 9999).count();
        assert_eq!(tone, PIECE * 11);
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
            let mut rig = Rig::new("lost", Device::Playing);
            let hold = rig.sound.hold_words(20);
            rig.speaker.say(&"a".repeat(100), 175);
            hold.wait();
            rig.sound.set(device);
            drop(hold);
            rig.speaker.wait(LONG);
            assert_eq!(rig.events(), ["queued 1", "started 1", "failed 1"]);

            // Until the shell knows that the device is back, its words may be
            // out of date.
            rig.sound.set(Device::Playing);
            until("return", || rig.returns.load(Ordering::SeqCst) == 1);
            rig.speaker.say("b", 175);
            rig.speaker.wait(LONG);
            assert!(rig.has("failed 2") && !rig.has("started 2"));

            rig.speaker.returned(1);
            rig.speaker.say("c", 175);
            rig.speaker.wait(LONG);
            assert!(rig.has("finished 3"), "{device:?}");
            assert!(rig.sound.heard().trim_start_matches('a') == "c");
            assert_eq!(rig.returns.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn a_gap_in_silence_is_not_a_loss() {
        let mut rig = Rig::new("gap", Device::Playing);
        rig.speaker.say("a", 175);
        rig.speaker.wait(LONG);
        rig.sound.set(Device::RunsDry);
        a_while();
        rig.sound.set(Device::Playing);
        rig.speaker.say("b", 175);
        rig.speaker.wait(LONG);
        assert_eq!(rig.sound.heard(), "ab");
        assert_eq!(rig.returns.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn words_are_started_only_when_the_device_has_taken_some() {
        let mut rig = Rig::new("started", Device::Playing);
        let hold = rig.sound.hold_words(0);
        rig.speaker.say("ab", 175);
        hold.wait();
        assert_eq!(rig.events(), ["queued 1"]);
        drop(hold);
        rig.speaker.wait(LONG);
        assert_eq!(rig.events(), ["queued 1", "started 1", "finished 1"]);
    }

    #[test]
    fn words_are_finished_only_when_the_device_has_played_them() {
        let mut rig = Rig::new("finished", Device::Playing);
        // The device has taken both letters and some silence. It plays a letter
        // only after it got ten more pieces.
        let hold = rig.sound.hold_words(5);
        let heard = rig.speaker.say("ab", 175);
        hold.wait();
        assert_eq!(rig.events(), ["queued 1", "started 1"]);
        assert!(!heard.load(Ordering::Acquire));
        drop(hold);
        rig.speaker.wait(LONG);
        assert!(rig.has("finished 1"));
        assert!(heard.load(Ordering::Acquire));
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
