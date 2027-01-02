//! The sound device, through ALSA's own library.
//!
//! The few functions needed are called directly. The library is part of the
//! program and reads no settings from the computer: `DEVICES` has all it needs.

use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr::null_mut;

use crate::{NoSound, SAMPLE_RATE, Sound};

/// The devices that can be asked for by name. "plug" converts to what the sound
/// card can play. "null" swallows everything, for tests without a sound card,
/// after the same conversion that most cards need.
const DEVICES: &CStr = c"
pcm.plughw {
    @args [ CARD DEV ]
    @args.CARD { type string default 0 }
    @args.DEV { type integer default 0 }
    type plug
    slave.pcm { type hw card $CARD device $DEV }
}
pcm.default { type plug slave.pcm { type hw card 0 device 0 } }
pcm.null {
    type plug
    slave { pcm { type null } format S32_LE rate 48000 channels 2 }
}
ctl.hw {
    @args [ CARD ]
    @args.CARD { type string default 0 }
    type hw
    card $CARD
}
";

const WRONG_NAME: &str =
    "no such name. Use \"default\", or \"plughw:0,3\" for device 3 of sound card 0";

/// How much sound waits in the device. This is the smallest part of the delay
/// between a key and its words that we choose ourselves.
const BUFFER_MICROSECONDS: c_uint = 20_000;
const PERIOD_MICROSECONDS: c_uint = 5_000;

/// An HDMI screen swallows the first moment of sound after it was silent. It
/// gets silence to swallow, so that no word is lost.
const LEAD_IN_MILLISECONDS: u32 = 150;

/// How many writes go by between two looks at the screen: about 100 ms.
const WRITES_BETWEEN_LOOKS: u32 = 20;

// From alsa/asoundlib.h, version 1.2.14. The pointers are to types that only
// the library knows.
const PLAYBACK: c_int = 0;
const FORMAT_S16_LE: c_int = 2;
const INTERLEAVED: c_int = 3;
const INTERFACE_PCM: c_int = 3;

type ErrorHandler =
    unsafe extern "C" fn(*const c_char, c_int, *const c_char, c_int, *const c_char, ...);

#[link(name = "asound", kind = "static")]
unsafe extern "C" {
    fn snd_strerror(error: c_int) -> *const c_char;
    fn snd_lib_error_set_handler(handler: ErrorHandler) -> c_int;
    /// An error handler that does nothing, from tools/libraries.sh: Rust cannot
    /// define a function that takes any number of arguments.
    fn headland_no_message(
        file: *const c_char,
        line: c_int,
        function: *const c_char,
        error: c_int,
        format: *const c_char,
        ...
    );

    fn snd_config_top(config: *mut *mut c_void) -> c_int;
    fn snd_config_delete(config: *mut c_void) -> c_int;
    fn snd_config_load(config: *mut c_void, input: *mut c_void) -> c_int;
    fn snd_input_buffer_open(input: *mut *mut c_void, text: *const c_char, size: isize) -> c_int;
    fn snd_input_close(input: *mut c_void) -> c_int;

    fn snd_pcm_open_lconf(
        pcm: *mut *mut c_void,
        name: *const c_char,
        stream: c_int,
        mode: c_int,
        config: *mut c_void,
    ) -> c_int;
    fn snd_pcm_hw_params_malloc(wanted: *mut *mut c_void) -> c_int;
    fn snd_pcm_hw_params_free(wanted: *mut c_void);
    fn snd_pcm_hw_params_any(pcm: *mut c_void, wanted: *mut c_void) -> c_int;
    fn snd_pcm_hw_params_set_access(pcm: *mut c_void, wanted: *mut c_void, access: c_int) -> c_int;
    fn snd_pcm_hw_params_set_format(pcm: *mut c_void, wanted: *mut c_void, format: c_int) -> c_int;
    fn snd_pcm_hw_params_set_channels(
        pcm: *mut c_void,
        wanted: *mut c_void,
        count: c_uint,
    ) -> c_int;
    fn snd_pcm_hw_params_set_rate(
        pcm: *mut c_void,
        wanted: *mut c_void,
        rate: c_uint,
        direction: c_int,
    ) -> c_int;
    fn snd_pcm_hw_params_set_period_time_near(
        pcm: *mut c_void,
        wanted: *mut c_void,
        microseconds: *mut c_uint,
        direction: *mut c_int,
    ) -> c_int;
    fn snd_pcm_hw_params_set_buffer_time_near(
        pcm: *mut c_void,
        wanted: *mut c_void,
        microseconds: *mut c_uint,
        direction: *mut c_int,
    ) -> c_int;
    fn snd_pcm_hw_params(pcm: *mut c_void, wanted: *mut c_void) -> c_int;
    fn snd_pcm_hw_params_get_buffer_size(wanted: *const c_void, samples: *mut c_ulong) -> c_int;
    fn snd_pcm_sw_params_malloc(wanted: *mut *mut c_void) -> c_int;
    fn snd_pcm_sw_params_free(wanted: *mut c_void);
    fn snd_pcm_sw_params_current(pcm: *mut c_void, wanted: *mut c_void) -> c_int;
    fn snd_pcm_sw_params_set_start_threshold(
        pcm: *mut c_void,
        wanted: *mut c_void,
        samples: c_ulong,
    ) -> c_int;
    fn snd_pcm_sw_params(pcm: *mut c_void, wanted: *mut c_void) -> c_int;
    fn snd_pcm_writei(pcm: *mut c_void, samples: *const c_void, count: c_ulong) -> c_long;
    fn snd_pcm_delay(pcm: *mut c_void, samples: *mut c_long) -> c_int;
    fn snd_pcm_close(pcm: *mut c_void) -> c_int;

    fn snd_pcm_info_malloc(info: *mut *mut c_void) -> c_int;
    fn snd_pcm_info_free(info: *mut c_void);
    fn snd_pcm_info(pcm: *mut c_void, info: *mut c_void) -> c_int;
    fn snd_pcm_info_get_card(info: *const c_void) -> c_int;
    fn snd_pcm_info_get_device(info: *const c_void) -> c_uint;

    fn snd_ctl_open_lconf(
        control: *mut *mut c_void,
        name: *const c_char,
        mode: c_int,
        config: *mut c_void,
    ) -> c_int;
    fn snd_ctl_close(control: *mut c_void) -> c_int;
    fn snd_ctl_elem_info(control: *mut c_void, info: *mut c_void) -> c_int;
    fn snd_ctl_elem_info_malloc(info: *mut *mut c_void) -> c_int;
    fn snd_ctl_elem_info_free(info: *mut c_void);
    fn snd_ctl_elem_info_set_interface(info: *mut c_void, interface: c_int);
    fn snd_ctl_elem_info_set_device(info: *mut c_void, device: c_uint);
    fn snd_ctl_elem_info_set_name(info: *mut c_void, name: *const c_char);
    fn snd_ctl_elem_info_get_count(info: *const c_void) -> c_uint;
}

pub struct AlsaSound {
    name: String,
    /// Whether there can be such a device.
    known: bool,
    open: Option<Open>,
    config: Config,
    last_problem: String,
}

struct Open {
    device: Device,
    screen: Option<Screen>,
    writes: u32,
}

/// What can be wrong with the device, for the log and for the speaker.
struct Problem {
    kind: NoSound,
    text: String,
}

/// Turns the library's answer into a result. Negative numbers are errors.
fn check(answer: c_int) -> Result<c_int, Problem> {
    if answer >= 0 {
        return Ok(answer);
    }
    let kind = match -answer {
        libc::ENOENT | libc::ENODEV | libc::ENXIO => NoSound::Absent,
        // Not to be repaired with snd_pcm_prepare: "plughw" holds sound in
        // its rate converter, and that would throw it away unheard.
        libc::EPIPE => NoSound::RanDry,
        _ => NoSound::Broken,
    };
    // SAFETY: the library returns a text that is never freed.
    let text = unsafe { CStr::from_ptr(snd_strerror(answer)) };
    Err(Problem {
        kind,
        text: text.to_string_lossy().into(),
    })
}

/// What the library knows from `DEVICES`.
struct Config(*mut c_void);

impl Config {
    fn load() -> Self {
        let (mut config, mut input) = (null_mut(), null_mut());
        let text = DEVICES.to_bytes();
        let (start, length) = (text.as_ptr().cast(), text.len() as isize);
        let mut load = || {
            // SAFETY: the pointers are to variables that outlive the calls, and
            // the text has the length given.
            unsafe {
                // The library would print two lines for each try while the sound
                // card is missing. Errors still come back as results.
                snd_lib_error_set_handler(headland_no_message);
                check(snd_config_top(&mut config))?;
                check(snd_input_buffer_open(&mut input, start, length))?;
                check(snd_config_load(config, input))?;
                check(snd_input_close(input))
            }
        };
        if let Err(problem) = load() {
            panic!("the list of sound devices is wrong: {}", problem.text);
        }
        Self(config)
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        // SAFETY: it was made by `load` and is not used again.
        unsafe { snd_config_delete(self.0) };
    }
}

/// Whether the name is "default", "null", or "plughw:" with the name or number
/// of a sound card and the number of a device on it. ALSA takes much more, such
/// as "pcm.null" and "plughw:0,0x20", and plays to something else than meant or
/// gives the same error as for a sound card that is not there.
fn is_known(name: &str) -> bool {
    let number = |text: &str| (0..32).any(|number| number.to_string() == text);
    // Linux has room for 15 letters in the name of a card.
    let word = |text: &str| {
        text.len() <= 15
            && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && text.contains(|c: char| !c.is_ascii_digit())
    };
    let plughw = name.strip_prefix("plughw:");
    let parts = plughw.and_then(|parts| parts.split_once(','));
    ["default", "null"].contains(&name)
        || parts.is_some_and(|(card, device)| (number(card) || word(card)) && number(device))
}

/// An open device that plays. Closed when dropped.
struct Device(*mut c_void);

impl Device {
    fn open(name: &CStr, config: &Config) -> Result<Self, Problem> {
        let mut pcm = null_mut();
        // SAFETY: the pointers are valid for the length of the call.
        check(unsafe { snd_pcm_open_lconf(&mut pcm, name.as_ptr(), PLAYBACK, 0, config.0) })?;
        Ok(Self(pcm))
    }

    /// Not with snd_pcm_set_params: when the rate has to be converted, that
    /// fails on real sound cards.
    fn prepare(&self) -> Result<(), Problem> {
        let pcm = self.0;
        let (mut hardware, mut software) = (null_mut(), null_mut());
        let (mut period, mut buffer) = (PERIOD_MICROSECONDS, BUFFER_MICROSECONDS);
        let mut size = 0;
        let mut set = || {
            // SAFETY: the device is open, and the pointers are valid for the
            // length of the calls.
            unsafe {
                check(snd_pcm_hw_params_malloc(&mut hardware))?;
                check(snd_pcm_hw_params_any(pcm, hardware))?;
                check(snd_pcm_hw_params_set_access(pcm, hardware, INTERLEAVED))?;
                check(snd_pcm_hw_params_set_format(pcm, hardware, FORMAT_S16_LE))?;
                check(snd_pcm_hw_params_set_channels(pcm, hardware, 1))?;
                check(snd_pcm_hw_params_set_rate(pcm, hardware, SAMPLE_RATE, 0))?;
                let no = null_mut();
                check(snd_pcm_hw_params_set_period_time_near(
                    pcm,
                    hardware,
                    &mut period,
                    no,
                ))?;
                check(snd_pcm_hw_params_set_buffer_time_near(
                    pcm,
                    hardware,
                    &mut buffer,
                    no,
                ))?;
                check(snd_pcm_hw_params(pcm, hardware))?;
                check(snd_pcm_hw_params_get_buffer_size(hardware, &mut size))?;

                // Start to play once the buffer is half full.
                check(snd_pcm_sw_params_malloc(&mut software))?;
                check(snd_pcm_sw_params_current(pcm, software))?;
                check(snd_pcm_sw_params_set_start_threshold(
                    pcm,
                    software,
                    size / 2,
                ))?;
                check(snd_pcm_sw_params(pcm, software))
            }
        };
        let done = set();
        // SAFETY: both are null or were made above, and are not used again.
        unsafe {
            snd_pcm_hw_params_free(hardware);
            snd_pcm_sw_params_free(software);
        }
        done.map(|_| ())
    }

    fn write(&self, mut samples: &[i16]) -> Result<(), Problem> {
        while !samples.is_empty() {
            let count = samples.len() as c_ulong;
            // SAFETY: the device is open, and `samples` holds that many.
            let taken = unsafe { snd_pcm_writei(self.0, samples.as_ptr().cast(), count) };
            samples = &samples[check(taken as c_int)? as usize..];
        }
        Ok(())
    }

    fn waiting(&self) -> Result<usize, Problem> {
        let mut samples = 0;
        // SAFETY: the device is open, and `samples` outlives the call.
        check(unsafe { snd_pcm_delay(self.0, &mut samples) })?;
        Ok(samples.max(0) as usize)
    }

    /// The numbers of the card and of the device on it.
    fn number(&self) -> Result<(c_int, c_uint), Problem> {
        let mut info = null_mut();
        // SAFETY: `info` is only used between its making and its freeing.
        unsafe {
            check(snd_pcm_info_malloc(&mut info))?;
            let number = check(snd_pcm_info(self.0, info))
                .map(|_| (snd_pcm_info_get_card(info), snd_pcm_info_get_device(info)));
            snd_pcm_info_free(info);
            number
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the device is open and is not used again.
        unsafe { snd_pcm_close(self.0) };
    }
}

/// The screen behind an HDMI device. HDMI takes sound whether or not anyone
/// can hear it: at startup the screen may be switched on seconds after the
/// sound card is there, and it can go off at any time. The control "ELD" holds
/// what the screen says about its speakers, and is empty while it is off.
struct Screen {
    control: *mut c_void,
    eld: *mut c_void,
}

impl Screen {
    /// Devices that are not HDMI have no such control.
    fn of(device: &Device, config: &Config) -> Result<Option<Self>, Problem> {
        let (card, number) = device.number()?;
        if card < 0 {
            return Ok(None);
        }
        Self::at(card, number, config)
    }

    fn at(card: c_int, number: c_uint, config: &Config) -> Result<Option<Self>, Problem> {
        let name = CString::new(format!("hw:{card}")).expect("there is no zero in it");
        let mut screen = Self {
            control: null_mut(),
            eld: null_mut(),
        };
        // SAFETY: the pointers are valid for the length of the calls. What was
        // opened and made is given back when `screen` is dropped.
        unsafe {
            check(snd_ctl_open_lconf(
                &mut screen.control,
                name.as_ptr(),
                0,
                config.0,
            ))?;
            check(snd_ctl_elem_info_malloc(&mut screen.eld))?;
            snd_ctl_elem_info_set_interface(screen.eld, INTERFACE_PCM);
            snd_ctl_elem_info_set_device(screen.eld, number);
            snd_ctl_elem_info_set_name(screen.eld, c"ELD".as_ptr());
            match snd_ctl_elem_info(screen.control, screen.eld) {
                answer if answer == -libc::ENOENT => Ok(None),
                answer => check(answer).map(|_| Some(screen)),
            }
        }
    }

    fn must_be_on(&self) -> Result<(), Problem> {
        // SAFETY: both were made by `of` and are still there.
        let size = unsafe {
            check(snd_ctl_elem_info(self.control, self.eld))?;
            snd_ctl_elem_info_get_count(self.eld)
        };
        if size > 0 {
            return Ok(());
        }
        Err(Problem {
            kind: NoSound::Absent,
            text: "the screen that plays its sound is off".into(),
        })
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: what is not null was made by `of` and is not used again.
        unsafe {
            if !self.eld.is_null() {
                snd_ctl_elem_info_free(self.eld);
            }
            if !self.control.is_null() {
                snd_ctl_close(self.control);
            }
        }
    }
}

/// A sound device that the person can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundDevice {
    /// With the name of the sound card, which stays when cards are numbered in
    /// another order at the next start: "plughw:PCH,3".
    pub name: String,
    /// The same device with the number of its card: "plughw:0,3".
    pub(crate) numbered: String,
    /// What the person hears: "Speakers or headphones".
    pub words: String,
}

impl SoundDevice {
    /// `card` is the line about the card in /proc/asound/cards and `device` the
    /// one about the device in /proc/asound/pcm.
    fn read(card: &str, device: &str) -> Option<Self> {
        let (place, about) = device.split_once(':')?;
        let (card_number, number) = place.split_once('-')?;
        let (card_number, number): (u32, u32) = (card_number.parse().ok()?, number.parse().ok()?);
        let (id, card_name) = card.split_once('[')?.1.split_once(']')?;
        if !about.contains(" playback ") {
            return None;
        }
        let words = if about.contains("HDMI") {
            "Screen"
        } else if about.contains("Analog") {
            "Speakers or headphones"
        } else {
            // "USB-Audio - Jabra Link 380"
            card_name.split_once(" - ").map_or(id, |(_, name)| name)
        };
        let name = format!("plughw:{},{number}", id.trim());
        is_known(&name).then(|| Self {
            name,
            numbered: format!("plughw:{card_number},{number}"),
            words: words.trim().into(),
        })
    }

    /// Whether the name that someone wrote means this device.
    pub fn is(&self, name: &str) -> bool {
        name == self.name
            || name == self.numbered
            || name == "default" && self.numbered == "plughw:0,0"
    }

    /// The devices that are there now. An HDMI port counts only while there is
    /// a screen that plays its sound.
    pub fn all() -> Vec<Self> {
        let read = |file| std::fs::read_to_string(file).unwrap_or_default();
        let cards = read("/proc/asound/cards");
        let card = |number: &str| {
            let number = number.trim_start_matches('0');
            let number = if number.is_empty() { "0" } else { number };
            cards.lines().find(|line| {
                line.trim_start()
                    .strip_prefix(number)
                    .is_some_and(|rest| rest.starts_with(' '))
            })
        };
        let config = Config::load();
        let has_listener = |device: &Self| {
            let numbers = device
                .numbered
                .trim_start_matches("plughw:")
                .split_once(',');
            let Some((Ok(card), Ok(number))) =
                numbers.map(|(card, number)| (card.parse(), number.parse()))
            else {
                return false;
            };
            match Screen::at(card, number, &config) {
                Ok(Some(screen)) => screen.must_be_on().is_ok(),
                _ => true,
            }
        };
        let mut devices: Vec<Self> = read("/proc/asound/pcm")
            .lines()
            .filter_map(|line| Self::read(card(line.split('-').next()?)?, line))
            .filter(has_listener)
            .collect();
        name_apart(&mut devices);
        devices
    }
}

/// Two screens are "Screen" and "Screen 2".
fn name_apart(devices: &mut [SoundDevice]) {
    let words: Vec<String> = devices.iter().map(|d| d.words.clone()).collect();
    for (index, device) in devices.iter_mut().enumerate() {
        let before = words[..index].iter().filter(|w| **w == device.words);
        let count = before.count();
        if count > 0 {
            device.words += &format!(" {}", count + 1);
        }
    }
}

impl AlsaSound {
    /// `name` is a device in `DEVICES`, such as "plughw:0,3". The sound card
    /// need not be there yet: at startup the shell is ready before it is.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            known: is_known(name),
            config: Config::load(),
            open: None,
            last_problem: String::new(),
        }
    }

    /// What is wrong with the name, for a person who sets it. Says nothing
    /// about whether there is such a sound card now.
    pub fn check_name(name: &str) -> Result<(), String> {
        if name == "null" {
            return Err("nobody hears \"null\". It is for tests".into());
        }
        is_known(name).then_some(()).ok_or(WRONG_NAME.into())
    }

    fn open(&self) -> Result<Open, Problem> {
        if !self.known {
            return Err(Problem {
                kind: NoSound::Broken,
                text: WRONG_NAME.into(),
            });
        }
        let name = CString::new(self.name.as_str()).expect("there is no zero in it");
        let device = Device::open(&name, &self.config)?;
        let screen = Screen::of(&device, &self.config)?;
        if let Some(screen) = &screen {
            screen.must_be_on()?;
        }
        device.prepare()?;
        eprintln!("sound device {} open", self.name);
        if screen.is_some() {
            device.write(&vec![
                0;
                (SAMPLE_RATE * LEAD_IN_MILLISECONDS / 1000) as usize
            ])?;
        }
        Ok(Open {
            device,
            screen,
            writes: 0,
        })
    }

    fn try_write(&mut self, samples: &[i16]) -> Result<(), Problem> {
        if self.open.is_none() {
            self.open = Some(self.open()?);
        }
        let open = self.open.as_mut().expect("it was just opened");
        open.writes += 1;
        if open.writes.is_multiple_of(WRITES_BETWEEN_LOOKS)
            && let Some(screen) = &open.screen
        {
            screen.must_be_on()?;
        }
        open.device.write(samples)
    }

    /// Reports a problem once, not a hundred times a second.
    fn report(&mut self, problem: Problem) -> NoSound {
        if problem.text != self.last_problem {
            eprintln!("sound device {}: {}", self.name, problem.text);
            self.last_problem = problem.text;
        }
        problem.kind
    }
}

impl Sound for AlsaSound {
    fn write(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        self.try_write(samples)
            .map_err(|problem| self.report(problem))?;
        self.last_problem.clear();
        Ok(())
    }

    fn waiting(&mut self) -> Result<usize, NoSound> {
        let open = self.open.as_ref().ok_or(NoSound::Absent)?;
        open.device
            .waiting()
            .map_err(|problem| self.report(problem))
    }

    fn close(&mut self) {
        self.open = None;
    }

    fn select(&mut self, name: &str) {
        self.open = None;
        self.known = is_known(name);
        self.name = name.into();
        self.last_problem.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_its_devices() {
        let mut sound = AlsaSound::new("null");
        sound.write(&[0; 2000]).unwrap();
        assert!(sound.waiting().is_ok());
        // No computer has this many sound cards.
        for name in ["plughw:31,7", "plughw:No_such_card_15,31"] {
            assert_eq!(AlsaSound::new(name).write(&[0]), Err(NoSound::Absent));
            assert_eq!(AlsaSound::check_name(name), Ok(()));
        }
        // Not "default": it could make a sound here.
        assert_eq!(AlsaSound::check_name("default"), Ok(()));
    }

    #[test]
    fn names_devices_for_the_person() {
        const CARDS: [&str; 2] = [
            " 0 [PCH            ]: HDA-Intel - HDA Intel PCH",
            " 1 [J380           ]: USB-Audio - Jabra Link 380",
        ];
        let mut devices: Vec<SoundDevice> = [
            (
                0,
                "00-00: ALC293 Analog : ALC293 Analog : playback 1 : capture 1",
            ),
            (0, "00-03: HDMI 0 : HDMI 0 : playback 1"),
            (0, "00-07: HDMI 1 : HDMI 1 : playback 1"),
            (1, "01-00: USB Audio : USB Audio : playback 1"),
            (1, "01-01: USB Audio : USB Audio : capture 1"),
            (1, "damaged"),
        ]
        .iter()
        .filter_map(|(card, device)| SoundDevice::read(CARDS[*card], device))
        .collect();
        name_apart(&mut devices);
        let names: Vec<_> = devices.iter().map(|d| (&*d.name, &*d.words)).collect();
        assert_eq!(
            names,
            [
                ("plughw:PCH,0", "Speakers or headphones"),
                ("plughw:PCH,3", "Screen"),
                ("plughw:PCH,7", "Screen 2"),
                ("plughw:J380,0", "Jabra Link 380"),
            ]
        );
        assert!(devices[0].is("default") && devices[0].is("plughw:0,0"));
        assert!(devices[1].is("plughw:0,3") && !devices[1].is("default"));
        // Whatever this computer has, looking must not fail.
        SoundDevice::all();
    }

    #[test]
    fn a_wrong_name_is_not_a_missing_sound_card() {
        for name in [
            "hw:0,0",
            "plug:default",
            "plughw:0,x",
            "plughw:0,3,1",
            "plugwh:0,3",
            "plughw:0,-1",
            "plughw:0,32",
            "plughw:0,4294967299",
            "plughw:0,3,DEV=0",
            "plughw:DEV=3,DEV=0",
            "plughw:DEV=3,0",
            "plughw:CARD=0,DEV=3",
            "plughw:0,0x20",
            "plughw:0,010",
            "plughw:0,",
            "plughw:,0",
            "plughw:32,0",
            "plughw:No_such_card__16,0",
            "plughw:0",
            "plughw",
            "plughw:0,3.slave.pcm",
            "pcm.null",
            "pcm.null.slave.pcm",
            "pcm.plughw:0,3",
            "default.slave.pcm",
            "null.slave.pcm",
            "null:",
            "default\0",
            "",
        ] {
            assert_eq!(
                AlsaSound::new(name).write(&[0]),
                Err(NoSound::Broken),
                "{name}"
            );
            assert!(AlsaSound::check_name(name).is_err(), "{name}");
        }
        assert!(AlsaSound::check_name("null").is_err());
    }
}
