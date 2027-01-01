//! The sound device, through ALSA.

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

    fn open(&self) -> alsa::Result<PCM> {
        // While the sound card is missing the library would print two lines for
        // every try. Errors still come back as results.
        let _quiet = Output::local_error_handler()?;
        let device = PCM::new(&self.name, Direction::Playback, false)?;
        {
            let wanted = HwParams::any(&device)?;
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
        }
        Ok(device)
    }

    fn try_write(&mut self, samples: &[i16]) -> alsa::Result<()> {
        if self.device.is_none() {
            self.device = Some(self.open()?);
        }
        let device = self.device.as_ref().expect("opened above");
        let output = device.io_i16()?;
        let mut left = samples;
        while !left.is_empty() {
            match output.writei(left) {
                Ok(count) => left = &left[count..],
                // The device ran dry or slept. Carry on where we were.
                Err(error) => {
                    eprintln!("sound device {} was interrupted: {error}", self.name);
                    device.try_recover(error, true)?;
                }
            }
        }
        Ok(())
    }
}

impl Sound for AlsaSound {
    fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        let result = self.try_write(samples).map_err(|error| error.to_string());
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
