ZinRustin is an archive manager in the spirit of WinRAR, written in Rust, for
Linux, Windows and macOS. It creates and opens RAR, ZIP, 7z, TAR and more, in
Indonesian and English, with a window (`zinrustin`) and a command line (`zin`).

## New in 0.2.0

- **New versions.** Once a day the window asks GitHub whether there is a newer
  version and says so. It sends nothing about you and installs nothing. Turn it
  off under *Options → Settings → General*.
- **Pictures.** The viewer (Alt+V) shows PNG, JPEG, GIF, WebP, BMP and ICO, with
  zoom, and the arrow keys go through the pictures of an archive or folder.
- **Checksums.** SHA-256, SHA-512, SHA-1, MD5 and CRC32 under *Tools → File
  checksums* (Alt+H), with a field to compare. On the command line: `zin h` and
  `zin hc`.
- **Notifications** when work of more than 10 seconds ends while another window
  is in front.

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
