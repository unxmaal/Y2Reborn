use super::*;
use crate::feed::Episode;

fn episode(id: &str, published: i64) -> Episode {
    Episode {
        id: id.into(),
        title: format!("Title {id}"),
        url: format!("https://a.example/{id}"),
        published: Some(published),
        ..Default::default()
    }
}
fn news(episodes: Vec<Episode>) -> Feed {
    Feed {
        title: "Tea".into(),
        episodes,
    }
}
fn ids(s: &Subscription) -> Vec<&str> {
    s.episodes.iter().map(|e| e.id.as_str()).collect()
}
fn file(path: &str) -> Option<Download> {
    Some(Download {
        path: path.into(),
        bytes: 5,
        at: 0,
    })
}

#[test]
fn each_feed_once_and_each_with_a_folder_of_its_own() {
    let mut all = Subscriptions::default();
    all.subscribe("Tea: Talk/../x", "https://a.example/1")
        .unwrap();
    assert!(
        all.subscribe("Other", "https://a.example/1").is_err(),
        "the same address"
    );
    assert!(all.subscribe("Other", "file:///x").is_err());
    all.subscribe("tea talk .. x", "https://a.example/2")
        .unwrap();
    let last = all.subscribe("...", "https://a.example/3").unwrap();
    let folders: Vec<&str> = all.feeds.iter().map(|f| f.folder.as_str()).collect();
    assert_eq!(folders, ["Tea Talk .. x", "tea talk .. x 2", "Podcast"]);
    assert!(all.remove(&last) && !all.remove(&last));
    assert_eq!(all.feeds.len(), 2);
    for n in 0..200 {
        let _ = all.subscribe("many", &format!("https://b.example/{n}"));
    }
    assert_eq!(all.feeds.len(), feed::MAX_FEEDS);
    let keys: std::collections::HashSet<_> = all.feeds.iter().map(Subscription::key).collect();
    assert_eq!(keys.len(), feed::MAX_FEEDS);
}

#[test]
fn news_are_counted_and_downloads_stay_known() {
    let mut s = Subscription::default();
    let first = news(vec![episode("a", 1), episode("b", 2), episode("b", 2)]);
    assert_eq!(s.merge(first, "v1"), 2);
    assert_eq!(
        (ids(&s), s.name.as_str(), s.etag.as_str()),
        (vec!["b", "a"], "Tea", "v1")
    );
    s.episodes[1].file = file("/a.mp3");
    s.name = "My Tea".into();
    assert_eq!(
        s.merge(news(vec![episode("c", 3), episode("b", 2)]), "v2"),
        1
    );
    assert_eq!(ids(&s), ["c", "b", "a"], "the file of a is still there");
    assert_eq!(s.name, "My Tea");
    s.episodes[2].file = None;
    s.merge(news(vec![episode("c", 3)]), "");
    assert_eq!(ids(&s), ["c"]);
}

#[test]
fn an_odd_etag_is_not_kept() {
    let mut s = Subscription::default();
    let long = "x".repeat(MAX_ETAG + 1);
    for (etag, kept) in [
        ("W/\"1\"", "W/\"1\""),
        ("a\nurl = \"b\"", ""),
        (long.as_str(), ""),
    ] {
        s.merge(Feed::default(), etag);
        assert_eq!(s.etag, kept);
    }
}

#[test]
fn the_file_stays_small_and_no_download_is_forgotten() {
    let long = |n: i64| Episode {
        title: "ä".repeat(200),
        url: format!("https://a.example/{}", "x".repeat(900)),
        ..episode(&n.to_string(), n)
    };
    let mut all = Subscriptions::default();
    for n in 0..60 {
        let key = all
            .subscribe("Show", &format!("https://a.example/{n}"))
            .unwrap();
        let s = all.get_mut(&key).unwrap();
        s.merge(news((0..200).map(long).collect()), "v");
        s.episodes[199].file = file("/old.mp3");
    }
    let bytes = all.write().unwrap();
    assert!(bytes.len() <= MAX_BYTES && bytes.len() > MAX_BYTES / 4);
    assert_eq!(all.downloads().count(), 60);
    let s = &all.feeds[0];
    assert_eq!((s.episodes[0].id.as_str(), s.etag.as_str()), ("199", ""));
    assert!(Subscriptions::read(&bytes) == Some(all));
    assert_eq!(Subscriptions::read(&vec![b' '; MAX_BYTES + 1]), None);
    assert_eq!(Subscriptions::read(b"{}"), Some(Subscriptions::default()));
}

#[test]
fn only_a_download_finished_a_day_ago_goes() {
    const T: i64 = 1_700_000_000;
    let mut all = Subscriptions::default();
    let key = all.subscribe("Tea", "https://a.example/").unwrap();
    let s = all.get_mut(&key).unwrap();
    s.merge(
        news((0..5).map(|n| episode(&n.to_string(), n)).collect()),
        "",
    );
    let files = ["/new", "/yesterday", "/half", "/no-clock", "/before"];
    for (e, path) in s.episodes.iter_mut().zip(files) {
        e.file = file(path);
    }
    // Heard "before" it was there: that clock was wrong.
    s.episodes[4].file.as_mut().unwrap().at = T + 8 * DAY;
    let finished = |path: &Path| match path.to_str() {
        Some("/new") => Some(T + 9 * DAY),
        Some("/yesterday" | "/owners") => Some(T + 9 * DAY - 1),
        Some("/no-clock") => Some(60),
        Some("/before") => Some(T + 7 * DAY),
        _ => None,
    };
    assert_eq!(
        all.played(T + 10 * DAY, finished),
        [file("/yesterday").unwrap()]
    );
    all.let_go(Path::new("/yesterday"));
    assert!(all.played(T + 10 * DAY, finished).is_empty());
    assert_eq!(all.downloads().count(), 4);
}

#[test]
fn news_are_asked_for_once_an_hour() {
    let mut all = Subscriptions::default();
    assert!(!all.due(5000), "no feed");
    all.subscribe("Tea", "https://a.example/").unwrap();
    all.asked = 10_000;
    let due = [9_999, 10_000, 13_599, 13_600].map(|n| all.due(n));
    assert_eq!(due, [true, false, false, true]);
}

#[test]
fn a_file_name_is_safe_and_its_own() {
    let e = |title: &str, id: &str| Known {
        id: id.into(),
        title: title.into(),
        published: Some(1_798_524_000),
        ..Default::default()
    };
    let name = episode_file(&e("../a/b: \"c\"?\n", "1"));
    assert!(name.starts_with("2026-12-29 a b c "), "{name}");
    assert_ne!(name, episode_file(&e("../a/b: \"c\"?\n", "2")));
    let long = episode_file(&e(&"語".repeat(500), "1"));
    assert!(long.len() < 240, "{}", long.len());
}

#[test]
fn an_address_is_not_in_what_is_printed() {
    let mut all = Subscriptions::default();
    let key = all.subscribe("Tea", "https://a.example/s3cret").unwrap();
    let s = all.get_mut(&key).unwrap();
    s.merge(news(vec![episode("s3cret", 1)]), "s3cret");
    s.episodes[0].title = "One".into();
    let shown = format!("{all:?} {:?}", all.feeds[0].episodes);
    assert!(
        shown.contains("One") && !shown.contains("s3cret"),
        "{shown}"
    );
}
