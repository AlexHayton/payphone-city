"""Original 1990s lo-fi SFX & 4-station Chicago '93 radio audio generator.

Synthesizes:
  - campaigns/windy_city/build/audio/level000/*.wav (16-bit frontend SFX)
  - campaigns/windy_city/build/audio/level001/*.wav (8-bit unsigned mono in-game SFX)
  - campaigns/windy_city/build/audio/vocalcom/*.wav (8-bit unsigned mono voice cues)
  - campaigns/windy_city/src/music/Track02.ogg (93.5 The El — 45.0s Chicago House)
  - campaigns/windy_city/src/music/Track03.ogg (101.9 Bronzeville Blues — 36.0s Chicago Blues)
  - campaigns/windy_city/src/music/Track04.ogg (89.3 WCKR — 34.13s Midwest Alt/Industrial)
  - campaigns/windy_city/src/music/Track05.ogg (AM 780 Loop Traffic & Scanner — 36.0s Nocturnal AM)
  - campaigns/windy_city/src/music/CDAUDIO.DAT

Existing files under build/audio/ and src/music/ are preserved by default.
Delete a file to synthesize it again, or pass --force to overwrite everything.

Run with:
    python3 tools/windy_gen/gen_audio.py
"""

from __future__ import annotations

import argparse
import json
import math
import random
import struct
import subprocess
import wave
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BUILD_AUDIO = ROOT / "campaigns" / "windy_city" / "build" / "audio"
MUSIC_DIR = ROOT / "campaigns" / "windy_city" / "src" / "music"
FFMPEG = Path("/opt/homebrew/bin/ffmpeg")


def _clamp16(v: float) -> int:
    s = int(round(v * 32767.0))
    return -32768 if s < -32768 else 32767 if s > 32767 else s


def _clamp_u8(v: float) -> int:
    s = int(round(v * 127.0 + 128.0))
    return 0 if s < 0 else 255 if s > 255 else s


def write_wav_i16(
    path: Path,
    rate: int,
    samples_l: list[float],
    samples_r: list[float] | None = None,
    *,
    overwrite: bool = False,
) -> bool:
    if not overwrite and path.exists():
        return False
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as wf:
        if samples_r is None:
            wf.setnchannels(1)
            wf.setsampwidth(2)
            wf.setframerate(rate)
            buf = struct.pack(f"<{len(samples_l)}h", *(_clamp16(x) for x in samples_l))
            wf.writeframes(buf)
        else:
            wf.setnchannels(2)
            wf.setsampwidth(2)
            wf.setframerate(rate)
            inter = []
            for l, r in zip(samples_l, samples_r):
                inter.append(_clamp16(l))
                inter.append(_clamp16(r))
            wf.writeframes(struct.pack(f"<{len(inter)}h", *inter))
    return True


def write_wav_u8(
    path: Path,
    rate: int,
    samples: list[float],
    *,
    overwrite: bool = False,
) -> bool:
    if not overwrite and path.exists():
        return False
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(1)
        wf.setframerate(rate)
        wf.writeframes(bytes(_clamp_u8(x) for x in samples))
    return True


def _write_text_file(path: Path, text: str, *, overwrite: bool = False) -> bool:
    if not overwrite and path.exists():
        return False
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return True


def _env(i: int, n: int, atk: float = 0.02, dec: float = 0.3) -> float:
    t = i / max(1, n - 1)
    a = min(1.0, t / max(1e-4, atk))
    d = max(0.0, 1.0 - max(0.0, t - atk) / max(1e-4, 1.0 - atk)) ** (1.0 / max(0.15, dec))
    return a * d


def _synth_tone_sweep(rate: int, dur: float, f0: float, f1: float, wave_fn: str = "sine", amp: float = 0.7) -> list[float]:
    n = max(1, int(rate * dur))
    out: list[float] = []
    phase = 0.0
    for i in range(n):
        t = i / max(1, n - 1)
        freq = f0 + (f1 - f0) * t
        phase += 2.0 * math.pi * freq / rate
        if wave_fn == "sine":
            s = math.sin(phase)
        elif wave_fn == "square":
            s = 1.0 if math.sin(phase) >= 0 else -1.0
        elif wave_fn == "saw":
            s = 2.0 * ((phase / (2.0 * math.pi)) % 1.0) - 1.0
        else:
            s = math.sin(phase) + 0.4 * math.sin(phase * 2.0)
        out.append(s * _env(i, n, 0.03, 0.45) * amp)
    return out


def _synth_noise_burst(rate: int, dur: float, lp: float, seed: int, amp: float = 0.75, pitch_thump: float = 0.0) -> list[float]:
    rng = random.Random(seed)
    n = max(1, int(rate * dur))
    out: list[float] = []
    y = 0.0
    phase = 0.0
    for i in range(n):
        t = i / max(1, n - 1)
        wn = rng.uniform(-1.0, 1.0)
        y = y + lp * (wn - y)
        thump = 0.0
        if pitch_thump > 0.0:
            f = pitch_thump * (1.0 - 0.75 * t)
            phase += 2.0 * math.pi * f / rate
            thump = math.sin(phase) * math.exp(-t * 7.0) * 0.7
        out.append(max(-1.0, min(1.0, (y * math.exp(-t * 4.5) + thump) * amp)))
    return out


def _synth_loop(rate: int, dur: float, base_hz: float, kind: str, seed: int) -> list[float]:
    """Synthesize a seamless-looping waveform (exact integer cycles over `dur`)."""
    n = max(1, int(rate * dur))
    cycles = max(1, int(round(base_hz * dur)))
    f_exact = cycles / (n / rate)
    rng = random.Random(seed)
    out: list[float] = []
    lp = 0.0
    for i in range(n):
        p = 2.0 * math.pi * cycles * i / n
        if kind == "v8":
            s = 0.45 * math.sin(p) + 0.30 * math.sin(2.0 * p + 0.4) + 0.18 * math.sin(3.0 * p) + 0.12 * math.sin(4.0 * p)
            # Subtle cylinder pulse modulation (integer cycles over loop)
            mod = 0.85 + 0.15 * math.sin(2.0 * math.pi * max(1, cycles // 4) * i / n)
            out.append(s * mod * 0.65)
        elif kind == "sedan":
            s = 0.55 * math.sin(p) + 0.25 * math.sin(2.0 * p) + 0.10 * math.sin(4.0 * p)
            out.append(s * 0.55)
        elif kind == "diesel":
            s = 0.5 * math.sin(p) + 0.35 * (1.0 if math.sin(2.0 * p) >= 0 else -1.0) * 0.4 + 0.15 * rng.uniform(-0.3, 0.3)
            out.append(max(-0.9, min(0.9, s * 0.6)))
        elif kind == "horn":
            f2 = round(cycles * 1.25)
            p2 = 2.0 * math.pi * f2 * i / n
            s = 0.5 * math.sin(p) + 0.3 * math.sin(2.0 * p) + 0.45 * math.sin(p2) + 0.2 * math.sin(2.0 * p2)
            out.append(max(-0.9, min(0.9, s * 0.5)))
        elif kind == "skid":
            wn = rng.uniform(-1.0, 1.0)
            lp = lp + 0.35 * (wn - lp)
            s = 0.45 * math.sin(p) + 0.25 * math.sin(1.37 * p) + 0.35 * lp
            out.append(max(-0.9, min(0.9, s * 0.6)))
        elif kind == "siren_wail":
            # Full Chicago electronic wail up-and-down over exact loop length (phase-continuous FM sweep)
            exact_dur = n / rate
            f_lo = 630.0
            df = 740.0
            cycles = round((f_lo + 0.5 * df) * exact_dur)
            phase = 2.0 * math.pi * (
                cycles * (i / n) - 0.5 * df * exact_dur / (2.0 * math.pi) * math.sin(2.0 * math.pi * i / n)
            )
            s = 0.65 * math.sin(phase) + 0.24 * math.sin(2.0 * phase) + 0.12 * math.sin(3.0 * phase)
            out.append(s * 0.65)
        elif kind == "siren_yelp":
            # Fast Chicago electronic yelp (3 sweeps per 0.80 s = 3.75 Hz, phase-continuous FM sweep)
            exact_dur = n / rate
            wails = 3
            f_lo = 660.0
            df = 780.0
            cycles = round((f_lo + 0.5 * df) * exact_dur)
            phase = 2.0 * math.pi * (
                cycles * (i / n)
                - 0.5 * df * exact_dur / (2.0 * math.pi * wails) * math.sin(2.0 * math.pi * wails * i / n)
            )
            s = 0.65 * math.sin(phase) + 0.24 * math.sin(2.0 * phase) + 0.12 * math.sin(3.0 * phase)
            out.append(s * 0.65)
        elif kind == "train":
            # Rhythmic rail clack + low steel rumble
            clack = 0.0
            for beat in (0.12, 0.24, 0.62, 0.74):
                dt = abs((i / n) - beat)
                if dt < 0.025:
                    clack += (1.0 - dt / 0.025) * 0.5 * rng.uniform(-1.0, 1.0)
            wn = rng.uniform(-1.0, 1.0)
            lp = lp + 0.08 * (wn - lp)
            s = 0.4 * math.sin(p) + 0.35 * lp + clack
            out.append(max(-0.95, min(0.95, s * 0.7)))
        elif kind == "bank_alarm":
            # Seamless-looping electromechanical bank vault bell (~14 Hz clapper strikes)
            exact_dur = n / rate
            strikes = max(1, round(14.0 * exact_dur))
            phase_in_strike = (i * strikes / n) % 1.0
            strike_env = math.exp(-5.2 * phase_in_strike) * min(1.0, phase_in_strike * 90.0)
            partials = (
                (1180.0, 0.50),
                (2410.0, 0.30),
                (3760.0, 0.16),
                (5120.0, 0.10),
            )
            s = 0.0
            for pf, amp in partials:
                c = round(pf * exact_dur)
                s += amp * math.sin(2.0 * math.pi * c * i / n)
            # Subtle metallic clapper transient at start of each strike
            clink = (1.0 - phase_in_strike / 0.08) * 0.25 * rng.uniform(-1.0, 1.0) if phase_in_strike < 0.08 else 0.0
            out.append(max(-0.95, min(0.95, (s * strike_env + clink) * 0.72)))
        else:
            # Fire crackle
            wn = rng.uniform(-1.0, 1.0)
            lp = lp + 0.22 * (wn - lp)
            pop = 0.6 * wn if rng.random() < 0.008 else 0.0
            out.append(max(-0.9, min(0.9, (lp * 0.7 + pop) * 0.6)))
    return out


def _synth_pager_alert(rate: int, variant: int = 0) -> list[float]:
    """Synthesize a 1990s Motorola-style FSK chirp + dual-tone 1380/2070 Hz pulse."""
    bit_patterns = {
        0: [1, 0, 1, 0, 1, 1, 0, 0, 1, 0],  # 0x0B main pager alert
        1: [1, 0, 1, 1, 0, 1, 0, 0],        # 0x49 chirp A
        2: [0, 1, 0, 1, 1, 0, 1, 1],        # 0x4A chirp B
    }
    bits = bit_patterns.get(variant, bit_patterns[0])
    bit_samples = max(1, int(round(rate * 0.0045)))
    fsk_len = len(bits) * bit_samples
    out: list[float] = []
    phase = 0.0
    ramp = max(1, int(rate * 0.002))
    for i in range(fsk_len):
        bit = bits[i // bit_samples]
        freq = 1280.0 if bit else 2180.0
        phase += 2.0 * math.pi * freq / rate
        env = min(1.0, i / ramp, (fsk_len - 1 - i) / ramp)
        s = (0.76 * math.sin(phase) + 0.24 * math.sin(3.0 * phase)) * env * 0.34
        out.append(s)

    out.extend([0.0] * int(rate * 0.024))

    def dual_pulse(dur_sec: float) -> list[float]:
        n = max(1, int(rate * dur_sec))
        p_out: list[float] = []
        atk = max(1, int(rate * 0.002))
        rel = max(1, int(rate * 0.005))
        for i in range(n):
            t = i / rate
            env = min(1.0, i / atk, (n - 1 - i) / rel)
            tone = (
                0.54 * math.sin(2.0 * math.pi * 1380.0 * t)
                + 0.44 * math.sin(2.0 * math.pi * 2070.0 * t)
                + 0.10 * math.sin(2.0 * math.pi * 4140.0 * t)
            )
            p_out.append(max(-0.95, min(0.95, tone * env * 0.52)))
        return p_out

    if variant == 1:
        out.extend(dual_pulse(0.065))
    elif variant == 2:
        out.extend(dual_pulse(0.050))
        out.extend([0.0] * int(rate * 0.028))
        out.extend(dual_pulse(0.065))
    else:
        out.extend(dual_pulse(0.055))
        out.extend([0.0] * int(rate * 0.030))
        out.extend(dual_pulse(0.055))
        out.extend([0.0] * int(rate * 0.030))
        out.extend(dual_pulse(0.080))
    return out


def _synth_payphone_ring(rate: int) -> list[float]:
    """Synthesize a 1990s Chicago dual-gong electromechanical payphone ring."""
    n = int(rate * 0.58)
    out: list[float] = []
    for i in range(n):
        t = i / rate
        clapper = abs(math.sin(math.pi * 20.0 * t)) ** 0.65
        bell = (
            0.55 * math.sin(2.0 * math.pi * 1140.0 * t)
            + 0.38 * math.sin(2.0 * math.pi * 1580.0 * t)
            + 0.16 * math.sin(2.0 * math.pi * 2420.0 * t)
        )
        out.append(max(-0.95, min(0.95, bell * clapper * _env(i, n, 0.015, 0.85) * 0.50)))
    return out


def generate_level000(*, overwrite: bool = False) -> list[str]:
    """Generate 16-bit frontend SFX (0..=15) for LEVEL000."""
    out_dir = BUILD_AUDIO / "level000"
    written: list[str] = []
    meta = []

    specs = [
        (0, "00_city_left.wav", 32000, True),
        (1, "01_city_right.wav", 32000, True),
        (2, "02_confirm.wav", 32000, True),
        (3, "03_player_switch.wav", 22050, False),
        (4, "04_cancel.wav", 22050, False),
        (5, "05_music_constant.wav", 22050, False),
        (6, "06_music_radio.wav", 22050, False),
        (7, "07_nav_up.wav", 22050, False),
        (8, "08_nav_down.wav", 22050, False),
        (9, "09_text_slow.wav", 22050, False),
        (10, "10_text_normal.wav", 22050, False),
        (11, "11_text_fast.wav", 22050, False),
        (12, "12_type_char.wav", 22050, False),
        (13, "13_backspace.wav", 22050, False),
        (14, "14_sound_test.wav", 22050, False),
        (15, "15_spare.wav", 22050, False),
    ]

    for idx, fname, rate, stereo in specs:
        p = out_dir / fname
        meta.append({"index": idx, "file": fname, "rate": rate, "format": "i16", "stereo": stereo})
        if not overwrite and p.exists():
            continue
        if idx == 0:
            mono = _synth_tone_sweep(rate, 0.16, 660, 440, "fm", 0.65)
            wrote = write_wav_i16(p, rate, mono, [x * 0.45 for x in mono], overwrite=overwrite)
        elif idx == 1:
            mono = _synth_tone_sweep(rate, 0.16, 440, 660, "fm", 0.65)
            wrote = write_wav_i16(p, rate, [x * 0.45 for x in mono], mono, overwrite=overwrite)
        elif idx == 2:
            a = _synth_tone_sweep(rate, 0.22, 523.25, 784.0, "fm", 0.55)
            b = _synth_tone_sweep(rate, 0.22, 659.25, 1046.5, "sine", 0.45)
            mix = [max(-0.95, min(0.95, x + y)) for x, y in zip(a, b)]
            wrote = write_wav_i16(p, rate, mix, mix, overwrite=overwrite)
        elif idx == 3:
            wrote = write_wav_i16(p, rate, _synth_tone_sweep(rate, 0.10, 920, 1280, "fm", 0.55), overwrite=overwrite)
        elif idx == 4:
            wrote = write_wav_i16(p, rate, _synth_tone_sweep(rate, 0.16, 480, 190, "saw", 0.5), overwrite=overwrite)
        elif idx == 5:
            wrote = write_wav_i16(p, rate, _synth_tone_sweep(rate, 0.14, 440, 880, "sine", 0.55), overwrite=overwrite)
        elif idx == 6:
            n1 = _synth_noise_burst(rate, 0.08, 0.4, 606, 0.4)
            t1 = _synth_tone_sweep(rate, 0.12, 740, 740, "sine", 0.45)
            wrote = write_wav_i16(p, rate, n1 + t1, overwrite=overwrite)
        elif idx == 7:
            wrote = write_wav_i16(p, rate, _synth_tone_sweep(rate, 0.05, 880, 1120, "sine", 0.45), overwrite=overwrite)
        elif idx == 8:
            wrote = write_wav_i16(p, rate, _synth_tone_sweep(rate, 0.05, 760, 580, "sine", 0.45), overwrite=overwrite)
        elif idx in (9, 10, 11):
            dur = {9: 0.12, 10: 0.08, 11: 0.05}[idx]
            freq = {9: 380, 10: 540, 11: 780}[idx]
            wrote = write_wav_i16(p, rate, _synth_tone_sweep(rate, dur, freq, freq * 1.15, "square", 0.35), overwrite=overwrite)
        elif idx == 12:
            wrote = write_wav_i16(p, rate, _synth_noise_burst(rate, 0.035, 0.65, 12, 0.45, 920.0), overwrite=overwrite)
        elif idx == 13:
            wrote = write_wav_i16(p, rate, _synth_noise_burst(rate, 0.045, 0.35, 13, 0.45, 320.0), overwrite=overwrite)
        elif idx == 14:
            a = _synth_tone_sweep(rate, 0.24, 520, 520, "fm", 0.6)
            wrote = write_wav_i16(p, rate, a, overwrite=overwrite)
        else:
            wrote = write_wav_i16(p, rate, _synth_tone_sweep(rate, 0.08, 600, 600, "sine", 0.4), overwrite=overwrite)

        if wrote:
            written.append(str(p))

    _write_text_file(out_dir / "manifest.json", json.dumps({"bank": "LEVEL000", "entries": meta}, indent=2) + "\n", overwrite=overwrite)
    return written


def generate_level001(*, overwrite: bool = False) -> list[str]:
    """Generate all 131 8-bit unsigned mono WAVs (0..=130) for LEVEL001."""
    out_dir = BUILD_AUDIO / "level001"
    written: list[str] = []
    meta = []

    named = {
        0x01: ("door", 11025),
        0x02: ("pickup_gun", 11025),
        0x03: ("pickup_odd", 22050),
        0x04: ("pickup_even", 22050),
        0x05: ("car_start", 11025),
        0x06: ("impact_light", 11025),
        0x07: ("impact_med", 11025),
        0x08: ("impact_hard", 11025),
        0x09: ("wall", 11025),
        0x0A: ("crash", 11025),
        0x0B: ("pager_beep", 22050),
        0x0C: ("footstep_a", 11025),
        0x0D: ("footstep_b", 11025),
        0x0E: ("landing", 11025),
        0x0F: ("body_down", 11025),
        0x10: ("punch", 11025),
        0x11: ("death", 11025),
        0x12: ("splash", 11025),
        0x15: ("scream_low", 11025),
        0x16: ("scream_mid", 11025),
        0x17: ("scream_high", 11025),
        0x18: ("ignite", 11025),
        0x19: ("burn_death", 11025),
        0x1C: ("payphone_ring", 22050),
        0x21: ("pistol", 22050),
        0x22: ("machinegun", 22050),
        0x23: ("flame", 11025),
        0x24: ("rocket", 11025),
        0x26: ("garage_door", 11025),
        0x27: ("explosion", 11025),
        0x29: ("air_brake", 11025),
        0x2A: ("respray", 11025),
        0x2B: ("bullet_hit", 22050),
        0x41: ("tire_screech", 11025),
        0x42: ("cpd_siren_yelp", 11025),
        0x43: ("cpd_siren_wail", 11025),
        0x44: ("el_train_rumble", 11025),
        0x45: ("el_station_bell", 22050),
        0x46: ("bank_alarm", 11025),
        0x47: ("footstep_concrete_l", 11025),
        0x48: ("footstep_concrete_r", 11025),
        0x49: ("pager_chirp_a", 22050),
        0x4A: ("pager_chirp_b", 22050),
        0x4B: ("wreck_fire", 11025),
        0x4C: ("foot_shout_0", 11025),
        0x4D: ("foot_shout_1", 11025),
    }

    for idx in range(131):
        if idx in named:
            tag, rate = named[idx]
        elif 0x2D <= idx <= 0x39:
            tag, rate = f"engine_{idx - 0x2D:02d}", 22050
        elif 0x3A <= idx <= 0x40:
            tag, rate = f"horn_{idx - 0x3A:02d}", 11025
        elif 0x4F <= idx <= 0x7C:
            tag, rate = f"brief_chatter_{idx - 0x4F:02d}", 16000
        elif 0x7E <= idx <= 0x82:
            tag, rate = f"radio_snippet_{idx - 0x7E:02d}", 11025
        else:
            tag, rate = f"aux_{idx:03d}", 11025

        fname = f"{idx:03d}_{tag}.wav"
        p = out_dir / fname
        meta.append({"index": idx, "file": fname, "tag": tag, "rate": rate, "format": "u8", "stereo": False})
        if not overwrite and p.exists():
            continue

        if idx == 0x01:
            samples = _synth_noise_burst(rate, 0.16, 0.25, 101, 0.85, 165.0)
        elif idx == 0x02:
            samples = _synth_noise_burst(rate, 0.14, 0.55, 102, 0.75, 420.0)
        elif idx in (0x03, 0x04):
            f0 = 587.3 if idx == 3 else 523.25
            samples = _synth_tone_sweep(rate, 0.18, f0, f0 * 1.5, "fm", 0.65)
        elif idx == 0x05:
            crank = _synth_tone_sweep(rate, 0.22, 65, 95, "saw", 0.5)
            catch = _synth_loop(rate, 0.25, 72.0, "v8", 5)
            samples = crank + catch
        elif idx in (0x06, 0x07, 0x08, 0x09, 0x0A):
            dur = 0.14 + 0.07 * (idx - 6)
            lp = 0.28 + 0.12 * (idx - 6)
            samples = _synth_noise_burst(rate, dur, min(0.9, lp), 200 + idx, 0.9, 140.0)
        elif idx in (0x0B, 0x49, 0x4A):
            variant = {0x0B: 0, 0x49: 1, 0x4A: 2}[idx]
            samples = _synth_pager_alert(rate, variant)
        elif idx in (0x0C, 0x0D, 0x47, 0x48):
            samples = _synth_noise_burst(rate, 0.07, 0.32, 300 + idx, 0.65, 110.0)
        elif idx in (0x0E, 0x0F, 0x10):
            samples = _synth_noise_burst(rate, 0.14, 0.26, 350 + idx, 0.85, 130.0)
        elif idx in (0x11, 0x15, 0x16, 0x17):
            base_f = {0x11: 220, 0x15: 420, 0x16: 540, 0x17: 680}[idx]
            samples = _synth_tone_sweep(rate, 0.28, base_f, base_f * 0.55, "fm", 0.65)
        elif idx == 0x12:
            samples = _synth_noise_burst(rate, 0.35, 0.45, 18, 0.8, 180.0)
        elif idx in (0x18, 0x19, 0x23):
            samples = _synth_noise_burst(rate, 0.32, 0.55, 400 + idx, 0.8, 90.0)
        elif idx == 0x1C:
            samples = _synth_payphone_ring(rate)
        elif idx == 0x21:
            samples = _synth_noise_burst(rate, 0.16, 0.82, 21, 0.95, 240.0)
        elif idx == 0x22:
            samples = _synth_noise_burst(rate, 0.09, 0.88, 22, 0.9, 280.0)
        elif idx == 0x24:
            samples = _synth_noise_burst(rate, 0.35, 0.42, 24, 0.85, 110.0)
        elif idx == 0x26:
            samples = _synth_tone_sweep(rate, 0.35, 110, 145, "saw", 0.45)
        elif idx == 0x27:
            samples = _synth_noise_burst(rate, 0.65, 0.22, 27, 0.98, 85.0)
        elif idx in (0x29, 0x2A):
            samples = _synth_noise_burst(rate, 0.28, 0.72, 500 + idx, 0.7, 0.0)
        elif idx == 0x46:
            samples = _synth_loop(rate, 1.0, 1180.0, "bank_alarm", idx)
        elif idx == 0x2B:
            samples = _synth_tone_sweep(rate, 0.09, 1900, 720, "sine", 0.65)
        elif 0x2D <= idx <= 0x39:
            e_idx = idx - 0x2D
            if e_idx == 0:
                samples = _synth_loop(rate, 0.40, 68.0, "v8", idx)
            elif e_idx == 3:
                samples = _synth_loop(rate, 0.40, 56.0, "diesel", idx)
            else:
                samples = _synth_loop(rate, 0.40, 74.0 + e_idx * 6.0, "sedan", idx)
        elif 0x3A <= idx <= 0x40:
            h_idx = idx - 0x3A
            samples = _synth_loop(rate, 0.30, 310.0 + h_idx * 28.0, "horn", idx)
        elif idx == 0x41:
            samples = _synth_loop(rate, 0.35, 1320.0, "skid", idx)
        elif idx == 0x42:
            samples = _synth_loop(rate, 0.80, 700.0, "siren_yelp", idx)
        elif idx == 0x43:
            samples = _synth_loop(rate, 1.40, 650.0, "siren_wail", idx)
        elif idx == 0x44:
            samples = _synth_loop(rate, 0.80, 55.0, "train", idx)
        elif idx == 0x45:
            # CTA El station crossing bell (crisp metallic strike)
            n = int(rate * 0.45)
            samples = [
                (0.6 * math.sin(2.0 * math.pi * 1046.5 * (i / rate)) + 0.4 * math.sin(2.0 * math.pi * 1568.0 * (i / rate)))
                * math.exp(-4.5 * i / rate)
                * 0.7
                for i in range(n)
            ]
        elif idx == 0x4B:
            samples = _synth_loop(rate, 0.60, 120.0, "fire", idx)
        elif idx in (0x4C, 0x4D):
            samples = _synth_tone_sweep(rate, 0.16, 480 if idx == 0x4C else 560, 720, "fm", 0.65)
        elif 0x4F <= idx <= 0x7C:
            # Brief chatter syllable
            f = 180.0 + ((idx * 53) % 240)
            samples = _synth_tone_sweep(rate, 0.065, f, f * 0.88, "fm", 0.5)
        elif 0x7E <= idx <= 0x82:
            # Radio tune-in blip + noise
            samples = _synth_noise_burst(rate, 0.12, 0.6, idx, 0.5) + _synth_tone_sweep(rate, 0.12, 440 + (idx - 0x7E) * 90, 520, "fm", 0.45)
        else:
            samples = _synth_tone_sweep(rate, 0.06, 320 + (idx % 7) * 40, 260, "sine", 0.35)

        if write_wav_u8(p, rate, samples, overwrite=overwrite):
            written.append(str(p))

    _write_text_file(out_dir / "manifest.json", json.dumps({"bank": "LEVEL001", "entries": meta}, indent=2) + "\n", overwrite=overwrite)
    return written


def generate_vocalcom(*, overwrite: bool = False) -> list[str]:
    """Generate 71 brief original voice/announcer stings (0..=70) for VOCALCOM."""
    out_dir = BUILD_AUDIO / "vocalcom"
    written: list[str] = []
    meta = []
    rate = 11025
    for idx in range(71):
        fname = f"{idx:02d}_voice.wav"
        p = out_dir / fname
        meta.append({"index": idx, "file": fname, "rate": rate, "format": "u8", "stereo": False})
        if not overwrite and p.exists():
            continue
        if idx == 1:  # MISSION COMPLETE
            s = _synth_tone_sweep(rate, 0.16, 440, 554, "fm", 0.6) + _synth_tone_sweep(rate, 0.26, 659, 880, "fm", 0.65)
        elif idx == 2:  # MISSION FAILED
            s = _synth_tone_sweep(rate, 0.22, 349, 277, "saw", 0.55) + _synth_tone_sweep(rate, 0.28, 261, 185, "saw", 0.55)
        elif idx in (3, 4, 5, 6, 11, 12, 17):
            f0 = 330.0 + idx * 18.0
            s = _synth_tone_sweep(rate, 0.22, f0, f0 * 1.18, "fm", 0.55)
        else:
            # Brief formant-modulated cadence cue
            f0 = 190.0 + (idx % 12) * 28.0
            s = _synth_tone_sweep(rate, 0.14, f0, f0 * (0.92 if idx % 2 else 1.12), "fm", 0.5)
        if write_wav_u8(p, rate, s, overwrite=overwrite):
            written.append(str(p))
    _write_text_file(out_dir / "manifest.json", json.dumps({"bank": "VOCALCOM", "entries": meta}, indent=2) + "\n", overwrite=overwrite)
    return written


def _encode_ogg(
    wav_name: str,
    ogg_name: str,
    rate: int,
    buf_l: list[float],
    buf_r: list[float],
    drive: float = 0.95,
    *,
    overwrite: bool = False,
) -> Path:
    """Apply soft-clip limiting, write a temporary master WAV, and encode Vorbis OGG."""
    MUSIC_DIR.mkdir(parents=True, exist_ok=True)
    ogg_path = MUSIC_DIR / ogg_name
    if not overwrite and ogg_path.exists():
        return ogg_path

    master_l = [math.tanh(x * drive) * 0.9 for x in buf_l]
    master_r = [math.tanh(x * drive) * 0.9 for x in buf_r]

    wav_master = BUILD_AUDIO / wav_name
    write_wav_i16(wav_master, rate, master_l, master_r, overwrite=overwrite)

    subprocess.run(
        [
            str(FFMPEG),
            "-y",
            "-v",
            "error",
            "-i",
            str(wav_master),
            "-c:a",
            "vorbis",
            "-strict",
            "-2",
            "-q:a",
            "3",
            str(ogg_path),
        ],
        check=True,
    )
    return ogg_path


def generate_chicago_house_track(*, overwrite: bool = False) -> Path:
    """Synthesize a 45.0s seamless-looping 1993 Chicago House track ('93.5 The El')."""
    ogg_path = MUSIC_DIR / "Track02.ogg"
    if not overwrite and ogg_path.exists():
        return ogg_path
    rate = 44100
    bpm = 128.0
    beat_sec = 60.0 / bpm          # 0.46875 s
    bar_sec = beat_sec * 4.0       # 1.875 s
    bars = 24                      # 24 * 1.875 = 45.000 s exact
    total_sec = bars * bar_sec
    n_samples = int(round(total_sec * rate))  # 1,984,500 samples

    # Chord progression in F minor (classic 1993 Chicago deep/garage house)
    # 4-bar phrase: Fm9 -> Abmaj7 -> Eb6/9 -> Db9
    chords_hz = [
        [174.61, 207.65, 261.63, 311.13, 392.00],  # Fm9
        [207.65, 261.63, 311.13, 392.00, 466.16],  # Abmaj7
        [155.56, 196.00, 233.08, 261.63, 349.23],  # Eb6/9
        [138.59, 174.61, 207.65, 246.94, 311.13],  # Db9
    ]
    bass_roots = [43.65, 51.91, 38.89, 34.65]  # F1, Ab1, Eb1, Db1

    # Syncopated 16th-note patterns (16 steps per bar)
    stab_steps = {0, 3, 6, 10, 12}
    bass_steps = {0, 2, 3, 6, 8, 10, 11, 14, 15}
    rng = random.Random(199307)

    buf_l = [0.0] * n_samples
    buf_r = [0.0] * n_samples

    total_steps = bars * 16

    for step in range(total_steps):
        bar = step // 16
        step_in_bar = step % 16
        chord_idx = bar % 4
        chord = chords_hz[chord_idx]
        bass_f = bass_roots[chord_idx] * (2.0 if step_in_bar in (11, 15) else 1.0)
        start = int(round(step * total_sec / total_steps * rate))

        # 1. 909-style 4-on-the-floor kick on beats 0, 4, 8, 12
        if step_in_bar % 4 == 0:
            klen = min(int(rate * 0.28), n_samples - start)
            phase = 0.0
            for i in range(klen):
                t = i / rate
                freq = 50.0 + 135.0 * math.exp(-t * 36.0)
                phase += 2.0 * math.pi * freq / rate
                env = math.exp(-t * 10.5)
                click = math.exp(-t * 240.0) * 0.35
                s = (math.sin(phase) * 0.85 + click) * env * 0.72
                idx = (start + i) % n_samples
                buf_l[idx] += s
                buf_r[idx] += s

        # 2. 909-style clap on beats 4 and 12
        if step_in_bar in (4, 12):
            clen = int(rate * 0.18)
            lp = 0.0
            for i in range(clen):
                t = i / rate
                burst = 1.0 if (t < 0.012 or 0.016 < t < 0.026 or t > 0.030) else 0.25
                wn = rng.uniform(-1.0, 1.0)
                lp = lp + 0.45 * (wn - lp)
                env = math.exp(-t * 22.0) * burst
                s = (wn - lp * 0.5) * env * 0.38
                idx = (start + i) % n_samples
                buf_l[idx] += s * 0.95
                buf_r[idx] += s * 1.05

        # 3. Crisp closed & offbeat open hi-hat
        if step_in_bar % 2 == 1 or step_in_bar % 4 == 2:
            is_open = (step_in_bar % 4 == 2)
            hlen = int(rate * (0.16 if is_open else 0.045))
            decay = 16.0 if is_open else 65.0
            prev = 0.0
            for i in range(hlen):
                t = i / rate
                wn = rng.uniform(-1.0, 1.0)
                hp = wn - prev * 0.88
                prev = wn
                s = hp * math.exp(-t * decay) * (0.18 if is_open else 0.12)
                idx = (start + i) % n_samples
                buf_l[idx] += s * 1.08
                buf_r[idx] += s * 0.92

        # 4. Acid/house rolling bassline
        if step_in_bar in bass_steps:
            blen = int(rate * 0.14)
            cutoff = 0.22 + 0.18 * math.sin(2.0 * math.pi * (bar / 8.0))
            lp = 0.0
            for i in range(blen):
                t = i / rate
                p = (bass_f * t) % 1.0
                saw = 2.0 * p - 1.0
                sq = 1.0 if p < 0.5 else -1.0
                raw = 0.65 * saw + 0.35 * sq
                lp = lp + cutoff * (raw - lp)
                env = min(1.0, t / 0.004) * math.exp(-t * 14.0)
                s = lp * env * 0.45
                idx = (start + i) % n_samples
                buf_l[idx] += s
                buf_r[idx] += s

        # 5. Warm Juno/M1 house organ chord stabs
        if step_in_bar in stab_steps and bar >= 2:
            slen = int(rate * 0.24)
            for i in range(slen):
                t = i / rate
                env = min(1.0, t / 0.008) * math.exp(-t * 10.0)
                sl = 0.0
                sr = 0.0
                for j, f in enumerate(chord):
                    # Slight stereo detune for lush 90s house chorus
                    sl += math.sin(2.0 * math.pi * f * 0.998 * t) + 0.3 * math.sin(4.0 * math.pi * f * t)
                    sr += math.sin(2.0 * math.pi * f * 1.002 * t) + 0.3 * math.sin(4.0 * math.pi * f * t)
                idx = (start + i) % n_samples
                buf_l[idx] += (sl / len(chord)) * env * 0.28
                buf_r[idx] += (sr / len(chord)) * env * 0.28

    return _encode_ogg("Track02_master.wav", "Track02.ogg", rate, buf_l, buf_r, overwrite=overwrite)


def generate_bronzeville_blues_track(*, overwrite: bool = False) -> Path:
    """Synthesize a 36.0s seamless 12-bar Chicago blues shuffle ('101.9 Bronzeville Blues')."""
    ogg_path = MUSIC_DIR / "Track03.ogg"
    if not overwrite and ogg_path.exists():
        return ogg_path
    rate = 44100
    bpm = 80.0
    beat_sec = 60.0 / bpm          # 0.75 s
    bar_sec = beat_sec * 4.0       # 3.00 s
    bars = 12                      # 12 * 3.00 = 36.000 s exact
    total_sec = bars * bar_sec
    n_samples = int(round(total_sec * rate))  # 1,587,600 samples

    rng = random.Random(19931019)
    buf_l = [0.0] * n_samples
    buf_r = [0.0] * n_samples

    # 12-bar quick-change Chicago blues in E
    bar_chords = ["E", "A", "E", "E", "A", "A", "E", "E", "B", "A", "E", "B"]
    organ_voicings = {
        "E": [164.81, 207.65, 246.94, 293.66],  # E3, G#3, B3, D4
        "A": [164.81, 196.00, 220.00, 277.18],  # E3, G3, A3, C#4
        "B": [155.56, 185.00, 220.00, 246.94],  # D#3, F#3, A3, B3
    }
    walking_bass = {
        "E": [41.20, 51.91, 61.74, 73.42],   # E1, G#1, B1, D2
        "A": [55.00, 69.30, 82.41, 98.00],   # A1, C#2, E2, G2
        "B": [61.74, 77.78, 92.50, 110.00],  # B1, D#2, F#2, A2
    }
    turnaround_bass = [61.74, 58.27, 55.00, 46.25]  # B1 -> Bb1 -> A1 -> F#1

    # 1. Hammond B3 organ pad per bar (smooth crossfade + subtle Leslie pan shimmer)
    pad_len = int(round((bar_sec + 0.14) * rate))
    fade_n = int(rate * 0.08)
    for bar in range(bars):
        chord = organ_voicings[bar_chords[bar]]
        start = int(round(bar * bar_sec * rate))
        for i in range(pad_len):
            t = i / rate
            env = min(1.0, i / fade_n, (pad_len - 1 - i) / fade_n)
            # Organ drawbar warmth (8' + 4' + 5-1/3')
            sig = 0.0
            for f in chord:
                p = 2.0 * math.pi * f * t
                sig += 0.65 * math.sin(p) + 0.25 * math.sin(2.0 * p) + 0.12 * math.sin(3.0 * p)
            sig /= len(chord)
            leslie = 0.88 + 0.12 * math.sin(2.0 * math.pi * 1.4 * t)
            leslie_r = 0.88 + 0.12 * math.cos(2.0 * math.pi * 1.4 * t)
            idx = (start + i) % n_samples
            buf_l[idx] += sig * env * leslie * 0.24
            buf_r[idx] += sig * env * leslie_r * 0.24

    # 2. Swung triplet rhythm section (12 triplet steps per bar)
    total_triplets = bars * 12
    for step in range(total_triplets):
        bar = step // 12
        tri = step % 12
        start = int(round(step * total_sec / total_triplets * rate))
        chord_name = bar_chords[bar]

        # Kick on beats 1 and 3 (triplet 0 and 6), plus pickup on 11 in turnaround/4-bar ends
        if tri in (0, 6) or (tri == 11 and bar in (3, 7, 11)):
            vel = 0.72 if tri in (0, 6) else 0.48
            klen = int(rate * 0.22)
            phase = 0.0
            for i in range(klen):
                t = i / rate
                freq = 48.0 + 95.0 * math.exp(-t * 32.0)
                phase += 2.0 * math.pi * freq / rate
                s = math.sin(phase) * math.exp(-t * 11.0) * vel
                idx = (start + i) % n_samples
                buf_l[idx] += s
                buf_r[idx] += s

        # Swung brush snare on beats 2 & 4 (tri 3, 9) + soft brush drags on 2, 8
        if tri in (3, 9, 2, 8):
            is_backbeat = tri in (3, 9)
            slen = int(rate * (0.17 if is_backbeat else 0.09))
            amp = 0.34 if is_backbeat else 0.14
            decay = 16.0 if is_backbeat else 28.0
            lp = 0.0
            for i in range(slen):
                t = i / rate
                wn = rng.uniform(-1.0, 1.0)
                lp = lp + 0.38 * (wn - lp)
                body = math.sin(2.0 * math.pi * 165.0 * t) * math.exp(-t * 28.0) * (0.32 if is_backbeat else 0.0)
                s = ((wn - lp * 0.35) * math.exp(-t * decay) + body) * amp
                idx = (start + i) % n_samples
                buf_l[idx] += s * 0.94
                buf_r[idx] += s * 1.06

        # Swung ride cymbal shuffle on 0, 2, 3, 5, 6, 8, 9, 11
        if tri % 3 in (0, 2):
            on_beat = (tri % 3 == 0)
            rlen = int(rate * (0.19 if on_beat else 0.10))
            amp = 0.13 if on_beat else 0.085
            prev = 0.0
            for i in range(rlen):
                t = i / rate
                wn = rng.uniform(-1.0, 1.0)
                hp = wn - prev * 0.82
                prev = wn
                ping = 0.25 * math.sin(2.0 * math.pi * 2940.0 * t) * math.exp(-t * 24.0)
                s = (hp * math.exp(-t * (18.0 if on_beat else 30.0)) + ping) * amp
                idx = (start + i) % n_samples
                buf_l[idx] += s * 1.12
                buf_r[idx] += s * 0.88

        # Walking blues bass on beats 0, 3, 6, 9 + swung octave/fifth pickup on 11
        if tri in (0, 3, 6, 9) or (tri == 11 and bar % 2 == 1):
            beat_idx = tri // 3
            notes = turnaround_bass if bar == 11 else walking_bass[chord_name]
            bass_f = notes[beat_idx] * (1.5 if tri == 11 else 1.0)
            blen = int(rate * (0.58 if tri != 11 else 0.20))
            lp = 0.0
            for i in range(blen):
                t = i / rate
                p = 2.0 * math.pi * bass_f * t
                raw = 0.72 * math.sin(p) + 0.32 * math.sin(2.0 * p) + 0.14 * math.sin(3.0 * p)
                lp = lp + 0.20 * (raw - lp)
                env = min(1.0, t / 0.008) * math.exp(-t * 3.8)
                s = lp * env * 0.48
                idx = (start + i) % n_samples
                buf_l[idx] += s
                buf_r[idx] += s

    # 3. Gritty electric blues guitar call-and-response licks (E minor/blue pentatonic)
    # Format: (bar, tri_offset, dur_sec, freq_start, freq_end)
    guitar_licks = [
        # Bar 1 answer over A7
        (1, 2.0, 0.24, 329.63, 329.63), (1, 3.0, 0.24, 392.00, 415.30),
        (1, 5.0, 0.30, 440.00, 440.00), (1, 6.0, 0.65, 329.63, 329.63),
        # Bar 3 answer over E7
        (3, 0.0, 0.25, 466.16, 493.88), (3, 2.0, 0.22, 440.00, 440.00),
        (3, 3.0, 0.28, 392.00, 415.30), (3, 5.0, 0.55, 329.63, 329.63),
        (3, 8.0, 0.20, 293.66, 293.66), (3, 9.0, 0.50, 329.63, 329.63),
        # Bar 5 answer over A7
        (5, 2.0, 0.25, 587.33, 587.33), (5, 3.0, 0.32, 659.25, 659.25),
        (5, 5.0, 0.22, 587.33, 587.33), (5, 6.0, 0.55, 523.25, 554.37),
        (5, 9.0, 0.48, 440.00, 440.00),
        # Bar 7 answer over E7
        (7, 2.0, 0.22, 493.88, 493.88), (7, 3.0, 0.25, 466.16, 440.00),
        (7, 5.0, 0.25, 392.00, 415.30), (7, 6.0, 0.72, 329.63, 329.63),
        # Bar 9 over A7 descending
        (9, 2.0, 0.26, 659.25, 659.25), (9, 3.0, 0.24, 587.33, 587.33),
        (9, 5.0, 0.26, 493.88, 493.88), (9, 6.0, 0.26, 466.16, 440.00),
        (9, 9.0, 0.52, 392.00, 415.30),
        # Bar 11 classic Chicago turnaround lick
        (11, 0.0, 0.22, 493.88, 493.88), (11, 2.0, 0.22, 440.00, 440.00),
        (11, 3.0, 0.22, 392.00, 415.30), (11, 5.0, 0.25, 329.63, 329.63),
        (11, 6.0, 0.24, 293.66, 293.66), (11, 8.0, 0.24, 246.94, 246.94),
        (11, 9.0, 0.58, 246.94, 246.94),
    ]
    for bar, tri_off, dur, f0, f1 in guitar_licks:
        start = int(round((bar * bar_sec + tri_off * (bar_sec / 12.0)) * rate))
        n_note = int(rate * dur)
        phase = 0.0
        lp = 0.0
        for i in range(n_note):
            t = i / rate
            bend = min(1.0, t / 0.07)
            vib = math.sin(2.0 * math.pi * 5.6 * t) * 0.007 * min(1.0, max(0.0, (t - 0.08) / 0.12))
            freq = (f0 + (f1 - f0) * bend) * (1.0 + vib)
            phase += 2.0 * math.pi * freq / rate
            raw = (
                0.70 * math.sin(phase)
                + 0.45 * math.sin(2.0 * phase)
                + 0.25 * math.sin(3.0 * phase)
                + 0.12 * math.sin(4.0 * phase)
            )
            drive = math.tanh(raw * 2.5)
            lp = lp + 0.28 * (drive - lp)
            env = min(1.0, t / 0.006) * math.exp(-t * 4.2) * min(1.0, (n_note - 1 - i) / (rate * 0.015))
            s = lp * env * 0.34
            idx = (start + i) % n_samples
            buf_l[idx] += s * 0.85
            buf_r[idx] += s * 1.05

    return _encode_ogg("Track03_master.wav", "Track03.ogg", rate, buf_l, buf_r, overwrite=overwrite)


def generate_wckr_alt_industrial_track(*, overwrite: bool = False) -> Path:
    """Synthesize a 34.13s seamless Midwest alt/industrial rock track ('89.3 WCKR')."""
    ogg_path = MUSIC_DIR / "Track04.ogg"
    if not overwrite and ogg_path.exists():
        return ogg_path
    rate = 44100
    bpm = 112.5
    beat_sec = 60.0 / bpm          # 8/15 s
    bar_sec = beat_sec * 4.0       # 32/15 s
    bars = 16                      # 16 * 32/15 = 34.1333... s (1,505,280 samples exact)
    total_sec = bars * bar_sec
    n_samples = int(round(total_sec * rate))

    rng = random.Random(1993893)
    buf_l = [0.0] * n_samples
    buf_r = [0.0] * n_samples

    # 16-bar dark D minor / Phrygian progression
    bass_roots = [
        36.71, 36.71, 43.65, 32.70,   # Dm, Dm, F, C
        36.71, 58.27, 49.00, 55.00,   # Dm, Bb, G, A
        36.71, 36.71, 43.65, 32.70,   # Dm, Dm, F, C
        36.71, 58.27, 49.00, 55.00,   # Dm, Bb, G, A
    ]
    riff_steps = {0, 2, 3, 4, 6, 8, 10, 11, 12, 14, 15}
    kick_steps = {0, 3, 6, 8, 10}
    chord_steps = {0, 6, 8, 12}

    total_steps = bars * 16
    for step in range(total_steps):
        bar = step // 16
        step_in_bar = step % 16
        root = bass_roots[bar]
        start = int(round(step * total_sec / total_steps * rate))

        # 1. Punchy industrial kick
        if step_in_bar in kick_steps:
            klen = int(rate * 0.24)
            phase = 0.0
            for i in range(klen):
                t = i / rate
                freq = 46.0 + 140.0 * math.exp(-t * 42.0)
                phase += 2.0 * math.pi * freq / rate
                click = math.exp(-t * 220.0) * 0.45
                s = math.tanh((math.sin(phase) * 0.95 + click) * 1.25) * math.exp(-t * 11.5) * 0.68
                idx = (start + i) % n_samples
                buf_l[idx] += s
                buf_r[idx] += s

        # 2. Gated crack snare on beats 2 & 4 (+ bar-end fill on 14, 15 every 4th bar)
        if step_in_bar in (4, 12) or (bar % 4 == 3 and step_in_bar in (14, 15)):
            is_fill = step_in_bar in (14, 15)
            slen = int(rate * (0.11 if is_fill else 0.19))
            amp = 0.36 if is_fill else 0.50
            lp = 0.0
            for i in range(slen):
                t = i / rate
                wn = rng.uniform(-1.0, 1.0)
                lp = lp + 0.55 * (wn - lp)
                body = math.sin(2.0 * math.pi * 185.0 * (1.0 - 0.3 * t) * t) * math.exp(-t * 20.0) * 0.55
                gate = 1.0 if t < 0.09 else math.exp(-(t - 0.09) * 32.0)
                s = math.tanh((lp * 0.8 + wn * 0.35 + body) * 1.4) * gate * amp
                idx = (start + i) % n_samples
                buf_l[idx] += s * 0.96
                buf_r[idx] += s * 1.04

        # 3. Relentless driving 16th-note hi-hat
        is_accent = (step_in_bar % 2 == 0)
        hlen = int(rate * (0.055 if is_accent else 0.032))
        prev = 0.0
        for i in range(hlen):
            t = i / rate
            wn = rng.uniform(-1.0, 1.0)
            hp = wn - prev * 0.89
            prev = wn
            s = hp * math.exp(-t * (42.0 if is_accent else 72.0)) * (0.14 if is_accent else 0.07)
            idx = (start + i) % n_samples
            buf_l[idx] += s * 1.08
            buf_r[idx] += s * 0.92

        # 4. Distorted driving synth-bass riff
        if step_in_bar in riff_steps:
            mult = 2.0 if step_in_bar in (3, 11, 14) else (1.0595 if step_in_bar == 15 else 1.0)
            f = root * mult
            blen = int(rate * (0.13 if step_in_bar in (0, 6, 12) else 0.10))
            lp = 0.0
            for i in range(blen):
                t = i / rate
                p = (f * t) % 1.0
                raw = 0.65 * (2.0 * p - 1.0) + 0.35 * (1.0 if p < 0.5 else -1.0)
                cutoff = 0.22 + 0.35 * math.exp(-t * 16.0)
                lp = lp + cutoff * (raw - lp)
                fuzz = math.tanh(lp * 3.1)
                env = min(1.0, t / 0.003) * math.exp(-t * 11.0)
                s = fuzz * env * 0.40
                idx = (start + i) % n_samples
                buf_l[idx] += s
                buf_r[idx] += s

        # 5. Power-chord industrial crunch (bars 2..15)
        if bar >= 2 and step_in_bar in chord_steps:
            clen = int(rate * 0.26)
            f1 = root * 4.0
            f5 = f1 * 1.498
            f8 = f1 * 2.0
            lp_l = 0.0
            lp_r = 0.0
            for i in range(clen):
                t = i / rate
                raw_l = (
                    (2.0 * ((f1 * 0.997 * t) % 1.0) - 1.0)
                    + 0.8 * (2.0 * ((f5 * 1.001 * t) % 1.0) - 1.0)
                    + 0.5 * (2.0 * ((f8 * t) % 1.0) - 1.0)
                )
                raw_r = (
                    (2.0 * ((f1 * 1.003 * t) % 1.0) - 1.0)
                    + 0.8 * (2.0 * ((f5 * 0.999 * t) % 1.0) - 1.0)
                    + 0.5 * (2.0 * ((f8 * t) % 1.0) - 1.0)
                )
                lp_l = lp_l + 0.32 * (math.tanh(raw_l * 2.4) - lp_l)
                lp_r = lp_r + 0.32 * (math.tanh(raw_r * 2.4) - lp_r)
                env = min(1.0, t / 0.006) * math.exp(-t * 8.5)
                buf_l[(start + i) % n_samples] += lp_l * env * 0.24
                buf_r[(start + i) % n_samples] += lp_r * env * 0.24

    # 6. Dark cold detuned alt-synth lead melody (bars 4..15)
    lead_notes = [
        (4, 0, 0.50, 293.66), (4, 6, 0.45, 349.23), (4, 10, 0.55, 329.63),
        (5, 0, 0.65, 233.08), (5, 8, 0.50, 261.63), (5, 12, 0.45, 293.66),
        (6, 0, 0.55, 392.00), (6, 6, 0.45, 349.23), (6, 10, 0.55, 329.63),
        (7, 0, 0.70, 220.00), (7, 8, 0.55, 277.18),
        (8, 0, 0.50, 587.33), (8, 6, 0.45, 523.25), (8, 10, 0.55, 440.00),
        (9, 0, 0.65, 349.23), (9, 8, 0.55, 392.00),
        (10, 0, 0.50, 440.00), (10, 6, 0.45, 523.25), (10, 10, 0.55, 587.33),
        (11, 0, 0.75, 523.25), (11, 8, 0.55, 440.00),
        (12, 0, 0.55, 293.66), (12, 6, 0.45, 349.23), (12, 10, 0.55, 440.00),
        (13, 0, 0.65, 466.16), (13, 8, 0.55, 440.00),
        (14, 0, 0.55, 392.00), (14, 6, 0.45, 349.23), (14, 10, 0.55, 329.63),
        (15, 0, 0.85, 220.00), (15, 10, 0.45, 277.18),
    ]
    for bar, step_in_bar, dur, freq in lead_notes:
        start = int(round(((bar * 16 + step_in_bar) * total_sec / total_steps) * rate))
        n_note = int(rate * dur)
        for i in range(n_note):
            t = i / rate
            sl = math.sin(2.0 * math.pi * freq * 0.996 * t) + 0.4 * math.sin(4.0 * math.pi * freq * t)
            sr = math.sin(2.0 * math.pi * freq * 1.004 * t) + 0.4 * math.sin(4.0 * math.pi * freq * t)
            env = min(1.0, t / 0.015) * math.exp(-t * 3.4) * min(1.0, (n_note - 1 - i) / (rate * 0.02))
            idx = (start + i) % n_samples
            buf_l[idx] += math.tanh(sl * 1.3) * env * 0.19
            buf_r[idx] += math.tanh(sr * 1.3) * env * 0.19

    return _encode_ogg("Track04_master.wav", "Track04.ogg", rate, buf_l, buf_r, overwrite=overwrite)


def generate_am780_scanner_track(*, overwrite: bool = False) -> Path:
    """Synthesize a 36.0s nocturnal AM-bandpass synth & scanner track ('AM 780 Loop Traffic & Scanner')."""
    ogg_path = MUSIC_DIR / "Track05.ogg"
    if not overwrite and ogg_path.exists():
        return ogg_path
    rate = 44100
    total_sec = 36.0
    n_samples = int(round(total_sec * rate))  # 1,587,600 samples exact
    rng = random.Random(1993780)

    buf_l = [0.0] * n_samples
    buf_r = [0.0] * n_samples

    # 1. Nocturnal warm synth pad bed (4 x 9.0s chords with 0.6s overlap crossfades)
    # Cm9 -> Abmaj7 -> Fm9 -> G7sus4
    chords = [
        [130.81, 155.56, 196.00, 233.08, 293.66],  # Cm9
        [103.83, 155.56, 196.00, 246.94, 311.13],  # Abmaj7 (spread)
        [174.61, 207.65, 261.63, 311.13, 392.00],  # Fm9
        [196.00, 261.63, 293.66, 349.23, 440.00],  # G7sus4
    ]
    seg_sec = 9.0
    pad_len = int(round((seg_sec + 0.8) * rate))
    xfade = int(rate * 0.6)
    for c_idx, chord in enumerate(chords):
        start = int(round(c_idx * seg_sec * rate))
        for i in range(pad_len):
            t = i / rate
            env = min(1.0, i / xfade, (pad_len - 1 - i) / xfade)
            flutter = 0.92 + 0.08 * math.sin(2.0 * math.pi * 0.65 * t)
            sl = 0.0
            sr = 0.0
            for f in chord:
                sl += math.sin(2.0 * math.pi * f * 0.9985 * t) + 0.25 * math.sin(4.0 * math.pi * f * t)
                sr += math.sin(2.0 * math.pi * f * 1.0015 * t) + 0.25 * math.sin(4.0 * math.pi * f * t)
            idx = (start + i) % n_samples
            buf_l[idx] += (sl / len(chord)) * env * flutter * 0.34
            buf_r[idx] += (sr / len(chord)) * env * flutter * 0.34

    # 2. Subtle expressway traffic-loop / newsroom pulse every 0.5s
    for tick in range(72):
        start = int(round(tick * 0.5 * rate))
        freq = 660.0 if tick % 4 == 0 else 440.0
        amp = 0.09 if tick % 4 == 0 else 0.045
        plen = int(rate * 0.055)
        for i in range(plen):
            t = i / rate
            s = math.sin(2.0 * math.pi * freq * t) * math.exp(-t * 58.0) * amp
            idx = (start + i) % n_samples
            buf_l[idx] += s
            buf_r[idx] += s

    # 3. Stylized VHF/AM radio squelch bursts + repeater courtesy beeps
    squelch_times = [2.1, 6.8, 11.4, 15.9, 20.5, 25.2, 29.8, 33.7]
    for q_idx, t_sec in enumerate(squelch_times):
        start = int(round(t_sec * rate))
        burst_len = int(rate * (0.11 if q_idx % 2 == 0 else 0.16))
        bp = 0.0
        prev = 0.0
        for i in range(burst_len):
            t = i / rate
            wn = rng.uniform(-1.0, 1.0)
            hp = wn - prev * 0.72
            prev = wn
            bp = bp + 0.30 * (hp - bp)
            env = min(1.0, i / (rate * 0.006), (burst_len - 1 - i) / (rate * 0.015))
            s = bp * env * 0.26
            idx = (start + i) % n_samples
            buf_l[idx] += s * 1.05
            buf_r[idx] += s * 0.95

        # Courtesy roger beep / repeater tail tone right after squelch
        beep_start = start + burst_len
        beep_len = int(rate * 0.085)
        f_beep = 1040.0 if q_idx % 2 == 0 else 1320.0
        for i in range(beep_len):
            t = i / rate
            f = f_beep if t < 0.04 else f_beep * 1.25
            env = min(1.0, i / (rate * 0.004), (beep_len - 1 - i) / (rate * 0.008))
            s = math.sin(2.0 * math.pi * f * t) * env * 0.16
            idx = (beep_start + i) % n_samples
            buf_l[idx] += s
            buf_r[idx] += s

    # 4. Morse code & telemetry beacons ("CHI 780", "LOOP", "CTA", "780")
    morse_table = {
        "C": "-.-.", "H": "....", "I": "..", "7": "--...", "8": "---..", "0": "-----",
        "L": ".-..", "O": "---", "P": ".--.", "T": "-", "A": ".-",
    }
    beacons = [
        (4.0, "CHI 780", 780.0),
        (13.0, "LOOP", 920.0),
        (22.0, "CTA", 840.0),
        (31.0, "780", 980.0),
    ]
    dit_sec = 0.055
    ramp_n = max(1, int(rate * 0.005))
    for t_sec, msg, tone_hz in beacons:
        cursor = int(round(t_sec * rate))
        for ch in msg:
            if ch == " ":
                cursor += int(rate * dit_sec * 4.0)
                continue
            for sym in morse_table[ch]:
                dur = dit_sec * (3.0 if sym == "-" else 1.0)
                n_sym = int(round(dur * rate))
                for i in range(n_sym):
                    t = i / rate
                    env = min(1.0, i / ramp_n, (n_sym - 1 - i) / ramp_n)
                    s = math.sin(2.0 * math.pi * tone_hz * t) * env * 0.15
                    idx = (cursor + i) % n_samples
                    buf_l[idx] += s * 0.92
                    buf_r[idx] += s * 1.08
                cursor += n_sym + int(round(dit_sec * rate))
            cursor += int(round(dit_sec * 2.0 * rate))

        # Brief MDC-style telemetry FSK chirp following each beacon
        fsk_bits = [1, 0, 1, 1, 0, 0, 1, 0, 1, 0]
        bit_n = int(rate * 0.006)
        phase = 0.0
        for b_idx, bit in enumerate(fsk_bits):
            freq = 1200.0 if bit else 1800.0
            for i in range(bit_n):
                phase += 2.0 * math.pi * freq / rate
                idx = (cursor + b_idx * bit_n + i) % n_samples
                s = math.sin(phase) * 0.12
                buf_l[idx] += s
                buf_r[idx] += s

    # 5. Subtle continuous AM ether noise floor + master AM bandpass filter (300 Hz - 3100 Hz)
    # Add low-level AM static first, then run warm-up + full-loop bandpass so loop seam has zero click.
    for i in range(n_samples):
        hiss = rng.uniform(-1.0, 1.0) * 0.022
        buf_l[i] += hiss
        buf_r[i] += hiss * 0.9

    # 1-pole HPF (~300 Hz) + 2-pole LPF (~3100 Hz) coefficients at 44100 Hz
    hp_a = math.exp(-2.0 * math.pi * 300.0 / rate)
    lp_a = 1.0 - math.exp(-2.0 * math.pi * 3100.0 / rate)

    def am_bandpass_inplace(buf: list[float]) -> None:
        hp_prev_x = 0.0
        hp_prev_y = 0.0
        lp1 = 0.0
        lp2 = 0.0
        warmup = min(n_samples, rate // 2)
        # Warm up IIR state on the tail of the loop
        for i in range(n_samples - warmup, n_samples):
            x = buf[i]
            hp_y = hp_a * (hp_prev_y + x - hp_prev_x)
            hp_prev_x = x
            hp_prev_y = hp_y
            lp1 += lp_a * (hp_y - lp1)
            lp2 += lp_a * (lp1 - lp2)
        for i in range(n_samples):
            x = buf[i]
            hp_y = hp_a * (hp_prev_y + x - hp_prev_x)
            hp_prev_x = x
            hp_prev_y = hp_y
            lp1 += lp_a * (hp_y - lp1)
            lp2 += lp_a * (lp1 - lp2)
            buf[i] = lp2 * 1.45

    am_bandpass_inplace(buf_l)
    am_bandpass_inplace(buf_r)

    return _encode_ogg("Track05_master.wav", "Track05.ogg", rate, buf_l, buf_r, drive=1.05, overwrite=overwrite)


def write_cdaudio_dat(*, overwrite: bool = False) -> Path:
    """Write the CUE sheet: Track02..06.ogg, with track 1 standing in for data.

    The order is the station order (a car's `radio` byte indexes it), so
    Track06 comes third: each byte then matches its door-open snippet.
    Track06 is not synthesized; the engine skips it if it is missing.
    """
    cue_path = MUSIC_DIR / "CDAUDIO.DAT"
    _write_text_file(
        cue_path,
        'FILE "Track02.ogg" MP3\r\n'
        "  TRACK 01 AUDIO\r\n"
        "    INDEX 01 00:00:00\r\n"
        'FILE "Track02.ogg" MP3\r\n'
        "  TRACK 02 AUDIO\r\n"
        "    INDEX 01 00:00:00\r\n"
        'FILE "Track03.ogg" MP3\r\n'
        "  TRACK 03 AUDIO\r\n"
        "    INDEX 01 00:00:00\r\n"
        'FILE "Track06.ogg" MP3\r\n'
        "  TRACK 06 AUDIO\r\n"
        "    INDEX 01 00:00:00\r\n"
        'FILE "Track04.ogg" MP3\r\n'
        "  TRACK 04 AUDIO\r\n"
        "    INDEX 01 00:00:00\r\n"
        'FILE "Track05.ogg" MP3\r\n'
        "  TRACK 05 AUDIO\r\n"
        "    INDEX 01 00:00:00\r\n",
        overwrite=overwrite,
    )
    return cue_path


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate Windy City audio assets.")
    parser.add_argument(
        "--force",
        action="store_true",
        help="Overwrite existing synthesized audio and manifest files.",
    )
    args = parser.parse_args()
    overwrite = args.force

    l0 = generate_level000(overwrite=overwrite)
    l1 = generate_level001(overwrite=overwrite)
    vc = generate_vocalcom(overwrite=overwrite)
    music = [
        ("Track02.ogg", generate_chicago_house_track),
        ("Track03.ogg", generate_bronzeville_blues_track),
        ("Track04.ogg", generate_wckr_alt_industrial_track),
        ("Track05.ogg", generate_am780_scanner_track),
        ("CDAUDIO.DAT", write_cdaudio_dat),
    ]
    written = []
    for name, generate in music:
        path = MUSIC_DIR / name
        if not overwrite and path.is_file():
            print(f"Kept {path}")
        else:
            written.append(generate(overwrite=overwrite))
    mode_note = "forced overwrite" if overwrite else "existing files kept"
    print(
        f"Synthesized LEVEL000={len(l0)} WAVs, LEVEL001={len(l1)} WAVs, VOCALCOM={len(vc)} WAVs "
        f"({mode_note})"
    )
    for path in written:
        print(f"Wrote {path} ({path.stat().st_size / 1024.0:.1f} KiB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
