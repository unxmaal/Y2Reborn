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
fn step(trail: &mut Trail, url: &str, turn: usize) -> Result<String, Failure> {
    trail
        .step(at_home, &names, url, turn)
        .map(|(to, _)| to.to_string())
}

#[test]
fn https_never_falls_back_to_http() {
    let mut trail = Trail::new(None);
    assert!(step(&mut trail, "http://out.test/", 0).is_ok());
    assert!(step(&mut trail, "https://out.test/", 0).is_ok());
    let plain = "http://out.test/";
    assert_eq!(step(&mut trail, plain, 0), Err(Failure::Unprotected));
    // A list names its stations itself, and most are plain.
    assert!(step(&mut trail.listed(), plain, 0).is_ok());
}

#[test]
fn the_typed_device_may_be_at_home_and_no_other() {
    let mut trail = Trail::new(Some("nas.test"));
    assert!(step(&mut trail.clone(), "http://box.test/", 0).is_err());
    assert!(step(&mut trail, "http://nas.test/", 0).is_ok());
    assert!(
        step(&mut trail, "http://box.test:8000/", 0).is_ok(),
        "the same"
    );
    assert_eq!(
        step(&mut trail, "http://router.test/", 0),
        Err(Failure::Home)
    );
    assert!(step(&mut trail, "http://out.test/", 0).is_ok());
    let mut trail = trail.listed();
    for url in ["http://nas.test/", "http://box.test/"] {
        assert_eq!(step(&mut trail, url, 0), Err(Failure::Home), "once outside");
    }
}

#[test]
fn another_try_takes_another_address_of_the_host() {
    let to = |turn| step(&mut Trail::new(None), "http://two.test/", turn).unwrap();
    let v6 = "[2001:db8::1]:80";
    assert_eq!(
        [0, 1, 2, 3].map(to),
        ["9.9.9.9:80", "8.8.8.8:80", v6, "9.9.9.9:80"]
    );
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
