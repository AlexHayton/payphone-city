#!/bin/sh
# Build the Android app (an APK to sideload) from the sources:
#
#   sh tools/android/build.sh            # debug-signed APK
#   sh tools/android/build.sh release    # release APK, signed if a key is set up
#   sh tools/android/build.sh debug --install   # and install it with adb
#
# 1. Packs the Windy City campaign if needed and stages it as APK assets,
#    with the file list and stamp crates/ppc-android/src/windy.rs reads.
# 2. Builds libppc_android.so for each ABI with cargo-ndk (always optimised:
#    an unoptimised game is unplayable on a phone).
# 3. Runs Gradle in android/.
#
# Needs the Android SDK and NDK (ANDROID_HOME, or Android Studio's default
# folder), cargo-ndk (`cargo install cargo-ndk`) and JDK 17 or newer;
# tools/patch-crates.sh and tools/crate-notices.sh install patch-crate and
# cargo-about if they are missing. The
# Rust Android targets are added here rather than in rust-toolchain.toml, so
# the web and desktop builds never download them. PPC_ANDROID_ABIS picks the ABIs,
# e.g. PPC_ANDROID_ABIS=x86_64 for the emulator alone.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
variant=${1:-debug}
install=${2:-}
abis=${PPC_ANDROID_ABIS:-arm64-v8a x86_64}
staging=$root/android/app/build/rust

case $variant in
    debug) task=assembleDebug ;;
    release) task=assembleRelease ;;
    *) echo "build.sh: debug or release, not $variant" >&2; exit 2 ;;
esac
if [ -z "${ANDROID_HOME:-}" ] && [ -d "$HOME/Library/Android/sdk" ]; then
    ANDROID_HOME=$HOME/Library/Android/sdk
    export ANDROID_HOME
fi

# 1. Windy City, as assets/windy_city/ with files.txt and stamp.txt.
if [ ! -f "$root/campaigns/windy_city/dist/GTADATA/WINDY.CMP" ]; then
    (cd "$root" && cargo run --release -p ppc-tool -- pack campaigns/windy_city)
fi
rm -rf "$staging/assets"
python3 -I - "$root/campaigns/windy_city/dist" "$staging/assets/windy_city" <<'PY'
import hashlib, os, shutil, sys
src, dst = sys.argv[1], sys.argv[2]
files = []
for base, dirs, names in os.walk(src):
    dirs.sort()
    for name in sorted(names):
        if name in (".DS_Store", "CREDITS.md"):
            continue
        files.append(os.path.relpath(os.path.join(base, name), src).replace(os.sep, "/"))
digest = hashlib.sha256()
for rel in files:
    os.makedirs(os.path.dirname(os.path.join(dst, rel)), exist_ok=True)
    shutil.copyfile(os.path.join(src, rel), os.path.join(dst, rel))
    digest.update(rel.encode() + b"\0")
    with open(os.path.join(src, rel), "rb") as f:
        digest.update(hashlib.sha256(f.read()).digest())
with open(os.path.join(dst, "files.txt"), "w") as f:
    f.write("\n".join(files) + "\n")
with open(os.path.join(dst, "stamp.txt"), "w") as f:
    f.write(digest.hexdigest()[:16] + "\n")
print(f"staged {len(files)} Windy City files")
PY

# 2. The game library, with its patched dependencies (patches/) and the
#    list of Rust crates and their licences for the About screen.
sh "$root/tools/patch-crates.sh"
sh "$root/tools/crate-notices.sh"
PPC_CRATE_NOTICES=$root/target/notices/crates.md
export PPC_CRATE_NOTICES
targets=
for abi in $abis; do
    targets="$targets -t $abi"
    case $abi in
        arm64-v8a) triple=aarch64-linux-android ;;
        x86_64) triple=x86_64-linux-android ;;
        armeabi-v7a) triple=armv7-linux-androideabi ;;
        x86) triple=i686-linux-android ;;
        *) echo "build.sh: unknown ABI $abi" >&2; exit 2 ;;
    esac
    (cd "$root" && rustup target add "$triple" >/dev/null)
done
rm -rf "$staging/jniLibs"
# shellcheck disable=SC2086
(cd "$root" && cargo ndk -P 26 $targets -o "$staging/jniLibs" build -p ppc-android --release)

# 3. The APK.
(cd "$root/android" && ./gradlew --quiet "$task")
apk_dir=$root/android/app/build/outputs/apk/$variant
apk=$(ls "$apk_dir"/*.apk | head -n 1)
echo "built $apk"

if [ "$install" = "--install" ]; then
    adb install -r "$apk"
fi
