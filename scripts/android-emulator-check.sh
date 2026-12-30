#!/usr/bin/env bash
# Starts the Android TV package on a running emulator, presses the remote a few
# times and keeps pictures and the log in target/android-check.
set -euo pipefail
cd "$(dirname "$0")/.."
out=target/android-check
package=dev.applemusicrust.tv
mkdir -p "$out"

adb install dist/apple-music-rust-android-tv-emulator.apk
adb logcat -c
adb shell am start -W -n "$package/android.app.NativeActivity"

shot() {
    sleep "$1"
    adb exec-out screencap -p >"$out/$2.png"
}
press() {
    adb shell input keyevent "$1"
    shot "$2" "$3"
}
shot 3 01-start
shot 5 02-greeting
shot 20 03-later
press DPAD_CENTER 10 04-after-ok
press DPAD_DOWN 4 05-after-down
press DPAD_DOWN 4 06-after-down
press DPAD_CENTER 8 07-after-ok
press DPAD_DOWN 4 08-after-down
press DPAD_CENTER 8 09-after-ok
press BACK 6 10-after-back

adb logcat -d >"$out/logcat.txt"
grep -E 'AppleMusicRust|Fatal signal|F DEBUG' "$out/logcat.txt" | tail -80 || true
adb shell pidof "$package" || {
    echo "the app is no longer running"
    exit 1
}
