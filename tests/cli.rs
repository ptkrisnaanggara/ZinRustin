//! The `zin` program as users run it.

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn zin(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zin"))
        .args(args)
        .current_dir(dir)
        .env("ZINRUSTIN_LANG", "en")
        .env("ZINRUSTIN_CONFIG", dir.join("config"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn commands_and_exit_codes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("d")).unwrap();
    fs::write(dir.join("d/a.txt"), "alpha").unwrap();
    fs::write(dir.join("d/b.txt"), "beta needle").unwrap();
    for name in ["t.rar", "t.zip", "t.7z"] {
        let ok = |args: &[&str]| {
            let out = zin(dir, args);
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{args:?}\n{text}\n{error}");
            text
        };
        ok(&["a", "-psecret", name, "d"]);
        assert!(ok(&["lb", name]).contains("a.txt"));
        ok(&["t", "-psecret", name]);
        assert_eq!(
            zin(dir, &["t", "-pwrong", name]).status.code(),
            Some(11),
            "{name}"
        );
        assert_eq!(
            ok(&["p", "-inul", "-psecret", name, "d/a.txt"]).trim(),
            "alpha"
        );
        let out = format!("out-{name}/");
        ok(&["x", "-psecret", name, &out]);
        assert_eq!(
            fs::read_to_string(dir.join(&out).join("d/b.txt")).unwrap(),
            "beta needle"
        );
        ok(&["d", "-psecret", name, "d/a.txt"]);
        assert!(!ok(&["lb", name]).contains("a.txt"));
    }
    assert_eq!(zin(dir, &["t", "missing.rar"]).status.code(), Some(6));
    assert!(!zin(dir, &["nonsense"]).status.success());
}
