//! The screen's hardware: the memory that the picture goes to, and the power.
//!
//! The picture is written into the memory that the kernel already keeps for
//! its text consoles, `/dev/fb0`. So the shell needs no memory for it, it works
//! before the real display driver has loaded, and the kernel itself finds the
//! right size for the screens there are. Two screens of different sizes get the
//! size of the smaller one, in the top left corner of the larger.
//!
//! Only the display driver, `/dev/dri`, can turn off one screen and not another.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::Path;

use headland_shell::drawing::{Color, Layout};
use headland_shell::picture::Picture;

/// The memory of the picture, and how dots are written there.
pub struct Memory {
    file: File,
    pub about: About,
}

/// Changes when the real display driver takes over or the size does.
#[derive(Clone, PartialEq, Eq)]
pub struct About {
    driver: [u8; 16],
    pub width: usize,
    pub height: usize,
    /// Where the first dot is, and how far apart lines are, in bytes.
    start: usize,
    line: usize,
    /// How many bytes a dot has.
    dot: usize,
    /// The colors as they are in memory, in the order of `Color::ALL`.
    colors: [[u8; 4]; Color::ALL.len()],
}

// From linux/fb.h.
const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
const FBIOGET_FSCREENINFO: libc::c_ulong = 0x4602;

/// `struct fb_var_screeninfo`, as far as it is needed.
#[repr(C)]
#[derive(Default)]
struct Variable {
    width: u32,
    height: u32,
    virtual_size: [u32; 2],
    left: u32,
    top: u32,
    bits: u32,
    grayscale: u32,
    /// Red, green and blue: the lowest bit, how many bits, and the order.
    channels: [[u32; 3]; 3],
    rest: [u32; 23],
}

/// `struct fb_fix_screeninfo`.
#[repr(C)]
#[derive(Default)]
struct Fixed {
    driver: [u8; 16],
    start: libc::c_ulong,
    size: u32,
    kinds: [u32; 3],
    steps: [u16; 3],
    line: u32,
    registers: libc::c_ulong,
    rest: [u32; 4],
}

impl Memory {
    pub fn open() -> io::Result<Self> {
        let file = File::options().write(true).open("/dev/fb0")?;
        let (mut variable, mut fixed) = (Variable::default(), Fixed::default());
        // SAFETY: both have the size of the kernel's own structs.
        unsafe {
            call(&file, FBIOGET_VSCREENINFO, &mut variable)?;
            call(&file, FBIOGET_FSCREENINFO, &mut fixed)?;
        }
        let dot = variable.bits as usize / 8;
        if !(2..=4).contains(&dot) {
            return Err(io::Error::other(format!("{} bits a dot", variable.bits)));
        }
        let line = fixed.line as usize;
        let about = About {
            driver: fixed.driver,
            width: variable.width as usize,
            height: variable.height as usize,
            start: variable.top as usize * line + variable.left as usize * dot,
            line,
            dot,
            colors: Color::ALL.map(|color| {
                let mut value = 0;
                for (light, [lowest, bits, _]) in color.light().into_iter().zip(variable.channels) {
                    value |= u32::from(light) >> 8_u32.saturating_sub(bits) << lowest;
                }
                value.to_le_bytes()
            }),
        };
        Ok(Self { file, about })
    }

    /// Ends early, without an error, once `may_go_on` says no.
    pub fn draw(
        &self,
        picture: &Picture,
        caption: &[String],
        may_go_on: impl Fn() -> bool,
    ) -> io::Result<()> {
        let about = &self.about;
        let mut bytes = Vec::with_capacity(about.width * about.dot);
        let drawing = Layout::new(about.width, about.height).draw(picture, caption);
        let done = drawing.lines(|y, line| {
            bytes.clear();
            for color in line {
                bytes.extend_from_slice(&about.colors[*color as usize][..about.dot]);
            }
            self.write(y, &bytes, &may_go_on)
        });
        done.or_else(Stop::into_result)
    }

    pub fn blacken(&self, may_go_on: impl Fn() -> bool) -> io::Result<()> {
        let black = vec![0; self.about.width * self.about.dot];
        (0..self.about.height)
            .try_for_each(|y| self.write(y, &black, &may_go_on))
            .or_else(Stop::into_result)
    }

    fn write(&self, y: usize, bytes: &[u8], may_go_on: &impl Fn() -> bool) -> Result<(), Stop> {
        if !may_go_on() {
            return Err(Stop::Wanted);
        }
        let place = self.about.start + y * self.about.line;
        self.file
            .write_all_at(bytes, place as u64)
            .map_err(Stop::Problem)
    }
}

enum Stop {
    Wanted,
    Problem(io::Error),
}

impl Stop {
    fn into_result(self) -> io::Result<()> {
        match self {
            Self::Wanted => Ok(()),
            Self::Problem(problem) => Err(problem),
        }
    }
}

// From drm/drm.h and drm/drm_mode.h.
const DRM_SET_MASTER: libc::c_ulong = 0x641e;
const DRM_GET_RESOURCES: u8 = 0xA0;
const DRM_SET_CRTC: u8 = 0xA2;
const DRM_GET_ENCODER: u8 = 0xA6;
const DRM_GET_CONNECTOR: u8 = 0xA7;

/// `struct drm_mode_card_res`. First how many there are, then which.
#[repr(C)]
#[derive(Default)]
struct Resources {
    framebuffers: u64,
    pipes: u64,
    connectors: u64,
    encoders: u64,
    framebuffer_count: u32,
    pipe_count: u32,
    connector_count: u32,
    encoder_count: u32,
    limits: [u32; 4],
}

/// `struct drm_mode_get_connector`.
#[repr(C)]
#[derive(Default)]
struct Connector {
    lists: [u64; 4],
    mode_count: u32,
    property_count: u32,
    encoder_count: u32,
    encoder: u32,
    id: u32,
    kind: u32,
    rest: [u32; 6],
}

/// `struct drm_mode_get_encoder`. `pipe` is what the kernel calls a CRTC: it
/// feeds one or more connectors with a picture.
#[repr(C)]
#[derive(Default)]
struct Encoder {
    id: u32,
    kind: u32,
    pipe: u32,
    rest: [u32; 2],
}

/// `struct drm_mode_crtc`. Without a mode the pipe is turned off, and with it
/// the power of what it feeds.
#[repr(C)]
#[derive(Default)]
struct Pipe {
    connectors: u64,
    connector_count: u32,
    id: u32,
    framebuffer: u32,
    rest: [u32; 3],
    has_mode: u32,
    mode: [u32; 17],
}

/// Screens that are off for as long as this exists. The kernel leaves them
/// alone too, even if one is plugged in. When this is dropped, or the shell
/// ends in any way, the kernel lights all screens again.
pub struct Off {
    /// Nobody else can turn the screens on while these are open.
    cards: Vec<File>,
}

impl Off {
    /// Turns the built-in panel off, and with `others` every other screen.
    /// Returns once they are without power, which takes most of a second.
    pub fn new(others: bool) -> io::Result<Self> {
        let mut cards = Vec::new();
        for entry in fs::read_dir("/dev/dri")? {
            let entry = entry?;
            if !entry.file_name().as_encoded_bytes().starts_with(b"card") {
                continue;
            }
            let card = OpenOptions::new()
                .read(true)
                .write(true)
                .open(entry.path())?;
            turn_off(&card, others)?;
            cards.push(card);
        }
        if cards.is_empty() {
            return Err(io::Error::other("there is no display driver"));
        }
        Ok(Self { cards })
    }

    /// Turns the screens off that `new` left on.
    pub fn others(&self) -> io::Result<()> {
        self.cards.iter().try_for_each(|card| turn_off(card, true))
    }
}

fn turn_off(card: &File, others: bool) -> io::Result<()> {
    // SAFETY: the structs have the size of the kernel's own, and the list has
    // room for as many connectors as the kernel is told.
    unsafe {
        check(libc::ioctl(card.as_raw_fd(), DRM_SET_MASTER, 0))?;
        let mut count = Resources::default();
        call(card, drm::<Resources>(DRM_GET_RESOURCES), &mut count)?;
        let mut ids = vec![0_u32; count.connector_count as usize];
        let mut resources = Resources {
            connectors: ids.as_mut_ptr() as u64,
            connector_count: ids.len() as u32,
            ..Resources::default()
        };
        call(card, drm::<Resources>(DRM_GET_RESOURCES), &mut resources)?;
        ids.truncate(resources.connector_count as usize);
        for id in ids {
            // With no room for any mode the kernel would ask the screen for
            // its modes again, which is slow.
            let mut mode = [0_u32; 17];
            let mut connector = Connector {
                lists: [0, mode.as_mut_ptr() as u64, 0, 0],
                mode_count: 1,
                id,
                ..Connector::default()
            };
            call(card, drm::<Connector>(DRM_GET_CONNECTOR), &mut connector)?;
            if connector.encoder == 0 || !(others || is_panel(connector.kind)) {
                continue;
            }
            let mut encoder = Encoder {
                id: connector.encoder,
                ..Encoder::default()
            };
            call(card, drm::<Encoder>(DRM_GET_ENCODER), &mut encoder)?;
            if encoder.pipe != 0 {
                let mut pipe = Pipe {
                    id: encoder.pipe,
                    ..Pipe::default()
                };
                call(card, drm::<Pipe>(DRM_SET_CRTC), &mut pipe)?;
            }
        }
    }
    Ok(())
}

/// The kinds of connector that lead to a built-in panel: LVDS, eDP and DSI.
fn is_panel(kind: u32) -> bool {
    matches!(kind, 7 | 14 | 16)
}

/// The number of a call that reads and writes a `T`.
const fn drm<T>(number: u8) -> libc::c_ulong {
    3 << 30 | (size_of::<T>() as libc::c_ulong) << 16 | 0x64 << 8 | number as libc::c_ulong
}

/// # Safety
/// `data` has to be what the kernel expects for this number, and pointers in
/// it have to lead to as much room as it says.
unsafe fn call<T>(file: &File, number: libc::c_ulong, data: &mut T) -> io::Result<()> {
    // SAFETY: see above.
    check(unsafe { libc::ioctl(file.as_raw_fd(), number, data) })
}

pub fn check(result: libc::c_int) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The screens that are plugged in, and whether each has power. Empty if that
/// cannot be found out.
pub fn plugged_in() -> Vec<(String, bool)> {
    let read = |path: &Path, name| fs::read_to_string(path.join(name)).unwrap_or_default();
    let mut screens: Vec<_> = folders("/sys/class/drm")
        .filter(|path| read(path, "status").trim() == "connected")
        .map(|path| {
            let on = read(&path, "enabled").trim() == "enabled";
            (path.to_string_lossy().into_owned(), on)
        })
        .collect();
    screens.sort();
    screens
}

/// Whether the shell now plays its sound on something that is not a screen. If
/// not, a screen may be needed for it: turned off, it would be silent too.
pub fn sound_is_elsewhere() -> bool {
    folders("/proc/asound")
        .filter(|card| card.to_string_lossy().starts_with("/proc/asound/card"))
        .flat_map(folders)
        .any(|device| {
            let read = |name| fs::read_to_string(device.join(name)).unwrap_or_default();
            let owner = read("sub0/status").lines().find_map(|line| {
                line.strip_prefix("owner_pid")?
                    .split(':')
                    .nth(1)?
                    .trim()
                    .parse()
                    .ok()
            });
            // It names the thread that opened the device.
            owner.is_some_and(|owner: u32| Path::new(&format!("/proc/self/task/{owner}")).exists())
                && !read("info")
                    .lines()
                    .any(|line| line.starts_with("id: HDMI"))
        })
}

fn folders(path: impl AsRef<Path>) -> impl Iterator<Item = std::path::PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_structs_have_the_sizes_of_the_kernel() {
        assert_eq!((size_of::<Variable>(), size_of::<Fixed>()), (160, 80));
        assert_eq!(size_of::<Resources>(), 64);
        assert_eq!((size_of::<Connector>(), size_of::<Encoder>()), (80, 20));
        assert_eq!(size_of::<Pipe>(), 104);
        // As in the C headers: DRM_IOCTL_MODE_SETCRTC.
        assert_eq!(drm::<Pipe>(DRM_SET_CRTC), 0xC068_64A2);
    }
}
