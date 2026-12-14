//! The launcher's setup actions on Android. Packs arrive through the
//! system file picker ([`crate::picker`]), copied into the app's packs
//! folder, or through the app's external files folder (`adb push`).

use std::path::Path;

use ppc_app::{HostSetupAction, HostSetupResult, host};
use ppc_assets::packs;

pub fn setup(action: HostSetupAction) -> Result<Option<HostSetupResult>, String> {
    match action {
        HostSetupAction::PlayBuiltInWindy => host::play_built_in_windy(),
        HostSetupAction::OpenData {
            data,
            dataset,
            pack_id,
        } => host::open_data(data, dataset, &pack_id),
        HostSetupAction::RemovePath(path) => {
            packs::remove_pack_path(&path)?;
            delete_copy(&path);
            Ok(Some(HostSetupResult::Removed))
        }
        HostSetupAction::Dropped(path) => host::import_path(&path).inspect_err(|_| {
            // A picked copy that is not a pack is of no use to anyone.
            delete_copy(&path);
        }),
        HostSetupAction::ChooseArchive | HostSetupAction::ChooseFolder => {
            let dest = packs::payphone_packs_dir().ok_or("No app storage for packs.")?;
            let folder = matches!(action, HostSetupAction::ChooseFolder);
            crate::picker::pick(folder, dest)?;
            Ok(None)
        }
        HostSetupAction::OpenUrl(url) => {
            crate::browser::open_url(&url)?;
            Ok(None)
        }
    }
}

/// Delete `path` if it is the picker's copy, in the app's packs folder.
/// Packs elsewhere (the external files folder) are the player's to keep.
fn delete_copy(path: &Path) {
    let Some(dir) = packs::payphone_packs_dir() else {
        return;
    };
    let (Ok(dir), Ok(path)) = (dir.canonicalize(), path.canonicalize()) else {
        return;
    };
    if path == dir || !path.starts_with(&dir) {
        return;
    }
    let result = if path.is_dir() {
        std::fs::remove_dir_all(&path)
    } else {
        std::fs::remove_file(&path)
    };
    match result {
        Ok(()) => log::info!("deleted {}", path.display()),
        Err(e) => log::warn!("could not delete {}: {e}", path.display()),
    }
}
