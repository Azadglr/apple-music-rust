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
# Followed as it comes: the emulator itself can die and take the log with it.
adb logcat -v threadtime AppleMusicRust:V '*:F' > >(tee "$out/live.txt") &
# Left running it would hold the step of a CI job open.
follower=$!
# The names behind the addresses of a crash, from what was followed: this works
# even when the emulator is gone.
finish() {
    kill "$follower" 2>/dev/null || true
    "$ANDROID_NDK_HOME/ndk-stack" -sym target/x86_64-linux-android/debug \
        -dump "$out/live.txt" | head -150 || true
}
trap finish EXIT
adb shell am start -W -n "$package/android.app.NativeActivity"

# A small copy of each picture also goes in the log, for who can't get the
# artifact. Right away: the emulator can die before the end.
shot() {
    sleep "$1"
    adb exec-out screencap -p >"$out/$2.png"
    command -v convert >/dev/null || return 0
    echo "PICTURE $2 $(convert "$out/$2.png" -resize 480x -quality 60 jpg:- | base64 -w0)"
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
if grep -E 'AppleMusicRust.*(panicked|could not start)' "$out/logcat.txt" >/dev/null; then
    echo "the app failed, see the log"
    exit 1
fi
adb shell pidof "$package" || {
    echo "the app is no longer running"
    exit 1
}
