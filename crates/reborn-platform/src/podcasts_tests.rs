use super::*;
use crate::reach::{at_home, look_up, target};
use std::io::{BufRead, BufReader};
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::os::unix::fs::PermissionsExt;

/// 127.0.0.1 stands for the internet, 127.0.0.2 for the home network.
fn names(host: &str, _: u16) -> Result<Vec<IpAddr>, Failure> {
    let ip = |last| IpAddr::V4(Ipv4Addr::new(127, 0, 0, last));
    match host {
        "out.test" | "other.test" => Ok(vec![ip(1)]),
        "in.test" | "twin.test" => Ok(vec![ip(2)]),
        "both.test" => Ok(vec![ip(2), ip(1)]),
        "empty.test" => Ok(vec![]),
        _ => Err(Failure::NotFound),
    }
}
pub(crate) const NET: Net = Net {
    look_up: names,
    at_home: |ip| ip == IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)),
    curl: None,
};

pub(crate) type Asked = Arc<Mutex<Vec<String>>>;
/// Answers by path with (status and headers, body); what was asked, whole, and the port.
pub(crate) fn server(pages: Vec<(&'static str, String, Vec<u8>)>) -> (u16, Asked) {
    let listener = TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Asked::default();
    let seen = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = String::new();
            let mut lines = BufReader::new(stream.try_clone().unwrap());
            while lines.read_line(&mut request).unwrap() > 2 {}
            let path = request.split(' ').nth(1).unwrap_or("").to_owned();
            seen.lock().unwrap().push(request);
            let found = pages.iter().find(|p| path == p.0);
            let (head, body) = found.map_or(("404 Gone", &[][..]), |p| (&p.1, &p.2));
            let head = head.replace("PORT", &port.to_string());
            let _ = write!(stream, "HTTP/1.1 {head}\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(body);
        }
    });
    (port, asked)
}
pub(crate) fn to(place: &str) -> String {
    format!("302 Found\r\nLocation: {place}")
}
fn wanted(url: &str) -> Wanted<'_> {
    Wanted {
        url,
        typed: None,
        etag: "",
        most: 1000,
        episode: true,
        within: 0,
    }
}
fn get(net: Net, wanted: &Wanted) -> (Result<Got, Failure>, Vec<u8>) {
    let mut bytes = Vec::new();
    let body = Body::Memory(&mut bytes);
    let got = fetch(net, wanted, body, &Cancel::default(), &mut |_| {});
    (got, bytes)
}

#[test]
fn a_redirect_is_followed_and_only_the_last_body_is_kept() {
    let (port, asked) = server(vec![
        ("/a", to("/b"), b"moved".to_vec()),
        ("/b", to("http://other.test:PORT/c"), b"moved".to_vec()),
        ("/c", "200 OK\r\nETag: \"v\\1\"".into(), b"feed".to_vec()),
    ]);
    let url = format!("http://me:geheim@out.test:{port}/a");
    let (got, bytes) = get(NET, &wanted(&url));
    let got = got.unwrap();
    assert_eq!(
        (got.etag.as_str(), got.bytes, got.home),
        ("\"v\\1\"", 4, false)
    );
    assert_eq!(bytes, b"feed");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 3);
    assert!(
        asked[0].contains("Authorization: Basic"),
        "the first server"
    );
    let last = &asked[2];
    assert!(last.contains(&format!("Host: other.test:{port}")), "{last}");
    for secret in ["Authorization", "Referer", "geheim", "Cookie"] {
        assert!(!last.contains(secret), "{secret} went to another server");
    }
}

#[test]
fn nothing_from_outside_leads_into_the_home_network() {
    let page = |p, to| (p, to, vec![]);
    let (port, asked) = server(vec![
        page("/in", to("http://in.test:PORT/x")),
        page("/out", to("http://out.test:PORT/in")),
        ("/x", "200 OK".into(), b"router".to_vec()),
    ]);
    let ask = |place: &str, typed| {
        let url = format!("http://{place}");
        let wanted = Wanted {
            typed,
            ..wanted(&url)
        };
        get(NET, &wanted).0.map(|got| got.home)
    };
    let home = format!("in.test:{port}/x");
    assert_eq!(ask(&home, None), Err(Failure::Home), "from a feed");
    assert_eq!(
        ask(&home, Some("out.test")),
        Err(Failure::Home),
        "another typed"
    );
    assert_eq!(asked.lock().unwrap().len(), 0, "nobody was asked");
    assert_eq!(ask(&home, Some("in.test")), Ok(true), "typed");
    let away = format!("out.test:{port}/in");
    assert_eq!(ask(&away, None), Err(Failure::Home), "a redirect");
    let back = format!("in.test:{port}/out");
    assert_eq!(
        ask(&back, Some("in.test")),
        Err(Failure::Home),
        "out and back"
    );
    assert_eq!(
        ask(&away, Some("in.test")),
        Err(Failure::Home),
        "though typed"
    );
    assert_eq!(
        ask(&format!("both.test:{port}/x"), None),
        Ok(false),
        "the open one"
    );
}

#[test]
fn what_the_server_says_becomes_a_reason() {
    let (port, asked) = server(vec![
        ("/loop", to("/loop"), vec![]),
        ("/file", to("file:///etc/passwd"), vec![]),
        ("/big", "200 OK".into(), vec![1; 1001]),
        (
            "/told",
            "200 OK\r\nContent-Length: 5000".into(),
            vec![1; 10],
        ),
        (
            "/short",
            "200 OK\r\nContent-Length: 900".into(),
            vec![1; 10],
        ),
        ("/new", "304 Not Modified".into(), vec![]),
        ("/no", "403 No".into(), b"page".to_vec()),
    ]);
    for (path, reason) in [
        ("/loop", Failure::TooManyHops),
        ("/file", Failure::BadAddress),
        ("/big", Failure::TooBig),
        ("/told", Failure::TooBig),
        ("/short", Failure::CutOff),
        ("/new", Failure::Refused(304)),
        ("/no", Failure::Refused(403)),
        ("/gone", Failure::Refused(404)),
    ] {
        let url = format!("http://out.test:{port}{path}");
        assert_eq!(get(NET, &wanted(&url)).0, Err(reason), "{path}");
    }
    let asked = asked.lock().unwrap();
    let loops = asked.iter().filter(|r| r.contains("/loop")).count();
    assert_eq!(loops, MAX_HOPS + 1);
    let mut bytes = Vec::new();
    let read = pour(
        &mut &[1; 11][..],
        10,
        &mut Body::Memory(&mut bytes),
        &mut |_| {},
    );
    assert_eq!(
        (read, bytes.len()),
        (Err(Failure::TooBig), 10),
        "without curl's help"
    );
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = format!("http://out.test:{}/", free.local_addr().unwrap().port());
    drop(free);
    assert_eq!(get(NET, &wanted(&closed)).0, Err(Failure::NoAnswer));
    for host in ["empty.test", "nobody.test"] {
        let url = format!("http://{host}/");
        assert_eq!(get(NET, &wanted(&url)).0, Err(Failure::NotFound), "{host}");
    }
}

#[test]
fn of_a_large_feed_the_first_part_is_read() {
    let long = to(&format!("/big?{}", "s".repeat(5000)));
    let page = "200 OK\r\nETag: x".to_owned();
    let (port, asked) = server(vec![
        ("/f", long, vec![]),
        (
            "/f2",
            page,
            [[b'a'; 1000].as_slice(), &[b'b'; 900_000]].concat(),
        ),
    ]);
    let feed = |path: &str| {
        let url = format!("http://out.test:{port}{path}");
        let wanted = Wanted {
            episode: false,
            ..wanted(&url)
        };
        get(NET, &wanted)
    };
    let (got, bytes) = feed("/f2");
    let got = got.unwrap();
    assert_eq!((got.etag.as_str(), got.bytes), ("x", 1000));
    assert_eq!(bytes, [b'a'; 1000]);
    assert_eq!(feed("/f").0, Err(Failure::Refused(404)));
    let asked = asked.lock().unwrap();
    assert!(asked[0].contains("Accept-Encoding: ") && asked[0].contains("gzip"));
    assert!(
        asked[2].contains(&"s".repeat(5000)),
        "a long address is followed"
    );
}

#[test]
fn an_unchanged_feed_is_not_sent_again() {
    let (port, asked) = server(vec![("/f", "304 Not Modified".into(), vec![])]);
    let url = format!("http://out.test:{port}/f");
    let wanted = Wanted {
        etag: "W/\"a\\b\"",
        ..wanted(&url)
    };
    let (got, bytes) = get(NET, &wanted);
    let got = got.unwrap();
    assert!(got.unchanged && bytes.is_empty());
    assert_eq!(got.etag, "W/\"a\\b\"");
    assert!(asked.lock().unwrap()[0].contains("If-None-Match: W/\"a\\b\"\r\n"));
}

#[test]
fn a_file_is_written_and_a_cancel_ends_the_fetch() {
    let (port, asked) = server(vec![
        ("/a", to("/b"), vec![7; 900]),
        ("/b", "200 OK\r\nContent-Length: 1000".into(), vec![1; 500]),
        ("/c", "200 OK".into(), vec![2; 500]),
    ]);
    let path = scratch("file").join("part");
    let mut file = File::create(&path).unwrap();
    let url = format!("http://out.test:{port}/a");
    let cancel = Cancel::default();
    let stop = cancel.clone();
    let mut enough = |bytes| {
        if bytes == 500 {
            stop.cancel();
        }
    };
    let body = Body::File(&mut file);
    let got = fetch(NET, &wanted(&url), body, &cancel, &mut enough);
    assert_eq!(got, Err(Failure::Cancelled));
    let url = format!("http://out.test:{port}/c");
    let body = Body::File(&mut file);
    let again = fetch(NET, &wanted(&url), body, &cancel, &mut |_| {});
    assert_eq!(again, Err(Failure::Cancelled), "none after it");
    let asked = asked.lock().unwrap().len();
    assert_eq!(asked, 2, "the server never heard of it");
    let body = Body::File(&mut file);
    fetch(NET, &wanted(&url), body, &Cancel::default(), &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), [2; 500], "nothing of before");
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("reborn-feeds-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
/// A curl that notes its arguments and its input, and answers with `told` and a status.
fn fake(name: &str, told: &str, status: u8) -> (Net, PathBuf) {
    let dir = scratch(name);
    let d = dir.display();
    let script = format!(
        "#!/bin/sh\necho \"$@\" >>{d}/arguments\ncat >>{d}/input\nprintf '{told}' >&2\nexit {status}\n"
    );
    let curl = dir.join("curl");
    std::fs::write(&curl, script).unwrap();
    std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
    let curl: &'static str = Box::leak(curl.display().to_string().into_boxed_str());
    let net = Net {
        curl: Some(curl),
        ..NET
    };
    (net, dir)
}

#[test]
fn no_value_adds_a_line_to_curls_settings() {
    let (port, asked) = server(vec![("/f", "200 OK".into(), vec![])]);
    let url = format!("http://out.test:{port}/f");
    for etag in ["x\"\noutput = \"/tmp/x", "x\rurl = y", "\0", "\u{85}"] {
        let wanted = Wanted {
            etag,
            ..wanted(&url)
        };
        assert_eq!(get(NET, &wanted).0, Err(Failure::BadAddress), "{etag:?}");
    }
    assert_eq!(asked.lock().unwrap().len(), 0);
}

#[test]
fn https_never_becomes_http() {
    let (net, _) = fake("down", "302\\n\\nhttp://out.test/x\\n", 0);
    let got = get(net, &wanted("https://out.test/")).0;
    assert_eq!(got, Err(Failure::Unprotected));
}

#[test]
fn an_address_is_in_no_argument_and_no_reason() {
    let secret = "s3cret-token";
    let url = format!("https://me:{secret}@out.test/{secret}?k={secret}");
    for (status, reason) in [
        (6, Failure::NotFound),
        (22, Failure::Refused(0)),
        (28, Failure::NoAnswer),
        (56, Failure::CutOff),
        (60, Failure::Certificate),
    ] {
        let (net, dir) = fake(&format!("secret-{status}"), "", status);
        let error = get(net, &wanted(&url)).0.unwrap_err();
        assert_eq!(error, reason);
        let shown = format!("{error:?} {} {}", error.text(true), error.text(false));
        assert!(!shown.contains(secret), "{shown}");
        let read = |name| std::fs::read_to_string(dir.join(name)).unwrap();
        assert!(!read("arguments").contains(secret));
        let input = read("input");
        assert!(input.contains(&url), "{input}");
        assert!(
            input.contains("connect-to = \"::checked.invalid:443\"")
                && input.contains("resolve = \"checked.invalid:443:127.0.0.1\""),
            "{input}"
        );
    }
    assert!(Failure::Certificate.text(false).contains("date"));
    assert!(!Failure::Certificate.text(true).contains("date"));
}

#[test]
fn an_address_is_read_as_curl_reads_it_or_not_at_all() {
    let read = |url| target(url).map(|t| (t.host, t.port));
    for (url, host, port) in [
        ("http://A.example", "a.example", 80),
        ("https://a.example?x@b.example", "a.example", 443),
        ("https://u:p@a.example:8443/x", "a.example", 8443),
        ("http://[2001:db8::1]:81/", "[2001:db8::1]", 81),
        ("http://2130706433/", "2130706433", 80),
    ] {
        assert_eq!(read(url), Some((host.to_owned(), port)), "{url}");
    }
    for url in [
        "http://a.example\\@in.test/",
        "http://a@b@in.test/",
        "http://-o/",
        "http://a:0/",
        "http://a:99999/",
        "http://a:b:80/",
        "http://[::1/",
        "http://[x]/",
        "http://[::1]80/",
        "http://ä.example/",
        "http://a%2eb/",
        "http://@/",
        "ftp://a/",
    ] {
        assert_eq!(read(url), None, "{url}");
    }
}

#[test]
fn addresses_at_home() {
    for ip in [
        "0.0.0.0",
        "10.1.2.3",
        "100.64.0.1",
        "100.127.255.255",
        "127.0.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.0.0.1",
        "192.168.8.1",
        "198.18.0.1",
        "198.19.0.1",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:192.168.0.1",
        "::192.168.0.1",
        "64:ff9b::a00:1",
        "2002:c0a8:1::",
        "2001:0:1::1",
        "fc00::1",
        "fd12::1",
        "fe80::1",
        "fec0::1",
        "ff02::1",
    ] {
        assert!(at_home(ip.parse().unwrap()), "{ip}");
    }
    for ip in [
        "1.1.1.1",
        "100.63.0.1",
        "100.128.0.1",
        "172.15.0.1",
        "172.32.0.1",
        "192.167.0.1",
        "198.17.0.1",
        "198.20.0.1",
        "223.255.255.255",
        "2606:4700::1111",
        "::ffff:1.1.1.1",
        "64:ff9b::101:101",
        "2002:101:101::1",
    ] {
        assert!(!at_home(ip.parse().unwrap()), "{ip}");
    }
    assert_eq!(
        look_up("[::1]", 80).unwrap(),
        ["::1".parse::<IpAddr>().unwrap()]
    );
    assert_eq!(
        look_up("2130706433", 80).unwrap(),
        ["127.0.0.1".parse::<IpAddr>().unwrap()]
    );
}

#[test]
fn a_file_is_what_its_first_bytes_say() {
    for (first, name) in [
        (&b"ID3\x04"[..], Some("mp3")),
        (b"\xff\xfb\x90", Some("mp3")),
        (b"\xff\xf1\x50", Some("aac")),
        (b"\0\0\0\x20ftypM4A ", Some("m4a")),
        (b"OggS\0\0\0\0OpusHead", Some("opus")),
        (b"OggS\0\0\0\0\x01vorbis", Some("ogg")),
        (b"fLaC", Some("flac")),
        (b"RIFF\0\0\0\0WAVE", Some("wav")),
        (b"<!doctype html>", None),
        (b"\x7fELF", None),
        (b"", None),
    ] {
        assert_eq!(ending(first), name, "{first:?}");
    }
}

#[test]
fn an_episode_is_saved_whole_or_not_at_all() {
    let (port, _) = server(vec![
        ("/good", "200 OK".into(), b"ID3 sound".to_vec()),
        ("/page", "200 OK".into(), b"<html>".to_vec()),
        (
            "/short",
            "200 OK\r\nContent-Length: 900".into(),
            b"ID3".to_vec(),
        ),
    ]);
    let folder = scratch("save").join("Podcasts/Tea");
    let get = |path: &str, name: &str| {
        let url = format!("http://out.test:{port}{path}");
        save(
            NET,
            &wanted(&url),
            &folder,
            name,
            &Cancel::default(),
            &mut |_| {},
        )
    };
    let files = || {
        let mut names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    assert_eq!(get("/page", "a"), Err(Failure::NoSound));
    assert_eq!(get("/short", "a"), Err(Failure::CutOff));
    assert!(files().is_empty());
    std::fs::write(folder.join(".old.y2part"), "x").unwrap();
    let saved = get("/good", "a").unwrap();
    assert_eq!((saved.path.clone(), saved.bytes), (folder.join("a.mp3"), 9));
    assert_eq!(files(), ["a.mp3"], "and what a loss of power left is gone");
    std::fs::write(folder.join("mine.mp3"), "the owner's").unwrap();
    assert_eq!(get("/good", "mine"), Err(Failure::Exists));
    assert_eq!(
        std::fs::read(folder.join("mine.mp3")).unwrap(),
        b"the owner's"
    );
}

#[test]
fn only_what_the_player_wrote_is_deleted() {
    let folder = scratch("delete");
    let file = |name: &str, bytes| Download {
        path: folder.join(name),
        bytes,
        ..Default::default()
    };
    std::fs::write(folder.join("own.mp3"), "12345").unwrap();
    std::fs::write(folder.join("changed.mp3"), "123456").unwrap();
    std::fs::create_dir(folder.join("dir.mp3")).unwrap();
    std::os::unix::fs::symlink(folder.join("changed.mp3"), folder.join("link.mp3")).unwrap();
    let names = ["own.mp3", "changed.mp3", "dir.mp3", "link.mp3", "gone.mp3"];
    let files = names.map(|name| file(name, 5));
    let here = Here {
        inside: folder.clone(),
        card: None,
    };
    let known = delete(&files, &here).len();
    assert_eq!(known, 5, "none is asked about again");
    let left = |name: &str| folder.join(name).symlink_metadata().is_ok();
    assert_eq!(names.map(left), [false, true, true, true, false]);
}

#[test]
fn only_the_card_it_is_on_says_that_an_episode_is_gone() {
    let card = scratch("whose-card");
    std::fs::write(card.join("here.mp3"), "12345").unwrap();
    std::fs::write(card.join("changed.mp3"), "123456").unwrap();
    let here = |card: Option<(&Path, Option<&str>)>| Here {
        inside: "/nowhere".into(),
        card: card.map(|(root, id)| (root.to_owned(), id.map(str::to_owned))),
    };
    let (a, b) = (
        here(Some((&card, Some("A")))),
        here(Some((&card, Some("B")))),
    );
    let unknown = here(Some((&card, None)));
    let gone = |here: &Here, name: &str, card_of: Option<&str>| {
        let file = Download {
            path: card.join(name),
            bytes: 5,
            card: card_of.map(str::to_owned),
            ..Default::default()
        };
        delete(&[file], here).len() == 1
    };
    for name in ["here.mp3", "changed.mp3", "gone.mp3"] {
        for here in [&b, &unknown, &here(None)] {
            assert!(!gone(here, name, Some("A")), "{name}");
        }
    }
    // Not noted: a file that is not there, or not the same, may be on another card.
    for here in [&a, &unknown, &here(None)] {
        assert!(!gone(here, "gone.mp3", None) && !gone(here, "changed.mp3", None));
    }
    assert!(gone(&a, "gone.mp3", Some("A")) && gone(&a, "changed.mp3", Some("A")));
    assert!(card.join("here.mp3").exists() && card.join("changed.mp3").exists());
    assert!(gone(&a, "here.mp3", None) && !card.join("here.mp3").exists());
    // Pulled: the place is empty.
    std::fs::remove_file(card.join("changed.mp3")).unwrap();
    assert!(!gone(&a, "gone.mp3", Some("A")));
}
