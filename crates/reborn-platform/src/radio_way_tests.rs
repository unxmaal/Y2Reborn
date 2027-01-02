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

/// An old Shoutcast server, and redirects whose page is long or never ends.
#[test]
fn old_and_odd_servers_play() {
    let _turn = STREAMS.lock().unwrap_or_else(|e| e.into_inner());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket = socket.unwrap();
            std::thread::spawn(move || {
                let mut request = [0; 2048];
                let n = socket.read(&mut request).unwrap_or(0);
                let answer = if request[..n].starts_with(b"GET /icy ") {
                    // Curl passes sound on by the 4 KiB.
                    let sound = "sound".repeat(4000);
                    format!("ICY 200 OK\r\ncontent-type:audio/mpeg\r\n\r\n{sound}")
                } else {
                    "HTTP/1.1 302 Found\r\nLocation: icy\r\n\r\n".to_owned()
                };
                let _ = socket.write_all(answer.as_bytes());
                // Open until the other side has enough; "/long" goes on sending.
                let long = request.starts_with(b"GET /long ");
                while long && socket.write_all(&[b'z'; 4096]).is_ok() {}
                let _ = socket.read(&mut request);
            });
        }
    });
    for path in ["icy", "open", "long"] {
        assert!(plays(&format!("http://out.test:{port}/{path}"), false));
    }
}

/// A name and password stay with the server they are for, and are no station's name.
#[test]
fn a_login_goes_to_its_own_server_only() {
    let _turn = STREAMS.lock().unwrap_or_else(|e| e.into_inner());
    let (port, asked) = server(vec![
        ("/a", to("b"), vec![]),
        ("/b", to("http://other.test:PORT/live"), vec![]),
        ("/live", sound(), b"sound".to_vec()),
    ]);
    let url = format!("http://me:geheim@out.test:{port}/a");
    assert!(plays(&url, true));
    let asked = asked.lock().unwrap();
    let sent = |i: usize| asked[i].contains("Authorization: Basic");
    assert_eq!([sent(0), sent(1), sent(2)], [true, true, false]);
    assert_eq!(parse_playlist(&url)[0].name, format!("out.test:{port}"));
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
