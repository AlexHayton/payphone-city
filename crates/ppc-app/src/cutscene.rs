//! A chapter's cut-scene: its still, its voice and its subtitles.
//!
//! Measured in GTA8.EXE (`docs/M6B_PROBES.md`, _Briefing stills_): the scene
//! is a chapter's ending. It plays when the chapter is passed, before the
//! result screen, and again on Space from the city map or the result screen
//! once seen. It ends by itself when the voice (`AUDIO/n.WAV`) ends, or at
//! once on Esc or Enter. The subtitles are the FXT keys `cutNM`, centred in
//! `CUTTEXT.FON`, rows 424 to 447.
//!
//! Over the still go its lip-sync overlays, `CUTnmT.FON`: a mouth, eyes, a
//! hand or a cigarette, each a few glyphs drawn at one place. GTA8 plays the
//! same fixed sequence of them every time a scene runs (two replays in one
//! session matched to a frame), so `timeline` holds what it showed, measured
//! frame by frame from DOSBox-X captures, with the subtitle cues.

use egui::{Align, Key, Sense, Ui};
use ppc_assets::{AssetSource, Dataset};
use ppc_formats::fxt::{Fxt, cp1252_to_string};

use crate::menu::art::{Art, Canvas};

#[rustfmt::skip]
mod timeline;
#[rustfmt::skip]
mod london;

/// What GTA8 shows over a scene's still, measured.
pub struct Scene {
    /// When each subtitle line comes up, in ms from the still's first frame.
    pub subtitles_ms: &'static [u32],
    /// In drawing order, a later one on top.
    pub overlays: &'static [Overlay],
}

/// One `CUTnmT.FON` and what it shows when.
pub struct Overlay {
    /// The glyphs' top left on the 640 × 480 still.
    pub x: u16,
    pub y: u16,
    /// From each time in ms, the glyph shown until the next, or `NONE`.
    pub steps: &'static [(u32, u8)],
}

/// A step that shows no glyph: the still's own pixels show through.
pub const NONE: u8 = 255;

impl Overlay {
    /// The glyph shown `ms` into the scene, if any.
    pub fn glyph_at(&self, ms: u32) -> Option<usize> {
        let k = self
            .steps
            .partition_point(|&(t, _)| t <= ms)
            .checked_sub(1)?;
        let g = self.steps[k].1;
        (g != NONE).then_some(usize::from(g))
    }
}

/// For lines the table has no cue for (a translation with more lines than
/// the English voice has), where the first comes up and how long before the
/// voice's end the last has had its share: CUT0's spacing.
const FIRST_LINE_SECS: f64 = 3.0;
const LAST_LINE_TAIL_SECS: f64 = 1.1;

/// What the app's audio should do for the scene.
pub enum CutsceneAudio {
    Start(Vec<u8>),
    Stop,
}

pub struct Cutscene {
    timeline: Option<&'static Scene>,
    hidden: &'static [u32],
    subtitle_y: f32,
    /// `CUTn`.
    stem: String,
    lines: Vec<String>,
    secs: f64,
    /// egui's clock when the scene was first drawn.
    started: Option<f64>,
    audio: Option<CutsceneAudio>,
}

pub fn index_of(dataset: Dataset, section: u32) -> Option<usize> {
    match dataset {
        Dataset::Gta => crate::menu::SECTIONS.iter().position(|&s| s == section),
        Dataset::London69 if (1..=4).contains(&section) => Some(section as usize - 1),
        Dataset::London61 if section == 1 => Some(0),
        _ => None,
    }
}

/// The length in seconds of a RIFF PCM `.WAV`: its `data` chunk over the
/// `fmt ` chunk's byte rate.
pub fn wav_secs(wav: &[u8]) -> Option<f64> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut byte_rate, mut data) = (12, None, None);
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let len = u32::from_le_bytes(wav[at + 4..at + 8].try_into().ok()?) as usize;
        let body = at + 8;
        if id == b"fmt " {
            byte_rate = Some(u32::from_le_bytes(
                wav.get(body + 8..body + 12)?.try_into().ok()?,
            ));
        } else if id == b"data" {
            data = Some(len.min(wav.len() - body));
        }
        at = body + len + (len & 1);
    }
    let rate = byte_rate.filter(|&r| r > 0)?;
    Some(data? as f64 / f64::from(rate))
}

/// When each of `n` subtitles of scene `index` comes up in a voice of
/// `secs` seconds: when GTA8 showed them, or evenly spread when the count
/// differs from what was measured.
fn cue_secs(scene: Option<&Scene>, n: usize, secs: f64) -> Vec<f64> {
    if let Some(s) = scene.filter(|s| s.subtitles_ms.len() == n) {
        return s
            .subtitles_ms
            .iter()
            .map(|&ms| f64::from(ms) / 1000.)
            .collect();
    }
    let step = (secs - FIRST_LINE_SECS - LAST_LINE_TAIL_SECS).max(0.) / n.max(1) as f64;
    (0..n).map(|k| FIRST_LINE_SECS + k as f64 * step).collect()
}

impl Cutscene {
    /// Chapter `index`'s scene: `None` when the game has none or its files
    /// are missing. London uses separate stills and voices in the UK directory.
    pub fn load(src: &dyn AssetSource, dataset: Dataset, index: usize) -> Option<Self> {
        let id = match dataset {
            Dataset::Gta if index < crate::menu::SECTIONS.len() => index.to_string(),
            Dataset::London69 if index < 4 => index.to_string(),
            Dataset::London61 if index == 0 => "0E".into(),
            _ => return None,
        };
        let base = dataset.base_dir();
        // GTA8_61 reuses the indexed CUT0 art but plays 0E.WAV.
        let shared = dataset == Dataset::London61
            && src.exists("GTADATA/UK/CUT0.RAT")
            && src.exists("GTADATA/UK/CUT0.ACT");
        let stem = if shared {
            "CUT0".to_owned()
        } else {
            format!("CUT{id}")
        };
        if !src.exists(&format!("{base}/{stem}.RAT")) && !src.exists(&format!("{base}/{stem}.RAW"))
        {
            return None;
        }
        let wav = src.read(&format!("{base}/AUDIO/{id}.WAV")).ok()?;
        let secs = wav_secs(&wav)?;
        let mut lines = crate::hud::load_fxt(src, dataset)
            .map(|fxt| subtitles(&fxt, index))
            .unwrap_or_default();
        let london_index = match dataset {
            Dataset::London69 => Some(index),
            Dataset::London61 if shared => Some(4),
            _ => None,
        };
        let timeline = if dataset == Dataset::Gta {
            timeline::SCENES.get(index)
        } else {
            london_index.map(|i| &london::SCENES[i])
        };
        if shared && lines.len() == 6 {
            // Only four subtitle intervals appear in the 8-bit replay.
            lines.truncate(4);
        }
        let hidden = london_index
            .filter(|&i| london::SCENES[i].subtitles_ms.len() == lines.len())
            .map_or(&[][..], |i| london::HIDDEN[i]);
        Some(Self {
            timeline,
            hidden,
            subtitle_y: if dataset == Dataset::Gta { 424. } else { 448. },
            stem,
            lines,
            secs,
            started: None,
            audio: Some(CutsceneAudio::Start(wav)),
        })
    }

    /// What the audio should do now, once.
    pub fn take_audio(&mut self) -> Option<CutsceneAudio> {
        self.audio.take()
    }

    /// Draw the scene. False once it is over: the voice has ended, or Esc,
    /// Enter, a click or a tap has ended it; the voice is then told to stop.
    pub fn draw(&mut self, ui: &mut Ui, art: &mut Art, src: &dyn AssetSource) -> bool {
        let now = ui.input(|i| i.time);
        let start = *self.started.get_or_insert(now);
        let t = now - start;
        let skip = ui.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter));
        let clicked = ui
            .interact(
                ui.max_rect(),
                ui.scope_id().with("cutscene"),
                Sense::click(),
            )
            .clicked();
        if skip || clicked || t >= self.secs {
            self.audio = Some(CutsceneAudio::Stop);
            return false;
        }
        let mut c = Canvas::new(ui, art, src);
        c.still(&self.stem);
        let ms = (t * 1000.) as u32;
        let overlays = self.timeline.map_or(&[][..], |s| s.overlays);
        for (k, o) in overlays.iter().enumerate() {
            if let Some(g) = o.glyph_at(ms) {
                let font = format!("{}{k}", self.stem);
                c.cut_overlay(&font, g, f32::from(o.x), f32::from(o.y));
            }
        }
        let cues = cue_secs(self.timeline, self.lines.len(), self.secs);
        if let Some(k) = cues.iter().rposition(|&cue| t >= cue)
            && !self
                .hidden
                .iter()
                .any(|&end| end <= ms && f64::from(end) / 1000. >= cues[k])
        {
            c.text(
                "CUTTEXT",
                &self.lines[k],
                320.,
                self.subtitle_y,
                Align::Center,
            );
        }
        ui.ctx().request_repaint();
        true
    }
}

/// Chapter `index`'s subtitles, `cut{index}0` onwards while they last.
fn subtitles(fxt: &Fxt, index: usize) -> Vec<String> {
    (0..10)
        .map_while(|n| fxt.get(&format!("cut{index}{n}")).map(cp1252_to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(data_len: usize, byte_rate: u32) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&[1, 0, 2, 0]);
        w.extend_from_slice(&22050u32.to_le_bytes());
        w.extend_from_slice(&byte_rate.to_le_bytes());
        w.extend_from_slice(&[4, 0, 16, 0]);
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data_len as u32).to_le_bytes());
        w.resize(w.len() + data_len, 0);
        w
    }

    #[test]
    fn a_wav_lasts_its_data_over_its_byte_rate() {
        assert_eq!(wav_secs(&wav(88200 * 2, 88200)), Some(2.0));
        assert_eq!(wav_secs(b"RIFX0000WAVE"), None);
    }

    #[test]
    fn cut0s_three_lines_come_when_gta8_showed_them() {
        let cues = cue_secs(timeline::SCENES.first(), 3, 17.85);
        for (got, want) in cues.iter().zip([3.03, 7.86, 11.76]) {
            assert!((got - want).abs() < 0.01, "{cues:?}");
        }
        // A fourth line has no cue measured: the lines are spread instead.
        let spread = cue_secs(timeline::SCENES.first(), 4, 17.85);
        assert_eq!(spread.len(), 4);
        assert!(
            (spread[0] - FIRST_LINE_SECS).abs() < 1e-9 && spread[3] < 17.85 - LAST_LINE_TAIL_SECS
        );
    }

    #[test]
    fn an_overlay_shows_each_steps_glyph_until_the_next_step() {
        let o = Overlay {
            x: 0,
            y: 0,
            steps: &[(0, 3), (100, NONE), (250, 1)],
        };
        let seen: Vec<_> = [0, 99, 100, 249, 250, 99_999]
            .map(|ms| o.glyph_at(ms))
            .into();
        assert_eq!(seen, [Some(3), Some(3), None, None, Some(1), Some(1)]);
        let late = Overlay {
            x: 0,
            y: 0,
            steps: &[(50, 2)],
        };
        assert_eq!(late.glyph_at(0), None);
    }

    #[test]
    fn every_scene_starts_each_overlay_at_zero_in_time_order_on_the_still() {
        for (n, s) in timeline::SCENES.iter().enumerate() {
            assert!(
                !s.overlays.is_empty() && s.subtitles_ms.is_sorted(),
                "CUT{n}"
            );
            for o in s.overlays {
                assert_eq!(o.steps.first().map(|s| s.0), Some(0), "CUT{n}");
                assert!(o.steps.is_sorted_by_key(|s| s.0), "CUT{n}");
                assert!(o.x < 640 && o.y < 480 && o.steps.iter().all(|s| s.1 < 10 || s.1 == NONE));
            }
        }
    }

    #[test]
    #[ignore = "requires the original game data"]
    fn the_six_scenes_load_draw_and_speak_for_their_voice() {
        let src = crate::DataPath::resolve(None).unwrap().open().unwrap();
        let mut art = Art::load(src.as_ref(), Dataset::Gta);
        assert!(art.has_font("CUTTEXT"));
        let ctx = egui::Context::default();
        for index in 0..6 {
            let mut scene = Cutscene::load(src.as_ref(), Dataset::Gta, index)
                .unwrap_or_else(|| panic!("CUT{index}"));
            assert_eq!(
                scene.lines.len(),
                timeline::SCENES[index].subtitles_ms.len(),
                "CUT{index}: a cue measured for each line"
            );
            assert!(
                (11.0..19.0).contains(&scene.secs),
                "CUT{index}: {}",
                scene.secs
            );
            assert!(matches!(scene.take_audio(), Some(CutsceneAudio::Start(_))));
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(scene.draw(ui, &mut art, src.as_ref()));
            });
            output.textures_delta.clear();
            assert!(art.loaded(&format!("still/CUT{index}")), "CUT{index}");
            // Every glyph the table names is one its font has.
            for (k, o) in timeline::SCENES[index].overlays.iter().enumerate() {
                let font = src.read(&format!("GTADATA/CUT{index}{k}T.FON")).unwrap();
                let glyphs = ppc_formats::fon::Font::parse(&font).unwrap().glyphs.len();
                assert!(
                    o.steps
                        .iter()
                        .all(|&(_, g)| g == NONE || usize::from(g) < glyphs),
                    "CUT{index}{k}T"
                );
            }
            // Drawn a second in, with the overlays out.
            scene.started = Some(-1.0);
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(scene.draw(ui, &mut art, src.as_ref()));
            });
            output.textures_delta.clear();
            for (k, o) in timeline::SCENES[index].overlays.iter().enumerate() {
                if let Some(g) = o.glyph_at(1000) {
                    assert!(
                        art.loaded(&format!("overlay/CUT{index}{k}/{g}")),
                        "CUT{index}{k}"
                    );
                }
            }
        }
        assert!(Cutscene::load(src.as_ref(), Dataset::WindyCity, 0).is_none());
    }

    #[test]
    #[ignore = "requires London data"]
    fn london_stills_and_voices() {
        let src = crate::DataPath::resolve(None).unwrap().open().unwrap();
        for (dataset, count) in [(Dataset::London69, 4), (Dataset::London61, 1)] {
            if !src.exists(dataset.mission_ini()) {
                continue;
            }
            let mut art = Art::load(src.as_ref(), dataset);
            assert!(art.has_font("CUTTEXT"));
            let ctx = egui::Context::default();
            for index in 0..count {
                let mut scene = Cutscene::load(src.as_ref(), dataset, index).unwrap();
                let expected = if dataset == Dataset::London61 {
                    4
                } else {
                    [4, 7, 7, 10][index]
                };
                assert_eq!(scene.lines.len(), expected);
                if dataset == Dataset::London61 {
                    let bytes = src.read("GTADATA/UK/CUTTEXT.FON").unwrap();
                    let font = ppc_formats::fon::Font::parse(&bytes).unwrap();
                    let ink: Vec<usize> = scene
                        .lines
                        .iter()
                        .map(|line| {
                            line.bytes()
                                .filter_map(|ch| font.glyph(ch))
                                .map(|g| g.pixels.iter().filter(|&&v| v != 0).count())
                                .sum()
                        })
                        .collect();
                    assert_eq!(ink, [447, 1479, 1120, 965]);
                }
                let measured = scene.timeline.unwrap();
                assert_eq!(measured.subtitles_ms.len(), expected);
                assert!(!scene.hidden.is_empty());
                let first = measured.overlays[0]
                    .steps
                    .iter()
                    .find(|(_, g)| *g != NONE)
                    .unwrap();
                assert!(matches!(scene.take_audio(), Some(CutsceneAudio::Start(_))));
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    scene.started = Some(ui.input(|i| i.time) - (f64::from(first.0) + 1.) / 1000.);
                    assert!(scene.draw(ui, &mut art, src.as_ref()));
                });
                output.textures_delta.clear();
                assert!(art.loaded(&format!("still/{}", scene.stem)));
                assert!(
                    art.loaded(&format!("overlay/{}0/{}", scene.stem, first.1)),
                    "{dataset} {index}"
                );
                scene.started = Some(-scene.secs - 1.);
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    assert!(!scene.draw(ui, &mut art, src.as_ref()));
                });
                output.textures_delta.clear();
                assert!(matches!(scene.take_audio(), Some(CutsceneAudio::Stop)));
            }
        }
    }

    #[test]
    fn each_chapter_has_its_scene_in_section_order() {
        assert_eq!(index_of(Dataset::Gta, 1), Some(0));
        assert_eq!(index_of(Dataset::Gta, 203), Some(5));
        assert_eq!(index_of(Dataset::Gta, 3), None);
        assert_eq!(index_of(Dataset::London69, 4), Some(3));
        assert_eq!(index_of(Dataset::London61, 1), Some(0));
        assert_eq!(index_of(Dataset::London61, 2), None);
        assert_eq!(index_of(Dataset::WindyCity, 1), None);
    }
}
