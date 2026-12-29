//! Photos that crash, hang or bloat the decoder, through a real child process.
use super::*;
use std::fs;

/// Runs this test binary as the helper: its stderr is the pipe (libtest prints to stdout).
const HELPER: &str = "REBORN_TEST_PHOTO=$2 REBORN_TEST_PARENT=$3 exec \"$1\" --exact \
    photo_helper::tests::helper_child --nocapture 2>&1 >/dev/null";
const SCREEN: PhotoSize = PhotoSize::Within(480, 360);

#[test]
fn helper_child() {
    let (Ok(memory), Ok(parent)) = (
        std::env::var("REBORN_TEST_PHOTO"),
        std::env::var("REBORN_TEST_PARENT"),
    ) else {
        return;
    };
    std::panic::set_hook(Box::new(|_| {}));
    let memory = memory.parse::<u32>().unwrap() << 20;
    let parent = parent.parse().unwrap();
    let _ = serve(parent, memory, io::stdin(), io::stderr(), faulty);
}
/// The decoder with faults, by file name.
fn faulty(path: &Path, size: PhotoSize) -> Result<Photo, PhotoError> {
    let say = |bytes: &[u8]| io::stderr().write_all(bytes).unwrap();
    match path.to_str().unwrap_or("") {
        "abort" => std::process::abort(),
        "hang" => loop {
            thread::sleep(LOOK);
        },
        "eat" => {
            let mut eaten = Vec::new();
            while eaten.len() < 1024 {
                let mut block: Vec<u8> = Vec::new();
                if block.try_reserve_exact(1 << 20).is_err() {
                    break;
                }
                eaten.push(std::hint::black_box(block));
            }
            // How many megabytes there were.
            Ok(Photo {
                width: eaten.len() as u32,
                height: 1,
                rgba: vec![0; eaten.len() * 4],
            })
        }
        "write" => {
            let _ = fs::write(std::env::temp_dir().join("photo-helper-wrote"), b"x");
            Err(PhotoError::NotAPhoto)
        }
        "huge" => {
            say(&[0xff; 64]);
            loop {
                thread::sleep(LOOK);
            }
        }
        "junk" => {
            say(b"\x04\0\0\0junk");
            loop {
                thread::sleep(LOOK);
            }
        }
        _ => read_photo(path, size),
    }
}

fn reader(memory: u32, limit: Duration) -> PhotoReader {
    let exe = std::env::current_exe().unwrap();
    let args = ["-c", HELPER, "sh"].map(OsString::from).into_iter();
    let args = args.chain([exe.into(), memory.to_string().into()]);
    PhotoReader::start_with("/bin/sh", args, limit)
}
fn fixture(name: &str) -> PathBuf {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    base.join("../../assets/fixtures/photos").join(name)
}
fn read(reader: &mut PhotoReader, name: &str) -> Result<Photo, PhotoError> {
    let fault = !name.contains('.');
    let path = if fault { name.into() } else { fixture(name) };
    reader.read(&path, SCREEN, &AtomicBool::new(false))
}
fn id(reader: &PhotoReader) -> Option<u32> {
    reader.helper.as_ref()?.child.as_ref().map(Child::id)
}

#[test]
fn a_photo_that_ends_or_holds_up_the_helper_costs_that_photo_only() {
    let mut photos = reader(128, Duration::from_secs(20));
    let good = read(&mut photos, "camera.jpg").unwrap();
    assert_eq!((good.width, good.height), (480, 320));
    let first = id(&photos).unwrap();
    // The same helper goes on, also after a photo it could not decode.
    assert_eq!(read(&mut photos, "gone.jpg"), Err(PhotoError::Unreadable));
    assert_eq!(read(&mut photos, "camera.jpg").as_ref(), Ok(&good));
    assert_eq!(id(&photos), Some(first));
    for (fault, error) in [
        ("abort", PhotoError::Damaged),
        ("huge", PhotoError::NoReader),
        ("junk", PhotoError::NoReader),
    ] {
        assert_eq!(read(&mut photos, fault), Err(error), "{fault}");
        assert_eq!(id(&photos), None, "{fault}");
        assert_eq!(
            read(&mut photos, "camera.jpg").as_ref(),
            Ok(&good),
            "{fault}"
        );
    }
    // It writes nothing, not even where the player may: the kernel ends it.
    assert_eq!(read(&mut photos, "write"), Err(PhotoError::Damaged));
    let wrote = fs::read(std::env::temp_dir().join("photo-helper-wrote"));
    assert!(wrote.is_ok_and(|b| b.is_empty()));
    photos.limit = Duration::from_millis(300);
    assert_eq!(read(&mut photos, "hang"), Err(PhotoError::Slow));
    assert_eq!(id(&photos), None);
}

#[test]
fn a_photo_nobody_wants_any_more_is_given_up() {
    let mut photos = reader(128, Duration::from_secs(60));
    read(&mut photos, "camera.jpg").unwrap();
    let started = Instant::now();
    let stop = AtomicBool::new(true);
    let hung = photos.read(Path::new("hang"), SCREEN, &stop);
    assert_eq!(hung, Err(PhotoError::Stopped));
    assert!(started.elapsed() < Duration::from_secs(30));
}

/// The kernel holds the limit, whatever the decoder believes it needs.
#[test]
fn the_helpers_memory_is_capped_and_the_next_photo_still_opens() {
    let mut photos = reader(48, Duration::from_secs(20));
    let had = read(&mut photos, "eat").unwrap().width;
    assert!((8..48).contains(&had), "{had} MB");
    // 2400 x 2000 progressive without halved colours keeps 29 MB of coefficients.
    let large = read(&mut photos, "large-progressive.jpg").unwrap();
    assert_eq!((large.width, large.height), (432, 360));
    let mut photos = reader(24, Duration::from_secs(20));
    let refused = read(&mut photos, "large-progressive.jpg");
    assert_eq!(refused, Err(PhotoError::TooLarge));
    assert!(read(&mut photos, "camera.jpg").is_ok());
}

#[test]
fn the_helper_ends_with_its_reader() {
    let mut photos = reader(128, Duration::from_secs(20));
    read(&mut photos, "camera.jpg").unwrap();
    let process = Path::new("/proc").join(id(&photos).unwrap().to_string());
    assert!(process.exists());
    drop(photos);
    assert!(!process.exists());
}

#[test]
fn without_a_helper_there_is_no_photo_and_no_wait() {
    for exe in ["/nowhere/reborn", "/bin/true"] {
        let mut photos = PhotoReader::of(exe);
        assert_eq!(read(&mut photos, "camera.jpg"), Err(PhotoError::NoReader));
    }
    let long = "a".repeat(MAX_REQUEST as usize);
    let mut photos = PhotoReader::of("/nowhere");
    assert_eq!(read(&mut photos, &long), Err(PhotoError::Unreadable));
    let big = photos.read(
        Path::new("a"),
        PhotoSize::Square(513),
        &AtomicBool::new(false),
    );
    assert_eq!(big, Err(PhotoError::NoReader));
}
