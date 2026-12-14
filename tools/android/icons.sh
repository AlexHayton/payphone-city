#!/usr/bin/env bash
# Make the Android launcher icon's background layer from the app icon art.
#
# The adaptive icon (android/app/src/main/res/mipmap-anydpi-v26/) uses the
# whole 1024px art as its 108dp background layer: 432px is 108dp at
# xxxhdpi, the densest screens; Android scales it down for the rest. The
# launcher's mask (circle, squircle, ...) shows the middle 72dp, where the
# payphone is. Run again after changing assets/icon/payphone-city.png, and
# commit the result.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
src="$root/assets/icon/payphone-city.png"
out="$root/android/app/src/main/res/drawable-nodpi/ic_launcher_background.png"
mkdir -p "$(dirname "$out")"
sips -z 432 432 "$src" --out "$out" >/dev/null
echo "wrote $out"
