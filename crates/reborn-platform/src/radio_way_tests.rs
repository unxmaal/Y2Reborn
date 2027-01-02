//! Where a station's addresses may lead. `NET`: 127.0.0.1 is the internet, 127.0.0.2 the home network.
use super::*;
use crate::podcasts::tests::{server, to, NET};

fn sound() -> String {
    "200 OK\r\nContent-Type: audio/mpeg".into()
}
fn list() -> String {
    "200 OK\r\nContent-Type: audio/x-mpegurl".into()
}
/// All that comes of a station that fails, and why.
fn failed(url: &str, own: bool) -> String {
    let stream = Stream::start_from(NET, url, own).unwrap();
    let mut file = std::fs::File::from(stream.reader().try_clone_to_owned().unwrap());
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    assert!(bytes.is_empty());
    match stream.state() {
        StreamState::Failed(why) => why,
        state => panic!("{state:?}"),
    }
}
fn plays(url: &str, own: bool) -> bool {
    let stream = Stream::start_from(NET, url, own).unwrap();
    let mut file = std::fs::File::from(stream.reader().try_clone_to_owned().unwrap());
    let mut bytes = [0; 5];
    file.read_exact(&mut bytes).unwrap();
    &bytes == b"sound"
}

#[test]
fn a_station_at_home_plays_when_it_is_the_owners() {
    let _turn = STREAMS.lock().unwrap_or_else(|e| e.into_inner());
    let (port, asked) = server(vec![("/live", sound(), b"sound".to_vec())]);
    let url = format!("http://in.test:{port}/live");
    assert!(failed(&url, false).contains("your own network"));
    assert_eq!(asked.lock().unwrap().len(), 0, "nobody was asked");
    assert!(plays(&url, true));
    assert!(plays(&format!("http://out.test:{port}/live"), false));
}

#[test]
fn redirects_and_playlists_are_followed_but_not_into_the_home_network() {
    let _turn = STREAMS.lock().unwrap_or_else(|e| e.into_inner());
    let (port, asked) = server(vec![
        ("/a", to("/b"), b"moved".to_vec()),
        ("/b", to("http://other.test:PORT/live"), b"moved".to_vec()),
        ("/live", sound(), b"sound".to_vec()),
        ("/home", to("http://in.test:PORT/live"), vec![]),
        ("/round", to("/round"), vec![]),
        ("/file", to("file:///etc/hostname"), vec![]),
    ]);
    let out = |path: &str| format!("http://out.test:{port}{path}");
    assert!(plays(&out("/a"), false) && plays(&out("/a"), true));
    for own in [false, true] {
        let before = asked.lock().unwrap().len();
        assert!(failed(&out("/home"), own).contains("your own network"));
        assert_eq!(asked.lock().unwrap().len(), before + 1, "only the first");
    }
    assert!(failed(&out("/round"), false).contains("elsewhere"));
    assert!(failed(&out("/file"), false).contains("web address"));

    let named = |host: &str| format!("http://{host}:{port}/live\n").into_bytes();
    let (lists, _) = server(vec![
        ("/out.m3u", list(), named("out.test")),
        ("/in.m3u", list(), named("in.test")),
        ("/twin.m3u", list(), named("twin.test")),
    ]);
    let at = |host: &str, path: &str| format!("http://{host}:{lists}{path}");
    assert!(plays(&at("out.test", "/out.m3u"), false));
    assert!(plays(&at("in.test", "/out.m3u"), true));
    assert!(plays(&at("in.test", "/twin.m3u"), true), "the same device");
    for own in [false, true] {
        assert!(failed(&at("out.test", "/in.m3u"), own).contains("your own network"));
    }
}

/// The name server says nothing: the stop does not wait for it.
#[test]
fn a_silent_name_server_does_not_hold_the_stop() {
    let _turn = STREAMS.lock().unwrap_or_else(|e| e.into_inner());
    static SILENT: Mutex<()> = Mutex::new(());
    let silent = SILENT.lock().unwrap();
    let net = Net {
        look_up: |_, _| {
            drop(SILENT.lock());
            Err(Failure::NotFound)
        },
        ..NET
    };
    // Would never return.
    drop(Stream::start_from(net, "http://out.test/", false).unwrap());
    drop(silent);
}

/// Kept in the queue, a station of the directory is still not the owner's.
#[test]
fn the_queue_knows_whose_a_station_is() {
    let entry = serde_json::json!([{"stationuuid": "a-1", "name": "One", "url": "http://one/"}]);
    let listed = reborn_core::Track::radio(&stations(&entry)[0]);
    let own = reborn_core::Track::radio(&parse_playlist("http://one/")[0]);
    let kept = |track: &reborn_core::Track| -> reborn_core::Track {
        serde_json::from_str(&serde_json::to_string(track).unwrap()).unwrap()
    };
    assert!(!kept(&listed).is_own_station() && kept(&own).is_own_station());
}
