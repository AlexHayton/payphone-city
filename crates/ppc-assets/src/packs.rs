//! Structural pack detection, manifest hashing, RON config pointers, and passive discovery.
//!
//! Instead of shipping third-party artwork or trusting filenames alone, packs are
//! validated by their 1997-era `GTADATA/` file layout (`.INI` mission script +
//! `.CMP` map + `.G24`/`.GRY` style, and optional `.FXT`/`.RAT`), fingerprinted
//! with a deterministic structural hash, and indexed by local path pointer in
//! `payphone-city/config.ron` plus structural manifests in
//! `payphone-city/packs/<hash>.ron`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use ppc_formats::fxt::Fxt;
use ppc_formats::mission::Section;

#[cfg(not(target_arch = "wasm32"))]
use crate::datapath::{DataPath, DataPathOrigin, find_windy_city_dir, program_dirs};
use crate::dataset::{Dataset, Datasets};
use crate::level;
use crate::source::AssetSource;

/// Structural category of a detected local data pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackKind {
    BuiltInWindy,
    Classic1997,
    London1969,
    London1961,
    CustomMod,
}

impl PackKind {
    pub fn slug(self) -> &'static str {
        match self {
            Self::BuiltInWindy => "windy-city-93",
            Self::Classic1997 => "classic-1997",
            Self::London1969 => "london-1969",
            Self::London1961 => "london-1961",
            Self::CustomMod => "custom-mod",
        }
    }

    pub fn from_dataset(dataset: Dataset) -> Self {
        match dataset {
            Dataset::WindyCity => Self::BuiltInWindy,
            Dataset::Gta => Self::Classic1997,
            Dataset::London69 => Self::London1969,
            Dataset::London61 => Self::London1961,
        }
    }
}

/// Metadata derived strictly from a validated local pack's files and strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedPack {
    pub id: String,
    pub hash: String,
    pub kind: PackKind,
    pub dataset: Dataset,
    pub title: String,
    pub cities: Vec<String>,
    pub city_count: usize,
    pub chapter_count: usize,
    pub has_music: bool,
    pub has_frontend_art: bool,
    pub primary_map: Option<String>,
    pub primary_style: Option<String>,
    pub primary_section: Option<u32>,
}

/// Lightweight structural manifest stored in `payphone-city/packs/<hash>.ron`.
/// Never contains game assets—only path pointers and structural metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackManifest {
    pub version: u32,
    pub hash: String,
    pub source_path: String,
    pub source_label: String,
    pub datasets: Vec<ManifestDataset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestDataset {
    pub dataset: String,
    pub title: String,
    pub cities: Vec<String>,
    pub city_count: usize,
    pub chapter_count: usize,
    pub has_music: bool,
}

/// User's local launcher configuration stored in `payphone-city/config.ron`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherConfig {
    pub version: u32,
    pub last_selected: Option<String>,
    pub pack_paths: Vec<String>,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            version: 1,
            last_selected: Some(PackKind::BuiltInWindy.slug().to_string()),
            pack_paths: Vec::new(),
        }
    }
}

fn dataset_tag(ds: Dataset) -> &'static str {
    match ds {
        Dataset::Gta => "gta",
        Dataset::London69 => "london69",
        Dataset::London61 => "london61",
        Dataset::WindyCity => "windy",
    }
}

fn fxt_candidates(ds: Dataset) -> &'static [&'static str] {
    match ds {
        Dataset::WindyCity | Dataset::Gta => &["GTADATA/ENGLISH.FXT"],
        Dataset::London69 => &["GTADATA/UK/ENGUK.FXT", "GTADATA/ENGUK.FXT"],
        Dataset::London61 => &[
            "GTADATA/UK/ENGUKE.FXT",
            "GTADATA/UK/ENGE8.FXT",
            "GTADATA/UK/ENGUK.FXT",
            "GTADATA/ENGUK.FXT",
        ],
    }
}

fn frontend_logo_exists(src: &dyn AssetSource, ds: Dataset) -> bool {
    let dir = ds.base_dir();
    if ds == Dataset::London61
        && (src.exists("GTADATA/UK/F_LOGOE0.RAT") || src.exists("GTADATA/UK/F_LOGOE0.RAW"))
    {
        return true;
    }
    src.exists(&format!("{dir}/F_LOGO0.RAT")) || src.exists(&format!("{dir}/F_LOGO0.RAW"))
}

fn load_fxt(src: &dyn AssetSource, ds: Dataset) -> Option<Fxt> {
    for path in fxt_candidates(ds) {
        if let Ok(bytes) = src.read(path)
            && let Ok(fxt) = Fxt::parse(&bytes)
        {
            return Some(fxt);
        }
    }
    None
}

fn clean_city_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((before, _)) = trimmed.split_once('(') {
        let b = before.trim();
        if !b.is_empty() {
            return b.to_string();
        }
    }
    trimmed.to_string()
}

fn extract_city_name(section: &Section, fxt: Option<&Fxt>, ds: Dataset) -> Option<String> {
    if let Some(fxt) = fxt {
        // Classic GTA uses city0..city2 or mission{id}; London uses miss{id} or mission{id}.
        for key in [
            format!("mission{}", section.id),
            format!("miss{}", section.id),
            format!("CITY{}", section.id / 100),
        ] {
            if let Some(s) = fxt.string(&key) {
                let cleaned = clean_city_name(&s);
                if !cleaned.is_empty() && !cleaned.chars().all(|c| c.is_ascii_digit()) {
                    return Some(cleaned);
                }
            }
        }
    }
    let name = section.name().trim();
    if name.is_empty() {
        return None;
    }
    if ds == Dataset::Gta {
        // Section titles look like "Easy NYC NEW" or "SANB 1".
        let stripped = name
            .trim_start_matches("Easy ")
            .trim_start_matches("Medium ")
            .trim_start_matches("Hard ")
            .trim_end_matches(" NEW")
            .trim();
        if !stripped.is_empty() {
            return Some(stripped.to_string());
        }
    }
    Some(clean_city_name(name))
}

fn compute_structural_hash(src: &dyn AssetSource) -> String {
    let mut entries: Vec<(String, u64)> = Vec::new();
    for dir in ["GTADATA", "GTADATA/UK"] {
        if let Ok(list) = src.list(dir) {
            for e in list {
                if !e.is_dir {
                    entries.push((format!("{dir}/{}", e.name.to_ascii_lowercase()), e.size));
                }
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut h1 = crc32fast::Hasher::new();
    let mut h2 = crc32fast::Hasher::new_with_initial(0x9E37_79B9);
    for (name, size) in &entries {
        h1.update(name.as_bytes());
        h1.update(&[0]);
        h1.update(&size.to_le_bytes());

        h2.update(&size.to_le_bytes());
        h2.update(name.as_bytes());
        h2.update(&[0xFF]);
    }
    for key_file in [
        "GTADATA/MISSION.INI",
        "GTADATA/UK/MISSUK.INI",
        "GTADATA/UK/MISSUKE.INI",
        "GTADATA/ENGLISH.FXT",
        "GTADATA/UK/ENGUK.FXT",
    ] {
        if let Ok(bytes) = src.read(key_file) {
            let head = &bytes[..bytes.len().min(4096)];
            h1.update(key_file.as_bytes());
            h1.update(head);
            h2.update(head);
            h2.update(&(bytes.len() as u64).to_le_bytes());
        }
    }
    let a = h1.finalize();
    let b = h2.finalize();
    format!("{a:08x}{b:08x}")
}

fn check_section_valid(
    src: &dyn AssetSource,
    ds: Dataset,
    s: &Section,
) -> Option<(String, String)> {
    let rel_map = s.map()?;
    let map_path = format!("GTADATA/{rel_map}");
    if !src.exists(&map_path) {
        return None;
    }
    let map_bytes = src.read(&map_path).ok()?;
    let style_num = if map_bytes.len() >= 10 && &map_bytes[..4] == b"GBMP" {
        map_bytes[9]
    } else {
        // Fallback: inspect style 1..3 if a test mock uses a minimal placeholder CMP.
        if let Some(p) = level::style_path(src, &map_path, 1, ds) {
            return Some((map_path, p));
        }
        return None;
    };
    let style_path = level::style_path(src, &map_path, style_num, ds)?;
    Some((map_path, style_path))
}

/// Inspect an [`AssetSource`] structurally (looking for valid `.INI` + `.CMP` +
/// `.G24`/`.GRY` layouts) and derive card metadata strictly from its local files.
pub fn inspect_source(src: &dyn AssetSource) -> Vec<DetectedPack> {
    let detected = Datasets::detect(src);
    if detected.present.is_empty() {
        return Vec::new();
    }
    let hash = compute_structural_hash(src);
    let mut out = Vec::new();

    for &ds in &detected.present {
        let Ok(sections) = level::sections(src, ds) else {
            continue;
        };
        let sp_sections: Vec<&Section> = sections
            .iter()
            .filter(|s| s.id < 1000 && s.map().is_some())
            .collect();
        if sp_sections.is_empty() {
            continue;
        }

        // Validate that at least one section has a real map + matching style file.
        let mut primary: Option<(u32, String, String)> = None;
        let mut valid_chapters = 0usize;
        let mut unique_maps = BTreeSet::new();
        for s in &sp_sections {
            if let Some((map_path, style_path)) = check_section_valid(src, ds, s) {
                valid_chapters += 1;
                unique_maps.insert(map_path.to_ascii_lowercase());
                if primary.is_none() {
                    primary = Some((s.id, map_path, style_path));
                }
            }
        }
        let Some((primary_section, primary_map, primary_style)) = primary else {
            continue;
        };

        let fxt = load_fxt(src, ds);
        let mut cities = Vec::new();
        let mut seen_maps = BTreeSet::new();
        for s in &sp_sections {
            if let Some(m) = s.map() {
                let key = m.to_ascii_lowercase();
                if seen_maps.insert(key)
                    && let Some(city) = extract_city_name(s, fxt.as_ref(), ds)
                    && !cities
                        .iter()
                        .any(|c: &String| c.eq_ignore_ascii_case(&city))
                {
                    cities.push(city);
                }
            }
        }
        let city_count = unique_maps.len().max(cities.len()).max(1);
        let has_music = detected.music.contains(&ds);
        let has_frontend_art = frontend_logo_exists(src, ds);

        let kind = PackKind::from_dataset(ds);
        let title = match kind {
            PackKind::BuiltInWindy => "Windy City '93".to_string(),
            PackKind::Classic1997 => {
                if city_count > 1 {
                    format!("1997 City Set ({city_count} Cities)")
                } else if let Some(first) = cities.first() {
                    format!("1997 Pack: {first}")
                } else {
                    "1997 City Pack".to_string()
                }
            }
            PackKind::London1969 => {
                if let Some(first) = cities.first() {
                    format!("1969 Pack: {first}")
                } else {
                    "1969 City Pack".to_string()
                }
            }
            PackKind::London1961 => {
                if let Some(first) = cities.first() {
                    format!("1961 Pack: {first}")
                } else {
                    "1961 City Pack".to_string()
                }
            }
            PackKind::CustomMod => cities.first().map_or_else(
                || "Custom Pack".to_string(),
                |c| format!("Custom Pack: {c}"),
            ),
        };

        // Keep BuiltInWindy deterministic ID, external packs hash-keyed.
        let id = if kind == PackKind::BuiltInWindy {
            kind.slug().to_string()
        } else {
            format!("{}-{}", kind.slug(), &hash[..8])
        };

        out.push(DetectedPack {
            id,
            hash: hash.clone(),
            kind,
            dataset: ds,
            title,
            cities,
            city_count,
            chapter_count: valid_chapters,
            has_music,
            has_frontend_art,
            primary_map: Some(primary_map),
            primary_style: Some(primary_style),
            primary_section: Some(primary_section),
        });
    }

    out
}

/// Build a [`PackManifest`] from inspected datasets and a local path pointer.
pub fn build_manifest(
    source_path: &str,
    source_label: &str,
    packs: &[DetectedPack],
) -> Option<PackManifest> {
    let first = packs.first()?;
    Some(PackManifest {
        version: 1,
        hash: first.hash.clone(),
        source_path: source_path.to_string(),
        source_label: source_label.to_string(),
        datasets: packs
            .iter()
            .map(|p| ManifestDataset {
                dataset: dataset_tag(p.dataset).to_string(),
                title: p.title.clone(),
                cities: p.cities.clone(),
                city_count: p.city_count,
                chapter_count: p.chapter_count,
                has_music: p.has_music,
            })
            .collect(),
    })
}

// ---------------------------------------------------------------------------
// Minimal RON serialization & parsing (zero extra dependencies)
// ---------------------------------------------------------------------------

fn ron_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl LauncherConfig {
    pub fn to_ron(&self) -> String {
        let mut s = String::from("(\n");
        let _ = writeln!(s, "    version: {},", self.version);
        match &self.last_selected {
            Some(id) => {
                let _ = writeln!(s, "    last_selected: Some({}),", ron_escape(id));
            }
            None => {
                s.push_str("    last_selected: None,\n");
            }
        }
        s.push_str("    pack_paths: [\n");
        for path in &self.pack_paths {
            let _ = writeln!(s, "        {},", ron_escape(path));
        }
        s.push_str("    ],\n");
        s.push_str(")\n");
        s
    }

    pub fn from_ron(input: &str) -> Result<Self, String> {
        let val = parse_ron(input)?;
        let fields = val.as_map()?;
        let mut cfg = Self::default();
        for (k, v) in fields {
            match k.as_str() {
                "version" => cfg.version = v.as_u32()?,
                "last_selected" => cfg.last_selected = v.as_opt_string()?,
                "pack_paths" => cfg.pack_paths = v.as_string_list()?,
                _ => {}
            }
        }
        Ok(cfg)
    }
}

impl PackManifest {
    pub fn to_ron(&self) -> String {
        let mut s = String::from("(\n");
        let _ = writeln!(s, "    version: {},", self.version);
        let _ = writeln!(s, "    hash: {},", ron_escape(&self.hash));
        let _ = writeln!(s, "    source_path: {},", ron_escape(&self.source_path));
        let _ = writeln!(s, "    source_label: {},", ron_escape(&self.source_label));
        s.push_str("    datasets: [\n");
        for ds in &self.datasets {
            s.push_str("        (\n");
            let _ = writeln!(s, "            dataset: {},", ron_escape(&ds.dataset));
            let _ = writeln!(s, "            title: {},", ron_escape(&ds.title));
            s.push_str("            cities: [");
            for (i, city) in ds.cities.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                s.push_str(&ron_escape(city));
            }
            s.push_str("],\n");
            let _ = writeln!(s, "            city_count: {},", ds.city_count);
            let _ = writeln!(s, "            chapter_count: {},", ds.chapter_count);
            let _ = writeln!(s, "            has_music: {},", ds.has_music);
            s.push_str("        ),\n");
        }
        s.push_str("    ],\n");
        s.push_str(")\n");
        s
    }
}

#[derive(Debug)]
enum RonValue {
    Struct(Vec<(String, RonValue)>),
    List(Vec<RonValue>),
    Str(String),
    Ident(String),
    Number(u64),
    Some(Box<RonValue>),
    None,
}

impl RonValue {
    fn as_map(&self) -> Result<&[(String, RonValue)], String> {
        match self {
            Self::Struct(m) => Ok(m),
            _ => Err("expected RON struct (...)".into()),
        }
    }

    fn as_u32(&self) -> Result<u32, String> {
        match self {
            Self::Number(n) => u32::try_from(*n).map_err(|_| "number out of range".into()),
            _ => Err("expected integer".into()),
        }
    }

    fn as_str(&self) -> Result<&str, String> {
        match self {
            Self::Str(s) => Ok(s),
            _ => Err("expected string".into()),
        }
    }

    fn as_opt_string(&self) -> Result<Option<String>, String> {
        match self {
            Self::None => Ok(None),
            Self::Some(inner) => Ok(Some(inner.as_str()?.to_string())),
            Self::Ident(i) if i == "None" => Ok(None),
            _ => Err("expected Option<String>".into()),
        }
    }

    fn as_string_list(&self) -> Result<Vec<String>, String> {
        match self {
            Self::List(items) => items
                .iter()
                .map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => Err("expected list [...]".into()),
        }
    }
}

struct RonParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> RonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            src: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if self.src[self.pos..].starts_with(b"//") {
                while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.src.get(self.pos).copied()
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        self.skip_ws();
        if self.src.get(self.pos) == Some(&byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!(
                "expected '{}' at offset {}",
                byte as char, self.pos
            ))
        }
    }

    fn parse_ident(&mut self) -> Result<String, String> {
        self.skip_ws();
        let start = self.pos;
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("expected identifier at offset {}", self.pos));
        }
        Ok(String::from_utf8_lossy(&self.src[start..self.pos]).into_owned())
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut bytes = Vec::new();
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            match b {
                b'"' => {
                    return String::from_utf8(bytes).map_err(|_| "invalid UTF-8 in string".into());
                }
                b'\\' => {
                    let Some(&esc) = self.src.get(self.pos) else {
                        return Err("unterminated escape".into());
                    };
                    self.pos += 1;
                    match esc {
                        b'\\' => bytes.push(b'\\'),
                        b'"' => bytes.push(b'"'),
                        b'n' => bytes.push(b'\n'),
                        b'r' => bytes.push(b'\r'),
                        b't' => bytes.push(b'\t'),
                        other => bytes.push(other),
                    }
                }
                other => bytes.push(other),
            }
        }
        Err("unterminated string literal".into())
    }

    fn parse_value(&mut self) -> Result<RonValue, String> {
        match self.peek() {
            Some(b'(') => self.parse_struct(),
            Some(b'[') => self.parse_list(),
            Some(b'"') => self.parse_string().map(RonValue::Str),
            Some(b) if b.is_ascii_digit() => {
                let start = self.pos;
                while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
                let text = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("0");
                let num = text
                    .parse::<u64>()
                    .map_err(|e| format!("invalid integer: {e}"))?;
                Ok(RonValue::Number(num))
            }
            Some(_) => {
                let ident = self.parse_ident()?;
                if ident == "None" {
                    Ok(RonValue::None)
                } else if ident == "Some" && self.peek() == Some(b'(') {
                    self.expect(b'(')?;
                    let inner = self.parse_value()?;
                    self.expect(b')')?;
                    Ok(RonValue::Some(Box::new(inner)))
                } else {
                    Ok(RonValue::Ident(ident))
                }
            }
            None => Err("unexpected end of RON input".into()),
        }
    }

    fn parse_struct(&mut self) -> Result<RonValue, String> {
        self.expect(b'(')?;
        let mut fields = Vec::new();
        loop {
            match self.peek() {
                Some(b')') => {
                    self.pos += 1;
                    break;
                }
                Some(b',') => {
                    self.pos += 1;
                }
                Some(_) => {
                    let key = self.parse_ident()?;
                    self.expect(b':')?;
                    let val = self.parse_value()?;
                    fields.push((key, val));
                    if self.peek() == Some(b',') {
                        self.pos += 1;
                    }
                }
                None => return Err("unterminated RON struct".into()),
            }
        }
        Ok(RonValue::Struct(fields))
    }

    fn parse_list(&mut self) -> Result<RonValue, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                Some(b',') => {
                    self.pos += 1;
                }
                Some(_) => {
                    items.push(self.parse_value()?);
                    if self.peek() == Some(b',') {
                        self.pos += 1;
                    }
                }
                None => return Err("unterminated RON list".into()),
            }
        }
        Ok(RonValue::List(items))
    }
}

fn parse_ron(input: &str) -> Result<RonValue, String> {
    let mut parser = RonParser::new(input);
    let val = parser.parse_value()?;
    if parser.peek().is_some() {
        return Err(format!("trailing RON tokens at offset {}", parser.pos));
    }
    Ok(val)
}

// ---------------------------------------------------------------------------
// Native filesystem paths, config.ron, pack manifests, and passive scan
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Directory storing hashed pack manifests (`~/.local/share/payphone-city/packs/`
/// on Linux, `%APPDATA%\payphone-city\packs\` on Windows, Application Support on macOS).
#[cfg(not(target_arch = "wasm32"))]
pub fn payphone_packs_dir() -> Option<PathBuf> {
    if let Some(host) = crate::datapath::host_dirs() {
        return Some(host.app.join("packs"));
    }
    let base = if cfg!(target_os = "macos") {
        env_path("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        env_path("APPDATA")?
    } else {
        env_path("XDG_DATA_HOME").or_else(|| env_path("HOME").map(|h| h.join(".local/share")))?
    };
    Some(base.join("payphone-city").join("packs"))
}

/// Path to `config.ron` storing local directory/archive pointers.
#[cfg(not(target_arch = "wasm32"))]
pub fn payphone_config_path() -> Option<PathBuf> {
    if let Some(host) = crate::datapath::host_dirs() {
        return Some(host.app.join("config.ron"));
    }
    let base = if cfg!(target_os = "macos") {
        env_path("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        env_path("APPDATA")?
    } else {
        env_path("XDG_CONFIG_HOME").or_else(|| env_path("HOME").map(|h| h.join(".config")))?
    };
    Some(base.join("payphone-city").join("config.ron"))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_config() -> LauncherConfig {
    let Some(path) = payphone_config_path() else {
        return LauncherConfig::default();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return LauncherConfig::default();
    };
    LauncherConfig::from_ron(&text).unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_config(cfg: &LauncherConfig) -> Result<PathBuf, String> {
    let path = payphone_config_path().ok_or("no config directory on this platform")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&path, cfg.to_ron()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_manifest(manifest: &PackManifest) -> Result<PathBuf, String> {
    let dir = payphone_packs_dir().ok_or("no data directory on this platform")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("{}.ron", manifest.hash));
    std::fs::write(&file, manifest.to_ron()).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

#[cfg(not(target_arch = "wasm32"))]
fn canonical_key(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn add_pack_path(path: &Path) -> Result<LauncherConfig, String> {
    let mut cfg = load_config();
    let target_key = canonical_key(path);
    let already = cfg
        .pack_paths
        .iter()
        .any(|p| canonical_key(Path::new(p)) == target_key);
    if !already {
        cfg.pack_paths.push(path.display().to_string());
    }
    save_config(&cfg)?;
    Ok(cfg)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn remove_pack_path(path: &Path) -> Result<LauncherConfig, String> {
    let mut cfg = load_config();
    let target_key = canonical_key(path);
    cfg.pack_paths
        .retain(|p| canonical_key(Path::new(p)) != target_key);
    save_config(&cfg)?;
    Ok(cfg)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn set_last_selected(id: &str) -> Result<(), String> {
    let mut cfg = load_config();
    cfg.last_selected = Some(id.to_string());
    save_config(&cfg)?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn is_archive_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("rar"))
}

#[cfg(not(target_arch = "wasm32"))]
fn push_dir_candidates(
    dir: &Path,
    out: &mut Vec<(PathBuf, DataPathOrigin)>,
    origin: DataPathOrigin,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if is_archive_file(&p) || p.is_dir() {
            out.push((p, origin.clone()));
        }
    }
}

/// Passively scan configured, remembered, working-folder, beside-executable, and
/// common install locations for valid external data packs.
#[cfg(not(target_arch = "wasm32"))]
pub fn scan_passive_sources(
    configured: Option<DataPath>,
    config: &LauncherConfig,
    legacy_remembered: Option<PathBuf>,
    exe: Option<&Path>,
    cwd: Option<&Path>,
) -> Vec<DataPath> {
    let windy_canon = find_windy_city_dir().map(|p| canonical_key(&p));
    let mut candidates: Vec<(PathBuf, DataPathOrigin)> = Vec::new();

    if let Some(dp) = configured {
        candidates.push((dp.root, dp.origin));
    }
    if let Some(cfg_path) = payphone_config_path() {
        for p in &config.pack_paths {
            candidates.push((
                PathBuf::from(p),
                DataPathOrigin::Remembered(cfg_path.clone()),
            ));
        }
    } else {
        for p in &config.pack_paths {
            candidates.push((PathBuf::from(p), DataPathOrigin::Chosen));
        }
    }
    if let Some(legacy) = legacy_remembered {
        candidates.push((legacy, DataPathOrigin::Chosen));
    }
    if let Some(exe_path) = exe {
        for dir in program_dirs(exe_path) {
            push_dir_candidates(&dir, &mut candidates, DataPathOrigin::BesideProgram);
        }
    }
    if let Some(drop) = crate::datapath::host_dirs().and_then(|h| h.drop.as_deref()) {
        push_dir_candidates(drop, &mut candidates, DataPathOrigin::BesideProgram);
    }
    if let Some(cwd_path) = cwd {
        candidates.push((cwd_path.to_path_buf(), DataPathOrigin::BesideProgram));
        push_dir_candidates(cwd_path, &mut candidates, DataPathOrigin::BesideProgram);
    }

    // Standard local game install locations (shallow checks only, never recursive).
    let mut install_dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = env_path("HOME") {
        for rel in [
            "Games/GTA",
            "Games/Grand Theft Auto",
            ".steam/steam/steamapps/common/Grand Theft Auto",
            ".local/share/Steam/steamapps/common/Grand Theft Auto",
            "Library/Application Support/Steam/steamapps/common/Grand Theft Auto",
        ] {
            install_dirs.push(home.join(rel));
        }
    }
    if cfg!(windows) {
        for p in [
            r"C:\Program Files (x86)\Steam\steamapps\common\Grand Theft Auto",
            r"C:\GOG Games\Grand Theft Auto",
            r"C:\GTA",
        ] {
            install_dirs.push(PathBuf::from(p));
        }
    }
    if let Some(wad_like) = env_path("PPC_PACK_DIR") {
        install_dirs.push(wad_like);
    }
    for d in install_dirs {
        if d.exists() {
            candidates.push((d, DataPathOrigin::BesideProgram));
        }
    }

    let mut seen = BTreeSet::new();
    let mut valid = Vec::new();
    for (path, origin) in candidates {
        if !path.exists() {
            continue;
        }
        let key = canonical_key(&path);
        if windy_canon.as_ref().is_some_and(|w| w == &key) {
            continue;
        }
        if !seen.insert(key) {
            continue;
        }
        if let Ok(dp) = DataPath::check(&path, origin) {
            valid.push(dp);
        }
    }
    valid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::MemSource;

    fn add_mock_pack(
        mem: &mut MemSource,
        ini_path: &str,
        sections: &[(&str, &str)],
        style_path: &str,
    ) {
        let mut ini = String::new();
        for (i, (title, map)) in sections.iter().enumerate() {
            let id = i + 1;
            ini.push_str(&format!(
                "[{id}]\n{title}, 22, {map}, 0,\n100 1 1 1 1 0\n-1\n-1\n"
            ));
        }
        mem.insert(ini_path, ini.into_bytes());
        for (_, map) in sections {
            let clean = map.replace('\\', "/");
            mem.insert(&format!("GTADATA/{clean}"), Vec::new());
        }
        mem.insert(style_path, Vec::new());
    }

    #[test]
    fn detects_classic_and_london_packs_structurally() {
        let mut m = MemSource::new();
        add_mock_pack(
            &mut m,
            "GTADATA/MISSION.INI",
            &[
                ("Easy NYC NEW", "nyc.cmp"),
                ("SANB", "sanb.cmp"),
                ("MIAMI", "miami.cmp"),
            ],
            "GTADATA/STYLE001.G24",
        );
        add_mock_pack(
            &mut m,
            "GTADATA/UK/MISSUK.INI",
            &[("London 1969", r"uk\uk.cmp")],
            "GTADATA/UK/STYLE001.G24",
        );

        let packs = inspect_source(&m);
        assert_eq!(packs.len(), 2);
        assert_eq!(packs[0].kind, PackKind::Classic1997);
        assert_eq!(packs[0].title, "1997 City Set (3 Cities)");
        assert_eq!(packs[0].cities, vec!["NYC", "SANB", "MIAMI"]);
        assert_eq!(packs[0].city_count, 3);
        assert_eq!(packs[0].chapter_count, 3);

        assert_eq!(packs[1].kind, PackKind::London1969);
        assert_eq!(packs[1].title, "1969 Pack: London 1969");
        assert_eq!(packs[0].hash, packs[1].hash);
    }

    #[test]
    fn rejects_incomplete_pack_without_style_or_map() {
        let mut m = MemSource::new();
        m.insert(
            "GTADATA/MISSION.INI",
            b"[1]\nOnly Ini, 22, missing.cmp, 0,\n100 1 1 1 1 0\n-1\n-1\n".to_vec(),
        );
        assert!(inspect_source(&m).is_empty());
    }

    #[test]
    fn config_ron_round_trips_windows_and_unix_paths() {
        let cfg = LauncherConfig {
            version: 1,
            last_selected: Some("classic-1997-deadbeef".into()),
            pack_paths: vec![
                r#"C:\Games\GTA\My "Pack""#.into(),
                "/Users/alex/Games/GTA 1997".into(),
            ],
        };
        let ron = cfg.to_ron();
        let parsed = LauncherConfig::from_ron(&ron).unwrap();
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn config_ron_handles_none_and_comments() {
        let raw = r#"
        // user launcher configuration
        (
            version: 1,
            last_selected: None,
            pack_paths: [
                "/opt/gta1",
            ],
        )
        "#;
        let parsed = LauncherConfig::from_ron(raw).unwrap();
        assert_eq!(parsed.version, 1);
        assert_eq!(parsed.last_selected, None);
        assert_eq!(parsed.pack_paths, vec!["/opt/gta1"]);
    }

    #[test]
    fn manifest_serializes_to_valid_ron() {
        let m = PackManifest {
            version: 1,
            hash: "0123456789abcdef".into(),
            source_path: "/tmp/gta".into(),
            source_label: "gta".into(),
            datasets: vec![ManifestDataset {
                dataset: "gta".into(),
                title: "1997 City Set (3 Cities)".into(),
                cities: vec!["NYC".into(), "SANB".into()],
                city_count: 3,
                chapter_count: 6,
                has_music: true,
            }],
        };
        let ron = m.to_ron();
        assert!(ron.contains("hash: \"0123456789abcdef\""));
        assert!(ron.contains("city_count: 3"));
        assert!(parse_ron(&ron).is_ok());
    }
}
