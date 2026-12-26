#!/bin/bash
# Calls the Finder services of a debug build the way macOS does, with the
# program closed and with its window open. Needs a Mac with a desktop session.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build --locked
work=$(mktemp -d)
# Not in the temporary folder: macOS may leave out services from there.
app="$HOME/Applications/ZinRustin Test.app"
if [ -e "$app" ]; then echo "$app is in the way" >&2; exit 1; fi
trap 'pkill -f "$app/Contents/MacOS/zinrustin" || true
  launchctl unsetenv ZINRUSTIN_CONFIG; rm -rf "$work" "$app"' EXIT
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
let done = NSPerformService(CommandLine.arguments[1], board)
print("NSPerformService:", done)
exit(done ? 0 : 1)
SWIFT
swiftc -o "$work/call" "$work/call.swift"

# For the programs that macOS starts, too.
export ZINRUSTIN_CONFIG="$work/config"
launchctl setenv ZINRUSTIN_CONFIG "$ZINRUSTIN_CONFIG"
"$app/Contents/MacOS/zinrustin" --install

running() { pgrep -f "$app/Contents/MacOS/zinrustin" >/dev/null; }

closed() {
  for _ in $(seq 15); do running || return 0; sleep 1; done
  return 1
}

fail() {
  echo "failed: $1" >&2
  echo "--- processes"; pgrep -fl zinrustin || true
  echo "--- services"; /System/Library/CoreServices/pbs -dump 2>&1 | grep -i -B12 -A25 zinrustin | head -150 || true
  echo "--- files"; ls -lR "$work" | head -40
  echo "--- log"
  log show --last 3m --style compact --predicate \
    'process == "zinrustin" OR process == "pbs" OR process == "call"' 2>&1 | tail -120 || true
  exit 1
}

# Prepares an archive in a folder of its own.
prepare() {
  mkdir "$work/$1"
  echo "$1" > "$work/$1/file.txt"
  (cd "$work/$1" && zip -q test.zip file.txt && rm file.txt)
}
extracted() {
  for _ in $(seq 20); do
    if [ "$(cat "$work/$1/file.txt" 2>/dev/null)" = "$1" ]; then
      echo "ok: $1"
      return
    fi
    sleep 1
  done
  fail "$1"
}
check() {
  prepare "$1"
  for _ in 1 2 3 4 5; do
    "$work/call" "ZinRustin: Extract here" "$work/$1/test.zip" && break
    sleep 2 # The list of services is updated in the background.
  done
  extracted "$1"
}

# Without the services first, to tell their faults from the window's.
prepare direct
"$app/Contents/MacOS/zinrustin" --extract-here "$work/direct/test.zip" 2>&1 | head -40 &
extracted direct
closed || fail "the program stayed open"

check closed
closed || fail "the program stayed open"

# Another service while a window is busy with the last one.
"$app/Contents/MacOS/zinrustin" --add "$work/closed/file.txt" &
sleep 4
check busy
pkill -f "$app/Contents/MacOS/zinrustin"
closed || fail "the program stayed open"

# A window that the user opened, not touched yet.
open "$app"
sleep 6
check idle
sleep 2
running || fail "the idle window was closed"
pkill -f "$app/Contents/MacOS/zinrustin"
closed || fail "the program stayed open"

# An archive opened from the Finder; its folder is then remembered.
prepare opened
open -a "$app" "$work/opened/test.zip"
sleep 5
grep -rqs "$work/opened" "$ZINRUSTIN_CONFIG" || fail "opening a file"
echo "ok: opened"
check open
running || fail "the open window was closed"
