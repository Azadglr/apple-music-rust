#!/bin/bash
# Builds the app for the Apple TV simulator, opens it there and takes a picture
# of the screen. Needs a Mac with Xcode and its tvOS simulator.
# CONFIGURATION=Debug builds faster.
set -euo pipefail
cd "$(dirname "$0")/../.."

xcodebuild -project scripts/tvos/AMRust.xcodeproj -scheme AMRust -sdk appletvsimulator \
  -configuration "${CONFIGURATION:-Release}" CONFIGURATION_BUILD_DIR="$PWD/target/tvos" \
  CODE_SIGN_IDENTITY=- build
app=target/tvos/AMRust.app

device=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
found = [d["udid"] for runtime, devices in json.load(sys.stdin)["devices"].items()
         if "tvOS" in runtime for d in devices]
print(found[0] if found else "")')
[ -n "$device" ] || { echo "No tvOS simulator: add it in Xcode, Settings, Components."; exit 1; }

xcrun simctl boot "$device" 2>/dev/null || true
xcrun simctl bootstatus "$device"
xcrun simctl install "$device" "$app"
xcrun simctl launch --stdout="$PWD/target/tvos/out.log" --stderr="$PWD/target/tvos/err.log" \
  "$device" dev.apple-music-rust.tv
sleep 15
xcrun simctl io "$device" screenshot target/tvos/first.png
sleep 30
xcrun simctl io "$device" screenshot target/tvos/screen.png
if [ -n "${PRESS:-}" ]; then
  open -a Simulator --args -CurrentDeviceUDID "$device"
  sleep 20
  # Return twice, then the arrow down.
  for code in 36 36 125; do
    osascript -e "tell application \"Simulator\" to activate" \
      -e "delay 1" -e "tell application \"System Events\" to key code $code" || echo "DIAG could not press $code"
    sleep 6
    xcrun simctl io "$device" screenshot target/tvos/screen.png
  done
fi
if [ -n "${PRESS:-}" ]; then
  screencapture -x target/tvos/mac.png || true
  sips -Z 800 -s format jpeg -s formatOptions 50 target/tvos/mac.png --out target/tvos/mac.jpg >/dev/null || true
  echo MAC-BEGIN; base64 -i target/tvos/mac.jpg | fold -w 200; echo MAC-END
fi
echo DIAG-OUT; grep -E "DIAG|cannot show|panicked" target/tvos/err.log | head -40 || true; echo DIAG-END
# Fails here when the app has already closed by itself.
xcrun simctl terminate "$device" dev.apple-music-rust.tv
