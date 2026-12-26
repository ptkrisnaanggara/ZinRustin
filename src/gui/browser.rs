//! What the file list shows: a folder on disk or a folder in an archive.

use crate::ctx;
use crate::extract;
use crate::i18n::tr;
use crate::model::{Entry, Listing};
use crate::settings::{self, Column, Settings};
use crate::util::{self, TempDir};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

#[derive(Clone, Debug, Default)]
pub struct Row {
    /// Full path: on disk, or inside the archive.
    pub key: String,
    pub name: String,
    pub is_dir: bool,
    pub is_archive: bool,
    pub is_link: bool,
    pub size: u64,
    pub packed: Option<u64>,
    pub modified: Option<i128>,
    pub attributes: String,
    pub crc: Option<u32>,
    pub method: String,
    pub encrypted: bool,
    /// The member of the archive; folders may have none.
    pub index: Option<usize>,
    pub parent: bool,
}

impl Row {
    pub fn kind(&self) -> String {
        if self.is_link {
            return tr("Tautan", "Link").into();
        }
        if self.is_dir {
            return "Folder".into();
        }
        match self.name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() && ext.len() <= 8 => {
                format!("File {}", ext.to_uppercase())
            }
            _ => "File".into(),
        }
    }
}

/// An archive that is open in the list.
pub struct Opened {
    pub path: PathBuf,
    pub listing: Arc<Listing>,
    pub password: Option<String>,
    /// The folder shown, without a slash at the end.
    pub inner: String,
    pub changed: Option<SystemTime>,
    /// Holds a copy taken out of another archive.
    pub temp: Option<TempDir>,
}

pub fn stamp(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn in_folder(folder: &Path, settings: &Settings) -> std::io::Result<Vec<Row>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(folder)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let Ok(own) = entry.metadata() else {
            continue;
        };
        let is_link = own.file_type().is_symlink();
        // Where a link leads decides whether it can be entered.
        let meta = if is_link {
            fs::metadata(&path).unwrap_or(own)
        } else {
            own
        };
        #[cfg(windows)]
        let hidden = util::windows_attrs(&meta).is_some_and(|a| a & 2 != 0);
        #[cfg(not(windows))]
        let hidden = name.starts_with('.');
        if hidden && !settings.show_hidden {
            continue;
        }
        let shape = Entry {
            is_dir: meta.is_dir(),
            mode: util::unix_mode(&meta),
            attrs: util::windows_attrs(&meta),
            ..Entry::default()
        };
        out.push(Row {
            key: path.to_string_lossy().into_owned(),
            is_archive: !meta.is_dir() && settings::is_archive_name(&path),
            is_dir: meta.is_dir(),
            is_link,
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta.modified().ok().map(util::nanos),
            attributes: shape.attr_text(),
            name,
            ..Row::default()
        });
    }
    Ok(out)
}

fn row(entry: &Entry, name: &str) -> Row {
    Row {
        key: entry.name.clone(),
        name: name.to_string(),
        is_dir: entry.is_dir,
        is_archive: !entry.is_dir && settings::is_archive_name(Path::new(&entry.name)),
        is_link: entry.link.is_some(),
        size: entry.size,
        packed: entry.packed,
        modified: entry.times.modified,
        attributes: entry.attr_text(),
        crc: entry.crc,
        method: entry.method.clone(),
        encrypted: entry.encrypted,
        index: Some(entry.index),
        parent: false,
    }
}

pub fn in_archive(listing: &Listing, inner: &str, flat: bool) -> Vec<Row> {
    let prefix = if inner.is_empty() {
        String::new()
    } else {
        format!("{inner}/")
    };
    let mut out: Vec<Row> = Vec::new();
    let mut folders = std::collections::HashMap::new();
    for entry in &listing.entries {
        let Some(rest) = entry.name.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        if flat {
            if !entry.is_dir {
                out.push(row(entry, rest));
            }
            continue;
        }
        // Absolute names begin with a slash; keep it with the first folder.
        let from = usize::from(rest.starts_with('/'));
        let folder = match rest[from..].find('/') {
            Some(end) => &rest[..from + end],
            None if entry.is_dir => rest,
            None => {
                out.push(row(entry, rest));
                continue;
            }
        };
        let at = *folders.entry(folder.to_string()).or_insert_with(|| {
            out.push(Row {
                key: format!("{prefix}{folder}"),
                name: folder.to_string(),
                is_dir: true,
                attributes: ".D...".into(),
                ..Row::default()
            });
            out.len() - 1
        });
        let shown = &mut out[at];
        if folder.len() == rest.len() {
            let (size, packed) = (shown.size, shown.packed);
            *shown = row(entry, rest);
            (shown.size, shown.packed) = (size, packed);
        } else {
            // A folder counts what is in it.
            shown.size += entry.size;
            if let Some(packed) = entry.packed {
                shown.packed = Some(shown.packed.unwrap_or(0) + packed);
            }
        }
    }
    out
}

pub fn sort(rows: &mut [Row], settings: &Settings) {
    let by = settings.sort;
    rows.sort_by(|a, b| {
        let order = match by {
            Column::Name => util::natural(&a.name, &b.name),
            Column::Size => a.size.cmp(&b.size),
            Column::Packed => a.packed.cmp(&b.packed),
            Column::Kind => a.kind().cmp(&b.kind()),
            Column::Modified => a.modified.cmp(&b.modified),
            Column::Attributes => a.attributes.cmp(&b.attributes),
            Column::Crc => a.crc.cmp(&b.crc),
            Column::Method => a.method.cmp(&b.method),
        };
        let order = if settings.descending {
            order.reverse()
        } else {
            order
        };
        // The way up, folders, then perhaps archives stay in front.
        b.parent
            .cmp(&a.parent)
            .then(b.is_dir.cmp(&a.is_dir))
            .then(if settings.archives_first {
                b.is_archive.cmp(&a.is_archive)
            } else {
                std::cmp::Ordering::Equal
            })
            .then(order)
            .then_with(|| util::natural(&a.name, &b.name))
    });
}

/// Members behind the chosen rows, with everything inside chosen folders.
pub fn members(listing: &Listing, rows: &[Row], selected: &HashSet<String>) -> HashSet<usize> {
    let mut out = HashSet::new();
    let mut folders = Vec::new();
    for row in rows
        .iter()
        .filter(|r| selected.contains(&r.key) && !r.parent)
    {
        out.extend(row.index);
        if row.is_dir {
            folders.push(format!("{}/", row.key));
        }
    }
    if !folders.is_empty() {
        out.extend(
            listing
                .entries
                .iter()
                .filter(|e| folders.iter().any(|f| e.name.starts_with(f.as_str())))
                .map(|e| e.index),
        );
    }
    out
}

/// The name proposed for a new archive of these files.
pub fn propose(paths: &[PathBuf], folder: &Path, ext: &str) -> String {
    let stem = match paths {
        [one] if one.is_dir() => ctx::display(one),
        [one] => extract::stem(one),
        _ => {
            let name = ctx::display(folder);
            if folder.parent().is_none() {
                "archive".into()
            } else {
                name
            }
        }
    };
    format!("{stem}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Format, Info};

    fn listing(names: &[&str]) -> Listing {
        let entries = names
            .iter()
            .enumerate()
            .map(|(index, name)| Entry {
                index,
                name: name.trim_end_matches('/').to_string(),
                is_dir: name.ends_with('/'),
                size: 10,
                ..Entry::default()
            })
            .collect();
        Listing {
            info: Info::new(Format::Zip),
            entries,
        }
    }

    #[test]
    fn folders_come_from_names() {
        let l = listing(&["a/b/x", "a/", "a/y", "z", "/abs/q", "ab/k"]);
        let names = |inner: &str, flat| {
            let mut rows = in_archive(&l, inner, flat);
            sort(&mut rows, &Settings::default());
            rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names("", false), ["/abs", "a", "ab", "z"]);
        assert_eq!(names("a", false), ["b", "y"]);
        assert_eq!(names("/abs", false), ["q"]);
        assert_eq!(names("a", true), ["b/x", "y"]);
        let rows = in_archive(&l, "", false);
        let chosen = HashSet::from(["a".to_string()]);
        assert_eq!(members(&l, &rows, &chosen), HashSet::from([0, 1, 2]));
        assert_eq!(rows.iter().find(|r| r.name == "a").unwrap().size, 20);
    }
}
