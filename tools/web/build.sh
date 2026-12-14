#!/bin/sh
# Build the web app's release bundle into crates/ppc-web/dist: the page, its
# script and its wasm, made from the sources alone. No game data goes in
# (Principle 6): players select their own archive in the page.
#
# The Vercel build (vercel.json) and the GitHub Pages workflow
# (.github/workflows/pages.yml) both run this. Locally:
#
#   sh tools/web/build.sh                                   # served from /
#   PUBLIC_URL=/grand-fair-use-auto/ sh tools/web/build.sh  # a project site
#
# Rust comes from rust-toolchain.toml; where there is no cargo at all
# (Vercel's build image) rustup is installed first. Trunk is the one on PATH,
# else the release pinned below, checked against its published SHA-256.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
public_url=${PUBLIC_URL:-/}
trunk_version=0.22.2
# trunk-x86_64-unknown-linux-gnu.tar.gz, as GitHub lists it for the release.
trunk_sha256=26fca8a9952e46cd7d8b8b9a2e2c1786c090fc14b8e10b6678ab4d0f9f1a385f
tools=$root/target/web-tools

if ! command -v cargo >/dev/null 2>&1; then
    if [ ! -x "$HOME/.cargo/bin/cargo" ]; then
        echo "build.sh: installing Rust"
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
            sh -s -- -y --profile minimal --default-toolchain none
    fi
    PATH=$HOME/.cargo/bin:$PATH
    export PATH
fi
# Build scripts need a C linker; Vercel's image installs packages with dnf.
if ! command -v cc >/dev/null 2>&1 && command -v dnf >/dev/null 2>&1; then
    dnf install -y gcc
fi
# The browser build compiles SQLite C sources into a WebAssembly archive.
if command -v dnf >/dev/null 2>&1 && { ! command -v clang >/dev/null 2>&1 || ! command -v llvm-ar >/dev/null 2>&1; }; then
    dnf install -y clang llvm
fi
# The toolchain, components and wasm target that rust-toolchain.toml names.
(cd "$root" && rustup toolchain install) ||
    (cd "$root" && rustup target add wasm32-unknown-unknown)
# Patched dependencies (patches/). Installing patch-crate builds against
# OpenSSL, whose headers Vercel's image lacks.
if ! command -v cargo-patch-crate >/dev/null 2>&1 && command -v dnf >/dev/null 2>&1; then
    dnf install -y openssl-devel
fi
sh "$root/tools/patch-crates.sh"
# The Rust crates and their licences, for the launcher's About screen. The
# web build keeps all of its text out of the wasm: it goes in a module of
# its own below, which the page imports when About opens.
sh "$root/tools/crate-notices.sh"

if command -v trunk >/dev/null 2>&1; then
    trunk=trunk
elif [ -x "$tools/trunk" ]; then
    trunk=$tools/trunk
else
    case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) ;;
    *)
        echo "build.sh: install Trunk first: cargo install trunk --locked" >&2
        exit 1
        ;;
    esac
    mkdir -p "$tools"
    curl --proto '=https' -sSfL -o "$tools/trunk.tar.gz" \
        "https://github.com/trunk-rs/trunk/releases/download/v$trunk_version/trunk-x86_64-unknown-linux-gnu.tar.gz"
    echo "$trunk_sha256  $tools/trunk.tar.gz" | sha256sum -c -
    tar xzf "$tools/trunk.tar.gz" -C "$tools"
    trunk=$tools/trunk
fi

commit_sha=${PPC_COMMIT_HASH:-}
if [ -z "$commit_sha" ] && [ -n "${GITHUB_SHA:-}" ]; then
    commit_sha=$(printf '%s' "$GITHUB_SHA" | cut -c1-7)
fi
if [ -z "$commit_sha" ] && [ -n "${VERCEL_GIT_COMMIT_SHA:-}" ]; then
    commit_sha=$(printf '%s' "$VERCEL_GIT_COMMIT_SHA" | cut -c1-7)
fi
if [ -z "$commit_sha" ] && command -v git >/dev/null 2>&1; then
    commit_sha=$(git -C "$root" rev-parse --short=7 HEAD 2>/dev/null || true)
fi
if [ -n "$commit_sha" ]; then
    export PPC_COMMIT_HASH="$commit_sha"
fi
release_tag=${PPC_RELEASE_TAG:-}
if [ -z "$release_tag" ] && [ -n "$commit_sha" ]; then
    release_tag="main-$commit_sha"
fi
release_repo=${GITHUB_REPOSITORY:-AlexHayton/grand-fair-use-auto}

cd "$root/crates/ppc-web"
"$trunk" build --release --public-url "$public_url"

# Package original Windy City '93 campaign into dist/windy_city.zip so Card 1
# is ready to play immediately on web & mobile without shipping copyrighted assets.
if [ ! -f "$root/campaigns/windy_city/dist/GTADATA/WINDY.CMP" ] && command -v python3 >/dev/null 2>&1; then
    (cd "$root" && cargo run --release -p ppc-tool -- pack campaigns/windy_city) || true
fi
if [ -d "$root/campaigns/windy_city/dist/GTADATA" ] && command -v python3 >/dev/null 2>&1; then
    python3 - "$root/campaigns/windy_city/dist" "$root/crates/ppc-web/dist/windy_city.zip" <<'PY'
import os, sys, zipfile
src, dst = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(dst, "w", zipfile.ZIP_DEFLATED) as zf:
    for base, _, files in os.walk(src):
        for f in sorted(files):
            if f in (".DS_Store", "CREDITS.md"):
                continue
            p = os.path.join(base, f)
            zf.write(p, os.path.relpath(p, src))
PY
fi

# The About screen's text as dist/notices-<hash>.js. JavaScript is cached
# for a year, so the name changes with the text.
notices=$(python3 - "$root" dist <<'PY'
import hashlib, json, os, sys
root, dist = sys.argv[1], sys.argv[2]
parts = [
    ("story", "docs/ABOUT.md"),
    ("license", "LICENSE"),
    ("thirdParty", "THIRD-PARTY.md"),
    ("music", "campaigns/windy_city/src/music/CREDITS.md"),
    ("crates", "target/notices/crates.md"),
]
js = "// The About screen's text (tools/web/build.sh).\n" + "".join(
    "export const %s = %s;\n"
    % (name, json.dumps(open(os.path.join(root, path), encoding="utf-8").read()))
    for name, path in parts
)
data = js.encode("utf-8")
name = "notices-%s.js" % hashlib.sha256(data).hexdigest()[:16]
for old in os.listdir(dist):
    if old.startswith("notices-") and old.endswith(".js"):
        os.remove(os.path.join(dist, old))
open(os.path.join(dist, name), "wb").write(data)
print(name)
PY
)

if [ -f dist/index.html ]; then
    sed \
        -e "s|__PPC_RELEASE_TAG__|${release_tag}|g" \
        -e "s|__PPC_RELEASE_REPO__|${release_repo}|g" \
        -e "s|__PPC_NOTICES__|${notices}|g" \
        dist/index.html > dist/index.html.tmp
    mv dist/index.html.tmp dist/index.html
fi

# The bundle is the page, scripts (the About text among them), wasm, favicon
# and original Windy City archive.
# Trunk may leave its lock file behind.
rm -f dist/.trunk-lock
stray=$(find dist -type f ! -name '*.html' ! -name '*.js' ! -name '*.wasm' ! -name '*.css' \
    ! -name 'payphone-city-64.png' ! -name 'payphone-city-64-*.png' ! -name 'windy_city.zip')
if [ -n "$stray" ]; then
    echo "build.sh: unexpected files in the bundle:" >&2
    echo "$stray" >&2
    exit 1
fi
ls -l dist
