//! Voice memos: the built-in microphone, and its recordings as WAV files in a folder a computer sees.
//!
//! The kernel's capture is 48 kHz stereo with the microphone on the left. A memo is 16 kHz mono, 16
//! bit: nothing of the microphone lies above that. No memo's name goes into a log.
use crate::native::free_bytes;
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Its place on the card or the internal storage; the library leaves it out.
pub const FOLDER: &str = "Voice Memos";
pub const RATE: u32 = 16_000;
const BYTES_PER_SECOND: u64 = RATE as u64 * 2;
const HEADER: u64 = 44;
/// A recording ends with this much room left, and none begins below it.
pub const LEAST_ROOM: u64 = 50_000_000;
/// WAV counts its bytes in 32 bits.
const LONGEST: u64 = 4_000_000_000;
/// What a power cut may cost, at most.
const SAVED_EVERY: u64 = 5 * BYTES_PER_SECOND;
/// Samples of one level, 100 ms.
const LEVEL: usize = RATE as usize / 10;
const LEVELS: usize = 64;
/// Frames in the kernel's buffer, a second.
const RING: u32 = 48_000;
/// So often the microphone may give nothing at all.
const TRIES: u32 = 3;
/// The kernel's list of sound devices.
pub const PCM: &str = "/proc/asound/pcm";
const CAPTURE: &str = "Y2 Microphone";
const ARECORD: &str = "/usr/bin/arecord";

/// `hw:0,3` out of `PCM`; none on a system without the microphone's driver.
pub fn device(pcm: &Path) -> Option<String> {
    let list = fs::read_to_string(pcm).ok()?;
    list.lines().find_map(|line| {
        let (id, rest) = line.split_once(':')?;
        if !rest.contains(CAPTURE) || !rest.contains("capture") {
            return None;
        }
        let (card, device) = id.trim().split_once('-')?;
        Some(format!(
            "hw:{},{}",
            card.parse::<u32>().ok()?,
            device.parse::<u32>().ok()?
        ))
    })
}

#[derive(Clone, Debug)]
pub struct Source {
    pub program: PathBuf,
    pub device: String,
    /// It ends with this much room left.
    pub least_room: u64,
}
impl Source {
    pub fn new(device: String) -> Self {
        Self {
            program: ARECORD.into(),
            device,
            least_room: LEAST_ROOM,
        }
    }
    fn start(&self) -> io::Result<Child> {
        Command::new(&self.program)
            .args(["-q", "-D", &self.device, "-t", "raw", "-f", "S16_LE"])
            .args(["-c", "2", "-r", "48000"])
            .args(["--period-size=4800", "--buffer-size=48000"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
    }
}

/// Why a recording is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Asked,
    /// The storage is full.
    Full,
    /// The microphone gives nothing: the radio holds it, or it stopped.
    Silent,
    /// The storage does not take it.
    Storage,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    paused: AtomicBool,
    samples: AtomicU64,
    child: Mutex<Option<Child>>,
    levels: Mutex<VecDeque<f32>>,
    end: Mutex<Option<End>>,
    path: Mutex<Option<PathBuf>>,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
impl Shared {
    /// The microphone off: the program that holds it is gone when this returns.
    fn silence(&self) {
        if let Some(mut child) = lock(&self.child).take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// One recording under way, on a thread of its own. Dropped, it stops and saves.
pub struct Recorder {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    /// `name` is the file's, without its ending; a second one of that name gets a number.
    pub fn start(source: Source, folder: &Path, name: &str) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let (inner, place, name) = (shared.clone(), folder.to_owned(), name.to_owned());
        let thread = std::thread::Builder::new()
            .name("voice-memo".into())
            .spawn(move || {
                let Ok((mut file, path)) = begin(&place, &name) else {
                    *lock(&inner.end) = Some(End::Storage);
                    return;
                };
                *lock(&inner.path) = Some(path);
                let end = record(&inner, &source, &mut file, &place);
                inner.silence();
                let saved = save(&mut file, inner.samples.load(Ordering::Relaxed) * 2);
                *lock(&inner.end) = Some(if saved.is_err() { End::Storage } else { end });
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
    /// None until the file is made, or if it could not be.
    pub fn path(&self) -> Option<PathBuf> {
        lock(&self.shared.path).clone()
    }
    pub fn ms(&self) -> u64 {
        self.shared.samples.load(Ordering::Relaxed) * 1000 / u64::from(RATE)
    }
    pub fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::Relaxed)
    }
    /// Paused, the microphone is off.
    pub fn pause(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
        if paused {
            self.shared.silence();
        }
    }
    /// The last levels from 0 to 1, one each 100 ms, the newest last.
    pub fn levels(&self) -> Vec<f32> {
        lock(&self.shared.levels).iter().copied().collect()
    }
    /// Told once at most: the file is closed then.
    pub fn end(&self) -> Option<End> {
        *lock(&self.shared.end)
    }
    /// Returns at once; `end` tells when the file is closed.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.silence();
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn begin(folder: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    fs::create_dir_all(folder)?;
    // Nobody else's to read, also if it was there before. FAT and exFAT have no modes and may refuse.
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    let (mut file, path) = create(folder, name)?;
    file.write_all(&header(0))?;
    file.sync_all()?;
    // The entry itself has to outlive a power cut.
    let _ = File::open(folder).and_then(|folder| folder.sync_all());
    Ok((file, path))
}

fn create(folder: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    for n in 1..1000 {
        let path = folder.join(match n {
            1 => format!("{name}.wav"),
            n => format!("{name} {n}.wav"),
        });
        let mut new = OpenOptions::new();
        match new.write(true).create_new(true).mode(0o600).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn record(shared: &Shared, source: &Source, file: &mut File, place: &Path) -> End {
    let (mut sieve, mut leveller) = (Sieve::default(), Leveller::default());
    let mut out: Vec<i16> = Vec::with_capacity(2 * LEVEL);
    let (mut written, mut saved) = (0u64, 0u64);
    let mut raw = vec![0u8; 4800 * 4];
    let mut level: Vec<i16> = Vec::with_capacity(LEVEL);
    let mut silent = 0;
    let stopped = || shared.stop.load(Ordering::Acquire);
    while !stopped() {
        if shared.paused.load(Ordering::Acquire) {
            if saved != written && save(file, written).is_err() {
                return End::Storage;
            }
            saved = written;
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let Ok(mut child) = source.start() else {
            return End::Silent;
        };
        let sound = child.stdout.take();
        *lock(&shared.child) = Some(child);
        let Some(mut sound) = sound else {
            return End::Silent;
        };
        // Asked between the look above and now: nobody else would end this program.
        let off = || stopped() || shared.paused.load(Ordering::Acquire);
        let mut heard = false;
        let mut fill = 0;
        // The ring's empty part, if the chip did not begin at its start: at most all of it.
        let mut empty = RING;
        while !off() {
            match sound.read(&mut raw[fill..]) {
                Ok(0) => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
                Ok(n) => fill += n,
            }
            if fill < raw.len() {
                continue;
            }
            fill = 0;
            heard = true;
            for frame in raw.as_chunks::<4>().0 {
                if empty > 0 && frame[..2] == [0, 0] {
                    empty -= 1;
                    continue;
                }
                empty = 0;
                if let Some(sample) = sieve.take(i16::from_le_bytes([frame[0], frame[1]])) {
                    leveller.take(sample, &mut out);
                }
            }
            if put(shared, file, &mut out, &mut level, &mut written).is_err() {
                return End::Storage;
            }
            if written - saved >= SAVED_EVERY {
                if save(file, written).is_err() {
                    return End::Storage;
                }
                saved = written;
                if written >= LONGEST
                    || free_bytes(place).is_ok_and(|free| free < source.least_room)
                {
                    return End::Full;
                }
            }
        }
        shared.silence();
        leveller.rest(&mut out);
        if put(shared, file, &mut out, &mut level, &mut written).is_err() {
            return End::Storage;
        }
        // It ended by itself: again, for an overrun or a sleep, but not for good.
        if off() || heard {
            silent = 0;
        } else {
            silent += 1;
            if silent == TRIES {
                return End::Silent;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    End::Asked
}

/// `out` into the file, and its loudness to whoever shows it.
fn put(
    shared: &Shared,
    file: &mut File,
    out: &mut Vec<i16>,
    level: &mut Vec<i16>,
    written: &mut u64,
) -> io::Result<()> {
    for &sample in out.iter() {
        level.push(sample);
        if level.len() == LEVEL {
            let mut levels = lock(&shared.levels);
            levels.push_back(loudness(level));
            while levels.len() > LEVELS {
                levels.pop_front();
            }
            level.clear();
        }
    }
    let bytes: Vec<u8> = out.drain(..).flat_map(i16::to_le_bytes).collect();
    file.write_all(&bytes)?;
    *written += bytes.len() as u64;
    shared.samples.store(*written / 2, Ordering::Relaxed);
    Ok(())
}

/// The header for what is there, and all of it on the storage.
fn save(file: &mut File, bytes: u64) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header(bytes))?;
    file.seek(SeekFrom::Start(HEADER + bytes))?;
    file.sync_all()
}

fn header(bytes: u64) -> [u8; HEADER as usize] {
    let bytes = u32::try_from(bytes).unwrap_or(u32::MAX - 36);
    let mut h = [0; HEADER as usize];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(bytes + 36).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&1u16.to_le_bytes());
    h[24..28].copy_from_slice(&RATE.to_le_bytes());
    h[28..32].copy_from_slice(&(RATE * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..].copy_from_slice(&bytes.to_le_bytes());
    h
}

/// Taps of the filter before two of three samples go.
const TAPS: usize = 63;

/// 48 kHz to 16 kHz, without the steady part and the rumble below speech.
struct Sieve {
    taps: [f32; TAPS],
    past: [f32; TAPS],
    at: usize,
    phase: u8,
    rumble: [f32; 2],
}
impl Default for Sieve {
    fn default() -> Self {
        let mut taps = [0.; TAPS];
        let middle = (TAPS / 2) as f32;
        // 7 kHz of 48.
        let cut = 2. * std::f32::consts::PI * 7. / 48.;
        for (i, tap) in taps.iter_mut().enumerate() {
            let x = i as f32 - middle;
            let sinc = if x == 0. { cut } else { (cut * x).sin() / x };
            let turn = 2. * std::f32::consts::PI * i as f32 / (TAPS - 1) as f32;
            *tap = sinc * (0.42 - 0.5 * turn.cos() + 0.08 * (2. * turn).cos());
        }
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|tap| *tap /= sum);
        Self {
            taps,
            past: [0.; TAPS],
            at: 0,
            phase: 0,
            rumble: [0.; 2],
        }
    }
}
impl Sieve {
    fn take(&mut self, sample: i16) -> Option<f32> {
        let mut x = f32::from(sample) / 32768.;
        // Twice about 60 Hz.
        for low in &mut self.rumble {
            *low += (x - *low) * 0.008;
            x -= *low;
        }
        self.past[self.at] = x;
        self.at = (self.at + 1) % TAPS;
        self.phase = (self.phase + 1) % 3;
        if self.phase != 0 {
            return None;
        }
        let (new, old) = self.past.split_at(self.at);
        let mut sum = 0.;
        for (tap, x) in self.taps.iter().zip(old.iter().chain(new)) {
            sum += tap * x;
        }
        Some(sum)
    }
}

/// 10 ms, the step of the gain.
const BLOCK: usize = RATE as usize / 100;
/// The louder parts of speech are brought here, -13 dB of full scale; the whole is then at about -20.
const SPEECH: f32 = 0.224;
/// The most it is raised, 30 dB: beyond that it is the microphone's own hiss.
const MOST: f32 = 31.6;
/// The microphone is never quieter than this, -70 dB.
const FLOOR: f32 = 1e-7;
/// No sample goes above this, -1 dB.
const CEILING: f32 = 0.89;

/// Speech as loud from the table as from the hand. The gain follows speech alone, so a pause does
/// not raise the hiss; it is down before a loud sound comes, so nothing is cut.
struct Leveller {
    /// Held back for one step: the gain has to know what follows.
    held: Vec<f32>,
    next: Vec<f32>,
    /// Power of the speech, and of what is there without it.
    speech: f32,
    floor: f32,
    /// At the start of the held block, and the most it bears.
    gain: f32,
    bears: f32,
}
impl Default for Leveller {
    fn default() -> Self {
        // As if speech had come at -40 dB, what a Y2 on a table hears.
        let speech = 1e-4;
        Self {
            held: Vec::with_capacity(BLOCK),
            next: Vec::with_capacity(BLOCK),
            speech,
            floor: 1.,
            gain: SPEECH / speech.sqrt(),
            bears: f32::MAX,
        }
    }
}
impl Leveller {
    fn take(&mut self, sample: f32, out: &mut Vec<i16>) {
        self.next.push(sample);
        if self.next.len() == BLOCK {
            self.step(out);
        }
    }

    /// The held block goes out, the next one is held.
    fn step(&mut self, out: &mut Vec<i16>) {
        let power = self.next.iter().map(|s| s * s).sum::<f32>() / BLOCK as f32;
        let peak = self.next.iter().fold(0f32, |peak, s| peak.max(s.abs()));
        // 1 dB up in a second.
        self.floor = power.min(self.floor * 1.0023).max(FLOOR);
        if power > self.speech {
            // One knock counts for little.
            self.speech += (power.min(16. * self.speech) - self.speech) * 0.02;
        } else if power > 16. * self.floor {
            self.speech += (power - self.speech) * 0.004;
        }
        let bears = CEILING / peak.max(1e-6);
        let wanted = (SPEECH / self.speech.sqrt()).clamp(0.2, MOST);
        // At most 12 dB up in a second.
        let to = wanted.min(self.gain * 1.014).min(self.bears).min(bears);
        self.send(to, out);
        self.bears = bears;
        std::mem::swap(&mut self.held, &mut self.next);
        self.next.clear();
    }

    fn send(&mut self, to: f32, out: &mut Vec<i16>) {
        let by = (to - self.gain) / BLOCK as f32;
        for sample in self.held.drain(..) {
            self.gain += by;
            out.push((sample * self.gain * 32767.) as i16);
        }
        self.gain = to;
    }

    /// What is still held, when nothing follows.
    fn rest(&mut self, out: &mut Vec<i16>) {
        let to = self.gain;
        self.send(to, out);
        for sample in self.next.drain(..) {
            out.push((sample.clamp(-CEILING / to, CEILING / to) * to * 32767.) as i16);
        }
        self.bears = f32::MAX;
    }
}

/// From 0 at -54 dB of full scale to 1 at -6.
fn loudness(samples: &[i16]) -> f32 {
    let sum: f32 = samples
        .iter()
        .map(|&s| (f32::from(s) / 32768.).powi(2))
        .sum();
    let db = 10. * (sum / samples.len().max(1) as f32).max(1e-10).log10();
    ((db + 54.) / 48.).clamp(0., 1.)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Memo {
    pub path: PathBuf,
    pub name: String,
    pub ms: u64,
    bytes: u64,
    /// Its header tells another length than the file has: the power went.
    torn: bool,
}

/// Our own recordings in `folder`, the newest first (their names are dates).
pub fn list(folder: &Path) -> Vec<Memo> {
    let mut memos: Vec<Memo> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| look(&entry.path()))
        .collect();
    memos.sort_by(|a, b| b.name.cmp(&a.name));
    memos
}

fn look(path: &Path) -> Option<Memo> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".wav").filter(|s| !s.starts_with('.'))?;
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok().filter(fs::Metadata::is_file)?;
    let mut head = [0; HEADER as usize];
    file.read_exact(&mut head).ok()?;
    let bytes = (meta.len() - HEADER) & !1;
    let told = u64::from(u32::from_le_bytes([head[40], head[41], head[42], head[43]]));
    // Everything but the two lengths is as we write it.
    let ours = header(told);
    if head[..4] != ours[..4] || head[8..40] != ours[8..40] {
        return None;
    }
    Some(Memo {
        path: path.to_owned(),
        name: stem.to_owned(),
        ms: bytes * 1000 / BYTES_PER_SECOND,
        bytes,
        torn: head != header(bytes),
    })
}

/// Whether one of them needs `mend`.
pub fn torn(memos: &[Memo]) -> bool {
    memos.iter().any(|memo| memo.torn)
}

/// A recording the power cut off gets its right length, so that a computer plays all of it.
pub fn mend(memos: &mut [Memo]) {
    for memo in memos.iter_mut().filter(|memo| memo.torn) {
        let file = OpenOptions::new().write(true).open(&memo.path);
        memo.torn = file
            .and_then(|mut file| save(&mut file, memo.bytes))
            .is_err();
    }
}

/// Minutes that still fit; none below the least room.
pub fn room(folder: &Path) -> Option<u64> {
    // The folder may not be there yet.
    let place = folder.ancestors().find(|place| place.is_dir())?;
    let free = free_bytes(place).ok()?.checked_sub(LEAST_ROOM)?;
    Some(free / (BYTES_PER_SECOND * 60))
}

/// `count` levels over the whole memo, from a few looks into it.
pub fn outline(path: &Path, count: usize) -> io::Result<Vec<f32>> {
    const LOOKS: u64 = 8;
    let mut file = File::open(path)?;
    let samples = file.metadata()?.len().saturating_sub(HEADER) / 2;
    let part = (samples / count.max(1) as u64).max(1);
    let mut bytes = vec![0; 2 * (part / LOOKS).clamp(1, 256) as usize];
    (0..count as u64)
        .map(|bar| {
            let mut top: f32 = 0.;
            for n in 0..LOOKS {
                file.seek(SeekFrom::Start(
                    HEADER + 2 * (bar * part + n * part / LOOKS),
                ))?;
                let got = file.read(&mut bytes)?;
                let sound: Vec<i16> = bytes[..got & !1]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|s| i16::from_le_bytes(*s))
                    .collect();
                if !sound.is_empty() {
                    top = top.max(loudness(&sound));
                }
            }
            Ok(top)
        })
        .collect()
}

/// A memo's samples from `at` on; an empty answer is its end.
pub struct Reader {
    file: File,
    pub samples: u64,
}
impl Reader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let samples = file.metadata()?.len().saturating_sub(HEADER) / 2;
        Ok(Self { file, samples })
    }
    pub fn read(&mut self, at: u64, count: usize) -> io::Result<Vec<i16>> {
        self.file.seek(SeekFrom::Start(HEADER + at * 2))?;
        let mut bytes = Vec::with_capacity(count * 2);
        (&mut self.file)
            .take(count as u64 * 2)
            .read_to_end(&mut bytes)?;
        let samples = bytes.as_chunks::<2>().0;
        Ok(samples.iter().map(|s| i16::from_le_bytes(*s)).collect())
    }
}

#[cfg(test)]
#[path = "memos_tests.rs"]
mod tests;
