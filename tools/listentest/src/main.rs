//! Listen test: plays a recording through Whisper the way Listen would hear it live (5-second windows every 2.5
//! seconds) and prints what it heard and what it would have suggested, with times.
//!
//! listentest <recording.wav> <model.bin> [--songs "A; B"] [--lyrics file.txt]   (see README.md)

use churchshow::hear;

use std::time::Instant;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

const RATE: usize = 16_000;
const WINDOW: usize = 5 * RATE;
const STEP: usize = RATE * 5 / 2;

fn read_wav(path: &str) -> anyhow::Result<Vec<f32>> {
    let b = std::fs::read(path)?;
    anyhow::ensure!(b.len() > 44 && &b[0..4] == b"RIFF", "not a WAV file");
    let rate = u32::from_le_bytes(b[24..28].try_into()?);
    let ch = u16::from_le_bytes(b[22..24].try_into()?);
    anyhow::ensure!(rate == 16_000 && ch == 1, "needs 16 kHz mono (got {rate} Hz, {ch} channels)");
    // Find the data chunk (afconvert adds others).
    let mut at = 12;
    while at + 8 <= b.len() {
        let len = u32::from_le_bytes(b[at + 4..at + 8].try_into()?) as usize;
        if &b[at..at + 4] == b"data" {
            let end = (at + 8 + len).min(b.len());
            return Ok(b[at + 8..end].chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).collect());
        }
        at += 8 + len + (len & 1);
    }
    anyhow::bail!("no sound data in the file")
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    anyhow::ensure!(args.len() >= 3, "listentest <recording.wav> <model.bin> [--songs \"A; B\"] [--lyrics file.txt]");
    let audio = read_wav(&args[1])?;
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    // (label, words to match, words as written for the hints)
    let mut slides: Vec<(String, Vec<String>, String)> = Vec::new();
    if let Some(titles) = flag("--songs") {
        let lib = churchshow::library::Library::open_default()?;
        for title in titles.split(';').map(str::trim).filter(|t| !t.is_empty()) {
            let song = lib
                .songs(title, 20)?
                .into_iter()
                .find(|s| s.title.eq_ignore_ascii_case(title))
                .ok_or_else(|| anyhow::anyhow!("There's no song called “{title}” in the library."))?;
            for sec in churchshow::library::sections_in_order(&song.lyrics, &song.order, 4) {
                for text in sec.slides {
                    slides.push((format!("{} · {}: {}", song.title, sec.name, text.lines().next().unwrap_or_default()), hear::words(&text), text.replace('\n', " ")));
                }
            }
        }
    } else if let Some(path) = flag("--lyrics") {
        for s in std::fs::read_to_string(path)?.split("\n\n").map(str::trim).filter(|s| !s.is_empty()) {
            slides.push((s.lines().next().unwrap_or_default().to_string(), hear::words(s), s.replace('\n', " ")));
        }
    }
    let kjv = churchshow::bible::load("KJV")?;
    let slide_words: Vec<Vec<String>> = slides.iter().map(|s| s.1.clone()).collect();
    let prompt = slides.iter().map(|s| s.2.as_str()).collect::<Vec<_>>().join(" ");
    let prompt: String = prompt.chars().take(600).collect();

    let t0 = Instant::now();
    let ctx = WhisperContext::new_with_params(&args[2], WhisperContextParameters::default())?;
    let mut state = ctx.create_state()?;
    eprintln!("model loaded in {:.1} s", t0.elapsed().as_secs_f32());

    let started = Instant::now();
    let mut at = 0usize;
    let mut on: Option<usize> = None;
    // A slide suggestion counts only when two stretches in a row point at it (one stretch can be made up).
    let mut seen: Option<usize> = None;
    let mut last_ref = String::new();
    while at < audio.len() {
        let end = (at + WINDOW).min(audio.len());
        // No sound in the newest part: nothing to hear (Whisper makes words up in silence).
        let newest = &audio[end.saturating_sub(STEP).max(at)..end];
        let rms = (newest.iter().map(|s| s * s).sum::<f32>() / newest.len().max(1) as f32).sqrt();
        if rms < 0.01 || end - at < RATE {
            println!("{:>6.1}s  (quiet)", at as f32 / RATE as f32);
            at += STEP;
            continue;
        }
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_language(Some("en"));
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_timestamps(false);
        p.set_no_context(true);
        p.set_single_segment(true);
        p.set_suppress_blank(true);
        if !prompt.is_empty() && std::env::var_os("NO_HINTS").is_none() {
            p.set_initial_prompt(&prompt);
        }
        let t = Instant::now();
        state.full(p, &audio[at..end])?;
        let took = t.elapsed().as_secs_f32();
        let mut text = String::new();
        for seg in state.as_iter() {
            // Whisper's own "nobody's speaking or singing here" score: music alone or noise.
            if seg.no_speech_probability() < 0.6 {
                text.push_str(&seg.to_string());
            }
        }
        let text = text.trim().to_string();
        let mut said = Vec::new();
        for h in hear::references(&text) {
            // Only passages that exist (the KJV numbering).
            let Ok(spans) = churchshow::bible::parse_ref(&kjv, &h.reference) else { continue };
            if churchshow::bible::verses(&kjv, &spans).is_empty() {
                continue;
            }
            if h.reference != last_ref {
                said.push(format!("SCRIPTURE? {}", h.reference));
                last_ref = h.reference;
            }
        }
        if !slide_words.is_empty() {
            let w = hear::words(&text);
            let tail = &w[w.len().saturating_sub(10)..];
            let pick = hear::best_slide(tail, &slide_words, on.unwrap_or(0), 3).filter(|&(_, sure)| sure >= 0.5);
            let again = pick.is_some_and(|(i, _)| seen == Some(i));
            seen = pick.map(|p| p.0);
            if let Some((i, sure)) = pick
                && on != Some(i)
                && again
            {
                said.push(format!("SLIDE? {} ({:.0}%): {}", i + 1, sure * 100.0, slides[i].0));
                on = Some(i);
            }
        }
        println!("{:>6.1}s  [{took:.2}s]  {text}", at as f32 / RATE as f32);
        for s in said {
            println!("          → {s}");
        }
        at += STEP;
    }
    let secs = audio.len() as f32 / RATE as f32;
    eprintln!("{secs:.0} s of sound in {:.1} s ({:.2}× real time)", started.elapsed().as_secs_f32(), started.elapsed().as_secs_f32() / secs);
    Ok(())
}
