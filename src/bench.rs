//! Measures the speed of RAR compression and checks the hardware on the way.

use crate::ctx::Ctx;
use crate::error::{Error, Result};
use rars::rar50::{ArchiveEntry, ArchiveExtras, WriterOptions};
use rars::{ArchiveReader, ArchiveVersion, EntrySource, FeatureSet, WriterResources};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    /// KB per second, over everything so far.
    pub speed: f64,
    pub bytes: u64,
    pub errors: u64,
    pub elapsed: Duration,
}

/// Text-like data that compresses to about a third.
fn data(len: usize, mut seed: u64) -> Vec<u8> {
    let words: Vec<Vec<u8>> = (0..512u64)
        .map(|n| {
            let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            (0..3 + n % 8)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    b'a' + (x % 26) as u8
                })
                .collect()
        })
        .collect();
    let mut out = Vec::with_capacity(len + 16);
    while out.len() < len {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        // Low numbers come up more often, like words do.
        let pick = (seed % 512).min(seed >> 20 & 511);
        out.extend(&words[pick as usize]);
        out.push(if seed.is_multiple_of(11) { b'\n' } else { b' ' });
    }
    out.truncate(len);
    out
}

/// Runs until `stop` says so, one archive per thread at a time.
pub fn run(threads: usize, ctx: &Ctx, mut stop: impl FnMut(Sample) -> bool) -> Result<Sample> {
    let threads = crate::formats::stream::threads(threads);
    let bytes = AtomicU64::new(0);
    let errors = AtomicU64::new(0);
    let started = Instant::now();
    let halt = std::sync::atomic::AtomicBool::new(false);
    let sample = || {
        let elapsed = started.elapsed();
        let bytes = bytes.load(Ordering::Relaxed);
        Sample {
            speed: bytes as f64 / 1024.0 / elapsed.as_secs_f64().max(0.001),
            bytes,
            errors: errors.load(Ordering::Relaxed),
            elapsed,
        }
    };
    std::thread::scope(|scope| {
        for worker in 0..threads {
            let (bytes, errors, halt) = (&bytes, &errors, &halt);
            scope.spawn(move || {
                let input = data(1 << 20, worker as u64 + 88_172_645_463_325_252);
                while !halt.load(Ordering::Relaxed) {
                    if round(&input).is_err() {
                        errors.fetch_add(1, Ordering::Relaxed);
                    }
                    bytes.fetch_add(input.len() as u64, Ordering::Relaxed);
                }
            });
        }
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if stop(sample()) || ctx.check().is_err() {
                halt.store(true, Ordering::Relaxed);
                break;
            }
        }
    });
    Ok(sample())
}

/// Compresses, decompresses and compares.
fn round(input: &[u8]) -> Result<()> {
    let entry = ArchiveEntry::new(*b"bench", EntrySource::from_bytes(input.to_vec()));
    let mut packed = Vec::new();
    rars::rar50::write_streaming_archive_to(
        &[entry],
        WriterOptions::new(ArchiveVersion::Rar50, FeatureSet::store_only())
            .with_compression_level(3),
        ArchiveExtras::default(),
        &WriterResources::default(),
        &mut packed,
    )?;
    let back = ArchiveReader::read_owned(packed)?.read_member(b"bench", None)?;
    if back.as_deref() == Some(input) {
        Ok(())
    } else {
        Err(Error::corrupt("benchmark"))
    }
}
