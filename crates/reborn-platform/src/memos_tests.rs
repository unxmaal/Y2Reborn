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
            let turn = i as f32 / 48_000. * hz * 2. * std::f32::consts::PI;
            let left = (turn.sin() * level * 32767.) as i16;
            let [a, b] = left.to_le_bytes();
            [a, b, 0xff, 0x7f]
        })
        .collect()
}
fn through(raw: &[u8]) -> Vec<i16> {
    let mut sieve = Sieve::default();
    raw.as_chunks::<4>()
        .0
        .iter()
        .filter_map(|f| sieve.take(i16::from_le_bytes([f[0], f[1]])))
        .collect()
}
fn rms_db(samples: &[i16]) -> f32 {
    let sum: f32 = samples
        .iter()
        .map(|&s| (f32::from(s) / 32768.).powi(2))
        .sum();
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
    let at = |hz| rms_db(&through(&sine(hz, quiet, 1.))[4000..]);
    let expected = 20. * (quiet * GAIN / 2f32.sqrt()).log10();
    for hz in [200., 1000., 4000., 6000.] {
        assert!((at(hz) - expected).abs() < 1.5, "{hz}: {}", at(hz));
    }
    // 9 kHz would come back as 7, 15 as 1.
    for hz in [9500., 12_000., 15_000., 20_000.] {
        assert!(at(hz) < expected - 45., "{hz}: {}", at(hz));
    }
    assert!(at(5.) < expected - 15.);
    let one = through(&sine(1000., quiet, 1.));
    assert_eq!(one.len(), 16_000);
    // The loudest is bent, never wrapped around.
    let loud = through(&sine(300., 1., 1.));
    assert!(loud.iter().any(|&s| s > 32_000) && loud.iter().any(|&s| s < -32_000));
    let step = loud[4000..]
        .windows(2)
        .map(|w| (i32::from(w[1]) - i32::from(w[0])).abs());
    assert!(step.max().unwrap() < 40_000);
    let bent = through(&sine(300., 0.12, 1.));
    assert!(bent[4000..].iter().all(|&s| s.unsigned_abs() < 32_000));
}

#[test]
fn a_recording_becomes_a_wav_a_computer_reads() {
    let dir = dir("wav");
    fs::write(dir.0.join("sound"), sine(440., 0.05, 3.)).unwrap();
    let sound = dir.0.join("sound");
    let source = source(&dir, &format!("cat '{}'; exec sleep 60", sound.display()));
    let folder = dir.0.join(FOLDER);
    let memo = Recorder::start(source.clone(), &folder, "2026-12-30 14.03.22").unwrap();
    wait(|| memo.ms() == 3000);
    let levels = memo.levels();
    assert_eq!(levels.len(), 30);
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
        "echo $$ > '{}'; echo x >> '{}'; exec cat /dev/zero",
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
    let script = "head -c 96000 /dev/zero";
    let memo = Recorder::start(source(&dir, script), &folder, "c").unwrap();
    wait(|| memo.ms() >= 2000);
    assert_eq!(memo.end(), None);
}

#[test]
fn a_full_storage_ends_it_and_the_memo_is_whole() {
    let dir = dir("full");
    let mut source = source(&dir, "exec cat /dev/zero");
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
    let memo = Recorder::start(source(&dir, "exec cat /dev/zero"), &folder, "a").unwrap();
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
