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
        ..Default::default()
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

/// Two shows with five episodes each; Tea's are the newer ones.
fn two_shows() -> Subscriptions {
    let mut all = Subscriptions::default();
    for (name, from) in [("Tea", 100), ("Old", 0)] {
        let url = format!("https://a.example/{name}");
        let key = all.subscribe(name, &url).unwrap();
        let episodes = (from + 1..=from + 5).map(|n| episode(&n.to_string(), n));
        let s = all.get_mut(&key).unwrap();
        s.merge(news(episodes.collect()), "");
        s.episodes
            .iter_mut()
            .for_each(|e| e.bytes = Some(200 * 1_000_000));
    }
    all
}
fn number(id: i64) -> u32 {
    episode_number(&Known {
        id: id.to_string(),
        ..Default::default()
    })
}
/// Let every episode come that may, in order.
fn come(all: &mut Subscriptions) -> Vec<u32> {
    let mut came = vec![];
    while let Some((key, n)) = all.auto_episode(all.auto_room()) {
        let mut episodes = all.get_mut(&key).unwrap().episodes.iter_mut();
        let e = episodes.find(|e| episode_number(e) == n).unwrap();
        e.file = Some(Download {
            path: format!("/{n}").into(),
            bytes: 200 * 1_000_000,
            auto: true,
            ..Default::default()
        });
        came.push(n);
        assert!(came.len() < 20, "it must end");
    }
    came
}

#[test]
fn by_themselves_come_a_shows_newest_three_and_all_together_a_gigabyte() {
    let mut all = two_shows();
    assert!(!all.any_auto() && come(&mut all).is_empty(), "off at first");
    all.feeds[0].auto = true;
    assert_eq!(come(&mut all), [105, 104, 103].map(number));
    all.feeds[1].auto = true;
    assert_eq!(come(&mut all), [5, 4].map(number), "five are a gigabyte");
    // One the owner fetched is not counted.
    let own = all.feeds[1].episodes[0].file.as_mut().unwrap();
    own.auto = false;
    assert_eq!(come(&mut all), [3].map(number));
}

#[test]
fn a_new_episode_waits_until_one_of_three_is_gone() {
    let mut all = two_shows();
    all.feeds[0].auto = true;
    come(&mut all);
    all.feeds[0].merge(news(vec![episode("106", 106)]), "");
    assert!(come(&mut all).is_empty(), "three unheard ones are here");
    all.let_go(Path::new(&format!("/{}", number(103))));
    assert_eq!(come(&mut all), [106].map(number));
}

#[test]
fn what_was_here_or_was_stopped_does_not_come_again() {
    let mut all = two_shows();
    all.feeds[0].auto = true;
    all.feeds[0].decline(number(104));
    assert_eq!(come(&mut all), [105, 103].map(number));
    all.let_go(Path::new(&format!("/{}", number(105))));
    assert!(come(&mut all).is_empty(), "not an older one instead");
    // The feed loses it, and has it again.
    let feed = |from: i64| news((from..=105).map(|n| episode(&n.to_string(), n)).collect());
    all.feeds[0].merge(news(vec![episode("103", 103)]), "");
    all.feeds[0].merge(feed(101), "");
    assert!(come(&mut all).is_empty());
    let mut all = Subscriptions::read(&all.write().unwrap()).unwrap();
    assert!(come(&mut all).is_empty(), "also after a start");
    all.feeds[0].merge(news(vec![episode("106", 106)]), "");
    assert_eq!(come(&mut all), [106].map(number));
}

#[test]
fn an_episode_that_does_not_come_is_given_up() {
    let mut all = two_shows();
    all.feeds[0].auto = true;
    for _ in 0..AUTO_TRIES {
        assert_eq!(all.auto_episode(AUTO_BYTES).unwrap().1, number(105));
        all.feeds[0].did_not_come(number(105));
    }
    assert_eq!(all.auto_episode(AUTO_BYTES).unwrap().1, number(104));
    assert_eq!(all.auto_episode(199 * 1_000_000), None, "it is larger");
    (0..1000).for_each(|n| all.feeds[0].did_not_come(n));
    (0..1000).for_each(|n| all.feeds[0].decline(n));
    let feed = &all.feeds[0];
    assert_eq!((feed.failed.len(), feed.had.len()), (MAX_HAD, MAX_HAD));
}

#[test]
fn only_chosen_feeds_are_asked_by_themselves_every_three_hours() {
    let mut all = two_shows();
    let now = 1_800_000_000;
    assert!(all.auto_feeds(now).is_empty());
    all.feeds.iter_mut().for_each(|f| f.auto = true);
    all.feeds[0].looked = now - 3 * HOUR;
    assert_eq!(all.auto_feeds(now), ["old", "tea"], "longest ago first");
    all.feeds[1].looked = now - 3 * HOUR + 1;
    assert_eq!(all.auto_feeds(now), ["tea"]);
    all.feeds[1].looked = now + 1;
    assert_eq!(all.auto_feeds(now).len(), 2, "the clock went back");
}

#[test]
fn a_file_of_an_older_reborn_downloads_nothing_by_itself() {
    let mut all = two_shows();
    all.feeds[0].auto = true;
    come(&mut all);
    let mut old = String::from_utf8(all.write().unwrap()).unwrap();
    for field in ["auto", "looked", "had", "failed"] {
        let name = format!("\"{field}\":");
        assert!(old.contains(&name), "{field}");
        old = old.replace(&name, &format!("\"not_{field}\":"));
    }
    let back = Subscriptions::read(old.as_bytes()).unwrap();
    assert!(!back.any_auto());
    assert_eq!(back.downloads().count(), 3);
}

/// y2r-ktju: an older player reads what this one saves, and this one what that one saved.
#[test]
fn the_card_of_a_download_is_left_out_where_it_is_not_known() {
    /// `Download` as image 24909 has it.
    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Older {
        path: PathBuf,
        bytes: u64,
        at: i64,
        auto: bool,
    }
    let noted = Download {
        path: "/media/sd/Podcasts/tea/1.mp3".into(),
        bytes: 5,
        at: 7,
        auto: true,
        card: Some("A".into()),
    };
    let saved = serde_json::to_string(&noted).unwrap();
    assert_eq!(serde_json::from_str::<Download>(&saved).unwrap(), noted);
    let older: Older = serde_json::from_str(&saved).unwrap();
    let back = serde_json::to_string(&older).unwrap();
    assert_eq!(
        back,
        r#"{"path":"/media/sd/Podcasts/tea/1.mp3","bytes":5,"at":7,"auto":true}"#
    );
    let unsaid = Download {
        card: None,
        ..noted
    };
    assert_eq!(serde_json::from_str::<Download>(&back).unwrap(), unsaid);
    assert_eq!(serde_json::to_string(&unsaid).unwrap(), back);
}
