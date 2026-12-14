#!/bin/sh
# List the Rust crates the game is built from, with their licences, for the
# launcher's About screen: target/notices/crates.md. A build embeds it when
# PPC_CRATE_NOTICES names it (crates/ppc-app/build.rs); the release builds
# run this and set that. about.toml says which licences are accepted, and
# tools/notices/crates.hbs lays the list out.
#
#   sh tools/crate-notices.sh
#   PPC_CRATE_NOTICES=$PWD/target/notices/crates.md cargo run --release -p ppc-native
#
# Uses cargo-about (https://github.com/EmbarkStudios/cargo-about), installed
# here if it is not already. Run tools/patch-crates.sh first.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
if ! command -v cargo-about >/dev/null 2>&1; then
    echo "crate-notices.sh: installing cargo-about"
    cargo install cargo-about --version 0.9.3 --locked --features cli
fi
cd "$root"
mkdir -p target/notices
# The crates' own files, not their repositories: fetch, then read offline.
cargo fetch --quiet
cargo about generate --workspace --offline --fail -c about.toml \
    tools/notices/crates.hbs -o target/notices/crates.md
echo "crate-notices.sh: wrote target/notices/crates.md"
