//! Changing the settings: one at a time, heard at once, and never for good
//! before the person has said so.
//!
//! While a setting is tried, the old value waits. A change of the sound of
//! speech can leave the person without any speech to undo it with, so there
//! the shell brings the old value back when no key comes.

use headland_speech::alsa::SoundDevice;

use crate::settings::{
    PITCH, Punctuation, RATE, Range, SWITCH, Settings, TypingEcho, VOLUME, word,
};
use crate::spoken::{capitalised, sentences};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Rate,
    Volume,
    Pitch,
    Punctuation,
    TypingEcho,
    SoundDevice,
    ScreenAtStartup,
}

impl Setting {
    /// In the order of the list. The first word names the row to the shell.
    pub const ALL: [(Self, &str, &str); 7] = [
        (Self::Rate, "rate", "Speech rate"),
        (Self::Volume, "volume", "Speech volume"),
        (Self::Pitch, "pitch", "Pitch"),
        (Self::Punctuation, "punctuation", "Punctuation"),
        (Self::TypingEcho, "typing-echo", "Typing echo"),
        (Self::SoundDevice, "sound-device", "Sound device"),
        (Self::ScreenAtStartup, "screen", "Screen at startup"),
    ];

    /// Whether a wrong value can take speech away.
    fn can_silence(self) -> bool {
        matches!(
            self,
            Self::Rate | Self::Volume | Self::Pitch | Self::SoundDevice
        )
    }
}

/// Asked when a sound device is new. The answer is Enter.
pub const QUESTION: &str = "If you hear these words clearly, press Enter.";

const RESTORED: &str = "Speech restored.";

struct Tried {
    setting: Setting,
    before: Settings,
    /// The device that played then.
    playing_before: String,
    /// Whether the person has gone to another value.
    has_stepped: bool,
}

pub struct Preferences {
    now: Settings,
    /// The setting that is being tried, and what it was like before that.
    tried: Option<Tried>,
    /// The last speech that the person used before they changed it.
    worked: Settings,
    /// Whether the last thing the person did was to change the rate by key.
    /// Several steps in a row are one change.
    changing_rate: bool,
    /// The sound device of this computer's own setting.
    usual_device: String,
    /// The device to play on. Not the one the person wants if that one does not
    /// play.
    playing: String,
    /// The device that the person last heard words on. At first the one that
    /// they confirmed last, in this run or an earlier one.
    heard: Option<String>,
    /// Whether the device that the person chose is not used at all.
    is_dropped: bool,
    /// Starts to look for the devices there are. That can take long, so it
    /// returns at once, and the answer comes to `devices_found`.
    look: Box<dyn FnMut()>,
    is_looking: bool,
    /// Nothing until the first answer.
    devices: Option<Vec<SoundDevice>>,
}

impl Preferences {
    pub fn new(settings: Settings, usual_device: &str, look: impl FnMut() + 'static) -> Self {
        let device = settings.sound_device.as_deref().unwrap_or(usual_device);
        Self {
            playing: device.into(),
            heard: settings.heard_device.clone(),
            is_dropped: false,
            worked: settings.clone(),
            now: settings,
            tried: None,
            changing_rate: false,
            usual_device: usual_device.into(),
            look: Box::new(look),
            is_looking: false,
            devices: None,
        }
    }

    /// The settings to speak with, also while one is only tried.
    pub fn now(&self) -> &Settings {
        &self.now
    }

    /// The settings to keep.
    pub fn kept(&self) -> &Settings {
        self.tried.as_ref().map_or(&self.now, |tried| &tried.before)
    }

    /// The device that the person wants.
    pub fn device(&self) -> &str {
        self.device_in(&self.now)
    }

    fn device_in<'a>(&'a self, settings: &'a Settings) -> &'a str {
        settings
            .sound_device
            .as_deref()
            .unwrap_or(&self.usual_device)
    }

    /// Every device that the person could hear. The first is the one to play on
    /// now, and the others are for when it does not play: the one that they
    /// want, the one that is kept, the one they heard last and the computer's
    /// own.
    pub fn devices(&self) -> Vec<String> {
        let mut devices = vec![self.playing.clone()];
        for device in [
            self.device(),
            self.device_in(self.kept()),
            self.heard.as_deref().unwrap_or(&self.usual_device),
            &self.usual_device,
        ] {
            if !devices.iter().any(|other| other == device) {
                devices.push(device.into());
            }
        }
        devices
    }

    pub fn playing(&self) -> &str {
        &self.playing
    }

    /// The speaker found sound on this device.
    pub fn plays_on(&mut self, device: &str) {
        self.playing = device.into();
    }

    /// Whether another device plays than the one the person decided on.
    pub fn is_other_device(&self) -> bool {
        self.is_dropped || self.playing != self.device()
    }

    pub fn heard(&self) -> Option<&str> {
        self.heard.as_deref()
    }

    /// Words were heard on this device, at least some of them.
    pub fn heard_on(&mut self, device: &str) {
        if self.heard() != Some(device) {
            self.heard = Some(device.into());
        }
    }

    /// Whether this is the sound device that the computer comes with.
    pub fn is_usual(&self, device: &str) -> bool {
        device == self.usual_device
    }

    pub fn is_trying_device(&self) -> bool {
        self.setting() == Some(Setting::SoundDevice)
    }

    fn setting(&self) -> Option<Setting> {
        self.tried.as_ref().map(|tried| tried.setting)
    }

    pub fn is_trying(&self) -> bool {
        self.tried.is_some()
    }

    /// Whether the old value has to come back by itself.
    pub fn is_risky(&self) -> bool {
        self.setting().is_some_and(Setting::can_silence)
    }

    pub fn look_for_devices(&mut self) {
        if !std::mem::replace(&mut self.is_looking, true) {
            (self.look)();
        }
    }

    pub fn devices_found(&mut self, devices: Vec<SoundDevice>) {
        self.is_looking = false;
        // While the person chooses from the list, it stays as it is.
        if self.is_trying_device() && self.tried.as_ref().is_some_and(|t| t.has_stepped) {
            return;
        }
        self.devices = Some(devices);
    }

    /// Each setting with its value: "Speech rate, 175 words a minute". The name
    /// alone if the value is not known yet.
    pub fn rows(&self) -> impl Iterator<Item = (&'static str, String)> {
        Setting::ALL.iter().map(|(setting, id, name)| {
            let value = self.value(*setting);
            let comma = if value.is_empty() { "" } else { ", " };
            (*id, format!("{name}{comma}{value}"))
        })
    }

    /// Answers nothing if the values to choose from are not known yet. Then it
    /// can be called again after `devices_found`.
    pub fn begin(&mut self, id: &str) -> Option<String> {
        let (setting, _, name) = Setting::ALL.iter().find(|(_, other, _)| *other == id)?;
        if *setting == Setting::SoundDevice {
            self.look_for_devices();
            self.devices.as_ref()?;
        }
        self.tried = Some(Tried {
            setting: *setting,
            before: self.now.clone(),
            playing_before: self.playing.clone(),
            has_stepped: false,
        });
        let row = format!("{name}, {}", self.value(*setting));
        Some(sentences(&[&row, "Enter to keep", "Escape to cancel"]))
    }

    /// For a person who presses a key that does nothing here.
    pub fn still_trying(&self) -> String {
        let value = match self.setting() {
            Some(setting) => capitalised(&self.value(setting)),
            None => String::new(),
        };
        sentences(&[&value, "Enter to keep", "Escape to cancel"])
    }

    /// Does without this device, because it kept the shell from working.
    pub fn drop_device(&mut self, name: &str) {
        self.heard.take_if(|heard| heard == name);
        if !self.is_usual(name) && self.device() == name {
            self.now.sound_device = None;
            self.playing.clone_from(&self.usual_device);
            self.is_dropped = true;
            self.worked.sound_device = None;
        }
    }

    /// The next value up or down. Numbers end, the others go round.
    pub fn step(&mut self, more: bool) -> String {
        let Some(setting) = self.setting() else {
            return String::new();
        };
        if let Some(tried) = &mut self.tried {
            tried.has_stepped = true;
        }
        let now = &mut self.now;
        let at_the_end = match setting {
            Setting::Rate => RATE.step(&mut now.rate, more, ["Slowest", "Fastest"]),
            Setting::Volume => VOLUME.step(&mut now.volume, more, ["Quietest", "Loudest"]),
            Setting::Pitch => PITCH.step(&mut now.pitch, more, ["Lowest", "Highest"]),
            Setting::Punctuation => round(&Punctuation::ALL, &mut now.punctuation, more),
            Setting::TypingEcho => round(&TypingEcho::ALL, &mut now.typing_echo, more),
            Setting::ScreenAtStartup => round(&SWITCH, &mut now.screen_at_startup, more),
            Setting::SoundDevice => return self.step_device(more),
        };
        let value = capitalised(&self.value(setting));
        match at_the_end {
            Some(end) => sentences(&[end, &value]),
            None => value,
        }
    }

    fn step_device(&mut self, more: bool) -> String {
        let devices = self.devices.as_deref().unwrap_or_default();
        let count = devices.len();
        let here = self.place_of(self.device());
        let next = match here {
            Some(_) if count == 1 => return "There is only one sound device".into(),
            Some(here) => (here + if more { 1 } else { count - 1 }) % count,
            None if count == 0 => return "There is no sound device to choose".into(),
            None => 0,
        };
        let device = &devices[next];
        let (name, words) = (device.name.clone(), sentences(&[&device.words, QUESTION]));
        self.playing.clone_from(&name);
        self.now.sound_device = Some(name);
        words
    }

    fn place_of(&self, device: &str) -> Option<usize> {
        let devices = self.devices.as_ref()?;
        devices.iter().position(|other| other.is(device))
    }

    pub fn keep(&mut self) -> String {
        let Some(Tried {
            setting, before, ..
        }) = self.tried.take()
        else {
            return String::new();
        };
        if setting.can_silence() && before != self.now {
            self.worked = before;
        }
        if setting == Setting::SoundDevice {
            self.is_dropped = false;
            self.confirm_device();
        }
        sentences(&["Kept", &capitalised(&self.value(setting))])
    }

    /// Takes the old value back.
    pub fn cancel(&mut self) -> String {
        let Some(tried) = self.tried.take() else {
            return String::new();
        };
        self.now = tried.before;
        let back = if tried.setting == Setting::SoundDevice {
            self.playing = tried.playing_before;
            self.words_for(&self.playing)
        } else {
            self.value(tried.setting)
        };
        format!("Back to {back}")
    }

    /// The sound device that is tried does not play, and this one does.
    pub fn device_failed(&mut self, playing: &str) -> String {
        if let Some(tried) = &mut self.tried {
            tried.playing_before = playing.into();
        }
        let back = self.cancel();
        sentences(&["That sound device does not play", &back])
    }

    /// Without the list, by key. That is kept at once.
    pub fn change_rate(&mut self, faster: bool) -> String {
        if !self.changing_rate && self.tried.is_none() {
            self.worked = self.now.clone();
        }
        let end = RATE.step(&mut self.now.rate, faster, ["Slowest", "Fastest"]);
        if let Some(tried) = &mut self.tried
            && tried.setting != Setting::Rate
        {
            tried.before.rate = self.now.rate;
        }
        self.changing_rate = true;
        let value = self.value(Setting::Rate);
        match end {
            Some(end) => sentences(&[end, &value]),
            None => value,
        }
    }

    /// The person did something else than change the rate.
    pub fn rate_is_settled(&mut self) {
        self.changing_rate = false;
    }

    /// Goes back to the speech before the last change. If that is what there is
    /// already, the person still asks for speech they can hear: then it is the
    /// speech that Headland came with. Asking again leads back, so nothing is
    /// lost by asking once too often.
    pub fn restore_speech(&mut self) -> String {
        if let Some(tried) = &self.tried {
            let was_changed = speech(&self.now) != speech(&tried.before);
            self.cancel();
            if was_changed {
                return RESTORED.into();
            }
        }
        let first = Settings::default();
        let (speech, words) = if speech(&self.now) != speech(&self.worked) {
            (&self.worked, RESTORED)
        } else {
            (&first, "Speech reset to what it was at first.")
        };
        self.now.rate = speech.rate;
        self.now.volume = speech.volume;
        self.now.pitch = speech.pitch;
        if self.now.sound_device != speech.sound_device {
            self.now.sound_device.clone_from(&speech.sound_device);
            self.playing = self.device().into();
            self.is_dropped = false;
        }
        words.into()
    }

    /// Whether the person ever said that they hear this sound device.
    pub fn is_device_known(&self) -> bool {
        self.now.heard_device.as_deref() == Some(self.device())
    }

    /// The person says so. It counts only if words were played there.
    pub fn confirm_device(&mut self) {
        if self.heard() == Some(self.device()) {
            self.now.heard_device.clone_from(&self.heard);
        }
    }

    fn value(&self, setting: Setting) -> String {
        let now = &self.now;
        match setting {
            Setting::Rate => format!("{} words a minute", now.rate),
            Setting::Volume => format!("{} percent", now.volume),
            Setting::Pitch => format!("{} percent", now.pitch),
            Setting::Punctuation => word(&Punctuation::ALL, now.punctuation).into(),
            Setting::TypingEcho => word(&TypingEcho::ALL, now.typing_echo).into(),
            Setting::ScreenAtStartup => word(&SWITCH, now.screen_at_startup).into(),
            Setting::SoundDevice => self.words_for(self.device()),
        }
    }

    fn words_for(&self, device: &str) -> String {
        let Some(devices) = &self.devices else {
            return String::new();
        };
        match self.place_of(device) {
            Some(index) => devices[index].words.clone(),
            None => "not connected".into(),
        }
    }
}

/// What "restore speech" brings back.
fn speech(settings: &Settings) -> (u32, u32, u32, Option<&str>) {
    (
        settings.rate,
        settings.volume,
        settings.pitch,
        settings.sound_device.as_deref(),
    )
}

impl Range {
    /// Goes one step, and answers with the word for the end if it is there.
    fn step(&self, value: &mut u32, more: bool, ends: [&'static str; 2]) -> Option<&'static str> {
        let wanted = if more {
            (*value + self.step).min(self.highest)
        } else {
            value.saturating_sub(self.step).max(self.lowest)
        };
        if wanted == *value {
            return Some(ends[usize::from(more)]);
        }
        *value = wanted;
        None
    }
}

fn round<T: Copy + PartialEq>(
    all: &[(T, &'static str)],
    value: &mut T,
    more: bool,
) -> Option<&'static str> {
    let here = all.iter().position(|(one, _)| one == value).unwrap_or(0);
    let next = here + if more { 1 } else { all.len() - 1 };
    *value = all[next % all.len()].0;
    None
}
