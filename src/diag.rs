//! A short log on the device of what loading and playing did: when a song
//! does not start, it can be read afterwards. The settings open it
//! ("Protokoll", with a button to copy it); on the iPhone it is also a file in
//! the Files app (On My iPhone → klang → klang-log.txt).
//!
//! Lines carry the time in UTC, like the server's logs. Song titles and ids
//! go in, never credentials: URLs lose their query (the Subsonic token).

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

/// Lines kept in memory (and read back from the file at start).
const KEEP: usize = 600;
/// The file starts over (the old one kept beside) past this size.
const FILE_MAX: u64 = 512 * 1024;

struct Log {
    lines: VecDeque<String>,
    path: Option<PathBuf>,
    file: Option<std::fs::File>,
    written: u64,
}

static LOG: Mutex<Log> = Mutex::new(Log { lines: VecDeque::new(), path: None, file: None, written: 0 });

/// Where the log file goes: the iPhone's Documents (shared with the Files
/// app, nothing else of klang is there), elsewhere beside the settings.
pub fn default_path(data_dir: Option<PathBuf>) -> Option<PathBuf> {
    if cfg!(target_os = "ios") {
        return dirs::document_dir().map(|dir| dir.join("klang-log.txt"));
    }
    data_dir.or_else(dirs::data_dir).map(|dir| dir.join("klang").join("klang.log"))
}

/// Keep the log in `path` from now on; what is there already shows too.
pub fn open(path: PathBuf) {
    let earlier: Vec<String> = std::fs::read_to_string(&path)
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
    let written = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let mut log = LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut lines: VecDeque<String> = earlier.into_iter().rev().take(KEEP).rev().collect();
    lines.extend(log.lines.drain(..));
    while lines.len() > KEEP {
        lines.pop_front();
    }
    log.lines = lines;
    log.file = file;
    log.path = Some(path);
    log.written = written;
}

/// One line: what happened, in a few words.
pub fn note(message: impl AsRef<str>) {
    let line = format!("{} {}", stamp(), clean(message.as_ref()));
    #[cfg(debug_assertions)]
    if std::env::var_os("KLANG_DIAG").is_some() {
        eprintln!("{line}");
    }
    let mut log = LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if log.written > FILE_MAX {
        if let Some(path) = log.path.clone() {
            let _ = std::fs::rename(&path, path.with_extension("old.txt"));
            log.file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
            log.written = 0;
        }
    }
    if let Some(file) = log.file.as_mut() {
        if writeln!(file, "{line}").is_ok() {
            log.written += line.len() as u64 + 1;
        }
    }
    log.lines.push_back(line);
    if log.lines.len() > KEEP {
        log.lines.pop_front();
    }
}

/// The lines, oldest first.
pub fn lines() -> Vec<String> {
    LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).lines.iter().cloned().collect()
}

/// The log file, if there is one (the desktop shows where it is).
#[cfg_attr(target_os = "ios", allow(dead_code))]
pub fn path() -> Option<PathBuf> {
    LOG.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).path.clone()
}

/// A URL's query (`?u=…&t=…&s=…`, the Subsonic login) cut out of `text`.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (before, url) = rest.split_at(start);
        out.push_str(before);
        let end = url.find(|c: char| c.is_whitespace() || c == ')' || c == '"').unwrap_or(url.len());
        let (url, after) = url.split_at(end);
        out.push_str(url.split('?').next().unwrap_or(url));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The short form of a song id, enough to find it in the server's log.
pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// "2026-12-18 16:21:33.937Z".
fn stamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let seconds = now.as_secs() as i64;
    let (year, month, day) = civil(seconds.div_euclid(86_400));
    let of_day = seconds.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}Z",
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60,
        now.subsec_millis()
    )
}

/// Year, month, day of a count of days since 1970 (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_lose_their_login_and_days_are_right() {
        let error = "stream: error sending request for url (https://music.example.org/rest/stream.view?u=julia&t=abc&s=12&id=5qm)";
        assert_eq!(clean(error), "stream: error sending request for url (https://music.example.org/rest/stream.view)");
        assert_eq!(clean("no url here"), "no url here");
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_805), (2026, 12, 18));
    }
}
