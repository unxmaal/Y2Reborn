use super::*;
use crate::cpu_time::cpu_time;
use crate::tests::app;
use reborn_core::playlist::{Playlist, PlaylistEntry};
use reborn_core::{AlbumOrder, ArtistAlbums};

fn song(i: usize, title: &str, artist: &str, album: &str) -> Track {
    Track {
        id: i as i64,
        source_id: "sd".into(),
        title: title.into(),
        artist: artist.into(),
        album: album.into(),
        album_artist: artist.split(" feat. ").next().unwrap_or("").into(),
        track: (i % 11) as u32,
        year: [0, 1999, 1987, 2004, 1970][i / 33 % 5],
        path: format!("/media/sd/{i:06}.mp3").into(),
        filename: format!("{i:06}.mp3"),
        online: true,
        ..Default::default()
    }
}
/// Made-up songs out of order, eleven on an album.
fn songs(n: usize) -> Vec<Track> {
    let words = [
        "The Lamp", "a Kite", "Élan", "Zebra", "an Oak", "moss", "1999",
    ];
    (0..n)
        .map(|i| {
            let (at, album) = (i * 7919 % n, i / 11);
            let artist = format!("{} {}", words[album % 5], album % (n / 100 + 1));
            let title = format!("{} {at}", words[at % 7]);
            let name = format!("{} {}", words[album % 7], album * 31 % (n / 11 + 1));
            let guest = if i % 23 == 0 { " feat. Guest" } else { "" };
            song(i, &title, &format!("{artist}{guest}"), &name)
        })
        .collect()
}
fn model(tracks: Vec<Track>) -> AppModel {
    let mut m = app(Screen::Home);
    crate::replace_library(&mut m.library.tracks, tracks);
    m
}
fn playlist(name: &str, songs: impl Iterator<Item = usize>) -> Playlist {
    Playlist {
        path: format!("/media/sd/Playlists/{name}.m3u8").into(),
        name: name.into(),
        entries: songs
            .map(|i| PlaylistEntry {
                location: format!("../{i:06}.mp3"),
                info: None,
                extra: vec![],
            })
            .collect(),
        ..Default::default()
    }
}
/// The answer once the list is made.
fn wait<T>(
    car: &mut CarLists,
    ui: &Ui,
    m: &AppModel,
    mut ask: impl FnMut(&mut CarLists) -> Answer<T>,
) -> T {
    for _ in 0..3 {
        match ask(car) {
            Answer::Ready(value) => return value,
            Answer::Later => while car.step(ui, m) {},
            Answer::Changed => panic!("changed"),
            Answer::Gone => panic!("gone"),
        }
    }
    panic!("never ready")
}
fn all(car: &mut CarLists, ui: &Ui, m: &AppModel, folder: u16) -> Vec<Line> {
    let rows = wait(car, ui, m, |c| c.rows(ui, m, folder)).rows;
    let mut lines = vec![];
    while lines.len() < rows as usize {
        let start = lines.len() as u32;
        let page = wait(car, ui, m, |c| c.page(ui, m, folder, start, 1000));
        assert!(!page.is_empty() && page.len() <= PAGE);
        lines.extend(page);
    }
    lines
}
fn names(car: &mut CarLists, ui: &Ui, m: &AppModel, folder: u16) -> Vec<String> {
    all(car, ui, m, folder)
        .into_iter()
        .map(|l| l.name)
        .collect()
}
fn enter(car: &mut CarLists, ui: &Ui, m: &AppModel, folder: u16, name: &str) -> u16 {
    let row = all(car, ui, m, folder).into_iter().find(|l| l.name == name);
    let uid = row.unwrap_or_else(|| panic!("no {name}")).uid;
    wait(car, ui, m, |c| c.open(ui, m, uid)).folder
}

#[test]
fn a_car_sees_the_players_own_order() {
    let mut m = model(songs(3000));
    for t in m.library.tracks.iter_mut().skip(1000).take(60) {
        (t.compilation, t.album_artist) = (true, String::new());
        t.artist.push_str(" Alone");
    }
    m.library.tracks[7].book = true;
    m.library.tracks[8].online = false;
    let mut seen = std::collections::BTreeSet::new();
    for order in [AlbumOrder::Title, AlbumOrder::Artist] {
        for within in [
            ArtistAlbums::OldestFirst,
            ArtistAlbums::NewestFirst,
            ArtistAlbums::Title,
        ] {
            for who in [ArtistsList::All, ArtistsList::AlbumArtists] {
                for guests in [true, false] {
                    (m.settings.album_order, m.settings.artist_albums) = (order, within);
                    (m.settings.artists_list, m.settings.compilation_artists) = (who, guests);
                    let (sliced, page) = (Ui::default(), Ui::default());
                    let (mut slow, mut fast) = (CarLists::new(7), CarLists::new(7));
                    for (folder, screen) in [
                        (3, Screen::Albums),
                        (4, Screen::Artists),
                        (5, Screen::Tracks),
                    ] {
                        page.catalog
                            .borrow_mut()
                            .prewarm(&m, &m.library.tracks, screen);
                        let lines = all(&mut slow, &sliced, &m, folder);
                        assert_eq!(lines, all(&mut fast, &page, &m, folder), "{screen:?}");
                        assert!(fast.making.is_none() && lines.len() > 20);
                        let names: Vec<String> = lines.into_iter().map(|l| l.name).collect();
                        seen.insert((folder, names));
                    }
                }
            }
        }
    }
    let lists = [3, 4, 5].map(|f| seen.iter().filter(|(folder, _)| *folder == f).count());
    assert_eq!(lists, [4, 3, 1], "each setting makes a list of its own");
}

#[test]
fn an_old_number_never_means_another_song() {
    let mut ui = Ui::default();
    let mut m = model(songs(300));
    let mut car = CarLists::new(u16::MAX);
    let old = all(&mut car, &ui, &m, 5)[4].clone();
    assert_eq!(old.uid, (0xffff << 48) | (5 << 32) | 4);
    assert_eq!(car.line(&ui, &m, old.uid), Answer::Ready(old.clone()));
    assert_eq!(car.line(&ui, &m, old.uid + 1000), Answer::Gone);
    assert_eq!(
        car.open(&ui, &m, old.uid),
        Answer::Gone,
        "a song is no folder"
    );
    let mut before = car.counter(&ui, &m);
    let mut turned = |car: &mut CarLists, ui: &Ui, m: &AppModel, what: &str| {
        assert_eq!(car.line(ui, m, old.uid), Answer::Changed, "{what}");
        let now = car.counter(ui, m);
        assert!(now != before && now != 0, "{what}");
        before = now;
    };
    let again = m.library.tracks.clone();
    crate::replace_library(&mut m.library.tracks, again);
    turned(&mut car, &ui, &m, "a library read again");
    ui.playlists.set_lists(vec![playlist("One", 0..3)]);
    turned(&mut car, &ui, &m, "a playlist");
    m.settings.album_order = AlbumOrder::Artist;
    turned(&mut car, &ui, &m, "the order of albums");
    m.settings.artists_list = ArtistsList::AlbumArtists;
    turned(&mut car, &ui, &m, "who Artists lists");
    m.settings.playlist_order = vec!["x".into()];
    turned(&mut car, &ui, &m, "the order of playlists");
}

#[test]
fn a_list_under_way_ends_with_the_library_it_was_for() {
    let ui = Ui::default();
    let mut m = model(songs(3000));
    let mut car = CarLists::new(1);
    assert_eq!(car.rows(&ui, &m, 5), Answer::Later);
    assert!(car.step(&ui, &m));
    crate::replace_library(&mut m.library.tracks, songs(40));
    assert!(!car.step(&ui, &m), "nothing is left to do");
    assert_eq!(all(&mut car, &ui, &m, 5).len(), 40);
    assert_eq!(car.rows(&ui, &m, 3), Answer::Later);
    car.stop();
    assert!(!car.step(&ui, &m));
}

#[test]
fn playlists_and_the_smart_ones_without_books() {
    let mut ui = Ui::default();
    let mut tracks = songs(300);
    (tracks[2].book, tracks[3].codec) = (true, "h264/aac".into());
    let mut m = model(tracks);
    ui.playlists
        .set_lists(vec![playlist("Mix", 0..6), playlist("Away", 900..903)]);
    let mut car = CarLists::new(1);
    assert_eq!(
        names(&mut car, &ui, &m, 0),
        ["Playlists", "Albums", "Artists", "Songs"]
    );
    assert_eq!(
        names(&mut car, &ui, &m, 1),
        ["Smart Playlists", "Away", "Mix"]
    );
    let mix = enter(&mut car, &ui, &m, 1, "Mix");
    let kinds: Vec<Kind> = all(&mut car, &ui, &m, mix).iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [0, 1, 4, 5].map(Kind::Song));
    let away = enter(&mut car, &ui, &m, 1, "Away");
    assert!(all(&mut car, &ui, &m, away).is_empty());
    assert_eq!(enter(&mut car, &ui, &m, 1, "Smart Playlists"), 2);
    let ready = ["My Top Rated", "Top 25 Most Played", "Never Played"];
    assert_eq!(names(&mut car, &ui, &m, 2), ready);
    let rated = enter(&mut car, &ui, &m, 2, "My Top Rated");
    assert!(all(&mut car, &ui, &m, rated).is_empty());
    let t = m.library.tracks[9].clone();
    m.marks.rate(&t, 5);
    assert!(
        all(&mut car, &ui, &m, rated).is_empty(),
        "the open list stays as it was"
    );
    let again = enter(&mut car, &ui, &m, 2, "My Top Rated");
    assert_ne!(again, rated);
    assert_eq!(all(&mut car, &ui, &m, again)[0].kind, Kind::Song(9));
    let Answer::Ready(up) = car.parent(&ui, &m, again) else {
        panic!()
    };
    assert_eq!((up.folder, car.parent(&ui, &m, 0)), (2, Answer::Gone));
}

#[test]
fn only_the_last_folders_and_lists_are_kept() {
    let ui = Ui::default();
    let m = model(songs(6000));
    let mut car = CarLists::new(1);
    let albums = all(&mut car, &ui, &m, 3);
    let mut opened = vec![];
    for a in albums.iter().take(FOLDERS + 3) {
        opened.push(wait(&mut car, &ui, &m, |c| c.open(&ui, &m, a.uid)).folder);
        // Its first album is in use all the time and stays.
        assert!(matches!(car.rows(&ui, &m, opened[0]), Answer::Ready(_)));
    }
    assert_eq!(car.opened.len(), FOLDERS);
    assert_eq!(car.rows(&ui, &m, opened[1]), Answer::Gone);
    assert_eq!(car.parent(&ui, &m, opened[1]), Answer::Gone);
    assert!(car.kept.iter().filter(|(p, _)| p.single()).count() <= SINGLES);
    let Answer::Ready(same) = car.open(&ui, &m, albums[9].uid) else {
        panic!()
    };
    assert_eq!(
        same.folder, opened[9],
        "a folder opened again keeps its number"
    );
    // A list made again would hold other songs under its old numbers.
    let rated = enter(&mut car, &ui, &m, 2, "Never Played");
    for a in &albums[20..20 + SINGLES] {
        wait(&mut car, &ui, &m, |c| c.open(&ui, &m, a.uid));
    }
    assert_eq!(car.rows(&ui, &m, rated), Answer::Gone);
}

#[test]
fn an_artist_opens_on_albums_and_an_album_on_its_songs() {
    let ui = Ui::default();
    let tracks = (0..4).map(|i| song(i, &format!("T{i}"), "Ann", ["B", "A"][i / 2]));
    let mut m = model(tracks.collect());
    (m.library.tracks[0].year, m.library.tracks[2].year) = (1980, 1990);
    let mut car = CarLists::new(1);
    let ann = enter(&mut car, &ui, &m, 4, "Ann");
    assert_eq!(names(&mut car, &ui, &m, ann), ["B", "A"]);
    let a = enter(&mut car, &ui, &m, ann, "A");
    assert_eq!(names(&mut car, &ui, &m, a), ["T2", "T3"]);
    let Answer::Ready(up) = car.parent(&ui, &m, a) else {
        panic!()
    };
    assert_eq!(up.folder, ann);
}

#[test]
fn a_name_is_cut_between_characters_and_has_no_control_characters() {
    assert_eq!(clean("a\u{0}b\nc\u{9b}"), "abc");
    assert_eq!(clean(" \r\n"), "Unknown");
    let long = clean(&"é☺".repeat(100));
    assert!(long.len() <= NAME && long.len() > NAME - 4 && "é☺".repeat(100).starts_with(&long));
}

/// A page on the player makes its list in one go; a car's list takes no slice near that long.
#[test]
fn a_big_list_never_holds_the_loop_as_long_as_the_players_page() {
    for n in [120_000, 250_000] {
        let mut ui = Ui::default();
        let m = model(songs(n));
        ui.playlists
            .set_lists(vec![playlist("Long", (0..20_000).map(|i| i * 5))]);
        let mut car = CarLists::new(1);
        let long = all(&mut car, &ui, &m, 1)[1].uid;
        for (folder, screen) in [
            (5, Screen::Tracks),
            (3, Screen::Albums),
            (4, Screen::Artists),
            (9, Screen::Playlist),
        ] {
            let other = Ui::default();
            let page = match screen {
                Screen::Playlist => {
                    cpu_time(|| {
                        other
                            .facts(&m.library.tracks, &ui.playlists.lists[0])
                            .playable
                            .len()
                    })
                    .1
                }
                _ => {
                    cpu_time(|| {
                        other
                            .catalog
                            .borrow_mut()
                            .prewarm(&m, &m.library.tracks, screen)
                    })
                    .1
                }
            };
            let ask = |car: &mut CarLists| match screen {
                Screen::Playlist => car.open(&ui, &m, long),
                _ => car.rows(&ui, &m, folder),
            };
            let (first, asked) = cpu_time(|| ask(&mut car));
            assert_eq!(first, Answer::Later);
            let mut slices = vec![asked];
            loop {
                let (more, took) = cpu_time(|| car.step(&ui, &m));
                slices.push(took);
                if !more {
                    break;
                }
            }
            let (ready, took) = cpu_time(|| ask(&mut car));
            let Answer::Ready(opened) = ready else {
                panic!("{ready:?}")
            };
            let (_, paged) = cpu_time(|| car.page(&ui, &m, opened.folder, opened.rows - 64, 64));
            slices.extend([took, paged]);
            let total: f64 = slices.iter().sum();
            let count = slices.len();
            assert!(count > n / SLICE, "{count} slices");
            slices.sort_by(f64::total_cmp);
            let longest = slices[count - 1];
            eprintln!(
                "{n} {screen:?}: {} rows; page {:.1} ms; car {count} slices, {:.1} ms, longest {:.2} {:.2} {:.2} ms, a page {:.3} ms",
                opened.rows, page * 1e3, total * 1e3, longest * 1e3, slices[count - 2] * 1e3, slices[count - 3] * 1e3, paged * 1e3
            );
            assert!(longest < page / 4.0, "{screen:?}: {longest} of {page}");
        }
        let bytes: usize = (car.kept.iter())
            .map(|(_, list)| match list {
                List::Tracks(rows) | List::Albums(rows) => rows.capacity() * 4,
                List::Artists(rows) => {
                    rows.capacity() * 16 + rows.iter().map(|r| r.len()).sum::<usize>()
                }
                List::Menu(_) => 0,
            })
            .sum();
        eprintln!("{n}: {bytes} bytes of lists");
        assert!(bytes < n * 16, "{bytes}");
    }
}
