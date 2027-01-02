//! Podcast subscriptions with a feed server of the test's own.
use super::*;
use crate::podcasts::{Places, Podcasts, PODCASTS};
use reborn_core::books::Progress;
use reborn_core::platform::SdCard;
use reborn_core::subscriptions::{Download, Subscriptions};
use reborn_core::{MediaSource, PodcastRequest, Source, TypedAddress};
use reborn_platform::podcasts::{Failure, Net};
use reborn_platform::power::AwakeReason;
use std::io::{BufRead, BufReader};
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

#[path = "podcasts_auto_tests.rs"]
mod auto;

/// In every address the server gives, and in what it is asked for.
const SECRET: &str = "s3cretT0ken";

struct Served {
    port: u16,
    asked: Arc<Mutex<Vec<String>>>,
    /// Sound files stop in the middle while this is set.
    held: Arc<AtomicBool>,
}
impl Served {
    fn url(&self, show: &str) -> String {
        format!(
            "http://me:{SECRET}@feeds.test:{}/{show}?k={SECRET}",
            self.port
        )
    }
    fn count(&self, what: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|a| a.contains(what)).count()
    }
}
fn feed(port: u16, show: &str) -> String {
    let size = if show.starts_with("vast") {
        1_200_000_000u64
    } else {
        3_000_000
    };
    let item = |n: u32| {
        format!(
            "<item><title>{show} {n}</title><guid>{SECRET}-{show}-{n}</guid>
<pubDate>0{n} Dec 2026 07:00:00 GMT</pubDate><enclosure length=\"{size}\"
url=\"http://feeds.test:{port}/{show}{n}.mp3?k={SECRET}\"/></item>"
        )
    };
    let most = if show.starts_with("five") { 5 } else { 2 };
    let items: String = (1..=most).rev().map(item).collect();
    format!("<rss><channel><title>{show}</title>{items}</channel></rss>")
}
/// `/NAME` is a feed, `/NAME.mp3` a sound, `/page` a web page, `/gone` nothing.
fn serve() -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (asked, held) = (
        Arc::<Mutex<Vec<String>>>::default(),
        Arc::<AtomicBool>::default(),
    );
    let (seen, stop) = (asked.clone(), held.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = String::new();
            let mut lines = BufReader::new(stream.try_clone().unwrap());
            while lines.read_line(&mut request).unwrap() > 2 {}
            let path = request.split(' ').nth(1).unwrap_or("").to_owned();
            seen.lock().unwrap().push(path.clone());
            let name = path.split('?').next().unwrap_or("").trim_start_matches('/');
            let _ = match name {
                "gone" => write!(stream, "HTTP/1.1 404 No\r\nConnection: close\r\n\r\n"),
                _ => write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n"),
            };
            let body = match name {
                "gone" => String::new(),
                "page" => "<html>".into(),
                _ if name.starts_with("fivebig") && name.ends_with(".mp3") => {
                    format!("ID3 {}", "x".repeat(3_000_000))
                }
                _ if name.ends_with(".mp3") => format!("ID3 {name}"),
                _ => feed(port, name),
            };
            let _ = stream.write_all(body.as_bytes());
            while name.ends_with(".mp3") && stop.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    });
    Served { port, asked, held }
}
fn names(_: &str, _: u16) -> Result<Vec<IpAddr>, Failure> {
    Ok(vec![Ipv4Addr::LOCALHOST.into()])
}
fn online() -> wifi::Status {
    wifi::Status {
        ssid: "Home".into(),
        readiness: "Online".into(),
        ..Default::default()
    }
}
fn player(name: &str) -> (Player, Served) {
    let mut p = quiet_player(name);
    PODCASTS.with_borrow_mut(|s| {
        *s = Podcasts::default();
        s.places = Places {
            net: Net {
                look_up: names,
                at_home: |_| false,
                curl: None,
            },
            window: |_| Ok(()),
            clock: p.root.join("clock"),
            free: |_| Ok(50_000_000_000),
            lent: || false,
        }
    });
    fs::write(p.root.join("clock"), r#"{"tls_ready":true}"#).unwrap();
    p.rt.wifi_state = online();
    p.rt.model.platform.snapshot.storage.sd = SdCard::Absent;
    p.rt.model.library.scanning = false;
    (p, serve())
}
fn ask(p: &mut Player, request: PodcastRequest) {
    p.rt.effect(Effect::Podcast(request)).unwrap();
}
/// Tick until nothing is left to do.
fn settle(p: &mut Player) {
    let end = Instant::now() + Duration::from_secs(20);
    while p.rt.ui.podcasts.busy.is_some() {
        assert!(Instant::now() < end, "{:?}", p.rt.ui.podcasts);
        p.rt.podcasts_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn add(p: &mut Player, served: &Served, show: &str) {
    ask(p, PodcastRequest::Add(TypedAddress(served.url(show))));
    settle(p);
}
fn number(p: &Player, show: &str, title: &str) -> u32 {
    let shows = &p.rt.ui.podcasts.shows;
    let show = shows.iter().find(|s| s.key == show).unwrap();
    show.episodes
        .iter()
        .find(|e| e.title == title)
        .unwrap()
        .number
}
fn get(p: &mut Player, show: &str, title: &str) {
    let n = number(p, show, title);
    ask(p, PodcastRequest::Get(show.into(), n));
}
fn saved(p: &Player) -> Subscriptions {
    Subscriptions::read(&fs::read(p.root.join("state/podcasts.json")).unwrap()).unwrap()
}
fn files(p: &Player) -> Vec<String> {
    let mut found = Vec::new();
    for show in fs::read_dir(p.root.join("music/Podcasts"))
        .into_iter()
        .flatten()
    {
        for file in fs::read_dir(show.unwrap().path()).unwrap() {
            found.push(file.unwrap().file_name().into_string().unwrap());
        }
    }
    found.sort();
    found
}
fn open(p: &mut Player) {
    p.rt.model.screen = Screen::Home;
    p.rt.podcasts_tick();
    p.rt.model.screen = Screen::Audiobooks;
    p.rt.model.navigation.filter = "podcasts".into();
    p.rt.podcasts_tick();
}
fn needs_wifi(p: &Player) -> bool {
    let needs: Vec<_> = p.rt.parties.needs(Instant::now()).collect();
    needs.iter().any(|need| need.keep_wifi)
}

#[test]
fn a_subscribed_episode_is_downloaded_and_the_radio_let_go() {
    let (mut p, served) = player("pod-good");
    ask(&mut p, PodcastRequest::Add(TypedAddress(served.url("tea"))));
    assert!(needs_wifi(&p));
    settle(&mut p);
    assert!(
        !needs_wifi(&p),
        "nothing holds Wi-Fi or the player afterwards"
    );
    assert_eq!(p.rt.ui.notice, "1 podcast added");
    get(&mut p, "tea", "tea 2");
    settle(&mut p);
    assert!(!needs_wifi(&p));
    assert_eq!(files(&p).len(), 1);
    assert!(
        files(&p)[0].starts_with("2026-12-02 tea 2 "),
        "{:?}",
        files(&p)
    );
    assert!(
        p.rt.ui.notice.contains("deleted after a day"),
        "{}",
        p.rt.ui.notice
    );
    let state = saved(&p);
    assert_eq!((state.downloads().count(), state.told), (1, true));
    p.rt.podcasts_tick();
    assert!(p.rt.model.library.scanning, "the library learns of it");
    assert!(
        p.rt.ui.notice.contains("deleted after a day"),
        "still there"
    );
    get(&mut p, "tea", "tea 2");
    settle(&mut p);
    assert_eq!(served.count("tea2.mp3"), 1, "not twice");
}

#[test]
fn podcasts_asks_for_news_only_with_wifi_and_after_an_hour() {
    let (mut p, served) = player("pod-news");
    add(&mut p, &served, "tea");
    assert_eq!(served.count("/tea?"), 1);
    p.rt.wifi_state = wifi::Status::default();
    open(&mut p);
    assert!(
        p.rt.ui.podcasts.busy.is_none(),
        "no Wi-Fi: nothing, and no word"
    );
    p.rt.wifi_state = online();
    open(&mut p);
    settle(&mut p);
    assert_eq!(served.count("/tea?"), 2);
    open(&mut p);
    settle(&mut p);
    assert_eq!(served.count("/tea?"), 2, "within the hour");
    assert_eq!(served.count(".mp3"), 0, "nothing is downloaded by itself");
    ask(&mut p, PodcastRequest::Update);
    settle(&mut p);
    assert_eq!(served.count("/tea?"), 3);
    assert_eq!(p.rt.ui.notice, "No new episodes");
}

#[test]
fn a_list_adds_what_it_can_and_goes_only_when_asked() {
    let (mut p, served) = player("pod-list");
    let list = p.root.join("music/Podcasts/mine.txt");
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    let lines = ["tea", "gone", "page", "jam"]
        .map(|s| served.url(s))
        .join("\n");
    fs::write(&list, lines).unwrap();
    open(&mut p);
    assert_eq!(p.rt.ui.podcasts.lists, std::slice::from_ref(&list));
    ask(&mut p, PodcastRequest::Read(list.clone()));
    assert!(p
        .rt
        .model
        .navigation
        .filter
        .starts_with("podcasts:ask:list:"));
    settle(&mut p);
    assert_eq!(p.rt.ui.notice, "2 podcasts added, 2 podcasts didn't answer");
    assert_eq!(saved(&p).feeds.len(), 2);
    assert!(list.exists());
    ask(&mut p, PodcastRequest::DeleteList(list.clone()));
    settle(&mut p);
    assert!(!list.exists() && p.rt.ui.podcasts.lists.is_empty());
}

#[test]
fn an_address_that_is_none_is_told_and_not_kept() {
    let (mut p, served) = player("pod-bad");
    for (show, said) in [("gone", "isn't there"), ("page", "no podcast")] {
        add(&mut p, &served, show);
        assert!(p.rt.ui.notice.contains(said), "{}", p.rt.ui.notice);
    }
    p.rt.wifi_state = wifi::Status::default();
    add(&mut p, &served, "tea");
    assert_eq!(p.rt.ui.notice, "Connect to Wi-Fi first.");
    assert!(p.rt.ui.podcasts.shows.is_empty());
    assert!(!p.root.join("state/podcasts.json").exists());
}

#[test]
fn a_download_ends_with_the_owner_the_sleep_and_the_podcast() {
    let (mut p, served) = player("pod-stop");
    add(&mut p, &served, "tea");
    for how in ["again", "stop", "sleep", "remove"] {
        served.held.store(true, SeqCst);
        get(&mut p, "tea", "tea 1");
        get(&mut p, "tea", "tea 2");
        let end = Instant::now() + Duration::from_secs(20);
        while files(&p).is_empty() {
            assert!(Instant::now() < end, "{how}");
            p.rt.podcasts_tick();
        }
        match how {
            "again" => {
                get(&mut p, "tea", "tea 2");
                get(&mut p, "tea", "tea 1");
            }
            "stop" => ask(&mut p, PodcastRequest::Cancel),
            "sleep" => {
                p.rt.parties.begin(reborn_platform::party::For::Sleep);
            }
            _ => ask(&mut p, PodcastRequest::Remove("tea".into())),
        }
        settle(&mut p);
        served.held.store(false, SeqCst);
        assert!(files(&p).is_empty(), "{how}: {:?}", files(&p));
    }
    assert_eq!(
        served.count("tea2.mp3"),
        0,
        "the one that waited never began"
    );
    assert!(p.rt.ui.podcasts.shows.is_empty());
    let copies = fs::read_dir(p.root.join("state/copies"))
        .into_iter()
        .flatten();
    let copies = copies
        .flatten()
        .map(|e| e.file_name().into_string().unwrap());
    assert_eq!(copies.filter(|n| n.contains("podcasts")).count(), 0);
}

#[test]
fn feeds_that_do_not_answer_are_not_asked_at_each_opening() {
    let (mut p, served) = player("pod-silent");
    add(&mut p, &served, "tea");
    PODCASTS.with_borrow_mut(|s| s.places.net.look_up = |_, _| Err(Failure::NotFound));
    let busy = |p: &mut Player| {
        open(p);
        let busy = p.rt.ui.podcasts.busy.is_some();
        settle(p);
        busy
    };
    assert!(busy(&mut p));
    assert!(!busy(&mut p), "within the hour");
    p.rt.wifi_state = wifi::Status::default();
    ask(&mut p, PodcastRequest::Update);
    assert_eq!(p.rt.ui.notice, "Connect to Wi-Fi first.");
    p.rt.wifi_state = online();
    p.rt.ui.notice.clear();
    add(&mut p, &served, "gone");
    assert_ne!(
        p.rt.ui.notice, "No new episodes",
        "that was asked without Wi-Fi"
    );
}

/// An episode in the library with the place it was left at.
fn heard(p: &mut Player, finished: bool, days: i64) {
    let file = saved(p).downloads().last().unwrap().clone();
    heard_file(p, file, finished, days);
}
fn heard_file(p: &mut Player, file: Download, finished: bool, days: i64) {
    PODCASTS.with_borrow_mut(|s| {
        let feeds = s.subs.as_mut().unwrap().feeds.iter_mut();
        let own = feeds
            .flat_map(|f| &mut f.episodes)
            .filter_map(|e| e.file.as_mut());
        own.for_each(|d| d.at -= 10 * 86_400);
    });
    let mut track = p.rt.model.library.tracks[0].clone();
    track.id = 100 + p.rt.model.library.tracks.len() as i64;
    track.filename = file.path.file_name().unwrap().to_string_lossy().into();
    (track.path, track.size) = (file.path.clone(), file.bytes);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    let place = Progress {
        part_path: track.path.clone(),
        part_name: track.filename.clone(),
        part_size: track.size,
        position_ms: 1,
        updated: now - days * 86_400,
        heard: 1,
        finished,
        speed: 1.0,
    };
    let shelf = &mut p.rt.model.library.shelf;
    shelf
        .books
        .insert(format!("podcast|internal|{}", track.path.display()), place);
    p.rt.model.library.tracks.push(track);
}

#[test]
fn only_own_downloads_heard_a_day_ago_go_and_only_if_wanted() {
    for (name, finished, days, wanted, left) in [
        ("old", true, 2, true, 1),
        ("fresh", true, 0, true, 2),
        ("half", false, 2, true, 2),
        ("off", true, 2, false, 2),
    ] {
        let (mut p, served) = player(&format!("pod-old-{name}"));
        add(&mut p, &served, "tea");
        get(&mut p, "tea", "tea 1");
        settle(&mut p);
        fs::write(p.root.join("music/Podcasts/tea/mine.mp3"), "ID3").unwrap();
        heard(&mut p, finished, days);
        p.rt.model.settings.podcasts_delete_played = wanted;
        open(&mut p);
        settle(&mut p);
        assert_eq!(files(&p).len(), left, "{name}: {:?}", files(&p));
        assert!(files(&p).contains(&"mine.mp3".to_owned()));
        assert_eq!(saved(&p).downloads().count(), left - 1, "{name}");
    }
}

#[test]
fn nothing_goes_for_its_age_while_the_clock_is_not_set() {
    let (mut p, served) = player("pod-clock");
    add(&mut p, &served, "tea");
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    let at = saved(&p).downloads().next().unwrap().at;
    assert!(at > 1_700_000_000, "it is written when it came: {at}");
    heard(&mut p, true, 2);
    fs::write(p.root.join("clock"), r#"{"tls_ready":false}"#).unwrap();
    open(&mut p);
    settle(&mut p);
    assert_eq!(files(&p).len(), 1);
    fs::write(p.root.join("clock"), r#"{"tls_ready":true}"#).unwrap();
    // Heard on the day 1970 began.
    let shelf = &mut p.rt.model.library.shelf.books;
    let right = shelf.values().next().unwrap().updated;
    shelf.values_mut().for_each(|b| b.updated = 60);
    open(&mut p);
    settle(&mut p);
    assert_eq!(files(&p).len(), 1);
    let shelf = &mut p.rt.model.library.shelf.books;
    shelf.values_mut().for_each(|b| b.updated = right);
    open(&mut p);
    settle(&mut p);
    assert!(files(&p).is_empty());
}

#[test]
fn the_progress_is_shown_without_building_the_shows_again() {
    let (mut p, served) = player("pod-progress");
    add(&mut p, &served, "tea");
    open(&mut p);
    settle(&mut p);
    served.held.store(true, SeqCst);
    get(&mut p, "tea", "tea 1");
    p.rt.podcasts_tick();
    // A mark that a new building of the shows would take away.
    p.rt.ui.podcasts.shows[0].name = "mark".into();
    let before = p.rt.ui.podcasts.revision;
    let state = |p: &Player| p.rt.ui.podcasts.shows[0].episodes[1].state.clone();
    p.rt.ui.podcasts.shows[0].episodes[1].state = None;
    let end = Instant::now() + Duration::from_secs(20);
    while state(&p).is_none() {
        assert!(Instant::now() < end);
        p.rt.podcasts_tick();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(state(&p).unwrap(), "0 of 3 MB");
    assert_eq!(p.rt.ui.podcasts.shows[0].name, "mark");
    assert_eq!(p.rt.ui.podcasts.revision, before + 1);
    served.held.store(false, SeqCst);
    settle(&mut p);
    assert_eq!(
        (p.rt.ui.podcasts.shows[0].name.as_str(), state(&p)),
        ("tea", None)
    );
}

/// `cargo test --release ... podcasts_measured -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn podcasts_measured() {
    let (mut p, _served) = player("pod-large");
    let mut track = p.rt.model.library.tracks[0].clone();
    let path = |n: usize| {
        PathBuf::from(format!(
            "/media/sd/Music/Artist {}/Album/{n:06}.mp3",
            n % 900
        ))
    };
    p.rt.model.library.tracks = (0..120_000)
        .map(|n| {
            (track.id, track.size, track.path) = (n as i64, n as u64, path(n));
            track.clone()
        })
        .collect();
    let mut subs = Subscriptions::default();
    for f in 0..100 {
        let url = format!("https://a.example/{f}");
        let key = subs.subscribe(&format!("Show {f}"), &url).unwrap();
        subs.get_mut(&key).unwrap().episodes = (0..200)
            .map(|n| reborn_core::subscriptions::Known {
                id: format!("{f}-{n}"),
                title: format!("An episode with a title of some length, number {n}"),
                url: format!("https://a.example/{f}/{n}.mp3"),
                file: (f == 0 && n < 60).then(|| Download {
                    path: path(119_000 + n),
                    bytes: 119_000 + n as u64,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .collect();
    }
    for d in subs.downloads() {
        let place = Progress {
            part_path: d.path.clone(),
            part_name: String::new(),
            part_size: 0,
            position_ms: 1,
            updated: 1_700_000_000,
            heard: 1,
            finished: true,
            speed: 1.0,
        };
        let shelf = &mut p.rt.model.library.shelf;
        shelf.books.insert(d.path.display().to_string(), place);
    }
    PODCASTS.with_borrow_mut(|s| s.subs = Some(subs));
    for _ in 0..3 {
        let start = Instant::now();
        assert_eq!(p.rt.played_podcasts().len(), 60);
        let heard = start.elapsed();
        let start = Instant::now();
        p.rt.show_podcasts();
        let shows = start.elapsed();
        let start = Instant::now();
        p.rt.show_podcast_progress();
        eprintln!(
            "heard {heard:?}, all shows {shows:?}, progress {:?}",
            start.elapsed()
        );
    }
}

#[test]
fn a_starred_or_playing_download_stays() {
    for (name, left) in [("starred", 1), ("playing", 1), ("neither", 0)] {
        let (mut p, served) = player(&format!("pod-stay-{name}"));
        add(&mut p, &served, "tea");
        get(&mut p, "tea", "tea 1");
        settle(&mut p);
        heard(&mut p, true, 2);
        let track = p.rt.model.library.tracks.last().unwrap().clone();
        match name {
            "starred" => p.rt.model.marks.rate(&track, 3),
            "playing" => p.rt.model.replace_queue(vec![track], 0).unwrap(),
            _ => {}
        }
        open(&mut p);
        settle(&mut p);
        assert_eq!(files(&p).len(), left, "{name}");
    }
}

#[test]
fn all_downloads_together_and_the_queue_have_a_limit() {
    let (mut p, served) = player("pod-limits");
    add(&mut p, &served, "tea");
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    PODCASTS.with_borrow_mut(|s| {
        let known = s.subs.as_mut().unwrap().get_mut("tea").unwrap();
        let mut own = known.episodes.iter_mut().filter_map(|e| e.file.as_mut());
        own.next().unwrap().bytes = 3_998_000_000;
    });
    get(&mut p, "tea", "tea 2");
    settle(&mut p);
    assert!(
        p.rt.ui.notice.contains("Not enough space"),
        "{}",
        p.rt.ui.notice
    );
    assert_eq!(served.count("tea2.mp3"), 0, "3 MB more would be over 4 GB");
    for n in 0..60 {
        ask(&mut p, PodcastRequest::Get("tea".into(), n));
    }
    assert_eq!(p.rt.ui.notice, "Too many episodes are waiting.");
    ask(&mut p, PodcastRequest::Cancel);
}

#[test]
fn a_lent_card_is_left_alone_and_nothing_goes_inside_instead() {
    let (mut p, served) = player("pod-lent");
    add(&mut p, &served, "tea");
    PODCASTS.with_borrow_mut(|s| s.places.lent = || true);
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    assert_eq!(p.rt.ui.notice, "The computer has the SD card.");
    assert_eq!((served.count(".mp3"), files(&p).len()), (0, 0));
}

#[test]
fn a_feed_at_home_that_the_owner_typed_gives_its_episodes_too() {
    let (mut p, served) = player("pod-home");
    PODCASTS.with_borrow_mut(|s| s.places.net.at_home = |_| true);
    add(&mut p, &served, "tea");
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    assert_eq!(files(&p).len(), 1, "{}", p.rt.ui.notice);
}

#[test]
fn without_room_heard_downloads_go_only_if_the_episode_fits_then() {
    let (mut p, served) = player("pod-room");
    add(&mut p, &served, "tea");
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    PODCASTS.with_borrow_mut(|s| s.places.free = |_| Ok(502_000_000));
    get(&mut p, "tea", "tea 2");
    settle(&mut p);
    assert!(
        p.rt.ui.notice.contains("Not enough space"),
        "{}",
        p.rt.ui.notice
    );
    assert_eq!((served.count("tea2.mp3"), files(&p).len()), (0, 1));
    heard(&mut p, true, 0);
    get(&mut p, "tea", "tea 2");
    p.rt.podcasts_tick();
    let known = PODCASTS.with_borrow(|s| s.subs.as_ref().unwrap().downloads().count());
    assert_eq!(known, 1, "the thread deletes it, not the main loop");
    settle(&mut p);
    assert_eq!(
        (served.count("tea2.mp3"), files(&p).len()),
        (0, 1),
        "it would not have helped"
    );
    PODCASTS.with_borrow_mut(|s| s.places.free = |_| Err("no answer".into()));
    get(&mut p, "tea", "tea 2");
    settle(&mut p);
    assert_eq!((served.count("tea2.mp3"), files(&p).len()), (0, 1));
}

#[test]
fn a_heard_download_makes_room_for_the_next_one() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let (mut p, served) = player("pod-makes-room");
    add(&mut p, &served, "fivebig");
    get(&mut p, "fivebig", "fivebig 1");
    settle(&mut p);
    heard(&mut p, true, 0);
    // 1 MB for it, and 4 MB once the heard one is gone.
    PODCASTS.with_borrow_mut(|s| {
        s.places.free = |_| match ASKED.fetch_add(1, SeqCst) {
            0 | 1 => Ok(501_000_000),
            _ => Ok(504_000_010),
        }
    });
    get(&mut p, "fivebig", "fivebig 2");
    settle(&mut p);
    let left = (served.count("fivebig2.mp3"), files(&p).len());
    assert_eq!(left, (1, 1), "{}", p.rt.ui.notice);
}

#[test]
fn a_download_stops_when_something_else_fills_the_storage() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let (mut p, served) = player("pod-filling");
    add(&mut p, &served, "tea");
    // Enough at the start, where it is asked twice, a byte too little at the first piece.
    PODCASTS.with_borrow_mut(|s| {
        s.places.free = |_| Ok([600_000_000, 499_999_999][ASKED.fetch_add(1, SeqCst) / 2 % 2])
    });
    p.rt.model.settings.podcasts_delete_played = false;
    ASKED.store(0, SeqCst);
    get(&mut p, "tea", "tea 1");
    let end = Instant::now() + Duration::from_secs(20);
    while served.count("tea1.mp3") == 0 {
        assert!(Instant::now() < end);
        p.rt.podcasts_tick();
    }
    settle(&mut p);
    assert!(
        p.rt.ui.notice.contains("Not enough space"),
        "{}",
        p.rt.ui.notice
    );
    assert!(files(&p).is_empty(), "{:?}", files(&p));
    assert_eq!(saved(&p).downloads().count(), 0);
}

#[test]
fn the_end_of_a_download_changes_no_page() {
    let (mut p, served) = player("pod-elsewhere");
    add(&mut p, &served, "tea");
    for (episode, look_up) in [
        (
            "tea 1",
            names as fn(&str, u16) -> Result<Vec<IpAddr>, Failure>,
        ),
        ("tea 2", |_, _| Err(Failure::NotFound)),
    ] {
        PODCASTS.with_borrow_mut(|s| s.places.net.look_up = look_up);
        for screen in [Screen::NowPlaying, Screen::Settings, Screen::Book] {
            get(&mut p, "tea", episode);
            p.rt.model.screen = screen;
            p.rt.model.navigation.filter = "elsewhere".into();
            p.rt.model.navigation.focus = 3;
            let before = format!("{:?}", p.rt.model.navigation);
            settle(&mut p);
            p.rt.podcasts_tick();
            assert_eq!(p.rt.model.screen, screen, "{episode}");
            assert_eq!(format!("{:?}", p.rt.model.navigation), before, "{episode}");
            assert!(p.rt.ui.keyboard.is_none());
        }
        assert!(!p.rt.ui.notice.is_empty(), "{episode} is told");
    }
}

/// Something else that needs Wi-Fi, as an app does.
struct App(Arc<AtomicBool>);
impl reborn_platform::party::Party for App {
    fn need(&self, _: Instant) -> Option<reborn_platform::party::Need> {
        self.0.load(SeqCst).then(|| reborn_platform::party::Need {
            keep_wifi: true,
            ..reborn_platform::party::Need::open(AwakeReason::Busy)
        })
    }
    fn audible(&self, _: Instant) -> bool {
        false
    }
    fn begin(&mut self, _: reborn_platform::party::For, _: Instant) {}
    fn poll(&mut self) -> reborn_platform::party::Answer {
        reborn_platform::party::Answer::Ready
    }
    fn resume(&mut self) {}
}

#[test]
fn a_download_and_an_app_hold_wifi_each_for_itself() {
    let (mut p, served) = player("pod-wifi");
    add(&mut p, &served, "tea");
    let app = Arc::new(AtomicBool::new(false));
    p.rt.parties.add(Box::new(App(app.clone())));
    p.rt.play_control(PlaybackAction::Stop).unwrap();
    p.rt.model.screen_off = true;
    p.rt.wifi_state.enabled = true;
    p.rt.model.platform.battery.charging = reborn_core::platform::ChargingState::OnBattery;
    // What the idle switch says long after dark: nothing, or off.
    let switch = |p: &mut Player| {
        let now = Instant::now();
        let long = Duration::from_secs(reborn_core::platform::WIFI_IDLE_OFF_SECS + 1);
        p.rt.headless = false;
        p.rt.dark_since = now.checked_sub(long);
        p.rt.wifi_idle_off = false;
        let said = p.rt.wifi_idle_switch(now);
        p.rt.headless = true;
        said
    };
    assert_eq!(switch(&mut p), Some(false), "nobody needs it");
    for app_ends_first in [true, false] {
        app.store(true, SeqCst);
        get(
            &mut p,
            "tea",
            if app_ends_first { "tea 1" } else { "tea 2" },
        );
        assert_eq!(switch(&mut p), None);
        if app_ends_first {
            app.store(false, SeqCst);
        } else {
            settle(&mut p);
        }
        assert_eq!(switch(&mut p), None, "the other one still needs it");
        settle(&mut p);
        app.store(false, SeqCst);
        assert_eq!(switch(&mut p), Some(false), "idle as before");
    }
    assert_eq!(files(&p).len(), 2);
}

#[test]
fn a_card_is_written_in_its_window_and_left_when_it_goes() {
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    static REFUSED: AtomicBool = AtomicBool::new(false);
    fn window(open: bool) -> Result<(), String> {
        if REFUSED.load(SeqCst) {
            return Err("lent".into());
        }
        OPEN.fetch_add(usize::from(open), SeqCst);
        Ok(())
    }
    let (mut p, served) = player("pod-card");
    let card = p.root.join("card");
    fs::create_dir_all(card.join("Podcasts")).unwrap();
    PODCASTS.with_borrow_mut(|s| s.places.window = window);
    add(&mut p, &served, "tea");
    assert_eq!(OPEN.load(SeqCst), 0, "asking a feed writes no card");
    p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    assert_eq!(
        p.rt.ui.notice, "The SD card isn't ready.",
        "never inside instead"
    );
    p.rt.model.sources.push(Source {
        id: "card".into(),
        kind: MediaSource::SdCard("1".into()),
        root: card.clone(),
        online: true,
        mount: "test".into(),
        mount_id: None,
    });
    REFUSED.store(true, SeqCst);
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    assert!(
        p.rt.ui.notice.contains("can't be changed"),
        "{}",
        p.rt.ui.notice
    );
    REFUSED.store(false, SeqCst);
    let on_card = || fs::read_dir(card.join("Podcasts/tea")).map_or(0, Iterator::count);
    served.held.store(true, SeqCst);
    get(&mut p, "tea", "tea 1");
    let end = Instant::now() + Duration::from_secs(20);
    while on_card() == 0 {
        assert!(Instant::now() < end);
        p.rt.podcasts_tick();
    }
    p.rt.podcasts_leave_card();
    settle(&mut p);
    assert_eq!(on_card(), 0, "nothing stays open or half on it");
    served.held.store(false, SeqCst);
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    assert_eq!((on_card(), OPEN.load(SeqCst), files(&p).len()), (1, 2, 0));
    // Old ones inside and on the card: the card's go in its window.
    let source = p.rt.model.sources.pop().unwrap();
    p.rt.model.platform.snapshot.storage.sd = SdCard::Absent;
    get(&mut p, "tea", "tea 2");
    settle(&mut p);
    p.rt.model.sources.push(source);
    p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
    for file in saved(&p).downloads().cloned().collect::<Vec<_>>() {
        heard_file(&mut p, file, true, 2);
    }
    REFUSED.store(true, SeqCst);
    p.rt.ui.notice.clear();
    let asked = |served: &Served| served.count("/tea?");
    let before = asked(&served);
    PODCASTS.with_borrow_mut(|s| s.subs.as_mut().unwrap().asked = 0);
    open(&mut p);
    settle(&mut p);
    assert_eq!((on_card(), files(&p).len()), (1, 0), "no window, no change");
    assert_eq!(p.rt.ui.notice, "", "nobody asked for it");
    assert_eq!(
        asked(&served),
        before + 1,
        "the feeds are asked all the same"
    );
    // With the computer, or out: not even asked for.
    REFUSED.store(false, SeqCst);
    let windows = OPEN.load(SeqCst);
    PODCASTS.with_borrow_mut(|s| s.places.lent = || true);
    open(&mut p);
    settle(&mut p);
    PODCASTS.with_borrow_mut(|s| s.places.lent = || false);
    p.rt.model.sources.last_mut().unwrap().online = false;
    open(&mut p);
    settle(&mut p);
    p.rt.model.sources.last_mut().unwrap().online = true;
    assert_eq!((on_card(), OPEN.load(SeqCst)), (1, windows));
    assert_eq!(p.rt.ui.notice, "");
    // Asked for by the owner, it is told, and a feed that waits is still asked.
    REFUSED.store(true, SeqCst);
    let own = saved(&p).downloads().next().unwrap().path.clone();
    ask(&mut p, PodcastRequest::Delete(own));
    ask(&mut p, PodcastRequest::Update);
    settle(&mut p);
    assert_eq!((on_card(), asked(&served)), (1, before + 2));
    REFUSED.store(false, SeqCst);
    p.rt.model.library.shelf.books.clear();
    // A card that is out says nothing about its files; one deleted by hand can be fetched again.
    fs::rename(&card, p.root.join("away")).unwrap();
    open(&mut p);
    assert_eq!(saved(&p).downloads().count(), 1);
    fs::rename(p.root.join("away"), &card).unwrap();
    fs::remove_dir_all(card.join("Podcasts/tea")).unwrap();
    open(&mut p);
    assert_eq!(saved(&p).downloads().count(), 0);
}

#[test]
fn an_address_is_only_in_the_subscriptions_file() {
    let (mut p, served) = player("pod-secret");
    for show in ["tea", "gone", "page"] {
        add(&mut p, &served, show);
    }
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    let gone = PODCASTS.with_borrow(|s| s.places.net.curl.is_none());
    assert!(gone && served.count(SECRET) >= 4, "the server got it");
    open(&mut p);
    p.rt.checkpoint();
    let events = p.rt.log.events(1000, None, None, None);
    let podcasts = events.iter().filter(|e| e.event.contains("podcast"));
    assert!(podcasts.count() >= 2, "failures are logged");
    for e in &events {
        assert!(!format!("{} {} {}", e.event, e.message, e.fields).contains(SECRET));
    }
    let shown = format!("{:?} {:?}", p.rt.ui.podcasts, p.rt.ui.notice);
    assert!(!shown.contains(SECRET), "{shown}");
    let typed = Effect::Podcast(PodcastRequest::Add(TypedAddress(served.url("tea"))));
    assert!(!format!("{typed:?}").contains(SECRET));
    let mut holders = Vec::new();
    let mut folders = vec![p.root.clone()];
    while let Some(folder) = folders.pop() {
        for e in fs::read_dir(folder).unwrap().flatten() {
            let (path, kind) = (e.path(), e.file_type().unwrap());
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let bytes = fs::read(&path).unwrap();
                if bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()) {
                    use std::os::unix::fs::PermissionsExt;
                    assert_eq!(e.metadata().unwrap().permissions().mode() & 0o777, 0o600);
                    holders.push(path);
                }
            }
        }
    }
    assert!(!holders.is_empty());
    let own = |path: &PathBuf| path.to_string_lossy().contains("podcasts.json");
    assert!(holders.iter().all(own), "{holders:?}");
}

/// The card in the slot: every card is mounted at the same place.
fn insert(p: &mut Player, uuid: &str) {
    let root = p.root.join("card");
    let sources = &mut p.rt.model.sources;
    sources.retain(|s| !matches!(s.kind, MediaSource::SdCard(_)));
    sources.push(Source {
        id: format!("sd:{uuid}"),
        kind: MediaSource::SdCard(uuid.into()),
        root,
        online: true,
        mount: "test".into(),
        mount_id: None,
    });
}
/// Take the card out, its files kept as `away`, and put in the one kept as `new`.
fn swap(p: &mut Player, away: &str, new: &str, uuid: &str) {
    let card = p.root.join("card");
    fs::rename(&card, p.root.join(away)).unwrap();
    let new = p.root.join(new);
    if new.exists() {
        fs::rename(&new, &card).unwrap();
    } else {
        fs::create_dir_all(card.join("Music")).unwrap();
    }
    insert(p, uuid);
}
/// "tea 1" on card A, downloaded and heard long ago.
fn on_card_a(name: &str) -> (Player, Served) {
    let (mut p, served) = player(name);
    fs::create_dir_all(p.root.join("card")).unwrap();
    p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
    add(&mut p, &served, "tea");
    insert(&mut p, "A");
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    assert_eq!(saved(&p).downloads().count(), 1);
    (p, served)
}

/// y2r-ktju.
#[test]
fn another_card_does_not_forget_the_first_ones_episodes() {
    let (mut p, served) = on_card_a("pod-two-cards");
    swap(&mut p, "a", "b", "B");
    open(&mut p);
    settle(&mut p);
    swap(&mut p, "b", "a", "A");
    open(&mut p);
    settle(&mut p);
    assert_eq!(saved(&p).downloads().count(), 1);
    p.rt.ui.notice.clear();
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    assert_eq!((&*p.rt.ui.notice, served.count("tea1.mp3")), ("", 1));
}

/// As an older player saved it: nobody knows the card until its file is seen.
#[test]
fn a_download_without_a_card_is_kept_until_its_card_is_seen() {
    let (mut p, _served) = on_card_a("pod-no-card");
    PODCASTS.with_borrow_mut(|s| {
        let feeds = &mut s.subs.as_mut().unwrap().feeds;
        let files = feeds.iter_mut().flat_map(|f| &mut f.episodes);
        files
            .filter_map(|e| e.file.as_mut())
            .for_each(|d| d.card = None);
    });
    let path = saved(&p).downloads().next().unwrap().path.clone();
    swap(&mut p, "a", "b", "B");
    open(&mut p);
    settle(&mut p);
    // Nor does the owner's Delete lose it.
    ask(&mut p, PodcastRequest::Delete(path.clone()));
    settle(&mut p);
    assert_eq!(
        p.rt.ui.notice,
        "The SD card with this episode isn't in the player."
    );
    assert_eq!(saved(&p).downloads().count(), 1);
    swap(&mut p, "b", "a", "A");
    open(&mut p);
    settle(&mut p);
    let card = |p: &Player| saved(p).downloads().next().map(|d| d.card.clone());
    assert_eq!(card(&p), Some(Some("A".into())));
    // Now its own card can say that it is gone.
    fs::remove_file(&path).unwrap();
    open(&mut p);
    assert_eq!(card(&p), None);
}

/// y2r-b936.
#[test]
fn an_episode_that_can_never_fit_deletes_nothing() {
    let (mut p, served) = player("pod-vast");
    add(&mut p, &served, "tea");
    add(&mut p, &served, "vast");
    get(&mut p, "tea", "tea 1");
    settle(&mut p);
    heard(&mut p, true, 0);
    get(&mut p, "vast", "vast 1");
    settle(&mut p);
    assert_eq!(files(&p).len(), 1, "{}", p.rt.ui.notice);
}
