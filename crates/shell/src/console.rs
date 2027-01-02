//! The keyboard and the screen of a Linux text console.
//!
//! A text console is the simplest display that can show large, high-contrast
//! text: no graphics stack, and it works on every computer Linux starts on.
//! The kernel also joins all keyboards into one stream and gives it only to
//! the console in front, so the shell never hears keys meant for another.

use std::ffi::{CStr, c_uint};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::picture::{Picture, Row, Style};
use headland_shell::shell::{Event, Machine};

// From linux/kd.h and linux/vt.h.
const KDSKBMODE: libc::c_ulong = 0x4B45;
const K_MEDIUMRAW: libc::c_ulong = 2;
const VT_ACTIVATE: libc::c_ulong = 0x5606;
const KDFONTOP: libc::c_ulong = 0x4B72;
const KD_FONT_OP_SET_DEFAULT: c_uint = 2;
const KD_FONT_OP_SET_TALL: c_uint = 4;
const KD_FONT_OP_GET_TALL: c_uint = 5;

/// The kernel writes the name of the console in front here, such as "tty1".
const FRONT: &str = "/sys/class/tty/tty0/active";

/// How long the kernel gets to bring another console to the front.
const SWITCH_TIME: Duration = Duration::from_secs(1);

/// The console on standard input, and the screen on it.
pub struct Console {
    number: u8,
    screen: Screen,
}

impl Console {
    /// Takes over the keyboard and the screen. Without a console on standard
    /// input there is neither.
    pub fn take_over() -> io::Result<Self> {
        let console = io::stdin().as_raw_fd();
        // SAFETY: the calls get a valid file descriptor and structs that live
        // long enough. Whatever they change, systemd puts back (TTYReset=).
        let number = unsafe {
            let mut about: libc::stat = std::mem::zeroed();
            check(libc::fstat(console, &mut about))?;
            // Text consoles are the devices 4:1 to 4:63. Which one is in front
            // says nothing about which one is ours.
            let number = libc::minor(about.st_rdev);
            if libc::major(about.st_rdev) != 4 || !(1..=63).contains(&number) {
                return Err(io::Error::other("not a text console"));
            }
            let mut mode: libc::termios = std::mem::zeroed();
            check(libc::tcgetattr(console, &mut mode))?;
            libc::cfmakeraw(&mut mode);
            // Keep turning "\n" into a new line for anything else that writes here.
            mode.c_oflag |= libc::OPOST | libc::ONLCR;
            check(libc::tcsetattr(console, libc::TCSANOW, &mode))?;
            // Medium raw: every key going down and up, as Linux key codes.
            check(libc::ioctl(console, KDSKBMODE, K_MEDIUMRAW))?;
            number as u8
        };
        Ok(Self {
            number,
            screen: Screen::start(),
        })
    }

    pub fn number(&self) -> u8 {
        self.number
    }

    /// If that cannot be found out, speaking is better than waiting.
    pub fn is_in_front(&self) -> bool {
        File::open(FRONT)
            .and_then(|mut front| front_console(&mut front))
            .map_or(true, |front| front == self.number)
    }
}

impl Machine for Console {
    fn show(&mut self, picture: Picture) {
        self.screen.show(picture);
    }

    fn show_console(&mut self, number: u8) -> Result<(), String> {
        let switch = || -> io::Result<()> {
            let wanted = libc::c_ulong::from(number);
            // SAFETY: a valid file descriptor and a plain number.
            check(unsafe { libc::ioctl(libc::STDIN_FILENO, VT_ACTIVATE, wanted) })?;
            // That was only the request.
            let mut front = File::open(FRONT)?;
            let deadline = Instant::now() + SWITCH_TIME;
            while front_console(&mut front)? != number {
                if Instant::now() > deadline {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        };
        switch().map_err(|error| error.to_string())
    }
}

fn check(result: libc::c_int) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Sends input until the console is gone.
pub fn read_input(own: u8, mut in_front: bool, events: &Sender<Event>) -> io::Result<()> {
    // Not io::stdin(), whose own buffer could hold keys that poll() can't see.
    let mut keys = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let mut front = File::open(FRONT)?;
    // Another handle, because reading the first one also arms poll() for the
    // next change, and no change may be missed.
    let mut front_now = File::open(FRONT)?;
    let mut decoder = Decoder::default();
    let mut changed = false;
    loop {
        // Before the keys: what comes while another console is in front is not
        // meant for the shell. After a change the person is back even if this
        // thread was too slow to see them leave.
        let now = front_console(&mut front)? == own;
        if now && (changed || !in_front) {
            decoder = Decoder::default();
            let _ = events.send(Event::Returned);
        } else if in_front && !now {
            let _ = events.send(Event::Left);
        }
        in_front = now;

        let mut wait = [
            poll_for(keys.as_raw_fd(), libc::POLLIN),
            // A change in this kind of file counts as an exception.
            poll_for(front.as_raw_fd(), libc::POLLPRI),
        ];
        // SAFETY: `wait` is a valid array of its stated length.
        if unsafe { libc::poll(wait.as_mut_ptr(), wait.len() as libc::nfds_t, -1) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        changed = wait[1].revents != 0;
        if wait[0].revents != 0 {
            let mut bytes = [0; 64];
            let count = keys.read(&mut bytes)?;
            if count == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if !in_front || changed || front_console(&mut front_now)? != own {
                continue;
            }
            for byte in &bytes[..count] {
                if let Some((code, down)) = decoder.take(*byte) {
                    let _ = events.send(Event::Key { code, down });
                }
            }
        }
    }
}

fn poll_for(fd: RawFd, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}

/// The number of the console in front.
fn front_console(front: &mut File) -> io::Result<u8> {
    front.rewind()?;
    let mut name = String::new();
    front.read_to_string(&mut name)?;
    name.trim()
        .strip_prefix("tty")
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| io::Error::other(format!("unknown console {name:?}")))
}

/// Undoes the kernel's medium raw encoding: one byte for codes up to 127,
/// three for the rest. The top bit of the first byte means the key went up.
#[derive(Default)]
struct Decoder {
    /// A long code that is not complete: whether it goes down, and its top half.
    long: Option<(bool, Option<u16>)>,
}

impl Decoder {
    fn take(&mut self, byte: u8) -> Option<(u16, bool)> {
        let value = u16::from(byte & 0x7f);
        match self.long {
            None if value == 0 => {
                self.long = Some((byte & 0x80 == 0, None));
                None
            }
            None => Some((value, byte & 0x80 == 0)),
            Some((down, None)) => {
                self.long = Some((down, Some(value)));
                None
            }
            Some((down, Some(top))) => {
                self.long = None;
                Some((top << 7 | value, down))
            }
        }
    }
}

/// Draws pictures on a thread of its own, so that a slow screen never delays
/// speech or keys. Only the newest picture matters.
pub struct Screen {
    pictures: Sender<Picture>,
}

impl Screen {
    pub fn start() -> Self {
        let (pictures, inbox) = channel();
        thread::spawn(move || draw(&inbox));
        Self { pictures }
    }

    pub fn show(&self, picture: Picture) {
        let _ = self.pictures.send(picture);
    }
}

/// With more rows than this, the letters are too small. It gives letters of 32
/// by 64 dots on a screen with 768 or 1080 lines, and of 64 by 128 with 2160.
const MOST_ROWS: usize = 20;

/// Enlarging the letters can fail while the display driver loads.
const FONT_TRIES: u32 = 20;

fn draw(inbox: &Receiver<Picture>) {
    let mut picture: Option<Picture> = None;
    let mut size = (0, 0);
    // Letters outlive the program that set them, so at the start they can be
    // anything.
    let mut letters_are_ours = false;
    let mut failures = 0;
    loop {
        // Waking up twice a second finds a screen that has changed its size:
        // the display driver may load after the shell has started.
        let new = match inbox.recv_timeout(Duration::from_millis(500)) {
            Ok(first) => {
                picture = Some(inbox.try_iter().last().unwrap_or(first));
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let now = screen_size();
        let resized = now != size;
        size = now;
        if resized && (!letters_are_ours || now.1 > MOST_ROWS) {
            match enlarge_letters() {
                Ok(()) => {
                    letters_are_ours = true;
                    size = screen_size();
                }
                Err(error) => {
                    failures += 1;
                    if failures == 1 {
                        eprintln!("cannot enlarge the letters: {error}");
                    }
                    if failures < FONT_TRIES {
                        // No screen has this size, so the next round tries again.
                        size = (0, 0);
                    }
                }
            }
        }
        if let Some(picture) = &picture
            && (new || resized)
        {
            let size = screen_size();
            let rows = picture.rows(size.0, size.1);
            let _ = io::stdout().write_all(paint(&rows).as_bytes());
            let _ = io::stdout().flush();
        }
    }
}

/// Columns and rows.
fn screen_size() -> (usize, usize) {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `size` is the struct that TIOCGWINSZ fills in.
    unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) };
    if size.ws_col == 0 || size.ws_row == 0 {
        return (80, 24);
    }
    (size.ws_col.into(), size.ws_row.into())
}

/// The kernel's `struct console_font_op`.
#[repr(C)]
struct Letters {
    operation: c_uint,
    flags: c_uint,
    width: c_uint,
    height: c_uint,
    count: c_uint,
    data: *mut u8,
}

/// The largest letters that the kernel knows have 64 by 128 dots, and there
/// are at most 512 of them.
const MOST_WIDTH: usize = 64;
const MOST_HEIGHT: usize = 128;
const MOST_LETTERS: usize = 512;

/// Asks the kernel for its own largest letters, 16 by 32 dots, and enlarges
/// them until few enough rows fit on the screen. Without those it takes the
/// letters in use.
fn enlarge_letters() -> io::Result<()> {
    const LARGEST: &CStr = c"TER16x32";
    let letters = |operation, width: usize, height: usize, count, data| {
        let mut letters = Letters {
            operation,
            flags: 0,
            width: width as c_uint,
            height: height as c_uint,
            count,
            data,
        };
        // SAFETY: `data` is the name of a font, or has room for `count`
        // letters of this size, which is what the operation goes by.
        check(unsafe { libc::ioctl(libc::STDOUT_FILENO, KDFONTOP, &mut letters) })?;
        io::Result::Ok(letters)
    };
    let name = LARGEST.as_ptr() as *mut u8;
    let _ = letters(KD_FONT_OP_SET_DEFAULT, 0, 0, 0, name);
    let times = screen_size().1.div_ceil(MOST_ROWS);

    let mut dots = vec![0; MOST_LETTERS * MOST_WIDTH / 8 * MOST_HEIGHT];
    let now = letters(
        KD_FONT_OP_GET_TALL,
        MOST_WIDTH,
        MOST_HEIGHT,
        MOST_LETTERS as c_uint,
        dots.as_mut_ptr(),
    )?;
    let (width, height) = (now.width as usize, now.height as usize);
    let times = times.min(MOST_WIDTH / width).min(MOST_HEIGHT / height);
    let mut large = enlarge(&dots, width, height, now.count as usize, times);
    letters(
        KD_FONT_OP_SET_TALL,
        width * times,
        height * times,
        now.count,
        large.as_mut_ptr(),
    )?;
    Ok(())
}

/// Takes letters as the kernel gives them and returns them as it wants them.
///
/// A row of dots is a number of whole bytes, and the top bit is on the left.
/// The kernel gives every letter as much room as was asked for, `MOST_HEIGHT`
/// rows, however few of them it uses. It wants them back without gaps.
fn enlarge(dots: &[u8], width: usize, height: usize, count: usize, times: usize) -> Vec<u8> {
    let (from, to) = (width.div_ceil(8), (width * times).div_ceil(8));
    let mut large = vec![0; to * height * times * count];
    let old_letters = dots.chunks(from * MOST_HEIGHT);
    for (old, new) in old_letters.zip(large.chunks_mut(to * height * times)) {
        for (y, row) in new.chunks_mut(to).enumerate() {
            let old_row = &old[y / times * from..];
            for x in 0..width * times {
                let old_x = x / times;
                if old_row[old_x / 8] & (0x80 >> (old_x % 8)) != 0 {
                    row[x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
    }
    large
}

/// Turns rows into console text.
fn paint(rows: &[Row]) -> String {
    // No cursor, no blanking after a while, and pure black, white and yellow:
    // the console's own colors are dim.
    let mut out = String::from(
        "\x1b[?25l\x1b[9;0]\x1b]P0000000\x1b]P7ffffff\x1b]P3ffff00\x1b]Pfffffff\x1b]Pbffff00\x1b[H",
    );
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            out += "\r\n";
        }
        out += match row.style {
            Style::Plain => "\x1b[0;37;40m",
            Style::Current => "\x1b[0;30;43m",
            Style::Caption => "\x1b[0;33;40m",
        };
        // Fills the row with its color first. Afterwards would be too late: when
        // the text fills the row, the cursor stays on its last letter.
        out += "\x1b[K";
        out += &row.text;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_a_row_before_writing_it() {
        let text = "a full row".to_string();
        let row = Row {
            text,
            style: Style::Caption,
        };
        assert!(paint(&[row]).ends_with("\x1b[0;33;40m\x1b[Ka full row"));
    }

    /// Three letters, ten dots wide and two high, in the rooms of 128 rows in
    /// which the kernel gives them.
    #[test]
    fn enlarges_every_letter() {
        let old = [
            [0b1000_0001, 0b0100_0000, 0b0000_0010, 0b1000_0000],
            [0b0000_0000, 0b0000_0000, 0b1111_1111, 0b1100_0000],
            [0b0100_0000, 0b0100_0000, 0b0000_0001, 0b0000_0000],
        ];
        // Each row twice, and each dot twice as wide.
        let new = [
            [
                [0b1100_0000, 0b0000_0011, 0b0011_0000],
                [0, 0b0000_1100, 0b1100_0000],
            ],
            [[0, 0, 0], [0b1111_1111, 0b1111_1111, 0b1111_0000]],
            [[0b0011_0000, 0, 0b0011_0000], [0, 0b0000_0011, 0]],
        ];
        let mut dots = vec![0; MOST_LETTERS * MOST_WIDTH / 8 * MOST_HEIGHT];
        for (room, letter) in dots.chunks_mut(2 * 128).zip(old) {
            room[..4].copy_from_slice(&letter);
        }
        let large = enlarge(&dots, 10, 2, 3, 2);
        assert_eq!(large.len(), 3 * 4 * 3);
        for (index, (letter, [top, bottom])) in large.chunks(4 * 3).zip(new).enumerate() {
            assert_eq!(
                letter,
                [top, top, bottom, bottom].concat(),
                "letter {index}"
            );
        }
    }

    #[test]
    fn decodes_short_and_long_key_codes() {
        let mut decoder = Decoder::default();
        // Down arrow goes down and up, then code 200 does the same.
        let bytes = [108, 108 | 0x80, 0, 0x81, 0xC8, 0x80, 0x81, 0xC8];
        let keys: Vec<_> = bytes.iter().filter_map(|b| decoder.take(*b)).collect();
        assert_eq!(keys, [(108, true), (108, false), (200, true), (200, false)]);
    }
}
