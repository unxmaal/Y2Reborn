use super::*;
use reborn_core::Action;
use reborn_core::TypedAddress;

const DAY: i64 = 86_400;

fn feed_episode(n: i64, path: Option<&str>) -> Episode {
    Episode {
        number: n as u32,
        title: format!("E{n}"),
        published: Some(1_798_502_400 + n * DAY),
        seconds: Some(1801),
        bytes: Some(22_500_000),
        path: path.map(PathBuf::from),
        state: None,
    }
}
/// The show Tea: episode 1 only in the feed, 2 downloaded and in the library, 3 not in it yet, 4
/// on its way; and a file of the owner.
fn tea() -> (Ui, AppModel) {
    let mut m = AppModel::default();
    for (n, name) in ["2.mp3", "mine.mp3"].iter().enumerate() {
        m.library.tracks.push(Track {
            id: n as i64 + 1,
            title: (*name).into(),
            filename: (*name).into(),
            path: format!("/m/Podcasts/Tea/{name}").into(),
            source_id: "internal".into(),
            // Older than all of the feed's.
            mtime: n as i64,
            online: true,
            duration_ms: 1_800_000,
            book: true,
            podcast: true,
            ..Default::default()
        });
    }
    let mut ui = Ui::default();
    let mut loading = feed_episode(4, None);
    loading.state = Some("1 of 22 MB".into());
    ui.podcasts.shows = vec![Show {
        key: "tea".into(),
        name: "Tea".into(),
        auto: false,
        episodes: vec![
            loading,
            feed_episode(3, Some("/m/Podcasts/Tea/3.mp3")),
            feed_episode(2, Some("/m/Podcasts/Tea/2.mp3")),
            feed_episode(1, None),
        ],
    }];
    ui.podcasts.lists = vec!["/m/Podcasts/my.opml".into()];
    ui.podcasts.revision = 1;
    (ui, m)
}
fn rows(ui: &Ui, m: &AppModel) -> Vec<String> {
    let rows = ui.rows(m, &m.library.tracks).into_iter();
    rows.map(|r| format!("{}|{}", r.label, r.secondary))
        .collect()
}
fn select(ui: &mut Ui, m: &mut AppModel, label: &str) -> Effect {
    let rows = ui.rows(m, &m.library.tracks);
    let found = rows.iter().position(|r| r.label == label);
    m.navigation.focus = found.unwrap_or_else(|| panic!("{label} not in {rows:?}"));
    ui.model_action(m, Action::Select)
}
fn go(m: &mut AppModel, filter: &str) {
    m.screen = Screen::Audiobooks;
    m.navigation.filter = filter.into();
}

#[test]
fn a_feeds_episodes_stand_between_the_files_by_date() {
    let (mut ui, mut m) = tea();
    go(&mut m, PODCASTS);
    let list = rows(&ui, &m);
    assert_eq!(list[1], "Tea|2 new · 5 episodes");
    assert_eq!(select(&mut ui, &mut m, "Tea"), Effect::None);
    assert_eq!(
        rows(&ui, &m),
        [
            "E4|1 of 22 MB",
            "E3|Downloaded, being added",
            "2.mp3|30 min",
            "E1|Download · 30 Dec 2026 · 23 MB · 31 min",
            "mine.mp3|30 min",
            "Automatic Downloads|Off",
            "Remove Podcast|",
        ]
    );
    let get = Effect::Podcast(PodcastRequest::Get("tea".into(), 1));
    assert_eq!(select(&mut ui, &mut m, "E1"), get);
    ui.podcasts.shows[0].episodes.pop();
    assert_eq!(rows(&ui, &m).len(), 7, "kept until the view changed");
    ui.podcasts.revision += 1;
    assert_eq!(rows(&ui, &m).len(), 6);
}

#[test]
fn the_list_offers_what_can_be_done() {
    let (mut ui, mut m) = tea();
    go(&mut m, PODCASTS);
    let request = |r| Effect::Podcast(r);
    let after = "Heard Downloads|Deleted after a day".to_owned();
    assert!(rows(&ui, &m).contains(&after));
    assert_eq!(
        select(&mut ui, &mut m, "Heard Downloads"),
        Effect::SetPodcastsDeletePlayed(false)
    );
    m.settings.podcasts_delete_played = false;
    assert!(rows(&ui, &m).contains(&"Heard Downloads|Kept".to_owned()));
    let update = select(&mut ui, &mut m, "Look for New Episodes");
    assert_eq!(update, request(PodcastRequest::Update));
    let list = "/m/Podcasts/my.opml".into();
    let add = select(&mut ui, &mut m, "Add All in my.opml");
    assert_eq!(add, request(PodcastRequest::Read(list)));
    ui.podcasts.busy = Some("Downloading…".into());
    ui.podcasts.revision += 1;
    assert!(rows(&ui, &m).contains(&"Stop|Downloading…".to_owned()));
    let stop = select(&mut ui, &mut m, "Stop");
    assert_eq!(stop, request(PodcastRequest::Cancel));
}

#[test]
fn an_address_is_typed_and_checked() {
    let (mut ui, mut m) = tea();
    go(&mut m, PODCASTS);
    let tracks = m.library.tracks.clone();
    select(&mut ui, &mut m, "Add Podcast");
    for (text, effect) in [
        ("https://", Effect::None),
        (
            "https://a.example/f",
            Effect::Podcast(PodcastRequest::Add(TypedAddress(
                "https://a.example/f".into(),
            ))),
        ),
    ] {
        ui.keyboard.as_mut().unwrap().text = text.into();
        // A held Select is Done on the keyboard.
        assert_eq!(ui.entry(&mut m, &tracks, Action::ContextMenu), effect);
    }
    assert!(ui.keyboard.is_none());
}

#[test]
fn removing_and_deleting_ask_first_and_lead_back() {
    let (mut ui, mut m) = tea();
    go(&mut m, PODCASTS);
    select(&mut ui, &mut m, "Tea");
    let page = m.navigation.filter.clone();
    select(&mut ui, &mut m, "Remove Podcast");
    assert_eq!(crate::screens::screen_title(&m), "Remove Podcast?");
    assert_eq!(select(&mut ui, &mut m, "Keep"), Effect::None);
    assert_eq!(m.navigation.filter, page);
    select(&mut ui, &mut m, "Remove Podcast");
    let remove = Effect::Podcast(PodcastRequest::Remove("tea".into()));
    assert_eq!(select(&mut ui, &mut m, "Remove"), remove);
    assert_eq!(m.navigation.filter, PODCASTS);

    select(&mut ui, &mut m, "Tea");
    select(&mut ui, &mut m, "mine.mp3");
    assert_eq!(rows(&ui, &m), ["Play|"], "the owner's file has no Delete");
    Ui::back(&mut m);
    select(&mut ui, &mut m, "2.mp3");
    assert_eq!(rows(&ui, &m), ["Play|", "Delete|"]);
    select(&mut ui, &mut m, "Delete");
    let own = PodcastRequest::Delete("/m/Podcasts/Tea/2.mp3".into());
    assert_eq!(select(&mut ui, &mut m, "Delete"), Effect::Podcast(own));
    assert_eq!(
        (m.screen, &m.navigation.filter),
        (Screen::Audiobooks, &page)
    );

    let list = Path::new("/m/Podcasts/a:b.txt");
    Ui::ask_about_podcast_list(&mut m, list);
    let delete = Effect::Podcast(PodcastRequest::DeleteList(list.into()));
    assert_eq!(select(&mut ui, &mut m, "Delete the File"), delete);
}

#[test]
fn an_older_page_is_no_podcast_page() {
    for filter in ["", "series:x\u{1f}X", "tea"] {
        assert!(!is_podcasts(filter), "{filter}");
    }
    for filter in [PODCASTS, "series:show:tea\u{1f}Tea", "podcasts:ask:list:/x"] {
        assert!(is_podcasts(filter), "{filter}");
    }
}

#[test]
fn every_row_that_does_something_has_its_sign() {
    let (ui, mut m) = tea();
    for filter in [
        PODCASTS,
        "series:show:tea\u{1f}Tea",
        "podcasts:ask:remove:tea",
    ] {
        go(&mut m, filter);
        for row in ui.rows(&m, &m.library.tracks) {
            let own = row.key.starts_with("podcast_");
            assert_eq!(sign(&row.key).is_some(), own, "{row:?}");
        }
    }
}

#[test]
fn a_show_has_a_switch_for_automatic_downloads() {
    let (mut ui, mut m) = tea();
    go(&mut m, PODCASTS);
    select(&mut ui, &mut m, "Tea");
    let list = rows(&ui, &m);
    assert_eq!(list[list.len() - 2], "Automatic Downloads|Off");
    let want = |on| Effect::Podcast(PodcastRequest::ByItself("tea".into(), on));
    assert_eq!(select(&mut ui, &mut m, "Automatic Downloads"), want(true));
    ui.podcasts.shows[0].auto = true;
    ui.podcasts.revision += 1;
    let list = rows(&ui, &m);
    assert_eq!(
        list[list.len() - 2],
        "Automatic Downloads|Newest 3, on Wi-Fi"
    );
    assert_eq!(select(&mut ui, &mut m, "Automatic Downloads"), want(false));
}
