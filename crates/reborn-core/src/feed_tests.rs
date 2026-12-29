use super::*;

const RSS: &str = r#"<?xml version="1.0"?><!DOCTYPE rss [<!ENTITY x "boom">]>
<rss version="2.0"><!-- <item> --><channel><title>Tea &amp; Talk</title>
<image><title>Not this</title><url>https://a.example/i.png</url></image>
<item><title><![CDATA[Two <b> &lt; three]]></title><guid isPermaLink="false">ep-2</guid>
<pubDate>Tue, 29 Dec 2026 07:00:00 +0100</pubDate><itunes:duration>1:02:03</itunes:duration>
<enclosure url="https://a.example/2.mp3?a=1&amp;b=2" length="9" type="audio/mpeg"/></item>
<item><title>A page without a file</title><guid>ep-x</guid></item>
<item><itunes:title>One &#8211; &x;</itunes:title><itunes:duration>90</itunes:duration>
<enclosure type="image/png" url="https://a.example/1.png"/>
<enclosure type='audio/mp4' url='http://a.example/1.m4a'></enclosure></item>
</channel></rss>"#;

#[test]
fn a_feed_gives_the_episodes_that_have_a_sound_file() {
    let feed = read(RSS.as_bytes()).unwrap();
    assert_eq!(feed.title, "Tea & Talk");
    let two = Episode {
        id: "ep-2".into(),
        title: "Two <b> &lt; three".into(),
        url: "https://a.example/2.mp3?a=1&b=2".into(),
        bytes: Some(9),
        published: Some(1_798_524_000),
        seconds: Some(3723),
    };
    let one = Episode {
        id: "http://a.example/1.m4a".into(),
        title: "One – &x;".into(),
        url: "http://a.example/1.m4a".into(),
        bytes: None,
        published: None,
        seconds: Some(90),
    };
    assert_eq!(feed.episodes, [two, one]);
}

#[test]
fn atom_has_its_file_in_a_link() {
    let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>A</title><entry><id>7</id>
<title>T</title><updated>2026-01-02T00:00:00Z</updated><published>2026-01-01T00:00:00Z</published>
<link href="https://a.example/page"/><link rel="enclosure" href="https://a.example/7.ogg"/>
</entry></feed>"#;
    let feed = read(atom.as_bytes()).unwrap();
    let e = &feed.episodes[0];
    assert_eq!(
        (e.id.as_str(), e.url.as_str()),
        ("7", "https://a.example/7.ogg")
    );
    assert_eq!(e.published, Some(1_767_225_600));
}

#[test]
fn what_is_no_feed_is_none() {
    for bad in [
        "",
        "hello",
        "<html><rss></rss></html>",
        "<opml></opml>",
        "{}",
    ] {
        assert_eq!(read(bad.as_bytes()), None, "{bad}");
    }
}

#[test]
fn a_feed_cut_off_gives_what_was_read() {
    let end = RSS.find("<item><itunes").unwrap();
    assert_eq!(read(&RSS.as_bytes()[..end + 9]).unwrap().episodes.len(), 1);
}

#[test]
fn length_depth_and_number_have_limits() {
    let item = r#"<item><title>T</title><enclosure url="https://a.example/1"/></item>"#;
    let many = format!("<rss><channel>{}", item.repeat(MAX_EPISODES + 9));
    assert_eq!(read(many.as_bytes()).unwrap().episodes.len(), MAX_EPISODES);
    let deep = format!("<rss><channel>{}{item}", "<a>".repeat(100_000));
    assert!(read(deep.as_bytes()).unwrap().episodes.is_empty());
    let large = format!("{RSS}{}", " ".repeat(MAX_BYTES));
    assert_eq!(read(large.as_bytes()).unwrap().episodes.len(), 2);
    let long = format!("<rss><channel><title>{}</title>", "ä".repeat(100_000));
    let title = read(long.as_bytes()).unwrap().title;
    assert_eq!(title.chars().count(), MAX_NAME);
    let far = format!("https://a.example/{}", "a".repeat(MAX_VALUE));
    let far = format!(r#"<rss><channel><item><enclosure url="{far}"/></item>"#);
    assert!(read(far.as_bytes()).unwrap().episodes.is_empty());
}

#[test]
fn a_name_is_one_harmless_line() {
    assert_eq!(line(" a\n\tb\u{202e}c\u{0}d "), "a bc d");
}

#[test]
fn only_web_addresses_count() {
    for good in [
        "http://a.example",
        "HTTPS://a.example/x?y#z",
        "http://[::1]:8/",
    ] {
        assert!(web_address(good), "{good}");
    }
    for bad in [
        "",
        "https://",
        "http:///etc/passwd",
        "file:///etc/passwd",
        "ftp://a",
        "https://a b",
        "https://a\n-o x",
        "a.example",
        "ähttp://a",
    ] {
        assert!(!web_address(bad), "{bad}");
    }
    assert!(!web_address(&format!("https://a/{}", "x".repeat(MAX_URL))));
}

#[test]
fn dates_of_both_kinds() {
    let day = 1_798_502_400;
    for (text, seconds) in [
        ("Tue, 29 Dec 2026 00:00:00 GMT", Some(day)),
        ("29 December 26 02:00 EST", Some(day + 7 * 3600)),
        ("Tue, 29 Dec 2026 05:30:00 +0530", Some(day)),
        ("2026-12-29", Some(day)),
        ("2026-12-29T01:00:00.5-01:00", Some(day + 2 * 3600)),
        ("29 Dec 2026 99:00:00 +9999", Some(day)),
        ("30 Feb 2026 00:00:00 GMT", None),
        ("2026-13-01", None),
        ("yesterday", None),
        ("2026-é", None),
    ] {
        assert_eq!(date(text), seconds, "{text}");
    }
}

#[test]
fn durations() {
    for (text, seconds) in [
        ("90", Some(90)),
        (" 62:03 ", Some(3723)),
        ("90.7", Some(90)),
        ("0", None),
        ("1:2:3:4", None),
        ("99999999999", None),
        ("4294967295:59", None),
        ("-5", None),
    ] {
        assert_eq!(duration(text), seconds, "{text}");
    }
}

#[test]
fn lists_of_feeds() {
    let opml = r#"<opml><body><outline text="Group"><outline text="A &amp; B" type="rss"
xmlUrl="https://a.example/f?k=1&amp;l=2"/><outline title="C" xmlurl='http://c.example/'/>
<outline text="again" xmlUrl="http://c.example/"/><outline text="no" xmlUrl="file:///x"/>
</outline></body></opml>"#;
    let named = |n: &str, u: &str| (n.to_owned(), u.to_owned());
    let expected = [
        named("A & B", "https://a.example/f?k=1&l=2"),
        named("C", "http://c.example/"),
    ];
    assert_eq!(list(opml.as_bytes()), expected);
    let text =
        "\u{feff}# mine\r\nhttps://a.example/1\r\n\r\n https://a.example/2 \nhttps://a.example/1";
    let urls: Vec<String> = list(text.as_bytes()).into_iter().map(|(_, u)| u).collect();
    assert_eq!(urls, ["https://a.example/1", "https://a.example/2"]);
    let many: String = (0..500)
        .map(|n| format!("https://a.example/{n}\n"))
        .collect();
    assert_eq!(list(many.as_bytes()).len(), MAX_FEEDS);
}

/// Broken feeds of every sort: the reader ends, stays in its limits and gives only web addresses.
#[test]
fn broken_feeds_do_no_harm() {
    let mut seed: u64 = 0x2026_1229;
    let mut dice = |most: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % most as u64) as usize
    };
    let pieces: [&[u8]; 14] = [
        b"<",
        b">",
        b"&",
        b"&#x",
        b";",
        b"\"",
        b"'",
        b"<![CDATA[",
        b"]]>",
        b"<!--",
        b"</",
        b"/>",
        b"\xff",
        b"\xc3",
    ];
    let mut read_some = 0;
    for _ in 0..20_000 {
        let mut feed = RSS.as_bytes().to_vec();
        for _ in 0..=dice(6) {
            let at = dice(feed.len());
            let end = (at + dice(40)).min(feed.len());
            match dice(4) {
                0 => feed.truncate(at + 1),
                1 => drop(feed.drain(at..end)),
                2 => drop(feed.splice(at..at, pieces[dice(pieces.len())].iter().copied())),
                _ => feed.extend_from_within(at..end),
            }
            if feed.is_empty() {
                feed.push(b'<');
            }
        }
        for (name, url) in list(&feed) {
            assert!(web_address(&url) && name.chars().count() <= MAX_NAME);
        }
        for e in read(&feed).unwrap_or_default().episodes {
            read_some += 1;
            assert!(web_address(&e.url) && !e.title.is_empty() && !e.id.is_empty());
            assert!(!e.title.contains(char::is_control));
        }
    }
    assert!(
        read_some > 5_000,
        "{read_some}: the mutations break too much"
    );
}

#[test]
fn an_address_is_no_name() {
    for (name, kept) in [
        ("https://a.example/f?k=s3cret", false),
        ("Tea at http://a.example/s3cret", false),
        ("a.example/s3cret/feed", false),
        ("me:s3cret@a.example", false),
        ("a.example?k=s3cret", true),
        ("Why?", true),
        ("AC/DC and Others", true),
        ("Mr. Tea", true),
        ("tea.example", true),
    ] {
        let kept = kept && !name.contains("s3cret");
        let opml = format!("<opml><outline text='{name}' xmlUrl='https://a.example/1'/></opml>");
        let want = if kept { name } else { "" };
        assert_eq!(list(opml.as_bytes())[0].0, want, "list: {name}");
        let feed = format!(
            "<rss><channel><title>{name}</title><item><guid>1</guid>\
             <enclosure url='https://a.example/1.mp3'/></item></channel></rss>"
        );
        assert_eq!(read(feed.as_bytes()).unwrap().title, want, "feed: {name}");
    }
    let opml = "<opml><outline text='https://a.example/s' title='Tea' \
                xmlUrl='https://a.example/s'/></opml>";
    assert_eq!(list(opml.as_bytes())[0].0, "Tea");
}
