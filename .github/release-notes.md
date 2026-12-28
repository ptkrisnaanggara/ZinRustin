ZinRustin is an archive manager in the spirit of WinRAR, written in Rust, for
Linux, Windows and macOS. It creates and opens RAR, ZIP, 7z, TAR and more, in
Indonesian and English, with a window (`zinrustin`) and a command line (`zin`).

## Fixed in 0.2.1

- **Linux: connection to the desktop.** A single D-Bus message with a header
  field or flag that was not known could cut ZinRustin off from the bus, which
  stops screen reader support and notifications until it is started again. The
  `zbus` library is updated to 5.19.1
  ([RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724)).
- **Command line.** A mask that matches no file, such as `zin t *.rar` in a
  folder without archives, said "0 files, all OK" or nothing and reported
  success. `x`, `e`, `t`, `l` and `h` now say that no files match and end with
  exit code 10.

## Downloads

| System | File |
|---|---|
| macOS 11 or later (Apple silicon and Intel) | `ZinRustin-…-macos-universal.dmg` (or `.zip`) |
| Windows 10 or 11 (64-bit) | `ZinRustin-…-windows-x86_64.zip` |
| Linux x86_64 | `ZinRustin-…-linux-x86_64.tar.gz` |
| Linux arm64 | `ZinRustin-…-linux-aarch64.tar.gz` |

`SHA256SUMS.txt` holds the checksum of every file.

## Installing

**macOS.** Open the `.dmg` and drag ZinRustin to Applications. The build is not
notarized by Apple, so the first start is refused: choose *Done*, then *System
Settings → Privacy & Security → Open Anyway*, or run once
`xattr -dr com.apple.quarantine /Applications/ZinRustin.app`

The Finder's context menu has ZinRustin under *Services*. If it is missing, use
*Options → Settings → Integration → Install*, or turn it on in *System Settings
→ Keyboard → Keyboard Shortcuts → Services*.

**Windows.** Unzip and run `ZinRustin.exe`. The program is not code-signed, so
SmartScreen may warn: choose *More info*, then *Run anyway*. *Options →
Settings → Integration* adds the Explorer menu.

**Linux.** Unpack and run `./zinrustin`, or `./install.sh` to put it in
`~/.local/bin` with a menu entry and icon.

Not affiliated with win.rar GmbH or WinRAR. See the README for what differs.
