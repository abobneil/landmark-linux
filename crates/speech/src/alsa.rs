//! The sound device, through ALSA.

use alsa::ctl::{ElemId, ElemIface};
use alsa::hctl::HCtl;
use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, Output, ValueOr};

use crate::{SAMPLE_RATE, Sound};

/// How much sound waits in the device. This is the smallest part of the delay
/// between a key and its words that we choose ourselves.
const BUFFER_MICROSECONDS: u32 = 20_000;
const PERIOD_MICROSECONDS: u32 = 5_000;

pub struct AlsaSound {
    name: String,
    device: Option<PCM>,
    /// So that a missing device is reported once, not a hundred times a second.
    last_problem: String,
}

impl AlsaSound {
    /// `name` is an ALSA device, such as "default" or "plughw:0,3". It need
    /// not exist yet: at startup the shell is ready before the sound card is.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            device: None,
            last_problem: String::new(),
        }
    }

    fn open(&self) -> Result<PCM, String> {
        let device = self.find().map_err(|error| error.to_string())?;
        if !has_listener(&device).unwrap_or(true) {
            return Err("waiting for the screen that plays its sound".into());
        }
        self.prepare(&device).map_err(|error| error.to_string())?;
        Ok(device)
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

    fn try_write(&mut self, samples: &[i16]) -> Result<(), String> {
        if self.device.is_none() {
            self.device = Some(self.open()?);
        }
        let device = self.device.as_ref().expect("opened above");
        let output = device.io_i16().map_err(|error| error.to_string())?;
        let mut left = samples;
        while !left.is_empty() {
            match output.writei(left) {
                Ok(count) => left = &left[count..],
                // The device ran dry or slept. Carry on where we were.
                Err(error) => {
                    eprintln!("sound device {} was interrupted: {error}", self.name);
                    device
                        .try_recover(error, true)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        Ok(())
    }
}

/// Whether anyone can hear the device. HDMI takes sound as soon as the sound
/// card is there, but at startup the screen may be switched on seconds later,
/// and everything played before that is lost. The control "ELD" holds what the
/// screen says about its speakers, and is empty until it is on. Other devices
/// have no such control.
fn has_listener(device: &PCM) -> alsa::Result<bool> {
    let info = device.info()?;
    let controls = HCtl::new(&format!("hw:{}", info.get_card()), false)?;
    controls.load()?;
    let mut id = ElemId::new(ElemIface::PCM);
    id.set_device(info.get_device());
    id.set_name(c"ELD");
    match controls.find_elem(&id) {
        Some(screen) => Ok(screen.info()?.get_count() > 0),
        None => Ok(true),
    }
}

impl Sound for AlsaSound {
    fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        let result = self.try_write(samples);
        if let Err(problem) = &result {
            // Start afresh: the device may have been unplugged.
            self.device = None;
            if *problem != self.last_problem {
                eprintln!("sound device {}: {problem}", self.name);
                self.last_problem.clone_from(problem);
            }
        } else {
            self.last_problem.clear();
        }
        result
    }

    fn delay(&self) -> usize {
        self.device
            .as_ref()
            .and_then(|device| device.delay().ok())
            .map_or(0, |samples| samples.max(0) as usize)
    }
}
