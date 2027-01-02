//! Episodes that come by themselves: only where the owner said so, within all limits, and never
//! as the reason for being awake or on Wi-Fi.
use super::*;

/// A player with the show "five" (five episodes of 3 MB) and automatic downloads on.
fn automatic(name: &str) -> (Player, Served) {
    let (mut p, served) = player(name);
    add(&mut p, &served, "five");
    switch(&mut p, "five", true);
    p.rt.ui.notice.clear();
    (p, served)
}
fn switch(p: &mut Player, show: &str, on: bool) {
    ask(p, PodcastRequest::ByItself(show.into(), on));
}
/// The moment of the next look.
fn look(p: &mut Player) {
    PODCASTS.with_borrow_mut(|s| s.auto_at = None);
    p.rt.model.library.scanning = false;
    p.rt.podcasts_tick();
}
/// Looks enough for everything that may come.
fn a_while(p: &mut Player) {
    for _ in 0..12 {
        look(p);
        settle(p);
    }
}
fn change(change: impl FnOnce(&mut Subscriptions)) {
    PODCASTS.with_borrow_mut(|s| change(s.subs.as_mut().unwrap()));
}
fn hours_later() {
    change(|s| s.feeds.iter_mut().for_each(|f| f.looked -= 4 * 3600));
}
/// Until the first bytes of an episode are there; the server holds the rest.
fn begun(p: &mut Player, served: &Served) {
    served.held.store(true, SeqCst);
    look(p);
    let end = Instant::now() + Duration::from_secs(20);
    while served.count(".mp3") == 0 || p.rt.ui.podcasts.busy.is_none() {
        assert!(Instant::now() < end, "{:?}", p.rt.ui.podcasts);
        p.rt.podcasts_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn rests() -> Duration {
    let at = PODCASTS.with_borrow(|s| s.auto_at);
    at.map_or(Duration::ZERO, |at| {
        at.saturating_duration_since(Instant::now())
    })
}

#[test]
fn off_nothing_is_asked_or_downloaded() {
    let (mut p, served) = player("auto-off");
    add(&mut p, &served, "five");
    change(|s| s.feeds[0].looked = 0);
    a_while(&mut p);
    assert_eq!((served.count("/five?"), served.count(".mp3")), (1, 0));
    switch(&mut p, "five", true);
    switch(&mut p, "five", false);
    a_while(&mut p);
    assert_eq!((served.count("/five?"), served.count(".mp3")), (1, 0));
}

#[test]
fn on_the_newest_three_come_once_and_without_a_word() {
    let (mut p, served) = automatic("auto-on");
    a_while(&mut p);
    assert_eq!(files(&p).len(), 3, "{:?}", files(&p));
    for n in 3..=5 {
        assert_eq!(served.count(&format!("five{n}.mp3")), 1);
    }
    assert_eq!(p.rt.ui.notice, "");
    assert_eq!(served.count("/five?"), 1, "it was asked just now");
    assert!(saved(&p).downloads().all(|d| d.auto && d.at > 0));
    assert!(!needs_wifi(&p));
    hours_later();
    change(|s| s.asked = 5);
    a_while(&mut p);
    assert_eq!((served.count("/five?"), served.count(".mp3")), (2, 3));
    assert_eq!(p.rt.ui.notice, "");
    assert_eq!(saved(&p).asked, 5, "opening Podcasts still asks all");
}

#[test]
fn switching_it_on_tells_of_the_end_of_heard_downloads() {
    let (mut p, served) = player("auto-told");
    add(&mut p, &served, "five");
    switch(&mut p, "five", true);
    assert!(p.rt.ui.notice.contains("after a day"), "{}", p.rt.ui.notice);
    let state = saved(&p);
    assert!(state.told && state.feeds[0].auto);
    assert!(p.rt.ui.podcasts.shows[0].auto);
}

#[test]
fn nothing_begins_while_one_condition_is_missing() {
    type Lack = (&'static str, fn(&mut Player));
    let lacks: [Lack; 13] = [
        ("Wi-Fi", |p| p.rt.wifi_state = wifi::Status::default()),
        ("screen", |p| p.rt.model.screen_off = true),
        ("battery", |p| {
            p.rt.model.platform.battery.level = reborn_core::platform::LowBattery::Low;
        }),
        ("clock", |p| {
            fs::write(p.root.join("clock"), r#"{"tls_ready":false}"#).unwrap();
        }),
        ("room", |_| {
            PODCASTS.with_borrow_mut(|s| s.places.free = |_| Ok(502_000_000));
        }),
        ("computer", |_| {
            PODCASTS.with_borrow_mut(|s| s.places.lent = || true);
        }),
        ("card", |p| {
            p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
        }),
        ("headphones", |p| {
            p.rt.model.output = AudioOutput::Bluetooth("a".into());
            p.rt.model.playback = PlaybackState::Playing;
        }),
        ("sleep", |p| p.rt.sleep_prepared = true),
        ("night", |p| p.rt.power_sleep_at = Some(Instant::now())),
        ("other work", |p| {
            p.rt.model.platform.busy = Some(reborn_core::PlatformTask::ReportSend(
                reborn_core::platform::ReportTopic::Other,
            ));
        }),
        ("scan", |p| p.rt.model.library.scanning = true),
        ("own", |_| here_already(998)),
    ];
    for (what, lack) in lacks {
        let (mut p, served) = automatic(&format!("auto-no-{what}"));
        lack(&mut p);
        for _ in 0..4 {
            PODCASTS.with_borrow_mut(|s| s.auto_at = None);
            p.rt.podcasts_tick();
            assert!(p.rt.ui.podcasts.busy.is_none(), "{what}");
            assert!(
                p.rt.parties.needs(Instant::now()).next().is_none(),
                "{what}"
            );
        }
        assert_eq!(served.count(".mp3"), 0, "{what}");
        assert_eq!(p.rt.ui.notice, "", "{what}");
    }
}

/// One that came by itself, of `mb` megabytes, stands for all others.
fn here_already(mb: u64) {
    change(|s| {
        s.feeds[0].episodes[4].file = Some(Download {
            path: "/five1".into(),
            bytes: mb * 1_000_000,
            at: 1,
            auto: true,
            ..Default::default()
        });
    });
}

#[test]
fn the_gigabyte_holds_for_what_comes_too() {
    let (mut p, served) = automatic("auto-gigabyte");
    here_already(990);
    change(|s| s.feeds[0].episodes[0].bytes = Some(11_000_000));
    a_while(&mut p);
    assert_eq!(served.count("five5.mp3"), 0, "the newest is too large");
    assert_eq!(files(&p).len(), 2, "others fit");
    // A feed says less than the server sends.
    let (mut p, served) = player("auto-liar");
    add(&mut p, &served, "fivebig");
    here_already(998);
    change(|s| s.feeds[0].episodes.iter_mut().for_each(|e| e.bytes = None));
    switch(&mut p, "fivebig", true);
    look(&mut p);
    settle(&mut p);
    assert_eq!((served.count(".mp3"), files(&p).len()), (1, 0));
}

#[test]
fn a_deleted_or_heard_episode_does_not_come_back() {
    let (mut p, served) = automatic("auto-had");
    a_while(&mut p);
    let state = saved(&p);
    let newest = state.feeds[0].episodes[0].file.clone().unwrap();
    ask(&mut p, PodcastRequest::Delete(newest.path));
    settle(&mut p);
    heard(&mut p, true, 2);
    hours_later();
    a_while(&mut p);
    assert_eq!(
        files(&p).len(),
        1,
        "one deleted, one heard: {:?}",
        files(&p)
    );
    assert_eq!(served.count(".mp3"), 3);
    // By hand it comes.
    get(&mut p, "five", "five 5");
    settle(&mut p);
    assert_eq!((files(&p).len(), served.count("five5.mp3")), (2, 2));
}

#[test]
fn the_dark_lets_the_running_one_end_and_begins_no_other() {
    let (mut p, served) = automatic("auto-dark");
    begun(&mut p, &served);
    assert!(needs_wifi(&p), "as one begun by hand");
    p.rt.model.screen_off = true;
    served.held.store(false, SeqCst);
    settle(&mut p);
    assert!(!needs_wifi(&p), "the radio may go off");
    assert!(p.rt.parties.needs(Instant::now()).next().is_none());
    a_while(&mut p);
    assert_eq!((served.count(".mp3"), files(&p).len()), (1, 1));
    // Feeds that wait to be asked are left, too.
    p.rt.model.screen_off = false;
    add(&mut p, &served, "tea");
    switch(&mut p, "tea", true);
    hours_later();
    look(&mut p);
    p.rt.model.screen_off = true;
    settle(&mut p);
    assert_eq!(served.count("/five?") + served.count("/tea?"), 3);
}

#[test]
fn sleep_card_battery_and_switch_stop_it_without_a_trace() {
    for how in ["sleep", "battery", "Wi-Fi", "off"] {
        let (mut p, served) = automatic(&format!("auto-stop-{how}"));
        begun(&mut p, &served);
        match how {
            "sleep" => {
                p.rt.parties.begin(reborn_platform::party::For::Sleep);
            }
            "battery" => {
                p.rt.model.platform.battery.level = reborn_core::platform::LowBattery::Low;
            }
            // The server still holds the line: nobody waits for it.
            "Wi-Fi" => p.rt.wifi_state = wifi::Status::default(),
            _ => switch(&mut p, "five", false),
        }
        settle(&mut p);
        served.held.store(false, SeqCst);
        assert!(files(&p).is_empty(), "{how}: {:?}", files(&p));
        assert!(!needs_wifi(&p));
        assert!(
            saved(&p).feeds[0].failed.is_empty(),
            "{how}: no fault of its"
        );
        assert!(how == "off" || rests() > Duration::from_secs(600), "{how}");
        p.rt.model.platform.battery.level = Default::default();
        p.rt.wifi_state = online();
        a_while(&mut p);
        let came = if how == "off" { 0 } else { 3 };
        assert_eq!(files(&p).len(), came, "{how}: later it comes");
        let said = p.rt.ui.notice.clone();
        assert!(how == "off" || said.is_empty(), "{how}: {said}");
    }
}

#[test]
fn a_card_that_goes_keeps_nothing_half() {
    let (mut p, served) = automatic("auto-card");
    let card = p.root.join("card");
    fs::create_dir_all(card.join("Podcasts")).unwrap();
    p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
    p.rt.model.sources.push(Source {
        id: "card".into(),
        kind: MediaSource::SdCard("1".into()),
        root: card.clone(),
        online: true,
        mount: "test".into(),
        mount_id: None,
    });
    let on_card = || fs::read_dir(card.join("Podcasts/five")).map_or(0, Iterator::count);
    begun(&mut p, &served);
    while on_card() == 0 {
        p.rt.podcasts_tick();
    }
    p.rt.podcasts_leave_card();
    p.rt.model.sources.last_mut().unwrap().online = false;
    settle(&mut p);
    served.held.store(false, SeqCst);
    a_while(&mut p);
    assert_eq!((on_card(), files(&p).len()), (0, 0), "nor inside instead");
    p.rt.model.sources.last_mut().unwrap().online = true;
    PODCASTS.with_borrow_mut(|s| s.places.window = |_| Err("lent".into()));
    look(&mut p);
    settle(&mut p);
    assert_eq!((on_card(), p.rt.ui.notice.as_str()), (0, ""));
    assert!(rests() > Duration::from_secs(600));
    PODCASTS.with_borrow_mut(|s| s.places.window = |_| Ok(()));
    a_while(&mut p);
    assert_eq!((on_card(), files(&p).len()), (3, 0));
}

/// The power went between the file and the note of it, or the owner copied it.
#[test]
fn an_episode_whose_file_is_there_is_not_fetched_again_and_again() {
    let (mut p, served) = automatic("auto-there");
    let name = PODCASTS.with_borrow(|s| {
        let feed = &s.subs.as_ref().unwrap().feeds[0];
        reborn_core::subscriptions::episode_file(&feed.episodes[0])
    });
    let folder = p.root.join("music/Podcasts/five");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(format!("{name}.mp3")), "ID3 mine").unwrap();
    look(&mut p);
    settle(&mut p);
    assert_eq!(served.count("five5.mp3"), 1);
    assert!(
        rests() < Duration::from_secs(60),
        "the others need not wait"
    );
    a_while(&mut p);
    assert_eq!(served.count("five5.mp3"), 1);
    assert_eq!((files(&p).len(), served.count(".mp3")), (3, 3));
    let kept = fs::read_to_string(folder.join(format!("{name}.mp3"))).unwrap();
    assert_eq!(kept, "ID3 mine");
}

fn slow(host: &str, port: u16) -> Result<Vec<IpAddr>, Failure> {
    std::thread::sleep(Duration::from_millis(150));
    names(host, port)
}

#[test]
fn a_question_that_was_stopped_is_not_an_answer() {
    for how in ["sleep", "stop"] {
        let (mut p, served) = automatic(&format!("auto-question-{how}"));
        change(|s| s.feeds[0].looked = 7);
        PODCASTS.with_borrow_mut(|s| s.places.net.look_up = slow);
        look(&mut p);
        assert!(p.rt.ui.podcasts.busy.is_some());
        if how == "sleep" {
            p.rt.parties.begin(reborn_platform::party::For::Sleep);
        } else {
            ask(&mut p, PodcastRequest::Cancel);
        }
        settle(&mut p);
        assert_eq!(served.count("/five?"), 1, "{how}");
        let looked = PODCASTS.with_borrow(|s| s.subs.as_ref().unwrap().feeds[0].looked);
        assert_eq!(looked, 7, "{how}");
        assert!(rests() > Duration::from_secs(600), "{how}: {:?}", rests());
    }
}

#[test]
fn a_show_removed_while_the_card_opens_does_not_end_it_for_others() {
    let (mut p, served) = automatic("auto-removed");
    add(&mut p, &served, "tea");
    switch(&mut p, "tea", true);
    let card = p.root.join("card");
    fs::create_dir_all(&card).unwrap();
    p.rt.model.platform.snapshot.storage.sd = SdCard::Ready(Default::default());
    p.rt.model.sources.push(Source {
        id: "card".into(),
        kind: MediaSource::SdCard("1".into()),
        root: card.clone(),
        online: true,
        mount: "test".into(),
        mount_id: None,
    });
    PODCASTS.with_borrow_mut(|s| {
        s.places.window = |_| {
            std::thread::sleep(Duration::from_millis(100));
            Ok(())
        };
    });
    look(&mut p);
    assert_eq!(served.count(".mp3"), 0, "the card is not open yet");
    ask(&mut p, PodcastRequest::Remove("five".into()));
    a_while(&mut p);
    let count =
        |show: &str| fs::read_dir(card.join("Podcasts").join(show)).map_or(0, |d| d.count());
    assert_eq!((count("five"), count("tea")), (0, 2));
}

#[test]
fn an_episode_the_owner_stops_stays_away() {
    for how in ["again", "stop"] {
        let (mut p, served) = automatic(&format!("auto-owner-{how}"));
        begun(&mut p, &served);
        match how {
            "again" => get(&mut p, "five", "five 5"),
            _ => ask(&mut p, PodcastRequest::Cancel),
        }
        settle(&mut p);
        served.held.store(false, SeqCst);
        a_while(&mut p);
        assert_eq!(served.count("five5.mp3"), 1, "{how}");
        assert_eq!(files(&p).len(), 2, "{how}: {:?}", files(&p));
    }
}

#[test]
fn without_an_answer_it_rests_and_gives_up_after_five_times() {
    let (mut p, served) = automatic("auto-silent");
    PODCASTS.with_borrow_mut(|s| s.places.net.look_up = |_, _| Err(Failure::NotFound));
    look(&mut p);
    settle(&mut p);
    assert!(rests() > Duration::from_secs(600), "{:?}", rests());
    p.rt.podcasts_tick();
    assert!(p.rt.ui.podcasts.busy.is_none(), "not again at once");
    for _ in 0..30 {
        look(&mut p);
        settle(&mut p);
    }
    look(&mut p);
    assert!(p.rt.ui.podcasts.busy.is_none());
    assert_eq!(saved(&p).feeds[0].failed.len(), 15, "three, five times");
    assert_eq!((served.count(".mp3"), p.rt.ui.notice.as_str()), (0, ""));
    // The owner switches it on again.
    PODCASTS.with_borrow_mut(|s| s.places.net.look_up = names);
    switch(&mut p, "five", false);
    switch(&mut p, "five", true);
    a_while(&mut p);
    assert_eq!(files(&p).len(), 3);
}

#[test]
fn the_owners_wishes_come_beside_it_and_are_told() {
    let (mut p, served) = automatic("auto-beside");
    begun(&mut p, &served);
    get(&mut p, "five", "five 1");
    served.held.store(false, SeqCst);
    settle(&mut p);
    let state = saved(&p);
    let own: Vec<bool> = state.downloads().map(|d| d.auto).collect();
    assert_eq!(own, [true, false], "each has its sign");
    hours_later();
    change(|s| s.feeds[0].episodes.retain(|e| e.title != "five 2"));
    // The first look is the library's.
    look(&mut p);
    look(&mut p);
    assert!(p.rt.ui.podcasts.busy.is_some());
    ask(&mut p, PodcastRequest::Update);
    settle(&mut p);
    assert_eq!(p.rt.ui.notice, "1 new episode");
    // A feed asked by itself does not answer: that is not counted with the owner's.
    PODCASTS.with_borrow_mut(|s| s.places.net.look_up = |_, _| Err(Failure::NotFound));
    hours_later();
    look(&mut p);
    assert!(p.rt.ui.podcasts.busy.is_some());
    add(&mut p, &served, "tea");
    assert_eq!(p.rt.ui.notice, Failure::NotFound.text(true));
}

#[test]
fn no_address_is_in_the_log() {
    let (mut p, _served) = automatic("auto-secret");
    a_while(&mut p);
    PODCASTS.with_borrow_mut(|s| s.places.net.look_up = |_, _| Err(Failure::NotFound));
    hours_later();
    a_while(&mut p);
    let events = p.rt.log.events(1000, None, None, None);
    let ours = |what: &str| events.iter().filter(|e| e.event == what).count();
    assert!(ours("episode_saved") == 3 && ours("podcast_not_asked") > 0);
    for e in &events {
        assert!(!format!("{} {} {}", e.event, e.message, e.fields).contains(SECRET));
    }
}

/// Headphones and Wi-Fi share one radio: music that starts on them while one is under way.
fn music_on_headphones(p: &mut Player, on: bool) {
    p.rt.model.output = AudioOutput::Bluetooth("a".into());
    p.rt.model.playback = if on {
        PlaybackState::Playing
    } else {
        PlaybackState::Paused
    };
}

/// Whether a download ends by itself although the server still sends.
fn ends(p: &mut Player) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while p.rt.ui.podcasts.busy.is_some() && Instant::now() < end {
        p.rt.podcasts_tick();
        std::thread::sleep(Duration::from_millis(5));
    }
    p.rt.ui.podcasts.busy.is_none()
}

#[test]
fn music_on_bluetooth_stops_an_episode_that_comes_by_itself_and_it_comes_later() {
    let (mut p, served) = automatic("auto-music");
    begun(&mut p, &served);
    music_on_headphones(&mut p, true);
    let ended = ends(&mut p);
    served.held.store(false, SeqCst);
    settle(&mut p);
    assert!(ended && files(&p).is_empty(), "it goes on: {:?}", files(&p));
    assert!(!needs_wifi(&p));
    assert!(saved(&p).feeds[0].failed.is_empty(), "no fault of its");
    a_while(&mut p);
    assert!(files(&p).is_empty(), "none begins under the music");
    music_on_headphones(&mut p, false);
    a_while(&mut p);
    assert_eq!(files(&p).len(), 3, "later they come");
    assert_eq!(p.rt.ui.notice, "");
}

#[test]
fn music_on_the_plug_lets_an_episode_go_on() {
    let (mut p, served) = automatic("auto-music-plug");
    begun(&mut p, &served);
    p.rt.model.playback = PlaybackState::Playing;
    for _ in 0..100 {
        p.rt.podcasts_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    served.held.store(false, SeqCst);
    settle(&mut p);
    assert_eq!((files(&p).len(), served.count(".mp3")), (1, 1));
}

#[test]
fn an_episode_the_owner_asked_for_goes_on_under_the_music() {
    let (mut p, served) = automatic("auto-music-get");
    served.held.store(true, SeqCst);
    let wanted = number(&p, "five", "five 1");
    ask(&mut p, PodcastRequest::Get("five".into(), wanted));
    let end = Instant::now() + Duration::from_secs(20);
    while served.count("five1.mp3") == 0 {
        assert!(Instant::now() < end, "{:?}", p.rt.ui.podcasts);
        p.rt.podcasts_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    music_on_headphones(&mut p, true);
    for _ in 0..100 {
        p.rt.podcasts_tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    served.held.store(false, SeqCst);
    settle(&mut p);
    assert_eq!((files(&p).len(), served.count(".mp3")), (1, 1));
}
