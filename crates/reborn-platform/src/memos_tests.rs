use super::*;
use std::os::unix::fs::PermissionsExt;
use std::time::Instant;

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn dir(name: &str) -> Dir {
    let path = std::env::temp_dir().join(format!("reborn-memos-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Dir(path)
}
/// A made-up arecord: `script` writes to its output.
fn source(dir: &Dir, script: &str) -> Source {
    let program = dir.0.join("arecord");
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    Source {
        program,
        device: "hw:0,3".into(),
        least_room: LEAST_ROOM,
    }
}
fn wait(mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "nothing came");
        std::thread::sleep(Duration::from_millis(10));
    }
}
/// `seconds` of a made-up sine on the left, full scale on the right.
fn sine(hz: f32, level: f32, seconds: f32) -> Vec<u8> {
    (0..(48_000. * seconds) as usize)
        .flat_map(|i| {
            let turn = (i as f32 + 0.5) / 48_000. * hz * 2. * std::f32::consts::PI;
            let left = (turn.sin() * level * 32767.) as i16;
            let [a, b] = left.to_le_bytes();
            [a, b, 0xff, 0x7f]
        })
        .collect()
}
fn sieved(raw: &[u8]) -> Vec<f32> {
    let mut sieve = Sieve::default();
    raw.as_chunks::<4>()
        .0
        .iter()
        .filter_map(|f| sieve.take(i16::from_le_bytes([f[0], f[1]])))
        .collect()
}
fn levelled(samples: impl IntoIterator<Item = f32>) -> Vec<i16> {
    let (mut leveller, mut out) = (Leveller::default(), Vec::new());
    samples
        .into_iter()
        .for_each(|sample| leveller.take(sample, &mut out));
    leveller.rest(&mut out);
    out
}
fn full(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|&s| f32::from(s) / 32768.).collect()
}
/// Made-up talking at 16 kHz: a third of a second of sound, a sixth of hiss.
fn talk(level: f32, hiss: f32, seconds: usize) -> impl Iterator<Item = f32> {
    let mut x = 1u32;
    (0..seconds * 16_000).map(move |i| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (x >> 16) as f32 / 32768. - 1.;
        let tone = (i as f32 * 0.09).sin() * 2f32.sqrt();
        noise * hiss * 3f32.sqrt() + if i % 8000 < 5333 { tone * level } else { 0. }
    })
}
fn db(level: f32) -> f32 {
    10f32.powf(level / 20.)
}
fn rms_db(samples: &[f32]) -> f32 {
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    10. * (sum / samples.len() as f32).max(1e-12).log10()
}

#[test]
fn the_microphone_is_found_by_its_name() {
    let dir = dir("device");
    let pcm = dir.0.join("pcm");
    assert_eq!(device(&pcm), None);
    let radio = "00-02: Y2 FM Capture snd-soc-dummy-dai-2 :  : capture 1\n";
    fs::write(&pcm, radio).unwrap();
    assert_eq!(device(&pcm), None);
    let mic = "00-03: Y2 Microphone snd-soc-dummy-dai-3 :  : capture 1\n";
    fs::write(&pcm, format!("{radio}{mic}")).unwrap();
    assert_eq!(device(&pcm).as_deref(), Some("hw:0,3"));
}

#[test]
fn the_sieve_keeps_speech_and_drops_what_would_fold_back() {
    let quiet = 0.01;
    let at = |hz| rms_db(&sieved(&sine(hz, quiet, 1.))[4000..]);
    let expected = 20. * (quiet / 2f32.sqrt()).log10();
    for hz in [250., 1000., 4000., 6000.] {
        assert!((at(hz) - expected).abs() < 1.5, "{hz}: {}", at(hz));
    }
    // 9 kHz would come back as 7, 15 as 1.
    for hz in [9500., 12_000., 15_000., 20_000.] {
        assert!(at(hz) < expected - 45., "{hz}: {}", at(hz));
    }
    assert!(at(5.) < expected - 30.);
    assert_eq!(sieved(&sine(1000., quiet, 1.)).len(), 16_000);
}

#[test]
fn speech_comes_out_as_loud_from_afar_as_from_near() {
    for level in [-46., -40., -30., -18., -10.] {
        let out = full(&levelled(talk(db(level), db(-64.), 12)));
        assert_eq!(out.len(), 12 * 16_000);
        let speech = rms_db(&out[11 * 16_000 + 1000..][..4000]);
        assert!((speech + 13.).abs() < 3., "{level}: {speech}");
    }
}

#[test]
fn a_long_pause_does_not_raise_the_hiss() {
    let quiet = talk(0., db(-64.), 60);
    let out = full(&levelled(talk(db(-30.), db(-64.), 10).chain(quiet)));
    // 17 dB up for the speech, and as much for the pause.
    let hiss = rms_db(&out[69 * 16_000..]);
    assert!((hiss + 47.).abs() < 2., "{hiss}");
    // Nobody ever speaks: not above the most.
    let out = full(&levelled(talk(0., db(-64.), 30)));
    assert!(rms_db(&out[29 * 16_000..]) < -33.);
}

#[test]
fn nothing_is_cut_in_a_loud_place_or_by_a_knock() {
    // Quiet speech, then at once the loudest the microphone gives.
    let loud = talk(db(-40.), db(-64.), 5).chain((0..80_000).map(|i| (i as f32 * 0.1).sin()));
    let out = full(&levelled(loud));
    assert!(out.iter().all(|s| s.abs() < 0.9));
    // A steady loud place ends at the same level, whole: a pure sine stays one.
    let end = &out[out.len() - 16_000..];
    assert!((rms_db(end) + 13.).abs() < 3., "{}", rms_db(end));
    let bent = end
        .windows(3)
        .map(|w| w[0] + w[2] - w[1] * 2. * 0.1f32.cos());
    assert!(bent.map(f32::abs).fold(0., f32::max) < 0.001);
    // One knock: the speech after it is soon back.
    let knock = (0..160).map(|i| 0.5 * (i as f32).sin());
    let talking = |seconds| talk(db(-40.), db(-64.), seconds);
    let out = full(&levelled(talking(5).chain(knock).chain(talking(3))));
    assert!(out.iter().all(|s| s.abs() < 0.9));
    let after = rms_db(&out[7 * 16_000 + 160 + 1000..][..4000]);
    assert!((after + 13.).abs() < 3., "{after}");
}

#[test]
fn a_recording_becomes_a_wav_a_computer_reads() {
    let dir = dir("wav");
    fs::write(dir.0.join("sound"), sine(440., 0.02, 3.)).unwrap();
    let sound = dir.0.join("sound");
    let source = source(&dir, &format!("cat '{}'; exec sleep 60", sound.display()));
    let folder = dir.0.join(FOLDER);
    let memo = Recorder::start(source.clone(), &folder, "2026-12-30 14.03.22").unwrap();
    // The last hundredth waits for what follows.
    wait(|| memo.ms() == 2990);
    let levels = memo.levels();
    assert_eq!(levels.len(), 29);
    assert!(
        levels[5..].iter().all(|l| (0.5..1.).contains(l)),
        "{levels:?}"
    );
    assert_eq!(memo.end(), None);
    let asked = Instant::now();
    memo.stop();
    wait(|| memo.end().is_some());
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert_eq!(memo.end(), Some(End::Asked));
    let bytes = fs::read(memo.path().unwrap()).unwrap();
    assert_eq!(bytes.len(), 44 + 96_000);
    assert_eq!(&bytes[..44], &header(96_000));
    assert_eq!(&bytes[4..8], &96_036u32.to_le_bytes());
    let found = list(&folder);
    assert_eq!(
        (found[0].name.as_str(), found[0].ms),
        ("2026-12-30 14.03.22", 3000)
    );
    assert!(!torn(&found));
    // A second one in the same second keeps the first.
    let again = Recorder::start(source, &folder, "2026-12-30 14.03.22").unwrap();
    wait(|| again.path().is_some());
    assert!(again.path().unwrap().ends_with("2026-12-30 14.03.22 2.wav"));
    drop(again);
    assert_eq!(list(&folder).len(), 2);
}

#[test]
fn paused_no_program_holds_the_microphone() {
    let dir = dir("pause");
    let pid = dir.0.join("pid");
    let starts = dir.0.join("starts");
    let script = format!(
        "echo $$ > '{}'; echo x >> '{}'; exec yes",
        pid.display(),
        starts.display()
    );
    let folder = dir.0.join(FOLDER);
    let memo = Recorder::start(source(&dir, &script), &folder, "a").unwrap();
    let alive = || {
        let id = fs::read_to_string(&pid).unwrap();
        Command::new("kill")
            .args(["-0", id.trim()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    wait(|| memo.ms() > 1000);
    assert!(alive());
    memo.pause(true);
    assert!(!alive() && memo.paused());
    std::thread::sleep(Duration::from_millis(300));
    let held = memo.ms();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((memo.ms(), memo.end()), (held, None));
    // What there is so far is safe while it waits.
    assert_eq!((list(&folder)[0].ms, torn(&list(&folder))), (held, false));
    memo.pause(false);
    wait(|| memo.ms() > held);
    assert!(alive());
    // Quickly on and off, before anything was heard: still no end.
    for _ in 0..8 {
        memo.pause(true);
        memo.pause(false);
    }
    let held = memo.ms();
    wait(|| memo.ms() > held);
    drop(memo);
    assert!(!alive());
}

#[test]
fn a_microphone_that_gives_nothing_ends_it_and_a_hiccup_does_not() {
    let dir = dir("silent");
    let folder = dir.0.join(FOLDER);
    let memo = Recorder::start(source(&dir, "exit 1"), &folder, "a").unwrap();
    wait(|| memo.end().is_some());
    assert_eq!((memo.end(), memo.ms()), (Some(End::Silent), 0));
    let missing = Source {
        program: dir.0.join("nothing"),
        device: String::new(),
        least_room: LEAST_ROOM,
    };
    let memo = Recorder::start(missing, &folder, "b").unwrap();
    wait(|| memo.end().is_some());
    assert_eq!(memo.end(), Some(End::Silent));
    // It ends each half second and is started again.
    let script = "yes | head -c 96000";
    let memo = Recorder::start(source(&dir, script), &folder, "c").unwrap();
    wait(|| memo.ms() >= 2000);
    assert_eq!(memo.end(), None);
}

#[test]
fn an_empty_start_of_the_ring_is_no_part_of_the_memo() {
    let dir = dir("ring");
    let folder = dir.0.join(FOLDER);
    fs::write(dir.0.join("sound"), sine(440., 0.02, 1.)).unwrap();
    let sound = dir.0.join("sound");
    // A third of a second of nothing, then a second of sound; a dead microphone counts after a second.
    for (empty, ms) in [(64_000, 990), (400_000, 2070)] {
        let script = format!(
            "head -c {empty} /dev/zero; cat '{}'; exec sleep 60",
            sound.display()
        );
        let memo = Recorder::start(source(&dir, &script), &folder, "a").unwrap();
        wait(|| memo.ms() >= ms / 2);
        std::thread::sleep(Duration::from_millis(200));
        assert!(memo.ms().abs_diff(ms) <= 100, "{empty}: {}", memo.ms());
    }
}

#[test]
fn a_full_storage_ends_it_and_the_memo_is_whole() {
    let dir = dir("full");
    let mut source = source(&dir, "exec yes");
    source.least_room = u64::MAX;
    let folder = dir.0.join(FOLDER);
    let recorder = Recorder::start(source, &folder, "Full").unwrap();
    wait(|| recorder.end().is_some());
    assert_eq!(recorder.end(), Some(End::Full));
    let memos = list(&folder);
    assert!(memos.len() == 1 && memos[0].ms >= 5_000 && !torn(&memos));
}

#[test]
fn after_a_power_cut_the_memo_up_to_then_is_whole() {
    let dir = dir("cut");
    let folder = dir.0.join(FOLDER);
    fs::create_dir_all(&folder).unwrap();
    let cut = |name: &str, told: u64, bytes: usize| {
        let mut file = header(told).to_vec();
        file.extend(vec![1; bytes]);
        fs::write(folder.join(name), file).unwrap();
    };
    cut("1.wav", 32_000, 40_001);
    cut("2.wav", 0, 32_000);
    cut("3.wav", 64_000, 64_000);
    // Not ours, or nothing in it yet: left alone.
    fs::write(folder.join("4.wav"), b"RIFF").unwrap();
    fs::write(folder.join("5.wav"), vec![0; 100]).unwrap();
    fs::write(folder.join("._1.wav"), header(0)).unwrap();
    let mut memos = list(&folder);
    let seen: Vec<_> = memos.iter().map(|m| (m.name.as_str(), m.ms)).collect();
    assert_eq!(seen, [("3", 2000), ("2", 1000), ("1", 1250)]);
    assert!(torn(&memos));
    mend(&mut memos);
    assert!(!torn(&memos) && !torn(&list(&folder)));
    let whole = fs::read(folder.join("1.wav")).unwrap();
    assert_eq!(&whole[..44], &header(40_000));
    assert!(whole[44..].iter().all(|&b| b == 1));
}

#[test]
fn every_five_seconds_the_file_is_readable_as_it_is() {
    let dir = dir("saved");
    let folder = dir.0.join(FOLDER);
    let memo = Recorder::start(source(&dir, "exec yes"), &folder, "a").unwrap();
    wait(|| memo.ms() > 12_000);
    let bytes = fs::read(memo.path().unwrap()).unwrap();
    let told = u64::from(u32::from_le_bytes(bytes[40..44].try_into().unwrap()));
    assert!(told >= SAVED_EVERY && told % 2 == 0);
}

#[test]
fn a_memo_is_read_back_and_drawn() {
    let dir = dir("read");
    let path = dir.0.join("a.wav");
    let mut file = header(64_000).to_vec();
    for i in 0..32_000 {
        let loud = if i < 16_000 { 0i16 } else { 12_000 };
        let sign = if i % 2 == 0 { 1 } else { -1 };
        file.extend((loud * sign).to_le_bytes());
    }
    fs::write(&path, file).unwrap();
    let mut reader = Reader::open(&path).unwrap();
    assert_eq!(reader.samples, 32_000);
    assert_eq!(reader.read(15_999, 3).unwrap(), [0, 12_000, -12_000]);
    assert_eq!(reader.read(31_999, 3).unwrap().len(), 1);
    assert!(reader.read(32_000, 3).unwrap().is_empty());
    let bars = outline(&path, 10).unwrap();
    assert!(bars[..5].iter().all(|&b| b == 0.) && bars[5..].iter().all(|&b| b > 0.8));
    fs::write(&path, header(0)).unwrap();
    assert_eq!(outline(&path, 4).unwrap(), [0.; 4]);
    assert!(room(&dir.0.join("not/there")).is_some());
}
#[test]
fn a_memo_is_its_owners_whatever_the_umask() {
    let dir = dir("modes");
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    // SAFETY: umask only swaps a number, and this is what tests run with anyway.
    unsafe { libc::umask(0o022) };
    let [fresh, open] = ["fresh", "open"].map(|name| dir.0.join(name));
    fs::create_dir(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    for folder in [fresh, open] {
        let (_file, path) = begin(&folder, "a").unwrap();
        assert_eq!(mode(&folder), 0o700, "{folder:?}");
        assert_eq!(mode(&path), 0o600, "{path:?}");
    }
}
