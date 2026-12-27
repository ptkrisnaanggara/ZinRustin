//! Asks GitHub whether there is a newer version. Nothing is downloaded or
//! installed, and nothing about the computer is sent.

use crate::error::{Error, Result};
use crate::i18n::tr;
use std::process::{Command, Stdio};

/// How long an answer counts, in seconds.
pub const INTERVAL: i64 = 24 * 60 * 60;

/// The numbers of a version such as `1.2.3` or `v1.2.3`.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let mut next = || -> Option<u32> {
        let part = parts.next()?;
        let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok())?
    };
    let out = [next()?, next()?, next()?];
    parts.next().is_none().then_some(out)
}

pub fn is_newer(version: &str) -> bool {
    numbers(version) > numbers(crate::VERSION)
}

/// Whether it is time to ask again. A clock that was set back counts too.
pub fn is_due(last: i64, now: i64) -> bool {
    !(0..INTERVAL).contains(&(now - last))
}

/// The page of a version.
pub fn page(version: &str) -> String {
    format!("{}/releases/tag/v{version}", crate::HOMEPAGE)
}

fn parse(answer: &[u8]) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(answer).ok()?;
    // The version goes into an address later, so only numbers will do.
    let [a, b, c] = numbers(json.get("tag_name")?.as_str()?)?;
    Some(format!("{a}.{b}.{c}"))
}

fn commands() -> Vec<Command> {
    let address = format!(
        "{}/releases/latest",
        crate::HOMEPAGE.replace("https://github.com/", "https://api.github.com/repos/")
    );
    // Part of Windows and macOS. Named in full there, so that no program of
    // that name in another folder is started.
    let curl = if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        format!(r"{root}\System32\curl.exe")
    } else if cfg!(target_os = "macos") {
        "/usr/bin/curl".into()
    } else {
        "curl".into()
    };
    let mut first = Command::new(curl);
    first
        .args(["-fsSL", "--max-time", "15", "--proto", "=https"])
        .args(["-A", "ZinRustin", &address]);
    let mut out = vec![first];
    if cfg!(all(unix, not(target_os = "macos"))) {
        let mut second = Command::new("wget");
        second.args(["-qO-", "--timeout=15", "--tries=1", "-U", "ZinRustin"]);
        second.arg(&address);
        out.push(second);
    }
    out
}

/// The newest published version. Waits for the network.
pub fn latest() -> Result<String> {
    for mut command in commands() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = match command.stdin(Stdio::null()).output() {
            Ok(output) => output,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if !output.status.success() {
            let text = String::from_utf8_lossy(&output.stderr);
            return Err(Error::msg(format!(
                "{} {}",
                tr("GitHub tidak bisa dihubungi.", "GitHub cannot be reached."),
                text.trim()
            )));
        }
        return parse(&output.stdout).ok_or_else(|| {
            Error::msg(tr(
                "Jawaban GitHub tidak bisa dibaca.",
                "The answer from GitHub cannot be read.",
            ))
        });
    }
    Err(Error::msg(tr(
        "Untuk memeriksa versi baru perlu curl atau wget.",
        "Checking for a new version needs curl or wget.",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(numbers("v1.20.3"), Some([1, 20, 3]));
        for bad in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.3-rc1", "1.+2.3", "1..3"] {
            assert_eq!(numbers(bad), None, "{bad}");
        }
        assert!(numbers("0.10.0") > numbers("0.9.9"));
        assert!(is_newer("999.0.0"));
        assert!(!is_newer(crate::VERSION));
        assert!(!is_newer("0.0.1") && !is_newer("nonsense"));
    }

    #[test]
    fn answers() {
        assert_eq!(parse(br#"{"tag_name":"v0.3.0"}"#).as_deref(), Some("0.3.0"));
        for bad in [r#"{"tag_name":"v1.0.0/../x"}"#, "{}", "<html>", ""] {
            assert_eq!(parse(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn once_a_day() {
        assert!(is_due(0, 1_800_000_000));
        assert!(!is_due(1000, 1000 + INTERVAL - 1));
        assert!(is_due(1000, 1000 + INTERVAL));
        assert!(is_due(2000, 1000));
    }
}
