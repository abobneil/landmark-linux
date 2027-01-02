//! The screen thread's work, step by step and without the thread, on a display
//! that can go wrong in every way. At each call to the display anything else can
//! happen: keys, other consoles, answers that arrive late.

use super::*;

use std::cell::{Cell, RefCell, RefMut};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};

use headland_shell::light::{OFF, ON};
use headland_shell::messages::{SCREEN_NOT_OFF, SCREEN_NOT_ON};
use headland_shell::preferences::Preferences;
use headland_shell::saved::Saved;
use headland_shell::session::Session;
use headland_shell::settings::{Keeper, Settings};
use headland_shell::shell::{Machine, Shell};
use headland_speech::fake::{Device, FakeSound, FakeVoice, TempFolder};
use headland_speech::{Speaker, Trace};

const OWN: u8 = 1;
const OTHER: u8 = 2;

const INSERT: u16 = 110;
const CONTROL: u16 = 29;
const ALT: u16 = 56;
const ESCAPE: u16 = 1;
const DOWN: u16 = 108;
const F2: u16 = 60;

/// The display and the kernel of a computer that is not real.
#[derive(Default)]
struct Computer {
    front: u8,
    /// The console that is to come to the front.
    going_to: Option<u8>,
    /// Whether there is something to read in the memory.
    readable: bool,
    /// Changes when another memory takes the place of this one.
    memory: u32,
    panel_is_on: bool,
    holders: u32,
    sound_is_elsewhere: bool,
    drawings: u32,
    /// The newest request of the shell.
    request: Request,
    faults: Faults,
}

#[derive(Clone, Copy, Default)]
struct Faults {
    no_memory: bool,
    blackening: bool,
    power: bool,
    reading: bool,
    /// So often the panel stays dark when it should be lit.
    light: u32,
}

impl Computer {
    fn switch(&mut self) {
        if let Some(number) = self.going_to.take()
            && number != self.front
        {
            self.front = number;
            // The kernel clears the shell's console, and there is text on others.
            self.readable = number != OWN;
        }
    }

    fn light(&mut self) {
        if self.faults.light > 0 {
            self.faults.light -= 1;
        } else if self.holders == 0 {
            self.panel_is_on = true;
        }
    }

    fn fails(is_so: bool) -> io::Result<()> {
        if is_so {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

type Hook = Rc<RefCell<Option<Box<dyn FnMut()>>>>;

#[derive(Clone, Default)]
struct Fake {
    computer: Rc<RefCell<Computer>>,
    /// Runs at each call to the display.
    hook: Hook,
}

struct Held(Fake);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.get().holders -= 1;
        self.0.get().light();
    }
}

impl Fake {
    fn new() -> Self {
        let fake = Self::default();
        (fake.get().front, fake.get().panel_is_on) = (OWN, true);
        fake
    }

    fn get(&self) -> RefMut<'_, Computer> {
        self.computer.borrow_mut()
    }

    fn meanwhile(&self) {
        // What happens does not call the display itself.
        if let Some(hook) = &mut *self.hook.borrow_mut() {
            hook();
        }
    }
}

impl Display for Fake {
    type Off = Held;

    fn is_in_front(&self) -> bool {
        self.get().front == OWN
    }

    fn shape(&self) -> io::Result<Shape> {
        self.meanwhile();
        Computer::fails(self.get().faults.no_memory)?;
        Ok(Shape::of(1920 + self.get().memory, 1080))
    }

    fn draw(&self, _: &Picture, may_go_on: &dyn Fn() -> bool) -> io::Result<bool> {
        for _line in 0..3 {
            self.meanwhile();
            if !may_go_on() {
                return Ok(false);
            }
            let mut computer = self.get();
            Computer::fails(computer.faults.no_memory)?;
            assert_eq!(computer.front, OWN, "drawn on another console");
            assert!(computer.request.on, "drawn while it has to be off");
            computer.readable = true;
            computer.drawings += 1;
        }
        Ok(true)
    }

    fn blacken(&self, may_go_on: &dyn Fn() -> bool) -> io::Result<Option<Shape>> {
        let shape = self.shape()?;
        let memory = self.get().memory;
        for _line in 0..3 {
            self.meanwhile();
            if !may_go_on() {
                return Ok(None);
            }
            assert_eq!(self.get().front, OWN, "another console was made black");
        }
        Computer::fails(self.get().faults.blackening)?;
        let mut computer = self.get();
        // Written to a memory that nobody sees any more.
        computer.readable &= computer.memory != memory;
        Ok(Some(shape))
    }

    fn turn_off(&self, _: bool) -> io::Result<Held> {
        self.meanwhile();
        Computer::fails(self.get().faults.power)?;
        let mut computer = self.get();
        computer.panel_is_on = false;
        computer.holders += 1;
        drop(computer);
        self.meanwhile();
        Ok(Held(self.clone()))
    }

    fn turn_off_others(&self, _: &Held) -> io::Result<()> {
        Ok(())
    }

    fn light(&self) {
        let may_light = self.get().request.on || self.get().front != OWN;
        assert!(may_light, "lit while it has to be off");
        self.meanwhile();
        self.get().light();
    }

    fn plugged_in(&self) -> io::Result<Vec<Plugged>> {
        self.meanwhile();
        Computer::fails(self.get().faults.reading)?;
        let screen = |name: &str, is_panel, is_on| Plugged {
            name: name.into(),
            is_on,
            is_panel,
        };
        let other = !self.get().sound_is_elsewhere || self.get().holders == 0;
        Ok(vec![
            screen("panel", true, self.get().panel_is_on),
            screen("other", false, other),
        ])
    }

    fn sound_is_elsewhere(&self) -> bool {
        self.get().sound_is_elsewhere
    }
}

// One thing after another.

struct Steps {
    fake: Fake,
    worker: Worker<Fake>,
    screen: Screen,
    inbox: Receiver<Event>,
    now: Instant,
}

impl Steps {
    fn new() -> Self {
        let (fake, shared, (events, inbox)) = (Fake::new(), Arc::<Shared>::default(), channel());
        let steps = Self {
            worker: Worker::new(fake.clone(), shared.clone(), events),
            fake,
            screen: Screen(shared),
            inbox,
            now: Instant::now(),
        };
        steps.screen.show(picture());
        steps
    }

    fn ask(&mut self, on: bool) {
        let number = self.fake.get().request.number + 1;
        let request = Request {
            number,
            on,
            in_front: true,
        };
        self.fake.get().request = request;
        self.screen.ask(request);
    }

    /// Lets this time pass, and answers with what the shell hears.
    fn after(&mut self, milliseconds: u64) -> Vec<(u64, bool)> {
        self.now += Duration::from_millis(milliseconds);
        self.worker.take(Duration::ZERO);
        self.worker.act(self.now);
        let answers = self.inbox.try_iter().map(|event| match event {
            Event::ScreenTurned { request, worked } => (request, worked),
            other => panic!("{other:?}"),
        });
        answers.collect()
    }

    /// Whether the shell hears that the screen is no longer off while the
    /// display, which may take its time, still has something to do.
    fn takes_back_before_the_end(&mut self) -> bool {
        let (sender, receiver) = channel();
        self.worker.events = sender;
        let (answers, was_taken_back) = (Rc::new(receiver), Rc::new(Cell::new(false)));
        let (inbox, seen) = (answers.clone(), was_taken_back.clone());
        self.fake.hook.replace(Some(Box::new(move || {
            let answer = inbox.try_recv();
            seen.set(seen.get() || matches!(answer, Ok(Event::ScreenTurned { worked: false, .. })));
        })));
        self.after(500);
        assert!(answers.try_recv().is_err());
        was_taken_back.get()
    }

    fn is_dark(&self) -> bool {
        !self.fake.get().readable && !self.fake.get().panel_is_on
    }
}

fn picture() -> Picture {
    let place = headland_structure::Place {
        name: "Launcher".into(),
        content: headland_structure::Content::Document(vec!["Notes".into()]),
    };
    Picture::new(&place, 0, &[])
}

#[test]
fn off_is_dark_and_black_until_the_person_wants_it_on() {
    let mut steps = Steps::new();
    steps.ask(true);
    assert_eq!(steps.after(0), [(1, true)]);
    assert!(steps.fake.get().readable);
    steps.ask(false);
    assert_eq!(steps.after(0), [(2, true)]);
    assert!(steps.is_dark());
    steps.screen.show(picture());
    assert_eq!(steps.after(500), []);
    assert!(steps.is_dark());
    steps.ask(true);
    assert_eq!(steps.after(0), [(3, true)]);
    assert!(steps.fake.get().readable && steps.fake.get().panel_is_on);
}

#[test]
fn off_is_not_said_while_anything_is_left_or_not_known() {
    let faults: [fn(&mut Faults) -> &mut bool; 4] = [
        |faults| &mut faults.no_memory,
        |faults| &mut faults.blackening,
        |faults| &mut faults.power,
        |faults| &mut faults.reading,
    ];
    for fault in faults {
        let mut steps = Steps::new();
        steps.ask(true);
        steps.after(0);
        steps.ask(false);
        *fault(&mut steps.fake.get().faults) = true;
        for _ in 0..10 {
            assert_eq!(steps.after(500), []);
        }
        *fault(&mut steps.fake.get().faults) = false;
        let answers: Vec<_> = (0..3).flat_map(|_| steps.after(500)).collect();
        assert_eq!(answers, [(2, true)]);
        assert!(steps.is_dark());
        // Once it was off, the shell knows at once that it may not be.
        *fault(&mut steps.fake.get().faults) = true;
        steps.fake.get().memory += 1;
        steps.fake.get().panel_is_on = true;
        assert_eq!(steps.after(500), [(2, false)]);
        let answers: Vec<_> = (0..10).flat_map(|_| steps.after(500)).collect();
        assert_eq!(answers, []);
        *fault(&mut steps.fake.get().faults) = false;
        let answers: Vec<_> = (0..3).flat_map(|_| steps.after(500)).collect();
        assert_eq!(answers, [(2, true)]);
        assert!(steps.is_dark());
    }
}

#[test]
fn off_is_not_said_if_the_memory_changes_while_the_power_goes() {
    let mut steps = Steps::new();
    steps.ask(true);
    steps.after(0);
    steps.ask(false);
    let fake = steps.fake.clone();
    let hook = move || {
        // In the middle of it, and after the memory was made black.
        if fake.get().holders == 1 && fake.get().memory == 0 {
            (fake.get().memory, fake.get().readable) = (1, true);
        }
    };
    *steps.fake.hook.borrow_mut() = Some(Box::new(hook));
    assert_eq!(steps.after(0), [(2, true)]);
    assert!(steps.is_dark());
}

#[test]
fn off_is_not_said_if_anything_changes_at_any_moment_before() {
    let changes: [fn(&mut Computer); 3] = [
        |computer| (computer.memory, computer.readable) = (computer.memory + 1, true),
        |computer| (computer.front, computer.readable) = (OTHER, true),
        |computer| computer.panel_is_on = true,
    ];
    // Runs the change at this call to the display, and tells how many there were.
    let run = |change: fn(&mut Computer), moment: u32| {
        let mut steps = Steps::new();
        steps.ask(true);
        steps.after(0);
        steps.ask(false);
        let (fake, calls) = (steps.fake.clone(), Rc::new(Cell::new(0)));
        let count = calls.clone();
        let hook = move || {
            if count.replace(count.get() + 1) == moment {
                change(&mut fake.get());
            }
        };
        *steps.fake.hook.borrow_mut() = Some(Box::new(hook));
        let was_said = steps.after(0) == [(2, true)];
        assert!(!was_said || steps.is_dark(), "call {moment}");
        let calls = calls.get();
        if steps.fake.get().front == OTHER {
            assert!(!was_said, "call {moment}");
        } else if !was_said {
            let answers: Vec<_> = (0..3).flat_map(|_| steps.after(500)).collect();
            assert_eq!(answers, [(2, true)], "call {moment}");
            assert!(steps.is_dark());
        }
        calls
    };
    let calls = run(|_| (), 0);
    for moment in 0..calls {
        run(changes[0], moment);
        run(changes[1], moment);
        // The very last call is no longer about the power.
        if moment + 1 < calls {
            run(changes[2], moment);
        }
    }
}

#[test]
fn another_console_keeps_its_light_before_the_shell_knows_of_it() {
    let mut steps = Steps::new();
    steps.ask(true);
    steps.after(0);
    steps.fake.get().front = OTHER;
    steps.ask(false);
    assert_eq!(steps.after(0), []);
    assert_eq!(steps.fake.get().holders, 0);
    assert!(steps.fake.get().panel_is_on);

    // The same if it comes while the picture is made black.
    let mut steps = Steps::new();
    steps.ask(true);
    steps.after(0);
    steps.ask(false);
    let fake = steps.fake.clone();
    let hook = move || fake.get().front = OTHER;
    *steps.fake.hook.borrow_mut() = Some(Box::new(hook));
    assert_eq!(steps.after(0), []);
    assert!(steps.fake.get().panel_is_on);
}

#[test]
fn on_is_not_said_if_the_light_goes_while_the_picture_is_drawn() {
    let mut steps = Steps::new();
    steps.ask(false);
    steps.after(0);
    steps.ask(true);
    let (fake, mut is_over) = (steps.fake.clone(), false);
    let hook = move || {
        // As soon as the first line is there.
        if fake.get().readable && !std::mem::replace(&mut is_over, true) {
            fake.get().panel_is_on = false;
            fake.get().faults.light = 2;
        }
    };
    *steps.fake.hook.borrow_mut() = Some(Box::new(hook));
    assert_eq!(steps.after(0), []);
    assert_eq!(steps.worker.pause(), NEXT_TRY);
    assert_eq!(steps.after(200), [(2, true)]);
    assert!(steps.fake.get().readable && steps.fake.get().panel_is_on);
}

#[test]
fn a_picture_that_is_no_longer_wanted_gets_no_light() {
    let mut steps = Steps::new();
    steps.ask(false);
    steps.after(0);
    steps.ask(true);
    let (fake, screen) = (steps.fake.clone(), Screen(steps.screen.0.clone()));
    let hook = move || {
        let mut computer = fake.get();
        assert!(computer.request.on || !(computer.readable && computer.panel_is_on));
        // The key comes again as soon as the first line is there.
        if computer.readable && computer.request.on {
            computer.panel_is_on = false;
            computer.request = Request {
                number: 3,
                on: false,
                in_front: true,
            };
            screen.ask(computer.request);
        }
    };
    *steps.fake.hook.borrow_mut() = Some(Box::new(hook));
    assert_eq!(steps.after(0), []);
    assert!(!steps.fake.get().panel_is_on);
    assert_eq!(steps.after(0), [(3, true)]);
    assert!(steps.is_dark());
}

#[test]
fn off_is_taken_back_before_anything_else_once_the_memory_stays_readable() {
    let mut steps = Steps::new();
    steps.ask(false);
    steps.after(0);
    steps.fake.get().memory += 1;
    steps.fake.get().readable = true;
    steps.fake.get().faults.blackening = true;
    assert!(steps.takes_back_before_the_end());
}

#[test]
fn off_is_taken_back_before_another_console_gets_its_light() {
    let mut steps = Steps::new();
    steps.ask(false);
    assert_eq!(steps.after(0), [(1, true)]);
    // The shell does not know of it yet.
    steps.fake.get().front = OTHER;
    assert!(steps.takes_back_before_the_end());
    assert!(steps.fake.get().panel_is_on);
}

#[test]
fn another_console_gets_its_light_also_at_a_later_try() {
    let mut steps = Steps::new();
    steps.ask(false);
    steps.after(0);
    let away = Request {
        number: 2,
        on: false,
        in_front: false,
    };
    steps.fake.get().request = away;
    steps.screen.ask(away);
    // The person is back already, and the shell does not know it.
    for _ in 0..3 {
        assert_eq!(steps.after(500), []);
        assert!(steps.is_dark());
    }
    steps.fake.get().front = OTHER;
    steps.fake.get().faults.light = TRIES;
    for _ in 1..TRIES {
        assert_eq!(steps.after(500), []);
        assert!(!steps.fake.get().panel_is_on);
    }
    steps.after(500);
    assert!(steps.fake.get().panel_is_on);
}

#[test]
fn on_is_said_only_once_the_picture_can_be_seen() {
    let mut steps = Steps::new();
    steps.ask(false);
    steps.after(0);
    // The last of all tries counts too.
    steps.fake.get().faults.light = TRIES;
    steps.ask(true);
    for _ in 1..TRIES {
        assert_eq!(steps.after(200), []);
        assert_eq!(steps.worker.pause(), NEXT_TRY);
    }
    assert_eq!(steps.after(200), [(2, true)]);
    assert!(steps.fake.get().readable && steps.fake.get().panel_is_on);

    for fault in [
        |faults: &mut Faults| faults.no_memory = true,
        |faults: &mut Faults| faults.reading = true,
        |faults: &mut Faults| faults.light = u32::MAX,
    ] {
        let mut steps = Steps::new();
        steps.ask(false);
        steps.after(0);
        fault(&mut steps.fake.get().faults);
        steps.ask(true);
        let answers: Vec<_> = (0..20).flat_map(|_| steps.after(200)).collect();
        assert_eq!(answers, []);
    }
}

#[test]
fn a_display_that_comes_late_gets_the_picture_by_itself() {
    for on in [true, false] {
        let mut steps = Steps::new();
        // The device files have no rights yet.
        let faults = &mut steps.fake.get().faults.clone();
        (faults.no_memory, faults.power) = (true, true);
        steps.fake.get().faults = *faults;
        steps.ask(on);
        for _ in 0..10 {
            assert_eq!(steps.after(500), []);
        }
        assert!(!steps.worker.complained);
        steps.fake.get().faults = Faults::default();
        assert_eq!(steps.after(500), [(1, true)]);
        assert_eq!(steps.fake.get().readable, on);
        assert_eq!(steps.fake.get().panel_is_on, on);
    }
    // Without the real driver nothing is known about the light.
    let mut steps = Steps::new();
    steps.fake.get().faults.reading = true;
    steps.ask(true);
    assert_eq!(steps.after(0), []);
    assert!(steps.fake.get().readable);
}

#[test]
fn other_screens_go_off_once_they_play_no_sound() {
    let mut steps = Steps::new();
    steps.ask(false);
    assert_eq!(steps.after(0), [(1, true)]);
    steps.fake.get().sound_is_elsewhere = true;
    // A sound device may be closed for a moment.
    steps.after(200);
    assert!(
        steps
            .worker
            .off
            .as_ref()
            .is_some_and(|off| !off.1.others_too)
    );
    steps.after(500);
    assert!(
        steps
            .worker
            .off
            .as_ref()
            .is_some_and(|off| off.1.others_too)
    );
}

#[test]
fn a_moment_without_sound_is_counted_anew_each_time_the_screen_goes_off() {
    let mut steps = Steps::new();
    for _ in 0..2 {
        steps.fake.get().sound_is_elsewhere = false;
        steps.ask(false);
        steps.after(1000);
        steps.fake.get().sound_is_elsewhere = true;
        steps.after(0);
        let off = steps.worker.off.as_ref();
        assert!(off.is_some_and(|(_, why)| !why.others_too));
        steps.ask(true);
        steps.after(0);
    }
}

// Everything in any order.

/// The shell's side: the real screen's front.
struct Glass {
    screen: Screen,
    computer: Rc<RefCell<Computer>>,
}

impl Machine for Glass {
    fn show(&mut self, picture: Picture) {
        self.screen.show(picture);
    }

    fn ask_screen(&mut self, request: Request) {
        self.computer.borrow_mut().request = request;
        self.screen.ask(request);
    }

    fn show_console(&mut self, number: u8) {
        self.computer.borrow_mut().going_to = Some(number);
    }
}

/// Hears what the shell says, by following its speech trace.
struct Ear {
    trace: PathBuf,
    file: BufReader<File>,
    words: Vec<String>,
    _folder: TempFolder,
}

impl Ear {
    fn new(folder: TempFolder) -> Self {
        let trace = folder.join("trace");
        Self {
            file: BufReader::new(File::open(&trace).unwrap()),
            trace,
            words: Vec::new(),
            _folder: folder,
        }
    }

    fn listen(&mut self) {
        loop {
            let mut line = String::new();
            while self.file.read_line(&mut line).unwrap() > 0 {
                if line.contains("\"event\":\"queued\"") {
                    self.words.push(std::mem::take(&mut line));
                }
                line.clear();
            }
            // A full trace is set aside, and a new one begins. For a moment
            // there is none.
            let Ok(now) = std::fs::metadata(&self.trace) else {
                thread::yield_now();
                continue;
            };
            if now.ino() == self.file.get_ref().metadata().unwrap().ino() {
                return;
            }
            self.file = BufReader::new(File::open(&self.trace).unwrap());
        }
    }
}

struct World {
    chance: Cell<u64>,
    fake: Fake,
    shell: RefCell<Shell<Glass>>,
    /// Keys and consoles, in the order in which the input thread saw them, and
    /// the answers of the screen among them.
    queue: RefCell<VecDeque<Event>>,
    answers: Receiver<Event>,
    ear: RefCell<Ear>,
    /// The console in front as the input thread knows it.
    seen: Cell<u8>,
    /// Whether the front console changed since it looked.
    changed: Cell<bool>,
    /// Whether the shell was told that the person is at another console.
    away: Cell<bool>,
    /// What the person wanted last, as far as the shell got the key.
    wanted: Cell<bool>,
    is_insert_down: Cell<bool>,
    /// The request of the screen for which the person wanted silence.
    silenced: Cell<u64>,
}

impl World {
    fn new(seed: u64) -> (Rc<Self>, Worker<Fake>) {
        let (fake, shared, (events, answers)) = (Fake::new(), Arc::<Shared>::default(), channel());
        let glass = Glass {
            screen: Screen(shared.clone()),
            computer: fake.computer.clone(),
        };
        let mut settings = Settings::default();
        settings.heard_device = Some("default".into());
        let session = Session::new(Preferences::new(settings, "default", || {}), OWN);
        let folder = TempFolder::new();
        let speaker = Speaker::start(
            vec![FakeVoice::load()],
            |_| FakeSound::new(Device::Playing),
            vec!["default".into()],
            || Vec::new().into(),
            || Vec::new().into(),
            Trace::to_file(&folder.join("trace")).unwrap(),
            |_| {},
        );
        let keeper = Keeper::new(None, |_| {});
        let shell = Shell::start(session, speaker, glass, Saved::new(None), keeper, true);
        let world = Rc::new(Self {
            chance: Cell::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            fake: fake.clone(),
            shell: RefCell::new(shell),
            queue: RefCell::default(),
            answers,
            ear: RefCell::new(Ear::new(folder)),
            seen: Cell::new(OWN),
            changed: Cell::new(false),
            away: Cell::new(false),
            wanted: Cell::new(true),
            is_insert_down: Cell::new(false),
            silenced: Cell::new(0),
        });
        let inside = Rc::downgrade(&world);
        let hook = move || {
            let Some(world) = inside.upgrade() else {
                return;
            };
            if world.below(4) == 0 {
                world.something_happens();
            }
        };
        *fake.hook.borrow_mut() = Some(Box::new(hook));
        (world, Worker::new(fake, shared, events))
    }

    /// The same numbers for the same seed.
    fn below(&self, limit: u64) -> u64 {
        let mut chance = self.chance.get();
        chance ^= chance << 13;
        chance ^= chance >> 7;
        chance ^= chance << 17;
        self.chance.set(chance);
        (chance >> 20) % limit
    }

    fn computer(&self) -> RefMut<'_, Computer> {
        self.fake.get()
    }

    /// The input thread drops keys that are meant for another console.
    fn press(&self, codes: &[u16]) {
        if self.computer().front == OWN && self.seen.get() == OWN && !self.changed.get() {
            let keys = |down| {
                codes
                    .iter()
                    .map(move |code| Event::Key { code: *code, down })
            };
            self.queue
                .borrow_mut()
                .extend(keys(true).chain(keys(false)));
        }
    }

    fn switch(&self) {
        let before = self.computer().front;
        self.computer().switch();
        self.changed
            .set(self.changed.get() || self.computer().front != before);
    }

    /// As in `console::read_input`.
    fn look_at_the_front(&self) {
        let now = self.computer().front;
        let (changed, before) = (self.changed.replace(false), self.seen.replace(now));
        if now == OWN && (changed || before != OWN) {
            self.queue.borrow_mut().push_back(Event::Returned);
        } else if before == OWN && now != OWN {
            self.queue.borrow_mut().push_back(Event::Left);
        }
    }

    fn deliver(&self) -> bool {
        let Some(event) = self.queue.borrow_mut().pop_front() else {
            return false;
        };
        match event {
            Event::Left => self.away.set(true),
            Event::Returned => self.away.set(false),
            Event::Key {
                code: ESCAPE,
                down: true,
            } if !self.away.get() => self.wanted.set(!self.wanted.get()),
            Event::Key { code: INSERT, down } => self.is_insert_down.set(down),
            _ => {}
        }
        let is_stop = matches!(
            event,
            Event::Key {
                code: CONTROL,
                down: true
            }
        ) && !self.is_insert_down.get()
            && !self.away.get();
        self.ear.borrow_mut().listen();
        let before = self.ear.borrow().words.len();
        self.shell.borrow_mut().take(event);
        self.listen();
        if is_stop {
            self.silenced.set(self.computer().request.number);
            assert_eq!(self.ear.borrow().words.len(), before, "no silence");
        }
        true
    }

    fn tick(&self, later: Duration) {
        self.shell.borrow_mut().tick(Instant::now() + later);
        self.listen();
    }

    /// Lets the worker work. What it answers has to be true at this moment.
    fn work(&self, worker: &mut Worker<Fake>, now: Instant) {
        worker.take(Duration::ZERO);
        worker.act(now);
        for answer in self.answers.try_iter() {
            let computer = self.computer();
            if let Event::ScreenTurned { request, worked } = answer
                && request == computer.request.number
                && worked
            {
                let on = computer.request.on;
                assert_eq!(computer.front, OWN, "answered for another console");
                assert_eq!(computer.panel_is_on, on);
                // After a short look at another console the kernel has cleared
                // the picture. It comes again once the shell hears of that.
                assert!(on || !computer.readable, "off, and readable");
            }
            self.queue.borrow_mut().push_back(answer);
        }
    }

    /// A screen that did not go on counts as off.
    fn listen(&self) {
        self.ear.borrow_mut().listen();
        let request = self.computer().request;
        let said = self.last_words(&[SCREEN_NOT_ON, ON, SCREEN_NOT_OFF]);
        if said == Some(SCREEN_NOT_ON) && !request.on {
            self.wanted.set(false);
        }
        assert_eq!(request.on, self.wanted.get(), "not what the person wants");
    }

    /// Which of these was said last.
    fn last_words(&self, phrases: &[&'static str]) -> Option<&'static str> {
        let ear = self.ear.borrow();
        ear.words.iter().rev().find_map(|words| {
            let found = |phrase: &&&str| words.contains(**phrase);
            phrases.iter().find(found).copied()
        })
    }

    fn something_happens(&self) {
        match self.below(16) {
            0 | 1 => self.press(&[INSERT, CONTROL, ESCAPE]),
            2 => self.press(&[CONTROL, ALT, F2]),
            3 if self.below(4) == 0 => self.press(&[CONTROL]),
            3 => self.press(&[DOWN]),
            // The person at the other console, or somebody else.
            4 if self.computer().front != OWN => self.computer().going_to = Some(OWN),
            5 if self.below(4) == 0 => self.computer().going_to = Some(OTHER),
            6 | 7 => self.switch(),
            8 | 9 => self.look_at_the_front(),
            10..=12 => drop(self.deliver()),
            13 if self.below(4) == 0 => self.tick(Duration::from_secs(4)),
            14 if self.below(4) == 0 => {
                let mut computer = self.computer();
                computer.memory = (computer.memory + 1) % 8;
                // The kernel lights another memory too.
                (computer.readable, computer.panel_is_on) = (true, true);
            }
            15 if self.below(4) == 0 => {
                let faults = Faults {
                    no_memory: self.below(8) == 0,
                    blackening: self.below(8) == 0,
                    power: self.below(8) == 0,
                    reading: self.below(8) == 0,
                    light: self.below(4) as u32,
                };
                self.computer().faults = faults;
            }
            _ => {}
        }
    }

    /// Everything that is on its way arrives, and the person is at the shell.
    fn settle(&self, worker: &mut Worker<Fake>) {
        let hook = self.fake.hook.take();
        let settled = Instant::now();
        for second in 0..12 {
            if self.computer().front != OWN || self.computer().going_to.is_some() {
                self.computer().going_to = Some(OWN);
            }
            self.switch();
            self.look_at_the_front();
            while self.deliver() {}
            for half in 0..2 {
                let now = settled + Duration::from_millis(second * 1000 + half * 500);
                self.work(worker, now);
                while self.deliver() {}
            }
            // Two time limits: after that of "on" comes that of "off".
            if let 8 | 9 = second {
                self.tick(Duration::from_secs(4) * (second as u32 - 7));
            }
        }
        // "Screen off" waits until nothing else is being said. This key ends
        // the words, and has none of its own.
        self.press(&[INSERT]);
        while self.deliver() {}
        *self.fake.hook.borrow_mut() = hook;
    }

    /// What was said last about the screen is true.
    fn check(&self, is_healthy: bool) {
        let computer = self.computer();
        let is_dark = !computer.readable && !computer.panel_is_on;
        let said = self.last_words(&[OFF, SCREEN_NOT_OFF, ON]);
        if self.wanted.get() {
            assert_ne!(said, Some(OFF));
            if is_healthy {
                assert!(computer.readable && computer.panel_is_on, "on, and dark");
                assert_ne!(said, Some(SCREEN_NOT_OFF));
            }
        } else {
            assert!(said != Some(OFF) || is_dark, "called off, and it is not");
            if self.silenced.get() != computer.request.number {
                assert!(
                    said == Some(OFF) || said == Some(SCREEN_NOT_OFF),
                    "{said:?}"
                );
                assert!(!is_healthy || said == Some(OFF), "off, and not called so");
            }
        }
    }
}

fn in_any_order(seed: u64, rounds: u32) {
    let (world, mut worker) = World::new(seed);
    for round in 0..rounds {
        for _ in 0..world.below(60) {
            world.something_happens();
            if world.below(3) == 0 {
                let later = Duration::from_millis(world.below(3) * 2000);
                world.work(&mut worker, Instant::now() + later);
            }
        }
        let is_healthy = world.below(3) > 0;
        if is_healthy {
            world.computer().faults = Faults::default();
        }
        world.settle(&mut worker);
        world.check(is_healthy);
        // The next key press does the opposite.
        let before = world.wanted.get();
        world.press(&[INSERT, CONTROL, ESCAPE]);
        while world.deliver() {}
        assert_eq!(world.computer().request.on, !before, "round {round}");
        world.ear.borrow_mut().words.clear();
        world.computer().faults = Faults::default();
        world.settle(&mut worker);
        world.check(true);
    }
    *world.fake.hook.borrow_mut() = None;
}

#[test]
fn the_order_of_events_does_not_matter() {
    for seed in 1..=8 {
        in_any_order(seed, 200);
    }
}

/// `cargo test --release -- --ignored does_not_matter`, after a change to the screen.
#[test]
#[ignore = "takes minutes"]
fn the_order_of_events_does_not_matter_for_long() {
    for seed in 1..=200 {
        eprintln!("seed {seed}");
        in_any_order(seed, 5_000);
    }
}
