//! Launcher work shared by the hosts that run the game from local files:
//! the desktop program and the Android app. Finding the bundled Windy City
//! campaign, turning data folders and archives into launcher cards, and the
//! setup actions that need no file dialog.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ppc_assets::packs;
use ppc_assets::{DataPath, DataPathOrigin, Dataset};

use crate::{HostSetupResult, LauncherEntry};

/// The bundled Windy City campaign, if it is packed and usable.
pub fn windy_bundle() -> Option<DataPath> {
    ppc_assets::find_windy_city_dir().and_then(|dir| {
        DataPath::check(&dir, DataPathOrigin::BesideProgram)
            .inspect_err(|e| {
                log::warn!("Windy City data at {} cannot be used: {e}", dir.display());
            })
            .ok()
    })
}

/// The name a launcher card shows for where its data came from.
pub fn source_label(dp: &DataPath) -> String {
    dp.root
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| dp.root.display().to_string())
}

/// One launcher card per game found in `dp`, skipping any already `seen`.
pub fn pack_entries(
    dp: &DataPath,
    removable: bool,
    seen: &mut BTreeSet<(String, String)>,
) -> Vec<LauncherEntry> {
    let Ok(src) = dp.open() else {
        return Vec::new();
    };
    let detected = packs::inspect_source(src.as_ref());
    let external: Vec<_> = detected
        .into_iter()
        .filter(|p| p.dataset != Dataset::WindyCity)
        .collect();
    if external.is_empty() {
        return Vec::new();
    }

    let label = source_label(dp);
    let source_key = dp.root.display().to_string();
    if let Some(manifest) = packs::build_manifest(&source_key, &label, &external)
        && let Err(e) = packs::write_manifest(&manifest)
    {
        log::warn!("could not write pack manifest: {e}");
    }

    let mut out = Vec::new();
    for pack in external {
        let dedup_key = (format!("{:?}", pack.dataset), pack.hash.clone());
        if !seen.insert(dedup_key) {
            continue;
        }
        let preview = Some(crate::generate_pack_preview(src.as_ref(), &pack));
        out.push(LauncherEntry {
            source_key: source_key.clone(),
            source_label: label.clone(),
            data: dp.clone(),
            pack,
            preview,
            removable,
        });
    }
    out
}

/// Launcher cards for every game found passively: `configured`, the paths
/// in `cfg`, `legacy` (the desktop's older remembered archive), the host's
/// drop folder, and the program and working folders.
pub fn discover_launcher_entries(
    configured: Option<DataPath>,
    cfg: &packs::LauncherConfig,
    legacy: Option<PathBuf>,
) -> Vec<LauncherEntry> {
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    let sources =
        packs::scan_passive_sources(configured, cfg, legacy, exe.as_deref(), cwd.as_deref());

    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for dp in sources {
        let removable = matches!(
            dp.origin,
            DataPathOrigin::Chosen | DataPathOrigin::Remembered(_)
        );
        entries.extend(pack_entries(&dp, removable, &mut seen));
    }
    entries
}

/// [`crate::HostSetupAction::PlayBuiltInWindy`].
pub fn play_built_in_windy() -> Result<Option<HostSetupResult>, String> {
    let data = windy_bundle().ok_or_else(|| {
        "Windy City '93 data is not packed yet. Run `cargo run -p ppc-tool -- pack campaigns/windy_city`."
            .to_string()
    })?;
    let _ = packs::set_last_selected(packs::PackKind::BuiltInWindy.slug());
    Ok(Some(HostSetupResult::Launch {
        data,
        game: Dataset::WindyCity,
    }))
}

/// [`crate::HostSetupAction::OpenData`].
pub fn open_data(
    data: DataPath,
    dataset: Dataset,
    pack_id: &str,
) -> Result<Option<HostSetupResult>, String> {
    let _ = packs::set_last_selected(pack_id);
    Ok(Some(HostSetupResult::Launch {
        data,
        game: dataset,
    }))
}

/// Add the game data at `path` (a folder or archive the player chose) to
/// the launcher, and remember it for next time.
pub fn import_path(path: &Path) -> Result<Option<HostSetupResult>, String> {
    let data = DataPath::check(path, DataPathOrigin::Chosen).map_err(|e| e.to_string())?;
    let mut seen = BTreeSet::new();
    let entries = pack_entries(&data, true, &mut seen);
    if entries.is_empty() {
        return Err(
            "No valid 1997-era GTADATA pack (.INI, .CMP, .G24/.GRY) found in that location.".into(),
        );
    }
    if let Err(e) = packs::add_pack_path(&data.root) {
        log::warn!("Could not save config.ron pointer: {e}");
    }
    let focus_id = entries.first().map(|e| e.pack.id.clone());
    Ok(Some(HostSetupResult::Imported { entries, focus_id }))
}

/// Open a web URL in the desktop's default browser without blocking the game.
#[cfg(not(target_os = "android"))]
pub fn open_url(url: &str) -> Result<Option<HostSetupResult>, String> {
    crate::validate_http_url(url)?;
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler").arg(url);
        c
    };
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.spawn()
        .map_err(|e| format!("Could not open browser for {url}: {e}"))?;
    Ok(None)
}
