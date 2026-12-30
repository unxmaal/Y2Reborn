use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

/// The platform once, over its real socket: what was asked, and what came of `line` and `output`.
fn asked(name: &str, request: Request, line: &str, output: &str) -> (String, Answer) {
    let socket = std::env::temp_dir().join(format!("tailnet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    let reply = format!("{line}\n{output}");
    let platform = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        let mut said = String::new();
        BufReader::new(client.try_clone().unwrap())
            .read_line(&mut said)
            .unwrap();
        client.write_all(reply.as_bytes()).unwrap();
        said.trim().to_owned()
    });
    let answer = call(socket.to_str().unwrap(), &request);
    let _ = std::fs::remove_file(&socket);
    (platform.join().unwrap(), answer)
}
const DONE: &str = r#"{"exit":0,"failure":null}"#;
const REFUSED: &str = r#"{"exit":1,"failure":null}"#;

#[test]
fn an_answer_is_read_as_the_platform_writes_it() {
    let output = r#"{"schema":"org.y2linux.tailnet/v1","state":"Online","ends_in":3599,"name":"y2.example.ts.net","address":"100.64.0.2","login_url":null,"ssh":false}"#;
    let request = Request::TailnetOn { minutes: Some(60) };
    let (said, answer) = asked("on", request, DONE, output);
    assert_eq!(said, r#"{"op":"tailnet_on","minutes":60}"#);
    let told = answer.unwrap_or_else(|why| panic!("{why}"));
    assert_eq!((told.state.as_str(), told.ends_in), ("Online", Some(3599)));
    assert_eq!(told.name.as_deref(), Some("y2.example.ts.net"));
    assert_eq!(told.address.as_deref(), Some("100.64.0.2"));
}

#[test]
fn a_refusal_keeps_the_platforms_word() {
    let output = r#"{"schema":"org.y2linux.error/v1","state":"Failed","reason":"no_login_address","type":"ValueError"}"#;
    let refused = |name, line, output| asked(name, Request::TailnetLogin, line, output).1.err();
    assert_eq!(
        refused("r1", REFUSED, output).as_deref(),
        Some("no_login_address")
    );
    assert_eq!(refused("r2", REFUSED, "").as_deref(), Some("unreadable"));
    let old = r#"{"exit":null,"failure":"invalid_request"}"#;
    assert_eq!(refused("r3", old, "").as_deref(), Some("invalid_request"));
    let nobody = call("/nonexistent/socket", &Request::TailnetStatus);
    assert_eq!(nobody.err().as_deref(), Some("no_answer"));
}

#[test]
fn only_a_web_address_is_a_sign_in_address() {
    let url = |url: &str| {
        let output = serde_json::json!({"state": "NeedsLogin", "login_url": url}).to_string();
        read(output.as_bytes(), true).map(|told| told.login_url)
    };
    for good in [
        "https://login.example.com/a/1",
        "http://10.0.0.2:8080/register/x",
    ] {
        assert!(url(good) == Ok(Some(good.to_owned())), "{good}");
    }
    let long = format!("https://{}", "a".repeat(ADDRESS_LIMIT));
    for bad in [
        "",
        "ftp://x",
        "https://a b",
        "https://caf\u{e9}",
        "https://a\n",
        &long,
    ] {
        assert!(url(bad) == Err("no_usable_address".into()), "{bad:?}");
    }
}

#[test]
fn a_session_or_tailscale_until_switched_off_is_seen_in_the_kernels_list() {
    const HEAD: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when\n";
    let line = |local: &str, peer: &str, state: &str| {
        format!("   0: {local} {peer} {state} 00000000:00000000 00:00000000 00000000\n")
    };
    let proxy = line("0100007F:041F", "00000000:0000", "0A");
    let ssh = line("0100007F:0016", "00000000:0000", "0A");
    let session = line("0100007F:0016", "0100007F:C350", "01");
    // Tailscale's own end of the same session, and one over the USB cable.
    let other = line("0100007F:C350", "0100007F:0016", "01")
        + &line("0100002A:0016", "0200002A:C350", "01");
    let afar = |text: &str, timed: bool| super::afar(&format!("{HEAD}{text}"), || timed);
    assert!(!super::afar("", || false), "no list");
    assert!(!afar(&other, false));
    assert!(afar(&format!("{proxy}{ssh}"), false), "until switched off");
    assert!(
        !afar(&format!("{proxy}{ssh}"), true),
        "for an hour, nobody there"
    );
    assert!(afar(&format!("{proxy}{ssh}{session}"), true), "a session");
}
