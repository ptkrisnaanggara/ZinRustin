//! What every archive format is described with.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// A stream compressor, on its own or around a TAR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Comp {
    None,
    Gz,
    Bz2,
    Xz,
    Zst,
    Lz,
    Lzma,
    Lz4,
    Br,
    Z,
}

impl Comp {
    pub const ALL: [Comp; 10] = [
        Comp::None,
        Comp::Gz,
        Comp::Bz2,
        Comp::Xz,
        Comp::Zst,
        Comp::Lz,
        Comp::Lzma,
        Comp::Lz4,
        Comp::Br,
        Comp::Z,
    ];
    pub fn ext(self) -> &'static str {
        match self {
            Comp::None => "",
            Comp::Gz => "gz",
            Comp::Bz2 => "bz2",
            Comp::Xz => "xz",
            Comp::Zst => "zst",
            Comp::Lz => "lz",
            Comp::Lzma => "lzma",
            Comp::Lz4 => "lz4",
            Comp::Br => "br",
            Comp::Z => "Z",
        }
    }
    pub fn can_write(self) -> bool {
        self != Comp::Z
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Rar,
    Zip,
    SevenZ,
    Tar(Comp),
    /// One compressed file, such as `notes.txt.gz`.
    Single(Comp),
    Iso,
    Uue,
    /// Read-only formats: ARJ, LHA, CAB, ACE, ARC, ZOO and the like.
    Legacy(unarc_rs::unified::ArchiveFormat),
}

impl Format {
    /// The formats that can be created, in the order dialogs list them.
    pub const WRITABLE: [Format; 9] = [
        Format::Rar,
        Format::Zip,
        Format::SevenZ,
        Format::Tar(Comp::None),
        Format::Tar(Comp::Gz),
        Format::Tar(Comp::Bz2),
        Format::Tar(Comp::Xz),
        Format::Tar(Comp::Zst),
        Format::Tar(Comp::Lz),
    ];

    pub fn name(self) -> String {
        match self {
            Format::Rar => "RAR".into(),
            Format::Zip => "ZIP".into(),
            Format::SevenZ => "7z".into(),
            Format::Tar(Comp::None) => "TAR".into(),
            Format::Tar(c) => format!("TAR.{}", c.ext().to_uppercase()),
            Format::Single(c) => c.ext().to_uppercase(),
            Format::Iso => "ISO".into(),
            Format::Uue => "UUE".into(),
            Format::Legacy(f) => f.name().to_string(),
        }
    }

    pub fn ext(self) -> String {
        match self {
            Format::Rar => "rar".into(),
            Format::Zip => "zip".into(),
            Format::SevenZ => "7z".into(),
            Format::Tar(Comp::None) => "tar".into(),
            Format::Tar(c) => format!("tar.{}", c.ext()),
            Format::Single(c) => c.ext().into(),
            Format::Iso => "iso".into(),
            Format::Uue => "uue".into(),
            Format::Legacy(f) => f.extension().to_string(),
        }
    }

    /// Whether members can be added, deleted and renamed.
    pub fn can_modify(self) -> bool {
        matches!(self, Format::Rar | Format::Zip | Format::SevenZ)
            || matches!(self, Format::Tar(c) if c.can_write())
    }
    pub fn has_comment(self) -> bool {
        matches!(self, Format::Rar | Format::Zip)
    }
    pub fn has_password(self) -> bool {
        matches!(self, Format::Rar | Format::Zip | Format::SevenZ)
    }
    pub fn can_hide_names(self) -> bool {
        matches!(self, Format::Rar | Format::SevenZ)
    }
    pub fn has_solid(self) -> bool {
        matches!(self, Format::Rar | Format::SevenZ)
    }

    /// The format a name asks for when creating an archive.
    pub fn from_name(path: &Path) -> Option<Format> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        // Volumes name the format before their number.
        let name = match name.rsplit_once('.') {
            Some((stem, n)) if n.len() >= 3 && n.bytes().all(|b| b.is_ascii_digit()) => stem.into(),
            _ => name,
        };
        for comp in Comp::ALL {
            if comp != Comp::None && name.ends_with(&format!(".tar.{}", comp.ext().to_lowercase()))
            {
                return Some(Format::Tar(comp));
            }
        }
        let ext = name.rsplit_once('.')?.1;
        Some(match ext {
            "rar" | "cbr" => Format::Rar,
            "zip" | "zipx" | "jar" | "cbz" | "apk" | "epub" | "docx" | "xlsx" | "pptx" | "odt"
            | "ods" | "odp" | "war" | "xpi" | "whl" => Format::Zip,
            "7z" | "cb7" => Format::SevenZ,
            "tar" | "cbt" => Format::Tar(Comp::None),
            "tgz" | "taz" => Format::Tar(Comp::Gz),
            "tbz" | "tbz2" => Format::Tar(Comp::Bz2),
            "txz" => Format::Tar(Comp::Xz),
            "tzst" => Format::Tar(Comp::Zst),
            "tlz" => Format::Tar(Comp::Lz),
            "gz" => Format::Single(Comp::Gz),
            "bz2" => Format::Single(Comp::Bz2),
            "xz" => Format::Single(Comp::Xz),
            "zst" => Format::Single(Comp::Zst),
            "lz" => Format::Single(Comp::Lz),
            "lzma" => Format::Single(Comp::Lzma),
            "lz4" => Format::Single(Comp::Lz4),
            "br" => Format::Single(Comp::Br),
            "z" => Format::Single(Comp::Z),
            "iso" => Format::Iso,
            "uue" | "uu" => Format::Uue,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Symlink(String),
    /// The same data as an earlier member of the archive.
    Hard(String),
    Copy(String),
}

/// Times in nanoseconds since 1970, UTC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    pub modified: Option<i128>,
    pub created: Option<i128>,
    pub accessed: Option<i128>,
}

#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// Position in the archive, which identifies the member.
    pub index: usize,
    /// Path with `/` between the parts and none at the end.
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// `None` where the format packs members together.
    pub packed: Option<u64>,
    pub times: Times,
    pub crc: Option<u32>,
    pub method: String,
    pub encrypted: bool,
    /// Unix permission bits.
    pub mode: Option<u32>,
    /// Windows attributes.
    pub attrs: Option<u32>,
    pub link: Option<Link>,
    pub host: &'static str,
    pub comment: Option<String>,
}

impl Entry {
    pub fn file_name(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
    pub fn attr_text(&self) -> String {
        if let Some(mode) = self.mode {
            let kind = match (&self.link, self.is_dir) {
                (Some(Link::Symlink(_)), _) => 'l',
                (_, true) => 'd',
                _ => '-',
            };
            let mut out = String::from(kind);
            for shift in [6, 3, 0] {
                let bits = mode >> shift;
                out.push(if bits & 4 != 0 { 'r' } else { '-' });
                out.push(if bits & 2 != 0 { 'w' } else { '-' });
                out.push(if bits & 1 != 0 { 'x' } else { '-' });
            }
            return out;
        }
        let attrs = self.attrs.unwrap_or(if self.is_dir { 0x10 } else { 0x20 });
        [
            (0x10, 'D'),
            (0x01, 'R'),
            (0x02, 'H'),
            (0x04, 'S'),
            (0x20, 'A'),
        ]
        .iter()
        .map(|(bit, c)| if attrs & bit != 0 { *c } else { '.' })
        .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Info {
    pub format: Format,
    /// Format detail, such as `RAR 5.0`.
    pub version: String,
    pub comment: Option<String>,
    pub solid: bool,
    pub locked: bool,
    pub encrypted: bool,
    pub names_encrypted: bool,
    pub recovery: Option<u64>,
    pub volumes: usize,
    pub sfx: bool,
    /// Size of all volumes.
    pub archive_size: u64,
}

impl Info {
    pub fn new(format: Format) -> Self {
        Info {
            format,
            version: format.name(),
            comment: None,
            solid: false,
            locked: false,
            encrypted: false,
            names_encrypted: false,
            recovery: None,
            volumes: 1,
            sfx: false,
            archive_size: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Listing {
    pub info: Info,
    pub entries: Vec<Entry>,
}

impl Listing {
    pub fn total_size(&self) -> u64 {
        self.entries.iter().map(|e| e.size).sum()
    }
    /// Per cent of the original size, as WinRAR shows it.
    pub fn ratio(&self) -> Option<u64> {
        let total = self.total_size();
        (total > 0).then(|| self.info.archive_size.saturating_mul(100) / total)
    }
}
