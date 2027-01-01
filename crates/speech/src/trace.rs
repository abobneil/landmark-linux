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
//! Every utterance is "queued" first and ends with one of "finished",
//! "cancelled" and "failed". "started" comes in between if the sound device
//! took any of its sound. If the shell crashes, the end is missing. The trace
//! knows what the device says, not whether a loudspeaker was on.
//!
//! The trace holds everything the owner hears, so it is off unless asked for,
//! only its owner can read the file, and nobody else may be able to put files
//! in its folder. Never pass it a key that is part of a secret.
//!
//! When the file is full, it is renamed to end in ".old", in place of an older
//! one, and a new file begins. The numbers carry on. Whoever follows the file
//! has to open its name again then, like "tail -F" does, and may find no file
//! for a moment. Speech matters more than its record: lines that cannot be
//! written are left out, which shows as a gap in `seq`.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechEvent {
    /// The shell asked for the words.
    Queued,
    /// The sound device has taken the first sound of the words.
    Started,
    /// The sound device says that it has played the last sound of the words.
    Finished,
    /// The words were stopped before their end, or before they started.
    Cancelled,
    /// The voice made no sound of them, or the sound device was lost.
    Failed,
}

impl SpeechEvent {
    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Started => "started",
            Self::Finished => "finished",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

/// Writes the trace. Without a file it does nothing.
pub struct Trace {
    open: Option<Mutex<Open>>,
    last_id: u64,
}

struct Open {
    path: PathBuf,
    file: File,
    size: u64,
    seq: u64,
}

/// A file is full at this size. It holds about 30,000 lines.
const FULL: u64 = 4 * 1024 * 1024;

impl Trace {
    pub fn off() -> Self {
        Self {
            open: None,
            last_id: 0,
        }
    }

    /// Appends to `path`. If there already is a trace, `seq` and `id` carry on
    /// from it, so a restarted shell never reuses a number.
    pub fn to_file(path: &Path) -> io::Result<Self> {
        let mut file = open_to_append(path)?;
        let mut size = file.metadata()?.len();
        let mut last = Numbers::default();
        last.find(&file, size)?;
        // After a full file was set aside, the new one may not hold them yet.
        if last.is_incomplete()
            && let Ok(before) = open_own(&set_aside(path), OpenOptions::new().read(true))
        {
            last.find(&before, before.metadata()?.len())?;
        }
        if size > 0 && !ends_a_line(&file, size)? {
            // A crash cut the last line short. Keep the next one whole.
            file.write_all(b"\n")?;
            size += 1;
        }
        Ok(Self {
            last_id: last.id,
            open: Some(Mutex::new(Open {
                path: path.into(),
                file,
                size,
                seq: last.seq,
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
        if open.size >= FULL && open.begin_new_file().is_err() {
            return;
        }
        // The time is read under the lock, so lines are always in time order.
        let mut line = format!("{{\"seq\":{},\"t_ms\":{},", open.seq, monotonic_ms());
        body(&mut line);
        line.push_str("}\n");
        let _ = open.file.write_all(line.as_bytes());
        open.size += line.len() as u64;
    }
}

impl Open {
    fn begin_new_file(&mut self) -> io::Result<()> {
        std::fs::rename(&self.path, set_aside(&self.path))?;
        self.file = open_to_append(&self.path)?;
        self.size = 0;
        Ok(())
    }
}

fn set_aside(path: &Path) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(".old");
    name.into()
}

/// Opens a file to append to that nobody else can read, even if it was there
/// before with other rights.
fn open_to_append(path: &Path) -> io::Result<File> {
    let folder = path.parent().filter(|folder| *folder != Path::new(""));
    let about = std::fs::metadata(folder.unwrap_or(Path::new(".")))?;
    if about.uid() != own_uid() || about.mode() & 0o022 != 0 {
        return Err(io::Error::other("others can change its folder"));
    }
    let mut options = OpenOptions::new();
    let file = open_own(path, options.read(true).append(true).create(true))?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    Ok(file)
}

/// Opens a plain file of this account and nothing else: no link, and no pipe
/// that would keep the shell waiting.
fn open_own(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    let file = options
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let about = file.metadata()?;
    if !about.is_file() || about.uid() != own_uid() {
        return Err(io::Error::other("not a file of this account"));
    }
    Ok(file)
}

fn own_uid() -> u32 {
    // SAFETY: geteuid has no conditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The highest numbers in a trace.
#[derive(Default)]
struct Numbers {
    seq: u64,
    id: u64,
    found_seq: bool,
    found_id: bool,
}

impl Numbers {
    fn is_incomplete(&self) -> bool {
        !self.found_seq || !self.found_id
    }

    /// Goes through a file from its end, in small blocks, until it has both.
    /// `seq` grows with every line, and `id` with every "queued" one.
    fn find(&mut self, file: &File, size: u64) -> io::Result<()> {
        /// The numbers are in the first part of a line, before the text.
        const HEAD: usize = 128;
        const BLOCK: usize = 16 * 1024;
        let mut buffer = [0; BLOCK + HEAD];
        let mut cut_short = size > 0 && !ends_a_line(file, size)?;
        let mut end = size;
        while end > 0 && self.is_incomplete() {
            // Lines that start between `start` and `end`, and the byte before.
            let start = end.saturating_sub(BLOCK as u64 - 1);
            let from = start.saturating_sub(1);
            let length = (size - from).min((end - from) + HEAD as u64) as usize;
            let bytes = &mut buffer[..length];
            file.read_exact_at(bytes, from)?;
            for at in (0..(end - from) as usize).rev() {
                let begin = match bytes[at] {
                    _ if from + at as u64 == 0 => 0,
                    _ if at == 0 => continue,
                    _ if bytes[at - 1] == b'\n' => at,
                    _ => continue,
                };
                let head = &bytes[begin..length.min(begin + HEAD)];
                self.read(
                    head.split(|byte| *byte == b'\n').next().unwrap_or(head),
                    cut_short,
                );
                cut_short = false;
                if !self.is_incomplete() {
                    break;
                }
            }
            end = start;
        }
        Ok(())
    }

    /// A line that a crash cut short may have lost digits. Its numbers count
    /// only if they are higher than those before it.
    fn read(&mut self, head: &[u8], cut_short: bool) {
        let head = String::from_utf8_lossy(head);
        if let Some(seq) = number(&head, "\"seq\":") {
            self.seq = self.seq.max(seq);
            self.found_seq |= !cut_short;
        }
        if head.contains("\"event\":\"queued\"")
            && let Some(id) = number(&head, "\"id\":")
        {
            self.id = self.id.max(id);
            self.found_id |= !cut_short;
        }
    }
}

fn ends_a_line(file: &File, size: u64) -> io::Result<bool> {
    let mut last = [0];
    file.read_exact_at(&mut last, size - 1)?;
    Ok(last == *b"\n")
}

/// The number behind the first `label`. The text comes last in a line and
/// could contain anything.
fn number(line: &str, label: &str) -> Option<u64> {
    let digits = &line[line.find(label)? + label.len()..];
    let end = digits.find(|c: char| !c.is_ascii_digit());
    digits[..end.unwrap_or(digits.len())].parse().ok()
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

    /// A trace file in a folder of its own.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str) -> Self {
            let folder = format!("headland-trace-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            std::fs::create_dir(&folder).unwrap();
            std::fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();
            Self(folder.join("trace"))
        }

        fn folder(&self) -> &Path {
            self.0.parent().unwrap()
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
            let _ = std::fs::remove_dir_all(self.folder());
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

    /// Every length of the file puts the lines elsewhere in the blocks that
    /// are read.
    #[test]
    fn finds_the_numbers_wherever_they_are() {
        let file = TempFile::new("blocks");
        let trace = Trace::to_file(&file.0).unwrap();
        trace.speech(SpeechEvent::Queued, 1, "a");
        trace.speech(SpeechEvent::Queued, 41, "b");
        let text = std::fs::read_to_string(&file.0).unwrap();
        // Long after the last words, somebody pressed keys.
        let keys = |count| {
            (3..3 + count)
                .map(|seq| {
                    format!("{{\"seq\":{seq},\"t_ms\":5,\"event\":\"key\",\"key\":\"x\"}}\n")
                })
                .collect::<String>()
        };
        for count in [0, 1, 300, 330, 1000] {
            for more in 0..60 {
                let long = text.replace('b', &"b".repeat(more));
                std::fs::write(&file.0, long + &keys(count)).unwrap();
                let trace = Trace::to_file(&file.0).unwrap();
                let seq = trace.open.as_ref().unwrap().lock().unwrap().seq;
                assert_eq!((trace.last_id(), seq), (41, 2 + count), "{count} {more}");
            }
        }
    }

    #[test]
    fn a_line_cut_short_does_not_lead_to_a_number_twice() {
        let file = TempFile::new("cut");
        for (cut, seq, id) in [
            ("{\"seq\":1", 11, 9),
            (
                "{\"seq\":12,\"t_ms\":1,\"event\":\"queued\",\"id\":10",
                12,
                10,
            ),
        ] {
            let whole = "{\"seq\":11,\"t_ms\":1,\"event\":\"queued\",\"id\":9,\"text\":\"a\"}\n";
            std::fs::write(&file.0, format!("{whole}{cut}")).unwrap();
            let trace = Trace::to_file(&file.0).unwrap();
            assert_eq!(trace.last_id(), id);
            assert_eq!(trace.open.as_ref().unwrap().lock().unwrap().seq, seq);
        }
    }

    #[test]
    fn closes_an_old_file_to_others() {
        let file = TempFile::new("rights");
        std::fs::write(&file.0, "").unwrap();
        std::fs::set_permissions(&file.0, Permissions::from_mode(0o644)).unwrap();
        Trace::to_file(&file.0).unwrap();
        let mode = std::fs::metadata(&file.0).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn does_not_follow_a_link() {
        let (target, link) = (TempFile::new("target"), TempFile::new("link"));
        std::fs::write(&target.0, "").unwrap();
        std::os::unix::fs::symlink(&target.0, &link.0).unwrap();
        assert!(Trace::to_file(&link.0).is_err());
    }

    #[test]
    fn needs_a_folder_that_others_cannot_change() {
        let file = TempFile::new("folder");
        std::fs::set_permissions(file.folder(), Permissions::from_mode(0o770)).unwrap();
        assert!(Trace::to_file(&file.0).is_err());
    }

    #[test]
    fn does_not_wait_for_a_pipe_in_place_of_the_full_file() {
        let file = TempFile::new("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(set_aside(&file.0))
            .status();
        assert!(made.unwrap().success());
        assert_eq!(Trace::to_file(&file.0).unwrap().last_id(), 0);
    }

    #[test]
    fn stops_at_the_limit_if_the_full_file_cannot_be_set_aside() {
        let file = TempFile::new("limit");
        let trace = Trace::to_file(&file.0).unwrap();
        std::fs::create_dir_all(set_aside(&file.0).join("in the way")).unwrap();
        trace.speech(SpeechEvent::Queued, 1, &"a".repeat(FULL as usize));
        let size = std::fs::metadata(&file.0).unwrap().len();
        trace.key("down");
        assert_eq!(std::fs::metadata(&file.0).unwrap().len(), size);
        std::fs::remove_dir_all(set_aside(&file.0)).unwrap();
        trace.key("up");
        assert_eq!(file.lines(), [r#"{"seq":3,"event":"key","key":"up"}"#]);
    }

    #[test]
    fn sets_a_full_file_aside() {
        let file = TempFile::new("full");
        let trace = Trace::to_file(&file.0).unwrap();
        trace.speech(SpeechEvent::Queued, 7, &"a".repeat(FULL as usize));
        trace.key("down");
        assert_eq!(file.lines(), [r#"{"seq":2,"event":"key","key":"down"}"#]);
        assert!(std::fs::metadata(set_aside(&file.0)).unwrap().len() > FULL);
        drop(trace);
        // The id is only in the file that was set aside.
        assert_eq!(Trace::to_file(&file.0).unwrap().last_id(), 7);
    }

    #[test]
    fn keeps_odd_text_on_one_valid_line() {
        assert_eq!(quote("a\"b\\c\nd\u{1}é"), "\"a\\\"b\\\\c\\nd\\u0001é\"");
    }
}
