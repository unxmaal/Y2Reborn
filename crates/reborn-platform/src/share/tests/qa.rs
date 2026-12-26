//! Hostile owners, neighbours and networks.
use super::*;

static OPEN: AtomicBool = AtomicBool::new(false);
/// The platform's contract: one holder name, so any release ends it.
fn one_holder(open: bool) -> Result<(), String> {
    OPEN.store(open, Ordering::SeqCst);
    Ok(())
}

fn at(root: PathBuf, window: fn(bool) -> Result<(), String>) -> (Share, Client) {
    let storage = Storage {
        key: "internal",
        name: "Internal Storage",
        root,
        guarded: true,
    };
    let share = Share::start_with(vec![storage], 0, window).unwrap();
    let port = share.address.rsplit(':').next().unwrap().parse().unwrap();
    let mut client = Client {
        port,
        cookie: String::new(),
    };
    entered(&share, &mut client);
    (share, client)
}

fn put(client: &Client, name: &str, length: usize, first: &[u8]) -> TcpStream {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap();
    let head = format!(
        "PUT /api/file?root=internal&path=/{name} HTTP/1.1\r\nCookie: {}\r\nContent-Length: {length}\r\n\r\n",
        client.cookie
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(first).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    stream
}

fn answer(mut stream: TcpStream) -> String {
    let mut text = vec![];
    let _ = stream.read_to_end(&mut text);
    String::from_utf8_lossy(&text)
        .lines()
        .next()
        .unwrap_or("no answer")
        .to_owned()
}

fn resident() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmRSS")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[test]
fn a_header_line_without_an_end_is_not_kept_in_memory() {
    let (_share, client, root) = started("endless", false);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap();
    let before = resident();
    let block = vec![b'a'; 1 << 20];
    let sent = (0..96)
        .take_while(|_| stream.write_all(&block).is_ok())
        .count();
    std::thread::sleep(Duration::from_millis(300));
    let grown = resident().saturating_sub(before) / 1024;
    fs::remove_dir_all(root).unwrap();
    assert!(
        sent < 32,
        "a stranger sent {sent} MB of one line; memory grew {grown} MB"
    );
}

#[test]
fn eight_silent_strangers_do_not_shut_the_owner_out() {
    let (share, mut client, root) = started("silent", false);
    entered(&share, &mut client);
    let silent: Vec<_> = (0..CONNECTIONS)
        .map(|_| TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap())
        .collect();
    std::thread::sleep(Duration::from_secs(1));
    let began = Instant::now();
    let mut tries = vec![];
    while began.elapsed() < Duration::from_secs(5) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap();
        let _ = stream.write_all(b"GET / HTTP/1.1\r\n\r\n");
        tries.push(answer(stream));
        std::thread::sleep(Duration::from_millis(500));
    }
    drop(silent);
    fs::remove_dir_all(root).unwrap();
    assert!(tries.iter().any(|t| t.contains("200")), "{tries:?}");
}

#[test]
fn a_refused_big_file_is_answered_before_the_connection_ends() {
    let (share, mut client, root) = started("big", false);
    entered(&share, &mut client);
    fs::write(root.join("book.m4b"), b"old").unwrap();
    let size = 90 << 20;
    let mut stream = put(&client, "book.m4b", size, b"");
    let block = vec![0u8; 1 << 20];
    let mut failed = None;
    for sent in 0..90 {
        if let Err(error) = stream.write_all(&block) {
            failed = Some((sent, error.to_string()));
            break;
        }
    }
    let got = answer(stream);
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        failed, None,
        "(MB sent, error); the answer read after it: {got}"
    );
}

#[test]
fn a_retry_survives_the_end_of_the_stalled_first_try() {
    let (share, mut client, root) = started("retry", false);
    entered(&share, &mut client);
    let song = vec![7u8; 200_000];
    // Wi-Fi drops: the first try hangs until the read times out (shortened here to a hang-up).
    let stalled = put(&client, "song.mp3", song.len(), &song[..100_000]);
    let mut retry = put(&client, "song.mp3", song.len(), &song[..100_000]);
    drop(stalled);
    std::thread::sleep(Duration::from_millis(400));
    retry.write_all(&song[100_000..]).unwrap();
    retry.shutdown(std::net::Shutdown::Write).unwrap();
    let got = answer(retry);
    let there = root.join("song.mp3").exists();
    fs::remove_dir_all(root).unwrap();
    assert!(
        got.contains("200") && there,
        "retry: {got}; song there: {there}"
    );
}

#[test]
fn a_received_song_is_not_changed_by_another_upload_of_its_name() {
    let (share, mut client, root) = started("two", false);
    entered(&share, &mut client);
    let mut first = put(&client, "01.mp3", 200_000, &[b'A'; 100_000]);
    let second = put(&client, "01.mp3", 200_000, &[b'B'; 200_000]);
    let got = answer(second);
    first.write_all(&[b'A'; 100_000]).unwrap();
    first.shutdown(std::net::Shutdown::Write).unwrap();
    let other = answer(first);
    let kept = fs::read(root.join("01.mp3")).unwrap();
    let mixed = kept.iter().filter(|b| **b == b'A').count();
    fs::remove_dir_all(root).unwrap();
    assert!(
        mixed == 0 || mixed == kept.len(),
        "second: {got}, first: {other}; {mixed} of {} bytes are the other song's",
        kept.len()
    );
}

#[test]
fn a_name_the_card_can_hold_can_be_uploaded() {
    let (share, mut client, root) = started("long", false);
    entered(&share, &mut client);
    let name = format!("{}.mp3", "あ".repeat(83));
    assert!(files::name_ok(&name));
    fs::write(root.join(&name), b"x").unwrap();
    fs::remove_file(root.join(&name)).unwrap();
    let encoded: String = name.bytes().map(|b| format!("%{b:02X}")).collect();
    let target = format!("/api/file?root=internal&path=/{encoded}");
    let (status, _, body) = client.call("PUT", &target, b"music");
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        status,
        200,
        "{}: {}",
        name.len(),
        String::from_utf8_lossy(&body)
    );
}

#[test]
fn every_visible_name_on_the_card_is_listed() {
    let (share, mut client, root) = started("names", false);
    entered(&share, &mut client);
    let names = [" Intro.mp3", "Live ", "AC\\DC.mp3", "a\nb.mp3"];
    for name in names {
        fs::write(root.join(name), b"x").unwrap();
    }
    let (_, _, body) = client.call("GET", "/api/list?root=internal&path=/", b"");
    let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let entries = list["entries"].as_array().unwrap();
    let missing: Vec<_> = names
        .iter()
        .filter(|n| !entries.iter().any(|e| e["name"] == **n))
        .collect();
    fs::remove_dir_all(root).unwrap();
    assert!(
        missing.is_empty(),
        "on the card but not on the page: {missing:?}"
    );
}

#[test]
fn a_small_change_leaves_the_write_window_of_a_running_upload_open() {
    let root = std::env::temp_dir().join(format!("share-window-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let (share, client) = at(root.clone(), one_holder);
    let upload = put(&client, "long.flac", 1000, &[0; 10]);
    assert!(share.busy() && OPEN.load(Ordering::SeqCst));
    assert_eq!(
        client.status("POST", "/api/folder?root=internal&path=/New"),
        200
    );
    std::thread::sleep(Duration::from_millis(200));
    let (busy, open) = (share.busy(), OPEN.load(Ordering::SeqCst));
    drop(upload);
    fs::remove_dir_all(root).unwrap();
    assert!(busy && open, "upload running: {busy}, window open: {open}");
}

#[test]
fn stopping_ends_a_running_upload() {
    let (share, mut client, root) = started("stop", false);
    entered(&share, &mut client);
    let mut upload = put(&client, "late.mp3", 200_000, &[1; 100_000]);
    // What share_stop reads to decide on a scan.
    let changes = share.changes();
    drop(share);
    std::thread::sleep(Duration::from_secs(2));
    let _ = upload.write_all(&[1; 100_000]);
    let got = answer(upload);
    let there = root.join("late.mp3").exists();
    fs::remove_dir_all(root).unwrap();
    assert!(
        !there,
        "2 s after the stop: {got}, file there: {there}, changes seen at the stop: {changes}"
    );
}

/// A folder on a small FAT card, which CI mounts and names in `REBORN_TEST_CARD`; one test at a time.
fn small_card(test: &str) -> Option<(std::sync::MutexGuard<'static, ()>, PathBuf)> {
    static CARD: Mutex<()> = Mutex::new(());
    let Some(card) = std::env::var_os("REBORN_TEST_CARD").map(PathBuf::from) else {
        assert!(
            std::env::var_os("REBORN_ALL_TESTS").is_none(),
            "REBORN_TEST_CARD names no card"
        );
        eprintln!("{test}: not run, REBORN_TEST_CARD names no card");
        return None;
    };
    let alone = CARD.lock().unwrap_or_else(|e| e.into_inner());
    let root = card.join(test);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    assert!(files::space(&root).1 < 100 << 20, "a card of about 64 MB");
    Some((alone, root))
}

#[test]
fn a_case_only_rename_is_not_a_taken_name() {
    let Some((_alone, root)) = small_card("rename") else {
        return;
    };
    fs::write(root.join("Song.mp3"), b"song").unwrap();
    assert!(root.join("song.MP3").exists(), "the card ignores case");
    let (_share, client) = at(root.clone(), window);
    let (status, _, body) = client.call(
        "POST",
        "/api/rename?root=internal&path=/Song.mp3&to=song.mp3",
        b"",
    );
    let names: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_eq!(names, ["song.mp3"]);
}

#[test]
fn a_card_that_fills_up_is_told_at_once() {
    let Some((_alone, root)) = small_card("full") else {
        return;
    };
    let (_share, client) = at(root.clone(), window);
    let size = 40 << 20;
    let mut upload = put(&client, "a.flac", size, &[1; 1000]);
    fs::write(root.join("other"), vec![1u8; 40 << 20]).unwrap();
    upload.write_all(&vec![1u8; size - 1000]).unwrap();
    let began = Instant::now();
    let got = answer(upload);
    let waited = began.elapsed().as_secs();
    let names: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    fs::remove_dir_all(root).unwrap();
    assert!(got.contains("507"), "{got}");
    assert_eq!(names, ["other"], "nothing of the song is left");
    assert!(waited < 5, "{got} only after {waited} s");
}

#[test]
fn a_full_card_takes_the_copies_before_a_save_fails() {
    let Some((_alone, root)) = small_card("copies") else {
        return;
    };
    let path = root.join("state/list.json");
    let list = |n: u8| vec![n; 3 << 20];
    let save = |n| reborn_core::copies::save(&path, &list(n), |_| Some(true));
    let copies = || fs::read_dir(root.join("state/copies")).unwrap().count();
    save(1).unwrap();
    assert_eq!(copies(), 1);
    // Nothing is left but what the copy takes.
    let mut other = fs::File::create(root.join("other")).unwrap();
    while other.write_all(&[1; 4096]).is_ok() {}
    drop(other);
    save(2).unwrap();
    let saved = fs::read(&path).unwrap();
    let left = copies();
    save(3).unwrap();
    let after = (fs::read(&path).unwrap() == list(3), copies());
    fs::remove_dir_all(root).unwrap();
    assert!(saved == list(2), "saved on a full card");
    assert_eq!((left, after), (0, (true, 0)), "and no copy takes its room");
}

// What held up.

#[test]
fn a_broken_replacement_keeps_the_good_song() {
    let (share, mut client, root) = started("cut", false);
    entered(&share, &mut client);
    fs::write(root.join("a.mp3"), b"good").unwrap();
    let cut = put(&client, "a.mp3&replace=1", 1000, b"half");
    drop(cut);
    std::thread::sleep(Duration::from_millis(400));
    let names: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(fs::read(root.join("a.mp3")).unwrap(), b"good");
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(share.received(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn odd_requests_are_refused_and_leave_nothing_open() {
    let (share, mut client, root) = started("odd", false);
    entered(&share, &mut client);
    fs::write(root.join("a\r\nX-Bad: 1\".mp3"), b"x").unwrap();
    let (status, head, _) = client.call(
        "GET",
        "/api/file?root=internal&path=/a%0D%0AX-Bad:%201%22.mp3",
        b"",
    );
    assert!(status == 200 && !head.contains("\nX-Bad"), "{head}");
    for (target, want) in [
        ("%2e%2e%2fetc", 403),
        ("a%00b", 403),
        ("Albums%2F..%2F..%2Fetc%2Fpasswd", 403),
        ("//etc/passwd", 404),
    ] {
        let target = format!("/api/file?root=internal&path={target}");
        assert_eq!(client.status("GET", &target), want, "{target}");
    }
    for method in ["HEAD", "OPTIONS", "BREW"] {
        assert_eq!(
            client.status(method, "/api/file?root=internal&path=/Albums"),
            404
        );
    }
    let files = || fs::read_dir("/proc/self/fd").unwrap().count();
    let before = files();
    for request in [
        "GET / HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
        "PUT /api/file HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
        "\r\n\r\n",
        "GET / HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\n\r\n",
    ] {
        for _ in 0..50 {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            assert_ne!(answer(stream), "no answer", "{request}");
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    // Other tests share the process: a leak would be about 200.
    assert!(files() < before + 60, "{before} then {}", files());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_big_file_is_refused_before_it_is_sent() {
    let (share, mut client, root) = started("check", false);
    entered(&share, &mut client);
    fs::write(root.join("a.flac"), b"old").unwrap();
    let ask = |path: &str, size: u64| {
        client.status(
            "POST",
            &format!("/api/check?root=internal&path={path}&size={size}"),
        )
    };
    assert_eq!(ask("/a.flac", 5), 409);
    assert_eq!(ask("/New/Folder/b.flac", 5), 200);
    assert!(!root.join("New").exists(), "a question makes no folder");
    assert_eq!(ask("/b.flac", 1 << 60), 507);
    assert_eq!(ask("/.b", 5), 403);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_slow_head_gives_up_its_place() {
    let (_share, client, root) = started("drip", false);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap();
    let began = Instant::now();
    while stream.write_all(b"a").is_ok() && began.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(200));
    }
    fs::remove_dir_all(root).unwrap();
    assert!(
        began.elapsed() < Duration::from_secs(7),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn an_upload_without_a_length_is_no_empty_song() {
    let (share, mut client, root) = started("nolength", false);
    entered(&share, &mut client);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap();
    let head = format!(
        "PUT /api/file?root=internal&path=/a.mp3 HTTP/1.1\r\nCookie: {}\r\n\r\n",
        client.cookie
    );
    stream.write_all(head.as_bytes()).unwrap();
    let got = answer(stream);
    let there = root.join("a.mp3").exists();
    fs::remove_dir_all(root).unwrap();
    assert!(got.contains("403") && !there, "{got}, file there: {there}");
}

#[test]
fn a_name_from_the_card_can_be_renamed_and_deleted() {
    let (share, mut client, root) = started("own", false);
    entered(&share, &mut client);
    fs::write(root.join(" Intro.mp3"), b"x").unwrap();
    fs::write(root.join("AC\\DC.mp3"), b"x").unwrap();
    let at = "root=internal&path=/%20Intro.mp3";
    assert_eq!(
        client.status("POST", &format!("/api/rename?{at}&to=Intro.mp3")),
        200
    );
    assert_eq!(
        client.status("POST", "/api/delete?root=internal&path=/AC%5CDC.mp3"),
        200
    );
    assert_eq!(
        client.status("POST", "/api/folder?root=internal&path=/%20New"),
        403
    );
    // A hard link is another name, not the same one in other letters.
    fs::hard_link(root.join("Intro.mp3"), root.join("Copy.mp3")).unwrap();
    assert_eq!(
        client.status(
            "POST",
            "/api/rename?root=internal&path=/Intro.mp3&to=Copy.mp3"
        ),
        409
    );
    fs::remove_dir_all(root).unwrap();
}

/// Sends two uploads of one name at the same moment and tells what each was answered.
fn together(client: &Client, name: &str, size: usize) -> Vec<(u8, String)> {
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let sent: Vec<_> = b"AB"
            .iter()
            .map(|&letter| {
                let start = &start;
                scope.spawn(move || {
                    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, client.port)).unwrap();
                    let head = format!(
                        "PUT /api/file?root=internal&path=/{name} HTTP/1.1\r\nCookie: {}\r\nContent-Length: {size}\r\n\r\n",
                        client.cookie
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(&vec![letter; size - 1]).unwrap();
                    start.wait();
                    stream.write_all(&[letter]).unwrap();
                    (letter, answer(stream))
                })
            })
            .collect();
        sent.into_iter().map(|s| s.join().unwrap()).collect()
    })
}

#[test]
fn of_two_uploads_of_one_name_only_one_is_told_it_worked() {
    let (share, mut client, root) = started("pair", false);
    entered(&share, &mut client);
    let mut wrong = vec![];
    for round in 0..150 {
        let name = format!("{round}.mp3");
        let got = together(&client, &name, 2000);
        let kept = fs::read(root.join(&name)).unwrap()[0];
        let told: Vec<u8> = got
            .iter()
            .filter(|(_, a)| a.contains("200"))
            .map(|(l, _)| *l)
            .collect();
        if told != [kept] {
            wrong.push(format!("{round}: {got:?}, kept {}", kept as char));
        }
    }
    let left = fs::read_dir(&root).unwrap().filter(|e| {
        e.as_ref()
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part")
    });
    let left = left.count();
    fs::remove_dir_all(root).unwrap();
    assert!(wrong.is_empty(), "{} of 150: {}", wrong.len(), wrong[0]);
    assert_eq!(left, 0, "part files");
}

#[test]
fn an_upload_does_not_write_through_a_link_that_waits_for_it() {
    let (share, mut client, root) = started("planted", false);
    entered(&share, &mut client);
    let outside = root.with_extension("outside");
    fs::write(&outside, b"mine").unwrap();
    for n in 0..2000 {
        let link = root.join(format!(".share-{n}.part"));
        std::os::unix::fs::symlink(&outside, link).unwrap();
    }
    let got = answer(put(&client, "new.mp3", 5, b"theirs"));
    let (kept, song) = (fs::read(&outside).unwrap(), root.join("new.mp3"));
    let plain = song.symlink_metadata().map(|m| m.is_file());
    fs::remove_file(&outside).unwrap();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(kept, b"mine", "{got}");
    assert!(got.contains("200") && plain.unwrap_or(false), "{got}");
}

/// A write window that takes its time, as the card's does.
fn slow_window(_: bool) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(500));
    Ok(())
}

#[test]
fn nothing_is_made_renamed_or_deleted_after_the_stop() {
    let root = std::env::temp_dir().join(format!("share-late-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    for name in ["old.mp3", "gone.mp3"] {
        fs::write(root.join(name), b"song").unwrap();
    }
    let (share, client) = at(root.clone(), slow_window);
    let client = &client;
    let answers: Vec<u16> = std::thread::scope(|scope| {
        let asked: Vec<_> = [
            "/api/folder?root=internal&path=/New",
            "/api/rename?root=internal&path=/old.mp3&to=new.mp3",
            "/api/delete?root=internal&path=/gone.mp3",
        ]
        .map(|path| scope.spawn(move || client.call("POST", path, b"").0))
        .into_iter()
        .collect();
        std::thread::sleep(Duration::from_millis(200));
        share.stop();
        asked.into_iter().map(|a| a.join().unwrap()).collect()
    });
    let mut names: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(names, ["gone.mp3", "old.mp3"], "answered {answers:?}");
    assert!(answers.iter().all(|a| *a != 200), "{answers:?}");
}

#[test]
fn a_big_delete_ends_with_the_stop() {
    let (share, mut client, root) = started("bigdelete", false);
    entered(&share, &mut client);
    let album = root.join("Album");
    fs::create_dir(&album).unwrap();
    for n in 0..20_000 {
        fs::write(album.join(format!("{n}")), b"").unwrap();
    }
    let count = || fs::read_dir(&album).map_or(0, |d| d.count());
    let (at_stop, waited) = std::thread::scope(|scope| {
        scope.spawn(|| client.call("POST", "/api/delete?root=internal&path=/Album", b""));
        while count() == 20_000 {
            std::thread::yield_now();
        }
        let began = Instant::now();
        share.stop();
        (count(), began.elapsed())
    });
    let later = count();
    fs::remove_dir_all(root).unwrap();
    assert!(at_stop > 0, "all gone before the stop: this shows nothing");
    assert_eq!(later, at_stop, "files went after the stop");
    assert!(
        waited < Duration::from_millis(300),
        "the stop took {waited:?}"
    );
}

#[test]
fn only_so_many_browsers_stay_let_in() {
    let (share, mut client, root) = started("sessions", false);
    entered(&share, &mut client);
    let first = client.cookie.clone();
    for _ in 0..SESSIONS {
        entered(&share, &mut client);
    }
    let kept = share.shared.sessions.lock().unwrap().len();
    let newest = client.status("GET", "/api/list");
    client.cookie = first;
    let oldest = client.status("GET", "/api/list");
    fs::remove_dir_all(root).unwrap();
    assert_eq!((kept, newest, oldest), (SESSIONS, 200, 401));
}

#[test]
fn a_refused_renewal_is_tried_again_soon() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    fn refusing(open: bool) -> Result<(), String> {
        let before = ASKED.fetch_add(usize::from(open), Ordering::SeqCst);
        if open && before == 1 {
            Err("busy".into())
        } else {
            Ok(())
        }
    }
    let (share, _client) = at(std::env::temp_dir(), refusing);
    let mut window = Window::open(&share.shared, &share.shared.storages[0]).unwrap();
    window.renew_at = Instant::now();
    window.renew();
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
    let wait = window.renew_at.saturating_duration_since(Instant::now());
    assert!(wait <= RENEW_AGAIN, "tried again only in {wait:?}");
    window.renew_at = Instant::now();
    window.renew();
    let wait = window.renew_at.saturating_duration_since(Instant::now());
    assert!(
        ASKED.load(Ordering::SeqCst) == 3 && wait > RENEW_AGAIN,
        "{wait:?}"
    );
}
