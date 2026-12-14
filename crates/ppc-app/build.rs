//! Embed the list of Rust crates in the build and their licences, for the
//! About screen (`src/notices.rs`). `tools/crate-notices.sh` makes the list
//! and the release builds point `PPC_CRATE_NOTICES` at it; other builds say
//! where to find it instead.

use std::path::PathBuf;
use std::{env, fs};

const MISSING: &str = "# Rust crates

This build was made without its list of Rust crates and their licences.
Release builds include it; `tools/crate-notices.sh` makes it.
";

fn main() {
    println!("cargo:rerun-if-env-changed=PPC_CRATE_NOTICES");
    let text = match env::var_os("PPC_CRATE_NOTICES") {
        Some(path) => {
            let path = PathBuf::from(path);
            println!("cargo:rerun-if-changed={}", path.display());
            fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("PPC_CRATE_NOTICES ({}): {e}", path.display()))
        }
        None => MISSING.to_string(),
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("crates.md");
    fs::write(out, text).expect("write crates.md");
}
