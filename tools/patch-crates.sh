#!/bin/sh
# Make the patched dependencies Cargo.toml's [patch.crates-io] points at:
# each patches/<crate>+<version>.patch applied to a copy of that crate in
# target/patch/. Cargo cannot build anything until they exist, so run this
# after cloning and after `cargo clean`. The build scripts and CI run it.
#
#   sh tools/patch-crates.sh           # make any copy that is missing
#   sh tools/patch-crates.sh --force   # remake them all, after a patch changes
#
# Uses patch-crate (https://github.com/mokeyish/cargo-patch-crate), installed
# here if it is not already. To change a patch: edit the copy in
# target/patch/, then run `cargo patch-crate <crate>` to rewrite its file in
# patches/.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
if ! command -v cargo-patch-crate >/dev/null 2>&1; then
    echo "patch-crates.sh: installing patch-crate"
    cargo install patch-crate --version 0.1.13 --locked
fi
cd "$root"
cargo patch-crate "$@"
