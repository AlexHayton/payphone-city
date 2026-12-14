//! The bundled Windy City campaign. The APK carries `campaigns/windy_city/dist`
//! as assets under `windy_city/`, with two files `tools/android/build.sh`
//! writes beside it:
//!
//! - `files.txt`: every file's path, one per line, relative to `windy_city/`;
//! - `stamp.txt`: a digest of the contents.
//!
//! The game reads folders, not APK assets, so on first run (and whenever
//! the stamp changes) the files are copied into the app's private storage.
//! The stamp is written last, so an interrupted copy is redone.

use std::ffi::CString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use winit::platform::android::activity::ndk::asset::AssetManager;

const ROOT: &str = "windy_city";
const FILES: &str = "files.txt";
const STAMP: &str = "stamp.txt";

/// Copy Windy City into `dest` if it is missing or out of date. The folder,
/// or `None` if the APK has no campaign or the copy failed.
pub fn install(assets: &AssetManager, dest: &Path) -> Option<PathBuf> {
    let bundled = match read_asset(assets, STAMP) {
        Ok(s) => String::from_utf8_lossy(&s).trim().to_owned(),
        Err(e) => {
            log::warn!("no Windy City in this APK: {e}");
            return None;
        }
    };
    let installed = std::fs::read_to_string(dest.join(STAMP)).unwrap_or_default();
    if installed.trim() == bundled {
        return Some(dest.to_path_buf());
    }
    log::info!("installing Windy City ({bundled})");
    match copy_all(assets, dest, &bundled) {
        Ok(n) => {
            log::info!("installed {n} Windy City files");
            Some(dest.to_path_buf())
        }
        Err(e) => {
            log::error!("could not install Windy City: {e}");
            None
        }
    }
}

fn copy_all(assets: &AssetManager, dest: &Path, stamp: &str) -> io::Result<usize> {
    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    let list = read_asset(assets, FILES)?;
    let list = String::from_utf8_lossy(&list);
    let files = file_list(&list)?;
    for rel in &files {
        let bytes = read_asset(assets, rel)?;
        let path = dest.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes)?;
    }
    std::fs::write(dest.join(STAMP), stamp)?;
    Ok(files.len())
}

/// The paths in `files.txt`: relative, with no `..`, blank lines skipped.
fn file_list(text: &str) -> io::Result<Vec<&str>> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with('/') || line.split('/').any(|part| part == "..") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("bad path in {FILES}: {line}"),
            ));
        }
        out.push(line);
    }
    Ok(out)
}

fn read_asset(assets: &AssetManager, rel: &str) -> io::Result<Vec<u8>> {
    let name = CString::new(format!("{ROOT}/{rel}"))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut asset = assets
        .open(&name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{ROOT}/{rel}")))?;
    let mut bytes = Vec::new();
    asset.read_to_end(&mut bytes)?;
    Ok(bytes)
}
