//! The command line, with the commands and switches of `rar`.

use crate::create::{self, ArchiveTime, Input, Method, StorePaths, UpdateMode};
use crate::ctx::{self, Choice, Conflict, Ctx, Ui};
use crate::error::{Error, Result};
use crate::extract::{self, Overwrite, Paths, Update};
use crate::formats::{self, Sink, Want};
use crate::i18n::{self, tr};
use crate::model::{Entry, Format, Listing};
use crate::util::{self, Deletion, NANOS};
use crate::{bench, find, hash, mask, modify, recovery, repair, report, settings, sfx, virus};
use std::collections::HashSet;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

fn help() -> &'static str {
    tr(
        r#"Pemakaian: zin <perintah> [-switch ...] <arsip> [file ...] [@daftar ...] [folder_tujuan/]

Perintah
  a           Tambahkan file ke arsip
  u           Perbarui: tambah file baru dan yang lebih baru
  f           Segarkan: hanya file yang sudah ada di arsip
  m, mf       Pindahkan file ke arsip (mf: tanpa folder)
  x, e        Ekstrak dengan / tanpa struktur folder
  t           Uji arsip
  l, lt, lb   Daftar isi (lt: rinci, lb: nama saja); v seperti l
  p           Tampilkan isi file ke layar
  d           Hapus file dari arsip
  rn          Ganti nama: rn arsip lama baru [lama2 baru2 ...]
  c, cw       Tambah komentar (-z<file>), tulis komentar ke layar/file
  k           Kunci arsip RAR
  rr[N]       Tambahkan data pemulihan N persen
  rv[N]       Buat N volume pemulihan (.rev)
  rc          Bangun ulang volume yang hilang dari .rev
  r           Perbaiki arsip rusak
  s, s-       Ubah menjadi SFX, atau kembali menjadi arsip
  i=teks      Cari teks di dalam arsip (ic: beda huruf, ih: heksadesimal)
  cv          Konversi: cv arsip tujuan.7z
  rep         Laporan: rep arsip laporan.html
  virus       Pindai arsip dengan antivirus terpasang
  h[=jenis]   Hitung checksum file: sha256 (bawaan), sha512, sha1, md5, crc32
  hc          Periksa checksum: hc SHA256SUMS.txt, atau hc file checksum
  bench       Ukur kecepatan

Switch
  -m<0..5>        Tingkat kompresi (0 simpan, 3 normal, 5 terbaik)
  -mm<metode>     deflate, bzip2, lzma, zstd, ppmd (ZIP dan 7z)
  -md<n>[k,m,g]   Ukuran kamus           -mt<n>    Jumlah thread
  -ms<ext;ext>    Simpan jenis file ini tanpa kompresi
  -af<format>     Format arsip: rar, zip, 7z, tar, tar.gz, ...
  -s              Arsip solid            -k        Kunci arsip
  -v<n>[k,m,g,b]  Buat volume            -rv<n>    Volume pemulihan
  -rr<n>          Data pemulihan (%)     -sfx[mod] Buat SFX
  -p[sandi]       Kata sandi             -hp[sandi] Enkripsi nama file juga
  --zipcrypto     Enkripsi ZIP lama      -z<file>  Komentar dari file
  -ag[pola]       Nama arsip dari tanggal, misalnya -agYYYYMMDD-NN
  -ap<folder>     Folder di dalam arsip  -ver<n>   Simpan n versi lama
  -ep, -ep1       Tanpa folder / tanpa folder dasar
  -ep2, -ep3      Path lengkap / dengan huruf drive
  -x<pola>, -n<pola>   Kecualikan / hanya sertakan (juga -x@daftar)
  -r, -r-         Subfolder ikut / tidak -ed       Tanpa folder kosong
  -ol-            Simpan isi tautan, bukan tautannya
  -df, -dr, -dw   Hapus / ke Sampah / hapus aman setelah diarsipkan
  -as             Sinkronkan isi arsip   -t        Uji setelah selesai
  -u, -f          Hanya yang lebih baru / hanya yang sudah ada
  -ta, -tb<tgl>   Diubah setelah / sebelum (YYYYMMDDHHMMSS)
  -tn, -to<waktu> Lebih baru / lebih lama dari (misalnya 5d12h)
  -sl, -sm<n>     Lebih kecil / lebih besar dari
  -tk, -tl        Waktu arsip: tetap / file terbaru
  -ts[m,c,a][-]   Waktu yang disimpan atau dipulihkan
  -o+, -o-, -or   Timpa semua / lewati / ganti nama otomatis
  -op<folder>     Folder tujuan          -ad       Ke folder bernama arsip
  -kb             Simpan file rusak      -ai       Abaikan atribut
  -cp<nama>       Enkode nama ZIP        -si<nama> Baca data dari stdin
  -y              Jawab ya untuk semua   -inul     Tanpa pesan
  -idq            Tanpa pesan biasa      -ilog[file] Catat kesalahan
  --lang=id|en    Bahasa                 --        Akhir switch

Switch bawaan bisa ditaruh di variabel lingkungan ZIN_SWITCHES."#,
        r#"Usage: zin <command> [-switch ...] <archive> [file ...] [@list ...] [destination/]

Commands
  a           Add files to an archive
  u           Update: add new and newer files
  f           Freshen: only files already in the archive
  m, mf       Move files to an archive (mf: files only)
  x, e        Extract with / without folders
  t           Test an archive
  l, lt, lb   List (lt: details, lb: names only); v is like l
  p           Print a file to the screen
  d           Delete files from an archive
  rn          Rename: rn archive old new [old2 new2 ...]
  c, cw       Add a comment (-z<file>), write the comment out
  k           Lock a RAR archive
  rr[N]       Add N per cent of recovery data
  rv[N]       Create N recovery volumes (.rev)
  rc          Rebuild missing volumes from .rev files
  r           Repair a damaged archive
  s, s-       Convert to SFX, or back to an archive
  i=text      Find text in archives (ic: match case, ih: hexadecimal)
  cv          Convert: cv archive target.7z
  rep         Report: rep archive report.html
  virus       Scan an archive with the installed antivirus
  h[=kind]    Checksums of files: sha256 (default), sha512, sha1, md5, crc32
  hc          Check checksums: hc SHA256SUMS.txt, or hc file checksum
  bench       Measure the speed

Switches
  -m<0..5>        Compression level (0 store, 3 normal, 5 best)
  -mm<method>     deflate, bzip2, lzma, zstd, ppmd (ZIP and 7z)
  -md<n>[k,m,g]   Dictionary size        -mt<n>    Number of threads
  -ms<ext;ext>    Store these file types without compression
  -af<format>     Archive format: rar, zip, 7z, tar, tar.gz, ...
  -s              Solid archive          -k        Lock the archive
  -v<n>[k,m,g,b]  Create volumes         -rv<n>    Recovery volumes
  -rr<n>          Recovery data (%)      -sfx[mod] Create an SFX
  -p[password]    Password               -hp[pwd]  Encrypt file names too
  --zipcrypto     Old ZIP encryption     -z<file>  Comment from a file
  -ag[mask]       Archive name from the date, such as -agYYYYMMDD-NN
  -ap<folder>     Folder in the archive  -ver<n>   Keep n old versions
  -ep, -ep1       No folders / without the base folder
  -ep2, -ep3      Full paths / with the drive letter
  -x<mask>, -n<mask>   Exclude / include only (also -x@list)
  -r, -r-         With / without subfolders   -ed  No empty folders
  -ol-            Store what links lead to, not the links
  -df, -dr, -dw   Delete / recycle / wipe files after archiving
  -as             Synchronize contents   -t        Test when finished
  -u, -f          Only newer files / only existing ones
  -ta, -tb<date>  Modified after / before (YYYYMMDDHHMMSS)
  -tn, -to<time>  Newer / older than (such as 5d12h)
  -sl, -sm<n>     Smaller / larger than
  -tk, -tl        Archive time: keep / newest file
  -ts[m,c,a][-]   Times to store or restore
  -o+, -o-, -or   Overwrite all / skip / rename automatically
  -op<folder>     Destination            -ad       Into a folder named like the archive
  -kb             Keep broken files      -ai       Ignore attributes
  -cp<name>       ZIP name encoding      -si<name> Read data from stdin
  -y              Yes to all             -inul     No messages
  -idq            No ordinary messages   -ilog[file] Log errors
  --lang=id|en    Language               --        End of switches

Default switches can be put in the environment variable ZIN_SWITCHES."#,
    )
}

/// Reads a line from the terminal without showing it.
fn read_secret(prompt: &str) -> Option<String> {
    eprint!("{prompt}: ");
    let _ = io::stderr().flush();
    let echo = Echo::off();
    let mut line = String::new();
    let read = io::stdin().lock().read_line(&mut line);
    drop(echo);
    eprintln!();
    let line = line.trim_end_matches(['\r', '\n']).to_string();
    (read.is_ok_and(|n| n > 0) && !line.is_empty()).then_some(line)
}

struct Echo(#[allow(dead_code)] u32);
#[cfg(unix)]
impl Echo {
    fn stty(arg: &str) {
        let _ = std::process::Command::new("stty")
            .arg(arg)
            .stdin(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::null())
            .status();
    }
    fn off() -> Option<Echo> {
        io::stdin().is_terminal().then(|| {
            Self::stty("-echo");
            Echo(0)
        })
    }
}
#[cfg(unix)]
impl Drop for Echo {
    fn drop(&mut self) {
        Self::stty("echo");
    }
}
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
    fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
    fn SetConsoleMode(handle: *mut std::ffi::c_void, mode: u32) -> i32;
}
#[cfg(windows)]
const STDIN: u32 = -10i32 as u32;
#[cfg(windows)]
impl Echo {
    fn off() -> Option<Echo> {
        let mut mode = 0;
        // SAFETY: the handle comes from the system and `mode` is valid.
        unsafe {
            let handle = GetStdHandle(STDIN);
            if GetConsoleMode(handle, &mut mode) == 0 || SetConsoleMode(handle, mode & !4) == 0 {
                return None;
            }
        }
        Some(Echo(mode))
    }
}
#[cfg(windows)]
impl Drop for Echo {
    fn drop(&mut self) {
        // SAFETY: as above, restoring the mode that was read there.
        unsafe {
            SetConsoleMode(GetStdHandle(STDIN), self.0);
        }
    }
}

fn ask(prompt: &str) -> Option<String> {
    eprint!("{prompt} ");
    let _ = io::stderr().flush();
    let mut line = String::new();
    let n = io::stdin().lock().read_line(&mut line).ok()?;
    (n > 0).then(|| line.trim().to_string())
}

#[derive(Default)]
struct Shared {
    asking: AtomicBool,
    /// A progress line is on the screen.
    shown: AtomicBool,
    lock: Mutex<()>,
}
impl Shared {
    fn clear(&self) {
        if self.shown.swap(false, Ordering::Relaxed) {
            eprint!("\r\x1b[K");
        }
    }
}

struct Terminal {
    shared: Arc<Shared>,
    yes: bool,
    quiet: bool,
    silent: bool,
    no_password: bool,
    log: Option<PathBuf>,
}

impl Terminal {
    fn during<T>(&self, f: impl FnOnce() -> T) -> T {
        self.shared.asking.store(true, Ordering::Relaxed);
        let _guard = self.shared.lock.lock();
        self.shared.clear();
        let out = f();
        self.shared.asking.store(false, Ordering::Relaxed);
        out
    }
}

impl Ui for Terminal {
    fn password(&self, archive: &str, retry: bool) -> Option<String> {
        if self.no_password || (retry && !io::stdin().is_terminal()) {
            return None;
        }
        self.during(|| {
            if retry {
                eprintln!("{}", tr("Kata sandi salah", "Wrong password"));
            }
            read_secret(&format!(
                "{} {archive}",
                tr("Kata sandi untuk", "Password for")
            ))
        })
    }
    fn overwrite(&self, c: &Conflict) -> Choice {
        if self.yes {
            return Choice::YesToAll;
        }
        self.during(|| {
            eprintln!(
                "{} {}\n  {}: {:>15}  {}\n  {}: {:>15}  {}",
                c.path.display(),
                tr("sudah ada", "already exists"),
                tr("lama", "old"),
                util::group(c.old_size),
                util::format_time(c.old_time),
                tr("baru", "new"),
                util::group(c.new_size),
                util::format_time(c.new_time),
            );
            loop {
                let answer = ask(tr(
                    "Timpa? [Y]a, [T]idak, [S]emua, [L]ewati semua, [G]anti nama, [O]tomatis, [K]eluar:",
                    "Overwrite? [Y]es, [N]o, [A]ll, n[E]ver, [R]ename, a[U]to rename, [Q]uit:",
                ));
                let Some(answer) = answer else {
                    return Choice::Cancel;
                };
                let id = i18n::is_indonesian();
                return match answer.to_lowercase().chars().next() {
                    Some('y') => Choice::Yes,
                    Some('t') if id => Choice::No,
                    Some('s') if id => Choice::YesToAll,
                    Some('l') if id => Choice::NoToAll,
                    Some('g') if id => rename_choice(),
                    Some('o') if id => Choice::RenameAll,
                    Some('k') if id => Choice::Cancel,
                    Some('n') => Choice::No,
                    Some('a') => Choice::YesToAll,
                    Some('e') => Choice::NoToAll,
                    Some('r') => rename_choice(),
                    Some('u') => Choice::RenameAll,
                    Some('q') => Choice::Cancel,
                    _ => continue,
                };
            }
        })
    }
    fn confirm(&self, question: &str) -> bool {
        self.yes
            || self.during(|| {
                ask(&format!("{question} [y/N]")).is_some_and(|a| a.to_lowercase().starts_with('y'))
            })
    }
    fn log(&self, error: bool, text: &str) {
        if let (Some(path), true) = (&self.log, error) {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path);
            if let Ok(mut file) = file {
                let _ = writeln!(file, "{text}");
            }
        }
        if self.silent || (self.quiet && !error) {
            return;
        }
        let _guard = self.shared.lock.lock();
        self.shared.clear();
        eprintln!("{text}");
    }
}

fn rename_choice() -> Choice {
    match ask(tr("Nama baru:", "New name:")) {
        Some(name) if !name.is_empty() => Choice::Rename(name),
        _ => Choice::RenameAll,
    }
}

/// Shows progress on the terminal while it lives.
struct Meter {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Meter {
    fn start(ctx: &Arc<Ctx>, shared: &Arc<Shared>, on: bool) -> Meter {
        let stop = Arc::new(AtomicBool::new(false));
        if !on || !io::stderr().is_terminal() {
            return Meter { stop, thread: None };
        }
        let (ctx, shared, halt) = (ctx.clone(), shared.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            while !halt.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(150));
                if shared.asking.load(Ordering::Relaxed) || halt.load(Ordering::Relaxed) {
                    continue;
                }
                let _guard = shared.lock.lock();
                let s = ctx.snapshot();
                let mut text = s.stage.clone();
                if s.total > 0 {
                    text += &format!(" {:3}%", (s.fraction() * 100.0) as u32);
                }
                let room = 76usize.saturating_sub(text.chars().count());
                let count = s.current.chars().count();
                let tail: String = s.current.chars().skip(count.saturating_sub(room)).collect();
                eprint!("\r\x1b[K{text}  {tail}");
                let _ = io::stderr().flush();
                shared.shown.store(true, Ordering::Relaxed);
            }
            let _guard = shared.lock.lock();
            shared.clear();
        });
        Meter {
            stop,
            thread: Some(thread),
        }
    }
}
impl Drop for Meter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default)]
struct Args {
    command: String,
    archive: PathBuf,
    names: Vec<String>,
    dest: Option<PathBuf>,
    create: create::Options,
    name_mask: Option<String>,
    base_out: bool,
    paths_none: bool,
    overwrite: Option<Overwrite>,
    keep_broken: bool,
    no_attributes: bool,
    subfolder: bool,
    times: Option<(bool, bool, bool)>,
    absolute: bool,
    recurse: Option<bool>,
    stdin_name: Option<String>,
    comment_file: Option<PathBuf>,
    ask_password: bool,
    no_password: bool,
    yes: bool,
    quiet: bool,
    silent: bool,
    log: Option<PathBuf>,
    format_given: bool,
    level_given: bool,
    json: bool,
}

fn read_list(name: &str) -> Result<Vec<String>> {
    let mut data = Vec::new();
    if name.is_empty() {
        io::stdin().read_to_end(&mut data)?;
    } else {
        data = std::fs::read(name).map_err(|e| Error::msg(format!("{name}: {e}")))?;
    }
    // A byte order mark says UTF-16 or UTF-8; without one it is UTF-8.
    let (text, ..) = encoding_rs::UTF_8.decode(&data);
    Ok(text
        .lines()
        .map(|l| l.split("//").next().unwrap_or(l).trim().trim_matches('"'))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

pub(crate) fn parse_date(text: &str) -> Option<i64> {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    let number = |from: usize, len: usize| {
        digits
            .get(from..from + len)
            .map(|d| d.iter().fold(0, |n, d| n * 10 + d))
    };
    let time = util::from_local(
        number(0, 4)? as i32,
        number(4, 2).unwrap_or(1),
        number(6, 2).unwrap_or(1),
        number(8, 2).unwrap_or(0),
        number(10, 2).unwrap_or(0),
        number(12, 2).unwrap_or(0),
    )?;
    Some((time / NANOS) as i64)
}

pub(crate) fn parse_age(text: &str) -> Option<i64> {
    let mut total = 0i64;
    let mut number = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c.to_ascii_lowercase() {
            'd' => 86_400,
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        total = total.checked_add(number.parse::<i64>().ok()?.checked_mul(unit)?)?;
        number.clear();
    }
    if !number.is_empty() {
        total = total.checked_add(number.parse().ok()?)?;
    }
    Some((util::now() / NANOS) as i64 - total)
}

/// Sizes without a unit count in `default` bytes, as each switch defines.
fn size(text: &str, default: u64) -> Option<u64> {
    if text.ends_with(|c: char| c.is_ascii_digit()) {
        text.replace(',', ".")
            .parse::<f64>()
            .ok()
            .map(|n| (n * default as f64) as u64)
    } else {
        util::parse_size(text)
    }
}

impl Args {
    fn switch(&mut self, text: &str) -> Result<()> {
        let bad = || {
            Error::msg(format!(
                "{}: -{text}",
                tr("Switch tidak dikenal", "Unknown switch")
            ))
        };
        let lower = text.to_lowercase();
        let l = lower.as_str();
        let rest = |n: usize| text.get(n..).unwrap_or("");
        let c = &mut self.create;
        if let Some(long) = l.strip_prefix('-') {
            match long.split_once('=').unwrap_or((long, "")) {
                ("zipcrypto", _) => c.zip_crypto = true,
                ("json", _) => self.json = true,
                ("lang", "id") => i18n::set(i18n::Lang::Id),
                ("lang", "en") => i18n::set(i18n::Lang::En),
                _ => return Err(bad()),
            }
            return Ok(());
        }
        match l {
            "s" => c.solid = true,
            "s-" => c.solid = false,
            "k" => c.lock = true,
            "t" => c.test_after = true,
            "u" => c.update = UpdateMode::AddUpdate,
            "f" => c.update = UpdateMode::Freshen,
            "as" => c.update = UpdateMode::Synchronize,
            "y" => self.yes = true,
            "r" | "r0" => self.recurse = Some(true),
            "r-" => self.recurse = Some(false),
            "df" => c.delete_after = Some(Deletion::Permanent),
            "dr" => c.delete_after = Some(Deletion::Trash),
            "dw" => c.delete_after = Some(Deletion::Wipe),
            "ed" => c.empty_dirs = false,
            "ep" => {
                c.paths = StorePaths::None;
                self.paths_none = true;
            }
            "ep1" => self.base_out = true,
            "ep2" => c.paths = StorePaths::Full,
            "ep3" => {
                c.paths = StorePaths::FullWithDrive;
                self.absolute = true;
            }
            "ol" | "ola" => c.store_links = true,
            "ol-" => c.store_links = false,
            "o+" | "o" => self.overwrite = Some(Overwrite::All),
            "o-" => self.overwrite = Some(Overwrite::Skip),
            "or" => self.overwrite = Some(Overwrite::Rename),
            "kb" => self.keep_broken = true,
            "ai" => self.no_attributes = true,
            "ad" | "ad1" | "ad2" => self.subfolder = true,
            "ao" => c.only_archive_attr = true,
            "ac" => c.clear_archive_attr = true,
            "tk" => c.archive_time = ArchiveTime::Original,
            "tl" => c.archive_time = ArchiveTime::Newest,
            "qo-" => c.quick_open = false,
            "p-" => self.no_password = true,
            "inul" => self.silent = true,
            "idq" | "id" => self.quiet = true,
            // Accepted for scripts written for rar, where they change nothing
            // that exists here.
            "c-" | "cfg-" | "isnd" | "isnd-" | "ow" | "ma" | "ma5" | "ds" | "sc" | "oh" | "qo"
            | "qo+" | "os" | "mc" | "vp" | "vn" | "ams" | "amr" | "ierr" | "ieml" => {}
            _ if l.starts_with("hp") => {
                c.encrypt_names = true;
                self.set_password(rest(2));
            }
            _ if l.starts_with("sfx") => {
                c.sfx = true;
                c.sfx_window = false;
                match rest(3) {
                    "" => {}
                    "gui" => c.sfx_window = true,
                    path => c.sfx_module = Some(path.into()),
                }
            }
            _ if l.starts_with("ilog") => {
                self.log = Some(match rest(4) {
                    "" => "zin.log".into(),
                    path => path.into(),
                });
            }
            _ if l.starts_with("ver") => {
                c.keep_versions = match rest(3) {
                    "" => u32::MAX,
                    n => n.parse().map_err(|_| bad())?,
                };
            }
            _ if l.starts_with("ag") => {
                self.name_mask = Some(match rest(2) {
                    "" => "YYYYMMDDHHMMSS".into(),
                    m => m.into(),
                });
            }
            _ if l.starts_with("ap") => c.prefix = rest(2).replace('\\', "/"),
            _ if l.starts_with("af") => {
                c.format = lower[2..].to_string();
                c.target_format().ok_or_else(bad)?;
                self.format_given = true;
            }
            _ if l.starts_with("op") => self.dest = Some(rest(2).into()),
            _ if l.starts_with("cp") => formats::zip::set_name_encoding(rest(2)),
            _ if l.starts_with("si") => {
                self.stdin_name = Some(match rest(2) {
                    "" => "stdin".into(),
                    name => name.into(),
                });
            }
            _ if l.starts_with("sl") => {
                c.max_size = Some(size(rest(2), 1).ok_or_else(bad)?.saturating_sub(1))
            }
            _ if l.starts_with("sm") => {
                c.min_size = Some(size(rest(2), 1).ok_or_else(bad)?.saturating_add(1))
            }
            _ if l.starts_with("rr") => {
                let number = l[2..].trim_end_matches(['p', '%']);
                c.recovery_percent = if number.is_empty() {
                    3
                } else {
                    number.parse().map_err(|_| bad())?
                };
            }
            _ if l.starts_with("rv") => {
                c.recovery_volumes = if l.len() == 2 {
                    1
                } else {
                    l[2..].parse().map_err(|_| bad())?
                };
            }
            _ if l.starts_with("ta") => c.newer_than = Some(parse_date(rest(2)).ok_or_else(bad)?),
            _ if l.starts_with("tb") => c.older_than = Some(parse_date(rest(2)).ok_or_else(bad)?),
            _ if l.starts_with("tn") => c.newer_than = Some(parse_age(rest(2)).ok_or_else(bad)?),
            _ if l.starts_with("to") => c.older_than = Some(parse_age(rest(2)).ok_or_else(bad)?),
            _ if l.starts_with("ts") => {
                let mut times = self.times.unwrap_or((true, false, false));
                let on = !l.ends_with('-');
                let which: Vec<char> = l[2..].chars().filter(|c| "mca".contains(*c)).collect();
                for w in if which.is_empty() {
                    vec!['m', 'c', 'a']
                } else {
                    which
                } {
                    match w {
                        'm' => times.0 = on,
                        'c' => times.1 = on,
                        _ => times.2 = on,
                    }
                }
                self.times = Some(times);
                c.store_created = times.1;
                c.store_accessed = times.2;
            }
            _ if l.starts_with("mt") => c.threads = rest(2).parse().map_err(|_| bad())?,
            _ if l.starts_with("md") => {
                c.dictionary = Some(size(rest(2), 1 << 20).ok_or_else(bad)?);
            }
            _ if l.starts_with("mm") => {
                c.method = match &l[2..] {
                    "deflate" => Method::Deflate,
                    "bzip2" | "bz2" => Method::Bzip2,
                    "lzma" | "lzma2" => Method::Lzma,
                    "zstd" | "zst" => Method::Zstd,
                    "ppmd" => Method::Ppmd,
                    _ => return Err(bad()),
                };
            }
            _ if l.starts_with("ms") => {
                let list = match rest(2) {
                    "" => "7z;ace;arj;bz2;cab;gz;jpeg;jpg;lha;lz;lzh;mp3;mp4;rar;taz;tgz;xz;z;zip;zipx;zst",
                    list => list,
                };
                c.store_masks = list
                    .split(';')
                    .filter(|m| !m.is_empty())
                    .map(|m| {
                        if m.contains(['*', '?', '.']) {
                            m.to_string()
                        } else {
                            format!("*.{m}")
                        }
                    })
                    .collect();
            }
            _ if l.len() == 2 && l.starts_with('m') => {
                c.level = l[1..].parse().ok().filter(|n| *n <= 5).ok_or_else(bad)?;
                self.level_given = true;
            }
            _ if l.starts_with('p') => self.set_password(rest(1)),
            _ if l.starts_with('v') => {
                c.volume_size = Some(size(rest(1), 1000).ok_or_else(bad)?);
            }
            _ if l.starts_with('z') => self.comment_file = Some(rest(1).into()),
            _ if l.starts_with("x@") => c.exclude.extend(read_list(rest(2))?),
            _ if l.starts_with("n@") => c.include.extend(read_list(rest(2))?),
            _ if l.starts_with('x') && l.len() > 1 => c.exclude.push(rest(1).into()),
            _ if l.starts_with('n') && l.len() > 1 => c.include.push(rest(1).into()),
            _ => return Err(bad()),
        }
        Ok(())
    }

    fn set_password(&mut self, text: &str) {
        if text.is_empty() {
            self.ask_password = true;
        } else {
            self.create.password = Some(text.to_string());
        }
    }

    fn parse(input: Vec<String>) -> Result<Args> {
        let mut args = Args {
            create: create::Options {
                quick_open: true,
                ..create::Options::default()
            },
            ..Args::default()
        };
        if !input.iter().any(|a| a == "-cfg-") {
            let defaults = std::env::var("ZIN_SWITCHES").unwrap_or_default();
            for word in defaults.split_whitespace() {
                args.switch(word.strip_prefix('-').unwrap_or(word))?;
            }
        }
        let mut plain = Vec::new();
        let mut switches = true;
        for arg in input {
            if switches && arg == "--" {
                switches = false;
            } else if let Some(text) = arg.strip_prefix('-').filter(|t| switches && !t.is_empty()) {
                args.switch(text)?;
            } else if let Some(list) = arg
                .strip_prefix('@')
                .filter(|_| switches && plain.len() >= 2)
            {
                plain.extend(read_list(list)?);
            } else {
                plain.push(arg);
            }
        }
        let mut plain = plain.into_iter();
        args.command = plain.next().unwrap_or_default();
        args.archive = plain.next().unwrap_or_default().into();
        args.names = plain.collect();
        if args.ask_password {
            let first = read_secret(tr("Kata sandi", "Password"));
            let creates = matches!(args.command.as_str(), "a" | "u" | "f" | "m" | "mf" | "cv");
            if creates && io::stdin().is_terminal() {
                let again = read_secret(tr("Ulangi kata sandi", "Repeat the password"));
                if first != again {
                    return Err(Error::msg(tr(
                        "Kata sandi tidak sama",
                        "The passwords do not match",
                    )));
                }
            }
            args.create.password = first;
        }
        Ok(args)
    }

    fn extract_options(&self) -> extract::Options {
        let mut names = self.names.clone();
        let mut dest = self.dest.clone();
        if dest.is_none() && names.last().is_some_and(|n| n.ends_with(['/', '\\'])) {
            dest = names.pop().map(PathBuf::from);
        }
        let mut o = extract::Options::new(dest.unwrap_or_else(|| ".".into()));
        o.include = names;
        o.include.extend(self.create.include.iter().cloned());
        o.exclude.clone_from(&self.create.exclude);
        o.password.clone_from(&self.create.password);
        o.keep_broken = self.keep_broken;
        o.attributes = !self.no_attributes;
        o.subfolder = self.subfolder;
        o.links = true;
        o.overwrite = self.overwrite.unwrap_or(if self.yes {
            Overwrite::All
        } else {
            Overwrite::Ask
        });
        o.update = match self.create.update {
            UpdateMode::AddUpdate => Update::Newer,
            UpdateMode::Freshen => Update::Freshen,
            _ => Update::Replace,
        };
        if let Some((m, c, a)) = self.times {
            (o.set_modified, o.set_created, o.set_accessed) = (m, c, a);
        }
        if self.command == "e" || self.paths_none {
            o.paths = Paths::None;
        } else if self.absolute {
            o.paths = Paths::Absolute;
        } else if !self.create.prefix.is_empty() {
            o.paths = Paths::Relative(self.create.prefix.trim_matches('/').to_string());
        }
        o
    }

    fn inputs(&self) -> Result<Vec<Input>> {
        let mut out = Vec::new();
        let names = if self.names.is_empty() && self.stdin_name.is_none() {
            vec![".".to_string()]
        } else {
            self.names.clone()
        };
        for name in names {
            let path = PathBuf::from(&name);
            let wild = name.contains(['*', '?']) && std::fs::symlink_metadata(&path).is_err();
            if wild {
                // The shell on Windows leaves masks to the program.
                let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
                let pattern = ctx::display(&path);
                let read = if folder.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    &folder
                };
                let depth = if self.recurse == Some(true) {
                    usize::MAX
                } else {
                    1
                };
                for found in walkdir::WalkDir::new(read)
                    .min_depth(1)
                    .max_depth(depth)
                    .sort_by_file_name()
                    .into_iter()
                    .flatten()
                {
                    let is_match = mask::glob(&pattern, &ctx::display(found.path()));
                    if is_match && (depth == 1 || found.file_type().is_file()) {
                        let path = found.path().strip_prefix(".").unwrap_or(found.path());
                        out.push(self.input(path.to_path_buf(), Some(&folder)));
                    }
                }
                continue;
            }
            out.push(self.input(path, None));
        }
        Ok(out)
    }

    fn input(&self, path: PathBuf, base: Option<&Path>) -> Input {
        if self.base_out {
            // `folder/` leaves out the folder itself, `folder` its parents.
            let inner = path.to_string_lossy().ends_with(['/', '\\']);
            let base = match base {
                Some(b) => b.to_path_buf(),
                None if inner => path.clone(),
                None => path.parent().map(Path::to_path_buf).unwrap_or_default(),
            };
            return Input::below(path, base);
        }
        Input::new(path)
    }
}

fn print_listing(args: &Args, listing: &Listing) -> Result<()> {
    let out = io::stdout();
    let mut out = out.lock();
    let include = &args.names;
    let shown: Vec<&Entry> = listing
        .entries
        .iter()
        .filter(|e| include.is_empty() || mask::any(include, &e.name))
        .filter(|e| !mask::any(&args.create.exclude, &e.name))
        .collect();
    if args.json {
        let text = report::generate(&args.archive, listing, report::Kind::Json);
        writeln!(out, "{text}")?;
        return Ok(());
    }
    if args.command.ends_with('b') {
        for e in shown {
            writeln!(out, "{}", e.name)?;
        }
        return Ok(());
    }
    let info = &listing.info;
    let mut details = vec![info.version.clone()];
    for (on, text) in [
        (info.solid, "solid"),
        (info.volumes > 1, tr("multivolume", "volumes")),
        (info.sfx, "SFX"),
        (info.locked, tr("terkunci", "locked")),
        (
            info.recovery.is_some(),
            tr("data pemulihan", "recovery record"),
        ),
        (
            info.names_encrypted,
            tr("nama terenkripsi", "encrypted headers"),
        ),
    ] {
        if on {
            details.push(text.into());
        }
    }
    writeln!(
        out,
        "{}: {}\n{}: {}\n",
        tr("Arsip", "Archive"),
        args.archive.display(),
        tr("Rincian", "Details"),
        details.join(", ")
    )?;
    if let Some(comment) = &info.comment {
        writeln!(out, "{comment}\n")?;
    }
    if args.command.ends_with('t') {
        for e in &shown {
            let row = |out: &mut io::StdoutLock, name: &str, value: &str| {
                if value.is_empty() {
                    Ok(())
                } else {
                    writeln!(out, "{name:>12}: {value}")
                }
            };
            row(&mut out, tr("Nama", "Name"), &e.name)?;
            let kind = if e.is_dir {
                tr("Folder", "Directory")
            } else {
                "File"
            };
            row(&mut out, tr("Jenis", "Type"), kind)?;
            row(&mut out, tr("Ukuran", "Size"), &e.size.to_string())?;
            let packed = e.packed.map(|p| p.to_string()).unwrap_or_default();
            row(&mut out, tr("Terkompres", "Packed"), &packed)?;
            row(&mut out, "mtime", &util::format_time(e.times.modified))?;
            row(&mut out, "ctime", &util::format_time(e.times.created))?;
            row(&mut out, "atime", &util::format_time(e.times.accessed))?;
            row(&mut out, tr("Atribut", "Attributes"), &e.attr_text())?;
            row(
                &mut out,
                "CRC32",
                &e.crc.map(|c| format!("{c:08X}")).unwrap_or_default(),
            )?;
            row(&mut out, tr("Metode", "Method"), &e.method)?;
            row(&mut out, "Host OS", e.host)?;
            if e.encrypted {
                row(&mut out, tr("Terenkripsi", "Encrypted"), tr("ya", "yes"))?;
            }
            if let Some(link) = &e.link {
                row(&mut out, tr("Tautan", "Link"), &format!("{link:?}"))?;
            }
            writeln!(out)?;
        }
        return Ok(());
    }
    writeln!(
        out,
        "{:11} {:>13} {:>13} {:>5}  {:16}  {:8}  {}",
        tr("Atribut", "Attributes"),
        tr("Ukuran", "Size"),
        tr("Terkompres", "Packed"),
        tr("Rasio", "Ratio"),
        tr("Diubah", "Modified"),
        "CRC32",
        tr("Nama", "Name")
    )?;
    let line = "-".repeat(90);
    writeln!(out, "{line}")?;
    for e in &shown {
        let star = if e.encrypted { "*" } else { " " };
        let ratio = e
            .packed
            .filter(|_| e.size > 0)
            .map(|p| format!("{}%", p.saturating_mul(100) / e.size))
            .unwrap_or_default();
        writeln!(
            out,
            "{star}{:10} {:>13} {:>13} {ratio:>5}  {:16}  {:8}  {}",
            e.attr_text(),
            e.size,
            e.packed.map(|p| p.to_string()).unwrap_or_default(),
            util::format_time(e.times.modified),
            e.crc.map(|c| format!("{c:08X}")).unwrap_or_default(),
            e.name
        )?;
    }
    writeln!(out, "{line}")?;
    writeln!(
        out,
        "{:11} {:>13} {:>13} {:>5}  {} {}",
        "",
        shown.iter().map(|e| e.size).sum::<u64>(),
        info.archive_size,
        listing.ratio().map(|r| format!("{r}%")).unwrap_or_default(),
        shown.iter().filter(|e| !e.is_dir).count(),
        tr("file", "files")
    )?;
    Ok(())
}

/// Writes members to standard output.
struct Printer<'a>(&'a [String], &'a [String], u64);
impl Sink for Printer<'_> {
    fn needs(&self, e: &Entry) -> bool {
        !e.is_dir
            && (self.0.is_empty() || mask::any(self.0, &e.name))
            && !mask::any(self.1, &e.name)
    }
    fn want(&mut self, entry: &Entry) -> Result<Want> {
        Ok(if self.needs(entry) {
            self.2 += 1;
            Want::Write(Box::new(io::stdout()))
        } else {
            Want::Skip
        })
    }
    fn done(&mut self, _: &Entry, result: Result<()>) -> Result<()> {
        result
    }
}

const WARNING: i32 = 1;
const BAD_CRC: i32 = 3;
const USAGE: i32 = 7;
const NO_FILES: i32 = 10;

fn execute(args: &mut Args, ctx: &Arc<Ctx>) -> Result<i32> {
    let say = |text: String| {
        if !args_quiet(args.quiet, args.silent) {
            println!("{text}");
        }
    };
    let password = args.create.password.clone();
    let command = args.command.to_lowercase();
    let archive = args.archive.clone();
    // Commands that carry a number or text behind their letters.
    if let Some(n) = command.strip_prefix("rr") {
        let percent = n.trim_end_matches(['p', '%']).parse().unwrap_or(3);
        modify::protect(&archive, percent, password, ctx)?;
        say(tr("Selesai", "Done").into());
        return Ok(0);
    }
    if let Some(n) = command.strip_prefix("rv") {
        let parts = crate::volumes::discover(&archive).parts;
        let count = match n.strip_suffix('%') {
            Some(p) => (parts.len() * p.parse::<usize>().unwrap_or(10)).div_ceil(100),
            None => n.parse().unwrap_or(1),
        };
        for file in recovery::create_volumes(&parts, count, ctx)? {
            say(file.display().to_string());
        }
        return Ok(0);
    }
    if let Some((kind, text)) = args
        .command
        .split_once('=')
        .filter(|c| c.0.starts_with('i'))
    {
        let query = find::Query {
            folder: archive.clone(),
            masks: args.names.clone(),
            text: text.to_string(),
            match_case: kind.contains('c'),
            hex: kind.contains('h'),
            subfolders: args.recurse != Some(false),
            in_archives: true,
            only_archives: archive.is_file(),
            password,
        };
        let mut count = 0;
        find::search(&query, ctx, &mut |f| {
            count += 1;
            match &f.archive {
                Some(a) => println!("{}: {}", a.display(), f.name),
                None => println!("{}", f.name),
            }
        })?;
        return Ok(if count == 0 { NO_FILES } else { 0 });
    }
    if command == "h" || command.starts_with("h=") {
        return checksums(args, command.strip_prefix("h=").unwrap_or("sha256"), ctx);
    }
    match command.as_str() {
        "a" | "u" | "f" | "m" | "mf" => {
            let mut path = archive;
            match command.as_str() {
                "u" => args.create.update = UpdateMode::AddUpdate,
                "f" => args.create.update = UpdateMode::Freshen,
                "m" | "mf" => {
                    args.create.delete_after.get_or_insert(Deletion::Permanent);
                    args.create.empty_dirs &= command == "m";
                }
                _ => {}
            }
            args.create.recurse = args.recurse != Some(false);
            if Format::from_name(&path).is_none() && !path.exists() {
                path = util::with_suffix(&path, &format!(".{}", args.create.format));
            } else if args.format_given && !path.exists() {
                let wanted = args.create.target_format();
                if Format::from_name(&path) != wanted {
                    path = util::with_suffix(&path, &format!(".{}", args.create.format));
                }
            }
            if let Some(mask) = &args.name_mask {
                path = create::name_by_mask(&path, mask);
            }
            if let Some(file) = &args.comment_file {
                args.create.comment = Some(read_comment(file)?);
            }
            let mut inputs = args.inputs()?;
            let temp = util::TempDir::new(None)?;
            if let Some(name) = &args.stdin_name {
                let file = temp.path().join(extract::safe_relative(name));
                std::fs::create_dir_all(file.parent().expect("inside the folder"))?;
                io::copy(&mut io::stdin().lock(), &mut std::fs::File::create(&file)?)?;
                inputs.push(Input::below(file, temp.path()));
            }
            let created = create::create(&path, &inputs, &args.create, ctx)?;
            if created.members == 0 {
                say(tr("Tidak ada yang perlu diperbarui", "Nothing to update").into());
                return Ok(NO_FILES);
            }
            for file in &created.files {
                say(file.display().to_string());
            }
            let ratio = created
                .packed
                .saturating_mul(100)
                .checked_div(created.original)
                .unwrap_or(100);
            say(format!(
                "{} {}, {} -> {} ({ratio}%)",
                created.members,
                tr("item", "items"),
                util::human(created.original),
                util::human(created.packed)
            ));
        }
        "x" | "e" | "t" => {
            let options = args.extract_options();
            // A mask works on several archives.
            let archives = expand_archives(&archive);
            if archives.is_empty() {
                return Ok(none_match(ctx));
            }
            let mut failed = 0;
            let mut files = 0;
            for archive in archives {
                let summary = if command == "t" {
                    extract::test(&archive, &options, ctx)?
                } else {
                    extract::extract(&archive, &options, ctx)?
                };
                failed += summary.failed;
                files += summary.files + summary.skipped;
            }
            if failed > 0 {
                say(format!("{}: {failed}", tr("Kesalahan", "Errors")));
                return Ok(BAD_CRC);
            }
            if files == 0 && !options.include.is_empty() {
                say(tr("Tidak ada file yang cocok", "No files match").into());
                return Ok(NO_FILES);
            }
            say(format!(
                "{files} {}, {}",
                tr("file", "files"),
                tr("semua OK", "all OK")
            ));
        }
        "l" | "lt" | "lb" | "v" | "vt" | "vb" => {
            let mut password = password;
            let archives = expand_archives(&archive);
            if archives.is_empty() {
                return Ok(none_match(ctx));
            }
            for archive in archives {
                let listing = formats::list_asking(&archive, &mut password, ctx)?;
                args.archive = archive;
                print_listing(args, &listing)?;
            }
        }
        "p" => {
            let mut printer = Printer(&args.names, &args.create.exclude, 0);
            formats::read(&archive, password.as_deref(), &mut printer, ctx)?;
            let count = printer.2;
            io::stdout().flush()?;
            return Ok(if count == 0 { NO_FILES } else { 0 });
        }
        "d" => {
            let mut password = password;
            let listing = formats::list_asking(&archive, &mut password, ctx)?;
            let mut masks = args.names.clone();
            masks.extend(args.create.include.iter().cloned());
            if masks.is_empty() {
                return Err(Error::msg(tr(
                    "Sebutkan file yang dihapus",
                    "Name the files to delete",
                )));
            }
            let chosen: HashSet<usize> = listing
                .entries
                .iter()
                .filter(|e| mask::any(&masks, &e.name) && !mask::any(&args.create.exclude, &e.name))
                .map(|e| e.index)
                .collect();
            let count = modify::delete(&archive, &chosen, password, ctx)?;
            say(format!("{count} {}", tr("item dihapus", "items deleted")));
            return Ok(if count == 0 { NO_FILES } else { 0 });
        }
        "rn" => {
            if args.names.is_empty() || !args.names.len().is_multiple_of(2) {
                return Err(Error::msg(tr(
                    "Nama lama dan baru harus berpasangan",
                    "Old and new names must come in pairs",
                )));
            }
            let pairs: Vec<_> = args
                .names
                .chunks(2)
                .map(|p| (p[0].clone(), p[1].clone()))
                .collect();
            let count = modify::rename(&archive, &pairs, password, ctx)?;
            say(format!(
                "{count} {}",
                tr("item diganti nama", "items renamed")
            ));
            return Ok(if count == 0 { NO_FILES } else { 0 });
        }
        "c" => {
            let comment = match (&args.comment_file, args.names.first()) {
                (Some(file), _) => read_comment(file)?,
                (None, Some(file)) => read_comment(Path::new(file))?,
                (None, None) => {
                    eprintln!(
                        "{}",
                        tr(
                            "Tulis komentar, akhiri dengan Ctrl+D:",
                            "Write the comment, end with Ctrl+D (Ctrl+Z):"
                        )
                    );
                    read_comment(Path::new(""))?
                }
            };
            modify::set_comment(&archive, &comment, password, ctx)?;
        }
        "cw" => {
            let mut password = password;
            let listing = formats::list_asking(&archive, &mut password, ctx)?;
            let comment = listing.info.comment.unwrap_or_default();
            match args.names.first() {
                Some(file) => std::fs::write(file, comment)?,
                None => println!("{comment}"),
            }
        }
        "k" => modify::lock(&archive, password, ctx)?,
        "rc" => {
            let files = recovery::restore_volumes(&archive, ctx)?;
            for file in &files {
                say(file.display().to_string());
            }
            if files.is_empty() {
                say(tr("Semua volume utuh", "All volumes are intact").into());
            }
        }
        "r" => {
            let folder = args.names.first().map_or_else(|| ".".into(), PathBuf::from);
            let outcome = repair::repair(&archive, &folder, ctx)?;
            say(repair::describe(&outcome));
            if matches!(outcome, repair::Outcome::Rebuilt { .. }) {
                return Ok(WARNING);
            }
        }
        "s" => {
            let module = match &args.create.sfx_module {
                Some(m) => m.clone(),
                None => sfx::default_module(args.create.sfx_window && args.create.sfx)?,
            };
            let out = archive.with_extension(sfx::extension());
            if out.exists()
                && !ctx
                    .ui
                    .confirm(&format!("{} {}?", tr("Timpa", "Overwrite"), out.display()))
            {
                return Err(Error::Cancelled);
            }
            sfx::make(&archive, &module, &args.create.sfx_config, &out, ctx)?;
            say(out.display().to_string());
        }
        "s-" => {
            let format = formats::detect(&archive)?.format;
            let out = archive.with_extension(format.ext());
            if out.exists()
                && !ctx
                    .ui
                    .confirm(&format!("{} {}?", tr("Timpa", "Overwrite"), out.display()))
            {
                return Err(Error::Cancelled);
            }
            sfx::strip(&archive, &out, ctx)?;
            say(out.display().to_string());
        }
        "cv" => {
            let Some(target) = args.names.first().map(PathBuf::from) else {
                return Err(Error::msg(tr(
                    "Sebutkan arsip tujuan",
                    "Name the target archive",
                )));
            };
            let created = modify::convert(&archive, &target, &args.create, password, ctx)?;
            for file in &created.files {
                say(file.display().to_string());
            }
        }
        "rep" => {
            let mut password = password;
            let listing = formats::list_asking(&archive, &mut password, ctx)?;
            match args.names.first().map(PathBuf::from) {
                Some(out) => {
                    let text = report::generate(&archive, &listing, report::Kind::from_name(&out));
                    std::fs::write(&out, text)?;
                    say(out.display().to_string());
                }
                None => print!(
                    "{}",
                    report::generate(&archive, &listing, report::Kind::Text)
                ),
            }
        }
        "virus" => {
            let set = settings::Settings::load().virus_command;
            let scanner = if set.is_empty() {
                virus::detect().unwrap_or_default()
            } else {
                set
            };
            let verdict = virus::scan(&archive, &scanner, password, ctx)?;
            print!("{}", verdict.output);
            return Ok(if verdict.clean { 0 } else { WARNING });
        }
        "hc" => {
            let shown = |name: &str, problem: Option<String>| match problem {
                None => say(format!("{name}: OK")),
                Some(p) => ctx.error(format!("{name}: {p}")),
            };
            let wrong = match args.names.first() {
                None => hash::verify(&archive, ctx, &mut |name, problem| shown(name, problem))?,
                Some(expected) => {
                    let kind = hash::Kind::of(expected).ok_or_else(|| {
                        Error::msg(format!(
                            "{}: {expected}",
                            tr("Ini bukan checksum", "This is not a checksum")
                        ))
                    })?;
                    let found = hash::file(&archive, &[kind], ctx)?;
                    let wrong = !found[0].eq_ignore_ascii_case(expected);
                    let problem = wrong.then(|| tr("tidak cocok", "does not match").to_string());
                    shown(&ctx::display(&archive), problem);
                    u64::from(wrong)
                }
            };
            return Ok(if wrong > 0 { BAD_CRC } else { 0 });
        }
        "bench" => {
            let sample = bench::run(args.create.threads, ctx, |s| s.elapsed.as_secs() >= 5)?;
            println!(
                "{} KB/s, {} {}",
                util::group(sample.speed as u64),
                sample.errors,
                tr("kesalahan", "errors")
            );
        }
        _ => {
            eprintln!(
                "{}: {}",
                tr("Perintah tidak dikenal", "Unknown command"),
                args.command
            );
            return Ok(USAGE);
        }
    }
    Ok(if ctx.errors() > 0 { WARNING } else { 0 })
}

/// Prints a line for each file, as `sha256sum` does.
fn checksums(args: &Args, kind: &str, ctx: &Arc<Ctx>) -> Result<i32> {
    let Some(kind) = hash::Kind::from_name(kind) else {
        eprintln!(
            "{}: {kind}",
            tr("Jenis checksum tidak dikenal", "Unknown kind of checksum")
        );
        return Ok(USAGE);
    };
    let files: Vec<PathBuf> = std::iter::once(args.archive.clone())
        .chain(args.names.iter().map(PathBuf::from))
        .flat_map(|p| matching(&p))
        .collect();
    if files.is_empty() {
        return Ok(none_match(ctx));
    }
    let size = |p: &PathBuf| p.metadata().map_or(0, |m| m.len());
    ctx.stage("Checksum", files.iter().map(size).sum());
    for path in files {
        let name = path.to_string_lossy();
        match hash::file(&path, &[kind], ctx) {
            Ok(found) => println!("{}", hash::line(&found[0], &name)),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => ctx.error(format!("{name}: {e}")),
        }
    }
    Ok(if ctx.errors() > 0 { WARNING } else { 0 })
}

/// For a mask that stands for no file, which is not a success.
fn none_match(ctx: &Ctx) -> i32 {
    ctx.error(tr("Tidak ada file yang cocok", "No files match").to_string());
    NO_FILES
}

fn args_quiet(quiet: bool, silent: bool) -> bool {
    quiet || silent
}

fn read_comment(file: &Path) -> Result<String> {
    let mut data = Vec::new();
    if file.as_os_str().is_empty() {
        io::stdin().read_to_end(&mut data)?;
    } else {
        data = std::fs::read(file).map_err(|e| Error::msg(format!("{}: {e}", file.display())))?;
    }
    Ok(encoding_rs::UTF_8.decode(&data).0.into_owned())
}

/// The files a mask stands for, where the shell has not replaced it.
fn matching(path: &Path) -> Vec<PathBuf> {
    let name = ctx::display(path);
    if path.exists() || !name.contains(['*', '?']) {
        return vec![path.to_path_buf()];
    }
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let mut out: Vec<PathBuf> = std::fs::read_dir(folder.unwrap_or(Path::new(".")))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| mask::glob(&name, &e.file_name().to_string_lossy()))
        .map(|e| path.with_file_name(e.file_name()))
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out
}

fn expand_archives(path: &Path) -> Vec<PathBuf> {
    let mut out = matching(path);
    // Later volumes come with the first one.
    out.retain(|p| p == path || crate::volumes::first(p) == *p);
    out
}

fn make_ctx(args: &Args) -> (Arc<Ctx>, Arc<Shared>) {
    let shared = Arc::new(Shared::default());
    let ctx = Arc::new(Ctx::new(Box::new(Terminal {
        shared: shared.clone(),
        yes: args.yes,
        quiet: args.quiet,
        silent: args.silent,
        no_password: args.no_password,
        log: args.log.clone(),
    })));
    (ctx, shared)
}

/// Runs a self-extracting program in the terminal.
fn run_sfx(program: &Path, config: &sfx::Config, input: Vec<String>) -> Result<i32> {
    let mut args = Args::default();
    let mut dest = None;
    let mut action = 'x';
    for arg in input {
        match arg.strip_prefix('-').or(arg.strip_prefix('/')) {
            Some("y" | "s" | "s1" | "s2") => args.yes = true,
            Some("t") => action = 't',
            Some("l") => action = 'l',
            Some(d) if d.starts_with('d') => dest = Some(PathBuf::from(&d[1..])),
            Some(p) if p.starts_with('p') => args.set_password(&p[1..]),
            _ => {
                println!(
                    "{} [-d{}] [-p{}] [-y] [-t] [-l]",
                    ctx::display(program),
                    tr("folder", "folder"),
                    tr("sandi", "password")
                );
                return Ok(USAGE);
            }
        }
    }
    let (ctx, shared) = make_ctx(&args);
    if action == 'l' {
        let listing = formats::list_asking(program, &mut args.create.password, &ctx)?;
        args.command = "l".into();
        args.archive = program.to_path_buf();
        print_listing(&args, &listing)?;
        return Ok(0);
    }
    if action == 't' {
        let mut options = extract::Options::new("");
        options.password.clone_from(&args.create.password);
        let _meter = Meter::start(&ctx, &shared, true);
        let summary = extract::test(program, &options, &ctx)?;
        return Ok(if summary.failed > 0 { BAD_CRC } else { 0 });
    }
    for text in [&config.title, &config.text, &config.license] {
        if !text.is_empty() {
            println!("{text}\n");
        }
    }
    let asks = !config.silent && !args.yes;
    if asks
        && !config.license.is_empty()
        && !ctx
            .ui
            .confirm(tr("Setuju dengan lisensi?", "Accept the licence?"))
    {
        return Err(Error::Cancelled);
    }
    let dest = dest.unwrap_or_else(|| {
        if config.dest.is_empty() {
            ".".into()
        } else {
            sfx::expand(&config.dest)
        }
    });
    let mut config = config.clone();
    if args.yes || (config.silent && config.overwrite == Overwrite::Ask) {
        config.overwrite = Overwrite::All;
    }
    let _meter = Meter::start(&ctx, &shared, true);
    let summary = sfx::extract(
        program,
        &config,
        &dest,
        args.create.password.as_deref(),
        &ctx,
    )?;
    drop(_meter);
    println!(
        "{} {} -> {}",
        summary.files,
        tr("file", "files"),
        dest.display()
    );
    Ok(if summary.failed > 0 { BAD_CRC } else { 0 })
}

/// Lets a closed pipe end the program quietly, as for any other tool.
#[cfg(unix)]
fn default_sigpipe() {
    extern "C" {
        fn signal(number: i32, handler: usize) -> usize;
    }
    // SAFETY: SIGPIPE is 13 and SIG_DFL is 0 on Linux and macOS.
    unsafe {
        signal(13, 0);
    }
}

/// Runs the program and returns its exit code.
pub fn main() -> i32 {
    #[cfg(unix)]
    default_sigpipe();
    let input: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if let Some((program, config)) = sfx::own() {
        return finish(run_sfx(&program, &config, input));
    }
    i18n::set(settings::Settings::load().language);
    match input.first().map(String::as_str) {
        None | Some("-h" | "--help" | "-?" | "/?" | "help") => {
            println!("ZinRustin {}\n\n{}", crate::VERSION, help());
            return 0;
        }
        Some("-V" | "--version" | "-iver") => {
            println!("ZinRustin {}", crate::VERSION);
            return 0;
        }
        _ => {}
    }
    let mut args = match Args::parse(input) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("{e}");
            return USAGE;
        }
    };
    if args.command.is_empty() || (args.archive.as_os_str().is_empty() && args.command != "bench") {
        eprintln!(
            "{}",
            tr(
                "Sebutkan perintah dan arsip. Bantuan: zin --help",
                "Name a command and an archive. Help: zin --help"
            )
        );
        return USAGE;
    }
    let (ctx, shared) = make_ctx(&args);
    let on = !args.quiet && !args.silent && args.command != "p";
    let meter = Meter::start(&ctx, &shared, on);
    let silent = args.silent;
    let result = execute(&mut args, &ctx);
    drop(meter);
    if silent {
        return result.unwrap_or_else(|e| e.exit_code());
    }
    finish(result)
}

fn finish(result: Result<i32>) -> i32 {
    match result {
        Ok(code) => code,
        // The reader of a pipe left, as `head` does.
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            eprintln!("{e}");
            e.exit_code()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Args {
        Args::parse(text.split_whitespace().map(str::to_string).collect()).unwrap()
    }

    #[test]
    fn switches() {
        let a = parse("a -m5 -md64 -v10m -s -hpSecret -rr5p -x*.o -ep1 -df x.rar a b");
        assert_eq!((a.command.as_str(), a.names.len()), ("a", 2));
        let c = &a.create;
        assert_eq!(
            (c.level, c.dictionary, c.volume_size),
            (5, Some(64 << 20), Some(10 << 20))
        );
        assert_eq!(c.password.as_deref(), Some("Secret"));
        assert!(c.encrypt_names && c.solid && a.base_out);
        assert_eq!((c.recovery_percent, c.exclude.len()), (5, 1));
        assert_eq!(parse("a -v100 x").create.volume_size, Some(100_000));
        assert!(Args::parse(vec!["a".into(), "-qqq".into()]).is_err());
        assert_eq!(parse("x a.rar -- -odd").names, ["-odd"]);
    }

    #[test]
    fn extraction_destination() {
        let o = parse("x a.rar *.txt out/").extract_options();
        assert_eq!(
            (o.dest, o.include),
            ("out/".into(), vec!["*.txt".to_string()])
        );
    }
}
