//! Draws the picture and turns the screen off and on, on a thread of its own.
//! Speech and keys never wait for it, however slow or broken the screen is.
//!
//! The thread always works on the newest request and keeps at it until the
//! screen is as the person wants it. Then it answers, and for a screen that is
//! off it goes on looking, and takes the answer back once it is not so. That an
//! answer is missing is for the shell to notice, see `light.rs`. While the
//! screen is to be off nothing is ever drawn.

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::captions::{self, Caption};
use headland_shell::drawing::Layout;
use headland_shell::light::{PATIENCE_AT_START, Request};
use headland_shell::picture::Picture;
use headland_shell::shell::Event;

use crate::display::{Display, Plugged, Shape};

/// How often the thread looks for a screen that was plugged in, and for the
/// real display driver, which may load after the shell has started.
const LOOK: Duration = Duration::from_millis(500);

/// How often a caption looks how far the voice has got.
const FOLLOW: Duration = Duration::from_millis(100);

/// How often to ask for light after the screen was off, and how long to wait
/// in between.
const TRIES: u32 = 15;
const NEXT_TRY: Duration = Duration::from_millis(200);

/// The side of the screen thread that never waits for it.
pub struct Screen(Arc<Shared>);

#[derive(Default)]
struct Shared {
    wanted: Mutex<Wanted>,
    changed: Condvar,
    /// The number of the newest request. Read between any two lines of the
    /// picture.
    newest: AtomicU64,
}

/// What the screen thread is to do. Always the newest, and never a queue: a
/// display that hangs must not fill the memory.
#[derive(Default)]
struct Wanted {
    is_new: bool,
    request: Request,
    picture: Option<(Picture, Option<Caption>)>,
}

impl Screen {
    /// Does nothing until it is asked.
    pub fn start<D: Display + Send + 'static>(display: D, events: Sender<Event>) -> Self
    where
        D::Off: Send,
    {
        let shared = Arc::<Shared>::default();
        let mut worker = Worker::new(display, shared.clone(), events);
        thread::spawn(move || {
            loop {
                worker.take(worker.pause());
                worker.act(Instant::now());
            }
        });
        Self(shared)
    }

    pub fn show(&self, picture: Picture, caption: Option<Caption>) {
        self.change(|wanted| wanted.picture = Some((picture, caption)));
    }

    /// From here on nothing is written that an older request allowed.
    pub fn ask(&self, request: Request) {
        self.change(|wanted| {
            wanted.request = request;
            self.0.newest.store(request.number, Ordering::Release);
        });
    }

    fn change(&self, change: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.0.lock();
        change(&mut wanted);
        wanted.is_new = true;
        self.0.changed.notify_all();
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().expect("a panic ends the whole process")
    }
}

struct Worker<D: Display> {
    display: D,
    shared: Arc<Shared>,
    events: Sender<Event>,
    request: Request,
    /// Whether the shell was told that it is as requested.
    is_done: bool,
    /// Since when the screen is not as requested.
    failing_since: Option<Instant>,
    off: Option<(D::Off, Reasons)>,
    /// Since when other screens would have to be off.
    differs_since: Option<Instant>,
    tries: u32,
    /// The memory that was made black and not drawn in since.
    black: Option<Shape>,
    picture: Option<Picture>,
    caption: Option<Caption>,
    /// When the words of the caption ended.
    over_since: Option<Instant>,
    /// What is on the screen now: its size and the lines of the caption.
    drawn: Option<(Shape, Vec<String>)>,
    complained: bool,
}

/// What decides which screens are turned off.
#[derive(Clone, PartialEq, Eq)]
struct Reasons {
    /// Turned off, a screen plays no sound. So all but the built-in panel only
    /// go black, unless the sound comes from somewhere else.
    others_too: bool,
    plugged_in: Vec<String>,
}

impl<D: Display> Worker<D> {
    fn new(display: D, shared: Arc<Shared>, events: Sender<Event>) -> Self {
        Self {
            display,
            shared,
            events,
            request: Request::default(),
            is_done: false,
            failing_since: None,
            off: None,
            differs_since: None,
            tries: 0,
            black: None,
            picture: None,
            caption: None,
            over_since: None,
            drawn: None,
            complained: false,
        }
    }

    /// How long to wait if nothing new comes.
    fn pause(&self) -> Duration {
        if self.caption.is_some() {
            FOLLOW
        } else if self.request.on && !self.is_done && self.tries > 0 {
            NEXT_TRY
        } else {
            LOOK
        }
    }

    /// Waits until there is something to do, and takes it over.
    fn take(&mut self, pause: Duration) {
        let wanted = self.shared.lock();
        let waited = self
            .shared
            .changed
            .wait_timeout_while(wanted, pause, |wanted| !wanted.is_new);
        let mut wanted = waited.expect("a panic ends the whole process").0;
        wanted.is_new = false;
        if let Some((picture, caption)) = wanted.picture.take() {
            (self.picture, self.caption) = (Some(picture), caption);
            (self.over_since, self.drawn) = (None, None);
        }
        if self.request != wanted.request {
            self.request = wanted.request;
            (self.is_done, self.failing_since) = (false, None);
            (self.drawn, self.black) = (None, None);
        }
    }

    fn act(&mut self, now: Instant) {
        self.let_caption_go(now);
        let Err(problem) = self.try_to(now) else {
            (self.failing_since, self.complained) = (None, false);
            if !self.is_done {
                self.answer(true);
            }
            return;
        };
        self.take_back();
        // Without a screen everything else goes on. One line is enough.
        let since = *self.failing_since.get_or_insert(now);
        let failing = now.saturating_duration_since(since);
        if failing >= PATIENCE_AT_START
            && self.request.in_front
            && !std::mem::replace(&mut self.complained, true)
        {
            let wanted = if self.request.on { "on" } else { "off" };
            eprintln!("the screen is not {wanted}: {problem}");
        }
    }

    /// Fails unless the screen is as requested.
    fn try_to(&mut self, now: Instant) -> io::Result<()> {
        if !self.request.in_front || !self.display.is_in_front() {
            // The other consoles are always shown. The way back is a new
            // request, and for that everything is drawn again.
            let _ = self.light();
            return Err(interrupted());
        }
        if self.request.on {
            self.turn_on()?;
        } else {
            self.turn_off(now)?;
        }
        // The very last question. What was found out about another console
        // says nothing about this one.
        self.check_go_on()
    }

    fn answer(&mut self, worked: bool) {
        self.is_done = worked;
        let request = self.request.number;
        let _ = self.events.send(Event::ScreenTurned { request, worked });
    }

    /// Nobody can promise any more that the screen is off.
    fn take_back(&mut self) {
        if self.is_done && !self.request.on {
            self.answer(false);
        }
    }

    /// Whether the newest request is still this one, and the kernel shows the
    /// shell's console.
    fn may_go_on(&self) -> bool {
        self.shared.newest.load(Ordering::Acquire) == self.request.number
            && self.display.is_in_front()
    }

    fn check_go_on(&self) -> io::Result<()> {
        if !self.may_go_on() {
            return Err(interrupted());
        }
        Ok(())
    }

    /// Fails unless nobody can read anything now.
    fn turn_off(&mut self, now: Instant) -> io::Result<()> {
        // First, so that it is gone from here on.
        let blackened = self.blacken();
        if blackened.is_err() {
            // Now, because the rest takes a while.
            self.take_back();
        }
        self.cut_power(blackened.is_ok(), now)?;
        blackened?;
        if !self.is_done {
            // The last check. That took a while, and the memory may be another
            // one now. To read all of it would take as long again, and to write
            // it takes a moment.
            self.black = None;
            self.blacken()?;
            let others_too = self.off.as_ref().is_some_and(|(_, why)| why.others_too);
            check_power(&self.display.plugged_in()?, others_too)?;
            if self.black != Some(self.display.shape()?) {
                return Err(io::Error::other("the memory of the picture changes"));
            }
        }
        Ok(())
    }

    fn blacken(&mut self) -> io::Result<()> {
        if self.black.is_some() && self.black == self.display.shape().ok() {
            return Ok(());
        }
        self.drawn = None;
        self.black = self.display.blacken(&|| self.may_go_on())?;
        if self.black.is_none() {
            return Err(interrupted());
        }
        Ok(())
    }

    fn cut_power(&mut self, is_black: bool, now: Instant) -> io::Result<()> {
        let screens = self.display.plugged_in();
        let names = screens.iter().flatten().map(|screen| screen.name.clone());
        let reasons = Reasons {
            others_too: self.display.sound_is_elsewhere(),
            plugged_in: names.collect(),
        };
        // Another console keeps its light.
        self.check_go_on()?;
        if let Some((off, old)) = &mut self.off {
            let power = check_power(&screens?, old.others_too);
            if *old == reasons && power.is_ok() {
                self.differs_since = None;
                return Ok(());
            }
            // A sound device may be closed for a moment.
            let since = *self.differs_since.get_or_insert(now);
            if now.saturating_duration_since(since) < LOOK {
                return power;
            }
            self.differs_since = None;
            let same_screens = old.plugged_in == reasons.plugged_in;
            if same_screens && reasons.others_too && !old.others_too {
                self.display.turn_off_others(off)?;
                *old = reasons;
                return check_power(&self.display.plugged_in()?, true);
            }
            if !is_black {
                // Letting go of the screens would show what is left.
                return Err(io::Error::other("the picture is still in the memory"));
            }
        }
        // The kernel lights all screens that are there now, all black.
        self.light_again();
        self.tries = TRIES;
        let others_too = reasons.others_too;
        self.off = Some((self.display.turn_off(others_too)?, reasons));
        check_power(&self.display.plugged_in()?, others_too)
    }

    /// The kernel does it each time the last one lets go of the screens.
    fn light_again(&mut self) {
        if self.off.take().is_some() {
            (self.tries, self.differs_since) = (TRIES, None);
        }
    }

    /// Fails unless a person can see the picture now.
    fn turn_on(&mut self) -> io::Result<()> {
        // The picture comes also if nobody knows about the light. At the start
        // of the computer there is a screen before its real driver.
        let drawn = self.draw();
        // Only now, because to draw takes a while.
        let light = if self.is_done { Ok(()) } else { self.light() };
        drawn.and(light)
    }

    /// Whether the screens may have light: for a picture that is still wanted,
    /// and for another console that is really in front.
    fn may_light(&self) -> bool {
        self.shared.newest.load(Ordering::Acquire) == self.request.number
            && (self.request.on || !self.display.is_in_front())
    }

    fn light(&mut self) -> io::Result<()> {
        if !self.may_light() {
            return Err(interrupted());
        }
        self.light_again();
        if is_lit(&self.display.plugged_in()?) {
            return Ok(());
        }
        if self.tries > 0 && self.may_light() {
            self.tries -= 1;
            self.display.light();
        }
        if !is_lit(&self.display.plugged_in()?) {
            return Err(io::Error::other("the screen stays dark"));
        }
        Ok(())
    }

    /// Also without a screen: if one comes back, old words must not.
    fn let_caption_go(&mut self, now: Instant) {
        if self.caption.as_ref().is_some_and(Caption::is_over) {
            let since = *self.over_since.get_or_insert(now);
            if now.saturating_duration_since(since) > captions::STAYS {
                self.caption = None;
            }
        }
    }

    fn draw(&mut self) -> io::Result<()> {
        let Some(picture) = &self.picture else {
            return Err(io::Error::other("there is no picture yet"));
        };
        let shape = self.display.shape()?;
        let about = shape.about()?;
        let columns = Layout::new(about.width, about.height).caption_columns();
        let caption = self.caption.as_ref();
        let lines = caption.map_or(Vec::new(), |caption| caption.lines(columns));
        let wanted = (shape, lines);
        if self.drawn.as_ref() != Some(&wanted) {
            (self.drawn, self.black) = (None, None);
            let may_go_on = || self.may_go_on();
            if !self.display.draw(picture, &wanted.1, &may_go_on)? {
                return Err(interrupted());
            }
            self.drawn = Some(wanted);
        }
        Ok(())
    }
}

fn interrupted() -> io::Error {
    io::Error::other("something else is wanted now")
}

/// The panel counts if there is one.
fn is_lit(screens: &[Plugged]) -> bool {
    let has_panel = screens.iter().any(|screen| screen.is_panel);
    let mut counts = screens.iter().filter(|screen| screen.is_panel == has_panel);
    counts.any(|screen| screen.is_on)
}

/// Fails if a screen is on that should be off.
fn check_power(screens: &[Plugged], others_too: bool) -> io::Result<()> {
    let is_wrong = |screen: &&Plugged| screen.is_on && (others_too || screen.is_panel);
    match screens.iter().find(is_wrong) {
        Some(screen) => Err(io::Error::other(format!("{} is still on", screen.name))),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
