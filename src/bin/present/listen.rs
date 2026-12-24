//! Listen: hears a microphone, or what the computer plays (like OBS's Desktop Audio), shows how loud it is and can
//! record it for a test. The sound stays on this computer: it's turned into 16 kHz mono and either thrown away or
//! written to a WAV file the operator asked for.
//!
//! Computer sound: asking `cpal` for an input stream on an *output* device records what that output plays (WASAPI
//! loopback on Windows, a Core Audio tap on macOS 14.6 and later).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};

/// The speech engine's rate: recordings are saved at it so the test tool can read them as they are.
pub const RATE: u32 = 16_000;
/// A test recording stops by itself after this long (about 330 MB).
pub const MAX_RECORDING_SECS: u64 = 3 * 60 * 60;

/// Something to listen to.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// "in:<cpal id>" for a microphone or input, "out:<cpal id>" for what an output plays.
    pub id: String,
    /// What the operator sees: the input's name, or "Computer sound: <output>".
    pub name: String,
}

impl Source {
    pub fn is_computer_sound(&self) -> bool {
        self.id.starts_with("out:")
    }
}

/// Every output (as computer sound) and every input, the system's default of each first.
pub fn sources() -> Vec<Source> {
    let host = cpal::default_host();
    let id = |d: &cpal::Device| d.id().map(|i| i.to_string()).ok();
    let name = |d: &cpal::Device| d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| d.to_string());
    let mut out = Vec::new();
    let mut add = |list: Vec<cpal::Device>, default: Option<cpal::Device>, prefix: &str| {
        let first = default.as_ref().and_then(id);
        let mut found: Vec<(bool, Source)> = list
            .iter()
            .filter_map(|d| {
                let i = id(d)?;
                let n = name(d);
                let shown = if prefix == "out" { format!("Computer sound: {n}") } else { n };
                Some((Some(&i) == first.as_ref(), Source { id: format!("{prefix}:{i}"), name: shown }))
            })
            .collect();
        found.sort_by_key(|(d, _)| !*d);
        out.extend(found.into_iter().map(|(_, s)| s));
    };
    add(host.output_devices().map(|d| d.collect()).unwrap_or_default(), host.default_output_device(), "out");
    add(host.input_devices().map(|d| d.collect()).unwrap_or_default(), host.default_input_device(), "in");
    out
}

/// What the sound callback shares with the app.
#[derive(Default)]
struct Shared {
    /// Loudest sample since the last `level()` (f32 bits, 0–1).
    peak: AtomicU32,
    /// Set when the input stops working (unplugged, taken away): a sentence for the operator.
    failed: Mutex<Option<String>>,
    /// Where 16 kHz samples go while recording.
    rec: Mutex<Option<SyncSender<Vec<i16>>>>,
    /// Samples written to the recording, and whether any were dropped because the disk fell behind.
    written: AtomicU64,
    dropped: AtomicBool,
    /// Where 16 kHz samples go for the speech engine (it skips ahead itself when it falls behind).
    hear: Mutex<Option<SyncSender<Vec<i16>>>>,
}

impl Shared {
    /// About a tenth of a second of 16 kHz sound: to the speech engine and the recording, never waiting (if the
    /// disk falls behind, the chunk is dropped and the test says so).
    fn deliver(&self, chunk: Vec<i16>) {
        if let Ok(h) = self.hear.lock()
            && let Some(tx) = h.as_ref()
        {
            let _ = tx.try_send(chunk.clone());
        }
        if let Ok(rec) = self.rec.lock()
            && let Some(tx) = rec.as_ref()
            && let Err(TrySendError::Full(_)) = tx.try_send(chunk)
        {
            self.dropped.store(true, Ordering::Relaxed);
        }
    }
}

/// Listening to one source. Dropping it stops listening (and any recording).
pub struct Listener {
    /// The sound device's stream; None while a test plays a file instead (`OPENPRESENTER_LISTEN_FILE`).
    _stream: Option<cpal::Stream>,
    shared: Arc<Shared>,
    writer: Option<(PathBuf, std::thread::JoinHandle<std::io::Result<()>>)>,
}

impl Listener {
    /// Starts hearing `source` (an id from `sources()`).
    pub fn start(source_id: &str) -> anyhow::Result<Listener> {
        if let Some(f) = std::env::var_os("OPENPRESENTER_LISTEN_FILE") {
            return Ok(Self::play(PathBuf::from(f)));
        }
        let host = cpal::default_host();
        let source = sources()
            .into_iter()
            .find(|s| s.id == source_id)
            .ok_or_else(|| anyhow::anyhow!("The sound source isn't connected any more. Pick another one in Settings → Listen."))?;
        let (kind, raw) = source_id.split_once(':').unwrap_or(("", source_id));
        let device = raw.parse::<cpal::DeviceId>().ok().and_then(|i| host.device_by_id(&i));
        let device = device.ok_or_else(|| anyhow::anyhow!("The sound source isn't connected any more. Pick another one in Settings → Listen."))?;
        let cfg = if kind == "out" { device.default_output_config() } else { device.default_input_config() }
            .map_err(|e| anyhow::anyhow!("Church Show can't read the sound settings of “{}”: {e}", source.name))?;
        let channels = cfg.channels().max(1) as usize;
        let rate = cfg.sample_rate();
        let shared = Arc::new(Shared::default());
        let mut down = Downmix::new(channels, rate);
        let sh = shared.clone();
        let mut chunk: Vec<i16> = Vec::with_capacity(4096);
        let mut on_data = move |frames: &mut dyn Iterator<Item = f32>| {
            let mut peak = 0f32;
            for s in down.push(frames) {
                peak = peak.max(s.abs());
                chunk.push((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
            }
            sh.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
            // Never wait in the sound callback: if the disk falls behind, the chunk is dropped and the test says so.
            if chunk.len() >= 1600 {
                sh.deliver(std::mem::replace(&mut chunk, Vec::with_capacity(4096)));
            }
        };
        let sh = shared.clone();
        let name = source.name.clone();
        let on_err = move |e: cpal::Error| {
            if let Ok(mut f) = sh.failed.lock() {
                f.get_or_insert_with(|| format!("Church Show stopped hearing “{name}”: {e}. Check it's connected, then turn Listen on again."));
            }
        };
        let config: cpal::StreamConfig = cfg.config();
        use cpal::SampleFormat as F;
        let stream = match cfg.sample_format() {
            F::F32 => device.build_input_stream(config, move |d: &[f32], _: &_| on_data(&mut d.iter().copied()), on_err, None),
            F::I16 => device.build_input_stream(config, move |d: &[i16], _: &_| on_data(&mut d.iter().map(|&s| s as f32 / 32768.0)), on_err, None),
            F::I32 => device.build_input_stream(config, move |d: &[i32], _: &_| on_data(&mut d.iter().map(|&s| s as f32 / 2_147_483_648.0)), on_err, None),
            F::U16 => device.build_input_stream(config, move |d: &[u16], _: &_| on_data(&mut d.iter().map(|&s| (s as f32 - 32768.0) / 32768.0)), on_err, None),
            other => anyhow::bail!("“{}” sends sound in a form Church Show can't read yet ({other}). Pick another source.", source.name),
        }
        .map_err(|e| anyhow::anyhow!("Church Show can't listen to “{}”: {e}. {}", source.name, permission_hint(&source)))?;
        stream.play().map_err(|e| anyhow::anyhow!("Church Show can't listen to “{}”: {e}. {}", source.name, permission_hint(&source)))?;
        Ok(Listener { _stream: Some(stream), shared, writer: None })
    }

    /// Testing: hears a 16 kHz mono WAV (a Listen recording) at its own pace, as if it were playing, then silence.
    fn play(path: PathBuf) -> Listener {
        let shared = Arc::new(Shared::default());
        let weak = Arc::downgrade(&shared);
        let _ = std::thread::Builder::new().name("listen-file".into()).spawn(move || {
            let bytes = std::fs::read(&path).unwrap_or_default();
            let samples: Vec<i16> = bytes.get(44..).unwrap_or_default().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            for chunk in samples.chunks(1600).map(<[i16]>::to_vec).chain(std::iter::repeat(vec![0; 1600])) {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let Some(sh) = weak.upgrade() else { return };
                let peak = chunk.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
                sh.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
                sh.deliver(chunk);
            }
        });
        Listener { _stream: None, shared, writer: None }
    }

    /// The loudest sound since the last call, 0–1. Call it a few times a second for a meter.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.shared.peak.swap(0, Ordering::Relaxed))
    }

    /// Why listening stopped working, if it did.
    pub fn failed(&self) -> Option<String> {
        self.shared.failed.lock().ok().and_then(|f| f.clone())
    }

    pub fn recording(&self) -> Option<&Path> {
        self.writer.as_ref().map(|(p, _)| p.as_path())
    }

    /// Sends what's heard (16 kHz mono, about a tenth of a second at a time) to `tx` too, until `stop_hearing`.
    pub fn hear_into(&self, tx: SyncSender<Vec<i16>>) {
        *self.shared.hear.lock().unwrap() = Some(tx);
    }

    pub fn stop_hearing(&self) {
        self.shared.hear.lock().unwrap().take();
    }

    /// Seconds recorded so far.
    pub fn recorded_secs(&self) -> u64 {
        self.shared.written.load(Ordering::Relaxed) / RATE as u64
    }

    /// Starts saving what's heard to `path` (a new WAV file).
    pub fn record(&mut self, path: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(self.writer.is_none(), "A test recording is already running.");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = std::fs::File::create(path)
            .map_err(|e| anyhow::anyhow!("Church Show can't save the recording in {}: {e}", path.parent().unwrap_or(path).display()))?;
        let (tx, rx) = sync_channel::<Vec<i16>>(256);
        self.shared.written.store(0, Ordering::Relaxed);
        self.shared.dropped.store(false, Ordering::Relaxed);
        let sh = self.shared.clone();
        let handle = std::thread::Builder::new().name("listen-recorder".into()).spawn(move || write_wav(file, rx, &sh))?;
        *self.shared.rec.lock().unwrap() = Some(tx);
        self.writer = Some((path.to_path_buf(), handle));
        Ok(())
    }

    /// Stops the recording and finishes the file. Returns its path, and whether some sound was lost because the
    /// disk was too slow.
    pub fn stop_recording(&mut self) -> anyhow::Result<Option<(PathBuf, bool)>> {
        self.shared.rec.lock().unwrap().take();
        let Some((path, handle)) = self.writer.take() else { return Ok(None) };
        handle
            .join()
            .map_err(|_| anyhow::anyhow!("The recording stopped unexpectedly."))?
            .map_err(|e| anyhow::anyhow!("Church Show couldn't finish the recording {}: {e}", path.display()))?;
        Ok(Some((path, self.shared.dropped.load(Ordering::Relaxed))))
    }

    /// True once a recording reached `MAX_RECORDING_SECS` (the writer stopped by itself).
    pub fn recording_full(&self) -> bool {
        self.writer.as_ref().is_some_and(|(_, h)| h.is_finished())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop_hearing();
        let _ = self.stop_recording();
    }
}

fn permission_hint(s: &Source) -> &'static str {
    match (cfg!(target_os = "macos"), s.is_computer_sound()) {
        (true, true) => "Computer sound needs macOS 14.6 or later, and Church Show allowed in System Settings → Privacy & Security → Screen & System Audio Recording.",
        (true, false) => "Check Church Show is allowed in System Settings → Privacy & Security → Microphone.",
        (false, false) => "Check “Let desktop apps access your microphone” is on in Windows Settings → Privacy & security → Microphone.",
        (false, true) => "Check the output is working in Windows sound settings.",
    }
}

/// Turns any number of channels at any rate into 16 kHz mono, averaging the frames that fall in each output sample
/// (enough to keep speech clear; the speech engine works at 16 kHz).
struct Downmix {
    channels: usize,
    /// Input frames per output sample.
    step: f64,
    phase: f64,
    sum: f32,
    count: u32,
    frame: f32,
    in_frame: usize,
}

impl Downmix {
    fn new(channels: usize, rate: u32) -> Self {
        Downmix { channels, step: rate as f64 / RATE as f64, phase: 0.0, sum: 0.0, count: 0, frame: 0.0, in_frame: 0 }
    }

    fn push(&mut self, samples: &mut dyn Iterator<Item = f32>) -> Vec<f32> {
        let mut out = Vec::new();
        for s in samples {
            self.frame += s;
            self.in_frame += 1;
            if self.in_frame < self.channels {
                continue;
            }
            self.sum += self.frame / self.channels as f32;
            self.count += 1;
            self.frame = 0.0;
            self.in_frame = 0;
            self.phase += 1.0;
            if self.phase >= self.step {
                self.phase -= self.step;
                out.push(self.sum / self.count as f32);
                self.sum = 0.0;
                self.count = 0;
            }
        }
        out
    }
}

/// Writes 16-bit mono WAV at `RATE` until the sender goes away or the time limit is reached.
fn write_wav(mut f: std::fs::File, rx: Receiver<Vec<i16>>, sh: &Shared) -> std::io::Result<()> {
    f.write_all(&wav_header(0))?;
    let mut w = std::io::BufWriter::new(&mut f);
    let max = MAX_RECORDING_SECS * RATE as u64;
    let mut n = 0u64;
    for chunk in rx {
        let room = (max - n) as usize;
        let take = &chunk[..chunk.len().min(room)];
        for s in take {
            w.write_all(&s.to_le_bytes())?;
        }
        n += take.len() as u64;
        sh.written.store(n, Ordering::Relaxed);
        if n >= max {
            break;
        }
    }
    w.flush()?;
    drop(w);
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&wav_header(n as u32 * 2))?;
    f.sync_all()
}

fn wav_header(data_bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let mut put = |at: usize, b: &[u8]| h[at..at + b.len()].copy_from_slice(b);
    put(0, b"RIFF");
    put(4, &(36 + data_bytes).to_le_bytes());
    put(8, b"WAVEfmt ");
    put(16, &16u32.to_le_bytes());
    put(20, &1u16.to_le_bytes()); // PCM
    put(22, &1u16.to_le_bytes()); // mono
    put(24, &RATE.to_le_bytes());
    put(28, &(RATE * 2).to_le_bytes());
    put(32, &2u16.to_le_bytes());
    put(34, &16u16.to_le_bytes());
    put(36, b"data");
    put(40, &data_bytes.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_48k_becomes_16k_mono() {
        let mut d = Downmix::new(2, 48_000);
        // 4800 stereo frames of (0.5, −0.5) then (1, 1): 1600 output samples.
        let a: Vec<f32> = (0..4800).flat_map(|_| [0.5, -0.5]).collect();
        let b: Vec<f32> = (0..4800).flat_map(|_| [1.0, 1.0]).collect();
        let out_a = d.push(&mut a.into_iter());
        let out_b = d.push(&mut b.into_iter());
        assert_eq!(out_a.len(), 1600);
        assert!(out_a.iter().all(|&s| s.abs() < 1e-6));
        assert_eq!(out_b.len(), 1600);
        assert!(out_b.iter().all(|&s| (s - 1.0).abs() < 1e-6));
    }

    #[test]
    fn a_44_1k_source_keeps_its_length() {
        let mut d = Downmix::new(1, 44_100);
        let one_second: Vec<f32> = vec![0.25; 44_100];
        let n = d.push(&mut one_second.into_iter()).len();
        assert!((15_999..=16_001).contains(&n), "{n}");
    }

    #[test]
    fn a_recording_reads_back() {
        let dir = std::env::temp_dir().join(format!("listen-wav-{}", std::process::id()));
        let path = dir.join("t.wav");
        std::fs::create_dir_all(&dir).unwrap();
        let f = std::fs::File::create(&path).unwrap();
        let (tx, rx) = sync_channel(4);
        let sh = Shared::default();
        tx.send(vec![0, 16384, -16384]).unwrap();
        drop(tx);
        write_wav(f, rx, &sh).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 44 + 6);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..44], &wav_header(6));
        assert_eq!(&bytes[44..], &[0, 0, 0, 0x40, 0, 0xc0]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
