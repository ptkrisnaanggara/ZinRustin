//! Checksums of files, and lists of them as `sha256sum` writes.

use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::i18n::tr;
use sha2::digest::DynDigest;
use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Crc32,
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Crc32,
        Kind::Md5,
        Kind::Sha1,
        Kind::Sha256,
        Kind::Sha512,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Crc32 => "CRC32",
            Kind::Md5 => "MD5",
            Kind::Sha1 => "SHA-1",
            Kind::Sha256 => "SHA-256",
            Kind::Sha512 => "SHA-512",
        }
    }

    /// By name, however it is written: `sha256`, `SHA-256`.
    pub fn from_name(name: &str) -> Option<Kind> {
        let plain = |s: &str| s.replace(['-', '_'], "").to_lowercase();
        Kind::ALL
            .into_iter()
            .find(|k| plain(k.name()) == plain(name))
    }

    /// The only one whose checksums look like this.
    pub fn of(checksum: &str) -> Option<Kind> {
        if !checksum.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        match checksum.len() {
            8 => Some(Kind::Crc32),
            32 => Some(Kind::Md5),
            40 => Some(Kind::Sha1),
            64 => Some(Kind::Sha256),
            128 => Some(Kind::Sha512),
            _ => None,
        }
    }
}

enum Hasher {
    Crc(crc32fast::Hasher),
    Digest(Box<dyn DynDigest>),
}

impl Hasher {
    fn new(kind: Kind) -> Hasher {
        match kind {
            Kind::Crc32 => Hasher::Crc(crc32fast::Hasher::new()),
            Kind::Md5 => Hasher::Digest(Box::<md5::Md5>::default()),
            Kind::Sha1 => Hasher::Digest(Box::<sha1::Sha1>::default()),
            Kind::Sha256 => Hasher::Digest(Box::<sha2::Sha256>::default()),
            Kind::Sha512 => Hasher::Digest(Box::<sha2::Sha512>::default()),
        }
    }
    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Crc(h) => h.update(data),
            Hasher::Digest(h) => h.update(data),
        }
    }
    fn finish(self) -> String {
        match self {
            Hasher::Crc(h) => format!("{:08x}", h.finalize()),
            Hasher::Digest(h) => h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        }
    }
}

/// The checksums of a file, all from reading it once.
pub fn file(path: &Path, kinds: &[Kind], ctx: &Ctx) -> Result<Vec<String>> {
    if path.is_dir() {
        return Err(Error::msg(tr("ini sebuah folder", "this is a folder")));
    }
    let mut file = File::open(path)?;
    ctx.file(&crate::ctx::display(path), file.metadata()?.len());
    let mut hashers: Vec<Hasher> = kinds.iter().map(|k| Hasher::new(*k)).collect();
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        for h in &mut hashers {
            h.update(&buf[..n]);
        }
        ctx.advance(n as u64)?;
    }
    Ok(hashers.into_iter().map(Hasher::finish).collect())
}

/// A line of a list, as `sha256sum` writes it.
pub fn line(checksum: &str, name: &str) -> String {
    if cfg!(windows) {
        return format!("{checksum}  {}", name.replace('\\', "/"));
    }
    if name.contains(['\\', '\n']) {
        let name = name.replace('\\', "\\\\").replace('\n', "\\n");
        return format!("\\{checksum}  {name}");
    }
    format!("{checksum}  {name}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub kind: Kind,
    pub checksum: String,
    pub name: String,
}

fn parse_line(line: &str) -> Option<Listed> {
    // As the BSD tools write: SHA256 (name) = checksum
    if let Some((head, checksum)) = line.rsplit_once(") = ") {
        if let Some((kind, name)) = head.split_once(" (") {
            let kind = Kind::from_name(kind)?;
            return (Kind::of(checksum) == Some(kind)).then(|| Listed {
                kind,
                checksum: checksum.to_lowercase(),
                name: name.to_string(),
            });
        }
    }
    let (escaped, line) = match line.strip_prefix('\\') {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let (checksum, name) = line.split_once(' ')?;
    let name = name.strip_prefix([' ', '*']).unwrap_or(name);
    if name.is_empty() {
        return None;
    }
    let mut plain = String::new();
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        plain.push(match c {
            '\\' if escaped => match chars.next()? {
                'n' => '\n',
                c => c,
            },
            c => c,
        });
    }
    Some(Listed {
        kind: Kind::of(checksum)?,
        checksum: checksum.to_lowercase(),
        name: plain,
    })
}

/// Reads a list of checksums; `None` when the text is something else.
pub fn parse(text: &str) -> Option<Vec<Listed>> {
    let lines = text.trim_start_matches('\u{feff}').lines();
    let list = lines
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty() && !l.starts_with(['#', ';']))
        .map(parse_line)
        .collect::<Option<Vec<_>>>()?;
    (!list.is_empty()).then_some(list)
}

/// Reads a file as a list of checksums, if it is one.
pub fn read_list(path: &Path) -> Option<Vec<Listed>> {
    const LIMIT: u64 = 4 << 20;
    let small = path
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT);
    let text = small.then(|| std::fs::read_to_string(path).ok())??;
    parse(&text)
}

/// Checks the files of a list, which lie beside it. Reports the name of each
/// and what is wrong with it. Returns how many are wrong.
pub fn verify(list: &Path, ctx: &Ctx, report: &mut dyn FnMut(&str, Option<String>)) -> Result<u64> {
    let items = read_list(list).ok_or_else(|| {
        Error::msg(tr(
            "File ini bukan daftar checksum",
            "This file is not a list of checksums",
        ))
    })?;
    let folder = list.parent().unwrap_or(Path::new(""));
    let size = |i: &Listed| folder.join(&i.name).metadata().map_or(0, |m| m.len());
    ctx.stage(
        tr("Memeriksa checksum", "Checking checksums"),
        items.iter().map(size).sum(),
    );
    let mut wrong = 0;
    for item in &items {
        let problem = match file(&folder.join(&item.name), &[item.kind], ctx) {
            Ok(found) if found[0] == item.checksum => None,
            Ok(_) => Some(tr("tidak cocok", "does not match").to_string()),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => Some(e.to_string()),
        };
        wrong += u64::from(problem.is_some());
        report(&item.name, problem);
    }
    Ok(wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_checksums() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("abc");
        std::fs::write(&path, "abc").unwrap();
        let found = file(&path, &Kind::ALL, &Ctx::default()).unwrap();
        assert_eq!(
            found,
            [
                "352441c2",
                "900150983cd24fb0d6963f7d28e17f72",
                "a9993e364706816aba3e25717850c26c9cd0d89d",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
                 2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            ]
        );
        for (kind, checksum) in Kind::ALL.into_iter().zip(&found) {
            assert_eq!(Kind::of(checksum), Some(kind));
        }
        assert!(file(temp.path(), &Kind::ALL, &Ctx::default()).is_err());
    }

    #[test]
    fn lists() {
        let md5 = "900150983cd24fb0d6963f7d28e17f72";
        let text =
            format!("\u{feff}# made today\r\n{md5}  a b.txt\r\n{md5} *c\n\nMD5 (d (1)) = {md5}\n");
        let names: Vec<String> = parse(&text).unwrap().into_iter().map(|l| l.name).collect();
        assert_eq!(names, ["a b.txt", "c", "d (1)"]);
        assert_eq!(parse(&format!("{md5}  a\nhello world")), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse(&format!("SHA256 (a) = {md5}")), None);
        if !cfg!(windows) {
            for name in ["plain", "back\\slash", "new\nline\\n"] {
                assert_eq!(parse(&line(md5, name)).unwrap()[0].name, name);
            }
        }
    }
}
