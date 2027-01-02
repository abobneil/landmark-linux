//! What the person wants of the screen, and what is known to be true of it.
//!
//! "Screen off" is a promise: nobody can read anything. Only this decides what
//! the person is told. Every change is a new request with a number of its own,
//! also going to another console and coming back. The screen answers with that
//! number, and an answer to an older request means nothing any more. Once it
//! cannot stand by its answer it takes it back. That counts at once, and the
//! person is told if it lasts.

use std::time::{Duration, Instant};

use crate::messages::{SCREEN_NOT_OFF, SCREEN_NOT_ON};

pub const ON: &str = "Screen on";
pub const OFF: &str = "Screen off";

/// Without an answer after this time it did not work.
pub const PATIENCE: Duration = Duration::from_secs(3);

/// The same when the shell starts: the display driver comes after it.
pub const PATIENCE_AT_START: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub number: u64,
    pub on: bool,
    /// Whether the shell's console is in front. What the others show can be seen
    /// even if the shell's screen is off.
    pub in_front: bool,
}

pub struct Light {
    request: Request,
    /// By when there has to be an answer, if one is missing.
    until: Option<Instant>,
    /// Whether the person pressed the key and has not heard the answer. That the
    /// screen is on is otherwise nothing to tell.
    asked: bool,
    /// What the person was told about a screen that is to be off.
    told: Option<&'static str>,
}

impl Light {
    pub fn new(on: bool) -> Self {
        let request = Request {
            on,
            ..Request::default()
        };
        Self {
            request,
            until: None,
            asked: false,
            told: None,
        }
    }

    pub fn start(&mut self, in_front: bool, now: Instant) {
        self.in_front(in_front, now);
        self.until = self.until.map(|_| now + PATIENCE_AT_START);
    }

    pub fn request(&self) -> Request {
        self.request
    }

    /// For somebody who asks where they are. Nothing if the screen is on, and
    /// nothing while it is not clear.
    pub fn known(&self) -> Option<&'static str> {
        self.told.filter(|_| self.until.is_none())
    }

    /// The person pressed the key.
    pub fn turn(&mut self, now: Instant) {
        self.asked = true;
        self.request.on = !self.request.on;
        self.renew(now);
    }

    /// Whether the shell's console is in front from now on.
    pub fn in_front(&mut self, yes: bool, now: Instant) {
        self.request.in_front = yes;
        self.renew(now);
    }

    fn renew(&mut self, now: Instant) {
        self.request.number += 1;
        self.told = None;
        let has_answer = self.request.in_front && (self.asked || !self.request.on);
        self.until = has_answer.then(|| now + PATIENCE);
    }

    /// Whether the screen is as requested, or not any more. Says what the person
    /// has to hear.
    pub fn answer(&mut self, number: u64, worked: bool, now: Instant) -> Option<&'static str> {
        if number != self.request.number {
            return None;
        }
        if !worked {
            if self.told == Some(OFF) {
                self.until.get_or_insert(now + PATIENCE);
            }
            return None;
        }
        self.until = None;
        let asked = std::mem::take(&mut self.asked);
        if self.request.on {
            return asked.then_some(ON);
        }
        let is_new = self.told.replace(OFF) != Some(OFF);
        is_new.then_some(OFF)
    }

    /// To be called often. Without an answer in time it did not work, and the
    /// person is told. If the screen did not go on, the request is now another
    /// one: it goes off again, all of it.
    pub fn tick(&mut self, now: Instant) -> Option<&'static str> {
        self.until.take_if(|until| now >= *until)?;
        self.asked = false;
        if self.request.on {
            self.request.on = false;
            self.renew(now);
            return Some(SCREEN_NOT_ON);
        }
        self.told = Some(SCREEN_NOT_OFF);
        self.told
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked_for_off() -> (Light, Instant) {
        let (mut light, now) = (Light::new(true), Instant::now());
        light.start(true, now);
        light.turn(now);
        (light, now)
    }

    #[test]
    fn an_old_answer_means_nothing() {
        let (mut light, now) = asked_for_off();
        let off = light.request().number;
        light.turn(now);
        assert_eq!(light.answer(off, false, now), None);
        assert_eq!(light.answer(off, true, now), None);
        assert!(light.request().on);
        assert_eq!(light.answer(light.request().number, true, now), Some(ON));
        // An answer from before another console is not for the time after it.
        light.turn(now);
        let off = light.request().number;
        light.in_front(false, now);
        assert_eq!(light.answer(off, true, now), None);
        light.in_front(true, now);
        assert_eq!((light.answer(off, true, now), light.known()), (None, None));
        let now_off = light.request().number;
        assert_eq!(light.answer(now_off, true, now), Some(OFF));
        assert_eq!(light.answer(now_off, true, now), None);
    }

    #[test]
    fn no_answer_is_a_failure() {
        let (mut light, now) = asked_for_off();
        assert_eq!(light.tick(now + PATIENCE / 2), None);
        assert_eq!(light.tick(now + PATIENCE), Some(SCREEN_NOT_OFF));
        assert_eq!(light.tick(now + PATIENCE * 2), None);
        assert_eq!(light.known(), Some(SCREEN_NOT_OFF));
        // It can still get there, and the person wants it to.
        let off = light.request();
        assert!(!off.on);
        assert_eq!(light.answer(off.number, true, now), Some(OFF));

        light.turn(now);
        let on = light.request().number;
        assert_eq!(light.tick(now + PATIENCE), Some(SCREEN_NOT_ON));
        assert!(!light.request().on);
        assert_eq!(light.answer(on, true, now), None);
        assert_eq!(light.tick(now + PATIENCE * 2), Some(SCREEN_NOT_OFF));
    }

    #[test]
    fn a_doubt_counts_at_once_and_is_told_if_it_lasts() {
        let (mut light, now) = asked_for_off();
        let off = light.request().number;
        assert_eq!(light.answer(off, true, now), Some(OFF));
        assert_eq!(light.known(), Some(OFF));
        assert_eq!((light.answer(off, false, now), light.known()), (None, None));
        assert_eq!(light.tick(now + PATIENCE / 2), None);
        // It is so again, and the person heard that already.
        assert_eq!(light.answer(off, true, now), None);
        assert_eq!(light.known(), Some(OFF));
        assert_eq!(light.tick(now + PATIENCE * 2), None);
        assert_eq!(light.answer(off, false, now), None);
        assert_eq!(light.tick(now + PATIENCE), Some(SCREEN_NOT_OFF));
        assert_eq!(light.known(), Some(SCREEN_NOT_OFF));
        assert_eq!(light.answer(off, true, now), Some(OFF));
    }

    #[test]
    fn only_a_question_of_the_person_is_answered_with_on() {
        let (mut light, now) = (Light::new(true), Instant::now());
        light.start(true, now);
        assert_eq!(light.tick(now + PATIENCE_AT_START), None);
        assert_eq!(light.answer(light.request().number, true, now), None);
        // The question is not forgotten at another console.
        light.turn(now);
        light.turn(now);
        light.in_front(false, now);
        assert_eq!(light.tick(now + PATIENCE), None);
        light.in_front(true, now);
        assert_eq!(light.answer(light.request().number, true, now), Some(ON));
    }

    #[test]
    fn the_display_driver_may_come_late_at_the_start() {
        let (mut light, now) = (Light::new(false), Instant::now());
        light.start(true, now);
        assert_eq!(light.tick(now + PATIENCE), None);
        assert_eq!(light.tick(now + PATIENCE_AT_START), Some(SCREEN_NOT_OFF));
    }
}
