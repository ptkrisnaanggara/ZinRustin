//! Reading uuencoded files, which may hold several members.

use super::{feed, Sink};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::model::{Entry, Format, Info, Listing};
use crate::volumes::{self, Set};
use std::io::Read;
use std::sync::Arc;

fn begin(line: &str) -> Option<(u32, &str)> {
    let rest = line.strip_prefix("begin ")?;
    let (mode, name) = rest.split_once(' ')?;
    let mode = u32::from_str_radix(mode, 8).ok()?;
    (!name.trim().is_empty()).then(|| (mode & 0o777, name.trim()))
}

pub fn is_uue(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&head[..head.len().min(16384)]);
    let mut lines = text.lines().skip_while(|l| begin(l).is_none());
    lines.next().is_some() && lines.next().is_none_or(|l| decode_line(l).is_some())
}

fn decode_line(line: &str) -> Option<Vec<u8>> {
    let line = line.trim_end_matches(['\r', '\n']).as_bytes();
    let value = |b: u8| (0x20..=0x60).contains(&b).then_some((b - 0x20) & 63);
    let len = usize::from(value(*line.first()?)?);
    let mut out = Vec::with_capacity(len + 3);
    let mut chars = line[1..].iter();
    while out.len() < len {
        let mut group = [0u8; 4];
        for slot in &mut group {
            // Trailing spaces are often lost in transit.
            *slot = value(chars.next().copied().unwrap_or(b' '))?;
        }
        out.push(group[0] << 2 | group[1] >> 4);
        out.push(group[1] << 4 | group[2] >> 2);
        out.push(group[2] << 6 | group[3]);
    }
    out.truncate(len);
    Some(out)
}

type Member = (Entry, std::result::Result<Vec<u8>, String>);

fn members(set: &Set) -> Result<Vec<Member>> {
    let mut data = Vec::new();
    volumes::open(set)?.read_to_end(&mut data)?;
    let text = String::from_utf8_lossy(&data);
    let mut out: Vec<Member> = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((mode, name)) = begin(line) else {
            continue;
        };
        let mut data = Vec::new();
        let mut result = Err("no end line".to_string());
        for line in lines.by_ref() {
            if line.trim_end() == "end" {
                result = Ok(std::mem::take(&mut data));
                break;
            }
            if line.is_empty() {
                continue;
            }
            match decode_line(line) {
                Some(bytes) => data.extend(bytes),
                None => {
                    result = Err(format!("{name}: bad line"));
                    break;
                }
            }
        }
        let entry = Entry {
            index: out.len(),
            name: super::clean_name(&name.replace('\\', "/")),
            size: result.as_ref().map_or(0, |d| d.len() as u64),
            method: "UUE".into(),
            mode: Some(mode),
            host: "Unix",
            ..Entry::default()
        };
        out.push((entry, result));
    }
    Ok(out)
}

pub fn list(set: &Set) -> Result<Listing> {
    Ok(Listing {
        info: Info::new(Format::Uue),
        entries: members(set)?.into_iter().map(|m| m.0).collect(),
    })
}

pub fn read(set: &Set, sink: &mut dyn Sink, ctx: &Arc<Ctx>) -> Result<()> {
    for (entry, data) in members(set)? {
        let go_on = feed(sink, &entry, ctx, |out| {
            let data = data.map_err(Error::Corrupt)?;
            out.write_all(&data)?;
            ctx.advance(data.len() as u64)
        })?;
        if !go_on {
            break;
        }
    }
    Ok(())
}
