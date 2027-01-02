use super::*;

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("stars-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}
fn given(name: &str, bytes: &[u8]) -> Vec<Came> {
    answered(name, bytes).came
}
fn answered(name: &str, bytes: &[u8]) -> Brought {
    let file = folder(name).join("stars-out");
    fs::write(&file, bytes).unwrap();
    read(&file)
}
const GOOD: &str = r#"{"path":"Music/a.mp3","rating":100,"mac":100,"was":80}"#;

#[test]
fn the_list_has_the_agreed_form_and_an_old_answer_is_gone() {
    let data = folder("form");
    fs::write(
        data.join("stars"),
        "a longer text from the last time\n".repeat(9),
    )
    .unwrap();
    fs::write(data.join("stars-out"), GOOD).unwrap();
    let own = |path, rating, mac| Own { path, rating, mac };
    let songs = [
        own("Music/a \"b\".mp3", 80, Some(60)),
        own("Müsik/c.mp3", 0, None),
    ];
    let (list, answer) = hand_over(&data, songs.into_iter()).unwrap();
    assert_eq!(
        fs::read_to_string(list).unwrap(),
        "{\"path\":\"Music/a \\\"b\\\".mp3\",\"rating\":80,\"mac\":60}\n\
         {\"path\":\"Müsik/c.mp3\",\"rating\":0,\"mac\":null}\n"
    );
    assert!(!answer.exists());
    assert!(hand_over(&data.join("none"), std::iter::empty()).is_err());
}

#[test]
fn an_answer_is_read_line_by_line() {
    let null = GOOD.replace("80", "null");
    let new = GOOD.replace('}', r#","later":[1]}"#);
    let came = given("lines", format!("{GOOD}\n{null}\n{new}\n").as_bytes());
    let was: Vec<_> = came.iter().map(|c| c.was).collect();
    assert_eq!(was, [Some(80), None, Some(80)]);
    assert_eq!(
        (&*came[0].path, came[0].rating, came[0].mac),
        ("Music/a.mp3", 100, 100)
    );
}

#[test]
fn a_bad_line_does_not_take_the_others_along() {
    let mut text = Vec::new();
    for (from, to) in [
        ("Music/a.mp3", "../a.mp3"),
        ("Music/a.mp3", "Music/../../etc/passwd"),
        ("Music/a.mp3", "/etc/passwd"),
        ("Music/a.mp3", ""),
        ("Music/a.mp3", "./a.mp3"),
        (":100,\"mac\"", ":101,\"mac\""),
        ("\"mac\":100", "\"mac\":300"),
        ("\"mac\":100", "\"mac\":101"),
        ("\"mac\":100", "\"mac\":null"),
        (":100,\"mac\"", ":-1,\"mac\""),
        (":100,\"mac\"", ":99.5,\"mac\""),
        (":80", ":\"80\""),
        ("{", "[{"),
        ("}", ""),
    ] {
        assert!(GOOD.contains(from), "{from}");
        text.extend(GOOD.replacen(from, to, 1).bytes().chain(*b"\n"));
    }
    text.extend(b"\n\0\xff\xfe\n");
    assert_eq!(given("bad", &text), []);
    text.extend(format!("{GOOD}\n{GOOD}").bytes());
    assert_eq!(given("bad", &text).len(), 1, "the last one has no end");
}

#[test]
fn too_much_is_refused() {
    let line = format!("{GOOD}\n");
    assert_eq!(
        given("many", line.repeat(MAX_LINES + 50).as_bytes()).len(),
        MAX_LINES
    );
    let long = vec![b' '; MAX_BYTES as usize];
    assert_eq!(given("huge", &[line.as_bytes(), &long].concat()), []);
    assert_eq!(given("long", &long[1..]), []);
}

#[test]
fn what_was_cut_says_so() {
    let line = format!("{GOOD}\n");
    let most = line.repeat(MAX_LINES);
    let cut = |bytes: &[u8]| {
        let answer = answered("cut", bytes);
        (answer.came.len(), answer.cut)
    };
    assert_eq!(cut(b""), (0, false));
    assert_eq!(cut(line.as_bytes()), (1, false));
    assert_eq!(cut(format!("{line}{GOOD}").as_bytes()), (1, true));
    assert_eq!(cut(most.as_bytes()), (MAX_LINES, false));
    assert_eq!(cut((most + &line).as_bytes()), (MAX_LINES, true));
    assert_eq!(cut(&vec![b'\n'; MAX_BYTES as usize + 1]), (0, true));
    assert_eq!(read(&folder("cut").join("none")), Brought::default());
}

#[test]
fn only_a_plain_file_is_read() {
    let data = folder("plain");
    assert_eq!(read(&data.join("none")).came, []);
    assert_eq!(read(&data).came, []);
    fs::write(data.join("real"), format!("{GOOD}\n")).unwrap();
    std::os::unix::fs::symlink(data.join("real"), data.join("link")).unwrap();
    assert_eq!(read(&data.join("link")).came, []);
    assert_eq!(read_soon(data.join("real")).recv().unwrap().came.len(), 1);
}
