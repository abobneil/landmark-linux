//! The eSpeak NG voice.
//!
//! The library is called directly, with no speech server in between: fewer
//! parts that can fail. It looks for a stop each time it hands over a piece of
//! sound. What the sound device already holds is still heard, and nothing can
//! be stopped while the library or the device does not come back from a call.
//! Then only systemd helps, by starting the shell again.

use std::ffi::{CStr, CString, c_char, c_int, c_short, c_uint, c_void};
use std::ops::ControlFlow;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{Manner, SAMPLE_RATE, Voice};

// From espeak-ng/speak_lib.h, version 1.52.
const AUDIO_OUTPUT_SYNCHRONOUS: c_int = 2;
const INITIALIZE_DONT_EXIT: c_int = 0x8000;
const CHARS_UTF8: c_uint = 1;
const POS_CHARACTER: c_int = 1;
const PARAMETER_RATE: c_int = 1;
const PARAMETER_VOLUME: c_int = 2;
const PARAMETER_PITCH: c_int = 3;

type SynthCallback = unsafe extern "C" fn(*mut c_short, c_int, *mut c_void) -> c_int;

#[link(name = "espeak-ng", kind = "static")]
unsafe extern "C" {
    fn espeak_Initialize(
        output: c_int,
        buffer_ms: c_int,
        path: *const c_char,
        options: c_int,
    ) -> c_int;
    fn espeak_SetSynthCallback(callback: SynthCallback);
    fn espeak_SetVoiceByName(name: *const c_char) -> c_int;
    fn espeak_SetParameter(parameter: c_int, value: c_int, relative: c_int) -> c_int;
    fn espeak_Synth(
        text: *const c_void,
        size: usize,
        position: c_uint,
        position_type: c_int,
        end_position: c_uint,
        flags: c_uint,
        identifier: *mut c_uint,
        user_data: *mut c_void,
    ) -> c_int;
}

/// The library hands over sound in pieces of this length.
const BUFFER_MS: c_int = 10;

macro_rules! voice_file {
    ($name:literal) => {
        include_bytes!(concat!(env!("HEADLAND_LIBRARIES"), "/voice/", $name))
    };
}

/// The folder in which the library believes its files are, and the files. They
/// are part of the program, so that no missing file can take the voice away.
const FOLDER: &CStr = c"voice";
const FILES: [(&CStr, &[u8]); 6] = [
    (c"voice/phontab", voice_file!("phontab")),
    (c"voice/phonindex", voice_file!("phonindex")),
    (c"voice/phondata", voice_file!("phondata")),
    (c"voice/intonations", voice_file!("intonations")),
    (c"voice/en_dict", voice_file!("en_dict")),
    (c"voice/lang/en-us", voice_file!("en-US")),
];

/// The library calls this to find out how long a file is. Like its own
/// function it answers with a negative error number if there is none.
#[unsafe(no_mangle)]
unsafe extern "C" fn headland_voice_length(path: *const c_char) -> c_int {
    // SAFETY: the library passes a text that ends with a zero.
    let path = unsafe { CStr::from_ptr(path) };
    if path == FOLDER {
        return -libc::EISDIR;
    }
    let file = FILES.iter().find(|(name, _)| *name == path);
    file.map_or(-libc::ENOENT, |(_, bytes)| bytes.len() as c_int)
}

/// The library calls this instead of fopen.
#[unsafe(no_mangle)]
unsafe extern "C" fn headland_voice_open(path: *const c_char, _: *const c_char) -> *mut libc::FILE {
    // SAFETY: as above. The stream only reads, and the bytes are always there.
    unsafe {
        let path = CStr::from_ptr(path);
        let file = FILES.iter().find(|(name, _)| *name == path);
        file.map_or(ptr::null_mut(), |(_, bytes)| {
            libc::fmemopen(bytes.as_ptr() as *mut c_void, bytes.len(), c"r".as_ptr())
        })
    }
}

/// The voice. The library keeps its state in global variables, so there can
/// only be one.
pub struct Espeak {
    _only_from_load: (),
}

impl Espeak {
    /// Loads the voice for a language, such as "en-us".
    pub fn load(language: &str) -> Result<Self, String> {
        static LOADED: AtomicBool = AtomicBool::new(false);
        if LOADED.swap(true, Ordering::AcqRel) {
            return Err("eSpeak NG is already in use".into());
        }
        let name = CString::new(language).map_err(|_| "bad language name")?;
        // SAFETY: the arguments follow speak_lib.h. The callback is set before
        // anything is spoken, as the library requires.
        unsafe {
            let rate = espeak_Initialize(
                AUDIO_OUTPUT_SYNCHRONOUS,
                BUFFER_MS,
                FOLDER.as_ptr(),
                INITIALIZE_DONT_EXIT,
            );
            if rate != SAMPLE_RATE as c_int {
                return Err(format!("eSpeak NG did not start ({rate})"));
            }
            espeak_SetSynthCallback(take_samples);
            if espeak_SetVoiceByName(name.as_ptr()) != 0 {
                return Err(format!("eSpeak NG has no voice for {language}"));
            }
        }
        Ok(Self {
            _only_from_load: (),
        })
    }
}

/// Where the callback sends samples, as a pointer to `Output` on the stack of
/// `speak`. Zero outside a call.
static OUTPUT: Mutex<usize> = Mutex::new(0);

type Output<'a> = &'a mut dyn FnMut(&[i16]) -> ControlFlow<()>;

unsafe extern "C" fn take_samples(samples: *mut c_short, count: c_int, _: *mut c_void) -> c_int {
    let output = *OUTPUT.lock().unwrap() as *mut Output;
    if samples.is_null() || count <= 0 || output.is_null() {
        return 0;
    }
    // SAFETY: the library promises `count` samples. `output` is valid, because
    // the library calls back only while `speak` is waiting for it.
    let flow = unsafe {
        let samples = std::slice::from_raw_parts(samples, count as usize);
        (*output)(samples)
    };
    // One tells the library to stop.
    flow.is_break().into()
}

impl Voice for Espeak {
    fn speak(
        &mut self,
        text: &str,
        manner: Manner,
        out: &mut dyn FnMut(&[i16]) -> ControlFlow<()>,
    ) -> Result<(), String> {
        // The text ends at the first zero byte for the library.
        let text = CString::new(text.replace('\0', " ")).expect("zero bytes were replaced");
        let mut out: Output = out;
        *OUTPUT.lock().unwrap() = &raw mut out as usize;
        // SAFETY: `text` and `out` outlive the call, which returns only when
        // all sound has been handed over.
        let (set, result) = unsafe {
            // 100 is the normal volume for the library, and 200 the loudest.
            let set = espeak_SetParameter(PARAMETER_RATE, manner.words_per_minute as c_int, 0)
                | espeak_SetParameter(PARAMETER_VOLUME, manner.volume as c_int * 2, 0)
                | espeak_SetParameter(PARAMETER_PITCH, manner.pitch as c_int, 0);
            let result = espeak_Synth(
                text.as_ptr().cast(),
                text.as_bytes_with_nul().len(),
                0,
                POS_CHARACTER,
                0,
                CHARS_UTF8,
                ptr::null_mut(),
                ptr::null_mut(),
            );
            (set, result)
        };
        *OUTPUT.lock().unwrap() = 0;
        if (set, result) != (0, 0) {
            return Err(format!("eSpeak NG could not speak ({set}, {result})"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, because the library allows only one voice in a process.
    #[test]
    fn speaks_and_stops() {
        let mut voice = Espeak::load("en-us").unwrap();

        let at = |words_per_minute| Manner {
            words_per_minute,
            ..Manner::default()
        };
        let length = |voice: &mut Espeak, text, speed| {
            let mut count = 0;
            voice
                .speak(text, at(speed), &mut |samples| {
                    count += samples.len();
                    ControlFlow::Continue(())
                })
                .unwrap();
            count
        };
        let normal = length(&mut voice, "Settings, 2 of 4", 175);
        assert!(normal > SAMPLE_RATE as usize / 2, "only {normal} samples");
        assert!(length(&mut voice, "Settings, 2 of 4", 350) < normal * 7 / 10);

        // Letters beyond ASCII are letters, not symbols to be read out.
        let accent = length(&mut voice, "café", 175);
        let plain = length(&mut voice, "cafay", 175);
        assert!(accent < plain * 5 / 4, "{accent}, {plain}");

        let mut peak = |volume, pitch| {
            let mut peak = 0;
            let manner = Manner {
                volume,
                pitch,
                ..Manner::default()
            };
            let out = &mut |samples: &[i16]| {
                peak = samples
                    .iter()
                    .map(|s| s.unsigned_abs())
                    .fold(peak, u16::max);
                ControlFlow::Continue(())
            };
            voice.speak("Settings, 2 of 4", manner, out).unwrap();
            peak
        };
        // No setting is silent.
        let (quiet, normal_peak, loud) = (peak(5, 0), peak(50, 50), peak(100, 100));
        assert!(
            quiet > 300 && quiet * 4 < normal_peak && normal_peak < loud,
            "{quiet}, {normal_peak}, {loud}"
        );

        let mut pieces = 0;
        voice
            .speak("Settings, 2 of 4", at(175), &mut |_| {
                pieces += 1;
                ControlFlow::Break(())
            })
            .unwrap();
        assert_eq!(pieces, 1);
        // A stop must not damage what comes next.
        // The library varies the length by a few samples from one time to the next.
        let again = length(&mut voice, "Settings, 2 of 4", 175);
        assert!(again.abs_diff(normal) < normal / 50, "{again}, {normal}");

        assert!(Espeak::load("en-us").is_err());
    }
}
