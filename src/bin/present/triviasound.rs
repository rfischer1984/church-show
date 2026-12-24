//! Video-style trivia's optional sounds: a tick in the last three seconds of a question and
//! a chime with the answer. Church Show makes them itself (no sound files to ship) and
//! keeps them as WAV files in app_dir/Sounds, so the media player can play them.

use std::f32::consts::TAU;
use std::path::PathBuf;

const RATE: u32 = 44_100;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sound {
    Tick,
    Chime,
}

impl Sound {
    fn name(self) -> &'static str {
        match self {
            Sound::Tick => "trivia-tick.wav",
            Sound::Chime => "trivia-chime.wav",
        }
    }

    fn samples(self) -> Vec<f32> {
        let len = |secs: f32| (secs * RATE as f32) as usize;
        match self {
            // A short, dry click.
            Sound::Tick => (0..len(0.05)).map(|i| {
                let t = i as f32 / RATE as f32;
                0.5 * (TAU * 1500.0 * t).sin() * (-t * 90.0).exp()
            }).collect(),
            // Two bell notes, a fourth apart.
            Sound::Chime => {
                let mut out = vec![0.0f32; len(1.4)];
                for (start, f) in [(0.0f32, 1318.5f32), (0.13, 1760.0)] {
                    for (i, s) in out.iter_mut().enumerate().skip(len(start)) {
                        let t = i as f32 / RATE as f32 - start;
                        let bell = (TAU * f * t).sin() + 0.35 * (TAU * f * 2.76 * t).sin() * (-t * 6.0).exp();
                        *s += 0.22 * bell * (-t * 3.2).exp() * (t * 400.0).min(1.0);
                    }
                }
                out
            }
        }
    }
}

/// 16-bit mono PCM in a WAV file.
fn wav(samples: &[f32]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
    }
    b
}

/// The sound's file (made the first time it's needed).
pub fn path(s: Sound) -> Option<PathBuf> {
    let dir = churchshow::platform::app_dir().join("Sounds");
    let p = dir.join(s.name());
    if !p.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, wav(&s.samples())).ok()?;
        std::fs::rename(&tmp, &p).ok()?;
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_are_short_quiet_wavs() {
        for s in [Sound::Tick, Sound::Chime] {
            let x = s.samples();
            assert!(!x.is_empty() && x.len() < RATE as usize * 2, "{s:?}");
            assert!(x.iter().all(|v| v.abs() <= 1.0), "{s:?} clips");
            let w = wav(&x);
            assert_eq!(&w[..4], b"RIFF");
            assert_eq!(w.len(), 44 + x.len() * 2);
        }
    }
}
