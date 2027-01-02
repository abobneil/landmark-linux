//! Draws the picture and turns the screen off and on, on a thread of its own.
//! Speech and keys never wait for it, however slow or broken the screen is.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::captions::{self, Caption};
use headland_shell::drawing::Layout;
use headland_shell::picture::Picture;
use headland_shell::shell::Event;

use crate::console;
use crate::display::{self, About, Memory, Off};

/// How often the thread looks for a screen that was plugged in, and for the
/// real display driver, which may load after the shell has started.
const LOOK: Duration = Duration::from_millis(500);

/// How often a caption looks how far the voice has got.
const FOLLOW: Duration = Duration::from_millis(100);

/// How long turning the screen off may fail when nobody is waiting for it: at
/// startup the display driver comes after the shell.
const PATIENCE: Duration = Duration::from_secs(10);

enum Message {
    Show(Picture, Option<Caption>),
    Turn(bool),
    InFront(bool),
    /// The kernel may have cleared the screen after the picture was drawn.
    Cleared,
}

pub struct Screen {
    messages: Sender<Message>,
    may_draw: Arc<AtomicBool>,
}

impl Screen {
    pub fn start(on: bool, in_front: bool, events: Sender<Event>) -> Self {
        let (messages, inbox) = channel();
        let may_draw = Arc::new(AtomicBool::new(in_front));
        let mut state = State {
            messages: messages.clone(),
            events,
            may_draw: may_draw.clone(),
            in_front,
            on,
            give_up: Instant::now() + PATIENCE,
            off: None,
            changed: false,
            picture: None,
            caption: None,
            over_since: None,
            drawn: None,
            complained: false,
        };
        thread::spawn(move || state.run(&inbox));
        Self { messages, may_draw }
    }

    pub fn show(&self, picture: Picture, caption: Option<Caption>) {
        self.send(Message::Show(picture, caption));
    }

    pub fn turn(&self, on: bool) {
        self.send(Message::Turn(on));
    }

    /// Stops all drawing at once, until the next `in_front`.
    pub fn hold(&self) {
        self.may_draw.store(false, Ordering::Release);
    }

    pub fn in_front(&self, yes: bool) {
        self.may_draw.store(yes, Ordering::Release);
        self.send(Message::InFront(yes));
    }

    fn send(&self, message: Message) {
        // The thread ends only by a panic, and that ends the whole process.
        let _ = self.messages.send(message);
    }
}

struct State {
    /// To itself.
    messages: Sender<Message>,
    events: Sender<Event>,
    may_draw: Arc<AtomicBool>,
    in_front: bool,
    /// Whether the screen is to be on. A text console is always shown.
    on: bool,
    /// Until when to keep trying to turn it off.
    give_up: Instant,
    off: Option<(Off, Reasons)>,
    /// Whether the reasons had already changed at the last look.
    changed: bool,
    picture: Option<Picture>,
    caption: Option<Caption>,
    /// When the words of the caption ended.
    over_since: Option<Instant>,
    /// What is on the screen now: its size and the lines of the caption.
    drawn: Option<(About, Vec<String>)>,
    complained: bool,
}

/// What decides which screens are turned off.
#[derive(PartialEq, Eq)]
struct Reasons {
    /// Turned off, a screen plays no sound. So all but the built-in panel only
    /// go black, unless the sound comes from somewhere else.
    others_too: bool,
    plugged_in: Vec<String>,
}

impl Reasons {
    fn now() -> Self {
        let screens = display::plugged_in();
        Self {
            others_too: display::sound_is_elsewhere(),
            plugged_in: screens.into_iter().map(|(name, _)| name).collect(),
        }
    }
}

impl State {
    fn run(&mut self, inbox: &Receiver<Message>) {
        self.adjust();
        loop {
            let wait = if self.caption.is_some() { FOLLOW } else { LOOK };
            match inbox.recv_timeout(wait) {
                Ok(first) => {
                    self.take(first);
                    // Only the newest picture matters.
                    inbox.try_iter().for_each(|message| self.take(message));
                }
                Err(RecvTimeoutError::Timeout) => self.adjust(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let drawn = self.draw();
            self.report(drawn);
        }
    }

    fn take(&mut self, message: Message) {
        match message {
            Message::Show(picture, caption) => {
                self.picture = Some(picture);
                self.caption = caption;
                self.over_since = None;
                self.drawn = None;
            }
            Message::InFront(yes) => {
                if yes {
                    self.draw_after_switch();
                }
                self.in_front = yes;
                self.drawn = None;
                self.give_up = Instant::now() + PATIENCE;
                self.adjust();
            }
            Message::Cleared => self.drawn = None,
            Message::Turn(on) => {
                self.on = on;
                self.give_up = Instant::now();
                self.adjust();
                if on {
                    let screens = display::plugged_in();
                    let worked = screens.is_empty() || screens.iter().any(|(_, on)| *on);
                    self.answer(true, worked);
                } else if self.off.is_some() {
                    self.answer(false, true);
                }
            }
        }
    }

    /// The kernel says that a console is in front and only then clears it. The
    /// picture is drawn at once, and once more after that. The wait has a thread
    /// of its own, because nothing can end it if the kernel hangs.
    fn draw_after_switch(&self) {
        let messages = self.messages.clone();
        let wait = move || {
            console::wait_for_switch();
            let _ = messages.send(Message::Cleared);
        };
        // Without the thread there is still the first picture.
        let _ = thread::Builder::new().spawn(wait);
    }

    /// Makes the power of the screens what it should be now.
    fn adjust(&mut self) {
        if self.on || !self.in_front {
            if self.off.take().is_some() {
                self.drawn = None;
            }
            return;
        }
        let reasons = Reasons::now();
        if let Some((off, old)) = &mut self.off {
            // A sound device may be closed for a moment. Twice in a row counts.
            let changed = *old != reasons;
            if !changed || !std::mem::replace(&mut self.changed, true) {
                self.changed = changed;
                return;
            }
            self.changed = false;
            let same_screens = old.plugged_in == reasons.plugged_in;
            if same_screens && reasons.others_too && off.others().is_ok() {
                *old = reasons;
                return;
            }
        }
        // First, so that nobody sees or reads the picture from here on.
        let blackened = Memory::open().and_then(|memory| memory.blacken(|| self.may_draw()));
        self.report(blackened);
        self.drawn = None;
        // The kernel lights all screens that are there now, all black.
        self.off = None;
        match Off::new(reasons.others_too) {
            Ok(off) => self.off = Some((off, reasons)),
            Err(_) if Instant::now() < self.give_up => {}
            Err(problem) => {
                eprintln!("cannot turn the screen off: {problem}");
                self.on = true;
                self.answer(false, false);
            }
        }
    }

    fn answer(&self, on: bool, worked: bool) {
        let _ = self.events.send(Event::ScreenTurned { on, worked });
    }

    fn may_draw(&self) -> bool {
        self.may_draw.load(Ordering::Acquire)
    }

    fn draw(&mut self) -> io::Result<()> {
        let Some(picture) = self.picture.as_ref().filter(|_| self.on && self.in_front) else {
            return Ok(());
        };
        let memory = Memory::open()?;
        if let Some(caption) = &self.caption
            && caption.is_over()
            && self.over_since.get_or_insert_with(Instant::now).elapsed() > captions::STAYS
        {
            self.caption = None;
        }
        let columns = Layout::new(memory.about.width, memory.about.height).caption_columns();
        let caption = self.caption.as_ref();
        let lines = caption.map_or(Vec::new(), |caption| caption.lines(columns));
        let wanted = (memory.about.clone(), lines);
        if self.drawn.as_ref() != Some(&wanted) {
            self.drawn = None;
            memory.draw(picture, &wanted.1, || self.may_draw())?;
            self.drawn = Some(wanted);
            self.complained = false;
        }
        Ok(())
    }

    /// Without a screen everything else goes on. One line in the log is enough
    /// until drawing works again.
    fn report(&mut self, result: io::Result<()>) {
        if let Err(problem) = result
            && !std::mem::replace(&mut self.complained, true)
        {
            eprintln!("cannot draw the picture: {problem}");
        }
    }
}
