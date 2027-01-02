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

use crate::console;

/// What the screen thread needs of the computer.
pub trait Display {
    /// Screens that are off for as long as this exists.
    type Off;

    /// Whether the shell's console is in front now, whatever the shell knows.
    fn is_in_front(&self) -> bool;

    fn shape(&self) -> io::Result<Shape>;

    /// Ends early and answers false once `may_go_on` says no.
    fn draw(
        &self,
        picture: &Picture,
        caption: &[String],
        may_go_on: &dyn Fn() -> bool,
    ) -> io::Result<bool>;

    /// Makes all of the memory black, also what no screen shows now. Ends early
    /// like `draw`. Otherwise answers which memory it was.
    fn blacken(&self, may_go_on: &dyn Fn() -> bool) -> io::Result<Option<Shape>>;

    /// Turns the built-in panel off, and with `others` every other screen.
    fn turn_off(&self, others: bool) -> io::Result<Self::Off>;

    /// Turns the screens off that `turn_off` left on.
    fn turn_off_others(&self, off: &Self::Off) -> io::Result<()>;

    /// Asks the kernel once more to light the screens.
    fn light(&self);

    /// The screens that are plugged in. Fails if one of them cannot be read.
    fn plugged_in(&self) -> io::Result<Vec<Plugged>>;

    /// Whether the shell now plays its sound on something that is not a screen.
    fn sound_is_elsewhere(&self) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plugged {
    pub name: String,
    pub is_on: bool,
    pub is_panel: bool,
}

/// What the kernel says about the memory of the picture. Changes when the real
/// display driver takes over or the size does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    variable: Variable,
    fixed: Fixed,
}

/// How dots are written to the memory.
pub struct About {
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
const PACKED_PIXELS: u32 = 0;
const TRUE_COLOR: u32 = 2;

/// `struct fb_var_screeninfo`, as far as it is needed.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Variable {
    width: u32,
    height: u32,
    virtual_size: [u32; 2],
    left: u32,
    top: u32,
    bits: u32,
    grayscale: u32,
    /// Red, green and blue: the lowest bit, how many bits, and whether they are
    /// in the other order.
    channels: [[u32; 3]; 3],
    rest: [u32; 23],
}

/// `struct fb_fix_screeninfo`.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fixed {
    driver: [u8; 16],
    start: libc::c_ulong,
    size: u32,
    kind: u32,
    kind_detail: u32,
    visual: u32,
    steps: [u16; 3],
    line: u32,
    registers: libc::c_ulong,
    rest: [u32; 4],
}

impl Shape {
    /// Only for what is known to come out right. No picture is better than a
    /// wrong one.
    pub fn about(&self) -> io::Result<About> {
        let (variable, fixed) = (&self.variable, &self.fixed);
        let size = |number: u32| number as usize;
        let dot = size(variable.bits) / 8;
        let line = size(fixed.line);
        let right = size(variable.left) + size(variable.width);
        let bottom = size(variable.top) + size(variable.height);
        let mut used = 0_u64;
        let are_channels_known = variable.channels.iter().all(|[lowest, bits, other_order]| {
            if !(1..=8).contains(bits) || *lowest >= variable.bits || *other_order != 0 {
                return false;
            }
            let mask = ((1_u64 << bits) - 1) << lowest;
            let is_free = used & mask == 0;
            used |= mask;
            is_free
        });
        let is_known = matches!(variable.bits, 16 | 24 | 32)
            && are_channels_known
            && used >> variable.bits == 0
            && variable.grayscale == 0
            && (fixed.kind, fixed.visual) == (PACKED_PIXELS, TRUE_COLOR);
        let fits = variable.width > 0
            && variable.height > 0
            && right <= size(variable.virtual_size[0])
            && bottom <= size(variable.virtual_size[1])
            && right * dot <= line
            && bottom * line <= size(fixed.size);
        if !(is_known && fits) {
            return Err(io::Error::other(
                "the memory has a layout that is not known",
            ));
        }
        Ok(About {
            width: size(variable.width),
            height: size(variable.height),
            start: size(variable.top) * line + size(variable.left) * dot,
            line,
            dot,
            colors: Color::ALL.map(|color| {
                let mut value = 0;
                for (light, [lowest, bits, _]) in color.light().into_iter().zip(variable.channels) {
                    value |= u32::from(light) >> (8 - bits) << lowest;
                }
                value.to_le_bytes()
            }),
        })
    }

    /// A usual one, for tests.
    #[cfg(test)]
    pub fn of(width: u32, height: u32) -> Self {
        Self {
            variable: Variable {
                width,
                height,
                virtual_size: [width, height],
                bits: 32,
                channels: [[16, 8, 0], [8, 8, 0], [0, 8, 0]],
                ..Variable::default()
            },
            fixed: Fixed {
                size: width * height * 4,
                visual: TRUE_COLOR,
                line: width * 4,
                ..Fixed::default()
            },
        }
    }
}

/// The memory of the picture.
struct Memory {
    file: File,
    shape: Shape,
}

impl Memory {
    fn open() -> io::Result<Self> {
        let file = File::options().write(true).open("/dev/fb0")?;
        let mut shape = Shape::default();
        // SAFETY: both have the size of the kernel's own structs.
        unsafe {
            call(&file, FBIOGET_VSCREENINFO, &mut shape.variable)?;
            call(&file, FBIOGET_FSCREENINFO, &mut shape.fixed)?;
        }
        Ok(Self { file, shape })
    }

    fn draw(
        &self,
        picture: &Picture,
        caption: &[String],
        may_go_on: &dyn Fn() -> bool,
    ) -> io::Result<bool> {
        let about = self.shape.about()?;
        let mut bytes = Vec::with_capacity(about.width * about.dot);
        let drawing = Layout::new(about.width, about.height).draw(picture, caption);
        let done = drawing.lines(|y, line| {
            if !may_go_on() {
                return Err(None);
            }
            bytes.clear();
            for color in line {
                bytes.extend_from_slice(&about.colors[*color as usize][..about.dot]);
            }
            let place = about.start + y * about.line;
            self.file.write_all_at(&bytes, place as u64).map_err(Some)
        });
        match done {
            Ok(()) => Ok(true),
            Err(None) => Ok(false),
            Err(Some(problem)) => Err(problem),
        }
    }

    /// Needs no known layout: in all of them zero is black, and nothing is left
    /// to be read.
    fn blacken(&self, may_go_on: &dyn Fn() -> bool) -> io::Result<bool> {
        let black = [0; 8192];
        let size = u64::from(self.shape.fixed.size);
        if size == 0 {
            return Err(io::Error::other("the memory has no size"));
        }
        let mut place = 0;
        while place < size {
            if !may_go_on() {
                return Ok(false);
            }
            let count = black.len().min((size - place) as usize);
            self.file.write_all_at(&black[..count], place)?;
            place += count as u64;
        }
        Ok(true)
    }
}

/// The display of this computer.
pub struct Computer {
    /// The console of the shell.
    pub console: u8,
}

impl Display for Computer {
    type Off = Off;

    fn is_in_front(&self) -> bool {
        console::is_in_front(self.console)
    }

    fn shape(&self) -> io::Result<Shape> {
        Ok(Memory::open()?.shape)
    }

    fn draw(
        &self,
        picture: &Picture,
        caption: &[String],
        may_go_on: &dyn Fn() -> bool,
    ) -> io::Result<bool> {
        Memory::open()?.draw(picture, caption, may_go_on)
    }

    fn blacken(&self, may_go_on: &dyn Fn() -> bool) -> io::Result<Option<Shape>> {
        let memory = Memory::open()?;
        let is_black = memory.blacken(may_go_on)?;
        Ok(is_black.then_some(memory.shape))
    }

    fn turn_off(&self, others: bool) -> io::Result<Off> {
        Off::new(others)
    }

    fn turn_off_others(&self, off: &Off) -> io::Result<()> {
        off.cards.iter().try_for_each(|card| turn_off(card, true))
    }

    fn light(&self) {
        // The kernel lights the screens each time the last one lets go of them.
        let _ = cards().map(drop);
    }

    fn plugged_in(&self) -> io::Result<Vec<Plugged>> {
        plugged_in(Path::new("/sys/class/drm"))
    }

    fn sound_is_elsewhere(&self) -> bool {
        sound_is_elsewhere()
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
    /// Returns once the screens are without power, which takes most of a second.
    fn new(others: bool) -> io::Result<Self> {
        let cards = cards()?;
        cards.iter().try_for_each(|card| turn_off(card, others))?;
        Ok(Self { cards })
    }
}

fn cards() -> io::Result<Vec<File>> {
    let mut cards = Vec::new();
    for entry in fs::read_dir("/dev/dri")? {
        let entry = entry?;
        if entry.file_name().as_encoded_bytes().starts_with(b"card") {
            let card = OpenOptions::new().read(true).write(true).open(entry.path());
            cards.push(card?);
        }
    }
    if cards.is_empty() {
        return Err(io::Error::other("there is no display driver"));
    }
    Ok(cards)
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

/// `folder` has one for each connector, such as card0-eDP-1.
fn plugged_in(folder: &Path) -> io::Result<Vec<Plugged>> {
    let read = |path: &Path, name| {
        let text = fs::read_to_string(path.join(name))?;
        Ok::<_, io::Error>(text.trim().to_string())
    };
    let mut screens = Vec::new();
    let mut is_any = false;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("card") && name.contains('-')) {
            continue;
        }
        is_any = true;
        let path = entry.path();
        if read(&path, "status")? == "disconnected" {
            continue;
        }
        let is_on = match read(&path, "enabled")?.as_str() {
            "enabled" => true,
            "disabled" => false,
            _ => return Err(io::Error::other(format!("{name} does not say if it is on"))),
        };
        // The names of the kinds in `is_panel`.
        let mut kinds = ["-LVDS-", "-eDP-", "-DSI-"].iter();
        screens.push(Plugged {
            is_on,
            is_panel: kinds.any(|kind| name.contains(kind)),
            name,
        });
    }
    if !is_any {
        return Err(io::Error::other("there is no connector for a screen"));
    }
    screens.sort_by(|one, other| one.name.cmp(&other.name));
    Ok(screens)
}

/// If not, a screen may be needed for the sound: turned off, it would be silent
/// too.
fn sound_is_elsewhere() -> bool {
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
    use headland_speech::fake::TempFolder;

    #[test]
    fn the_structs_have_the_sizes_of_the_kernel() {
        assert_eq!((size_of::<Variable>(), size_of::<Fixed>()), (160, 80));
        assert_eq!(size_of::<Resources>(), 64);
        assert_eq!((size_of::<Connector>(), size_of::<Encoder>()), (80, 20));
        assert_eq!(size_of::<Pipe>(), 104);
        // As in the C headers: DRM_IOCTL_MODE_SETCRTC.
        assert_eq!(drm::<Pipe>(DRM_SET_CRTC), 0xC068_64A2);
    }

    #[test]
    fn a_screen_that_cannot_be_read_is_not_called_off() {
        let folder = TempFolder::new();
        assert!(plugged_in(&folder.join("missing")).is_err());
        assert!(plugged_in(&folder).is_err());
        let write = |path: &str, text| {
            let path = folder.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("card0/status", "no connector");
        write("card0-DP-1/status", "disconnected\n");
        write("card0-eDP-1/status", "connected\n");
        assert!(plugged_in(&folder).is_err());
        write("card0-eDP-1/enabled", "");
        assert!(plugged_in(&folder).is_err());
        write("card0-eDP-1/enabled", "disabled\n");
        let screens = plugged_in(&folder).unwrap();
        assert_eq!(screens.len(), 1);
        assert!(screens[0].is_panel && !screens[0].is_on);
    }

    #[test]
    fn nothing_of_a_picture_is_left_in_the_memory() {
        let folder = TempFolder::new();
        let path = folder.join("memory");
        let file = File::create_new(&path).unwrap();
        let mut memory = Memory {
            file,
            shape: Shape::of(1920, 1080),
        };
        let caption = ["Settings, 2 of 4".into()];
        let picture = Picture::new(&place(), 0, &[]);
        assert!(memory.draw(&picture, &caption, &|| true).unwrap());
        assert!(fs::read(&path).unwrap().iter().any(|byte| *byte != 0));
        // A smaller screen is plugged in, and the memory stays.
        (memory.shape.variable.width, memory.shape.variable.height) = (1280, 720);
        assert!(memory.blacken(&|| true).unwrap());
        let left = fs::read(&path).unwrap();
        assert_eq!(left.len(), 1920 * 1080 * 4);
        assert!(left.iter().all(|byte| *byte == 0));
    }

    fn place() -> headland_structure::Place {
        headland_structure::Place {
            name: "Launcher".into(),
            content: headland_structure::Content::Document(vec!["Notes".into()]),
        }
    }

    #[test]
    fn draws_only_in_a_memory_that_it_knows() {
        let usual = Shape::of(1920, 1080);
        let about = usual.about().unwrap();
        assert_eq!((about.start, about.line, about.dot), (0, 7680, 4));
        assert_eq!(about.colors[Color::Yellow as usize], [0, 255, 255, 0]);
        // The second half of a memory with lines that are longer than the screen.
        let mut second = usual.clone();
        second.variable.top = 1080;
        second.variable.virtual_size = [2048, 2160];
        second.fixed.line = 8192;
        second.fixed.size = 8192 * 2160;
        assert_eq!(second.about().unwrap().start, 8192 * 1080);
        // 16 bits, as on small boards.
        let mut small = usual.clone();
        small.variable.bits = 16;
        small.variable.channels = [[11, 5, 0], [5, 6, 0], [0, 5, 0]];
        assert_eq!(
            small.about().unwrap().colors[Color::White as usize][..2],
            [255, 255]
        );

        let changes: [fn(&mut Shape); 12] = [
            |shape| shape.variable.channels = [[20, 10, 0], [10, 10, 0], [0, 10, 0]],
            |shape| shape.variable.channels[1][0] = 12,
            |shape| shape.variable.channels[0][0] = 28,
            |shape| shape.variable.channels[2][2] = 1,
            |shape| shape.variable.bits = 8,
            |shape| shape.variable.grayscale = 1,
            |shape| shape.variable.width = 0,
            |shape| shape.variable.top = 1,
            |shape| shape.fixed.visual = 3,
            |shape| shape.fixed.kind = 1,
            |shape| shape.fixed.line = 7676,
            |shape| shape.fixed.size -= 1,
        ];
        for (number, change) in changes.iter().enumerate() {
            let mut shape = usual.clone();
            change(&mut shape);
            assert!(shape.about().is_err(), "change {number}");
        }
    }
}
