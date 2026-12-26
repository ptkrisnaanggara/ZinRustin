//! Lists of files as text, HTML, CSV or JSON.

use crate::i18n::tr;
use crate::model::Listing;
use crate::util;
use std::fmt::Write;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Html,
    Csv,
    Json,
}

impl Kind {
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Text => "txt",
            Kind::Html => "html",
            Kind::Csv => "csv",
            Kind::Json => "json",
        }
    }
    pub fn from_name(path: &Path) -> Kind {
        match path.extension().and_then(|e| e.to_str()) {
            Some("html" | "htm") => Kind::Html,
            Some("csv") => Kind::Csv,
            Some("json") => Kind::Json,
            _ => Kind::Text,
        }
    }
}

fn html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn csv(text: &str) -> String {
    // A leading = + - @ would be run as a formula by spreadsheets.
    let text = if text.starts_with(['=', '+', '-', '@', '\t']) {
        format!("'{text}")
    } else {
        text.to_string()
    };
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

pub fn generate(archive: &Path, listing: &Listing, kind: Kind) -> String {
    let title = crate::ctx::display(archive);
    let total = listing.total_size();
    let files = listing.entries.iter().filter(|e| !e.is_dir).count();
    let mut out = String::new();
    let columns = [
        tr("Nama", "Name"),
        tr("Ukuran", "Size"),
        tr("Terkompres", "Packed"),
        tr("Diubah", "Modified"),
        tr("Atribut", "Attributes"),
        "CRC32",
        tr("Metode", "Method"),
    ];
    let rows = listing.entries.iter().map(|e| {
        [
            if e.is_dir {
                format!("{}/", e.name)
            } else {
                e.name.clone()
            },
            if e.is_dir {
                String::new()
            } else {
                util::group(e.size)
            },
            e.packed
                .filter(|_| !e.is_dir)
                .map(util::group)
                .unwrap_or_default(),
            util::format_time(e.times.modified),
            e.attr_text(),
            e.crc.map(|c| format!("{c:08X}")).unwrap_or_default(),
            e.method.clone(),
        ]
    });
    let summary = format!(
        "{} {}, {} {}, {} {}",
        util::group(files as u64),
        tr("file", "files"),
        util::group(total),
        tr("byte asli", "bytes original"),
        util::group(listing.info.archive_size),
        tr("byte arsip", "bytes archive"),
    );
    // Writing to a string cannot fail.
    match kind {
        Kind::Text => {
            let _ = writeln!(out, "{title} ({})\n{summary}\n", listing.info.version);
            for r in rows {
                let _ = writeln!(
                    out,
                    "{:>15} {:>15} {:16} {:10} {:8} {}",
                    r[1], r[2], r[3], r[4], r[5], r[0]
                );
            }
        }
        Kind::Csv => {
            let _ = writeln!(out, "{}", columns.map(csv).join(","));
            for (e, mut r) in listing.entries.iter().zip(rows) {
                r[1] = e.size.to_string();
                r[2] = e.packed.map(|p| p.to_string()).unwrap_or_default();
                let _ = writeln!(out, "{}", r.map(|c| csv(&c)).join(","));
            }
        }
        Kind::Json => {
            let files: Vec<_> = listing
                .entries
                .iter()
                .map(|e| {
                    serde_json::json!({
                        "name": e.name, "directory": e.is_dir, "size": e.size,
                        "packed": e.packed,
                        "modified": e.times.modified.map(|t| (t / util::NANOS) as i64),
                        "crc32": e.crc.map(|c| format!("{c:08X}")),
                        "method": e.method, "encrypted": e.encrypted,
                    })
                })
                .collect();
            let value = serde_json::json!({
                "archive": title, "format": listing.info.version, "solid": listing.info.solid,
                "encrypted": listing.info.encrypted, "volumes": listing.info.volumes,
                "size": total, "packed": listing.info.archive_size, "files": files,
            });
            out = serde_json::to_string_pretty(&value).unwrap_or_default();
        }
        Kind::Html => {
            let _ = write!(
                out,
                "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{0}</title><style>\
                 body{{font:14px system-ui,sans-serif;margin:2em}}table{{border-collapse:collapse}}\
                 td,th{{border-bottom:1px solid #ddd;padding:4px 10px;text-align:left}}\
                 td:nth-child(2),td:nth-child(3){{text-align:right}}</style></head><body>\
                 <h1>{0}</h1><p>{1}<br>{2}</p><table><tr>",
                html(&title),
                html(&listing.info.version),
                html(&summary)
            );
            for c in columns {
                let _ = write!(out, "<th>{}</th>", html(c));
            }
            out.push_str("</tr>\n");
            for r in rows {
                out.push_str("<tr>");
                for c in r {
                    let _ = write!(out, "<td>{}</td>", html(&c));
                }
                out.push_str("</tr>\n");
            }
            out.push_str("</table></body></html>\n");
        }
    }
    out
}
