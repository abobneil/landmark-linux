//! The sound device, through ALSA.

use alsa::ctl::{ElemId, ElemIface};
use alsa::hctl::HCtl;
use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, Output, ValueOr};

use crate::{NoSound, SAMPLE_RATE, Sound};

/// How much sound waits in the device. This is the smallest part of the delay
/// between a key and its words that we choose ourselves.
const BUFFER_MICROSECONDS: u32 = 20_000;
const PERIOD_MICROSECONDS: u32 = 5_000;

/// An HDMI screen swallows the first moment of sound after it was silent. It
/// gets silence to swallow, so that no word is lost.
const LEAD_IN_MILLISECONDS: u32 = 150;

/// How many writes go by between two looks at the screen: about 100 ms.
const WRITES_BETWEEN_LOOKS: u32 = 20;

pub struct AlsaSound {
    name: String,
    open: Option<Open>,
    last_problem: String,
}

struct Open {
    device: PCM,
    screen: Option<Screen>,
    writes: u32,
}

/// What can be wrong with the device, for the log and for the speaker.
struct Problem {
    kind: NoSound,
    text: String,
}

impl From<alsa::Error> for Problem {
    fn from(error: alsa::Error) -> Self {
        let kind = match error.errno() {
            libc::ENOENT | libc::ENODEV | libc::ENXIO => NoSound::Absent,
            // Not to be repaired with snd_pcm_prepare: "plughw" holds sound in
            // its rate converter, and that would throw it away unheard.
            libc::EPIPE => NoSound::RanDry,
            _ => NoSound::Broken,
        };
        Self {
            kind,
            text: error.to_string(),
        }
    }
}

impl AlsaSound {
    /// `name` is an ALSA device, such as "default" or "plughw:0,3". It need
    /// not exist yet: at startup the shell is ready before the sound card is.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            open: None,
            last_problem: String::new(),
        }
    }

    fn open(&self) -> Result<Open, Problem> {
        let device = self.find()?;
        let screen = Screen::of(&device)?;
        if let Some(screen) = &screen {
            screen.must_be_on()?;
        }
        self.prepare(&device)?;
        if screen.is_some() {
            let silence = vec![0; (SAMPLE_RATE * LEAD_IN_MILLISECONDS / 1000) as usize];
            Self::write_all(&device, &silence)?;
        }
        Ok(Open {
            device,
            screen,
            writes: 0,
        })
    }

    fn find(&self) -> alsa::Result<PCM> {
        // While the sound card is missing the library would print two lines for
        // every try. Errors still come back as results.
        let _quiet = Output::local_error_handler()?;
        PCM::new(&self.name, Direction::Playback, false)
    }

    fn prepare(&self, device: &PCM) -> alsa::Result<()> {
        let wanted = HwParams::any(device)?;
        wanted.set_access(Access::RWInterleaved)?;
        wanted.set_format(Format::s16())?;
        wanted.set_channels(1)?;
        wanted.set_rate(SAMPLE_RATE, ValueOr::Nearest)?;
        wanted.set_period_time_near(PERIOD_MICROSECONDS, ValueOr::Nearest)?;
        wanted.set_buffer_time_near(BUFFER_MICROSECONDS, ValueOr::Nearest)?;
        device.hw_params(&wanted)?;
        let start = device.sw_params_current()?;
        start.set_start_threshold(wanted.get_buffer_size()? / 2)?;
        device.sw_params(&start)?;
        eprintln!(
            "sound device {} open: {} samples a second, buffer {}, period {}",
            self.name,
            wanted.get_rate()?,
            wanted.get_buffer_size()?,
            wanted.get_period_size()?
        );
        Ok(())
    }

    fn write_all(device: &PCM, mut samples: &[i16]) -> Result<(), Problem> {
        let output = device.io_i16()?;
        while !samples.is_empty() {
            samples = &samples[output.writei(samples)?..];
        }
        Ok(())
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
        Self::write_all(&open.device, samples)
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

/// The screen behind an HDMI device. HDMI takes sound whether or not anyone
/// can hear it: at startup the screen may be switched on seconds after the
/// sound card is there, and it can go off at any time. The control "ELD" holds
/// what the screen says about its speakers, and is empty while it is off.
struct Screen {
    controls: HCtl,
    id: ElemId,
}

impl Screen {
    /// Devices that are not HDMI have no such control.
    fn of(device: &PCM) -> alsa::Result<Option<Self>> {
        let info = device.info()?;
        let controls = HCtl::new(&format!("hw:{}", info.get_card()), false)?;
        controls.load()?;
        let mut id = ElemId::new(ElemIface::PCM);
        id.set_device(info.get_device());
        id.set_name(c"ELD");
        let found = controls.find_elem(&id).is_some();
        Ok(found.then_some(Self { controls, id }))
    }

    fn must_be_on(&self) -> Result<(), Problem> {
        let size = match self.controls.find_elem(&self.id) {
            Some(control) => control.info()?.get_count(),
            None => 0,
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

impl Sound for AlsaSound {
    fn write(&mut self, samples: &[i16]) -> Result<(), NoSound> {
        self.try_write(samples)
            .map_err(|problem| self.report(problem))?;
        self.last_problem.clear();
        Ok(())
    }

    fn waiting(&mut self) -> Result<usize, NoSound> {
        let open = self.open.as_ref().ok_or(NoSound::Absent)?;
        match open.device.delay() {
            Ok(samples) => Ok(samples.max(0) as usize),
            Err(error) => Err(self.report(error.into())),
        }
    }

    fn close(&mut self) {
        self.open = None;
    }
}
