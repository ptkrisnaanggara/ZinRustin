# ZinRustin

Pengelola arsip bergaya WinRAR yang ditulis dengan Rust, untuk **Linux**,
**Windows**, dan **macOS**. Membuat dan membuka **RAR**, **ZIP**, **7z**, TAR,
dan banyak format lain, dengan jendela (`zinrustin`) dan baris perintah (`zin`).
Bahasa Indonesia dan Inggris.

*An archive manager in the spirit of WinRAR, written in Rust, for Linux,
Windows and macOS. The interface is available in Indonesian and English.
[English summary below](#english).*

![Jendela utama ZinRustin](docs/main.png)

## Unduh

Ambil versi terbaru dari halaman
[Releases](https://github.com/ptkrisnaanggara/ZinRustin/releases/latest):

- **Windows** 10/11 64-bit: `…-windows-x86_64.zip`, lalu jalankan `ZinRustin.exe`.
- **macOS** 11+ (Apple silicon dan Intel): `…-macos-universal.dmg`.
- **Linux** x86_64 atau arm64: `…-linux-<arch>.tar.gz`, lalu `./zinrustin` atau
  `./install.sh`.

Program belum ditandatangani secara komersial, jadi Windows SmartScreen dan
macOS Gatekeeper akan memberi peringatan saat pertama kali dibuka. Di macOS:
`xattr -dr com.apple.quarantine /Applications/ZinRustin.app`.

## Fitur

| Bagian | Isi |
|---|---|
| Membuat | RAR 5, ZIP, 7z, TAR (gz, bz2, xz, zst, lz, lz4), dan file tunggal GZ/BZ2/XZ/ZST/LZ/LZ4 |
| Membuka | semua di atas, RAR 1.5–7, ZIPX, ISO, CAB, ARJ, LZH, ACE, ARC, ZOO, Z, LZMA, Brotli, UUE |
| Kompresi | 6 tingkat, pilihan algoritma, kamus, solid, multi-thread, profil |
| Keamanan | AES-256 untuk RAR, ZIP, 7z; enkripsi nama file (RAR, 7z); hapus aman; pemindaian virus |
| Volume | membagi arsip ke ukuran apa pun, volume pemulihan `.rev` |
| Pemulihan | recovery record RAR, data pemulihan `.zrr` untuk format lain, perbaikan arsip rusak |
| Mengubah arsip | tambah, perbarui, sinkronkan, hapus, ganti nama, komentar, kunci, versi file |
| SFX | arsip yang mengekstrak dirinya sendiri, jendela atau terminal, dengan skrip dan lisensi |
| Alat | wizard, cari (di dalam arsip juga), konversi, laporan, benchmark, penampil gambar/teks/heksadesimal, checksum (SHA-256, SHA-512, SHA-1, MD5, CRC32) |
| Ekstraksi | mode timpa dan pembaruan, waktu, izin, tautan, subfolder per arsip, Mark of the Web |
| Integrasi | menu klik kanan dan "Buka dengan" di Explorer, Finder, dan pengelola file Linux, seret file ke jendela, notifikasi saat pekerjaan lama selesai |

Ekstraksi menolak nama file dan tautan yang menunjuk ke luar folder tujuan.

## Baris perintah

Perintah dan sakelarnya mengikuti `rar`:

```sh
zin a -m5 -s -rr5 -psandi cadangan.rar Dokumen/
zin a -v100m video.7z film.mkv
zin x cadangan.rar hasil/
zin t cadangan.rar
zin h unduhan.iso              # SHA-256
zin hc SHA256SUMS.txt          # cocokkan dengan daftar checksum
zin --help
```

## Pemeriksaan versi baru

Sekali sehari jendela utama bertanya kepada GitHub (`api.github.com`) apakah ada
versi yang lebih baru, lalu menampilkan pemberitahuan. Tidak ada data tentang
komputer atau arsip Anda yang dikirim, dan tidak ada yang diunduh atau dipasang
otomatis. Matikan di *Opsi → Pengaturan → Umum*. `zin` tidak pernah melakukannya.
Di Linux perlu `curl` atau `wget`.

## Yang berbeda dari WinRAR

- RAR dibuat dengan pustaka terbuka [rars](https://crates.io/crates/rars), bukan
  kode RARLAB. Hasilnya diuji dengan `rar` dan `unrar` resmi, tetapi ukuran dan
  kecepatannya tidak sama.
- RAR multi-volume tidak bisa membawa komentar, tautan simbolik, kunci, atau
  informasi buka cepat.
- Metode LZMA di dalam ZIP ditulis sebagai XZ (metode 95).
- File bisa diseret *ke* jendela, tetapi belum bisa diseret *keluar*; gunakan
  salin dan tempel atau Ekstrak.
- Di macOS, menu klik kanan Finder muncul di bawah *Services* (*Layanan*), bukan
  sebagai submenu ZinRustin.
- LZH, ACE, ARC, dan ZOO dibaca lewat
  [unarc-rs](https://crates.io/crates/unarc-rs) dan belum diuji dengan arsip
  asli dari program aslinya.

## Membangun sendiri

Perlu Rust stabil. Di Debian/Ubuntu juga: `sudo apt install libxkbcommon-dev
libwayland-dev libx11-dev libgl1-mesa-dev pkg-config`.

```sh
cargo build --release
cargo test
```

## English

ZinRustin creates RAR 5, ZIP, 7z and TAR archives and opens those plus ISO, CAB,
ARJ, LZH, ACE and more. It has profiles, solid archives, AES-256 encryption,
volumes, recovery records and volumes, repair, self-extracting archives, search
inside archives, conversion, a picture viewer, file checksums, a benchmark and a
`rar`-like command line. Once a day the window asks GitHub whether there is a
newer version; it sends nothing about you, installs nothing, and can be turned
off under *Options → Settings → General*. RAR
support uses the open-source crate `rars`, not RARLAB code. Known differences
from WinRAR: multi-volume RAR archives carry no comment, symbolic links or lock;
LZH, ACE, ARC
and ZOO support is untested with original archives; files cannot be dragged out
of the window; in the Finder, the context menu entries are under *Services*.

## Lisensi / Licence

[MIT](LICENSE). Pustaka pihak ketiga: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Proyek independen, tidak terkait dengan win.rar GmbH. WinRAR dan RAR adalah
merek dagang pemiliknya. *An independent project, not affiliated with win.rar
GmbH. WinRAR and RAR are trademarks of their owners.*
