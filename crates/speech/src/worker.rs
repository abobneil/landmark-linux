//! A voice on a thread of its own.
//!
//! A voice can take too long or never come back from a call. Nothing can end a
//! call into a library, but on its own thread it holds up nobody else.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

use crate::trace::monotonic_ms;
use crate::{Manner, Part, Voice};

/// Loads a voice. It is called on the thread of the voice.
pub type LoadVoice = Box<dyn FnOnce() -> Result<Box<dyn Voice>, String> + Send>;

/// How long a voice may take to load. A slow computer needs time.
const LOADING: Duration = Duration::from_secs(8);

/// How long a voice may take from one piece of sound to the next. A disk that
/// sleeps needs some seconds, and until then the device plays silence.
const SPEAKING: Duration = Duration::from_secs(5);

/// So many pieces can wait for the sound device. They are 10 milliseconds
/// long, and a voice is much faster than that.
const AHEAD: usize = 4;

/// What comes from the voice.
pub enum Piece {
    Word(usize),
    Samples(Vec<i16>),
    End(Result<(), String>),
}

struct Request {
    text: String,
    manner: Manner,
    pieces: SyncSender<Piece>,
}

pub struct Worker {
    requests: Sender<Request>,
    state: Arc<State>,
    given_up: bool,
}

/// Times are in milliseconds as in the trace.
struct State {
    /// Since when the voice owes an answer, or one of the values below.
    busy_since: AtomicU64,
    loaded: AtomicU64,
}

const IDLE: u64 = u64::MAX;

const NOT_YET: u64 = 0;
const LOADED: u64 = 1;
const FAILED: u64 = 2;

impl Worker {
    pub fn start(load: LoadVoice) -> Self {
        let (requests, inbox) = channel();
        let state = Arc::new(State {
            busy_since: AtomicU64::new(monotonic_ms()),
            loaded: AtomicU64::new(NOT_YET),
        });
        let for_thread = state.clone();
        thread::spawn(move || {
            let loaded = load();
            for_thread.busy_since.store(IDLE, Ordering::Release);
            match loaded {
                Ok(voice) => {
                    for_thread.loaded.store(LOADED, Ordering::Release);
                    work(voice, &inbox, &for_thread);
                }
                Err(problem) => {
                    eprintln!("a voice did not load: {problem}");
                    for_thread.loaded.store(FAILED, Ordering::Release);
                }
            }
        });
        Self {
            requests,
            state,
            given_up: false,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.state.loaded.load(Ordering::Acquire) == LOADED && !self.has_failed()
    }

    /// Whether nothing more can be expected of this voice.
    pub fn has_failed(&self) -> bool {
        self.given_up || self.state.loaded.load(Ordering::Acquire) == FAILED || self.hangs()
    }

    pub fn give_up(&mut self) {
        self.given_up = true;
    }

    fn hangs(&self) -> bool {
        let since = self.state.busy_since.load(Ordering::Acquire);
        let patience = match self.state.loaded.load(Ordering::Acquire) {
            NOT_YET => LOADING,
            _ => SPEAKING,
        };
        since != IDLE && monotonic_ms().saturating_sub(since) > patience.as_millis() as u64
    }

    /// Asks for words. The voice stops early once the answer is dropped.
    pub fn speak(&self, text: &str, manner: Manner) -> Receiver<Piece> {
        let (pieces, sound) = sync_channel(AHEAD);
        // Without a thread there is no sender, and the answer ends at once.
        let _ = self.requests.send(Request {
            text: text.into(),
            manner,
            pieces,
        });
        sound
    }
}

fn work(mut voice: Box<dyn Voice>, inbox: &Receiver<Request>, state: &State) {
    let answers = |since| state.busy_since.store(since, Ordering::Release);
    while let Ok(request) = inbox.recv() {
        let send = |piece| {
            // It may wait for the sound device, which is not its fault.
            answers(IDLE);
            let sent = request.pieces.send(piece);
            answers(monotonic_ms());
            match sent {
                Ok(()) => ControlFlow::Continue(()),
                Err(_) => ControlFlow::Break(()),
            }
        };
        answers(monotonic_ms());
        let done = voice.speak(&request.text, request.manner, &mut |part| {
            send(match part {
                Part::Word(word) => Piece::Word(word),
                Part::Samples(samples) => Piece::Samples(samples.into()),
            })
        });
        let _ = send(Piece::End(done));
        answers(IDLE);
    }
}
