//! Times, sizes, names and files.

use crate::error::{Error, Result};
use crate::i18n::tr;
use crate::model::Times;
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const NANOS: i128 = 1_000_000_000;

pub fn nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

pub fn now() -> i128 {
    nanos(SystemTime::now())
}

pub fn local(time: i128) -> Option<DateTime<Local>> {
    let secs = i64::try_from(time.div_euclid(NANOS)).ok()?;
    Local
        .timestamp_opt(secs, time.rem_euclid(NANOS) as u32)
        .single()
}

pub fn format_time(time: Option<i128>) -> String {
    time.and_then(local)
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// A calendar time of the local clock.
pub fn from_local(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<i128> {
    let naive = chrono::NaiveDate::from_ymd_opt(y, mo, d)?.and_hms_opt(h, mi, s.min(59))?;
    let time = Local.from_local_datetime(&naive);
    // Skipped by a clock change: take the hour after it.
    let time = time.earliest().or_else(|| {
        Local
            .from_local_datetime(&(naive + chrono::Duration::hours(1)))
            .earliest()
    })?;
    Some(i128::from(time.timestamp()) * NANOS)
}

pub fn from_dos(value: u32) -> Option<i128> {
    let (date, time) = (value >> 16, value & 0xffff);
    from_local(
        1980 + (date >> 9) as i32,
        date >> 5 & 15,
        date & 31,
        time >> 11,
        time >> 5 & 63,
        (time & 31) * 2,
    )
}

pub fn to_dos(time: i128) -> Option<(u16, u8, u8, u8, u8, u8)> {
    let t = local(time)?;
    let year = u16::try_from(t.year()).ok()?;
    (1980..=2107).contains(&year).then(|| {
        (
            year,
            t.month() as u8,
            t.day() as u8,
            t.hour() as u8,
            t.minute() as u8,
            t.second() as u8,
        )
    })
}

const FILETIME_EPOCH: i128 = 11_644_473_600;
pub fn from_filetime(value: u64) -> Option<i128> {
    (value != 0).then(|| i128::from(value) * 100 - FILETIME_EPOCH * NANOS)
}
pub fn to_filetime(time: i128) -> u64 {
    u64::try_from((time + FILETIME_EPOCH * NANOS) / 100).unwrap_or(0)
}

pub fn times_of(meta: &Metadata) -> Times {
    Times {
        modified: meta.modified().ok().map(nanos),
        created: meta.created().ok().map(nanos),
        accessed: meta.accessed().ok().map(nanos),
    }
}

pub fn set_times(path: &Path, times: &Times) -> std::io::Result<()> {
    let convert = |t: i128| {
        let nanos = std::time::Duration::from_nanos(t.unsigned_abs().min(u64::MAX.into()) as u64);
        if t < 0 {
            UNIX_EPOCH.checked_sub(nanos)
        } else {
            UNIX_EPOCH.checked_add(nanos)
        }
    };
    let mut new = fs::FileTimes::new();
    let mut any = false;
    if let Some(time) = times.modified.and_then(convert) {
        new = new.set_modified(time);
        any = true;
    }
    if let Some(time) = times.accessed.and_then(convert) {
        new = new.set_accessed(time);
        any = true;
    }
    #[cfg(any(windows, target_os = "macos"))]
    if let Some(time) = times.created.and_then(convert) {
        #[cfg(target_os = "macos")]
        use std::os::macos::fs::FileTimesExt;
        #[cfg(windows)]
        use std::os::windows::fs::FileTimesExt;
        new = new.set_created(time);
        any = true;
    }
    if any {
        fs::set_times(path, new)?;
    }
    Ok(())
}

pub fn unix_mode(meta: &Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

pub fn windows_attrs(meta: &Metadata) -> Option<u32> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Some(meta.file_attributes() & 0x37)
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        None
    }
}

/// `1.234.567` or `1,234,567`, by the language.
pub fn group(value: u64) -> String {
    let digits = value.to_string();
    let mark = if crate::i18n::is_indonesian() {
        '.'
    } else {
        ','
    };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(c);
    }
    out
}

pub fn human(value: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    let text = if unit == 0 || size >= 100.0 {
        format!("{size:.0} {}", UNITS[unit])
    } else {
        format!("{size:.1} {}", UNITS[unit])
    };
    if crate::i18n::is_indonesian() {
        text.replace('.', ",")
    } else {
        text
    }
}

/// Reads `10m`, `700 MB`, `1.5g`, `4096`. As in WinRAR a capital unit letter
/// on its own (`10M`) counts in thousands, and `b` is bytes.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim().replace(',', ".");
    let split = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let number: f64 = text[..split].parse().ok()?;
    let unit = text[split..].trim();
    let factor: f64 = match unit {
        "" | "b" | "B" => 1.0,
        "K" => 1e3,
        "M" => 1e6,
        "G" => 1e9,
        "T" => 1e12,
        _ => match unit.to_lowercase().as_str() {
            "k" | "kb" | "kib" => 1024.0,
            "m" | "mb" | "mib" => 1048576.0,
            "g" | "gb" | "gib" => 1073741824.0,
            "t" | "tb" | "tib" => 1099511627776.0,
            _ => return None,
        },
    };
    let value = number * factor;
    (value >= 0.0 && value < u64::MAX as f64).then_some(value as u64)
}

pub fn duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// `file2` before `file10`, without regard to case.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        digits.push(c);
                    }
                    digits.trim_start_matches('0').to_string()
                };
                let (x, y) = (take(&mut a), take(&mut b));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if order != Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// A free name next to `path`: `name(1).ext`, `name(2).ext`.
pub fn free_name(path: &Path) -> PathBuf {
    if fs::symlink_metadata(path).is_err() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (1u32..)
        .map(|n| path.with_file_name(format!("{stem}({n}){ext}")))
        .find(|p| fs::symlink_metadata(p).is_err())
        .expect("some number is free")
}

/// Appends to the file name, whatever its extension.
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// A private directory that is removed with everything in it when dropped.
pub struct TempDir(PathBuf);
impl TempDir {
    pub fn new(parent: Option<&Path>) -> Result<TempDir> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let parent = parent.map_or_else(std::env::temp_dir, Path::to_path_buf);
        for _ in 0..1000 {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let stamp = now() as u64 % 1_000_000_007;
            let path = parent.join(format!("zin-{}-{n}-{stamp:x}", std::process::id()));
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            match builder.create(&path) {
                Ok(()) => return Ok(TempDir(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::msg(tr(
            "Folder sementara tidak bisa dibuat",
            "Cannot create a temporary folder",
        )))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    /// Leaves the directory in place.
    pub fn keep(mut self) -> PathBuf {
        std::mem::take(&mut self.0)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Moves a finished file over its destination, across file systems if needed.
pub fn replace(from: &Path, to: &Path) -> Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to)?;
    fs::remove_file(from)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub enum Deletion {
    #[default]
    Permanent,
    Trash,
    /// Overwrites the data before removing the file.
    Wipe,
}

pub fn delete(path: &Path, how: Deletion) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    match how {
        Deletion::Trash => trash::delete(path).map_err(|e| Error::msg(e.to_string())),
        Deletion::Wipe if meta.is_file() => {
            use std::io::Write;
            let mut file = fs::OpenOptions::new().write(true).open(path)?;
            let zeros = vec![0; 1 << 16];
            let mut left = meta.len();
            while left > 0 {
                let n = left.min(zeros.len() as u64);
                file.write_all(&zeros[..n as usize])?;
                left -= n;
            }
            file.sync_all()?;
            drop(file);
            Ok(fs::remove_file(path)?)
        }
        Deletion::Wipe if meta.is_dir() => {
            for child in fs::read_dir(path)? {
                delete(&child?.path(), how)?;
            }
            Ok(fs::remove_dir(path)?)
        }
        _ if meta.is_dir() => Ok(fs::remove_dir_all(path)?),
        _ => Ok(fs::remove_file(path)?),
    }
}

/// Opens a file, folder or address with the program the system uses for it.
pub fn open_external(target: impl AsRef<std::ffi::OsStr>) -> Result<()> {
    let target = target.as_ref();
    #[cfg(windows)]
    let mut command = {
        // `start` would read special characters; explorer takes the name as is.
        let mut c = std::process::Command::new("explorer.exe");
        c.arg(target);
        c
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = std::process::Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut command = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(target);
        c
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("10m"), Some(10 << 20));
        assert_eq!(parse_size("10M"), Some(10_000_000));
        assert_eq!(parse_size("1.5 GB"), Some(3 << 29));
        assert_eq!(parse_size("4096"), Some(4096));
        assert_eq!(parse_size("x"), None);
        assert_eq!(parse_size(""), None);
    }

    #[test]
    fn natural_order() {
        let mut names = vec!["f10", "F2", "f1", "f02a", "e"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["e", "f1", "F2", "f02a", "f10"]);
    }

    #[test]
    fn filetime_and_dos_round_trip() {
        let t = 1_700_000_000 * NANOS;
        assert_eq!(from_filetime(to_filetime(t)), Some(t));
        let (y, mo, d, h, mi, s) = to_dos(t).unwrap();
        let dos = (u32::from(y) - 1980) << 25
            | u32::from(mo) << 21
            | u32::from(d) << 16
            | u32::from(h) << 11
            | u32::from(mi) << 5
            | u32::from(s) / 2;
        assert_eq!(from_dos(dos), Some(t));
    }
}
