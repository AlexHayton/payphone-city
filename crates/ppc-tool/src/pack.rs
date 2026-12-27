//! `ppc-tool pack <campaign_dir>`: compile original campaign sources into
//! runnable `GTADATA/` and `MUSIC/WINDY/` assets.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use ppc_formats::cmp::{Block, BlockPos, Cmp, CmpBuilder, District, StartupObject};
use ppc_formats::fon::{Font, Glyph};
use ppc_formats::fxt::{Fxt, FxtEntry};
use ppc_formats::mission;
use ppc_formats::screen::{self, Image as ScreenImage, Palette};
use ppc_formats::sdt::{SampleFormat, SoundBank};
use ppc_formats::style::{
    CAR_REMAPS, CarDoor, CarInfo, ObjectInfo, PED_REMAP_TABLES, PED_REMAPS, SpriteCategory, Style,
    StyleBuilder, TILE_AREA, TILE_DIM, TileAnimation,
};
use serde::Deserialize;

/// Run `ppc-tool pack <campaign_dir>`.
pub fn pack(campaign_dir: &Path) -> Result<()> {
    let src_dir = campaign_dir.join("src");
    anyhow::ensure!(
        src_dir.is_dir(),
        "missing source directory {}",
        src_dir.display()
    );
    let dist_dir = campaign_dir.join("dist");
    let gtadata = dist_dir.join("GTADATA");
    let audio_out = gtadata.join("AUDIO");
    let music_out = dist_dir.join("MUSIC").join("WINDY");
    fs::create_dir_all(&audio_out)?;
    fs::create_dir_all(&music_out)?;

    ensure_audio_generated(campaign_dir)?;

    let fonts_count = pack_fonts(&src_dir.join("fonts"), &gtadata)?;
    let menu_count = pack_menu(&src_dir.join("menu"), &gtadata)?;
    let audio_banks = pack_audio(campaign_dir, &audio_out, &music_out)?;
    let style_tiles = pack_style(&src_dir, &gtadata)?;
    let cmp_blocks = pack_map(&src_dir, &gtadata)?;
    let fxt_count = pack_mission(&src_dir.join("missions"), &gtadata)?;

    println!(
        "packed {} -> {}\n  fonts: {fonts_count}, menu screens: {menu_count}, audio banks: {audio_banks}\n  style tiles: {style_tiles}, map blocks: {cmp_blocks}, FXT entries: {fxt_count}",
        campaign_dir.display(),
        dist_dir.display()
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Auto-invoke audio generator when build/audio is missing
// ---------------------------------------------------------------------------

fn ensure_audio_generated(campaign_dir: &Path) -> Result<()> {
    let build_audio = campaign_dir.join("build").join("audio");
    let music_src = campaign_dir.join("src").join("music");
    let ready = ["level000", "level001", "vocalcom"]
        .iter()
        .all(|b| build_audio.join(b).join("manifest.json").is_file())
        && [
            "Track02.ogg",
            "Track03.ogg",
            "Track04.ogg",
            "Track05.ogg",
            "CDAUDIO.DAT",
        ]
        .iter()
        .all(|f| music_src.join(f).is_file());
    if ready {
        return Ok(());
    }
    let abs_campaign =
        fs::canonicalize(campaign_dir).unwrap_or_else(|_| campaign_dir.to_path_buf());
    let script = abs_campaign
        .ancestors()
        .map(|a| a.join("tools/windy_gen/gen_audio.py"))
        .find(|p| p.is_file())
        .context("build/audio missing and could not locate tools/windy_gen/gen_audio.py")?;
    println!("running {} to synthesize audio...", script.display());
    let candidates: &[&str] = if cfg!(windows) {
        &["python", "py", "python3"]
    } else {
        &["python3", "python"]
    };
    let mut last_err = None;
    let mut status = None;
    for exe in candidates {
        match Command::new(exe).arg(&script).status() {
            Ok(s) => {
                status = Some(s);
                break;
            }
            Err(e) => last_err = Some((exe, e)),
        }
    }
    let status = match status {
        Some(s) => s,
        None => {
            let (exe, e) = last_err.expect("candidates is non-empty");
            return Err(e).with_context(|| format!("spawning {exe} {}", script.display()));
        }
    };
    anyhow::ensure!(status.success(), "gen_audio.py exited with {status}");
    Ok(())
}

// ---------------------------------------------------------------------------
// Minimal pure-Rust JSON value parser (avoids adding serde_json to Cargo.lock)
// ---------------------------------------------------------------------------

mod json {
    use std::collections::BTreeMap;

    use anyhow::{Result, bail};

    #[derive(Debug, Clone)]
    pub enum Value {
        Null,
        Bool(bool),
        Number(f64),
        Str(String),
        Array(Vec<Value>),
        Object(BTreeMap<String, Value>),
    }

    impl Value {
        pub fn as_obj(&self) -> Result<&BTreeMap<String, Value>> {
            match self {
                Value::Object(m) => Ok(m),
                _ => bail!("expected JSON object"),
            }
        }
        pub fn as_arr(&self) -> Result<&[Value]> {
            match self {
                Value::Array(a) => Ok(a),
                _ => bail!("expected JSON array"),
            }
        }
        pub fn as_str(&self) -> Result<&str> {
            match self {
                Value::Str(s) => Ok(s),
                _ => bail!("expected JSON string"),
            }
        }
        pub fn as_bool(&self) -> Result<bool> {
            match self {
                Value::Bool(b) => Ok(*b),
                _ => bail!("expected JSON bool"),
            }
        }
        pub fn as_usize(&self) -> Result<usize> {
            match self {
                Value::Number(n) if *n >= 0.0 => Ok(*n as usize),
                _ => bail!("expected non-negative JSON integer"),
            }
        }
        pub fn as_i64(&self) -> Result<i64> {
            match self {
                Value::Number(n) => Ok(*n as i64),
                _ => bail!("expected JSON integer"),
            }
        }
        pub fn get(&self, key: &str) -> Result<&Value> {
            self.as_obj()?
                .get(key)
                .ok_or_else(|| anyhow::anyhow!("missing JSON key {key:?}"))
        }
    }

    pub fn parse(src: &str) -> Result<Value> {
        let mut p = Parser {
            bytes: src.as_bytes(),
            pos: 0,
        };
        let v = p.value()?;
        p.ws();
        if p.pos != p.bytes.len() {
            bail!("trailing JSON bytes at {}", p.pos);
        }
        Ok(v)
    }

    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> Parser<'a> {
        fn ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }
        fn peek(&mut self) -> Option<u8> {
            self.ws();
            self.bytes.get(self.pos).copied()
        }
        fn next(&mut self) -> Result<u8> {
            let b = *self
                .bytes
                .get(self.pos)
                .ok_or_else(|| anyhow::anyhow!("unexpected EOF in JSON"))?;
            self.pos += 1;
            Ok(b)
        }
        fn value(&mut self) -> Result<Value> {
            match self.peek() {
                Some(b'{') => self.object(),
                Some(b'[') => self.array(),
                Some(b'"') => Ok(Value::Str(self.string()?)),
                Some(b't') => {
                    self.expect(b"true")?;
                    Ok(Value::Bool(true))
                }
                Some(b'f') => {
                    self.expect(b"false")?;
                    Ok(Value::Bool(false))
                }
                Some(b'n') => {
                    self.expect(b"null")?;
                    Ok(Value::Null)
                }
                Some(b'-' | b'0'..=b'9') => self.number(),
                Some(c) => bail!("unexpected JSON byte {c:#x} at {}", self.pos),
                None => bail!("empty JSON"),
            }
        }
        fn expect(&mut self, lit: &[u8]) -> Result<()> {
            if self.bytes[self.pos..].starts_with(lit) {
                self.pos += lit.len();
                Ok(())
            } else {
                bail!("expected {:?} at {}", std::str::from_utf8(lit), self.pos)
            }
        }
        fn string(&mut self) -> Result<String> {
            assert_eq!(self.next()?, b'"');
            let mut s = String::new();
            loop {
                match self.next()? {
                    b'"' => return Ok(s),
                    b'\\' => match self.next()? {
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        b'/' => s.push('/'),
                        b'b' => s.push('\x08'),
                        b'f' => s.push('\x0c'),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(
                                self.bytes
                                    .get(self.pos..self.pos + 4)
                                    .ok_or_else(|| anyhow::anyhow!("short \\u escape"))?,
                            )?;
                            let code = u32::from_str_radix(hex, 16)?;
                            self.pos += 4;
                            s.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                        e => bail!("unsupported JSON escape \\{}", e as char),
                    },
                    b => s.push(b as char),
                }
            }
        }
        fn number(&mut self) -> Result<Value> {
            let start = self.pos;
            if self.bytes.get(self.pos) == Some(&b'-') {
                self.pos += 1;
            }
            while self.pos < self.bytes.len()
                && matches!(
                    self.bytes[self.pos],
                    b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
                )
            {
                self.pos += 1;
            }
            let s = std::str::from_utf8(&self.bytes[start..self.pos])?;
            Ok(Value::Number(s.parse()?))
        }
        fn array(&mut self) -> Result<Value> {
            assert_eq!(self.next()?, b'[');
            let mut out = Vec::new();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(Value::Array(out));
            }
            loop {
                out.push(self.value()?);
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(Value::Array(out));
                    }
                    _ => bail!("expected ',' or ']' at {}", self.pos),
                }
            }
        }
        fn object(&mut self) -> Result<Value> {
            assert_eq!(self.next()?, b'{');
            let mut map = BTreeMap::new();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(Value::Object(map));
            }
            loop {
                self.ws();
                let key = self.string()?;
                if self.peek() != Some(b':') {
                    bail!("expected ':' at {}", self.pos);
                }
                self.pos += 1;
                let val = self.value()?;
                map.insert(key, val);
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(Value::Object(map));
                    }
                    _ => bail!("expected ',' or '}}' at {}", self.pos),
                }
            }
        }
    }
}

fn read_json(path: &Path) -> Result<json::Value> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    json::parse(&text).with_context(|| format!("parsing JSON {}", path.display()))
}

// ---------------------------------------------------------------------------
// PNG loading & palette quantization
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct RgbaImage {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

impl RgbaImage {
    fn crop(&self, x0: usize, y0: usize, w: usize, h: usize) -> RgbaImage {
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let sy = y0 + y;
            for x in 0..w {
                let sx = x0 + x;
                if sx < self.width && sy < self.height {
                    pixels.push(self.pixels[sy * self.width + sx]);
                } else {
                    pixels.push([0, 0, 0, 0]);
                }
            }
        }
        RgbaImage {
            width: w,
            height: h,
            pixels,
        }
    }
}

fn read_png_rgba(path: &Path) -> Result<RgbaImage> {
    let file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .with_context(|| format!("decoding PNG header {}", path.display()))?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buf)?;
    let w = info.width as usize;
    let h = info.height as usize;
    let data = &buf[..info.buffer_size()];
    let mut pixels = Vec::with_capacity(w * h);
    match info.color_type {
        png::ColorType::Rgba => {
            for &[r, g, b, a] in data.as_chunks::<4>().0 {
                pixels.push([r, g, b, a]);
            }
        }
        png::ColorType::Rgb => {
            for &[r, g, b] in data.as_chunks::<3>().0 {
                pixels.push([r, g, b, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for &[l, a] in data.as_chunks::<2>().0 {
                pixels.push([l, l, l, a]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in data {
                pixels.push([g, g, g, 255]);
            }
        }
        other => bail!("{}: unsupported PNG color type {other:?}", path.display()),
    }
    Ok(RgbaImage {
        width: w,
        height: h,
        pixels,
    })
}

/// Quantize a set of RGB colors (weighted by frequency) into `max_colors` slots
/// using deterministic median-cut. If the unique colors fit within `max_colors`,
/// returns them losslessly.
fn median_cut(counts: &HashMap<[u8; 3], usize>, max_colors: usize) -> Vec<[u8; 3]> {
    if counts.is_empty() || max_colors == 0 {
        return Vec::new();
    }
    let mut unique: Vec<([u8; 3], usize)> = counts.iter().map(|(&c, &n)| (c, n)).collect();
    unique.sort_by_key(|&(c, _)| c);
    if unique.len() <= max_colors {
        return unique.into_iter().map(|(c, _)| c).collect();
    }

    let mut buckets: Vec<Vec<([u8; 3], usize)>> = vec![unique];
    while buckets.len() < max_colors {
        // Pick the bucket with the largest channel span (weighted to avoid splitting 1-color buckets).
        let Some((best_idx, best_axis)) = buckets
            .iter()
            .enumerate()
            .filter(|(_, b)| b.len() > 1)
            .map(|(i, b)| {
                let (mut rmin, mut rmax) = (255u8, 0u8);
                let (mut gmin, mut gmax) = (255u8, 0u8);
                let (mut bmin, mut bmax) = (255u8, 0u8);
                for &(c, _) in b {
                    rmin = rmin.min(c[0]);
                    rmax = rmax.max(c[0]);
                    gmin = gmin.min(c[1]);
                    gmax = gmax.max(c[1]);
                    bmin = bmin.min(c[2]);
                    bmax = bmax.max(c[2]);
                }
                let spans = [rmax - rmin, gmax - gmin, bmax - bmin];
                let axis = if spans[0] >= spans[1] && spans[0] >= spans[2] {
                    0
                } else if spans[1] >= spans[2] {
                    1
                } else {
                    2
                };
                (i, axis, spans[axis])
            })
            .max_by_key(|&(_, _, span)| span)
            .map(|(i, a, _)| (i, a))
        else {
            break;
        };

        let mut bucket = buckets.swap_remove(best_idx);
        bucket.sort_by_key(|&(c, _)| (c[best_axis], c));
        let total: usize = bucket.iter().map(|&(_, n)| n).sum();
        let mut acc = 0usize;
        let mut split = 1usize;
        for (i, &(_, n)) in bucket.iter().enumerate() {
            acc += n;
            if acc * 2 >= total && i + 1 < bucket.len() {
                split = (i + 1).max(1);
                break;
            }
        }
        let right = bucket.split_off(split);
        buckets.push(bucket);
        buckets.push(right);
    }

    buckets
        .into_iter()
        .map(|b| {
            let (mut sr, mut sg, mut sb, mut tot) = (0u64, 0u64, 0u64, 0u64);
            for (c, n) in b {
                let w = n as u64;
                sr += u64::from(c[0]) * w;
                sg += u64::from(c[1]) * w;
                sb += u64::from(c[2]) * w;
                tot += w;
            }
            let rgb = |sum: u64| sum.checked_div(tot).unwrap_or(0) as u8;
            [rgb(sr), rgb(sg), rgb(sb)]
        })
        .collect()
}

fn nearest_index(palette: &[[u8; 4]; 256], start: usize, end: usize, rgb: [u8; 3]) -> u8 {
    let mut best = start;
    let mut best_dist = u32::MAX;
    for (idx, &[pr, pg, pb, _]) in palette.iter().enumerate().take(end).skip(start) {
        let dr = i32::from(rgb[0]) - i32::from(pr);
        let dg = i32::from(rgb[1]) - i32::from(pg);
        let db = i32::from(rgb[2]) - i32::from(pb);
        let d = (dr * dr + dg * dg + db * db) as u32;
        if d < best_dist {
            best_dist = d;
            best = idx;
            if d == 0 {
                break;
            }
        }
    }
    best as u8
}

/// Build a 256-entry CLUT with reserved fixed prefix entries `[1..1+reserved.len()]`
/// (index `0` is transparent `[0, 0, 0, 0]`).
fn build_clut_with_reserved(
    images: &[&RgbaImage],
    reserved: &[[u8; 3]],
    transparent_zero: bool,
) -> ([[u8; 4]; 256], usize) {
    let mut clut = [[0u8; 4]; 256];
    let start = if transparent_zero { 1 } else { 0 };
    let reserved_end = start + reserved.len();
    assert!(reserved_end <= 256);

    for (i, &rgb) in reserved.iter().enumerate() {
        clut[start + i] = [rgb[0], rgb[1], rgb[2], 255];
    }

    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for img in images {
        for &[r, g, b, a] in &img.pixels {
            if transparent_zero && a < 128 {
                continue;
            }
            let rgb = [r, g, b];
            if reserved.contains(&rgb) {
                continue;
            }
            *counts.entry(rgb).or_insert(0) += 1;
        }
    }
    let slots = 256 - reserved_end;
    let chosen = median_cut(&counts, slots);
    for (i, rgb) in chosen.iter().enumerate() {
        clut[reserved_end + i] = [rgb[0], rgb[1], rgb[2], 255];
    }
    let used_end = (reserved_end + chosen.len()).max(start + 1).min(256);
    (clut, used_end)
}

fn quantize_image(
    img: &RgbaImage,
    clut: &[[u8; 4]; 256],
    used_end: usize,
    transparent_zero: bool,
    reserved: &[[u8; 3]],
) -> Vec<u8> {
    let start = if transparent_zero { 1 } else { 0 };
    let mut cache: HashMap<[u8; 3], u8> = HashMap::new();
    for (i, &rgb) in reserved.iter().enumerate() {
        cache.insert(rgb, (start + i) as u8);
    }
    img.pixels
        .iter()
        .map(|&[r, g, b, a]| {
            if transparent_zero && a < 128 {
                return 0;
            }
            let rgb = [r, g, b];
            *cache
                .entry(rgb)
                .or_insert_with(|| nearest_index(clut, start, used_end, rgb))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Fonts -> GTADATA/*.FON
// ---------------------------------------------------------------------------

fn pack_fonts(fonts_dir: &Path, gtadata: &Path) -> Result<usize> {
    let manifest = read_json(&fonts_dir.join("manifest.json"))?;
    let fonts_obj = manifest.get("fonts")?.as_obj()?;
    let mut count = 0usize;
    let mut score_font: Option<Font> = None;
    let mut pager_font: Option<Font> = None;

    for (name, spec) in fonts_obj {
        let sheet_path = fonts_dir.join(spec.get("file")?.as_str()?);
        let sheet = read_png_rgba(&sheet_path)?;
        let cols = spec.get("cols")?.as_usize()?;
        let cell_w = spec.get("cell_width")?.as_usize()?;
        let cell_h = spec.get("cell_height")?.as_usize()?;
        let glyph_h = spec.get("glyph_height")?.as_usize()?;
        let widths: Vec<usize> = spec
            .get("glyph_widths")?
            .as_arr()?
            .iter()
            .map(json::Value::as_usize)
            .collect::<Result<_>>()?;

        let mut glyph_imgs = Vec::with_capacity(widths.len());
        for (i, &gw) in widths.iter().enumerate() {
            let cx = (i % cols) * cell_w;
            let cy = (i / cols) * cell_h;
            glyph_imgs.push(sheet.crop(cx, cy, gw, glyph_h));
        }
        let refs: Vec<&RgbaImage> = glyph_imgs.iter().collect();
        let (clut, used_end) = build_clut_with_reserved(&refs, &[], true);
        let palette: [[u8; 3]; 256] = std::array::from_fn(|i| [clut[i][0], clut[i][1], clut[i][2]]);

        let glyphs: Vec<Glyph> = glyph_imgs
            .iter()
            .map(|g| Glyph {
                width: g.width as u8,
                pixels: quantize_image(g, &clut, used_end, true, &[]),
            })
            .collect();

        let font = Font {
            height: glyph_h as u8,
            glyphs,
            palette,
        };
        let encoded = font
            .encode()
            .with_context(|| format!("encoding font {name}"))?;
        let out_path = gtadata.join(format!("{name}.FON"));
        fs::write(&out_path, &encoded)?;
        if name == "SCORE1" {
            score_font = Some(font);
        } else if name == "PAGER1" {
            pager_font = Some(font);
        }
        count += 1;
    }

    // Build MISSMUL1.FON (digits 0..=9 plus glyph 10 = 'x' for lives/multiplier)
    if let (Some(score), Some(pager)) = (score_font, pager_font)
        && let Some(x_glyph) = pager.glyph(b'x')
    {
        let h = usize::from(score.height);
        let mut mul = score.clone();
        let mut x_px = vec![0u8; usize::from(x_glyph.width) * h];
        let y_off = h.saturating_sub(usize::from(pager.height)) / 2;
        for row in 0..usize::from(pager.height).min(h) {
            for col in 0..usize::from(x_glyph.width) {
                let p = x_glyph.pixels[row * usize::from(x_glyph.width) + col];
                if p != 0 {
                    let rgb = pager.palette[usize::from(p)];
                    // Map into score palette's brightest slot or exact match
                    let best = (1..256usize)
                        .min_by_key(|&i| {
                            let c = score.palette[i];
                            if c == [0, 0, 0] {
                                u32::MAX / 2
                            } else {
                                let dr = i32::from(rgb[0]) - i32::from(c[0]);
                                let dg = i32::from(rgb[1]) - i32::from(c[1]);
                                let db = i32::from(rgb[2]) - i32::from(c[2]);
                                (dr * dr + dg * dg + db * db) as u32
                            }
                        })
                        .unwrap_or(1) as u8;
                    x_px[(y_off + row) * usize::from(x_glyph.width) + col] = best;
                }
            }
        }
        mul.glyphs.push(Glyph {
            width: x_glyph.width,
            pixels: x_px,
        });
        fs::write(gtadata.join("MISSMUL1.FON"), mul.encode()?)?;
        count += 1;
    }

    Ok(count)
}

// ---------------------------------------------------------------------------
// Menu Screens -> GTADATA/F_PAL.RAW + GTADATA/F_*.RAT
// ---------------------------------------------------------------------------

fn pack_menu(menu_dir: &Path, gtadata: &Path) -> Result<usize> {
    let mut entries: Vec<(String, RgbaImage)> = Vec::new();
    for entry in fs::read_dir(menu_dir)? {
        let path = entry?.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .context("bad menu png name")?
                .to_ascii_uppercase();
            entries.push((stem, read_png_rgba(&path)?));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let refs: Vec<&RgbaImage> = entries.iter().map(|(_, i)| i).collect();
    let (clut, used_end) = build_clut_with_reserved(&refs, &[], false);
    let palette: Palette = std::array::from_fn(|i| [clut[i][0], clut[i][1], clut[i][2]]);
    fs::write(gtadata.join("F_PAL.RAW"), screen::encode_palette(&palette))?;

    for (stem, img) in &entries {
        let indices = quantize_image(img, &clut, used_end, false, &[]);
        let rat = screen::encode_rat(&ScreenImage {
            width: img.width,
            height: img.height,
            pixels: indices,
        });
        screen::parse_rat(&rat, stem).with_context(|| format!("validating {stem}.RAT"))?;
        fs::write(gtadata.join(format!("{stem}.RAT")), rat)?;
    }
    Ok(entries.len())
}

// ---------------------------------------------------------------------------
// Audio -> GTADATA/AUDIO/*.SDT+RAW & MUSIC/WINDY/*
// ---------------------------------------------------------------------------

fn decode_wav_sample(raw: &[u8], audio_tag: u16, bits: u16) -> Result<f32> {
    match (audio_tag, bits) {
        (1, 8) => Ok((f32::from(raw[0]) - 128.0) / 128.0),
        (1, 16) => Ok(f32::from(i16::from_le_bytes(raw[..2].try_into()?)) / 32768.0),
        (1, 24) => {
            let sign = if raw[2] & 0x80 != 0 { 0xFF } else { 0x00 };
            let val = i32::from_le_bytes([raw[0], raw[1], raw[2], sign]);
            Ok((val as f32) / 8_388_608.0)
        }
        (1, 32) => {
            let val = i32::from_le_bytes(raw[..4].try_into()?);
            Ok((val as f64 / 2_147_483_648.0) as f32)
        }
        (3, 32) => {
            let val = f32::from_le_bytes(raw[..4].try_into()?);
            Ok(if val.is_finite() { val } else { 0.0 })
        }
        _ => bail!("unsupported WAV encoding: tag={audio_tag} bits={bits}"),
    }
}

/// True for `LEVEL001` slots that play as continuous loops (engines, horns,
/// tyre skid, CPD sirens, CTA El train rumble, wreck fire).
fn is_looping_sfx(out_stem: &str, idx: usize) -> bool {
    out_stem.eq_ignore_ascii_case("LEVEL001") && (matches!(idx, 0x2D..=0x44) || idx == 0x4B)
}

/// Compute `[start..end)` frame bounds with small padding and fade-in/out lengths
/// when trimming leading/trailing silence (`< 0.01`, ~`-40 dBFS`).
fn silence_trim_bounds(
    len: usize,
    rate: u32,
    amp_at: impl Fn(usize) -> f32,
) -> (usize, usize, usize, usize) {
    const THRESH: f32 = 0.01;
    let Some(first) = (0..len).find(|&i| amp_at(i) >= THRESH) else {
        return (0, len, 0, 0);
    };
    let last = (0..len).rfind(|&i| amp_at(i) >= THRESH).unwrap_or(first);
    let lead_pad = (rate as usize) / 200; // 5 ms
    let trail_pad = (rate as usize) / 50; // 20 ms
    let start = first.saturating_sub(lead_pad);
    let end = (last + 1 + trail_pad).min(len);
    let fade_in = if start > 0 {
        ((rate as usize) * 3 / 1000).max(1)
    } else {
        0
    };
    let fade_out = if end < len {
        ((rate as usize) * 8 / 1000).max(1)
    } else {
        0
    };
    (start, end, fade_in, fade_out)
}

fn fade_gain(pos: usize, len: usize, fade_in: usize, fade_out: usize) -> f32 {
    let mut g = 1.0f32;
    if fade_in > 0 && pos < fade_in {
        g = g.min(pos as f32 / fade_in as f32);
    }
    let from_end = len - 1 - pos;
    if fade_out > 0 && from_end < fade_out {
        g = g.min(from_end as f32 / fade_out as f32);
    }
    g
}

/// Interleaved samples as they sit in a WAV `data` chunk: little-endian, and
/// unsigned when 8-bit.
struct SourcePcm {
    /// WAV format tag: 1 is integer PCM, 3 is float.
    tag: u16,
    channels: u16,
    rate: u32,
    bits: u16,
    data: Vec<u8>,
}

/// Decode a FLAC file into the WAV sample layout. Odd depths (12- and 20-bit)
/// are shifted up to the next whole byte.
fn parse_flac(data: &[u8], path: &Path) -> Result<SourcePcm> {
    let bad = || format!("{}: bad FLAC", path.display());
    let mut reader = claxon::FlacReader::new(data).with_context(bad)?;
    let info = reader.streaminfo();
    let depth = info.bits_per_sample;
    anyhow::ensure!(
        (4..=32).contains(&depth),
        "{}: unsupported FLAC bit depth {depth}",
        path.display()
    );
    let bytes = depth.div_ceil(8) as usize;
    let shift = bytes as u32 * 8 - depth;
    let mut pcm = Vec::new();
    for sample in reader.samples() {
        let le = (sample.with_context(bad)? << shift).to_le_bytes();
        if bytes == 1 {
            pcm.push(le[0] ^ 0x80); // FLAC is signed, 8-bit WAV is not.
        } else {
            pcm.extend_from_slice(&le[..bytes]);
        }
    }
    Ok(SourcePcm {
        tag: 1,
        channels: u16::try_from(info.channels)?,
        rate: info.sample_rate,
        bits: bytes as u16 * 8,
        data: pcm,
    })
}

/// Read any standard WAV file: 8/16/24/32-bit PCM or 32-bit float.
fn parse_wav(data: &[u8], path: &Path) -> Result<SourcePcm> {
    anyhow::ensure!(
        data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE",
        "{}: not a RIFF/WAVE file",
        path.display()
    );
    let mut pos = 12usize;
    let mut fmt_info: Option<(u16, u16, u32, u16)> = None; // (tag, channels, rate, bits)
    let mut pcm: Option<&[u8]> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into()?) as usize;
        let body_start = pos + 8;
        let body_end = body_start + size;
        anyhow::ensure!(
            body_end <= data.len(),
            "{}: truncated WAV chunk",
            path.display()
        );
        let body = &data[body_start..body_end];
        if id == b"fmt " {
            anyhow::ensure!(body.len() >= 16, "{}: truncated fmt chunk", path.display());
            let raw_tag = u16::from_le_bytes(body[0..2].try_into()?);
            let channels = u16::from_le_bytes(body[2..4].try_into()?);
            let rate = u32::from_le_bytes(body[4..8].try_into()?);
            let bits = u16::from_le_bytes(body[14..16].try_into()?);
            let tag = if raw_tag == 0xFFFE {
                anyhow::ensure!(
                    body.len() >= 26,
                    "{}: truncated WAVE_FORMAT_EXTENSIBLE fmt chunk",
                    path.display()
                );
                u16::from_le_bytes(body[24..26].try_into()?)
            } else {
                raw_tag
            };
            fmt_info = Some((tag, channels, rate, bits));
        } else if id == b"data" {
            pcm = Some(body);
        }
        pos = body_end + (size & 1);
    }

    let (tag, channels, rate, bits) =
        fmt_info.with_context(|| format!("{}: WAV missing fmt chunk", path.display()))?;
    let raw_data = pcm.with_context(|| format!("{}: WAV missing data chunk", path.display()))?;
    Ok(SourcePcm {
        tag,
        channels,
        rate,
        bits,
        data: raw_data.to_vec(),
    })
}

/// Read a FLAC or WAV file (mono or stereo/multichannel), optionally trim
/// leading/trailing silence for one-shots and voice lines, and convert to the
/// target `.RAW` bank format.
fn read_and_convert_audio(
    path: &Path,
    format: SampleFormat,
    stereo: bool,
    trim_silence: bool,
) -> Result<(u32, Vec<u8>)> {
    let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let SourcePcm {
        tag,
        channels,
        rate,
        bits,
        data: raw_data,
    } = if data.starts_with(b"fLaC") {
        parse_flac(&data, path)?
    } else {
        parse_wav(&data, path)?
    };
    anyhow::ensure!(channels >= 1, "{}: has 0 channels", path.display());
    anyhow::ensure!(rate > 0, "{}: has 0 sample rate", path.display());

    // Fast path when no trimming is needed and layout already matches exact target PCM.
    let bytes_per_sample = usize::from(bits / 8);
    let expected_channels = if stereo { 2 } else { 1 };
    let target_match = !trim_silence
        && match format {
            SampleFormat::U8 => tag == 1 && bits == 8 && channels == 1,
            SampleFormat::I16 => tag == 1 && bits == 16 && channels == expected_channels,
        };
    if target_match {
        return Ok((rate, raw_data));
    }

    anyhow::ensure!(
        bits.is_multiple_of(8) && bytes_per_sample > 0,
        "{}: unsupported bit depth {bits}",
        path.display()
    );
    let ch_count = usize::from(channels);
    let frame_bytes = bytes_per_sample * ch_count;
    let frame_count = raw_data.len() / frame_bytes;

    let mut frames: Vec<[f32; 2]> = Vec::with_capacity(frame_count);
    for frame_idx in 0..frame_count {
        let base = frame_idx * frame_bytes;
        if stereo && format == SampleFormat::I16 {
            let l = decode_wav_sample(&raw_data[base..base + bytes_per_sample], tag, bits)?;
            let r = if ch_count >= 2 {
                decode_wav_sample(
                    &raw_data[base + bytes_per_sample..base + 2 * bytes_per_sample],
                    tag,
                    bits,
                )?
            } else {
                l
            };
            frames.push([l, r]);
        } else {
            let mut sum = 0.0f32;
            for c in 0..ch_count {
                let off = base + c * bytes_per_sample;
                sum += decode_wav_sample(&raw_data[off..off + bytes_per_sample], tag, bits)?;
            }
            let mono = sum / (ch_count as f32);
            frames.push([mono, mono]);
        }
    }

    let (start, end, fade_in, fade_out) = if trim_silence {
        silence_trim_bounds(frames.len(), rate, |i| {
            frames[i][0].abs().max(frames[i][1].abs())
        })
    } else {
        (0, frames.len(), 0, 0)
    };
    let slice = &frames[start..end];
    let mut out = Vec::with_capacity(
        slice.len()
            * match format {
                SampleFormat::U8 => 1,
                SampleFormat::I16 if stereo => 4,
                SampleFormat::I16 => 2,
            },
    );

    let push_sample = |buf: &mut Vec<u8>, s: f32| match format {
        SampleFormat::U8 => {
            let v = (s.clamp(-1.0, 1.0) * 127.0 + 128.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            buf.push(v);
        }
        SampleFormat::I16 => {
            let v = (s.clamp(-1.0, 1.0) * 32767.0)
                .round()
                .clamp(-32768.0, 32767.0) as i16;
            buf.extend_from_slice(&v.to_le_bytes());
        }
    };

    for (i, &[l, r]) in slice.iter().enumerate() {
        let g = fade_gain(i, slice.len(), fade_in, fade_out);
        push_sample(&mut out, l * g);
        if stereo && format == SampleFormat::I16 {
            push_sample(&mut out, r * g);
        }
    }

    Ok((rate, out))
}

fn parse_leading_index(stem: &str) -> Option<usize> {
    let digits: String = stem.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let rest = &stem[digits.len()..];
    if rest.is_empty() || rest.starts_with('_') || rest.starts_with('-') {
        digits.parse().ok()
    } else {
        None
    }
}

struct AudioOverrides {
    /// Keyed by lower-case file stem, so `033_pistol.flac` replaces
    /// `033_pistol.wav`.
    by_name: HashMap<String, PathBuf>,
    by_index: HashMap<usize, PathBuf>,
}

fn collect_audio_overrides(dir: &Path) -> Result<AudioOverrides> {
    let mut by_name = HashMap::new();
    let mut by_index = HashMap::new();
    if !dir.is_dir() {
        return Ok(AudioOverrides { by_name, by_index });
    }
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| {
            p.is_file()
                && p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    e.eq_ignore_ascii_case("wav") || e.eq_ignore_ascii_case("flac")
                })
        })
        .collect();
    // A `.wav` beats the committed `.flac` of the same sound: it is the one
    // being tried out.
    paths.sort_by_cached_key(|p| {
        let flac = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
        (flac, p.clone())
    });
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(idx) = parse_leading_index(stem) {
            by_index.entry(idx).or_insert_with(|| path.clone());
        }
        by_name
            .entry(stem.to_ascii_lowercase())
            .or_insert_with(|| path.clone());
    }
    Ok(AudioOverrides { by_name, by_index })
}

fn pack_audio(campaign_dir: &Path, audio_out: &Path, music_out: &Path) -> Result<usize> {
    let build_audio = campaign_dir.join("build").join("audio");
    let src_audio = campaign_dir.join("src").join("audio");
    let mut banks = 0usize;
    for (sub, out_stem) in [
        ("level000", "LEVEL000"),
        ("level001", "LEVEL001"),
        ("vocalcom", "VOCALCOM"),
    ] {
        let dir = build_audio.join(sub);
        let manifest = read_json(&dir.join("manifest.json"))?;
        let entries = manifest.get("entries")?.as_arr()?;
        let overrides = collect_audio_overrides(&src_audio.join(sub))?;
        let format = SampleFormat::for_bank(out_stem);
        let is_frontend = out_stem.eq_ignore_ascii_case("LEVEL000");

        let mut custom_count = 0usize;
        let mut records: Vec<(usize, u32, Vec<u8>)> = Vec::with_capacity(entries.len());
        for e in entries {
            let idx = e.get("index")?.as_usize()?;
            let file = e.get("file")?.as_str()?;
            let stereo = is_frontend && idx < 3;
            let stem = Path::new(file)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(file);
            let override_path = overrides
                .by_name
                .get(&stem.to_ascii_lowercase())
                .or_else(|| overrides.by_index.get(&idx));
            let is_override = override_path.is_some();
            if is_override {
                custom_count += 1;
            }
            let path = override_path.map_or_else(|| dir.join(file), Clone::clone);
            let trim_silence = is_override && !is_looping_sfx(out_stem, idx);
            let (rate, pcm) = read_and_convert_audio(&path, format, stereo, trim_silence)?;
            records.push((idx, rate, pcm));
        }
        if custom_count > 0 {
            eprintln!("pack: {out_stem}: used {custom_count} custom sound(s) from src/audio/{sub}");
        }
        records.sort_by_key(|r| r.0);
        let slices: Vec<(u32, &[u8])> = records
            .iter()
            .map(|(_, rate, pcm)| (*rate, pcm.as_slice()))
            .collect();
        let (sdt, raw) = SoundBank::encode(&slices);
        SoundBank::parse(&sdt, raw.len()).context("validating encoded SDT/RAW")?;
        fs::write(audio_out.join(format!("{out_stem}.SDT")), sdt)?;
        fs::write(audio_out.join(format!("{out_stem}.RAW")), raw)?;
        banks += 1;
    }

    let music_src = campaign_dir.join("src").join("music");
    if music_src.is_dir() {
        for entry in fs::read_dir(&music_src)? {
            let src = entry?.path();
            if !src.is_file() {
                continue;
            }
            let Some(name) = src.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // The recordings' licences need their credits to travel with them.
            let copy = name.eq_ignore_ascii_case("CDAUDIO.DAT")
                || name.eq_ignore_ascii_case("CREDITS.md")
                || src
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ogg"));
            if copy {
                fs::copy(&src, music_out.join(name))?;
            }
        }
    }
    Ok(banks)
}

// ---------------------------------------------------------------------------
// Style -> GTADATA/STYLE001.G24
// ---------------------------------------------------------------------------

fn tint_clut(base: &[[u8; 4]; 256], mult: [u16; 3]) -> [[u8; 4]; 256] {
    let mut out = *base;
    for c in &mut out {
        if c[3] == 0 {
            continue;
        }
        c[0] = ((u16::from(c[0]) * mult[0]) / 256).min(255) as u8;
        c[1] = ((u16::from(c[1]) * mult[1]) / 256).min(255) as u8;
        c[2] = ((u16::from(c[2]) * mult[2]) / 256).min(255) as u8;
    }
    out
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], num: u16, den: u16) -> [u8; 3] {
    [
        ((u16::from(a[0]) * (den - num) + u16::from(b[0]) * num) / den) as u8,
        ((u16::from(a[1]) * (den - num) + u16::from(b[1]) * num) / den) as u8,
        ((u16::from(a[2]) * (den - num) + u16::from(b[2]) * num) / den) as u8,
    ]
}

fn make_paint_ramp(mid: [u8; 3]) -> [[u8; 3]; 8] {
    let dark = [mid[0] / 3, mid[1] / 3, mid[2] / 3];
    let hi = [
        mid[0].saturating_add((255 - mid[0]) / 2),
        mid[1].saturating_add((255 - mid[1]) / 2),
        mid[2].saturating_add((255 - mid[2]) / 2),
    ];
    [
        dark,
        lerp_rgb(dark, mid, 1, 3),
        lerp_rgb(dark, mid, 2, 3),
        lerp_rgb(dark, mid, 5, 6),
        mid,
        lerp_rgb(mid, hi, 1, 3),
        lerp_rgb(mid, hi, 2, 3),
        hi,
    ]
}

fn add_tile_bank(
    b: &mut StyleBuilder,
    tiles_dir: &Path,
    items: &[json::Value],
    kind: u8, // 0 side, 1 lid, 2 aux
) -> Result<()> {
    for item in items {
        let img = read_png_rgba(&tiles_dir.join(item.get("file")?.as_str()?))?;
        anyhow::ensure!(
            img.width == TILE_DIM && img.height == TILE_DIM,
            "tile {} is {}x{}, expected 64x64",
            item.get("file")?.as_str()?,
            img.width,
            img.height
        );
        let has_alpha = item.get("has_alpha")?.as_bool()?;
        let (clut, used_end) = build_clut_with_reserved(&[&img], &[], has_alpha);
        let px_vec = quantize_image(&img, &clut, used_end, has_alpha, &[]);
        let px: [u8; TILE_AREA] = px_vec.try_into().expect("64x64 tile");
        let c0 = b.add_clut(clut);
        let c1 = b.add_clut(tint_clut(&clut, [224, 224, 232]));
        let c2 = b.add_clut(tint_clut(&clut, [255, 236, 210]));
        let c3 = b.add_clut(tint_clut(&clut, [200, 212, 240]));
        let remaps = [c0, c1, c2, c3];
        match kind {
            0 => {
                b.add_side_tile(px, remaps);
            }
            1 => {
                b.add_lid_tile(px, remaps);
            }
            _ => {
                b.add_aux_tile(px, remaps);
            }
        }
    }
    Ok(())
}

/// Per-vehicle specifications packed into `STYLE001.G24`.
///
/// In `ppc_sim::vehicle::Veh`, `tyre_adhesion_x`, `tyre_adhesion_y`,
/// `handbrake_friction`, and `thrust` are divided by `mass`, while `moment`
/// resists rotational torque (`mass * length²`). As a result, `adh_x`, `adh_y`,
/// `handbrake`, and `thrust_tenths` must scale with `mass_kg`, and `moment`
/// must scale with `mass_kg * length²` so heavier vehicles handle heavier and
/// slower rather than faster and slipperier. `thrust_tenths` encodes Q16 thrust
/// in tenths (`(thrust_tenths << 16) / 10`).
struct VehicleSpec {
    model: u8,
    vtype: u8,
    vert: i16,
    max_speed: i16,
    min_speed: i16,
    mass_kg: i32,
    moment: i32,
    thrust_tenths: i32,
    adh_x: i32,
    adh_y: i32,
    handbrake: i32,
    turn_ratio: i16,
    cy: i8,
    value: i16,
    engine: u8,
    horn: u8,
    /// Index into the stations as `CDAUDIO.DAT` lists them: 0 The El, 1 Blues,
    /// 2 Lakefront, 3 WCKR, 4 AM 780. Also picks the snippet heard as the door
    /// opens (`snd::for_car_radio`).
    radio: u8,
    sound_fn: u8,
}

fn vehicle_spec(name: &str) -> VehicleSpec {
    match name {
        "muscle" => VehicleSpec {
            model: 31,
            vtype: 4,
            vert: 11,
            max_speed: 38,
            min_speed: -12,
            mass_kg: 12,
            moment: 2100,
            thrust_tenths: 156,
            adh_x: 10800,
            adh_y: 56000,
            handbrake: 36000,
            turn_ratio: 11,
            cy: -5,
            value: 3500,
            engine: 0,
            horn: 0,
            radio: 3,
            sound_fn: 0,
        },
        "sedan" => VehicleSpec {
            model: 22,
            vtype: 4,
            vert: 10,
            max_speed: 25,
            min_speed: -9,
            mass_kg: 11,
            moment: 1850,
            thrust_tenths: 94,
            adh_x: 9800,
            adh_y: 64000,
            handbrake: 34000,
            turn_ratio: 9,
            cy: -1,
            value: 1500,
            engine: 1,
            horn: 1,
            radio: 0,
            sound_fn: 0,
        },
        "towncar" => VehicleSpec {
            model: 18,
            vtype: 4,
            vert: 11,
            max_speed: 30,
            min_speed: -10,
            mass_kg: 14,
            moment: 3100,
            thrust_tenths: 112,
            adh_x: 9600,
            adh_y: 58000,
            handbrake: 32000,
            turn_ratio: 8,
            cy: -3,
            value: 2500,
            engine: 2,
            horn: 2,
            radio: 1,
            sound_fn: 0,
        },
        "cpd" => VehicleSpec {
            model: 4,
            vtype: 4,
            vert: 11,
            max_speed: 34,
            min_speed: -11,
            mass_kg: 12,
            moment: 1900,
            thrust_tenths: 144,
            adh_x: 11000,
            adh_y: 86000,
            handbrake: 48000,
            turn_ratio: 11,
            cy: -2,
            value: 2000,
            engine: 1,
            horn: 0,
            radio: 4,
            sound_fn: 0,
        },
        "taxi" => VehicleSpec {
            model: 70,
            vtype: 4,
            vert: 10,
            max_speed: 28,
            min_speed: -10,
            mass_kg: 10,
            moment: 1450,
            thrust_tenths: 102,
            adh_x: 9700,
            adh_y: 70000,
            handbrake: 40000,
            turn_ratio: 11,
            cy: -3,
            value: 1400,
            engine: 1,
            horn: 3,
            radio: 2,
            sound_fn: 0,
        },
        "fedvan" => VehicleSpec {
            model: 29,
            vtype: 4,
            vert: 16,
            max_speed: 23,
            min_speed: -8,
            mass_kg: 18,
            moment: 4800,
            thrust_tenths: 124,
            adh_x: 14000,
            adh_y: 88000,
            handbrake: 48000,
            turn_ratio: 7,
            cy: 0,
            value: 2400,
            engine: 2,
            horn: 2,
            radio: 2,
            sound_fn: 0,
        },
        "bus" => VehicleSpec {
            model: 1,
            vtype: 4,
            vert: 24,
            max_speed: 18,
            min_speed: -6,
            mass_kg: 26,
            moment: 22000,
            thrust_tenths: 116,
            adh_x: 17600,
            adh_y: 140000,
            handbrake: 72000,
            turn_ratio: 5,
            cy: 2,
            value: 2600,
            engine: 3,
            horn: 4,
            radio: 0,
            sound_fn: 1,
        },
        "ambulance" => VehicleSpec {
            model: 5,
            vtype: 4,
            vert: 16,
            max_speed: 29,
            min_speed: -9,
            mass_kg: 16,
            moment: 4200,
            thrust_tenths: 144,
            adh_x: 13000,
            adh_y: 88000,
            handbrake: 46000,
            turn_ratio: 8,
            cy: -1,
            value: 2500,
            engine: 1,
            horn: 0,
            radio: 4,
            sound_fn: 0,
        },
        "fireengine" => VehicleSpec {
            model: 42,
            vtype: 4,
            vert: 22,
            max_speed: 24,
            min_speed: -8,
            mass_kg: 24,
            moment: 18000,
            thrust_tenths: 160,
            adh_x: 17500,
            adh_y: 122000,
            handbrake: 66000,
            turn_ratio: 6,
            cy: 1,
            value: 3000,
            engine: 3,
            horn: 4,
            radio: 4,
            sound_fn: 1,
        },
        "boxtruck" => VehicleSpec {
            model: 3,
            vtype: 4,
            vert: 22,
            max_speed: 21,
            min_speed: -7,
            mass_kg: 22,
            moment: 14500,
            thrust_tenths: 124,
            adh_x: 15800,
            adh_y: 108000,
            handbrake: 58000,
            turn_ratio: 6,
            cy: 2,
            value: 2200,
            engine: 3,
            horn: 4,
            radio: 1,
            sound_fn: 1,
        },
        "superbike" => VehicleSpec {
            model: 25,
            vtype: 3,
            vert: 8,
            max_speed: 42,
            min_speed: -6,
            mass_kg: 5,
            moment: 650,
            thrust_tenths: 95,
            adh_x: 5600,
            adh_y: 42000,
            handbrake: 24000,
            turn_ratio: 13,
            cy: -2,
            value: 4500,
            engine: 0,
            horn: 3,
            radio: 3,
            sound_fn: 0,
        },
        "chopper" => VehicleSpec {
            model: 26,
            vtype: 3,
            vert: 8,
            max_speed: 32,
            min_speed: -5,
            mass_kg: 7,
            moment: 1050,
            thrust_tenths: 86,
            adh_x: 6800,
            adh_y: 44000,
            handbrake: 26000,
            turn_ratio: 10,
            cy: -1,
            value: 3200,
            engine: 0,
            horn: 1,
            radio: 1,
            sound_fn: 0,
        },
        _ => vehicle_spec("boxtruck"),
    }
}

fn add_quantized_sprite(b: &mut StyleBuilder, cat: SpriteCategory, img: &RgbaImage) -> Result<u16> {
    let (clut, used_end) = build_clut_with_reserved(&[img], &[], true);
    let phys = b.add_clut(clut);
    let sp_clut = b.add_sprite_clut(phys);
    let px = quantize_image(img, &clut, used_end, true, &[]);
    Ok(b.add_sprite(cat, img.width as u8, img.height as u8, sp_clut, px)?)
}

fn pack_style(src_dir: &Path, gtadata: &Path) -> Result<usize> {
    let mut b = StyleBuilder::new();

    // 1. Tiles (side[0] and lid[0] are blank sentinel tiles because face==0 means empty in CMP)
    let tiles_dir = src_dir.join("tiles");
    let tiles_manifest = read_json(&tiles_dir.join("manifest.json"))?;
    let blank_clut = b.add_clut([[0, 0, 0, 0]; 256]);
    b.add_side_tile([0u8; TILE_AREA], [blank_clut; 4]);
    add_tile_bank(&mut b, &tiles_dir, tiles_manifest.get("side")?.as_arr()?, 0)?;
    b.add_lid_tile([0u8; TILE_AREA], [blank_clut; 4]);
    add_tile_bank(&mut b, &tiles_dir, tiles_manifest.get("lid")?.as_arr()?, 1)?;
    add_tile_bank(&mut b, &tiles_dir, tiles_manifest.get("aux")?.as_arr()?, 2)?;

    for anim in tiles_manifest.get("animations")?.as_arr()? {
        let which = match anim.get("which")?.as_str()? {
            "side" => 0,
            "lid" => 1,
            other => bail!("unknown animation bank {other:?}"),
        };
        let tile = (anim.get("tile")?.as_usize()? + 1) as u8;
        let speed = anim.get("speed")?.as_usize()? as u8;
        let frames: Vec<u8> = anim
            .get("frames")?
            .as_arr()?
            .iter()
            .map(|v| Ok(v.as_usize()? as u8))
            .collect::<Result<_>>()?;
        b.add_animation(TileAnimation {
            tile,
            which,
            speed,
            frames,
        });
    }

    // 2. Cars + Deltas + Remap CLUTs + El Train
    let cars_dir = src_dir.join("sprites").join("cars");
    let cars_manifest = read_json(&cars_dir.join("manifest.json"))?;
    let paint_ramp: Vec<[u8; 3]> = cars_manifest
        .get("paint_ramp_rgba")?
        .as_arr()?
        .iter()
        .map(|c| {
            let a = c.as_arr()?;
            Ok([
                a[0].as_usize()? as u8,
                a[1].as_usize()? as u8,
                a[2].as_usize()? as u8,
            ])
        })
        .collect::<Result<_>>()?;
    let car_remaps = cars_manifest.get("car_remaps")?.as_arr()?;
    anyhow::ensure!(car_remaps.len() == CAR_REMAPS);
    let mut hls_table = [[0i16; 3]; CAR_REMAPS];
    let mut preview_rgbs = [[0u8; 3]; CAR_REMAPS];
    for (r, rm) in car_remaps.iter().enumerate() {
        let hls = rm.get("hls")?.as_arr()?;
        hls_table[r] = [
            hls[0].as_i64()? as i16,
            hls[1].as_i64()? as i16,
            hls[2].as_i64()? as i16,
        ];
        let prev = rm.get("preview_rgb")?.as_arr()?;
        preview_rgbs[r] = [
            prev[0].as_usize()? as u8,
            prev[1].as_usize()? as u8,
            prev[2].as_usize()? as u8,
        ];
    }

    let mut wreck_sources: Vec<(RgbaImage, [[u8; 4]; 256], usize)> = Vec::new();
    for v in cars_manifest.get("vehicles")?.as_arr()? {
        let name = v.get("name")?.as_str()?;
        let base_img = read_png_rgba(&cars_dir.join(v.get("file")?.as_str()?))?;
        let remappable = v.get("remappable")?.as_bool()?;
        let delta_files = v.get("deltas")?.as_arr()?;
        let mut delta_imgs = Vec::with_capacity(delta_files.len());
        for df in delta_files {
            delta_imgs.push(read_png_rgba(&cars_dir.join(df.as_str()?))?);
        }
        let mut all_refs: Vec<&RgbaImage> = vec![&base_img];
        all_refs.extend(delta_imgs.iter());
        let reserved: &[[u8; 3]] = if remappable { &paint_ramp } else { &[] };
        let (clut, used_end) = build_clut_with_reserved(&all_refs, reserved, true);
        let phys = b.add_clut(clut);
        let sp_clut = b.add_sprite_clut(phys);
        let base_px = quantize_image(&base_img, &clut, used_end, true, reserved);
        let sp_idx = b.add_sprite(
            SpriteCategory::Car,
            base_img.width as u8,
            base_img.height as u8,
            sp_clut,
            base_px,
        )?;
        for dimg in &delta_imgs {
            let dpx = quantize_image(dimg, &clut, used_end, true, reserved);
            b.add_sprite_delta(SpriteCategory::Car, sp_idx, dpx)?;
        }

        // Register 12 car remap CLUTs in order
        for prev in preview_rgbs {
            let mut rclut = clut;
            if remappable {
                let ramp = make_paint_ramp(prev);
                for (i, rgb) in ramp.iter().enumerate() {
                    rclut[1 + i] = [rgb[0], rgb[1], rgb[2], 255];
                }
            }
            let rphys = b.add_clut(rclut);
            b.add_remap_clut(rphys);
        }

        if matches!(name, "sedan" | "muscle" | "boxtruck") {
            wreck_sources.push((base_img.clone(), clut, used_end));
        }

        let spec = vehicle_spec(name);
        let w = base_img.width as i16;
        let l = base_img.height as i16;
        let wheel = (l / 2 - 6).max(16);
        b.add_car(CarInfo {
            width: w,
            length: l,
            vert: spec.vert,
            sprite: sp_idx as i16,
            weight: (spec.mass_kg * 100) as i16,
            max_speed: spec.max_speed,
            min_speed: spec.min_speed,
            accel: 0,
            braking: 0,
            grip: 0,
            handling: 0,
            hls_remaps: hls_table,
            remap8: if remappable {
                std::array::from_fn(|i| (i + 1) as u8)
            } else {
                [0; CAR_REMAPS]
            },
            vtype: spec.vtype,
            model: spec.model,
            turning: 0,
            damagable: 1,
            value: [spec.value, 0, 0, 0],
            cx: 0,
            cy: spec.cy,
            moment: spec.moment,
            mass: spec.mass_kg << 16,
            thrust: (spec.thrust_tenths << 16) / 10,
            tyre_adhesion_x: spec.adh_x,
            tyre_adhesion_y: spec.adh_y,
            handbrake_friction: spec.handbrake,
            footbrake_friction: 0,
            front_brake_bias: 0,
            turn_ratio: spec.turn_ratio,
            drive_wheel_offset: -wheel,
            steering_wheel_offset: wheel,
            back_end_slide: 0,
            handbrake_slide: 0,
            convertible: 0,
            engine: spec.engine,
            radio: spec.radio,
            horn: spec.horn,
            sound_function: spec.sound_fn,
            fast_change: 0,
            doors: if spec.vtype == 3 {
                Vec::new()
            } else {
                // `rpy` is longitudinal (+ forward toward nose, source px);
                // `rpx` is lateral (+ driver's left for US LHD, source px, outside the body edge).
                let front_rpy: i16 = match name {
                    "boxtruck" => 16,
                    "bus" | "fireengine" => 17,
                    _ => -3,
                };
                let side_rpx: i16 = w / 2 + 8;
                let mut doors = vec![CarDoor {
                    rpy: front_rpy,
                    rpx: side_rpx,
                    object: 9,
                    delta: 6,
                }];
                if matches!(
                    name,
                    "sedan"
                        | "taxi"
                        | "towncar"
                        | "cpd"
                        | "fedvan"
                        | "boxtruck"
                        | "bus"
                        | "ambulance"
                ) {
                    doors.push(CarDoor {
                        rpy: front_rpy - 14,
                        rpx: side_rpx,
                        object: 9,
                        delta: 7,
                    });
                }
                doors
            },
        });
    }

    // Train sprites (0..=4)
    for t in cars_manifest.get("train")?.as_arr()? {
        let img = read_png_rgba(&cars_dir.join(t.get("file")?.as_str()?))?;
        add_quantized_sprite(&mut b, SpriteCategory::Train, &img)?;
    }

    // WreckedCar sprites (0..=6) derived by charring vehicle sprites
    for i in 0..7 {
        let (src_img, _, _) = &wreck_sources[i % wreck_sources.len()];
        let mut charred = src_img.clone();
        for px in &mut charred.pixels {
            if px[3] >= 128 {
                let lum = (u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2])) / 10;
                let v = (lum as u8).saturating_add(16).min(72);
                *px = [v, v.saturating_sub(4), v.saturating_sub(6), 255];
            }
        }
        add_quantized_sprite(&mut b, SpriteCategory::WreckedCar, &charred)?;
    }

    // 3. Peds (189 civilian frames + 189 cop frames + 64 PED_REMAPS right after car remaps)
    let peds_dir = src_dir.join("sprites").join("peds");
    let peds_manifest = read_json(&peds_dir.join("manifest.json"))?;
    let bands = peds_manifest.get("colour_bands_rgba")?;
    let read_band = |key: &str| -> Result<Vec<[u8; 3]>> {
        bands
            .get(key)?
            .as_arr()?
            .iter()
            .map(|c| {
                let a = c.as_arr()?;
                Ok([
                    a[0].as_usize()? as u8,
                    a[1].as_usize()? as u8,
                    a[2].as_usize()? as u8,
                ])
            })
            .collect()
    };
    let skin_b = read_band("skin")?;
    let hair_b = read_band("hair")?;
    let jacket_b = read_band("jacket")?;
    let trouser_b = read_band("trousers")?;
    let mut ped_reserved = Vec::new();
    ped_reserved.extend_from_slice(&skin_b); // indices 1..=2
    ped_reserved.extend_from_slice(&hair_b); // indices 3..=4
    ped_reserved.extend_from_slice(&jacket_b); // indices 5..=7
    ped_reserved.extend_from_slice(&trouser_b); // indices 8..=9

    let mut ped_imgs = Vec::new();
    for fr in peds_manifest.get("frames")?.as_arr()? {
        ped_imgs.push(read_png_rgba(&peds_dir.join(fr.get("file")?.as_str()?))?);
    }
    let civ_count = ped_imgs.len().min(189);
    let ped_refs: Vec<&RgbaImage> = ped_imgs[..civ_count].iter().collect();
    let (ped_clut, ped_end) = build_clut_with_reserved(&ped_refs, &ped_reserved, true);
    let ped_phys = b.add_clut(ped_clut);
    let ped_sp_clut = b.add_sprite_clut(ped_phys);
    for img in &ped_imgs[..civ_count] {
        let px = quantize_image(img, &ped_clut, ped_end, true, &ped_reserved);
        b.add_sprite(
            SpriteCategory::Ped,
            img.width as u8,
            img.height as u8,
            ped_sp_clut,
            px,
        )?;
    }
    if ped_imgs.len() > civ_count {
        let cop_refs: Vec<&RgbaImage> = ped_imgs[civ_count..].iter().collect();
        let (cop_clut, cop_end) = build_clut_with_reserved(&cop_refs, &[], true);
        let cop_phys = b.add_clut(cop_clut);
        let cop_sp_clut = b.add_sprite_clut(cop_phys);
        for img in &ped_imgs[civ_count..] {
            let px = quantize_image(img, &cop_clut, cop_end, true, &[]);
            b.add_sprite(
                SpriteCategory::Ped,
                img.width as u8,
                img.height as u8,
                cop_sp_clut,
                px,
            )?;
        }
    }

    // 64 ped remaps matching PED_REMAP_TABLES
    let coat_palette: [[u8; 3]; 12] = [
        [96, 108, 124],
        [44, 62, 94],
        [136, 52, 46],
        [66, 98, 74],
        [152, 128, 86],
        [52, 54, 62],
        [118, 78, 52],
        [42, 114, 134],
        [172, 168, 156],
        [98, 58, 92],
        [182, 148, 96],
        [28, 46, 86],
    ];
    let pant_palette: [[u8; 3]; 6] = [
        [42, 46, 56],
        [54, 48, 42],
        [34, 48, 76],
        [68, 66, 62],
        [26, 28, 34],
        [72, 60, 48],
    ];
    for (j, &table) in PED_REMAP_TABLES.iter().enumerate() {
        let mut pclut = ped_clut;
        let (jacket, trousers) = if table == 143 {
            // Saffron Hare Krishna robes
            ([238, 126, 36], [216, 102, 24])
        } else {
            (
                coat_palette[j % coat_palette.len()],
                pant_palette[(j / 3) % pant_palette.len()],
            )
        };
        let j_hi = [
            jacket[0].saturating_add(24),
            jacket[1].saturating_add(24),
            jacket[2].saturating_add(24),
        ];
        let dim34 = |v: u8| ((u16::from(v) * 3) / 4) as u8;
        let j_sh = [dim34(jacket[0]), dim34(jacket[1]), dim34(jacket[2])];
        pclut[5] = [j_hi[0], j_hi[1], j_hi[2], 255];
        pclut[6] = [jacket[0], jacket[1], jacket[2], 255];
        pclut[7] = [j_sh[0], j_sh[1], j_sh[2], 255];
        pclut[8] = [trousers[0], trousers[1], trousers[2], 255];
        pclut[9] = [
            dim34(trousers[0]),
            dim34(trousers[1]),
            dim34(trousers[2]),
            255,
        ];
        let rphys = b.add_clut(pclut);
        b.add_remap_clut(rphys);
    }
    let _ = PED_REMAPS;

    // 4. Arrow & Hi-Res HUD sprites (SpriteCategory::Arrow 0..=48)
    let obj_dir = src_dir.join("sprites").join("objects");
    let arrow_img = read_png_rgba(&obj_dir.join("arrow.png"))?;
    // 0..=24: mission arrow (24 is hi-res arrow, 0 is lo-res fallback)
    for _ in 0..25 {
        add_quantized_sprite(&mut b, SpriteCategory::Arrow, &arrow_img)?;
    }
    let hud_slots = [
        "hud_car_plaque.png",   // 25: BriefBarLeft
        "hud_car_plaque.png",   // 26: BriefBarRight
        "hud_car_plaque.png",   // 27: CarPlaque
        "hud_pager.png",        // 28: Pager
        "hud_pager_led.png",    // 29: PagerLed
        "hud_weapon_0.png",     // 30: Weapon(0)
        "hud_weapon_1.png",     // 31: Weapon(1)
        "hud_weapon_2.png",     // 32: Weapon(2)
        "hud_weapon_3.png",     // 33: Weapon(3)
        "hud_brief_icon_3.png", // 34: pad
        "hud_brief_icon_1.png", // 35: Talk
        "hud_brief_icon_0.png", // 36: Phone
        "hud_brief_icon_2.png", // 37: Mobile
        "hud_brief_icon_4.png", // 38: Cop
        "hud_brief_icon_3.png", // 39: Info
        "hud_brief_icon_5.png", // 40: Skull
        "hud_cop_off.png",      // 41: CopHead(false)
        "hud_cop_on.png",       // 42: CopHead(true)
        "hud_armour_off.png",   // 43: Armour(false)
        "hud_armour_on.png",    // 44: Armour(true)
        "hud_jailfree_off.png", // 45: JailFree(false)
        "hud_jailfree_on.png",  // 46: JailFree(true)
        "hud_speed_off.png",    // 47: Speed(false)
        "hud_speed_on.png",     // 48: Speed(true)
    ];
    for fname in hud_slots {
        let img = read_png_rgba(&obj_dir.join(fname))?;
        add_quantized_sprite(&mut b, SpriteCategory::Arrow, &img)?;
    }

    // 5. Explosions (SpriteCategory::Ex: 4 quadrants * 12 frames = 48 sprites)
    let mut ex_imgs = Vec::with_capacity(12);
    for ef in 0..12 {
        ex_imgs.push(read_png_rgba(
            &obj_dir.join(format!("explosion_{ef:02}.png")),
        )?);
    }
    for q in 0..4usize {
        let qx = (q & 1) * 32;
        let qy = ((q >> 1) & 1) * 32;
        for full in &ex_imgs {
            let quad = full.crop(qx, qy, 32, 32);
            add_quantized_sprite(&mut b, SpriteCategory::Ex, &quad)?;
        }
    }

    // 6. Traffic Lights (SpriteCategory::TrafficLight: 16 sprites = 4 variants x 4 states
    //    [Red, Green, Amber, Off] matching Light::sprite():
    //      0..4:  2-lane right-pole cantilever mast arm (116x24, pole cap at local.x = +52)
    //      4..8:  2-lane left-pole mirrored cantilever (116x24, pole cap at local.x = -52)
    //      8..12: 1-lane right-pole compact cantilever (64x24, pole cap at local.x = +26)
    //     12..16: 1-lane left-pole mirrored compact cantilever (64x24, pole cap at local.x = -26)
    //    Unrotated, mast arm spans X with pole at one end, curved luminaire toward crossing (-Y),
    //    corner signal head mounted on the pole corner, blue street-name sign & white lane signs,
    //    and overhead yellow signal heads with glowing lenses facing approaching drivers (+Y).
    let make_gantry_sprite = |w: usize, mirror: bool, lens_col: [u8; 3], off: bool| -> RgbaImage {
        let h = 24usize;
        let mut pixels = vec![[0, 0, 0, 0]; w * h];
        let fill = |px: &mut [[u8; 4]], x0: i32, y0: i32, x1: i32, y1: i32, col: [u8; 4]| {
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    if xx >= 0 && (xx as usize) < w && yy >= 0 && (yy as usize) < h {
                        px[yy as usize * w + xx as usize] = col;
                    }
                }
            }
        };
        let dark = [22, 26, 32, 255];
        let steel_hi = [206, 214, 224, 255];
        let steel_mid = [132, 142, 154, 255];
        let steel_dk = [68, 74, 84, 255];
        let y_hi = [242, 198, 56, 255];
        let y_mid = [212, 166, 36, 255];
        let y_dk = [148, 108, 18, 255];

        let draw_head = |px: &mut [[u8; 4]], hx: i32, hy: i32, hw: i32| {
            // Yellow Chicago housing + dark south visor + glowing active lens (+Y facing drivers)
            fill(px, hx, hy, hx + hw - 1, hy + 8, dark);
            fill(px, hx + 1, hy + 1, hx + hw - 2, hy + 6, y_mid);
            fill(px, hx + 1, hy + 1, hx + hw - 2, hy + 2, y_hi);
            fill(px, hx + hw - 2, hy + 2, hx + hw - 2, hy + 6, y_dk);
            // Dark visor shroud on South (+Y)
            fill(px, hx + 1, hy + 5, hx + hw - 2, hy + 10, dark);
            let lc = [lens_col[0], lens_col[1], lens_col[2], 255];
            let core = if off {
                lc
            } else {
                [
                    lens_col[0].saturating_add(44),
                    lens_col[1].saturating_add(44),
                    lens_col[2].saturating_add(44),
                    255,
                ]
            };
            fill(px, hx + 2, hy + 6, hx + hw - 3, hy + 9, lc);
            fill(px, hx + 3, hy + 7, hx + hw - 4, hy + 8, core);
        };

        if w == 116 {
            // 2-lane cantilever: pole cap centered at x=106..=113 (local.x = +52.0)
            // Curved overhead luminaire arm & glowing LED lamp arching from pole
            fill(&mut pixels, 108, 4, 111, 9, steel_dk);
            fill(&mut pixels, 109, 4, 110, 9, steel_hi);
            fill(&mut pixels, 97, 3, 108, 5, steel_dk);
            fill(&mut pixels, 98, 3, 109, 4, steel_hi);
            fill(&mut pixels, 91, 2, 97, 5, dark);
            fill(&mut pixels, 92, 3, 96, 4, [246, 240, 206, 255]);

            // Main tapered galvanized steel mast arm spanning x=3..111 along y=10..14 (center y=12)
            fill(&mut pixels, 3, 10, 4, 14, steel_dk); // end cap
            fill(&mut pixels, 5, 11, 39, 13, steel_mid);
            fill(&mut pixels, 5, 11, 39, 11, steel_hi);
            fill(&mut pixels, 40, 10, 109, 14, steel_mid);
            fill(&mut pixels, 40, 10, 109, 11, steel_hi);
            fill(&mut pixels, 40, 14, 109, 14, steel_dk);

            // Round pole cap + clamp collar at corner (x=106..=113, y=8..=15)
            fill(&mut pixels, 106, 8, 113, 15, dark);
            fill(&mut pixels, 107, 9, 112, 14, steel_mid);
            fill(&mut pixels, 108, 10, 111, 13, steel_hi);

            // Blue Chicago street-name sign clamped on arm (x=82..100, y=8..13)
            fill(&mut pixels, 82, 8, 100, 13, [238, 242, 248, 255]);
            fill(&mut pixels, 83, 9, 99, 12, [28, 84, 164, 255]);
            fill(&mut pixels, 85, 10, 96, 11, [236, 240, 248, 255]);

            // White MUTCD lane signs (x=54..61, x=25..32)
            for sx in [25, 54] {
                fill(&mut pixels, sx, 8, sx + 7, 13, dark);
                fill(&mut pixels, sx + 1, 9, sx + 6, 12, [236, 240, 244, 255]);
                fill(&mut pixels, sx + 3, 10, sx + 4, 11, dark);
            }

            // 3 overhead signal heads spanning across the two traffic lanes
            draw_head(&mut pixels, 11, 11, 9);
            draw_head(&mut pixels, 39, 11, 9);
            draw_head(&mut pixels, 68, 11, 9);

            // Corner pole signal head mounted directly on the corner of the pole
            fill(&mut pixels, 107, 14, 112, 16, steel_dk);
            draw_head(&mut pixels, 105, 13, 9);
        } else {
            // 1-lane compact cantilever (w=64): pole cap at x=55..=60 (local.x = +26.0)
            fill(&mut pixels, 56, 4, 59, 9, steel_dk);
            fill(&mut pixels, 57, 4, 58, 9, steel_hi);
            fill(&mut pixels, 48, 3, 56, 5, steel_dk);
            fill(&mut pixels, 49, 3, 57, 4, steel_hi);
            fill(&mut pixels, 43, 2, 48, 5, dark);
            fill(&mut pixels, 44, 3, 47, 4, [246, 240, 206, 255]);

            fill(&mut pixels, 3, 10, 4, 14, steel_dk);
            fill(&mut pixels, 5, 11, 27, 13, steel_mid);
            fill(&mut pixels, 5, 11, 27, 11, steel_hi);
            fill(&mut pixels, 28, 10, 57, 14, steel_mid);
            fill(&mut pixels, 28, 10, 57, 11, steel_hi);
            fill(&mut pixels, 28, 14, 57, 14, steel_dk);

            fill(&mut pixels, 55, 9, 60, 15, dark);
            fill(&mut pixels, 56, 10, 59, 14, steel_mid);
            fill(&mut pixels, 57, 11, 58, 13, steel_hi);

            // Blue street sign (x=38..52)
            fill(&mut pixels, 38, 8, 52, 13, [238, 242, 248, 255]);
            fill(&mut pixels, 39, 9, 51, 12, [28, 84, 164, 255]);
            fill(&mut pixels, 41, 10, 49, 11, [236, 240, 248, 255]);

            // 2 overhead signal heads + corner pole signal head
            draw_head(&mut pixels, 7, 11, 9);
            draw_head(&mut pixels, 26, 11, 9);
            draw_head(&mut pixels, 53, 13, 9);
        }

        if mirror {
            let mut flipped = vec![[0, 0, 0, 0]; w * h];
            for y in 0..h {
                for x in 0..w {
                    flipped[y * w + (w - 1 - x)] = pixels[y * w + x];
                }
            }
            pixels = flipped;
        }

        RgbaImage {
            width: w,
            height: h,
            pixels,
        }
    };

    let states = [
        ([244u8, 48u8, 42u8], false),
        ([44, 224, 96], false),
        ([248, 184, 38], false),
        ([48, 52, 58], true),
    ];
    for &(w, mirror) in &[(116usize, false), (116, true), (64, false), (64, true)] {
        for &(col, off) in &states {
            let tl = make_gantry_sprite(w, mirror, col, off);
            add_quantized_sprite(&mut b, SpriteCategory::TrafficLight, &tl)?;
        }
    }

    // 7. Objects (SpriteCategory::Object + ObjectInfo table 0..=101)
    let mut add_obj_seq = |files: &[&str]| -> Result<(u16, i32, i32)> {
        let mut first = 0u16;
        let mut w = 16i32;
        let mut h = 16i32;
        for (i, f) in files.iter().enumerate() {
            let img = read_png_rgba(&obj_dir.join(f))?;
            if i == 0 {
                w = img.width as i32;
                h = img.height as i32;
            }
            let idx = add_quantized_sprite(&mut b, SpriteCategory::Object, &img)?;
            if i == 0 {
                first = idx;
            }
        }
        Ok((first, w, h))
    };

    let (sp_briefcase, bw, bh) = add_obj_seq(&["briefcase.png"])?;
    let (sp_dumpster, dw, dh) = add_obj_seq(&["dumpster.png"])?;
    let (sp_bin_lid, blw, blh) = add_obj_seq(&[
        "trashcan_lid.png",
        "trashcan_lid_tumble_1.png",
        "trashcan_lid_tumble_2.png",
        "trashcan_lid_tumble_3.png",
        "trashcan_lid_tumble_4.png",
        "trashcan_lid_tumble_5.png",
        "trashcan_lid_tumble_6.png",
    ])?;
    let (sp_bin, tw, th) = add_obj_seq(&[
        "trashcan.png",
        "trashcan_tumble_1.png",
        "trashcan_tumble_2.png",
        "trashcan_tumble_3.png",
        "trashcan_tumble_4.png",
        "trashcan_tumble_5.png",
        "trashcan_tumble_6.png",
    ])?;
    let (sp_cone, cw, ch) = add_obj_seq(&[
        "traffic_cone.png",
        "traffic_cone.png",
        "traffic_cone.png",
        "traffic_cone.png",
        "traffic_cone.png",
    ])?;
    let (sp_lump, lw, lh) = add_obj_seq(&["lump_0.png", "lump_1.png", "lump_2.png"])?;
    let (sp_barricade, barw, barh) = add_obj_seq(&["barricade.png"; 12])?;
    let (sp_smoke, smw, smh) = add_obj_seq(&[
        "tyre_smoke_0.png",
        "tyre_smoke_1.png",
        "tyre_smoke_2.png",
        "tyre_smoke_3.png",
        "tyre_smoke_4.png",
        "tyre_smoke_5.png",
        "tyre_smoke_6.png",
        "tyre_smoke_7.png",
        "tyre_smoke_8.png",
        "tyre_smoke_9.png",
        "tyre_smoke_10.png",
    ])?;
    let (sp_mark, mkw, mkh) = add_obj_seq(&[
        "skid_mark_0.png",
        "skid_mark_1.png",
        "skid_mark_2.png",
        "skid_mark_3.png",
    ])?;
    let (sp_bloody, bmw, bmh) = add_obj_seq(&[
        "bloody_mark_0.png",
        "bloody_mark_1.png",
        "bloody_mark_2.png",
        "bloody_mark_3.png",
    ])?;
    let (sp_spark, spkw, spkh) = add_obj_seq(&["spark.png"])?;
    let (sp_crane, crnw, crnh) = add_obj_seq(&["crane_gantry.png"])?;
    let (sp_rocket, rw, rh) = add_obj_seq(&["rocket_0.png", "rocket_1.png"])?;
    let (sp_phone, pw, ph) = add_obj_seq(&[
        "payphone_0.png",
        "payphone_0.png",
        "payphone_1.png",
        "payphone_2.png",
    ])?;
    let (sp_rubble_0, rb0w, rb0h) = add_obj_seq(&["rubble_0.png"])?;
    let (sp_rubble_1, rb1w, rb1h) = add_obj_seq(&["rubble_1.png"])?;
    let (sp_rubble_2, rb2w, rb2h) = add_obj_seq(&["rubble_2.png"])?;
    let (sp_fire, fw, fh) = add_obj_seq(&[
        "fire_0.png",
        "fire_1.png",
        "fire_2.png",
        "fire_3.png",
        "fire_4.png",
        "fire_5.png",
        "fire_6.png",
        "fire_7.png",
    ])?;
    let (sp_water_jet, wjw, wjh) = add_obj_seq(&["water_jet_0.png"])?;
    let (sp_water_jet_end, wjew, wjeh) = add_obj_seq(&["water_jet_1.png"])?;
    let (sp_cloud, clw, clh) = add_obj_seq(&[
        "explosion_cloud_0.png",
        "explosion_cloud_1.png",
        "explosion_cloud_2.png",
        "explosion_cloud_3.png",
        "explosion_cloud_4.png",
        "explosion_cloud_5.png",
        "explosion_cloud_6.png",
        "explosion_cloud_7.png",
        "explosion_cloud_8.png",
        "explosion_cloud_9.png",
        "explosion_cloud_10.png",
        "explosion_cloud_11.png",
    ])?;
    let (sp_splash, splw, splh) = add_obj_seq(&[
        "water_splash_0.png",
        "water_splash_1.png",
        "water_splash_2.png",
        "water_splash_3.png",
        "water_splash_4.png",
        "water_splash_5.png",
        "water_splash_6.png",
        "water_splash_7.png",
        "water_splash_8.png",
        "water_splash_9.png",
        "water_splash_10.png",
        "water_splash_11.png",
    ])?;
    let (sp_pool, plw, plh) = add_obj_seq(&[
        "blood_pool_0.png",
        "blood_pool_1.png",
        "blood_pool_2.png",
        "blood_pool_3.png",
        "blood_pool_4.png",
        "blood_pool_5.png",
        "blood_pool_6.png",
        "blood_pool_7.png",
        "blood_pool_8.png",
        "blood_pool_9.png",
        "blood_pool_10.png",
        "blood_pool_11.png",
    ])?;
    let (sp_splat, sw, sh) = add_obj_seq(&["splat.png"])?;
    let (sp_barrel, brlw, brlh) = add_obj_seq(&[
        "barrel.png",
        "barrel_tumble_1.png",
        "barrel_tumble_2.png",
        "barrel_tumble_3.png",
        "barrel_tumble_4.png",
        "barrel_tumble_5.png",
        "barrel_tumble_6.png",
    ])?;
    let (sp_bullet, bulw, bulh) = add_obj_seq(&["bullet.png"])?;
    let (sp_flame, flw, flh) = add_obj_seq(&[
        "flame_jet_0.png",
        "flame_jet_1.png",
        "flame_jet_2.png",
        "flame_jet_3.png",
    ])?;
    let (sp_trail, trw, trh) = add_obj_seq(&["blood_trail.png"])?;
    let (sp_wep0, w0w, w0h) = add_obj_seq(&["hud_weapon_0.png"])?;
    let (sp_wep1, w1w, w1h) = add_obj_seq(&["hud_weapon_1.png"])?;
    let (sp_wep2, w2w, w2h) = add_obj_seq(&["hud_weapon_2.png"])?;
    let (sp_wep3, w3w, w3h) = add_obj_seq(&["hud_weapon_3.png"])?;
    let (sp_crate, crw, crh) = add_obj_seq(&["crate.png"])?;
    let (sp_crate_open, _, _) = add_obj_seq(&[
        "crate.png",
        "crate_smash_00.png",
        "crate_smash_01.png",
        "crate_smash_02.png",
        "crate_smash_03.png",
        "crate_smash_04.png",
        "crate_smash_05.png",
        "crate_smash_06.png",
        "crate_smash_07.png",
        "crate_smash_08.png",
        "crate_smash_09.png",
        "crate_smash_10.png",
        "crate_smash_11.png",
    ])?;
    let (sp_frenzy, fzw, fzh) = add_obj_seq(&["hud_brief_icon_5.png"])?;
    let (sp_armour, arw, arh) = add_obj_seq(&["hud_armour_on.png"])?;
    let (sp_speed, spw, sph) = add_obj_seq(&["hud_speed_on.png"])?;
    let (sp_jailfree, jfw, jfh) = add_obj_seq(&["hud_jailfree_on.png"])?;
    let (sp_life, lfw, lfh) = add_obj_seq(&["hud_cop_on.png"])?;
    let (sp_mult, mlw, mlh) = add_obj_seq(&["hud_brief_icon_3.png"])?;
    let (sp_bribe, brbw, brbh) = add_obj_seq(&["hud_cop_off.png"])?;
    let (sp_bench, bnw, bnh) = add_obj_seq(&[
        "bench.png",
        "bench_roll_1.png",
        "bench_roll_2.png",
        "bench_roll_3.png",
        "bench_roll_4.png",
        "bench_roll_5.png",
        "bench_roll_6.png",
    ])?;
    let (sp_hydrant, hyw, hyh) = add_obj_seq(&[
        "hydrant.png",
        "hydrant_tumble_1.png",
        "hydrant_tumble_2.png",
        "hydrant_tumble_3.png",
        "hydrant_tumble_4.png",
        "hydrant_tumble_5.png",
        "hydrant_tumble_6.png",
    ])?;
    let sp_blank = add_quantized_sprite(
        &mut b,
        SpriteCategory::Object,
        &RgbaImage {
            width: 4,
            height: 4,
            pixels: vec![[0, 0, 0, 0]; 16],
        },
    )?;

    for obj_idx in 0..=102usize {
        let info = match obj_idx {
            0 => ObjectInfo {
                width: bw,
                height: bh,
                depth: 10,
                sprite: sp_briefcase,
                weight: 10,
                aux: 0,
                status: 0,
                into: vec![],
            },
            1 => ObjectInfo {
                width: dw,
                height: dh,
                depth: 24,
                sprite: sp_dumpster,
                weight: 100,
                aux: 0,
                status: 8,
                into: vec![],
            },
            2 => ObjectInfo {
                width: blw,
                height: blh,
                depth: 6,
                sprite: sp_bin_lid,
                weight: 6,
                aux: 0,
                status: 0,
                into: vec![],
            },
            3 => ObjectInfo {
                width: tw,
                height: th,
                depth: 14,
                sprite: sp_bin,
                weight: 12,
                aux: 0,
                status: 0,
                into: vec![],
            },
            8 => ObjectInfo {
                width: bnw,
                height: bnh,
                depth: 8,
                sprite: sp_bench,
                weight: 20,
                aux: 0,
                status: 0,
                into: vec![],
            },
            4 => ObjectInfo {
                width: cw,
                height: ch,
                depth: 10,
                sprite: sp_cone,
                weight: 4,
                aux: 0,
                status: 2,
                into: vec![],
            },
            5 => ObjectInfo {
                width: lw,
                height: lh,
                depth: 4,
                sprite: sp_lump,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            6 | 24 => ObjectInfo {
                width: barw,
                height: barh,
                depth: 14,
                sprite: sp_barricade,
                weight: 18,
                aux: 0,
                status: 2,
                into: vec![],
            },
            0x0a => ObjectInfo {
                width: smw,
                height: smh,
                depth: 4,
                sprite: sp_smoke,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x0b => ObjectInfo {
                width: mkw,
                height: mkh,
                depth: 2,
                sprite: sp_mark,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x0c => ObjectInfo {
                width: bmw,
                height: bmh,
                depth: 2,
                sprite: sp_bloody,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x0d => ObjectInfo {
                width: spkw,
                height: spkh,
                depth: 4,
                sprite: sp_spark,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x1e => ObjectInfo {
                width: crnw,
                height: crnh,
                depth: 32,
                sprite: sp_crane,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x1f => ObjectInfo {
                width: rw,
                height: rh,
                depth: 8,
                sprite: sp_rocket,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x28 => ObjectInfo {
                width: pw,
                height: ph,
                depth: 20,
                sprite: sp_phone,
                weight: 50,
                aux: 0,
                status: 0,
                into: vec![],
            },
            0x2b => ObjectInfo {
                width: rb2w,
                height: rb2h,
                depth: 6,
                sprite: sp_rubble_2,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x2c => ObjectInfo {
                width: rb0w,
                height: rb0h,
                depth: 6,
                sprite: sp_rubble_0,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x2d => ObjectInfo {
                width: rb1w,
                height: rb1h,
                depth: 6,
                sprite: sp_rubble_1,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x2e => ObjectInfo {
                width: fw,
                height: fh,
                depth: 16,
                sprite: sp_fire,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x30 => ObjectInfo {
                width: wjw,
                height: wjh,
                depth: 8,
                sprite: sp_water_jet,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x31 => ObjectInfo {
                width: wjew,
                height: wjeh,
                depth: 8,
                sprite: sp_water_jet_end,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x33 => ObjectInfo {
                width: clw,
                height: clh,
                depth: 8,
                sprite: sp_cloud,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x36 => ObjectInfo {
                width: splw,
                height: splh,
                depth: 8,
                sprite: sp_splash,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x3f => ObjectInfo {
                width: plw,
                height: plh,
                depth: 2,
                sprite: sp_pool,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x40 => ObjectInfo {
                width: sw,
                height: sh,
                depth: 2,
                sprite: sp_splat,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x45 => ObjectInfo {
                width: brlw,
                height: brlh,
                depth: 16,
                sprite: sp_barrel,
                weight: 16,
                aux: 0,
                status: 0,
                into: vec![],
            },
            0x4a => ObjectInfo {
                width: bulw,
                height: bulh,
                depth: 4,
                sprite: sp_bullet,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x4b => ObjectInfo {
                width: flw,
                height: flh,
                depth: 8,
                sprite: sp_flame,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x4d => ObjectInfo {
                width: trw,
                height: trh,
                depth: 2,
                sprite: sp_trail,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x4e => ObjectInfo {
                width: w0w,
                height: w0h,
                depth: 8,
                sprite: sp_wep0,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x4f => ObjectInfo {
                width: w1w,
                height: w1h,
                depth: 8,
                sprite: sp_wep1,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x50 => ObjectInfo {
                width: w2w,
                height: w2h,
                depth: 8,
                sprite: sp_wep2,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x51 => ObjectInfo {
                width: w3w,
                height: w3h,
                depth: 8,
                sprite: sp_wep3,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x54 => ObjectInfo {
                width: crw,
                height: crh,
                depth: 16,
                sprite: sp_crate,
                weight: 20,
                aux: 0,
                status: 9,
                into: vec![],
            },
            0x55 => ObjectInfo {
                width: crw,
                height: crh,
                depth: 16,
                sprite: sp_crate_open,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x59 => ObjectInfo {
                width: crw,
                height: crh,
                depth: 16,
                sprite: sp_crate,
                weight: 20,
                aux: 0,
                status: 0,
                into: vec![],
            },
            0x5d => ObjectInfo {
                width: crw,
                height: crh,
                depth: 16,
                sprite: sp_crate_open,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x5f => ObjectInfo {
                width: fzw,
                height: fzh,
                depth: 8,
                sprite: sp_frenzy,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x60 => ObjectInfo {
                width: arw,
                height: arh,
                depth: 8,
                sprite: sp_armour,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x61 => ObjectInfo {
                width: spw,
                height: sph,
                depth: 8,
                sprite: sp_speed,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x62 => ObjectInfo {
                width: jfw,
                height: jfh,
                depth: 8,
                sprite: sp_jailfree,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x63 => ObjectInfo {
                width: lfw,
                height: lfh,
                depth: 8,
                sprite: sp_life,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x64 => ObjectInfo {
                width: mlw,
                height: mlh,
                depth: 8,
                sprite: sp_mult,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x65 => ObjectInfo {
                width: brbw,
                height: brbh,
                depth: 8,
                sprite: sp_bribe,
                weight: 0,
                aux: 0,
                status: 5,
                into: vec![],
            },
            0x66 => ObjectInfo {
                width: hyw,
                height: hyh,
                depth: 12,
                sprite: sp_hydrant,
                weight: 24,
                aux: 0,
                status: 0,
                into: vec![],
            },
            65 | 66 | 68 | 71 | 72 | 73 => ObjectInfo {
                width: 8,
                height: 8,
                depth: 8,
                sprite: sp_blank,
                weight: 0,
                aux: 0,
                status: 3, // invisible
                into: vec![],
            },
            _ => ObjectInfo {
                width: 4,
                height: 4,
                depth: 4,
                sprite: sp_blank,
                weight: 0,
                aux: 0,
                status: 3,
                into: vec![],
            },
        };
        b.add_object(info);
    }

    let style = b.build_style()?;
    let tile_total = style.tile_total();
    let g24_bytes = style.encode_g24()?;
    Style::parse(&g24_bytes).context("validating generated STYLE001.G24")?;
    fs::write(gtadata.join("STYLE001.G24"), g24_bytes)?;
    Ok(tile_total)
}

// ---------------------------------------------------------------------------
// Map -> GTADATA/WINDY.CMP
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct CitySpec {
    #[allow(dead_code)]
    name: String,
    style_number: u8,
    sample_number: u8,
    base_fill: String,
    mask: Option<String>,
    #[serde(default)]
    mask_legend: Vec<MaskLegend>,
    #[serde(default)]
    district: Vec<DistrictSpec>,
    #[serde(default)]
    police_station: Vec<PosSpec>,
    #[serde(default)]
    hospital: Vec<PosSpec>,
    #[serde(default)]
    fire_station: Vec<PosSpec>,
    #[serde(default)]
    zone: Vec<ZoneSpec>,
    #[serde(default)]
    el_loop: Vec<ElLoopSpec>,
    #[serde(default)]
    vertical: Vec<VerticalSpec>,
    #[serde(default)]
    route: Vec<RouteSpec>,
    #[serde(default)]
    object: Vec<ObjectSpec>,
}

fn default_layer_3() -> u8 {
    3
}

#[derive(Deserialize)]
struct VerticalSpec {
    x0: u8,
    y0: u8,
    x1: u8,
    y1: u8,
    #[serde(default = "default_layer_3")]
    z: u8,
    edge: String,
    side: String,
}

#[derive(Deserialize)]
struct RouteSpec {
    kind: String,
    #[serde(default)]
    district: Option<u8>,
    points: Vec<[u8; 3]>,
}

#[derive(Deserialize)]
struct MaskLegend {
    rgb: [u8; 3],
    kind: String,
    side: Option<String>,
    lid: Option<String>,
    #[serde(default = "default_floors")]
    floors: u8,
    #[serde(default)]
    dirs: Vec<String>,
}

fn default_floors() -> u8 {
    2
}

#[derive(Deserialize)]
struct DistrictSpec {
    x: u8,
    y: u8,
    w: u8,
    h: u8,
    sample: u8,
    name: String,
}

#[derive(Deserialize)]
struct PosSpec {
    x: u8,
    y: u8,
    z: u8,
}

#[derive(Deserialize)]
struct ZoneSpec {
    kind: String,
    x0: u8,
    y0: u8,
    x1: u8,
    y1: u8,
    side: Option<String>,
    lid: Option<String>,
    #[serde(default = "default_floors")]
    floors: u8,
    #[serde(default)]
    dirs: Vec<String>,
    #[serde(default)]
    lid_rotation: u8,
    #[serde(default = "default_true")]
    merge_dirs: bool,
    #[serde(default)]
    layer: Option<u8>,
    #[serde(default)]
    slope: Option<u8>,
    #[serde(default)]
    ground: Option<String>,
    /// Building: side tile for the lowest floor, on every face (shopfronts).
    #[serde(default)]
    ground_side: Option<String>,
    /// Building: side tile for the top floor of a building of two or more
    /// floors, on every face (crowns, clock stages).
    #[serde(default)]
    top_side: Option<String>,
    /// Building: side tiles for one face, lowest floor first. A floor past the
    /// end of the list, or given as "", falls back to `ground_side`,
    /// `top_side` or `side`.
    #[serde(default)]
    side_w: Vec<String>,
    #[serde(default)]
    side_e: Vec<String>,
    #[serde(default)]
    side_n: Vec<String>,
    #[serde(default)]
    side_s: Vec<String>,
    /// Lid palette remap 0..=3 (the style builds four tints of every tile).
    #[serde(default)]
    remap: u8,
    /// Traffic hint in `type_map_ext & 7` (0 none, 1 traffic lights).
    #[serde(default)]
    traffic_hint: u8,
}

impl ZoneSpec {
    /// A one-cell zone painted by a map-mask legend colour.
    fn from_legend(leg: &MaskLegend, x: u8, y: u8) -> Self {
        Self {
            kind: leg.kind.clone(),
            x0: x,
            y0: y,
            x1: x,
            y1: y,
            side: leg.side.clone(),
            lid: leg.lid.clone(),
            floors: leg.floors,
            dirs: leg.dirs.clone(),
            lid_rotation: 0,
            merge_dirs: true,
            layer: None,
            slope: None,
            ground: None,
            ground_side: None,
            top_side: None,
            side_w: Vec::new(),
            side_e: Vec::new(),
            side_n: Vec::new(),
            side_s: Vec::new(),
            remap: 0,
            traffic_hint: 0,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
struct ElLoopSpec {
    x0: u8,
    y0: u8,
    x1: u8,
    y1: u8,
    lid: String,
    #[serde(default)]
    corner_lid: Option<String>,
    platform_lid: Option<String>,
    column_side: Option<String>,
    #[serde(default)]
    wide_curves: bool,
    #[serde(default)]
    stations: Vec<ElStationSpec>,
}

#[derive(Deserialize)]
struct ElStationSpec {
    x: u8,
    y: u8,
    #[serde(default)]
    spawn: bool,
    platform_side: Option<String>,
    #[allow(dead_code)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct ObjectSpec {
    x: i16,
    y: i16,
    z: i16,
    kind: toml::Value,
    #[serde(default)]
    remap: u8,
    #[serde(default)]
    rotation: i16,
    #[serde(default)]
    pixels: bool,
}

struct TileLookup {
    side: HashMap<String, u8>,
    lid: HashMap<String, u8>,
}

impl TileLookup {
    fn from_manifest(tiles_dir: &Path) -> Result<Self> {
        let m = read_json(&tiles_dir.join("manifest.json"))?;
        let mut side = HashMap::new();
        for item in m.get("side")?.as_arr()? {
            let file = item.get("file")?.as_str()?;
            let idx = (item.get("index")?.as_usize()? + 1) as u8;
            let short = file
                .strip_prefix("side_")
                .unwrap_or(file)
                .strip_suffix(".png")
                .unwrap_or(file)
                .to_string();
            side.insert(short, idx);
            side.insert(file.to_string(), idx);
        }
        let mut lid = HashMap::new();
        for item in m.get("lid")?.as_arr()? {
            let file = item.get("file")?.as_str()?;
            let idx = (item.get("index")?.as_usize()? + 1) as u8;
            let short = file
                .strip_prefix("lid_")
                .unwrap_or(file)
                .strip_suffix(".png")
                .unwrap_or(file)
                .to_string();
            lid.insert(short, idx);
            lid.insert(file.to_string(), idx);
        }
        Ok(Self { side, lid })
    }

    fn side_id(&self, name: &str) -> Result<u8> {
        self.side
            .get(name)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("unknown side tile {name:?}"))
    }

    fn lid_id(&self, name: &str) -> Result<u8> {
        self.lid
            .get(name)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("unknown lid tile {name:?}"))
    }
}

fn dir_mask(dirs: &[String]) -> Result<u16> {
    let mut mask = 0u16;
    for d in dirs {
        mask |= match d.as_str() {
            "N" | "n" => 0x01,
            "S" | "s" => 0x02,
            "W" | "w" => 0x04,
            "E" | "e" => 0x08,
            other => bail!("unknown direction {other:?}"),
        };
    }
    Ok(mask)
}

fn parse_ground(name: &str) -> Result<u16> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "air" => 0,
        "water" => 1,
        "road" => 2,
        "pavement" => 3,
        "field" => 4,
        "building" => 5,
        other => bail!("unknown ground type {other:?}"),
    })
}

fn object_kind_and_is_car(v: &toml::Value) -> Result<(u8, bool)> {
    if let Some(n) = v.as_integer() {
        return Ok((u8::try_from(n)?, false));
    }
    let s = v
        .as_str()
        .context("object kind must be string or integer")?;
    Ok(match s {
        "briefcase" => (0, false),
        "dumpster" => (1, false),
        "trashcan_lid" => (2, false),
        "trashcan" => (3, false),
        "traffic_cone" | "cone" => (4, false),
        "barricade" => (6, false),
        "bench" => (8, false),
        "barrel" => (69, false),
        "tree_trunk" => (68, false),
        "crate" | "crate_stack" => (0x59, false),
        "hydrant" => (0x66, false),
        "bus" => (1, true),
        "boxtruck" => (3, true),
        "cpd" => (4, true),
        "ambulance" => (5, true),
        "towncar" => (18, true),
        "sedan" => (22, true),
        "superbike" => (25, true),
        "chopper" => (26, true),
        "fedvan" => (29, true),
        "muscle" => (31, true),
        "fireengine" => (42, true),
        "taxi" => (70, true),
        other => bail!("unknown startup object kind {other:?}"),
    })
}

fn pack_map(src_dir: &Path, gtadata: &Path) -> Result<usize> {
    let city_path = src_dir.join("map").join("city.toml");
    let text = fs::read_to_string(&city_path)
        .with_context(|| format!("reading {}", city_path.display()))?;
    let spec: CitySpec =
        toml::from_str(&text).with_context(|| format!("parsing {}", city_path.display()))?;
    let tiles = TileLookup::from_manifest(&src_dir.join("tiles"))?;

    // Maintain a dense [256][256][6] block grid first so overlapping road/alley/el
    // zones compose cleanly, then emit into CmpBuilder.
    let mut grid = vec![[Block::default(); 6]; 256 * 256];
    let idx = |x: u8, y: u8| usize::from(y) * 256 + usize::from(x);

    let base_side = tiles.side_id(&spec.base_fill)?;
    let base_roof = tiles.lid_id("roof_tar_plain")?;
    let sidewalk_lid = tiles.lid_id("sidewalk")?;
    let floor_base = Block {
        faces: [0, 0, 0, 0, sidewalk_lid],
        ..Block::default()
    };
    let base_bldg_top = Block {
        type_map: 0x50,
        faces: [base_side, base_side, base_side, base_side, base_roof],
        ..Block::default()
    };
    for cell in &mut grid {
        cell[2] = floor_base;
        cell[3] = base_bldg_top;
    }

    let apply_cell = |grid: &mut [[Block; 6]], x: u8, y: u8, zs: &ZoneSpec| -> Result<()> {
        let kind = zs.kind.as_str();
        let side = zs.side.as_deref();
        let lid = zs.lid.as_deref();
        let floors = zs.floors;
        let dirs = dir_mask(&zs.dirs)?;
        let lid_rotation = zs.lid_rotation;
        let merge_dirs = zs.merge_dirs;
        let layer = zs.layer;
        let slope = zs.slope;
        let ground = zs.ground.as_deref();
        anyhow::ensure!(zs.remap <= 3, "zone remap {} must be 0..=3", zs.remap);
        let lid_ext = zs.remap << 3;
        let c = &mut grid[idx(x, y)];
        match kind {
            "pavement" | "road" | "alley" => {
                let z = usize::from(layer.unwrap_or(3));
                anyhow::ensure!((1..=5).contains(&z), "zone layer {z} must be 1..=5");
                let slope_val = slope.unwrap_or(0);
                anyhow::ensure!(slope_val <= 44, "zone slope {slope_val} must be 0..=44");
                let default_lid = match kind {
                    "pavement" => "sidewalk",
                    "road" => "road_ns",
                    _ => "alley_cobble",
                };
                let lid_t = tiles.lid_id(lid.unwrap_or(default_lid))?;
                let side_t = side.map(|s| tiles.side_id(s)).transpose()?.unwrap_or(0);
                let ground_bits: u16 = match ground {
                    Some(g) => parse_ground(g)? << 4,
                    None => match kind {
                        "pavement" => 0x30,
                        "road" => 0x20,
                        _ => 0x40,
                    },
                };
                let prev_road = ((c[z].type_map >> 4) & 7) == 2;
                let prev_dirs = if kind == "road" && prev_road && merge_dirs {
                    c[z].type_map & 0x0f
                } else {
                    0
                };
                let prev_hint = if kind == "road" && prev_road && merge_dirs {
                    c[z].type_map_ext & 7
                } else {
                    0
                };
                let hint = if zs.traffic_hint != 0 {
                    zs.traffic_hint & 7
                } else {
                    prev_hint
                };
                if slope_val > 0 {
                    if z <= 3 {
                        for slot in &mut c[..z] {
                            *slot = Block::default();
                        }
                    }
                    let th = ppc_render::city_mesh::slope_corners(slope_val);
                    let w = if th[0] > 0 || th[3] > 0 { side_t } else { 0 };
                    let e = if th[2] > 0 || th[1] > 0 { side_t } else { 0 };
                    let n = if th[1] > 0 || th[0] > 0 { side_t } else { 0 };
                    let s = if th[3] > 0 || th[2] > 0 { side_t } else { 0 };
                    c[z] = Block {
                        type_map: ground_bits
                            | prev_dirs
                            | dirs
                            | (u16::from(slope_val) << 8)
                            | (u16::from(lid_rotation & 3) << 14),
                        type_map_ext: lid_ext,
                        faces: [w, e, n, s, lid_t],
                    };
                } else {
                    if z <= 3 {
                        for slot in &mut c[..z - 1] {
                            *slot = Block::default();
                        }
                    }
                    c[z - 1] = Block {
                        type_map: u16::from(lid_rotation & 3) << 14,
                        type_map_ext: lid_ext,
                        faces: [side_t, side_t, side_t, side_t, lid_t],
                    };
                    c[z] = Block {
                        type_map: ground_bits | prev_dirs | dirs,
                        type_map_ext: hint,
                        ..Block::default()
                    };
                }
                for slot in &mut c[z + 1..] {
                    *slot = Block::default();
                }
            }
            "water" => {
                let z = usize::from(layer.unwrap_or(2));
                anyhow::ensure!((1..=5).contains(&z), "water layer {z} must be 1..=5");
                let lid_t = tiles.lid_id(lid.unwrap_or("water"))?;
                let bank = tiles.side_id(side.unwrap_or("loop_granite"))?;
                let ground_bits: u16 = match ground {
                    Some(g) => parse_ground(g)? << 4,
                    None => 0x10,
                };
                for slot in &mut c[..z - 1] {
                    *slot = Block::default();
                }
                c[z - 1] = Block {
                    type_map: u16::from(lid_rotation & 3) << 14,
                    type_map_ext: lid_ext,
                    faces: [bank, bank, bank, bank, lid_t],
                };
                c[z] = Block {
                    type_map: ground_bits,
                    ..Block::default()
                };
                for slot in &mut c[z + 1..] {
                    *slot = Block::default();
                }
            }
            "building" => {
                let base_z = usize::from(layer.unwrap_or(3));
                anyhow::ensure!(
                    (1..=5).contains(&base_z),
                    "building layer {base_z} must be 1..=5"
                );
                let side_t = tiles.side_id(side.unwrap_or("loop_limestone"))?;
                let lid_t = tiles.lid_id(lid.unwrap_or("roof_tar_gravel"))?;
                let ground_t = zs
                    .ground_side
                    .as_deref()
                    .map(|n| tiles.side_id(n))
                    .transpose()?;
                let top_t = zs
                    .top_side
                    .as_deref()
                    .map(|n| tiles.side_id(n))
                    .transpose()?;
                // Faces in block order: west, east, north, south.
                let per_face = [&zs.side_w, &zs.side_e, &zs.side_n, &zs.side_s];
                let h = usize::from(floors.clamp(1, (6 - base_z) as u8));
                let ground_bits: u16 = match ground {
                    Some(g) => parse_ground(g)? << 4,
                    None => 0x50,
                };
                if base_z <= 3 {
                    for slot in &mut c[..base_z - 1] {
                        *slot = Block::default();
                    }
                    c[base_z - 1] = floor_base;
                }
                for (z, slot) in c.iter_mut().enumerate().take(6).skip(base_z) {
                    if z < base_z + h {
                        let floor = z - base_z;
                        let top = floor == h - 1;
                        let mut default = side_t;
                        if top && h >= 2 {
                            default = top_t.unwrap_or(default);
                        }
                        if floor == 0 {
                            default = ground_t.unwrap_or(default);
                        }
                        let mut faces = [default, default, default, default, 0];
                        for (face, list) in per_face.iter().enumerate() {
                            if let Some(name) = list.get(floor).filter(|n| !n.is_empty()) {
                                faces[face] = tiles.side_id(name)?;
                            }
                        }
                        if top {
                            faces[4] = lid_t;
                        }
                        *slot = Block {
                            type_map: ground_bits
                                | if top {
                                    u16::from(lid_rotation & 3) << 14
                                } else {
                                    0
                                },
                            type_map_ext: if top { lid_ext } else { 0 },
                            faces,
                        };
                    } else {
                        *slot = Block::default();
                    }
                }
            }
            other => bail!("unknown zone kind {other:?}"),
        }
        Ok(())
    };

    if let Some(mask_rel) = &spec.mask {
        let mask_img = read_png_rgba(&src_dir.join("map").join(mask_rel))?;
        anyhow::ensure!(
            mask_img.width == 256 && mask_img.height == 256,
            "map mask must be 256x256"
        );
        for y in 0..=255u8 {
            for x in 0..=255u8 {
                let p = mask_img.pixels[usize::from(y) * 256 + usize::from(x)];
                if let Some(leg) = spec
                    .mask_legend
                    .iter()
                    .find(|l| l.rgb == [p[0], p[1], p[2]])
                {
                    apply_cell(&mut grid, x, y, &ZoneSpec::from_legend(leg, x, y))?;
                }
            }
        }
    }

    for z in &spec.zone {
        anyhow::ensure!(
            z.x0 <= z.x1 && z.y0 <= z.y1,
            "zone ({},{})..({},{}) has its corners swapped",
            z.x0,
            z.y0,
            z.x1,
            z.y1
        );
        for y in z.y0..=z.y1 {
            for x in z.x0..=z.x1 {
                apply_cell(&mut grid, x, y, z)?;
            }
        }
    }

    // Ensure uphill landing blocks at the top of ramps have walkable ground on the ramp's
    // layer (`PAVEMENT`), so pedestrians stepping off a street onto a ramp pass `can_stand`.
    for y in 0..=255u8 {
        for x in 0..=255u8 {
            for z in 1..5usize {
                let slope = grid[idx(x, y)][z].slope();
                let Some(up) = ppc_sim::map::slope_up_dir(slope) else {
                    continue;
                };
                let (dx, dy) = match up {
                    0 => (0i32, -1i32),
                    64 => (1, 0),
                    128 => (0, 1),
                    _ => (-1, 0),
                };
                let nx = i32::from(x) + dx;
                let ny = i32::from(y) + dy;
                if !(0..=255).contains(&nx) || !(0..=255).contains(&ny) {
                    continue;
                }
                let ncol = &mut grid[idx(nx as u8, ny as u8)];
                let above_g = (ncol[z + 1].type_map >> 4) & 7;
                let cur_g = (ncol[z].type_map >> 4) & 7;
                if (2..=4).contains(&above_g) && cur_g == 0 {
                    ncol[z].type_map = (ncol[z].type_map & !0x70) | 0x30;
                }
            }
        }
    }

    // Seal vertical embankment / retaining walls wherever a column steps down to water or a
    // sunken Lower Wacker roadway, preventing perspective holes without blocking tunnels.
    let river_wall = tiles.side_id("loop_granite")?;
    let wacker_wall = tiles.side_id("lower_wacker_wall")?;
    let col_min_top = |col: &[Block; 6]| -> (usize, bool) {
        let mut is_water = false;
        let mut top_z = 0usize;
        for (z, b) in col.iter().enumerate() {
            if ((b.type_map >> 4) & 7) == 1 {
                is_water = true;
            }
            if b.faces[4] != 0 && !b.is_flat() {
                top_z = z;
            }
        }
        let min_px = if col[top_z].slope() != 0 {
            top_z * 64
        } else {
            (top_z + 1) * 64
        };
        (min_px, is_water)
    };
    let mut wall_edits: Vec<(usize, usize, usize, u8)> = Vec::new();
    for y in 0..=255u8 {
        for x in 0..=255u8 {
            let col = &grid[idx(x, y)];
            let self_top = (0..6usize)
                .rev()
                .find(|&z| col[z].faces[4] != 0 && !col[z].is_flat())
                .unwrap_or(0);
            for (face, (dx, dy)) in [
                (0usize, (-1i32, 0i32)),
                (1, (1, 0)),
                (2, (0, -1)),
                (3, (0, 1)),
            ] {
                let nx = i32::from(x) + dx;
                let ny = i32::from(y) + dy;
                if !(0..=255).contains(&nx) || !(0..=255).contains(&ny) {
                    continue;
                }
                let (n_min_px, n_water) = col_min_top(&grid[idx(nx as u8, ny as u8)]);
                let wall_tile = if n_water { river_wall } else { wacker_wall };
                for (z, b) in col.iter().enumerate().take(self_top + 1).skip(1) {
                    if (z + 1) * 64 <= n_min_px {
                        continue;
                    }
                    let g = (b.type_map >> 4) & 7;
                    let s = b.slope();
                    if (g == 0 || g == 5 || s != 0) && b.faces[face] == 0 {
                        let non_degen = if s == 0 {
                            true
                        } else {
                            let th = ppc_render::city_mesh::slope_corners(s);
                            match face {
                                0 => th[0] > 0 || th[3] > 0,
                                1 => th[2] > 0 || th[1] > 0,
                                2 => th[1] > 0 || th[0] > 0,
                                _ => th[3] > 0 || th[2] > 0,
                            }
                        };
                        if non_degen {
                            wall_edits.push((idx(x, y), z, face, wall_tile));
                        }
                    }
                }
            }
        }
    }
    for (ci, z, face, tile) in wall_edits {
        grid[ci][z].faces[face] = tile;
    }

    // Elevated "El" closed loops at z=4 (transparent lid) + z=5 (RAILWAY | hint)
    for lp in &spec.el_loop {
        let track_lid = tiles.lid_id(&lp.lid)?;
        let corner_lid = lp
            .corner_lid
            .as_deref()
            .map(|n| tiles.lid_id(n))
            .transpose()?;
        let plat_lid = lp
            .platform_lid
            .as_deref()
            .map(|n| tiles.lid_id(n))
            .transpose()?;
        let col_side = lp
            .column_side
            .as_deref()
            .map(|n| tiles.side_id(n))
            .transpose()?;

        let mut coords: Vec<(u8, u8)> = Vec::new();
        for x in lp.x0..=lp.x1 {
            coords.push((x, lp.y0));
        }
        for y in (lp.y0 + 1)..=lp.y1 {
            coords.push((lp.x1, y));
        }
        for x in (lp.x0..lp.x1).rev() {
            coords.push((x, lp.y1));
        }
        for y in ((lp.y0 + 1)..lp.y1).rev() {
            coords.push((lp.x0, y));
        }

        for &(x, y) in &coords {
            let is_corner = (x == lp.x0 || x == lp.x1) && (y == lp.y0 || y == lp.y1);
            let near_corner = ((x == lp.x0 + 1 || x + 1 == lp.x1) && (y == lp.y0 || y == lp.y1))
                || ((y == lp.y0 + 1 || y + 1 == lp.y1) && (x == lp.x0 || x == lp.x1));
            let station = lp.stations.iter().find(|s| s.x == x && s.y == y);
            let hint: u8 = if let Some(st) = station {
                if st.spawn { 7 } else { 6 }
            } else if lp.wide_curves && !is_corner && near_corner {
                4
            } else {
                0
            };

            let (lid_tile, track_rot): (u8, u8) = if x == lp.x0 && y == lp.y0 {
                (corner_lid.unwrap_or(track_lid), 0)
            } else if x == lp.x1 && y == lp.y0 {
                (corner_lid.unwrap_or(track_lid), 1)
            } else if x == lp.x1 && y == lp.y1 {
                (corner_lid.unwrap_or(track_lid), 2)
            } else if x == lp.x0 && y == lp.y1 {
                (corner_lid.unwrap_or(track_lid), 3)
            } else if x == lp.x0 {
                (track_lid, 0)
            } else if y == lp.y0 {
                (track_lid, 1)
            } else if x == lp.x1 {
                (track_lid, 2)
            } else {
                (track_lid, 3)
            };

            let c = &mut grid[idx(x, y)];
            // Track lid sits on z=4 (top at z=5*64=320px) as a transparent flat lid
            // so the street underneath at z=3 remains visible and drivable.
            c[4] = Block {
                type_map: 0x80 | (u16::from(track_rot & 3) << 14), // FLAT, AIR
                faces: [0, 0, 0, 0, lid_tile],
                ..Block::default()
            };
            c[5] = Block {
                type_map: 0x40, // FIELD (not ROAD -> elevated train, not streetcar tram)
                type_map_ext: 0x80 | hint,
                ..Block::default()
            };

            // Add visual steel support columns every 4 blocks along straight runs
            if let Some(cs) = col_side
                && !is_corner
                && (usize::from(x) + usize::from(y)).is_multiple_of(4)
            {
                let c3 = &mut c[3];
                if ((c3.type_map >> 4) & 7) == 2 {
                    // Add flat portal column on north face of N-S street or west face of E-W street
                    c3.type_map |= 0x80; // FLAT
                    if x == lp.x0 || x == lp.x1 {
                        c3.faces[2] = cs; // North face across N-S avenue
                    } else {
                        c3.faces[0] = cs; // West face across E-W street
                    }
                }
            }
        }

        // Elevated station platforms adjacent to track (z=4 platform block, z=5 PAVEMENT)
        if let Some(plid) = plat_lid {
            let viaduct = tiles.side_id("el_viaduct")?;
            for st in &lp.stations {
                let offsets: Vec<(i32, i32)> = match st.platform_side.as_deref() {
                    Some("W") => (-2..=1).flat_map(|dy| [(-2, dy), (-1, dy)]).collect(),
                    Some("E") => (-2..=1).flat_map(|dy| [(1, dy), (2, dy)]).collect(),
                    Some("N") => (-2..=2).map(|dx| (dx, -1)).collect(),
                    _ => (-2..=2).map(|dx| (dx, 1)).collect(),
                };
                let plat_rot: u8 = match st.platform_side.as_deref() {
                    Some("W") => 0,
                    Some("N") => 1,
                    Some("E") => 2,
                    _ => 3,
                };
                for (dx, dy) in offsets {
                    let px = (i32::from(st.x) + dx).clamp(0, 255) as u8;
                    let py = (i32::from(st.y) + dy).clamp(0, 255) as u8;
                    // Do not overwrite track blocks
                    if coords.contains(&(px, py)) {
                        continue;
                    }
                    let c = &mut grid[idx(px, py)];
                    c[4] = Block {
                        type_map: 0x50 | (u16::from(plat_rot & 3) << 14),
                        faces: [viaduct, viaduct, viaduct, viaduct, plid],
                        ..Block::default()
                    };
                    c[5] = Block {
                        type_map: 0x30, // PAVEMENT beside train doors
                        ..Block::default()
                    };
                }
            }
        }
    }

    for v in &spec.vertical {
        anyhow::ensure!(
            v.x0 <= v.x1 && v.y0 <= v.y1,
            "vertical ({},{})..({},{}) has its corners swapped",
            v.x0,
            v.y0,
            v.x1,
            v.y1
        );
        anyhow::ensure!(
            (1..=5).contains(&v.z),
            "vertical layer {} must be 1..=5",
            v.z
        );
        let side_t = tiles.side_id(&v.side)?;
        let (ox, oy, face_idx): (i32, i32, usize) = match v.edge.as_str() {
            "W" | "w" => (0, 0, 0),
            "E" | "e" => (1, 0, 0),
            "N" | "n" => (0, 0, 2),
            "S" | "s" => (0, 1, 2),
            other => bail!("unknown vertical edge {other:?}"),
        };
        for y in v.y0..=v.y1 {
            for x in v.x0..=v.x1 {
                let tx = i32::from(x) + ox;
                let ty = i32::from(y) + oy;
                if !(0..=255).contains(&tx) || !(0..=255).contains(&ty) {
                    continue;
                }
                let blk = &mut grid[idx(tx as u8, ty as u8)][usize::from(v.z)];
                if blk.slope() != 0 || ((blk.type_map >> 4) & 7) == 5 || blk.faces[face_idx] != 0 {
                    continue;
                }
                blk.type_map |= 0x80;
                blk.faces[face_idx] = side_t;
            }
        }
    }

    let mut b = CmpBuilder::new(spec.style_number);
    b.sample_number(spec.sample_number);
    for y in 0..=255u8 {
        for x in 0..=255u8 {
            let col = &grid[idx(x, y)];
            for (z, &blk) in col.iter().enumerate() {
                if blk != Block::default() {
                    b.set(x, y, z, blk);
                }
            }
        }
    }

    for d in spec.district {
        b.district(District {
            x: d.x,
            y: d.y,
            w: d.w,
            h: d.h,
            sample: d.sample,
            name: d.name,
        });
    }
    anyhow::ensure!(
        spec.police_station.len() <= 6,
        "too many police_station entries ({}, max 6)",
        spec.police_station.len()
    );
    anyhow::ensure!(
        spec.hospital.len() <= 6,
        "too many hospital entries ({}, max 6)",
        spec.hospital.len()
    );
    anyhow::ensure!(
        spec.fire_station.len() <= 6,
        "too many fire_station entries ({}, max 6)",
        spec.fire_station.len()
    );
    for p in spec.police_station {
        b.police_station(BlockPos {
            x: p.x,
            y: p.y,
            z: p.z,
        });
    }
    for p in spec.hospital {
        b.hospital(BlockPos {
            x: p.x,
            y: p.y,
            z: p.z,
        });
    }
    for p in spec.fire_station {
        b.fire_station(BlockPos {
            x: p.x,
            y: p.y,
            z: p.z,
        });
    }
    for rt in spec.route {
        let kind = match rt.kind.as_str() {
            "police" => 0xff,
            "other" => 0xfe,
            "roadblock" => rt
                .district
                .context("roadblock route requires `district` index")?,
            other => bail!("unknown route kind {other:?}"),
        };
        anyhow::ensure!(!rt.points.is_empty(), "route must have at least one point");
        anyhow::ensure!(
            rt.points.len() <= usize::from(u8::MAX),
            "route exceeds max 255 nodes"
        );
        let nodes = rt
            .points
            .into_iter()
            .map(|[x, y, z]| BlockPos { x, y, z })
            .collect();
        b.route(ppc_formats::cmp::Route { kind, nodes });
    }
    for o in spec.object {
        let (kind, is_car) = object_kind_and_is_car(&o.kind)?;
        let (ox, oy) = if o.pixels {
            (o.x, o.y)
        } else {
            (o.x * 64 + 32, o.y * 64 + 32)
        };
        let oz = 6 * 64 - 1 - o.z * 64;
        b.object(StartupObject {
            x: ox,
            y: oy,
            z: oz,
            kind,
            remap: if is_car { 128 + o.remap } else { o.remap },
            rotation: o.rotation,
            pitch: 0,
            roll: 0,
        });
    }

    // Emit static tree trunk colliders (kind == 68) aligned to the canopy centers
    // of walkable `sidewalk_tree`, `grass_trees`, and `tree_canopy` tiles.
    type TreeLidOffsets = &'static [(i16, i16)];
    let tree_lids: [(Option<u8>, TreeLidOffsets); 3] = [
        (tiles.lid.get("sidewalk_tree").copied(), &[(30, 30)]),
        (
            tiles.lid.get("grass_trees").copied(),
            &[(16, 12), (46, 26), (20, 46)],
        ),
        (
            tiles.lid.get("tree_canopy").copied(),
            &[(16, 16), (48, 16), (16, 48), (48, 48)],
        ),
    ];
    for y in 0..=255u8 {
        for x in 0..=255u8 {
            for z in 1..6usize {
                let block = grid[idx(x, y)][z];
                let g = (block.type_map >> 4) & 7;
                if !(2..=4).contains(&g) || block.slope() != 0 {
                    continue;
                }
                let floor = grid[idx(x, y)][z - 1];
                let lid_t = floor.faces[4];
                if lid_t == 0 {
                    continue;
                }
                let Some((_, offsets)) = tree_lids.iter().find(|(id, _)| *id == Some(lid_t)) else {
                    continue;
                };
                let rot = (floor.type_map >> 14) & 3;
                let oz = 6 * 64 - 1 - (z as i16) * 64;
                for &(u, v) in *offsets {
                    let (dx, dy) = match rot {
                        0 => (u, v),
                        1 => (64 - v, u),
                        2 => (64 - u, 64 - v),
                        _ => (v, 64 - u),
                    };
                    b.object(StartupObject {
                        x: i16::from(x) * 64 + dx,
                        y: i16::from(y) * 64 + dy,
                        z: oz,
                        kind: 68,
                        remap: 0,
                        rotation: 0,
                        pitch: 0,
                        roll: 0,
                    });
                }
            }
        }
    }

    let bytes = b.build();
    let cmp = Cmp::parse(&bytes).context("validating generated WINDY.CMP")?;
    let block_count = cmp.blocks.len();
    fs::write(gtadata.join("WINDY.CMP"), bytes)?;
    Ok(block_count)
}

// ---------------------------------------------------------------------------
// Missions -> GTADATA/MISSION.INI + GTADATA/ENGLISH.FXT
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct MissionFileSpec {
    section: MissionSectionSpec,
    #[serde(default)]
    decl: Vec<MissionDeclSpec>,
    #[serde(default)]
    cmd: Vec<MissionCmdSpec>,
    #[serde(default)]
    fxt: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct MissionSectionSpec {
    id: u32,
    /// Only the first fragment of a section needs these; the rest just name the section.
    #[serde(default)]
    name: String,
    #[serde(default)]
    map: String,
    #[serde(default)]
    settings: Vec<i32>,
}

#[derive(Deserialize)]
struct MissionDeclSpec {
    id: i32,
    flag: Option<i32>,
    pos: [i32; 3],
    kind: String,
    #[serde(default)]
    nums: Vec<i32>,
}

#[derive(Deserialize)]
struct MissionCmdSpec {
    id: i32,
    op: String,
    #[serde(default)]
    nums: Vec<i32>,
}

fn pack_mission(missions_dir: &Path, gtadata: &Path) -> Result<usize> {
    let mut tomls: Vec<PathBuf> = fs::read_dir(missions_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
        })
        .collect();
    tomls.sort();
    anyhow::ensure!(!tomls.is_empty(), "no mission .toml files found");

    // Files that name the same section are fragments of it (a level and the jobs
    // started from its payphones), merged in file-name order.
    struct Section {
        name: String,
        map: String,
        settings: Vec<i32>,
        decls: Vec<String>,
        cmds: Vec<String>,
        decl_ids: std::collections::BTreeSet<i32>,
        cmd_ids: std::collections::BTreeSet<i32>,
    }
    let mut order: Vec<u32> = Vec::new();
    let mut sections: BTreeMap<u32, Section> = BTreeMap::new();
    let mut fxt_map: BTreeMap<String, String> = BTreeMap::new();

    for path in &tomls {
        let text = fs::read_to_string(path)?;
        let spec: MissionFileSpec =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        let id = spec.section.id;
        if !sections.contains_key(&id) {
            order.push(id);
        }
        let section = sections.entry(id).or_insert_with(|| Section {
            name: String::new(),
            map: String::new(),
            settings: Vec::new(),
            decls: Vec::new(),
            cmds: Vec::new(),
            decl_ids: Default::default(),
            cmd_ids: Default::default(),
        });
        if section.name.is_empty() {
            section.name = spec.section.name;
            section.map = spec.section.map;
            section.settings = spec.section.settings;
        }
        for d in &spec.decl {
            anyhow::ensure!(
                section.decl_ids.insert(d.id),
                "{}: declaration {} is already used in section [{id}]",
                path.display(),
                d.id
            );
            let flag_str = d.flag.map_or(String::new(), |f| format!(" {f}"));
            let nums_str = d
                .nums
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(" ");
            section.decls.push(format!(
                "{}{flag_str} ({},{},{}) {} {nums_str}",
                d.id, d.pos[0], d.pos[1], d.pos[2], d.kind
            ));
        }
        for c in &spec.cmd {
            anyhow::ensure!(
                section.cmd_ids.insert(c.id),
                "{}: command label {} is already used in section [{id}]",
                path.display(),
                c.id
            );
            let mut p = [0i32; 5];
            for (i, &v) in c.nums.iter().take(5).enumerate() {
                p[i] = v;
            }
            section.cmds.push(format!(
                "{} {} {} {} {} {} {}",
                c.id, c.op, p[0], p[1], p[2], p[3], p[4]
            ));
        }
        for (k, v) in spec.fxt {
            fxt_map.insert(k, v);
        }
    }

    let mut ini_lines = Vec::new();
    for id in order {
        let section = &sections[&id];
        anyhow::ensure!(
            !section.name.is_empty() && !section.map.is_empty() && !section.settings.is_empty(),
            "section [{id}] has no name, map and settings in any of its files"
        );
        ini_lines.push(format!("[{id}]"));
        ini_lines.push(format!("{}, 22, {}, 0,", section.name, section.map));
        ini_lines.push(
            section
                .settings
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        );
        ini_lines.extend(section.decls.iter().cloned());
        ini_lines.push("-1".to_string());
        ini_lines.extend(section.cmds.iter().cloned());
        ini_lines.push("-1".to_string());
    }
    ini_lines.push("\x1a".to_string());

    let ini_bytes = ini_lines.join("\r\n").into_bytes();
    mission::parse(&ini_bytes).context("validating generated MISSION.INI")?;
    fs::write(gtadata.join("MISSION.INI"), ini_bytes)?;

    let fxt_entries: Vec<FxtEntry> = fxt_map
        .into_iter()
        .map(|(key, val)| FxtEntry {
            key,
            text: val
                .chars()
                .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
                .collect(),
        })
        .collect();
    let fxt_count = fxt_entries.len();
    let fxt_bytes = Fxt::from_entries(fxt_entries).encode();
    Fxt::parse(&fxt_bytes).context("validating generated ENGLISH.FXT")?;
    fs::write(gtadata.join("ENGLISH.FXT"), fxt_bytes)?;

    Ok(fxt_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ppc_assets::{AssetSource, Dataset, Datasets, FsSource, find_windy_city_dir};
    use ppc_formats::cmp::{MAP_DIM, MAP_LAYERS};
    use ppc_render::city_mesh::{CityMesh, TileBanks};

    #[test]
    fn pack_rejects_missing_src_dir() {
        let dir = std::env::temp_dir().join(format!("ppc-pack-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let err = pack(&dir).unwrap_err();
        assert!(err.to_string().contains("missing source directory"));
    }

    #[test]
    fn packed_windy_city_dist_passes_cpu_asset_and_mesh_checks() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let detected = Datasets::detect(&src);
        assert!(detected.present.contains(&Dataset::WindyCity));
        assert!(detected.music.contains(&Dataset::WindyCity));

        let cmp_bytes = src.read("GTADATA/WINDY.CMP").unwrap();
        let cmp = Cmp::parse(&cmp_bytes).unwrap();
        for y in 0..MAP_DIM {
            for x in 0..MAP_DIM {
                let h = cmp.column_height(x, y).min(MAP_LAYERS);
                let has_lid = (0..h).any(|z| {
                    cmp.block(x, y, z)
                        .is_some_and(|b| b.faces[4] != 0 && (b.type_map & 0x80) == 0)
                });
                assert!(has_lid, "column ({x}, {y}) has no floor/lid block");
            }
        }

        let style_bytes = src.read("GTADATA/STYLE001.G24").unwrap();
        let style = Style::parse(&style_bytes).unwrap();
        style.validate().unwrap();
        let mesh = CityMesh::build(
            &cmp,
            TileBanks {
                side: style.side_tiles,
                lid: style.lid_tiles,
            },
        );
        assert_eq!(mesh.stats.bad_tiles, 0);
        assert!(mesh.stats.faces > 0);
        assert!(mesh.stats.lids > 0);

        let fxt = Fxt::parse(&src.read("GTADATA/ENGLISH.FXT").unwrap()).unwrap();
        assert!(!fxt.entries.is_empty());
        let ini = mission::parse(&src.read("GTADATA/MISSION.INI").unwrap()).unwrap();
        assert!(!ini.is_empty());

        for stem in ["LEVEL000", "LEVEL001", "VOCALCOM"] {
            let sdt = src.read(&format!("GTADATA/AUDIO/{stem}.SDT")).unwrap();
            let raw = src.read(&format!("GTADATA/AUDIO/{stem}.RAW")).unwrap();
            let bank = SoundBank::parse(&sdt, raw.len()).unwrap();
            assert!(!bank.entries.is_empty(), "{stem} sound bank empty");
        }
    }

    #[test]
    fn packed_windy_city_trees_collide_with_vehicles() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let cmp = Cmp::parse(&src.read("GTADATA/WINDY.CMP").unwrap()).unwrap();
        let trunk_count = cmp
            .objects
            .iter()
            .filter(|o| o.kind == 68 && o.remap < 128)
            .count();
        assert!(
            trunk_count > 1000,
            "expected >1000 tree trunk colliders, got {trunk_count}"
        );

        let map = ppc_sim::map::SimMap::new(cmp, ppc_sim::map::WallTiles::NONE);
        // Block (48, 136) has `sidewalk_tree` (rot=0, trunk at offset (30, 30) on layer 3).
        let tx = (48 * 64 + 30) << 15;
        let ty = (136 * 64 + 30) << 15;
        assert!(
            map.trunk_hit_obb(3, tx, ty, (0, -16384), (16384, 0), 12, 6),
            "vehicle OBB should hit sidewalk_tree trunk at (48, 136)"
        );

        // Open road block (134, 141) on layer 3 has no trees.
        let rx = (134 * 64 + 32) << 15;
        let ry = (141 * 64 + 32) << 15;
        assert!(
            !map.trunk_hit_obb(3, rx, ry, (0, -16384), (16384, 0), 12, 6),
            "open road at (134, 141) should not hit a tree trunk"
        );
    }

    #[test]
    fn packed_windy_city_traffic_lights_stand_on_corners_and_face_crossings() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let cmp = Cmp::parse(&src.read("GTADATA/WINDY.CMP").unwrap()).unwrap();
        let map = ppc_sim::map::SimMap::new(cmp, ppc_sim::map::WallTiles::NONE);
        let traffic = ppc_sim::traffic::Traffic::new(&map, 1);
        let lamps = traffic.lamps(&map);
        assert!(
            lamps.len() >= 500,
            "expected >=500 traffic lamps across Windy City intersections, got {}",
            lamps.len()
        );
        for l in &lamps {
            let j = l.key;
            assert!(
                traffic.is_junction(j.0, j.1, l.z)
                    || (0..6).any(|z| traffic.is_junction(j.0, j.1, z)),
                "lamp at ({},{}) key ({},{}) does not belong to a junction box",
                l.bx,
                l.by,
                j.0,
                j.1
            );
        }
    }

    #[test]
    fn packed_windy_city_vertical_railings_and_posts_build_flat_mesh() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let cmp = Cmp::parse(&src.read("GTADATA/WINDY.CMP").unwrap()).unwrap();
        let style = Style::parse(&src.read("GTADATA/STYLE001.G24").unwrap()).unwrap();
        let mesh = CityMesh::build(
            &cmp,
            TileBanks {
                side: style.side_tiles,
                lid: style.lid_tiles,
            },
        );
        assert_eq!(mesh.stats.bad_tiles, 0);
        assert!(
            mesh.stats.flat_blocks >= 1500,
            "expected >=1500 flat blocks with vertical railings/posts, got {}",
            mesh.stats.flat_blocks
        );
    }

    #[test]
    fn packed_windy_city_object_sprites_and_skid_marks_are_valid() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let style = Style::parse(&src.read("GTADATA/STYLE001.G24").unwrap()).unwrap();
        let cmp = Cmp::parse(&src.read("GTADATA/WINDY.CMP").unwrap()).unwrap();

        let assert_span = |obj_id: usize, expected_frames: usize| -> std::ops::Range<usize> {
            let info = &style.objects[obj_id];
            let base = style
                .object_sprite(info)
                .unwrap_or_else(|| panic!("missing sprite for object {obj_id:#x}"));
            base..(base + expected_frames)
        };

        let r_briefcase = assert_span(0x00, 1);
        let r_dumpster = assert_span(0x01, 1);
        let r_bin_lid = assert_span(0x02, 7);
        let r_bin = assert_span(0x03, 7);
        let r_cone = assert_span(0x04, 5);
        let r_lump = assert_span(0x05, 3);
        let r_barricade = assert_span(0x06, 12);
        let r_bench = assert_span(0x08, 7);
        let r_smoke = assert_span(0x0a, 11);
        let r_mark = assert_span(0x0b, 4);
        let r_bloody = assert_span(0x0c, 4);
        let r_cloud = assert_span(0x33, 12);
        let r_splash = assert_span(0x36, 12);
        let r_pool = assert_span(0x3f, 12);
        let r_barrel = assert_span(0x45, 7);
        let r_crate_stack = assert_span(0x59, 1);
        let r_crate_smash = assert_span(0x5d, 13);
        let r_hydrant = assert_span(0x66, 7);

        let ranges = [
            r_briefcase.clone(),
            r_dumpster,
            r_bin_lid.clone(),
            r_bin.clone(),
            r_cone,
            r_lump,
            r_barricade,
            r_bench,
            r_smoke,
            r_mark.clone(),
            r_bloody,
            r_cloud,
            r_splash,
            r_pool,
            r_barrel,
            r_crate_stack,
            r_crate_smash,
            r_hydrant,
        ];
        for (i, a) in ranges.iter().enumerate() {
            for (j, b) in ranges.iter().enumerate() {
                if i < j {
                    assert!(
                        a.end <= b.start || b.end <= a.start,
                        "object sprite ranges {a:?} and {b:?} overlap!"
                    );
                }
            }
        }

        // Skid mark frame 0 must be dark charcoal, not a yellow briefcase or trash can.
        let ppc_formats::style::Colour::G24(colour) = &style.colour else {
            panic!("expected G24 colour data");
        };
        let skid_sp = &style.sprites[r_mark.start];
        let paged = style.sprite(r_mark.start).unwrap();
        let pal_idx = colour.sprite_palette(skid_sp.clut.unwrap()).unwrap() as usize;
        let pal = &colour.cluts[pal_idx];
        let opaque: Vec<[u8; 4]> = paged
            .to_vec()
            .into_iter()
            .filter(|&px| px != 0)
            .map(|px| pal[px as usize])
            .collect();
        assert!(!opaque.is_empty(), "skid mark sprite has no opaque pixels");
        let avg_luma: f32 = opaque
            .iter()
            .map(|c| (f32::from(c[0]) + f32::from(c[1]) + f32::from(c[2])) / 3.0)
            .sum::<f32>()
            / opaque.len() as f32;
        assert!(
            avg_luma < 64.0,
            "skid mark should be dark charcoal, got avg_luma={avg_luma}"
        );

        // Startup smashable/bashable props in WINDY.CMP.
        let count_kind = |k: u8| {
            cmp.objects
                .iter()
                .filter(|o| o.kind == k && o.remap < 128)
                .count()
        };
        assert!(count_kind(3) > 0, "expected startup trashcans (kind 3)");
        assert!(count_kind(2) > 0, "expected startup trashcan lids (kind 2)");
        assert!(count_kind(1) > 0, "expected startup dumpsters (kind 1)");
        assert!(count_kind(8) > 0, "expected startup benches (kind 8)");
        assert!(count_kind(69) > 0, "expected startup barrels (kind 69)");
        assert!(
            count_kind(0x59) > 0,
            "expected startup smashable crates (kind 0x59)"
        );
        assert!(
            count_kind(0x66) > 0,
            "expected startup fire hydrants (kind 0x66)"
        );
    }

    #[test]
    fn packed_windy_city_el_tracks_rotate_and_have_no_signals() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let cmp = ppc_formats::cmp::Cmp::parse(
            &fs::read(dist.join("GTADATA/WINDY.CMP")).expect("read WINDY.CMP"),
        )
        .expect("parse WINDY.CMP");
        let style = ppc_formats::style::Style::parse(
            &fs::read(dist.join("GTADATA/STYLE001.G24")).expect("read STYLE001.G24"),
        )
        .expect("parse STYLE001.G24");

        // Straight runs: West=0, North=1, East=2, South=3.
        assert_eq!(cmp.block(92, 100, 4).unwrap().lid_rotation(), 0);
        assert_eq!(cmp.block(110, 62, 4).unwrap().lid_rotation(), 1);
        assert_eq!(cmp.block(134, 100, 4).unwrap().lid_rotation(), 2);
        assert_eq!(cmp.block(110, 144, 4).unwrap().lid_rotation(), 3);

        // Corners use el_track_corner (manifest index 133 -> tile id 134) rotated 0, 1, 2, 3 clockwise.
        for (x, y, rot) in [(92, 62, 0), (134, 62, 1), (134, 144, 2), (92, 144, 3)] {
            let b = cmp.block(x, y, 4).unwrap();
            assert_eq!(
                b.faces[4], 134,
                "corner ({x},{y}) should use el_track_corner"
            );
            assert_eq!(b.lid_rotation(), rot, "corner ({x},{y}) rotation");
        }

        // South-side platform at Clark/Kinzie (118, 63) rotates yellow edge north (3).
        assert_eq!(cmp.block(118, 63, 4).unwrap().lid_rotation(), 3);

        // No animation targets lid tile 7 (el_track, manifest index 6).
        assert!(
            style
                .animations
                .iter()
                .all(|a| !(a.which == 1 && a.tile == 7)),
            "el_track (lid 7) must not have a signal animation"
        );
    }

    #[test]
    fn windy_city_campaign_script_passes_deterministically() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let script_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/scripts/windy_campaign.txt");
        let text = fs::read_to_string(&script_path).unwrap();
        let script = ppc_sim::script::Script::parse(&text).unwrap();
        let dataset: ppc_assets::Dataset = script.game.as_deref().unwrap().parse().unwrap();
        assert_eq!(dataset, ppc_assets::Dataset::WindyCity);

        let src = FsSource::new(&dist);
        let files = ppc_assets::level::find(&src, dataset, script.section.unwrap_or(1)).unwrap();
        let level = ppc_assets::level::Level::load(&src, files.clone()).unwrap();
        let build = || {
            ppc_sim::replay::level_world(
                level.map.clone(),
                level.style.cars.clone(),
                &files.mission,
                false,
                ppc_sim::view::SimView::GAME,
                script.start,
                true,
            )
            .unwrap()
        };
        let opts = ppc_sim::replay::RunOptions {
            ticks: None,
            hash_every: Some(50),
        };
        let first = ppc_sim::replay::run(&mut build(), &script, opts, |_, _| {});
        let second = ppc_sim::replay::run(&mut build(), &script, opts, |_, _| {});
        assert!(
            first.failures.is_empty(),
            "windy_campaign.txt failures: {:?}",
            first.failures
        );
        assert_eq!(first.hashes, second.hashes);
    }

    #[test]
    fn packed_windy_city_lower_wacker_ramps_are_continuous() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let cmp = Cmp::parse(&src.read("GTADATA/WINDY.CMP").unwrap()).unwrap();

        let check_ramp = |x: usize, y: usize, z: usize, expected_slope: u8| {
            let b = cmp
                .block(x, y, z)
                .unwrap_or_else(|| panic!("missing ramp block at ({x},{y}) z={z}"));
            assert_eq!(
                b.slope(),
                expected_slope,
                "ramp ({x},{y}) z={z} expected slope {expected_slope}, got {}",
                b.slope()
            );
            assert!(
                cmp.block(x, y, 3)
                    .is_none_or(|top| *top == Block::default()),
                "ramp ({x},{y}) must stay open air at z=3, got {:?}",
                cmp.block(x, y, 3)
            );
        };

        // Ramp 1: Lake St East Ramp (y=86..=87)
        for y in 86..=87 {
            check_ramp(68, y, 1, 7);
            check_ramp(69, y, 1, 8);
            check_ramp(70, y, 2, 7);
            check_ramp(71, y, 2, 8);
        }
        // Ramp 2: Adams St East Ramp (y=142..=143)
        for y in 142..=143 {
            check_ramp(68, y, 1, 7);
            check_ramp(69, y, 1, 8);
            check_ramp(70, y, 2, 7);
            check_ramp(71, y, 2, 8);
        }
        // Ramp 3: Monroe St West Ramp (y=114..=115)
        for y in 114..=115 {
            check_ramp(61, y, 1, 5);
            check_ramp(60, y, 1, 6);
            check_ramp(59, y, 2, 5);
            check_ramp(58, y, 2, 6);
        }
        // Ramp 4: Van Buren St South Ramp (x=62..=67)
        for x in 62..=67 {
            check_ramp(x, 152, 1, 3);
            check_ramp(x, 153, 1, 4);
            check_ramp(x, 154, 2, 3);
            check_ramp(x, 155, 2, 4);
        }
        // Sunken trench cells near Ramp 1 mouth stay Road at z=1 and Air at z=3.
        for (x, y) in [(62, 85), (63, 85), (67, 85), (62, 86), (63, 86), (63, 87)] {
            let b1 = cmp.block(x, y, 1).expect("Lower Wacker road block at z=1");
            assert_eq!((b1.type_map >> 4) & 7, 2, "expected road at ({x},{y}) z=1");
            assert!(
                cmp.block(x, y, 3)
                    .is_none_or(|top| ((top.type_map >> 4) & 7) == 0 && top.faces[4] == 0),
                "trench ({x},{y}) must stay open air (no solid ground/lid) at z=3, got {:?}",
                cmp.block(x, y, 3)
            );
        }
    }

    #[test]
    fn packed_windy_city_cars_have_distinct_balanced_handling() {
        use ppc_sim::vehicle::{Pedals, Veh};

        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let style = Style::parse(&src.read("GTADATA/STYLE001.G24").unwrap()).unwrap();
        assert_eq!(style.cars.len(), 12);

        struct Stats {
            model: u8,
            max_speed_meta: i16,
            vmax_bps: f64,
            v1s_bps: f64,
            circle_blocks: f64,
        }

        let to_bps = |spd_q16: i64| (spd_q16 as f64 / 65536.0) * (70.0 / 3.0) / 32.0;
        let mut by_model: HashMap<u8, (CarInfo, Stats)> = HashMap::new();

        for (idx, ci) in style.cars.iter().enumerate() {
            // 1. Straight-line acceleration and terminal speed.
            let mut v = Veh::new(ci, idx, 0, 0, 0);
            let throttle = Pedals {
                throttle: true,
                brake: false,
                steer: 0,
                handbrake: false,
            };
            let mut v1s_bps = 0.0;
            for step in 1..=400 {
                v.step(throttle, false, true);
                assert!(v.omega.abs() < (40 << 16) && v.speed() < (40 << 16));
                if step == 23 {
                    v1s_bps = to_bps(v.speed());
                }
            }
            let vmax_bps = to_bps(v.speed());

            // 2. Full-throttle full-lock turning circle.
            let mut vc = Veh::new(ci, idx, 0, 0, 0);
            let turn = Pedals {
                throttle: true,
                brake: false,
                steer: 1,
                handbrake: false,
            };
            let (mut min_x, mut max_x) = (i64::MAX, i64::MIN);
            let (mut min_y, mut max_y) = (i64::MAX, i64::MIN);
            for step in 1..=250 {
                vc.step(turn, false, true);
                assert!(
                    vc.omega.abs() < (40 << 16) && vc.speed() < (40 << 16),
                    "model {} unstable during full-lock turn at step {step}",
                    ci.model
                );
                if step > 80 {
                    min_x = min_x.min(vc.x);
                    max_x = max_x.max(vc.x);
                    min_y = min_y.min(vc.y);
                    max_y = max_y.max(vc.y);
                }
            }
            let circle_blocks = ((max_x - min_x + max_y - min_y) as f64 / 2.0) / (32.0 * 65536.0);

            // 3. High-speed cornering and handbrake turn stability.
            let mut vh = Veh::new(ci, idx, 0, 0, 0);
            for _ in 0..47 {
                vh.step(throttle, false, true);
            }
            let hb_turn = Pedals {
                throttle: true,
                brake: false,
                steer: 1,
                handbrake: true,
            };
            for step in 1..=120 {
                vh.step(hb_turn, false, true);
                assert!(
                    vh.omega.abs() < (40 << 16) && vh.speed() < (40 << 16),
                    "model {} unstable during handbrake turn at step {step}",
                    ci.model
                );
            }

            let stats = Stats {
                model: ci.model,
                max_speed_meta: ci.max_speed,
                vmax_bps,
                v1s_bps,
                circle_blocks,
            };
            by_model.insert(ci.model, (ci.clone(), stats));
        }

        // Strict top-speed hierarchy:
        // bus (1) < boxtruck (3) < fedvan (29) < fireengine (42) < sedan (22)
        // < taxi (70) < ambulance (5) < towncar (18) < chopper (26) < cpd (4)
        // < muscle (31) < superbike (25).
        let order = [1u8, 3, 29, 42, 22, 70, 5, 18, 26, 4, 31, 25];
        for win in order.windows(2) {
            let lo = &by_model[&win[0]].1;
            let hi = &by_model[&win[1]].1;
            assert!(
                lo.vmax_bps < hi.vmax_bps,
                "expected model {} ({:.2} b/s) < model {} ({:.2} b/s)",
                lo.model,
                lo.vmax_bps,
                hi.model,
                hi.vmax_bps
            );
            assert!(
                lo.max_speed_meta < hi.max_speed_meta,
                "expected max_speed {} ({}) < {} ({})",
                lo.model,
                lo.max_speed_meta,
                hi.model,
                hi.max_speed_meta
            );
        }

        let bus = &by_model[&1].1;
        let boxtruck = &by_model[&3].1;
        let sedan = &by_model[&22].1;
        let taxi = &by_model[&70].1;
        let towncar = &by_model[&18].1;
        let cpd = &by_model[&4].1;
        let muscle = &by_model[&31].1;

        assert!(bus.vmax_bps <= 7.0, "bus too fast: {:.2} b/s", bus.vmax_bps);
        assert!(
            (8.0..=10.5).contains(&sedan.vmax_bps),
            "sedan out of range: {:.2} b/s",
            sedan.vmax_bps
        );
        assert!(
            (12.5..=15.0).contains(&muscle.vmax_bps),
            "muscle out of range: {:.2} b/s",
            muscle.vmax_bps
        );
        assert!(
            muscle.vmax_bps >= 2.0 * bus.vmax_bps,
            "expected >=2x speed spread between muscle ({:.2}) and bus ({:.2})",
            muscle.vmax_bps,
            bus.vmax_bps
        );
        assert!(
            muscle.v1s_bps > sedan.v1s_bps && sedan.v1s_bps > bus.v1s_bps,
            "expected distinct 1s launch speeds: muscle={:.2}, sedan={:.2}, bus={:.2}",
            muscle.v1s_bps,
            sedan.v1s_bps,
            bus.v1s_bps
        );

        // Distinct cornering feel.
        assert!(
            taxi.circle_blocks < sedan.circle_blocks,
            "taxi ({:.2}) should turn tighter than sedan ({:.2})",
            taxi.circle_blocks,
            sedan.circle_blocks
        );
        assert!(
            sedan.circle_blocks < towncar.circle_blocks
                && sedan.circle_blocks < boxtruck.circle_blocks,
            "sedan ({:.2}) should turn tighter than towncar ({:.2}) and boxtruck ({:.2})",
            sedan.circle_blocks,
            towncar.circle_blocks,
            boxtruck.circle_blocks
        );
        assert!(
            cpd.circle_blocks < muscle.circle_blocks,
            "cpd ({:.2}) should turn tighter than muscle ({:.2})",
            cpd.circle_blocks,
            muscle.circle_blocks
        );

        // Sedan and taxi must not share identical handling parameters.
        let sedan_ci = &by_model[&22].0;
        let taxi_ci = &by_model[&70].0;
        assert_ne!(sedan_ci.thrust, taxi_ci.thrust);
        assert_ne!(sedan_ci.turn_ratio, taxi_ci.turn_ratio);
        assert_ne!(sedan_ci.tyre_adhesion_y, taxi_ci.tyre_adhesion_y);

        // Both motorbikes use CLASS_BIKE (3), have no car doors, and turn nimbly.
        let superbike_ci = &by_model[&25].0;
        let chopper_ci = &by_model[&26].0;
        assert_eq!(superbike_ci.vtype, 3);
        assert_eq!(chopper_ci.vtype, 3);
        assert!(superbike_ci.doors.is_empty());
        assert!(chopper_ci.doors.is_empty());
        assert!(
            by_model[&25].1.circle_blocks < muscle.circle_blocks,
            "superbike ({:.2}) should turn tighter than muscle ({:.2})",
            by_model[&25].1.circle_blocks,
            muscle.circle_blocks
        );

        // Every car with doors has its door_point strictly outside its hull (so cops
        // can reach the door to arrest and the player walks up beside the door, not inside).
        for ci in &style.cars {
            if ci.vtype == ppc_sim::vehicle::CLASS_BIKE {
                continue;
            }
            let d = ci.doors.first().expect("car should have a driver door");
            assert!(
                d.rpx > ci.width / 2,
                "model {} door rpx ({}) must sit outside half-width ({})",
                ci.model,
                d.rpx,
                ci.width / 2
            );
            let (dx, dy) = ppc_sim::cars::door_point(ci, 0, 0, 0);
            assert!(
                !ppc_sim::cars::body_hit(
                    0,
                    0,
                    0,
                    i32::from(ci.length >> 1) / 2,
                    i32::from(ci.width >> 1) / 2,
                    dx,
                    dy,
                    1,
                ),
                "model {} door_point ({},{}) lies inside its own collision hull",
                ci.model,
                dx >> 16,
                dy >> 16
            );
        }
    }

    #[test]
    fn packed_windy_city_ped_sprites_have_consistent_size() {
        let Some(dist) = find_windy_city_dir() else {
            return;
        };
        let src = FsSource::new(&dist);
        let style = Style::parse(&src.read("GTADATA/STYLE001.G24").unwrap()).unwrap();
        assert_eq!(style.sprite_count(SpriteCategory::Ped), 378);

        #[derive(Clone, Copy)]
        struct PedMetrics {
            opaque_px: usize,
            bbox_w: usize,
            bbox_h: usize,
            cx: f64,
            cy: f64,
            jacket_w: usize,
            jacket_px: usize,
            hair_px: usize,
            hair_cx: f64,
            hair_cy: f64,
            trouser_px: usize,
        }

        let measure = |frame: usize| -> PedMetrics {
            let sp_idx = style
                .sprite_index(SpriteCategory::Ped, frame)
                .unwrap_or_else(|| panic!("missing ped frame {frame}"));
            let sp = &style.sprites[sp_idx];
            assert_eq!(
                (sp.width, sp.height),
                (20, 20),
                "ped frame {frame} dimensions must be 20x20"
            );
            let pixels = style.sprite(sp_idx).unwrap().to_vec();
            assert_eq!(pixels.len(), 400);

            let (mut min_x, mut max_x, mut min_y, mut max_y) = (20, 0, 20, 0);
            let (mut sum_x, mut sum_y, mut opaque_px) = (0usize, 0usize, 0usize);
            let (mut j_min_x, mut j_max_x, mut jacket_px) = (20, 0, 0usize);
            let (mut h_sum_x, mut h_sum_y, mut hair_px) = (0usize, 0usize, 0usize);
            let mut trouser_px = 0usize;

            for y in 0..20usize {
                for x in 0..20usize {
                    let idx = pixels[y * 20 + x];
                    if idx == 0 {
                        continue;
                    }
                    opaque_px += 1;
                    sum_x += x;
                    sum_y += y;
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    match idx {
                        3..=4 => {
                            hair_px += 1;
                            h_sum_x += x;
                            h_sum_y += y;
                        }
                        5..=7 => {
                            jacket_px += 1;
                            j_min_x = j_min_x.min(x);
                            j_max_x = j_max_x.max(x);
                        }
                        8..=9 => trouser_px += 1,
                        _ => {}
                    }
                }
            }
            assert!(opaque_px > 0, "ped frame {frame} is empty");
            PedMetrics {
                opaque_px,
                bbox_w: max_x - min_x + 1,
                bbox_h: max_y - min_y + 1,
                cx: sum_x as f64 / opaque_px as f64,
                cy: sum_y as f64 / opaque_px as f64,
                jacket_w: if jacket_px > 0 {
                    j_max_x - j_min_x + 1
                } else {
                    0
                },
                jacket_px,
                hair_px,
                hair_cx: if hair_px > 0 {
                    h_sum_x as f64 / hair_px as f64
                } else {
                    0.0
                },
                hair_cy: if hair_px > 0 {
                    h_sum_y as f64 / hair_px as f64
                } else {
                    0.0
                },
                trouser_px,
            }
        };

        for frame in 0..189usize {
            let m = measure(frame);
            assert!(
                m.hair_px > 0 && m.jacket_px > 0,
                "ped frame {frame} must contain both hair and jacket remap indices"
            );
        }

        let stand = measure(98);
        let check_upright_group = |name: &str, frames: &[usize], cyclic: bool| {
            let ms: Vec<PedMetrics> = frames.iter().map(|&f| measure(f)).collect();
            for (&f, m) in frames.iter().zip(&ms) {
                assert!(
                    (11..=15).contains(&m.bbox_w),
                    "{name} frame {f} opaque width {} outside 11..=15",
                    m.bbox_w
                );
                assert!(
                    (10..=14).contains(&m.jacket_w),
                    "{name} frame {f} jacket width {} outside 10..=14",
                    m.jacket_w
                );
                let j_rel = m.jacket_px as f64 / stand.jacket_px as f64;
                assert!(
                    (0.70..=1.30).contains(&j_rel),
                    "{name} frame {f} jacket px {} ({j_rel:.2}x stand {}) out of +-30% bounds",
                    m.jacket_px,
                    stand.jacket_px
                );
                let h_rel = m.hair_px as f64 / stand.hair_px as f64;
                assert!(
                    (0.70..=1.30).contains(&h_rel),
                    "{name} frame {f} hair px {} ({h_rel:.2}x stand {}) out of +-30% bounds",
                    m.hair_px,
                    stand.hair_px
                );
                assert!(
                    (m.hair_cx - stand.hair_cx).abs() <= 1.8
                        && (m.hair_cy - stand.hair_cy).abs() <= 1.8,
                    "{name} frame {f} hair centroid ({:.2}, {:.2}) drifted from stand ({:.2}, {:.2})",
                    m.hair_cx,
                    m.hair_cy,
                    stand.hair_cx,
                    stand.hair_cy
                );
                assert!(
                    (m.cx - 9.5).abs() <= 1.5 && (m.cy - 9.5).abs() <= 2.0,
                    "{name} frame {f} opaque centroid ({:.2}, {:.2}) off-center",
                    m.cx,
                    m.cy
                );
            }
            let pairs = if cyclic {
                ms.len()
            } else {
                ms.len().saturating_sub(1)
            };
            for i in 0..pairs {
                let a = ms[i];
                let b = ms[(i + 1) % ms.len()];
                let px_diff = a.opaque_px.abs_diff(b.opaque_px) as f64
                    / (a.opaque_px.max(b.opaque_px) as f64);
                assert!(
                    px_diff <= 0.25,
                    "{name} frames {}->{} pixel delta {:.2} > 0.25",
                    frames[i],
                    frames[(i + 1) % frames.len()],
                    px_diff
                );
                assert!(
                    a.bbox_w.abs_diff(b.bbox_w) <= 2 && a.bbox_h.abs_diff(b.bbox_h) <= 3,
                    "{name} frames {}->{} bbox jump {}x{} -> {}x{}",
                    frames[i],
                    frames[(i + 1) % frames.len()],
                    a.bbox_w,
                    a.bbox_h,
                    b.bbox_w,
                    b.bbox_h
                );
            }
        };

        let walk: Vec<usize> = (0..8).collect();
        let run: Vec<usize> = (8..16).collect();
        let armed_walk: Vec<usize> = (99..107).collect();
        let armed_run: Vec<usize> = (107..115).collect();
        let punch: Vec<usize> = (50..56).collect();
        let run_punch: Vec<usize> = (181..189).collect();

        check_upright_group("stand", &[98], false);
        check_upright_group("walk", &walk, true);
        check_upright_group("run", &run, true);
        check_upright_group("armed_stand", &[89], false);
        check_upright_group("armed_walk", &armed_walk, true);
        check_upright_group("armed_run", &armed_run, true);
        check_upright_group("punch", &punch, false);
        check_upright_group("run_punch", &run_punch, true);

        for frame in 41..=44 {
            let m = measure(frame);
            assert!(
                m.hair_px > 0 && m.jacket_px > 0 && m.trouser_px > 0,
                "lying frame {frame} must contain hair, jacket, and trousers"
            );
            assert!(
                (10..=14).contains(&m.bbox_w),
                "lying frame {frame} width {} outside 10..=14",
                m.bbox_w
            );
        }

        let civ_clut = style.sprites[style.sprite_index(SpriteCategory::Ped, 98).unwrap()].clut;
        for f in 0..189usize {
            let civ_m = measure(f);
            let cop_frame = 189 + f;
            let cop_sp_idx = style
                .sprite_index(SpriteCategory::Ped, cop_frame)
                .unwrap_or_else(|| panic!("missing cop ped frame {cop_frame}"));
            let cop_sp = &style.sprites[cop_sp_idx];
            assert_ne!(
                cop_sp.clut, civ_clut,
                "cop ped frame {cop_frame} should use dedicated CPD CLUT"
            );
            let cop_m = measure(cop_frame);
            assert!(cop_m.opaque_px > 0, "cop ped frame {cop_frame} is empty");
            assert!(
                cop_m.bbox_w.abs_diff(civ_m.bbox_w) <= 1
                    && cop_m.bbox_h.abs_diff(civ_m.bbox_h) <= 1,
                "cop frame {cop_frame} bbox {}x{} diverges from civ frame {f} {}x{}",
                cop_m.bbox_w,
                cop_m.bbox_h,
                civ_m.bbox_w,
                civ_m.bbox_h
            );
            assert!(
                (cop_m.cx - 9.5).abs() <= 1.5 && (cop_m.cy - 9.5).abs() <= 2.0,
                "cop frame {cop_frame} opaque centroid ({:.2}, {:.2}) off-center",
                cop_m.cx,
                cop_m.cy
            );
        }
    }

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn new(name: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("ppc_pack_{name}_{}_{n}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_test_wav(path: &Path, tag: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) {
        let block_align = channels * (bits / 8);
        let byte_rate = rate * u32::from(block_align);
        let mut buf = Vec::new();
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        buf.extend_from_slice(data);
        fs::write(path, buf).unwrap();
    }

    #[test]
    fn converts_arbitrary_wav_formats_to_bank_pcm() {
        let dir = TempTestDir::new("wav_conv");

        // 1. 16-bit stereo 44.1 kHz -> U8 mono (average of +0.5 and -0.5 -> ~128).
        let mut p16 = Vec::new();
        p16.extend_from_slice(&16384i16.to_le_bytes());
        p16.extend_from_slice(&(-16384i16).to_le_bytes());
        p16.extend_from_slice(&32767i16.to_le_bytes());
        p16.extend_from_slice(&32767i16.to_le_bytes());
        let wav16 = dir.0.join("s16.wav");
        write_test_wav(&wav16, 1, 2, 44100, 16, &p16);
        let (rate, u8_mono) =
            read_and_convert_audio(&wav16, SampleFormat::U8, false, false).unwrap();
        assert_eq!(rate, 44100);
        assert_eq!(u8_mono, vec![128, 255]);

        // 2. 24-bit mono 48 kHz -> I16 stereo (duplicated L/R).
        let p24 = [0x00u8, 0x00, 0x40];
        let wav24 = dir.0.join("m24.wav");
        write_test_wav(&wav24, 1, 1, 48000, 24, &p24);
        let (rate24, i16_st) =
            read_and_convert_audio(&wav24, SampleFormat::I16, true, false).unwrap();
        assert_eq!(rate24, 48000);
        assert_eq!(i16_st.len(), 4);
        let l = i16::from_le_bytes([i16_st[0], i16_st[1]]);
        let r = i16::from_le_bytes([i16_st[2], i16_st[3]]);
        assert_eq!(l, r);
        assert!((l - 16384).abs() <= 1);

        // 3. 32-bit float stereo -> I16 mono.
        let mut pf32 = Vec::new();
        pf32.extend_from_slice(&0.5f32.to_le_bytes());
        pf32.extend_from_slice(&0.5f32.to_le_bytes());
        let wavf32 = dir.0.join("f32.wav");
        write_test_wav(&wavf32, 3, 2, 44100, 32, &pf32);
        let (rate32, i16_mono) =
            read_and_convert_audio(&wavf32, SampleFormat::I16, false, false).unwrap();
        assert_eq!(rate32, 44100);
        assert_eq!(i16_mono.len(), 2);
        assert!((i16::from_le_bytes([i16_mono[0], i16_mono[1]]) - 16384).abs() <= 1);

        // 4. 8-bit U8 mono -> U8 mono round-trip.
        let wavu8 = dir.0.join("u8.wav");
        write_test_wav(&wavu8, 1, 1, 11025, 8, &[10, 128, 250]);
        let (rate8, u8_rt) =
            read_and_convert_audio(&wavu8, SampleFormat::U8, false, false).unwrap();
        assert_eq!(rate8, 11025);
        assert_eq!(u8_rt, vec![10, 128, 250]);
    }

    fn unhex(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn flac_converts_like_the_same_wav() {
        let dir = TempTestDir::new("flac_conv");

        // 16 frames each: 8-bit mono, 16-bit stereo and 24-bit mono.
        let s8 = "664c6143800000221000100000001a00001a02b1107000000010e24021fd3412\
            facc1068212579eba0f9fff86d02000f2b11ce43c500a58a400cc993264c9932\
            64c93448";
        let s16 = "664c6143800000221000100000002d00002d0bb802f0000000100246755b7f4f\
            19cab5e0d845d15aac02fff86aa8000f4210103c3fff0787ffe0f0fffc1e1fff\
            83c3fff0787ffe0f0fffc1e1fff80c000a222222201240";
        let s24 = "664c614380000022100010000000110000110bb801700000001093890ec77198\
            9957b9e2d9609764e5fffff86a0c000fa103000005dddddddc19ed";
        let p8: Vec<u8> = (0..16).map(|i| [10, 128, 250][i % 3]).collect();
        let p16: Vec<u8> = (0..16)
            .flat_map(|i| [[16384i16, -16384], [32767, 32767]][i % 2])
            .flat_map(i16::to_le_bytes)
            .collect();
        let p24: Vec<u8> = (0..16)
            .flat_map(|i| [[0x00u8, 0x00, 0x40], [0x00, 0x00, 0xC0]][i % 2])
            .collect();

        for (name, flac, channels, rate, bits, pcm) in [
            ("s8", s8, 1, 11025, 8, p8),
            ("s16", s16, 2, 48000, 16, p16),
            ("s24", s24, 1, 48000, 24, p24),
        ] {
            let flac_path = dir.0.join(format!("{name}.flac"));
            let wav_path = dir.0.join(format!("{name}.wav"));
            fs::write(&flac_path, unhex(flac)).unwrap();
            write_test_wav(&wav_path, 1, channels, rate, bits, &pcm);
            for (format, stereo) in [
                (SampleFormat::U8, false),
                (SampleFormat::I16, false),
                (SampleFormat::I16, true),
            ] {
                let from_flac = read_and_convert_audio(&flac_path, format, stereo, false).unwrap();
                let from_wav = read_and_convert_audio(&wav_path, format, stereo, false).unwrap();
                assert_eq!(from_flac, from_wav, "{name} {format:?} stereo={stereo}");
                assert_eq!(from_flac.0, rate);
            }
        }

        // A cut-off file is an error, not a short sound.
        let cut = dir.0.join("cut.flac");
        let whole = unhex(s16);
        fs::write(&cut, &whole[..whole.len() - 10]).unwrap();
        assert!(read_and_convert_audio(&cut, SampleFormat::U8, false, false).is_err());
    }

    #[test]
    fn trims_leading_and_trailing_silence_when_enabled() {
        let dir = TempTestDir::new("wav_trim");
        let rate = 10000u32;
        // 100 ms silence + 200 ms loud tone + 700 ms silence = 1.0 s (10000 frames).
        let mut p16 = Vec::new();
        for i in 0..10000 {
            let s: i16 = if (1000..3000).contains(&i) { 16000 } else { 0 };
            p16.extend_from_slice(&s.to_le_bytes());
        }
        let wav = dir.0.join("oneshot.wav");
        write_test_wav(&wav, 1, 1, rate, 16, &p16);

        let (_, untrimmed) = read_and_convert_audio(&wav, SampleFormat::U8, false, false).unwrap();
        assert_eq!(untrimmed.len(), 10000);

        let (_, trimmed) = read_and_convert_audio(&wav, SampleFormat::U8, false, true).unwrap();
        // 5 ms lead pad (50) + 200 ms active (2000) + 20 ms trail pad (200) = 2250 frames.
        assert_eq!(trimmed.len(), 2250);
    }

    #[test]
    fn collects_audio_overrides_by_name_and_index() {
        let dir = TempTestDir::new("wav_ov");
        fs::write(dir.0.join("033_pistol.wav"), b"a").unwrap();
        fs::write(dir.0.join("28.wav"), b"b").unwrap();
        fs::write(dir.0.join("033_pistol.flac"), b"c").unwrap();
        fs::write(dir.0.join("039_explosion.FLAC"), b"d").unwrap();
        fs::write(dir.0.join("notes.txt"), b"e").unwrap();
        let ov = collect_audio_overrides(&dir.0).unwrap();
        // The `.wav` wins over the `.flac` of the same sound.
        assert_eq!(
            ov.by_name.get("033_pistol").unwrap(),
            &dir.0.join("033_pistol.wav")
        );
        assert_eq!(ov.by_index.get(&33).unwrap(), &dir.0.join("033_pistol.wav"));
        assert_eq!(ov.by_index.get(&28).unwrap(), &dir.0.join("28.wav"));
        assert_eq!(
            ov.by_name.get("039_explosion").unwrap(),
            &dir.0.join("039_explosion.FLAC")
        );
        assert_eq!(
            ov.by_index.get(&39).unwrap(),
            &dir.0.join("039_explosion.FLAC")
        );
        assert!(!ov.by_name.contains_key("notes"));
    }
}
