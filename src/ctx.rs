//! Progress, pause, cancel, questions and the message log of one operation.

use crate::error::{Error, Result};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Conflict {
    pub path: PathBuf,
    pub old_size: u64,
    pub old_time: Option<i128>,
    pub new_size: u64,
    pub new_time: Option<i128>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Yes,
    YesToAll,
    No,
    NoToAll,
    Rename(String),
    RenameAll,
    Cancel,
}

/// Where questions go: the window's dialogs or the terminal.
pub trait Ui: Send + Sync {
    /// A password for `archive`; `retry` after a wrong one. `None` gives up.
    fn password(&self, _archive: &str, _retry: bool) -> Option<String> {
        None
    }
    fn overwrite(&self, _conflict: &Conflict) -> Choice {
        Choice::Yes
    }
    fn confirm(&self, _question: &str) -> bool {
        true
    }
    fn log(&self, _error: bool, _text: &str) {}
}

/// Answers nothing and asks nothing.
pub struct Silent;
impl Ui for Silent {}

pub struct Ctx {
    pub ui: Box<dyn Ui>,
    cancel: AtomicBool,
    paused: AtomicBool,
    total: AtomicU64,
    done: AtomicU64,
    file_total: AtomicU64,
    file_done: AtomicU64,
    errors: AtomicU64,
    current: Mutex<String>,
    stage: Mutex<String>,
    messages: Mutex<Vec<(bool, String)>>,
    started: Instant,
    paused_for: Mutex<Duration>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub total: u64,
    pub done: u64,
    pub file_total: u64,
    pub file_done: u64,
    pub current: String,
    pub stage: String,
    pub elapsed: Duration,
    pub paused: bool,
    pub errors: u64,
}

impl Snapshot {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }
    pub fn file_fraction(&self) -> f32 {
        if self.file_total == 0 {
            0.0
        } else {
            (self.file_done as f64 / self.file_total as f64).clamp(0.0, 1.0) as f32
        }
    }
    pub fn remaining(&self) -> Option<Duration> {
        let fraction = f64::from(self.fraction());
        (fraction > 0.005 && self.elapsed.as_secs_f64() > 0.5)
            .then(|| self.elapsed.mul_f64((1.0 - fraction) / fraction))
    }
}

impl Default for Ctx {
    fn default() -> Self {
        Ctx::new(Box::new(Silent))
    }
}

impl Ctx {
    pub fn new(ui: Box<dyn Ui>) -> Self {
        Ctx {
            ui,
            cancel: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            file_total: AtomicU64::new(0),
            file_done: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            current: Mutex::default(),
            stage: Mutex::default(),
            messages: Mutex::default(),
            started: Instant::now(),
            paused_for: Mutex::default(),
        }
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Relaxed);
    }
    /// Waits while paused; fails once cancelled.
    pub fn check(&self) -> Result<()> {
        if self.paused.load(Relaxed) {
            let since = Instant::now();
            while self.paused.load(Relaxed) && !self.is_cancelled() {
                std::thread::sleep(Duration::from_millis(50));
            }
            *self.paused_for.lock().unwrap() += since.elapsed();
        }
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
    pub fn stage(&self, text: &str, total: u64) {
        *self.stage.lock().unwrap() = text.to_string();
        self.total.store(total, Relaxed);
        self.done.store(0, Relaxed);
        self.file("", 0);
    }
    pub fn file(&self, name: &str, size: u64) {
        *self.current.lock().unwrap() = name.to_string();
        self.file_total.store(size, Relaxed);
        self.file_done.store(0, Relaxed);
    }
    pub fn advance(&self, bytes: u64) -> Result<()> {
        self.done.fetch_add(bytes, Relaxed);
        self.file_done.fetch_add(bytes, Relaxed);
        self.check()
    }
    pub fn set_done(&self, bytes: u64) {
        self.done.store(bytes, Relaxed);
    }
    pub fn info(&self, text: impl Into<String>) {
        self.push(false, text.into());
    }
    pub fn error(&self, text: impl Into<String>) {
        self.errors.fetch_add(1, Relaxed);
        self.push(true, text.into());
    }
    fn push(&self, error: bool, text: String) {
        self.ui.log(error, &text);
        self.messages.lock().unwrap().push((error, text));
    }
    pub fn errors(&self) -> u64 {
        self.errors.load(Relaxed)
    }
    pub fn messages(&self) -> Vec<(bool, String)> {
        self.messages.lock().unwrap().clone()
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            total: self.total.load(Relaxed),
            done: self.done.load(Relaxed),
            file_total: self.file_total.load(Relaxed),
            file_done: self.file_done.load(Relaxed),
            current: self.current.lock().unwrap().clone(),
            stage: self.stage.lock().unwrap().clone(),
            elapsed: self
                .started
                .elapsed()
                .saturating_sub(*self.paused_for.lock().unwrap()),
            paused: self.paused.load(Relaxed),
            errors: self.errors(),
        }
    }
}

/// Counts bytes read or written towards the progress of a [`Ctx`].
pub struct Counted<T> {
    pub inner: T,
    pub ctx: Arc<Ctx>,
}

impl<T: Read> Read for Counted<T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.ctx.advance(n as u64)?;
        Ok(n)
    }
}
impl<T: Write> Write for Counted<T> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.ctx.advance(n as u64)?;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
impl<T: Seek> Seek for Counted<T> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

pub fn copy(
    from: &mut (impl Read + ?Sized),
    to: &mut (impl Write + ?Sized),
    ctx: &Ctx,
) -> Result<u64> {
    let mut buf = vec![0; 128 * 1024];
    let mut total = 0;
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        to.write_all(&buf[..n])?;
        total += n as u64;
        ctx.advance(n as u64)?;
    }
}

pub fn display(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
