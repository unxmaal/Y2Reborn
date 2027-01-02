use super::*;

fn names(host: &str, _: u16) -> Result<Vec<IpAddr>, Failure> {
    let list: &[&str] = match host {
        "out.test" => &["9.9.9.9"],
        "two.test" => &["2001:db8::1", "9.9.9.9", "192.168.8.1", "8.8.8.8"],
        "nas.test" | "box.test" => &["192.168.8.2"],
        "router.test" => &["192.168.8.1"],
        _ => return Err(Failure::NotFound),
    };
    Ok(list.iter().map(|ip| ip.parse().unwrap()).collect())
}
fn step(trail: &mut Trail, url: &str) -> Result<Vec<String>, Failure> {
    let place = trail.step(at_home, &names, url)?;
    Ok(place.addresses.iter().map(IpAddr::to_string).collect())
}

#[test]
fn https_falls_back_to_http_only_for_sound() {
    let mut trail = Trail::new(None);
    for url in ["http://out.test/", "https://out.test/"] {
        assert!(step(&mut trail, url).is_ok());
        assert!(step(&mut trail.clone().plain(), "http://out.test/").is_ok());
    }
    assert_eq!(
        step(&mut trail, "http://out.test/"),
        Err(Failure::Unprotected)
    );
    let home = "http://router.test/";
    assert_eq!(step(&mut trail.plain(), home), Err(Failure::Home));
}

#[test]
fn the_typed_device_may_be_at_home_and_no_other() {
    let mut trail = Trail::new(Some("nas.test"));
    assert!(step(&mut trail.clone(), "http://box.test/").is_err());
    assert!(step(&mut trail, "http://nas.test/").is_ok());
    assert!(
        step(&mut trail, "http://box.test:8000/").is_ok(),
        "the same"
    );
    assert_eq!(step(&mut trail, "http://router.test/"), Err(Failure::Home));
    assert!(step(&mut trail, "http://out.test/").is_ok());
    for url in ["http://nas.test/", "http://box.test/"] {
        assert_eq!(step(&mut trail, url), Err(Failure::Home), "once outside");
    }
}

#[test]
fn every_address_of_a_host_that_may_be_asked_is_known_to_curl() {
    let mut trail = Trail::new(None);
    let to = trail
        .step(at_home, &names, "https://two.test:8443/")
        .unwrap();
    assert!(!to.home);
    let config = config("https://two.test:8443/", &to, "").unwrap();
    let pinned = "resolve = \"checked.invalid:8443:[2001:db8::1],9.9.9.9,8.8.8.8\"\n";
    assert!(config.contains(pinned), "{config}");
    assert!(config.contains("connect-to = \"::checked.invalid:8443\"\n"));
}

#[test]
fn the_players_own_ipv6_network_is_home() {
    let interfaces = "00000000000000000000000000000001 01 80 10 80       lo\n\
        20010db8000100020000000000000005 03 40 00 00    wlan0\nnonsense\n";
    let own = |ip: &str| in_a_network_of(interfaces, ip.parse().unwrap());
    assert!(own("2001:db8:1:2::5") && own("2001:db8:1:2:ffff::1") && own("::1"));
    assert!(!own("2001:db8:1:3::5") && !own("::2"));
    assert!(in_own_network("127.0.0.1".parse().unwrap()));
    assert!(!in_own_network("9.9.9.9".parse().unwrap()));
}

#[test]
fn a_location_is_read_from_where_it_was_sent() {
    let from = "http://me:geheim@out.test:81/a/b?x=/y";
    for (location, whole) in [
        ("https://other.test/z", "https://other.test/z"),
        ("//other.test/z", "http://other.test/z"),
        (
            "/z?u=http://v/",
            "http://me:geheim@out.test:81/z?u=http://v/",
        ),
        ("z", "http://me:geheim@out.test:81/a/z"),
        ("../z", "http://me:geheim@out.test:81/a/../z"),
        ("?z", "http://me:geheim@out.test:81/a/b?z"),
        ("/my song?a b", "http://me:geheim@out.test:81/my%20song?a+b"),
        ("file:///etc/passwd", "file:///etc/passwd"),
    ] {
        assert_eq!(follow(from, location), whole);
    }
    assert_eq!(follow("http://out.test", "z"), "http://out.test/z");
}
