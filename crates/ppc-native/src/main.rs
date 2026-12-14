//! `payphone-city`: Payphone City for desktop.
//!
//! Launches into the responsive Super Mario All-Stars style launcher menu by
//! default, scanning configured and standard local directories passively for
//! valid 1997-era `GTADATA/` packs while keeping Card 1 (Windy City '93) ready
//! to play immediately. Explicit `--data`, `--game`, `--level`, or
//! `--screenshot` flags launch directly as before.

mod remember;

use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use clap::Parser;
use ppc_assets::datapath::program_dirs;
use ppc_assets::packs;
use ppc_assets::{DataPath, DataPathError, DataPathOrigin, Dataset};

/// Payphone City: original campaign + local 1997-era data packs.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// The game: a folder containing GTADATA/, or the .rar or .zip it came
    /// in. Overrides PPC_DATA and ppc.local.toml.
    #[arg(long)]
    data: Option<PathBuf>,
    /// Which game: gta, london69, london61 or windy.
    #[arg(long, value_parser = Dataset::from_str)]
    game: Option<Dataset>,
    /// Mission script section to start in, e.g. 1, 102, 202 (London: 2, 3, 4).
    #[arg(long)]
    level: Option<u32>,
    /// Ignore HD packs and draw the original art.
    #[arg(long)]
    nohd: bool,
    /// Save the first frame as a PNG and quit (a smoke test). Never asks
    /// for the game.
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Window size in logical pixels, e.g. 1280x800.
    #[arg(long, default_value = "1280x800", value_parser = parse_size)]
    size: (u32, u32),
}

/// `WIDTHxHEIGHT`.
fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    let n = |v: &str| v.trim().parse::<u32>().ok().filter(|&n| n > 0);
    n(w).zip(n(h)).ok_or_else(|| format!("bad size {s}"))
}

/// An archive of the game in the program's folder.
fn beside_program() -> Option<DataPath> {
    let exe = std::env::current_exe().ok()?;
    for dir in program_dirs(&exe) {
        let (found, passed) = DataPath::find_beside(&dir);
        for e in passed {
            log::warn!("passed over: {e}");
        }
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The archive chosen last time, if it is still there and still good.
fn remembered() -> Option<DataPath> {
    let (archive, file) = remember::load()?;
    DataPath::check(&archive, DataPathOrigin::Remembered(file))
        .inspect_err(|e| log::warn!("the game chosen last time cannot be used: {e}"))
        .ok()
}

fn user_saved_data(configured: Option<DataPath>) -> Option<DataPath> {
    configured.or_else(beside_program).or_else(remembered)
}

fn setup(action: ppc_app::HostSetupAction) -> Result<Option<ppc_app::HostSetupResult>, String> {
    use ppc_app::{HostSetupAction, HostSetupResult, host};
    match action {
        HostSetupAction::PlayBuiltInWindy => host::play_built_in_windy(),
        HostSetupAction::OpenData {
            data,
            dataset,
            pack_id,
        } => host::open_data(data, dataset, &pack_id),
        HostSetupAction::RemovePath(path) => {
            packs::remove_pack_path(&path)?;
            remember::clear_if_matches(&path);
            Ok(Some(HostSetupResult::Removed))
        }
        HostSetupAction::OpenUrl(url) => host::open_url(&url),
        HostSetupAction::ChooseArchive
        | HostSetupAction::ChooseFolder
        | HostSetupAction::Dropped(_) => {
            let path = match action {
                HostSetupAction::Dropped(path) => Some(path),
                HostSetupAction::ChooseArchive => rfd::FileDialog::new()
                    .set_title("Select Data Pack Archive (.zip / .rar)")
                    .add_filter("Data pack archive", &["rar", "zip", "RAR", "ZIP"])
                    .pick_file(),
                HostSetupAction::ChooseFolder => rfd::FileDialog::new()
                    .set_title("Select Local Data Folder (Containing GTADATA)")
                    .pick_folder(),
                _ => None,
            };
            match path {
                Some(path) => host::import_path(&path),
                None => Ok(None),
            }
        }
    }
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_core=warn,wgpu_hal=warn,naga=warn"),
    )
    .init();
    let args = Args::parse();

    // Before any dialog: on macOS the event loop must own the application.
    let event_loop = match ppc_app::NativeLoop::new() {
        Ok(l) => l,
        Err(e) => {
            log::error!("{e}");
            return ExitCode::FAILURE;
        }
    };

    let configured = match DataPath::resolve(args.data.as_deref()) {
        Ok(d) => Some(d),
        // An explicit --data that is wrong is a hard error.
        Err(e) if args.data.is_some() => {
            log::error!("{e}");
            return ExitCode::FAILURE;
        }
        Err(DataPathError::NotConfigured) => None,
        Err(e) => {
            log::warn!("{e}");
            None
        }
    };
    let unattended = args.screenshot.is_some();
    let explicit_launch =
        args.data.is_some() || args.game.is_some() || args.level.is_some() || unattended;
    let has_windy_bundle = ppc_app::host::windy_bundle().is_some();

    let (folder_scan, initial_selected_id, data, default_game) = if explicit_launch {
        let mut default_game = Dataset::Gta;
        let saved = user_saved_data(configured);
        let data = if args.game == Some(Dataset::WindyCity) && args.data.is_none() {
            ppc_app::host::windy_bundle()
        } else {
            saved.or_else(|| {
                if args.game.is_none()
                    && let Some(d) = ppc_app::host::windy_bundle()
                {
                    default_game = Dataset::WindyCity;
                    Some(d)
                } else {
                    None
                }
            })
        };
        (None, None, data, default_game)
    } else {
        let cfg = packs::load_config();
        let focus = cfg.last_selected.clone();
        let legacy = remember::load().map(|(p, _)| p);
        let scan = move || ppc_app::host::discover_launcher_entries(configured, &cfg, legacy);
        (Some(scan), focus, None, Dataset::WindyCity)
    };

    if data.is_none() && unattended {
        log::error!(
            "no game chosen: select the game's .rar or .zip, put it beside the program, \
             or pass --data"
        );
        return ExitCode::FAILURE;
    }

    let config = ppc_app::AppConfig {
        data,
        setup: Some(setup),
        show_menu: args.game.is_none() && args.level.is_none() && !unattended,
        has_windy_bundle,
        touch_controls: false,
        phone_buzz: None,
        pad_host: None,
        launcher_entries: Vec::new(),
        initial_selected_id,
        game: args.game.unwrap_or(default_game),
        level: args.level.unwrap_or(1),
        no_hd: args.nohd,
        screenshot: args.screenshot,
        size: args.size,
    };
    let result = match folder_scan {
        Some(scan) => event_loop.run_with_folder_scan(config, scan),
        None => event_loop.run(config),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e}");
            ExitCode::FAILURE
        }
    }
}
