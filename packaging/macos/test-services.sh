#!/bin/bash
# Calls the Finder services of a debug build the way macOS does, with the
# program closed and with its window open. Needs a Mac with a desktop session.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build --locked
work=$(mktemp -d)
app="$work/ZinRustin.app"
trap 'pkill -f "$app/Contents/MacOS/zinrustin" || true; rm -rf "$work"' EXIT
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/debug/zinrustin "$app/Contents/MacOS/"
sed 's/@VERSION@/0.0.0/g' packaging/macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" packaging/macos/*.lproj/ServicesMenu.strings
cp -R packaging/macos/*.lproj "$app/Contents/Resources/"
codesign --force --deep --sign - "$app"

cat > "$work/call.swift" <<'SWIFT'
import AppKit
let board = NSPasteboard.withUniqueName()
board.clearContents()
board.writeObjects([URL(fileURLWithPath: CommandLine.arguments[2]) as NSURL])
exit(NSPerformService(CommandLine.arguments[1], board) ? 0 : 1)
SWIFT
swiftc -o "$work/call" "$work/call.swift"

"$app/Contents/MacOS/zinrustin" --install

# Prepares an archive in a folder of its own, calls the service, and waits.
check() {
  mkdir "$work/$1"
  echo "$1" > "$work/$1/file.txt"
  (cd "$work/$1" && zip -q test.zip file.txt && rm file.txt)
  for _ in 1 2 3 4 5; do
    "$work/call" "ZinRustin: Extract here" "$work/$1/test.zip" && break
    sleep 2 # The list of services is updated in the background.
  done
  for _ in $(seq 30); do
    if [ "$(cat "$work/$1/file.txt" 2>/dev/null)" = "$1" ]; then
      echo "ok: $1"
      return
    fi
    sleep 1
  done
  echo "failed: $1" >&2
  exit 1
}
running() { pgrep -f "$app/Contents/MacOS/zinrustin" >/dev/null; }

check closed
for _ in $(seq 15); do running || break; sleep 1; done
if running; then echo "failed: the program stayed open" >&2; exit 1; fi
open "$app"
sleep 5
check open
running || { echo "failed: the open window was closed" >&2; exit 1; }
