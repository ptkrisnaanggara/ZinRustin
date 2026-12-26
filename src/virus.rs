//! Checks an archive with the virus scanner installed on the computer.

use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::extract;
use crate::i18n::tr;
use crate::util::TempDir;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// Finds a program in `PATH`.
pub fn which(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
}

/// The scanner command to suggest; `%f` stands for the folder to scan.
pub fn detect() -> Option<String> {
    for (name, args) in [
        ("clamdscan", "--fdpass --multiscan %f"),
        ("clamscan", "-r -i %f"),
    ] {
        if let Some(path) = which(name) {
            return Some(format!("\"{}\" {args}", path.display()));
        }
    }
    let defender = Path::new(r"C:\Program Files\Windows Defender\MpCmdRun.exe");
    defender.is_file().then(|| {
        format!(
            "\"{}\" -Scan -ScanType 3 -DisableRemediation -File %f",
            defender.display()
        )
    })
}

/// Splits a command line at spaces outside double quotes.
pub fn split(command: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in command.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if out.last().is_some_and(|l| !l.is_empty()) {
                    out.push(String::new());
                }
            }
            c => out.last_mut().expect("never empty").push(c),
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

pub struct Verdict {
    pub clean: bool,
    pub output: String,
}

pub fn scan(
    archive: &Path,
    command: &str,
    password: Option<String>,
    ctx: &Arc<Ctx>,
) -> Result<Verdict> {
    let mut parts = split(command);
    if parts.is_empty() {
        return Err(Error::msg(tr(
            "Pemindai virus belum diatur. Isi di Pengaturan, tab Virus",
            "No virus scanner is set. Choose one in Settings, Virus tab",
        )));
    }
    let temp = TempDir::new(None)?;
    let mut options = extract::Options::new(temp.path());
    options.password = password;
    options.links = false;
    options.attributes = false;
    options.mark_of_web = false;
    options.keep_broken = true;
    extract::extract(archive, &options, ctx)?;
    ctx.stage(tr("Memindai virus", "Scanning for viruses"), 0);
    let folder = temp.path().to_string_lossy().into_owned();
    if !parts.iter().any(|p| p.contains("%f")) {
        parts.push("%f".into());
    }
    let program = parts.remove(0);
    let result = Command::new(&program)
        .args(parts.iter().map(|p| p.replace("%f", &folder)))
        .output()
        .map_err(|e| Error::msg(format!("{program}: {e}")))?;
    let mut output = String::from_utf8_lossy(&result.stdout).into_owned();
    output.push_str(&String::from_utf8_lossy(&result.stderr));
    // Names in the temporary folder mean nothing to the reader.
    let output = output.replace(&format!("{folder}{}", std::path::MAIN_SEPARATOR), "");
    match result.status.code() {
        Some(0) => Ok(Verdict {
            clean: true,
            output,
        }),
        // ClamAV: 1 is a find and 2 an error. Defender: 2 is a find.
        Some(2) if program.to_lowercase().contains("clam") => Err(Error::msg(output)),
        Some(_) => Ok(Verdict {
            clean: false,
            output,
        }),
        None => Err(Error::msg(output)),
    }
}
