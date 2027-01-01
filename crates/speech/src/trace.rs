//! The speech trace: a record of every utterance and key press, for tests.
//!
//! One JSON object per line. `id` ties the events of one utterance together,
//! `t_ms` is milliseconds on CLOCK_MONOTONIC, and `text` is the exact text
//! given to the voice:
//!
//! ```json
//! {"seq":1,"t_ms":123,"event":"queued","id":7,"text":"Notes, 1 of 4"}
//! {"seq":2,"t_ms":130,"event":"key","key":"down"}
//! ```
//!
//! The trace holds everything the owner hears, so it is off unless asked for
//! and only its owner can read the file. Never pass it a key that is part of a
//! secret.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechEvent {
    /// The shell asked for the words.
    Queued,
    /// The first sound of the words went to the sound device.
    Started,
    /// The last sound of the words has been played.
    Finished,
    /// The words were stopped, or dropped before they started.
    Cancelled,
}

impl SpeechEvent {
    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Started => "started",
            Self::Finished => "finished",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Writes the trace. Without a file it does nothing.
pub struct Trace {
    open: Option<Mutex<Open>>,
    last_id: u64,
}

struct Open {
    file: File,
    seq: u64,
}

impl Trace {
    pub fn off() -> Self {
        Self {
            open: None,
            last_id: 0,
        }
    }

    /// Appends to `path`. If the file already holds a trace, `seq` and `id`
    /// carry on from it, so a restarted shell never reuses a number.
    pub fn to_file(path: &Path) -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)?;
        let mut old = Vec::new();
        file.read_to_end(&mut old)?;
        let old = String::from_utf8_lossy(&old);
        if !old.is_empty() && !old.ends_with('\n') {
            // A crash cut the last line short. Keep the next one whole.
            file.write_all(b"\n")?;
        }
        Ok(Self {
            last_id: highest(&old, "\"id\":"),
            open: Some(Mutex::new(Open {
                file,
                seq: highest(&old, "\"seq\":"),
            })),
        })
    }

    /// The highest utterance id already in the file.
    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    pub fn speech(&self, event: SpeechEvent, id: u64, text: &str) {
        self.write(|line| {
            let _ = write!(
                line,
                "\"event\":\"{}\",\"id\":{id},\"text\":{}",
                event.name(),
                quote(text)
            );
        });
    }

    pub fn key(&self, name: &str) {
        self.write(|line| {
            let _ = write!(line, "\"event\":\"key\",\"key\":{}", quote(name));
        });
    }

    fn write(&self, body: impl FnOnce(&mut String)) {
        let Some(open) = &self.open else { return };
        let mut open = open.lock().unwrap();
        open.seq += 1;
        // The time is read under the lock, so lines are always in time order.
        let mut line = format!("{{\"seq\":{},\"t_ms\":{},", open.seq, monotonic_ms());
        body(&mut line);
        line.push_str("}\n");
        // Speech matters more than its record: a full disk must not stop it.
        let _ = open.file.write_all(line.as_bytes());
    }
}

/// The largest number that follows `label` anywhere in the trace.
fn highest(trace: &str, label: &str) -> u64 {
    trace
        .lines()
        .filter_map(|line| {
            // The texts come last and could contain anything, so take the first match.
            let digits = &line[line.find(label)? + label.len()..];
            let end = digits
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(digits.len());
            digits[..end].parse().ok()
        })
        .max()
        .unwrap_or(0)
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Milliseconds on CLOCK_MONOTONIC.
pub fn monotonic_ms() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the length of the call.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str) -> Self {
            let file = format!("headland-{}-{name}", std::process::id());
            Self(std::env::temp_dir().join(file))
        }

        /// The file with the times taken out, because they differ on every run.
        fn lines(&self) -> Vec<String> {
            std::fs::read_to_string(&self.0)
                .unwrap()
                .lines()
                .map(|line| {
                    let start = line.find("\"t_ms\":").unwrap();
                    let end = start + line[start..].find(',').unwrap() + 1;
                    format!("{}{}", &line[..start], &line[end..])
                })
                .collect()
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn writes_the_agreed_lines() {
        let file = TempFile::new("lines");
        let trace = Trace::to_file(&file.0).unwrap();
        trace.speech(SpeechEvent::Queued, 7, "Notes, 1 of 4");
        trace.key("down");
        trace.speech(SpeechEvent::Cancelled, 7, "Notes, 1 of 4");
        assert_eq!(
            file.lines(),
            [
                r#"{"seq":1,"event":"queued","id":7,"text":"Notes, 1 of 4"}"#,
                r#"{"seq":2,"event":"key","key":"down"}"#,
                r#"{"seq":3,"event":"cancelled","id":7,"text":"Notes, 1 of 4"}"#,
            ]
        );
    }

    #[test]
    fn carries_on_after_a_restart() {
        let file = TempFile::new("restart");
        Trace::to_file(&file.0)
            .unwrap()
            .speech(SpeechEvent::Queued, 41, r#"odd "id":999"#);
        let trace = Trace::to_file(&file.0).unwrap();
        assert_eq!(trace.last_id(), 41);
        trace.key("up");
        assert_eq!(file.lines()[1], r#"{"seq":2,"event":"key","key":"up"}"#);
    }

    #[test]
    fn keeps_odd_text_on_one_valid_line() {
        assert_eq!(quote("a\"b\\c\nd\u{1}é"), "\"a\\\"b\\\\c\\nd\\u0001é\"");
    }
}
