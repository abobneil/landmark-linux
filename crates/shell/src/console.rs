//! The text console that the shell runs on, which gives it the keyboard.
//!
//! The kernel joins all keyboards into one stream and gives it only to the
//! console in front, so the shell never hears keys meant for another. The
//! console itself stays empty: `screen.rs` draws over it.

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use headland_shell::captions::Caption;
use headland_shell::picture::Picture;
use headland_shell::shell::{Event, Machine};

use crate::display::{Computer, check};
use crate::screen::Screen;

// From linux/kd.h and linux/vt.h.
const KDSKBMODE: libc::c_ulong = 0x4B45;
const K_MEDIUMRAW: libc::c_ulong = 2;
const VT_ACTIVATE: libc::c_ulong = 0x5606;
const VT_GETSTATE: libc::c_ulong = 0x5603;

/// No cursor, no text, and the kernel does not turn screens off by itself after
/// a while.
const EMPTY: &[u8] = b"\x1b[?25l\x1b[9;0]\x1b[H\x1b[2J";

/// The kernel writes the name of the console in front here, such as "tty1".
const FRONT: &str = "/sys/class/tty/tty0/active";

/// How long the kernel gets to bring another console to the front.
const SWITCH_TIME: Duration = Duration::from_secs(1);

/// The console on standard input, and the screen behind it.
pub struct Console {
    number: u8,
    in_front: bool,
    screen: Screen,
}

impl Console {
    /// Takes over the keyboard and the screen. Without a console on standard
    /// input there is neither. `screen_on` is how the screen starts. The answers
    /// of the screen go to `events`.
    pub fn take_over(screen_on: bool, events: Sender<Event>) -> io::Result<Self> {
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
        io::stdout().write_all(EMPTY)?;
        io::stdout().flush()?;
        // If that cannot be found out, speaking is better than waiting.
        let in_front = File::open(FRONT)
            .and_then(|mut front| front_console(&mut front))
            .map_or(true, |front| front == number);
        Ok(Self {
            number,
            in_front,
            screen: Screen::start(Computer, screen_on, in_front, events),
        })
    }

    pub fn number(&self) -> u8 {
        self.number
    }

    /// Whether it was in front at the start.
    pub fn is_in_front(&self) -> bool {
        self.in_front
    }
}

impl Machine for Console {
    fn show(&mut self, picture: Picture, caption: Option<Caption>) {
        self.screen.show(picture, caption);
    }

    fn turn_screen(&mut self, on: bool) {
        self.screen.turn(on);
    }

    fn in_front(&mut self, yes: bool) {
        self.screen.in_front(yes);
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
        // Nothing may be drawn over the other console, not even the rest of a
        // picture that is being drawn now.
        self.screen.in_front(false);
        switch().map_err(|error| {
            self.screen.in_front(true);
            error.to_string()
        })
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

/// Returns once the kernel is done with bringing a console to the front.
pub fn wait_for_switch() {
    // struct vt_stat: the console in front, a signal and the consoles in use.
    let mut state = [0_u16; 3];
    // The kernel holds a lock through the whole switch and needs it for this.
    // SAFETY: a struct of the right size that lives long enough. Without a
    // console it fails, and then there is nothing to wait for.
    unsafe { libc::ioctl(libc::STDIN_FILENO, VT_GETSTATE, &mut state) };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_short_and_long_key_codes() {
        let mut decoder = Decoder::default();
        // Down arrow goes down and up, then code 200 does the same.
        let bytes = [108, 108 | 0x80, 0, 0x81, 0xC8, 0x80, 0x81, 0xC8];
        let keys: Vec<_> = bytes.iter().filter_map(|b| decoder.take(*b)).collect();
        assert_eq!(keys, [(108, true), (108, false), (200, true), (200, false)]);
    }
}
