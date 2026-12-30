#!/bin/bash
# Builds the app for the Apple TV simulator, opens it there and takes a picture
# of the screen. Needs a Mac with Xcode and its tvOS simulator.
# PROFILE=dev builds faster.
set -euo pipefail
cd "$(dirname "$0")/../.."

target=aarch64-apple-tvos-sim
rustup target add "$target"
profile=${PROFILE:-release}
TVOS_DEPLOYMENT_TARGET=15.0 cargo build --profile "$profile" --locked -p am-app --target "$target"
folder=$profile
[ "$profile" = dev ] && folder=debug

app=target/tvos/AMRust.app
rm -rf "$app"
mkdir -p "$app"
cp "target/$target/$folder/apple-music-rust" "$app/"
cp scripts/tvos/Info.plist "$app/"
codesign --force --sign - "$app"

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
sleep 45
xcrun simctl io "$device" screenshot target/tvos/screen.png
# Fails here when the app has already closed by itself.
xcrun simctl terminate "$device" dev.apple-music-rust.tv
