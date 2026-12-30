use super::*;
use reborn_core::PcmFormat;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Default)]
struct Out {
    heard: Arc<Mutex<Vec<i16>>>,
    refuses: bool,
}
impl AudioSink for Out {
    fn parameters(&self) -> reborn_audio::Parameters {
        reborn_audio::Parameters {
            rate: 44_100,
            period: 512,
            buffer: 4096,
            format: PcmFormat::S16LE,
            channels: 2,
            hardware_mixer_gain_db: None,
            device: "test".into(),
            fallback: false,
            fallback_reason: String::new(),
            hp_level_live: None,
            level_raised: false,
        }
    }
    fn write(&mut self, pcm: &[u8]) -> Result<usize, String> {
        if self.refuses {
            return Ok(0);
        }
        // It takes less than it is given, as a full device does.
        let frames = (pcm.len() / 4).min(300);
        let mut heard = self.heard.lock().unwrap();
        for frame in pcm[..frames * 4].as_chunks::<4>().0 {
            assert_eq!(frame[..2], frame[2..], "both sides alike");
            heard.push(i16::from_le_bytes([frame[0], frame[1]]));
        }
        Ok(frames)
    }
    fn discard(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn delay(&self) -> u64 {
        0
    }
}

struct File(PathBuf);
impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
/// A memo that rises by one each sample.
fn memo(name: &str, samples: u16) -> (File, Reader) {
    let path = std::env::temp_dir().join(format!("reborn-clip-{}-{name}", std::process::id()));
    let mut bytes = vec![0; 44];
    (0..samples).for_each(|s| bytes.extend((s as i16).to_le_bytes()));
    std::fs::write(&path, bytes).unwrap();
    let reader = Reader::open(&path).unwrap();
    (File(path), reader)
}

#[test]
fn a_memo_plays_whole_and_at_its_speed() {
    let (_file, reader) = memo("whole", 16_000);
    let (shared, heard) = (Shared::default(), Arc::default());
    let mut out = Out {
        heard: Arc::clone(&heard),
        refuses: false,
    };
    play(&mut out, reader, &AtomicU8::new(100), &shared).unwrap();
    let heard = heard.lock().unwrap();
    assert!((44_090..=44_110).contains(&heard.len()), "{}", heard.len());
    // No jump and no gap over the pieces: one second is one second.
    for (i, pair) in heard.windows(2).enumerate().take(44_000) {
        assert!((0..=1).contains(&(pair[1] - pair[0])), "{i}: {pair:?}");
    }
    assert!((heard[22_050] - 8_000).abs() <= 2);
    assert_eq!(shared.at.load(Ordering::Relaxed), 16_000);
}

#[test]
fn it_waits_while_paused_goes_where_it_is_sent_and_stops_at_once() {
    let (_file, reader) = memo("moves", 30_000);
    let shared = Arc::new(Shared::default());
    shared.paused.store(true, Ordering::Release);
    let heard: Arc<Mutex<Vec<i16>>> = Arc::default();
    let mut out = Out {
        heard: heard.clone(),
        refuses: false,
    };
    let inner = shared.clone();
    let thread = thread::spawn(move || play(&mut out, reader, &AtomicU8::new(100), &inner));
    thread::sleep(Duration::from_millis(60));
    assert!(heard.lock().unwrap().is_empty());
    let clip = Clip {
        shared: shared.clone(),
        thread: None,
    };
    clip.seek(1_500);
    assert_eq!(clip.ms(), 1_500);
    clip.pause(false);
    let until = Instant::now() + Duration::from_secs(5);
    while heard.lock().unwrap().is_empty() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(2));
    }
    assert!((heard.lock().unwrap()[0] - 24_000).abs() <= 1);
    clip.stop();
    assert_eq!(thread.join().unwrap(), Ok(()));
}

#[test]
fn an_output_that_takes_nothing_is_given_up() {
    let (_file, reader) = memo("stuck", 100);
    let mut out = Out {
        refuses: true,
        ..Out::default()
    };
    assert!(play(&mut out, reader, &AtomicU8::new(100), &Shared::default()).is_err());
}
