//! What the person must get: things that happened without them, and that they
//! would not notice. Each stays here until they heard it, or until it is no
//! longer true. The shell says it again whenever it was cut off or lost.

use std::sync::Arc;

use headland_speech::Progress;

pub const RESTARTED: &str = "Headland restarted.";
pub const SHUT_DOWN_FAILED: &str = "Shutting down failed.";
pub const OTHER_DEVICE: &str = "Your sound device does not play. This is another one.";
pub const NOT_SAVED: &str = "Your settings could not be saved.";
pub const SCREEN_NOT_ON: &str = "The screen could not be turned on.";
pub const SCREEN_NOT_OFF: &str = "The screen could not be turned off.";

/// In the order they came.
#[derive(Default)]
pub struct Messages(Vec<Message>);

struct Message {
    text: &'static str,
    /// The words it was said in last, and where it ends in them. Without this
    /// it still has to be said.
    said: Option<(Arc<Progress>, usize)>,
}

impl Message {
    fn was_heard(&self) -> bool {
        // A later word is heard only after the message.
        let heard =
            |(words, end): &(Arc<Progress>, usize)| words.was_heard() || words.reached() >= *end;
        self.said.as_ref().is_some_and(heard)
    }
}

impl Messages {
    /// One that is here already, and not heard yet, does not come twice.
    pub fn add(&mut self, text: &'static str) {
        if !self.contains(text) {
            self.0.push(Message { text, said: None });
        }
    }

    /// It is no longer true.
    pub fn remove(&mut self, text: &str) {
        self.0.retain(|message| message.text != text);
    }

    /// Whether the person still has to hear it.
    pub fn contains(&mut self, text: &str) -> bool {
        self.0.retain(|message| !message.was_heard());
        self.0.iter().any(|message| message.text == text)
    }

    /// Whether the person has heard them all.
    pub fn is_empty(&mut self) -> bool {
        self.0.retain(|message| !message.was_heard());
        self.0.is_empty()
    }

    /// Nothing more will be heard of what was said so far.
    pub fn speech_ended(&mut self) {
        self.0.retain(|message| !message.was_heard());
        self.0.iter_mut().for_each(|message| message.said = None);
    }

    /// Those that still have to be said and are not in these words, which may
    /// be a repetition.
    pub fn missing_in(&self, words: &str) -> String {
        let missing = |message: &&Message| message.said.is_none() && !words.contains(message.text);
        let texts: Vec<_> = self.0.iter().filter(missing).map(|m| m.text).collect();
        texts.join(" ")
    }

    /// The words are on their way to the person, with the messages in them.
    pub fn were_said(&mut self, words: &str, progress: &Arc<Progress>) {
        for message in self.0.iter_mut().filter(|message| message.said.is_none()) {
            if let Some(start) = words.find(message.text) {
                message.said = Some((progress.clone(), start + message.text.len()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;
    use std::time::Duration;

    use headland_speech::espeak::Espeak;
    use headland_speech::{Manner, Part, SAMPLE_RATE, Voice};

    use super::*;
    use crate::settings::RATE;
    use crate::shell::LAST_WORDS;

    #[test]
    fn all_messages_fit_in_the_last_words() {
        let words = [
            "Shutting down.",
            RESTARTED,
            OTHER_DEVICE,
            NOT_SAVED,
            SCREEN_NOT_ON,
            SCREEN_NOT_OFF,
        ];
        let manner = Manner {
            words_per_minute: RATE.lowest,
            ..Manner::default()
        };
        let mut samples = 0;
        let mut count = |part: Part| {
            if let Part::Samples(more) = part {
                samples += more.len();
            }
            ControlFlow::Continue(())
        };
        let mut voice = Espeak::load("en-us").unwrap();
        voice.speak(&words.join(" "), manner, &mut count).unwrap();
        let time = Duration::from_secs_f64(samples as f64 / f64::from(SAMPLE_RATE));
        println!("{time:?}");
        // With a pause in which there is no sound.
        assert!(time + Duration::from_secs(5) < LAST_WORDS, "{time:?}");
    }
}
