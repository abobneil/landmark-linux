//! Draws the picture and turns the screen off and on, on a thread of its own.
//! Speech and keys never wait for it, however slow or broken the screen is.
//!
//! "Screen off" is a promise: nobody can read anything. So it is said only when
//! the memory of the picture is black and the power is down. And from the key
//! press on, nothing is drawn until the person asks for the screen again, also
//! if turning it off fails.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::captions::{self, Caption};
use headland_shell::drawing::Layout;
use headland_shell::picture::Picture;
use headland_shell::shell::Event;

use crate::display::{Display, Plugged, Shape};

/// How often the thread looks for a screen that was plugged in, and for the
/// real display driver, which may load after the shell has started.
const LOOK: Duration = Duration::from_millis(500);

/// How often a caption looks how far the voice has got.
const FOLLOW: Duration = Duration::from_millis(100);

/// After this the person is told that the screen did not do it.
const PATIENCE: Duration = Duration::from_secs(3);

/// The same when the shell starts: the display driver comes after it.
const PATIENCE_AT_START: Duration = Duration::from_secs(10);

/// How often to ask for light, and how long to wait in between.
const TRIES: u32 = 8;
const NEXT_TRY: Duration = Duration::from_millis(200);

/// The side of the screen thread that never waits for it.
pub struct Screen {
    shared: Arc<Shared>,
    events: Sender<Event>,
}

struct Shared {
    wanted: Mutex<Wanted>,
    /// Something in `wanted` is new, or an answer was given.
    changed: Condvar,
    /// Both are read between any two lines of the picture.
    may_draw: AtomicBool,
    may_blacken: AtomicBool,
}

/// What the screen thread is to do. Always the newest, and never a queue: a
/// display that hangs must not fill the memory.
struct Wanted {
    is_new: bool,
    picture: Option<(Picture, Option<Caption>)>,
    /// Whether the screen is to be on. A text console is always shown.
    on: bool,
    in_front: bool,
    /// The shell's console came to the front, and the kernel is still at it.
    returned: bool,
    /// The kernel may have cleared the screen after the picture was drawn.
    cleared: bool,
    /// What the person has to be told about.
    asked: Option<Asked>,
    is_watched: bool,
    /// The person was told that the screen is not off. It may still get there.
    is_late: bool,
}

#[derive(Clone, Copy)]
struct Asked {
    on: bool,
    until: Instant,
    why: Why,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// The person pressed the key and waits for the answer.
    Key,
    /// The shell started, the person came back from another console, or the
    /// screen did not go on. That it is on as usual is nothing to tell.
    Arrival,
    /// It was off, and now something is wrong. If that ends soon, there is
    /// nothing to tell.
    Doubt,
}

impl Screen {
    pub fn start(display: impl Display, on: bool, in_front: bool, events: Sender<Event>) -> Self {
        let shared = Arc::new(Shared::new(on, in_front));
        let screen = Self { shared, events };
        if !on && in_front {
            let mut wanted = screen.shared.lock();
            let until = Instant::now() + PATIENCE_AT_START;
            wanted.expect(false, until, Why::Arrival);
            screen.shared.look_after(&mut wanted, &screen.events);
        }
        let mut state = State::new(display, screen.shared.clone(), screen.events.clone());
        thread::spawn(move || {
            loop {
                state.take();
                state.act();
            }
        });
        screen
    }

    pub fn show(&self, picture: Picture, caption: Option<Caption>) {
        self.change(|wanted| wanted.picture = Some((picture, caption)));
    }

    /// The answer comes as `Event::ScreenTurned`.
    pub fn turn(&self, on: bool) {
        self.change(|wanted| {
            wanted.on = on;
            // At another console the answer has to wait for the way back.
            if wanted.in_front {
                wanted.expect(on, Instant::now() + PATIENCE, Why::Key);
            }
        });
    }

    /// Nothing is written over another console from here on.
    pub fn in_front(&self, yes: bool) {
        self.change(|wanted| {
            wanted.in_front = yes;
            wanted.returned |= yes;
            if yes {
                wanted.expect(wanted.on, Instant::now() + PATIENCE, Why::Arrival);
            } else {
                wanted.asked = None;
            }
        });
    }

    fn change(&self, change: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.shared.lock();
        change(&mut wanted);
        wanted.is_new = true;
        self.shared.allow(&wanted);
        self.shared.look_after(&mut wanted, &self.events);
        self.shared.changed.notify_all();
    }
}

impl Wanted {
    fn expect(&mut self, on: bool, until: Instant, why: Why) {
        self.asked = Some(Asked { on, until, why });
        self.is_late = false;
    }
}

impl Shared {
    fn new(on: bool, in_front: bool) -> Self {
        let wanted = Wanted {
            is_new: true,
            picture: None,
            on,
            in_front,
            returned: false,
            cleared: false,
            asked: None,
            is_watched: false,
            is_late: false,
        };
        Self {
            wanted: Mutex::new(wanted),
            changed: Condvar::new(),
            may_draw: AtomicBool::new(on && in_front),
            may_blacken: AtomicBool::new(in_front),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().expect("a panic ends the whole process")
    }

    fn allow(&self, wanted: &Wanted) {
        let may_draw = wanted.on && wanted.in_front;
        self.may_draw.store(may_draw, Ordering::Release);
        self.may_blacken.store(wanted.in_front, Ordering::Release);
    }

    /// Makes sure that the person gets an answer, even if the display hangs.
    fn look_after(self: &Arc<Self>, wanted: &mut Wanted, events: &Sender<Event>) {
        if wanted.asked.is_some() && !wanted.is_watched {
            let (shared, events) = (self.clone(), events.clone());
            let watch = move || shared.watch(&events);
            wanted.is_watched = thread::Builder::new().spawn(watch).is_ok();
        }
    }

    /// Runs as long as an answer is missing, and gives it when it is too late.
    fn watch(&self, events: &Sender<Event>) {
        let mut wanted = self.lock();
        while let Some(asked) = wanted.asked {
            let left = asked.until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.answer(&mut wanted, asked.on, false, events);
            } else {
                let waited = self.changed.wait_timeout(wanted, left);
                wanted = waited.expect("a panic ends the whole process").0;
            }
        }
        wanted.is_watched = false;
    }

    /// Tells the person what came of it, unless they want something else now.
    fn answer(&self, wanted: &mut Wanted, on: bool, worked: bool, events: &Sender<Event>) {
        let asked = wanted.asked.take_if(|asked| asked.on == on);
        let is_late = !on && worked && std::mem::take(&mut wanted.is_late);
        if let Some(asked) = asked {
            if on && !worked {
                // Then the person gets it off, and hears whether it is.
                wanted.on = false;
                wanted.is_new = true;
                wanted.expect(false, Instant::now() + PATIENCE, Why::Arrival);
                self.allow(wanted);
            }
            wanted.is_late = !on && !worked;
            let is_usual = asked.why == Why::Doubt || on && asked.why == Why::Arrival;
            if !worked || !is_usual {
                let _ = events.send(Event::ScreenTurned { on, worked });
            }
            self.changed.notify_all();
        } else if is_late {
            let _ = events.send(Event::ScreenTurned { on, worked });
        }
    }
}

struct State<D: Display> {
    display: Arc<D>,
    shared: Arc<Shared>,
    events: Sender<Event>,
    on: bool,
    in_front: bool,
    asked: Option<Asked>,
    /// Whether the screen was asked to be off, whatever came of it.
    is_dark: bool,
    off: Option<(D::Off, Reasons)>,
    /// Whether the reasons had already changed at the last look.
    changed: bool,
    last_look: Option<Instant>,
    /// The memory that is all black.
    black: Option<Shape>,
    /// The screens that were on and have to come back.
    lit: Vec<String>,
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

impl<D: Display> State<D> {
    fn new(display: D, shared: Arc<Shared>, events: Sender<Event>) -> Self {
        Self {
            display: Arc::new(display),
            shared,
            events,
            on: false,
            in_front: false,
            asked: None,
            is_dark: false,
            off: None,
            changed: false,
            last_look: None,
            black: None,
            lit: Vec::new(),
            picture: None,
            caption: None,
            over_since: None,
            drawn: None,
            complained: false,
        }
    }

    /// Waits until there is something to do, and takes it over.
    fn take(&mut self) {
        let wait = if self.caption.is_some() { FOLLOW } else { LOOK };
        let wanted = self.shared.lock();
        let waited = self
            .shared
            .changed
            .wait_timeout_while(wanted, wait, |wanted| !wanted.is_new);
        let mut wanted = waited.expect("a panic ends the whole process").0;
        wanted.is_new = false;
        if let Some((picture, caption)) = wanted.picture.take() {
            (self.picture, self.caption) = (Some(picture), caption);
            self.over_since = None;
            self.drawn = None;
        }
        let returned = std::mem::take(&mut wanted.returned);
        if std::mem::take(&mut wanted.cleared) || returned || !wanted.in_front {
            (self.drawn, self.black) = (None, None);
        }
        let is_same = (self.on, self.in_front) == (wanted.on, wanted.in_front);
        if !is_same || returned || wanted.asked.is_some() {
            self.last_look = None;
        }
        (self.on, self.in_front) = (wanted.on, wanted.in_front);
        self.asked = wanted.asked;
        drop(wanted);
        if returned {
            self.draw_after_switch();
        }
    }

    /// The kernel says that a console is in front and only then clears it. The
    /// picture is drawn at once, and once more after that. The wait has a thread
    /// of its own, because nothing can end it if the kernel hangs.
    fn draw_after_switch(&self) {
        let (display, shared) = (self.display.clone(), self.shared.clone());
        let wait = move || {
            display.wait_for_switch();
            let mut wanted = shared.lock();
            (wanted.cleared, wanted.is_new) = (true, true);
            shared.changed.notify_all();
        };
        // Without the thread there is still the first picture.
        let _ = thread::Builder::new().spawn(wait);
    }

    fn act(&mut self) {
        self.let_caption_go();
        if !self.in_front {
            self.off = None;
        } else if self.on {
            if self.is_dark && !self.turn_on() {
                self.answer(true, false);
                return;
            }
            self.is_dark = false;
            self.answer(true, true);
            let drawn = self.draw();
            self.report("draw the picture", drawn);
        } else if self.last_look.is_none_or(|last| last.elapsed() >= LOOK) {
            self.last_look = Some(Instant::now());
            self.is_dark = true;
            let result = self.turn_off();
            if result.is_ok() {
                self.answer(false, true);
            } else if self.asked.is_some_and(|asked| asked.why == Why::Key) {
                self.answer(false, false);
            } else {
                self.doubt();
            }
            self.report("turn the screen off", result);
        }
    }

    /// What the person was told may be wrong now. They have to know if it stays
    /// so.
    fn doubt(&self) {
        let mut wanted = self.shared.lock();
        if wanted.asked.is_none() && !wanted.is_late && !wanted.on {
            wanted.expect(false, Instant::now() + PATIENCE, Why::Doubt);
            self.shared.look_after(&mut wanted, &self.events);
        }
    }

    fn answer(&self, on: bool, worked: bool) {
        let mut wanted = self.shared.lock();
        self.shared.answer(&mut wanted, on, worked, &self.events);
    }

    /// Fails unless nobody can read anything now.
    fn turn_off(&mut self) -> io::Result<()> {
        // First, so that it is gone from here on.
        let blackened = self.blacken();
        let power = self.cut_power(blackened.is_ok());
        blackened.and(power)
    }

    fn blacken(&mut self) -> io::Result<()> {
        if self.black.is_some() && self.black == self.display.shape().ok() {
            return Ok(());
        }
        let shared = &self.shared;
        let may_go_on = || shared.may_blacken.load(Ordering::Acquire);
        self.drawn = None;
        self.black = self.display.blacken(&may_go_on)?;
        if self.black.is_none() {
            return Err(io::Error::other("another console is in front"));
        }
        Ok(())
    }

    fn cut_power(&mut self, is_black: bool) -> io::Result<()> {
        let screens = self.display.plugged_in();
        let reasons = Reasons {
            others_too: self.display.sound_is_elsewhere(),
            plugged_in: screens.iter().map(|screen| screen.name.clone()).collect(),
        };
        if let Some((off, old)) = &mut self.off {
            // A sound device may be closed for a moment. Twice in a row counts.
            let changed = *old != reasons || check_power(&screens, old.others_too).is_err();
            let counts = std::mem::replace(&mut self.changed, changed) && changed;
            if !counts {
                return check_power(&screens, old.others_too);
            }
            self.changed = false;
            let same_screens = old.plugged_in == reasons.plugged_in;
            if same_screens && reasons.others_too && !old.others_too {
                self.display.turn_off_others(off)?;
                *old = reasons;
                return check_power(&self.display.plugged_in(), true);
            }
            if !is_black {
                // Letting go of the screens would show what is left.
                return Err(io::Error::other("the picture is still in the memory"));
            }
        }
        // The kernel lights all screens that are there now, all black.
        self.off = None;
        for screen in self.display.plugged_in() {
            if screen.is_on && !self.lit.contains(&screen.name) {
                self.lit.push(screen.name);
            }
        }
        let others_too = reasons.others_too;
        self.off = Some((self.display.turn_off(others_too)?, reasons));
        check_power(&self.display.plugged_in(), others_too)
    }

    /// Whether every screen that was on is on again.
    fn turn_on(&mut self) -> bool {
        (self.off, self.drawn) = (None, None);
        for _ in 0..TRIES {
            let screens = self.display.plugged_in();
            let is_lit = if screens.iter().any(|screen| self.lit.contains(&screen.name)) {
                let was_on = |screen: &&Plugged| self.lit.contains(&screen.name);
                screens.iter().filter(was_on).all(|screen| screen.is_on)
            } else {
                screens.is_empty() || screens.iter().any(|screen| screen.is_on)
            };
            if is_lit {
                self.lit.clear();
                return true;
            }
            self.display.light();
            thread::sleep(NEXT_TRY);
        }
        false
    }

    /// Also without a screen: if one comes back, old words must not.
    fn let_caption_go(&mut self) {
        if self.caption.as_ref().is_some_and(Caption::is_over)
            && self.over_since.get_or_insert_with(Instant::now).elapsed() > captions::STAYS
        {
            self.caption = None;
        }
    }

    fn draw(&mut self) -> io::Result<()> {
        let Some(picture) = &self.picture else {
            return Ok(());
        };
        let shape = self.display.shape()?;
        let about = shape.about()?;
        let columns = Layout::new(about.width, about.height).caption_columns();
        let caption = self.caption.as_ref();
        let lines = caption.map_or(Vec::new(), |caption| caption.lines(columns));
        let wanted = (shape, lines);
        if self.drawn.as_ref() != Some(&wanted) {
            (self.drawn, self.black) = (None, None);
            let shared = &self.shared;
            let may_go_on = || shared.may_draw.load(Ordering::Acquire);
            if self.display.draw(picture, &wanted.1, &may_go_on)? {
                self.drawn = Some(wanted);
            }
        }
        Ok(())
    }

    /// Without a screen everything else goes on. One line in the log is enough
    /// until it works again.
    fn report(&mut self, what: &str, result: io::Result<()>) {
        match result {
            Ok(()) => self.complained = false,
            Err(problem) if !std::mem::replace(&mut self.complained, true) => {
                eprintln!("cannot {what}: {problem}");
            }
            Err(_) => {}
        }
    }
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
mod tests {
    use super::*;
    use headland_speech::fake::{Device, FakeSound, FakeVoice};
    use headland_speech::{Devices, Manner, Progress, Speaker, Trace};
    use headland_structure::{Content, Place};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};

    /// A display that can go wrong in every way.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Machine>>);

    #[derive(Default)]
    struct Machine {
        /// Whether there is anything to read in the memory.
        picture: bool,
        panel_is_off: bool,
        drawings: u32,
        holders: u32,
        no_memory: bool,
        blackening_fails: bool,
        power_fails: bool,
        /// So often the panel stays dark when it should be lit.
        stays_dark: u32,
        drawing_hangs: bool,
        /// The kernel clears the screen when this is over, and not before.
        switching: bool,
    }

    struct Held(Fake);

    impl Drop for Held {
        fn drop(&mut self) {
            self.0.get().holders -= 1;
            self.0.light();
        }
    }

    impl Fake {
        fn get(&self) -> MutexGuard<'_, Machine> {
            self.0.lock().unwrap()
        }

        fn is_readable(&self) -> bool {
            self.get().picture
        }
    }

    impl Display for Fake {
        type Off = Held;

        fn shape(&self) -> io::Result<Shape> {
            if self.get().no_memory {
                return Err(io::ErrorKind::NotFound.into());
            }
            Ok(Shape::of(1920, 1080))
        }

        fn draw(
            &self,
            _: &Picture,
            _: &[String],
            may_go_on: &dyn Fn() -> bool,
        ) -> io::Result<bool> {
            self.get().drawings += 1;
            self.get().picture = true;
            while self.get().drawing_hangs {
                thread::sleep(Duration::from_millis(5));
            }
            Ok(may_go_on())
        }

        fn blacken(&self, may_go_on: &dyn Fn() -> bool) -> io::Result<Option<Shape>> {
            if self.get().blackening_fails {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            self.get().picture = false;
            Ok(may_go_on().then(|| Shape::of(1920, 1080)))
        }

        fn turn_off(&self, _: bool) -> io::Result<Held> {
            let mut machine = self.get();
            if machine.power_fails {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            machine.panel_is_off = true;
            machine.holders += 1;
            Ok(Held(self.clone()))
        }

        fn turn_off_others(&self, _: &Held) -> io::Result<()> {
            Ok(())
        }

        fn light(&self) {
            let mut machine = self.get();
            if machine.stays_dark > 0 {
                machine.stays_dark -= 1;
            } else if machine.holders == 0 {
                machine.panel_is_off = false;
            }
        }

        fn plugged_in(&self) -> Vec<Plugged> {
            let screen = |name: &str, is_panel, is_on| Plugged {
                name: name.into(),
                is_on,
                is_panel,
            };
            let panel = !self.get().panel_is_off;
            vec![screen("panel", true, panel), screen("other", false, true)]
        }

        fn sound_is_elsewhere(&self) -> bool {
            false
        }

        fn wait_for_switch(&self) {
            while self.get().switching {
                thread::sleep(Duration::from_millis(5));
            }
            self.get().picture = false;
        }
    }

    fn start(fake: &Fake, on: bool) -> (Screen, Receiver<Event>) {
        let (events, inbox) = channel();
        let screen = Screen::start(fake.clone(), on, true, events);
        show(&screen, None);
        (screen, inbox)
    }

    fn show(screen: &Screen, caption: Option<Caption>) {
        let place = Place {
            name: "Launcher".into(),
            content: Content::Document(vec!["Notes".into()]),
        };
        screen.show(Picture::new(&place, 0, &[]), caption);
    }

    fn words_that_are_over() -> Arc<Progress> {
        let devices = Devices {
            wanted: "default".into(),
            safe: "default".into(),
        };
        let mut speaker = Speaker::start(
            vec![FakeVoice::load()],
            |_| FakeSound::new(Device::Playing),
            devices,
            Vec::new,
            Vec::new,
            Trace::off(),
            |_| {},
        );
        let progress = speaker.say("Notes", Manner::default());
        speaker.stop();
        until("over", || progress.is_over());
        progress
    }

    /// Waits until it is so.
    fn until(what: &str, is_so: impl Fn() -> bool) {
        let start = Instant::now();
        while !is_so() {
            assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn answer(inbox: &Receiver<Event>, on: bool, worked: bool) {
        let event = inbox.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(event, Event::ScreenTurned { on, worked });
    }

    /// Long enough for two looks at the screens.
    fn wait() {
        thread::sleep(LOOK * 5 / 2);
    }

    #[test]
    fn off_is_dark_and_black_until_the_person_wants_it_on() {
        let fake = Fake::default();
        let (screen, inbox) = start(&fake, true);
        until("drawn", || fake.is_readable());
        screen.turn(false);
        answer(&inbox, false, true);
        assert!(!fake.is_readable() && fake.get().panel_is_off);
        show(&screen, None);
        wait();
        assert!(!fake.is_readable() && fake.get().panel_is_off);
        screen.turn(true);
        answer(&inbox, true, true);
        until("drawn", || fake.is_readable());
        assert!(!fake.get().panel_is_off);
    }

    #[test]
    fn off_is_not_said_while_the_picture_can_be_read() {
        let fake = Fake::default();
        let (screen, inbox) = start(&fake, true);
        until("drawn", || fake.is_readable());
        fake.get().blackening_fails = true;
        screen.turn(false);
        answer(&inbox, false, false);
        // At least the panel is off, and the picture goes as soon as it can.
        assert!(fake.get().panel_is_off);
        fake.get().blackening_fails = false;
        answer(&inbox, false, true);
        assert!(!fake.is_readable());
    }

    #[test]
    fn nothing_is_drawn_after_the_power_stayed_on() {
        let fake = Fake::default();
        let (screen, inbox) = start(&fake, true);
        until("drawn", || fake.is_readable());
        fake.get().power_fails = true;
        screen.turn(false);
        answer(&inbox, false, false);
        show(&screen, None);
        wait();
        assert!(!fake.is_readable());
        screen.turn(true);
        answer(&inbox, true, true);
        until("drawn", || fake.is_readable());
    }

    #[test]
    fn a_display_that_hangs_gets_an_answer_and_no_queue() {
        let fake = Fake::default();
        let (screen, inbox) = start(&fake, true);
        fake.get().drawing_hangs = true;
        show(&screen, None);
        until("drawing", || fake.get().drawings > 0);
        let asked = Instant::now();
        screen.turn(false);
        let progress = Arc::<Progress>::default();
        for _ in 0..1000 {
            let caption = Caption::new("Notes".into(), progress.clone());
            show(&screen, Some(caption));
        }
        assert!(Arc::strong_count(&progress) <= 3);
        answer(&inbox, false, false);
        let waited = asked.elapsed();
        assert!(waited > Duration::from_secs(2) && waited < Duration::from_secs(4));
        // It comes back. What was drawn meanwhile goes, and nothing new comes.
        fake.get().drawing_hangs = false;
        answer(&inbox, false, true);
        assert!(!fake.is_readable() && fake.get().panel_is_off);
        wait();
        assert!(!fake.is_readable());
    }

    #[test]
    fn a_panel_that_stays_dark_is_not_called_on() {
        let fake = Fake::default();
        let (screen, inbox) = start(&fake, true);
        until("drawn", || fake.is_readable());
        screen.turn(false);
        answer(&inbox, false, true);
        fake.get().stays_dark = u32::MAX;
        screen.turn(true);
        answer(&inbox, true, false);
        answer(&inbox, false, true);
        show(&screen, None);
        wait();
        assert!(!fake.is_readable());
        // The next try can work, also if it takes the kernel a few times.
        fake.get().stays_dark = 3;
        screen.turn(true);
        answer(&inbox, true, true);
        until("drawn", || fake.is_readable());
        assert!(!fake.get().panel_is_off);
    }

    #[test]
    fn draws_again_after_the_kernel_has_cleared_the_console() {
        let fake = Fake::default();
        let (screen, _inbox) = start(&fake, true);
        until("drawn", || fake.is_readable());
        screen.in_front(false);
        fake.get().switching = true;
        let before = fake.get().drawings;
        screen.in_front(true);
        // At once, even if the kernel never gets done.
        until("drawn", || fake.get().drawings > before);
        fake.get().switching = false;
        until("cleared", || fake.get().drawings > before + 1);
        until("drawn", || fake.is_readable());
    }

    #[test]
    fn other_consoles_are_shown_and_it_is_dark_after_them() {
        let fake = Fake::default();
        let (screen, inbox) = start(&fake, false);
        answer(&inbox, false, true);
        assert!(!fake.is_readable() && fake.get().panel_is_off);
        screen.in_front(false);
        until("lit", || !fake.get().panel_is_off);
        fake.get().power_fails = true;
        screen.in_front(true);
        // Nobody asked, so it keeps trying first.
        let soon = inbox.recv_timeout(Duration::from_secs(1));
        assert_eq!(soon, Err(RecvTimeoutError::Timeout));
        answer(&inbox, false, false);
        assert!(!fake.is_readable());
    }

    #[test]
    fn a_question_from_before_another_console_is_answered_after_it() {
        let fake = Fake::default();
        let (screen, inbox) = start(&fake, true);
        fake.get().drawing_hangs = true;
        show(&screen, None);
        until("drawing", || fake.get().drawings > 0);
        screen.turn(false);
        screen.in_front(false);
        let meanwhile = inbox.recv_timeout(PATIENCE + LOOK);
        assert_eq!(meanwhile, Err(RecvTimeoutError::Timeout));
        fake.get().drawing_hangs = false;
        screen.in_front(true);
        answer(&inbox, false, true);
        assert!(!fake.is_readable() && fake.get().panel_is_off);
    }

    #[test]
    fn the_person_is_told_when_it_is_no_longer_off() {
        let fake = Fake::default();
        let (_screen, inbox) = start(&fake, false);
        answer(&inbox, false, true);
        // For a moment, and nobody has to know.
        fake.get().panel_is_off = false;
        until("dark again", || fake.get().panel_is_off);
        wait();
        assert_eq!(inbox.try_recv().ok(), None);
        // For good.
        (fake.get().power_fails, fake.get().panel_is_off) = (true, false);
        answer(&inbox, false, false);
        wait();
        assert_eq!(inbox.try_recv().ok(), None);
        fake.get().power_fails = false;
        answer(&inbox, false, true);
    }

    #[test]
    fn captions_get_old_without_a_screen() {
        let (events, _inbox) = channel();
        let fake = Fake::default();
        fake.get().no_memory = true;
        let mut state = State::new(fake, Arc::new(Shared::new(true, true)), events);
        state.take();
        let words = words_that_are_over();
        state.caption = Some(Caption::new("Notes".into(), words));
        state.act();
        // Since now, and not since there is a screen again.
        let since = state.over_since.expect("the speech is over");
        state.over_since = since.checked_sub(captions::STAYS);
        thread::sleep(Duration::from_millis(5));
        state.act();
        assert!(state.caption.is_none());
    }
}
