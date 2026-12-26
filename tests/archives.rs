//! Round trips through the library, on every system.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;
use zinrustin::create::{self, Input, Method, UpdateMode};
use zinrustin::ctx::{Ctx, Silent};
use zinrustin::extract::{self, Overwrite, Paths};
use zinrustin::model::Format;
use zinrustin::{formats, modify, recovery, repair, sfx, volumes, Error};

type Tree = BTreeMap<String, Option<Vec<u8>>>;

fn ctx() -> Arc<Ctx> {
    Arc::new(Ctx::new(Box::new(Silent)))
}

fn noise(len: usize, mut seed: u32) -> Vec<u8> {
    (0..len)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect()
}

/// A temporary folder with `src` full of files.
fn sample() -> (TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let src = temp.path().join("src");
    fs::create_dir_all(src.join("sub/deep")).unwrap();
    fs::create_dir_all(src.join("empty")).unwrap();
    let text: String = (0..20_000).map(|i| format!("line {i}\n")).collect();
    fs::write(src.join("text.txt"), text).unwrap();
    fs::write(src.join("zero"), b"").unwrap();
    fs::write(src.join("noise.bin"), noise(150_000, 7)).unwrap();
    fs::write(src.join("sub/data ünï.dat"), b"unicode name").unwrap();
    fs::write(src.join("sub/deep/x.txt"), b"deep").unwrap();
    (temp, src)
}

fn tree(root: &Path) -> Tree {
    fn walk(root: &Path, dir: &Path, out: &mut Tree) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap();
            let name = name.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                out.insert(name, None);
                walk(root, &path, out);
            } else {
                out.insert(name, Some(fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Tree::new();
    walk(root, root, &mut out);
    out
}

fn options(format: &str) -> create::Options {
    create::Options {
        format: format.into(),
        ..Default::default()
    }
}

fn unpack(
    archive: &Path,
    dest: &Path,
    password: Option<&str>,
) -> zinrustin::Result<extract::Summary> {
    let mut o = extract::Options::new(dest);
    o.overwrite = Overwrite::All;
    o.password = password.map(Into::into);
    extract::extract(archive, &o, &ctx())
}

fn round(format: &str, o: create::Options) {
    let (temp, src) = sample();
    let archive = temp.path().join(format!("a.{format}"));
    create::create(&archive, &[Input::new(&src)], &o, &ctx())
        .unwrap_or_else(|e| panic!("{format}: {e}"));
    let first = volumes::discover(&archive).parts.first().cloned();
    let first = if archive.exists() {
        archive
    } else {
        // Volumes are named after the archive.
        first.filter(|p| p.exists()).unwrap_or_else(|| {
            let mut all: Vec<PathBuf> = fs::read_dir(temp.path())
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.is_file())
                .collect();
            all.sort();
            all.remove(0)
        })
    };
    let password = o.password.as_deref();
    let out = temp.path().join("out");
    let done = unpack(&first, &out, password).unwrap_or_else(|e| panic!("{format}: {e}"));
    assert_eq!(done.failed, 0, "{format}");
    assert_eq!(tree(&out.join("src")), tree(&src), "{format}");
    if password.is_some() {
        let wrong = unpack(&first, &temp.path().join("w"), Some("wrong"));
        assert!(
            matches!(wrong, Err(Error::Password(_))) || wrong.is_ok_and(|s| s.failed > 0),
            "{format}: a wrong password must not pass"
        );
    }
}

#[test]
fn every_writable_format() {
    for f in Format::WRITABLE {
        round(&f.ext(), options(&f.ext()));
    }
}

#[test]
fn methods_and_levels() {
    for level in [0, 1, 5] {
        for format in ["rar", "zip", "7z"] {
            round(
                format,
                create::Options {
                    level,
                    ..options(format)
                },
            );
        }
    }
    for method in [
        Method::Deflate,
        Method::Bzip2,
        Method::Lzma,
        Method::Zstd,
        Method::Ppmd,
    ] {
        for format in ["zip", "7z"] {
            round(
                format,
                create::Options {
                    method,
                    ..options(format)
                },
            );
        }
    }
}

#[test]
fn passwords() {
    for format in ["rar", "zip", "7z"] {
        for encrypt_names in [false, true] {
            if encrypt_names && format == "zip" {
                continue;
            }
            round(
                format,
                create::Options {
                    password: Some("sandi ünï".into()),
                    encrypt_names,
                    ..options(format)
                },
            );
        }
    }
    round(
        "zip",
        create::Options {
            password: Some("abc".into()),
            zip_crypto: true,
            ..options("zip")
        },
    );
}

#[test]
fn hidden_names_need_the_password() {
    let (temp, src) = sample();
    for format in ["rar", "7z"] {
        let archive = temp.path().join(format!("h.{format}"));
        let o = create::Options {
            password: Some("p".into()),
            encrypt_names: true,
            ..options(format)
        };
        create::create(&archive, &[Input::new(&src)], &o, &ctx()).unwrap();
        assert!(matches!(
            formats::list(&archive, None),
            Err(Error::Password(_))
        ));
        assert!(formats::list(&archive, Some("p")).is_ok());
        let raw = fs::read(&archive).unwrap();
        assert!(!raw.windows(9).any(|w| w == b"noise.bin"));
    }
}

#[test]
fn solid_and_recovery_and_volumes() {
    round(
        "rar",
        create::Options {
            solid: true,
            recovery_percent: 5,
            ..options("rar")
        },
    );
    round(
        "7z",
        create::Options {
            solid: true,
            ..options("7z")
        },
    );
    for format in ["rar", "zip", "7z", "tar.gz"] {
        round(
            format,
            create::Options {
                volume_size: Some(60_000),
                ..options(format)
            },
        );
    }
}

#[test]
fn a_lost_volume_comes_back() {
    let (temp, src) = sample();
    let o = create::Options {
        volume_size: Some(50_000),
        recovery_volumes: 1,
        ..options("rar")
    };
    create::create(&temp.path().join("v.rar"), &[Input::new(&src)], &o, &ctx()).unwrap();
    let second = temp.path().join("v.part2.rar");
    let before = fs::read(&second).unwrap();
    assert!(before.len() <= 50_000);
    fs::remove_file(&second).unwrap();
    let first = temp.path().join("v.part1.rar");
    recovery::restore_volumes(&first, &ctx()).unwrap();
    assert_eq!(fs::read(&second).unwrap(), before);
}

#[test]
fn damage_is_found_and_repaired() {
    let (temp, src) = sample();
    for format in ["rar", "zip"] {
        let archive = temp.path().join(format!("d.{format}"));
        let o = create::Options {
            recovery_percent: 10,
            ..options(format)
        };
        create::create(&archive, &[Input::new(&src)], &o, &ctx()).unwrap();
        let mut data = fs::read(&archive).unwrap();
        let mid = data.len() / 2;
        data[mid..mid + 200].fill(0xAA);
        fs::write(&archive, data).unwrap();
        let tested = extract::test(&archive, &extract::Options::new(""), &ctx());
        assert!(tested.is_err() || tested.unwrap().failed > 0, "{format}");
        match repair::repair(&archive, temp.path(), &ctx()).unwrap() {
            repair::Outcome::Fixed(files) => {
                let out = temp.path().join(format!("out-{format}"));
                assert_eq!(unpack(&files[0], &out, None).unwrap().failed, 0);
                assert_eq!(tree(&out.join("src")), tree(&src));
            }
            other => panic!("{format}: {}", repair::describe(&other)),
        }
    }
}

#[test]
fn delete_rename_comment_lock() {
    let (temp, src) = sample();
    for format in ["rar", "zip", "7z", "tar"] {
        let archive = temp.path().join(format!("m.{format}"));
        create::create(&archive, &[Input::new(&src)], &options(format), &ctx()).unwrap();
        let listing = formats::list(&archive, None).unwrap();
        let gone: HashSet<usize> = listing
            .entries
            .iter()
            .filter(|e| e.name == "src/sub")
            .map(|e| e.index)
            .collect();
        assert_eq!(gone.len(), 1, "{format}");
        assert_eq!(
            modify::delete(&archive, &gone, None, &ctx()).unwrap(),
            4,
            "{format}"
        );
        let pair = ("src/text.txt".to_string(), "src/baru.txt".to_string());
        assert_eq!(modify::rename(&archive, &[pair], None, &ctx()).unwrap(), 1);
        let out = temp.path().join(format!("mo-{format}"));
        assert_eq!(unpack(&archive, &out, None).unwrap().failed, 0);
        let mut expected = tree(&src);
        expected.retain(|k, _| !k.starts_with("sub"));
        let text = expected.remove("text.txt").unwrap();
        expected.insert("baru.txt".into(), text);
        assert_eq!(tree(&out.join("src")), expected, "{format}");
    }
    for format in ["rar", "zip"] {
        let archive = temp.path().join(format!("m.{format}"));
        modify::set_comment(&archive, "halo ünï", None, &ctx()).unwrap();
        let listing = formats::list(&archive, None).unwrap();
        assert_eq!(listing.info.comment.as_deref(), Some("halo ünï"));
    }
    let archive = temp.path().join("m.rar");
    modify::lock(&archive, None, &ctx()).unwrap();
    let all: HashSet<usize> = [0].into();
    assert!(matches!(
        modify::delete(&archive, &all, None, &ctx()),
        Err(Error::Locked)
    ));
}

#[test]
fn update_modes() {
    let (temp, src) = sample();
    for format in ["rar", "zip", "7z"] {
        let archive = temp.path().join(format!("u.{format}"));
        let run = |update| {
            let o = create::Options {
                update,
                ..options(format)
            };
            create::create(&archive, &[Input::new(&src)], &o, &ctx()).unwrap();
            let list = formats::list(&archive, None).unwrap();
            list.entries
                .iter()
                .filter(|e| !e.is_dir)
                .map(|e| e.name.clone())
                .collect::<HashSet<_>>()
        };
        assert_eq!(run(UpdateMode::AddReplace).len(), 5);
        fs::write(src.join("new"), b"new").unwrap();
        assert!(!run(UpdateMode::Freshen).contains("src/new"), "{format}");
        assert!(run(UpdateMode::AddUpdate).contains("src/new"), "{format}");
        fs::remove_file(src.join("new")).unwrap();
        assert!(
            !run(UpdateMode::Synchronize).contains("src/new"),
            "{format}"
        );
    }
}

#[test]
fn conversion() {
    let (temp, src) = sample();
    let from = temp.path().join("c.7z");
    create::create(&from, &[Input::new(&src)], &options("7z"), &ctx()).unwrap();
    for format in ["rar", "zip", "tar.zst"] {
        let to = temp.path().join(format!("c.{format}"));
        modify::convert(&from, &to, &options(format), None, &ctx()).unwrap();
        let out = temp.path().join(format!("co-{format}"));
        unpack(&to, &out, None).unwrap();
        assert_eq!(tree(&out.join("src")), tree(&src), "{format}");
    }
}

/// Names that lead out of the destination stay inside it.
#[test]
fn no_way_out() {
    let temp = tempfile::tempdir().unwrap();
    let archive = temp.path().join("evil.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    for name in [
        "../../up.txt",
        "/abs.txt",
        "..\\back.txt",
        "C:\\drive.txt",
        "a/../../b.txt",
        "ok.txt",
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, b"x").unwrap();
    }
    zip.finish().unwrap();
    let out = temp.path().join("one/two/out");
    let _ = unpack(&archive, &out, None);
    assert!(out.join("ok.txt").exists());
    for entry in fs::read_dir(temp.path()).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(name == "one" || name == "evil.zip", "{name:?} escaped");
    }
    assert_eq!(fs::read_dir(temp.path().join("one")).unwrap().count(), 1);
    assert_eq!(
        fs::read_dir(temp.path().join("one/two")).unwrap().count(),
        1
    );
}

#[test]
fn old_rar_versions() {
    let temp = tempfile::tempdir().unwrap();
    let data = noise(4000, 3).repeat(4);
    for version in [
        rars::ArchiveVersion::Rar20,
        rars::ArchiveVersion::Rar29,
        rars::ArchiveVersion::Rar40,
    ] {
        let mut builder = rars::Builder::new(version);
        builder
            .add_bytes(b"dir/old.bin".to_vec(), data.clone(), None, None)
            .unwrap();
        let archive = temp.path().join(format!("{version:?}.rar"));
        fs::write(&archive, builder.to_bytes().unwrap()).unwrap();
        let out = temp.path().join(format!("{version:?}"));
        assert_eq!(unpack(&archive, &out, None).unwrap().failed, 0);
        assert_eq!(
            fs::read(out.join("dir/old.bin")).unwrap(),
            data,
            "{version:?}"
        );
    }
}

#[test]
fn garbage_never_panics() {
    let (temp, src) = sample();
    for format in ["rar", "zip", "7z", "tar.gz"] {
        let archive = temp.path().join(format!("g.{format}"));
        create::create(&archive, &[Input::new(&src)], &options(format), &ctx()).unwrap();
        let good = fs::read(&archive).unwrap();
        for round in 0..8u32 {
            let mut bad = good.clone();
            for (i, at) in noise(40, round + 1).chunks(4).enumerate() {
                let at = u32::from_le_bytes([at[0], at[1], at[2], at[3]]) as usize % bad.len();
                bad[at] ^= 1 << (i % 8);
            }
            if round % 2 == 1 {
                bad.truncate(bad.len() * 2 / 3);
            }
            fs::write(&archive, &bad).unwrap();
            let _ = formats::list(&archive, None);
            let _ = extract::test(&archive, &extract::Options::new(""), &ctx());
        }
    }
}

#[test]
fn self_extracting() {
    let (temp, src) = sample();
    let module = PathBuf::from(env!("CARGO_BIN_EXE_zin"));
    for format in ["rar", "zip", "7z"] {
        let archive = temp.path().join(format!("s.{format}"));
        create::create(&archive, &[Input::new(&src)], &options(format), &ctx()).unwrap();
        let program = temp
            .path()
            .join(format!("s-{format}{}", std::env::consts::EXE_SUFFIX));
        let dest = temp.path().join(format!("so-{format}"));
        let config = sfx::Config {
            dest: dest.display().to_string(),
            silent: true,
            ..Default::default()
        };
        sfx::make(&archive, &module, &config, &program, &ctx()).unwrap();
        let status = std::process::Command::new(&program)
            .current_dir(temp.path())
            .stdin(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{format}");
        assert_eq!(tree(&dest.join("src")), tree(&src), "{format}");
        // It is still an archive.
        assert!(formats::list(&program, None).unwrap().info.sfx);
    }
}

#[test]
fn paths_and_filters() {
    let (temp, src) = sample();
    let archive = temp.path().join("p.rar");
    let o = create::Options {
        exclude: vec!["*.bin".into()],
        ..options("rar")
    };
    create::create(&archive, &[Input::new(&src)], &o, &ctx()).unwrap();
    let mut e = extract::Options::new(temp.path().join("flat"));
    e.paths = Paths::None;
    e.include = vec!["*.txt".into()];
    extract::extract(&archive, &e, &ctx()).unwrap();
    let names: Vec<String> = tree(&temp.path().join("flat")).into_keys().collect();
    assert_eq!(names, ["text.txt", "x.txt"]);
}
