//! Which games are present in the data folder.
//!
//! Detection follows Carnage3D's `CarnageGame::DetectGameVersion`: London
//! 1969 is marked by `MISSUK.INI`, London 1961 by `missuke.ini`. Here the
//! London files sit in `GTADATA/UK/` beside the base game, as the
//! Director's Cut installs them.

use std::fmt;

use crate::source::AssetSource;

/// One playable game in the data folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dataset {
    /// Grand Theft Auto (1997): NYC, SANB, MIAMI.
    Gta,
    /// Mission Pack #1: London 1969.
    London69,
    /// Mission Pack #2: London 1961.
    London61,
    /// Original 1993 Chicago campaign: Windy City.
    WindyCity,
}

impl Dataset {
    pub const ALL: [Dataset; 4] = [
        Dataset::Gta,
        Dataset::London69,
        Dataset::London61,
        Dataset::WindyCity,
    ];

    /// The folder holding this game's maps, styles and text.
    pub fn base_dir(self) -> &'static str {
        match self {
            Dataset::Gta | Dataset::WindyCity => "GTADATA",
            Dataset::London69 | Dataset::London61 => "GTADATA/UK",
        }
    }

    /// The mission script, which also names each level's map and style.
    pub fn mission_ini(self) -> &'static str {
        match self {
            Dataset::Gta | Dataset::WindyCity => "GTADATA/MISSION.INI",
            Dataset::London69 => "GTADATA/UK/MISSUK.INI",
            Dataset::London61 => "GTADATA/UK/MISSUKE.INI",
        }
    }

    /// The CD-audio radio tracks, as Ogg files with a `CDAUDIO.DAT` cue sheet.
    pub fn music_dir(self) -> &'static str {
        match self {
            Dataset::Gta => "MUSIC/GTA",
            Dataset::London69 | Dataset::London61 => "MUSIC/LONDON",
            Dataset::WindyCity => "MUSIC/WINDY",
        }
    }
}

impl fmt::Display for Dataset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Dataset::Gta => "GTA",
            Dataset::London69 => "London 1969",
            Dataset::London61 => "London 1961",
            Dataset::WindyCity => "Windy City",
        })
    }
}

impl std::str::FromStr for Dataset {
    type Err = String;

    /// `gta`, `london69` (or `london`), `london61` and `windy` (`windy_city`, `windycity`, `windy-city`), any case.
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "gta" => Ok(Dataset::Gta),
            "london69" | "london" => Ok(Dataset::London69),
            "london61" => Ok(Dataset::London61),
            "windy" | "windy_city" | "windycity" | "windy-city" => Ok(Dataset::WindyCity),
            _ => Err(format!(
                "unknown game {s:?}: gta, london69, london61 or windy"
            )),
        }
    }
}

/// The games found in a data folder, and whether their music is there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Datasets {
    pub present: Vec<Dataset>,
    pub music: Vec<Dataset>,
}

impl Datasets {
    pub fn detect(src: &dyn AssetSource) -> Self {
        let mut d = Datasets::default();
        let has_windy =
            src.exists(Dataset::WindyCity.mission_ini()) && src.exists("GTADATA/WINDY.CMP");
        for ds in Dataset::ALL {
            let found = match ds {
                Dataset::WindyCity => has_windy,
                Dataset::Gta => {
                    src.exists(ds.mission_ini()) && (!has_windy || src.exists("GTADATA/NYC.CMP"))
                }
                Dataset::London69 | Dataset::London61 => src.exists(ds.mission_ini()),
            };
            if found {
                d.present.push(ds);
                if src.list(ds.music_dir()).is_ok_and(|l| !l.is_empty()) {
                    d.music.push(ds);
                }
            }
        }
        d
    }

    pub fn has(&self, ds: Dataset) -> bool {
        self.present.contains(&ds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::MemSource;

    #[test]
    fn detects_each_game_by_its_mission_script() {
        let mut m = MemSource::new();
        m.insert("GTADATA/mission.ini", vec![]);
        m.insert("GTADATA/UK/missuke.ini", vec![]);
        m.insert("MUSIC/GTA/Track02.ogg", vec![0]);
        let d = Datasets::detect(&m);
        assert_eq!(d.present, [Dataset::Gta, Dataset::London61]);
        assert_eq!(d.music, [Dataset::Gta]);
        assert!(!d.has(Dataset::London69));
        assert!(!d.has(Dataset::WindyCity));
    }

    #[test]
    fn windy_city_parses_and_detects() {
        for s in ["windy", "WINDY_CITY", "WindyCity", "windy-city"] {
            assert_eq!(s.parse::<Dataset>().unwrap(), Dataset::WindyCity);
        }
        assert_eq!(Dataset::WindyCity.to_string(), "Windy City");
        assert_eq!(Dataset::WindyCity.base_dir(), "GTADATA");
        assert_eq!(Dataset::WindyCity.mission_ini(), "GTADATA/MISSION.INI");
        assert_eq!(Dataset::WindyCity.music_dir(), "MUSIC/WINDY");

        let mut m = MemSource::new();
        m.insert("GTADATA/MISSION.INI", vec![]);
        m.insert("GTADATA/WINDY.CMP", vec![]);
        m.insert("MUSIC/WINDY/Track02.ogg", vec![0]);
        let d = Datasets::detect(&m);
        assert_eq!(d.present, [Dataset::WindyCity]);
        assert_eq!(d.music, [Dataset::WindyCity]);
    }
}
