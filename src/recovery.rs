//! Reed-Solomon recovery data: `.rev` volumes in the RAR 5 layout, and
//! `.zrr` files that protect a single archive of any format.

use crate::ctx::{self, Ctx};
use crate::error::{Error, Result};
use crate::i18n::tr;
use crate::util;
use crate::volumes::{self, Kind};
use rars::recovery::rar5::{encode_parity_shards, reconstruct_data_shards};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const REV_MAGIC: &[u8; 8] = b"Rar!\x1aRev";
const ZRR_MAGIC: &[u8; 8] = b"ZinRR1\0\0";
/// Bytes of each shard worked on at a time.
const STRIPE: u64 = 1 << 16;

/// Part of a file that takes the place of a shard; past its end it is zero.
struct Shard {
    file: File,
    start: u64,
    len: u64,
}
impl Shard {
    fn read(&mut self, offset: u64, want: usize) -> Result<Vec<u8>> {
        let mut out = vec![0; want];
        let there = self.len.saturating_sub(offset).min(want as u64) as usize;
        if there > 0 {
            self.file.seek(SeekFrom::Start(self.start + offset))?;
            self.file.read_exact(&mut out[..there])?;
        }
        Ok(out)
    }
    fn crc(&mut self, shard: u64, padded: bool, ctx: &Ctx) -> Result<u32> {
        let mut hash = crc32fast::Hasher::new();
        let end = if padded { shard } else { self.len };
        let mut at = 0;
        while at < end {
            let n = (end - at).min(STRIPE);
            hash.update(&self.read(at, n as usize)?);
            at += n;
            ctx.advance(n)?;
        }
        Ok(hash.finalize())
    }
}

fn rs(e: impl std::fmt::Display) -> Error {
    Error::corrupt(e.to_string())
}

/// Computes `count` parity shards and hands them out stripe by stripe.
fn encode(
    data: &mut [Shard],
    count: usize,
    shard: u64,
    ctx: &Ctx,
    mut write: impl FnMut(usize, u64, &[u8]) -> Result<()>,
) -> Result<()> {
    let workers = crate::formats::stream::threads(0).min(8);
    let mut at = 0;
    while at < shard {
        // Stripes are independent, so several are computed side by side.
        let mut jobs = Vec::new();
        for _ in 0..workers {
            if at >= shard {
                break;
            }
            let n = (shard - at).min(STRIPE);
            let stripes = data
                .iter_mut()
                .map(|s| s.read(at, n as usize))
                .collect::<Result<Vec<_>>>()?;
            jobs.push((at, stripes));
            at += n;
        }
        let done: Vec<_> = std::thread::scope(|scope| {
            let running: Vec<_> = jobs
                .iter()
                .map(|(_, stripes)| {
                    scope.spawn(move || {
                        let refs: Vec<&[u8]> = stripes.iter().map(Vec::as_slice).collect();
                        encode_parity_shards(&refs, count)
                    })
                })
                .collect();
            running.into_iter().map(|r| r.join()).collect()
        });
        for ((offset, stripes), parity) in jobs.iter().zip(done) {
            let parity = parity
                .map_err(|_| Error::msg("parity thread failed"))?
                .map_err(rs)?;
            for (row, bytes) in parity.iter().enumerate() {
                write(row, *offset, bytes)?;
            }
            ctx.advance(stripes.iter().map(|s| s.len() as u64).sum())?;
        }
    }
    Ok(())
}

/// Rebuilds the missing shards (`None`) from parity rows.
fn rebuild(
    data: &mut [Option<Shard>],
    parity: &mut [(usize, Shard)],
    shard: u64,
    ctx: &Ctx,
    mut write: impl FnMut(usize, u64, &[u8]) -> Result<()>,
) -> Result<()> {
    let missing: Vec<usize> = (0..data.len()).filter(|i| data[*i].is_none()).collect();
    if missing.len() > parity.len() {
        return Err(Error::corrupt(format!(
            "{} ({} > {})",
            tr(
                "kerusakan melebihi data pemulihan",
                "there is more damage than recovery data"
            ),
            missing.len(),
            parity.len()
        )));
    }
    let mut at = 0;
    while at < shard {
        let n = (shard - at).min(STRIPE) as usize;
        let stripes = data
            .iter_mut()
            .map(|s| s.as_mut().map(|s| s.read(at, n)).transpose())
            .collect::<Result<Vec<_>>>()?;
        let rows = parity
            .iter_mut()
            .take(missing.len())
            .map(|(row, s)| Ok((*row, s.read(at, n)?)))
            .collect::<Result<Vec<_>>>()?;
        let data_refs: Vec<Option<&[u8]>> = stripes.iter().map(|s| s.as_deref()).collect();
        let row_refs: Vec<(usize, &[u8])> = rows.iter().map(|(r, d)| (*r, &d[..])).collect();
        let fixed = reconstruct_data_shards(&data_refs, &row_refs).map_err(rs)?;
        for index in &missing {
            write(*index, at, &fixed[*index])?;
        }
        at += n as u64;
        ctx.advance(n as u64 * data.len() as u64)?;
    }
    Ok(())
}

pub fn sidecar_name(archive: &Path) -> PathBuf {
    util::with_suffix(archive, ".zrr")
}

/// Writes `archive.zrr`, which can repair up to `percent` of the archive.
pub fn create_sidecar(archive: &Path, percent: u32, ctx: &Arc<Ctx>) -> Result<PathBuf> {
    let size = fs::metadata(archive)?.len();
    if size == 0 {
        return Err(Error::msg(tr("Arsip kosong", "The archive is empty")));
    }
    let count = size.div_ceil(1024).clamp(1, 200);
    let shard = size.div_ceil(count).next_multiple_of(2);
    let count = size.div_ceil(shard) as usize;
    let rows = (count * percent.clamp(1, 1000) as usize)
        .div_ceil(100)
        .max(1);
    ctx.stage(
        tr("Membuat data pemulihan", "Creating recovery data"),
        shard * count as u64 * 2,
    );
    let mut data = Vec::new();
    for i in 0..count as u64 {
        let start = i * shard;
        data.push(Shard {
            file: File::open(archive)?,
            start,
            len: (size - start).min(shard),
        });
    }
    let mut head = Vec::new();
    head.extend(ZRR_MAGIC);
    head.extend(size.to_le_bytes());
    head.extend(shard.to_le_bytes());
    head.extend((count as u32).to_le_bytes());
    head.extend((rows as u32).to_le_bytes());
    for s in &mut data {
        head.extend(s.crc(shard, true, ctx)?.to_le_bytes());
    }
    let head_len = (head.len() + rows * 4 + 4) as u64;
    let out = sidecar_name(archive);
    let temp = util::with_suffix(&out, ".tmp");
    let result = (|| {
        let mut file = File::create(&temp)?;
        let mut sums = vec![crc32fast::Hasher::new(); rows];
        encode(&mut data, rows, shard, ctx, |row, at, bytes| {
            sums[row].update(bytes);
            file.seek(SeekFrom::Start(head_len + row as u64 * shard + at))?;
            Ok(file.write_all(bytes)?)
        })?;
        for sum in sums {
            head.extend(sum.finalize().to_le_bytes());
        }
        head.extend(crc32fast::hash(&head).to_le_bytes());
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&head)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    util::replace(&temp, &out)?;
    Ok(out)
}

/// Repairs `archive` with its `.zrr` file into `out`. Returns the number of
/// damaged pieces, zero meaning that nothing was wrong and nothing written.
pub fn repair_sidecar(archive: &Path, out: &Path, ctx: &Arc<Ctx>) -> Result<usize> {
    let name = sidecar_name(archive);
    let mut file = File::open(&name)?;
    let bad = || Error::corrupt(ctx::display(&name));
    let mut head = vec![0; 32];
    file.read_exact(&mut head)?;
    if &head[..8] != ZRR_MAGIC {
        return Err(bad());
    }
    let word = |d: &[u8], at: usize| u32::from_le_bytes(d[at..at + 4].try_into().expect("four"));
    let long = |d: &[u8], at: usize| u64::from_le_bytes(d[at..at + 8].try_into().expect("eight"));
    let (size, shard) = (long(&head, 8), long(&head, 16));
    let (count, rows) = (word(&head, 24) as usize, word(&head, 28) as usize);
    if count == 0
        || count > 1000
        || rows > 20_000
        || shard == 0
        || shard % 2 != 0
        || size.div_ceil(shard) != count as u64
    {
        return Err(bad());
    }
    let mut rest = vec![0; (count + rows + 1) * 4];
    file.read_exact(&mut rest)?;
    head.extend(&rest);
    if crc32fast::hash(&head[..head.len() - 4]) != word(&head, head.len() - 4) {
        return Err(bad());
    }
    let head_len = head.len() as u64;
    ctx.stage(
        tr("Memperbaiki", "Repairing"),
        shard * (count * 2 + rows) as u64,
    );
    let there = fs::metadata(archive)?.len();
    let mut data = Vec::new();
    for i in 0..count {
        let start = i as u64 * shard;
        let len = (size - start).min(shard);
        let mut s = Shard {
            file: File::open(archive)?,
            start,
            len,
        };
        let intact = start + len <= there && s.crc(shard, true, ctx)? == word(&head, 32 + i * 4);
        data.push(intact.then_some(s));
    }
    let damaged = data.iter().filter(|d| d.is_none()).count();
    if damaged == 0 && there == size {
        return Ok(0);
    }
    let mut parity = Vec::new();
    for row in 0..rows {
        let mut s = Shard {
            file: File::open(&name)?,
            start: head_len + row as u64 * shard,
            len: shard,
        };
        if s.crc(shard, true, ctx)
            .is_ok_and(|c| c == word(&head, 32 + (count + row) * 4))
        {
            parity.push((row, s));
        }
    }
    let mut to = File::create(out)?;
    // Everything that is intact first, then the pieces that were rebuilt.
    std::io::copy(&mut File::open(archive)?.take(size), &mut to)?;
    let result = rebuild(&mut data, &mut parity, shard, ctx, |index, at, bytes| {
        let start = index as u64 * shard + at;
        let n = size.saturating_sub(start).min(bytes.len() as u64) as usize;
        to.seek(SeekFrom::Start(start))?;
        Ok(to.write_all(&bytes[..n])?)
    })
    .and_then(|()| Ok(to.set_len(size)?));
    if let Err(e) = result {
        drop(to);
        let _ = fs::remove_file(out);
        return Err(e);
    }
    Ok(damaged.max(1))
}

/// Writes `count` recovery volumes for a volume set. Any `count` missing or
/// damaged volumes can be rebuilt from them.
pub fn create_volumes(parts: &[PathBuf], count: usize, ctx: &Arc<Ctx>) -> Result<Vec<PathBuf>> {
    if parts.len() < 2 {
        return Err(Error::msg(tr(
            "Volume pemulihan hanya untuk arsip multivolume",
            "Recovery volumes need a multi-volume archive",
        )));
    }
    let count = count.clamp(1, parts.len() * 10);
    if parts.len() + count > 65_535 {
        return Err(Error::msg(tr("Volume terlalu banyak", "Too many volumes")));
    }
    let mut data = Vec::new();
    for path in parts {
        let len = fs::metadata(path)?.len();
        data.push(Shard {
            file: File::open(path)?,
            start: 0,
            len,
        });
    }
    let shard = data
        .iter()
        .map(|s| s.len)
        .max()
        .unwrap_or(0)
        .next_multiple_of(2);
    ctx.stage(
        tr("Membuat volume pemulihan", "Creating recovery volumes"),
        shard * parts.len() as u64 * 2,
    );
    let mut table = Vec::new();
    for s in &mut data {
        table.extend(s.len.to_le_bytes());
        table.extend(s.crc(shard, false, ctx)?.to_le_bytes());
    }
    let (stem, _) = pattern(&parts[0]);
    let width = count.to_string().len();
    let names: Vec<PathBuf> = (1..=count)
        .map(|n| parts[0].with_file_name(format!("{stem}.part{n:0width$}.rev")))
        .collect();
    let head_size = 11 + table.len() as u32;
    let start = 16 + u64::from(head_size);
    let result = (|| {
        let mut files = names
            .iter()
            .map(File::create)
            .collect::<std::io::Result<Vec<_>>>()?;
        let mut sums = vec![crc32fast::Hasher::new(); count];
        encode(&mut data, count, shard, ctx, |row, at, bytes| {
            sums[row].update(bytes);
            files[row].seek(SeekFrom::Start(start + at))?;
            Ok(files[row].write_all(bytes)?)
        })?;
        for (row, (file, sum)) in files.iter_mut().zip(sums).enumerate() {
            let mut body = Vec::new();
            body.extend(head_size.to_le_bytes());
            body.push(1);
            body.extend((parts.len() as u16).to_le_bytes());
            body.extend((count as u16).to_le_bytes());
            body.extend(((parts.len() + row) as u16).to_le_bytes());
            body.extend(sum.finalize().to_le_bytes());
            body.extend(&table);
            file.seek(SeekFrom::Start(0))?;
            file.write_all(REV_MAGIC)?;
            file.write_all(&crc32fast::hash(&body).to_le_bytes())?;
            file.write_all(&body)?;
            file.sync_all()?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for name in &names {
            let _ = fs::remove_file(name);
        }
        return Err(e);
    }
    Ok(names)
}

/// The common part of a set's names, and how volume `n` of it is called.
fn pattern(path: &Path) -> (String, Box<dyn Fn(usize, usize) -> String>) {
    let name = ctx::display(path);
    if let Some((stem, ..)) = volumes::split_part(&name) {
        let stem = stem.to_string();
        let base = stem[..stem.len() - 5].to_string();
        return (
            base,
            Box::new(move |n, width| format!("{stem}{n:0width$}.rar")),
        );
    }
    if let Some((stem, number)) = name.rsplit_once('.') {
        if number.len() >= 3 && number.bytes().all(|b| b.is_ascii_digit()) {
            let stem = stem.to_string();
            return (stem.clone(), Box::new(move |n, _| format!("{stem}.{n:03}")));
        }
    }
    let stem = crate::extract::stem(path);
    (
        stem.clone(),
        Box::new(move |n, width| format!("{stem}.part{n:0width$}.rar")),
    )
}

struct Rev {
    path: PathBuf,
    row: usize,
    count: usize,
    start: u64,
    payload: u64,
    crc: u32,
    table: Vec<(u64, u32)>,
}

fn read_rev(path: &Path) -> Option<Rev> {
    let mut file = File::open(path).ok()?;
    let mut head = [0; 16];
    file.read_exact(&mut head).ok()?;
    let size = u32::from_le_bytes(head[12..16].try_into().ok()?);
    if &head[..8] != REV_MAGIC || !(12..0x10_0000).contains(&size) {
        return None;
    }
    let mut body = head[12..].to_vec();
    (&mut file).take(size.into()).read_to_end(&mut body).ok()?;
    let expected = u32::from_le_bytes(head[8..12].try_into().ok()?);
    if body.len() != size as usize + 4 || crc32fast::hash(&body) != expected || body[4] != 1 {
        return None;
    }
    let half = |at: usize| usize::from(u16::from_le_bytes([body[at], body[at + 1]]));
    let count = half(5);
    let table = body.get(15..15 + count * 12)?;
    let start = 16 + u64::from(size);
    Some(Rev {
        path: path.to_path_buf(),
        row: half(9).checked_sub(count)?,
        count,
        start,
        payload: file.metadata().ok()?.len().checked_sub(start)?,
        crc: u32::from_le_bytes(body[11..15].try_into().ok()?),
        table: table
            .chunks_exact(12)
            .map(|c| {
                (
                    u64::from_le_bytes(c[..8].try_into().expect("eight")),
                    u32::from_le_bytes(c[8..].try_into().expect("four")),
                )
            })
            .collect(),
    })
}

/// The recovery volumes beside a volume (or among which one was given).
pub fn find_volumes(path: &Path) -> Vec<PathBuf> {
    let (stem, _) = pattern(path);
    let folder = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut out: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = ctx::display(p);
            let rest = name.strip_prefix(stem.as_str()).unwrap_or("");
            let rest = rest.to_lowercase();
            rest.starts_with(".part") && rest.ends_with(".rev")
        })
        .collect();
    out.sort();
    out
}

/// Rebuilds missing and damaged volumes, given any file of the set. Damaged
/// ones are kept with `.bad` behind their name.
pub fn restore_volumes(path: &Path, ctx: &Arc<Ctx>) -> Result<Vec<PathBuf>> {
    let found = find_volumes(path);
    let mut revs: Vec<Rev> = found.iter().filter_map(|p| read_rev(p)).collect();
    let Some(first) = revs.first() else {
        return Err(Error::msg(tr(
            "Volume pemulihan (.rev) tidak ditemukan",
            "No recovery volumes (.rev) were found",
        )));
    };
    let (count, table, payload) = (first.count, first.table.clone(), first.payload);
    revs.retain(|r| r.count == count && r.table == table && r.payload == payload);
    let (_, name) = pattern(path);
    let folder = path.parent().unwrap_or(Path::new(""));
    // Volumes that are there tell how many digits their numbers have.
    let width = (1..=5)
        .find(|w| {
            (1..=count).any(|n| folder.join(name(n, *w)).exists() && n.to_string().len() <= *w)
        })
        .unwrap_or_else(|| count.to_string().len());
    let raw = volumes::discover(path).kind == Kind::Raw;
    let raw_name = |n: usize| {
        let (stem, _) = pattern(path);
        format!("{stem}.{n:03}")
    };
    let raw = raw || (1..=count).any(|n| folder.join(raw_name(n)).exists());
    ctx.stage(
        tr("Memeriksa volume", "Checking volumes"),
        table.iter().map(|t| t.0).sum(),
    );
    let mut data = Vec::new();
    let mut paths = Vec::new();
    for (i, (len, crc)) in table.iter().enumerate() {
        let path = folder.join(if raw {
            raw_name(i + 1)
        } else {
            name(i + 1, width)
        });
        let mut shard = None;
        if fs::metadata(&path).is_ok_and(|m| m.len() == *len) {
            let mut s = Shard {
                file: File::open(&path)?,
                start: 0,
                len: *len,
            };
            if s.crc(payload, false, ctx)? == *crc {
                shard = Some(s);
            }
        }
        data.push(shard);
        paths.push(path);
    }
    let missing: Vec<usize> = (0..count).filter(|i| data[*i].is_none()).collect();
    if missing.is_empty() {
        return Ok(Vec::new());
    }
    ctx.stage(
        tr("Membangun ulang volume", "Rebuilding volumes"),
        payload * (revs.len() + count) as u64,
    );
    let mut parity = Vec::new();
    for rev in &revs {
        let mut s = Shard {
            file: File::open(&rev.path)?,
            start: rev.start,
            len: rev.payload,
        };
        if s.crc(payload, false, ctx)? == rev.crc {
            parity.push((rev.row, s));
        }
    }
    let temps: Vec<PathBuf> = paths.iter().map(|p| util::with_suffix(p, ".tmp")).collect();
    let result = (|| {
        let mut files: Vec<Option<File>> = Vec::new();
        for (i, temp) in temps.iter().enumerate() {
            files.push(
                missing
                    .contains(&i)
                    .then(|| File::create(temp))
                    .transpose()?,
            );
        }
        let mut sums = vec![crc32fast::Hasher::new(); count];
        rebuild(&mut data, &mut parity, payload, ctx, |index, at, bytes| {
            let n = table[index].0.saturating_sub(at).min(bytes.len() as u64) as usize;
            sums[index].update(&bytes[..n]);
            let file = files[index].as_mut().expect("opened for missing volumes");
            Ok(file.write_all(&bytes[..n])?)
        })?;
        for index in &missing {
            if sums[*index].clone().finalize() != table[*index].1 {
                return Err(Error::corrupt(ctx::display(&paths[*index])));
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        for temp in &temps {
            let _ = fs::remove_file(temp);
        }
        return Err(e);
    }
    drop(data);
    let mut out = Vec::new();
    for index in missing {
        let path = &paths[index];
        if path.exists() {
            fs::rename(path, util::free_name(&util::with_suffix(path, ".bad")))?;
        }
        util::replace(&temps[index], path)?;
        out.push(path.clone());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(len: usize) -> Vec<u8> {
        let mut x = 12345u32;
        (0..len)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (x >> 16) as u8
            })
            .collect()
    }

    #[test]
    fn sidecar_repairs_damage_and_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Arc::new(Ctx::default());
        for len in [1usize, 777, 300_001] {
            let path = dir.path().join(format!("a{len}"));
            let good = noise(len);
            fs::write(&path, &good).unwrap();
            create_sidecar(&path, 5, &ctx).unwrap();
            let out = dir.path().join("out");
            assert_eq!(repair_sidecar(&path, &out, &ctx).unwrap(), 0);
            let mut bad = good.clone();
            bad[len / 2] ^= 0x55;
            fs::write(&path, &bad).unwrap();
            assert_eq!(repair_sidecar(&path, &out, &ctx).unwrap(), 1);
            assert_eq!(fs::read(&out).unwrap(), good);
            fs::write(&path, &good[..len - 1]).unwrap();
            repair_sidecar(&path, &out, &ctx).unwrap();
            assert_eq!(fs::read(&out).unwrap(), good);
        }
        let path = dir.path().join("a300001");
        fs::write(&path, noise(100)).unwrap();
        let out = dir.path().join("none");
        assert!(repair_sidecar(&path, &out, &ctx).is_err());
        assert!(!out.exists());
    }

    #[test]
    fn rev_volumes_restore_missing_ones() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Arc::new(Ctx::default());
        let parts: Vec<PathBuf> = (1..=5)
            .map(|n| dir.path().join(format!("x.part{n}.rar")))
            .collect();
        for (i, p) in parts.iter().enumerate() {
            fs::write(p, noise(if i == 4 { 5000 } else { 70_001 })).unwrap();
        }
        let before: Vec<_> = parts.iter().map(|p| fs::read(p).unwrap()).collect();
        assert_eq!(create_volumes(&parts, 2, &ctx).unwrap().len(), 2);
        fs::remove_file(&parts[0]).unwrap();
        fs::write(&parts[4], b"damaged").unwrap();
        let fixed = restore_volumes(&parts[1], &ctx).unwrap();
        assert_eq!(fixed.len(), 2);
        for (p, b) in parts.iter().zip(&before) {
            assert_eq!(&fs::read(p).unwrap(), b);
        }
        for p in &parts[..3] {
            fs::remove_file(p).unwrap();
        }
        assert!(restore_volumes(&parts[3], &ctx).is_err());
    }
}
