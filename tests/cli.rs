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

#[test]
fn checksums() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("d")).unwrap();
    fs::write(dir.join("d/a b.txt"), "abc").unwrap();
    fs::write(dir.join("c.txt"), "").unwrap();
    let out = zin(dir, &["h", "d/a b.txt", "c.txt"]);
    let text = String::from_utf8(out.stdout).unwrap();
    let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(text.lines().next(), Some(&*format!("{abc}  d/a b.txt")));
    assert_eq!((out.status.code(), text.lines().count()), (Some(0), 2));

    fs::write(dir.join("SUMS"), &text).unwrap();
    let code = |args: &[&str]| zin(dir, args).status.code();
    assert_eq!(code(&["hc", "SUMS"]), Some(0));
    assert_eq!(code(&["hc", "d/a b.txt", &abc.to_uppercase()]), Some(0));
    assert_eq!(code(&["hc", "c.txt", abc]), Some(3));
    assert_ne!(code(&["hc", "c.txt", "123"]), Some(0));
    fs::write(dir.join("c.txt"), "changed").unwrap();
    let out = zin(dir, &["hc", "SUMS"]);
    assert_eq!(out.status.code(), Some(3));
    let error = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(error.contains("c.txt: does not match"), "{error}");
    fs::remove_file(dir.join("c.txt")).unwrap();
    assert_eq!(code(&["hc", "SUMS"]), Some(3));

    let out = zin(dir, &["h=md5", "d/*.txt", "missing"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.starts_with("900150983cd24fb0d6963f7d28e17f72  d"));
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(code(&["h=nonsense", "SUMS"]), Some(7));
}

#[test]
fn a_mask_that_matches_nothing_is_not_a_success() {
    let temp = tempfile::tempdir().unwrap();
    for args in [
        ["t", "none*.zip"],
        ["x", "none*.zip"],
        ["l", "none*.zip"],
        ["h", "none*.zip"],
    ] {
        let out = zin(temp.path(), &args);
        assert_eq!(out.status.code(), Some(10), "{args:?}");
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(error.contains("No files match"), "{args:?}: {error}");
    }
}
