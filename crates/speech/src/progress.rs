//! How far some words were heard.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

/// What the person has heard of one utterance. The speaker changes it, and
/// anyone may look at any time.
#[derive(Debug, Default)]
pub struct Progress {
    /// One more than where the word begins. 0 is before the first one.
    reached: AtomicUsize,
    end: AtomicU8,
}

const HEARD: u8 = 1;
const NOT_HEARD: u8 = 2;

impl Progress {
    /// Where the word begins that is heard now, or that was heard last, in
    /// bytes of the text. It never goes back. With a voice that does not tell
    /// its words apart it stays at the start.
    pub fn reached(&self) -> usize {
        self.reached.load(Ordering::Acquire).saturating_sub(1)
    }

    /// Whether anything of it was heard.
    pub fn has_begun(&self) -> bool {
        self.reached.load(Ordering::Acquire) > 0
    }

    /// Whether nothing more will be heard of it: it ended, was stopped or lost.
    pub fn is_over(&self) -> bool {
        self.end.load(Ordering::Acquire) != 0
    }

    /// Whether the device has played it to the end.
    pub fn was_heard(&self) -> bool {
        self.end.load(Ordering::Acquire) == HEARD
    }

    pub(crate) fn end(&self, heard: bool) {
        let end = if heard { HEARD } else { NOT_HEARD };
        self.end.store(end, Ordering::Release);
    }
}

/// The words whose sound the device has, and which it still has to play. One
/// list for all utterances, so that it takes new memory hardly ever.
pub struct Ahead(VecDeque<(usize, usize)>);

impl Ahead {
    pub fn new() -> Self {
        Self(VecDeque::with_capacity(64))
    }

    /// A word of `text` begins after so many samples given to the device.
    pub fn add(&mut self, given: usize, text: &str, word: usize) {
        if text.is_char_boundary(word) {
            self.0.push_back((given, word));
        }
    }

    /// The device has played so many samples.
    pub fn played(&mut self, played: usize, progress: &Progress) {
        while let Some((given, word)) = self.0.front()
            && *given < played
        {
            progress.reached.fetch_max(*word + 1, Ordering::Release);
            self.0.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}
