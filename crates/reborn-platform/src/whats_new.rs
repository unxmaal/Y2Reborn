//! A version's release text from the project's GitHub releases (Settings → System → Software Update
//! → What's New, Y2Linux #128). One small request, the same bounded fetch as the radio directory.
use serde::Deserialize;

/// The fork's own releases first, then upstream's, whose versions the fork's carry.
const RELEASES: [&str; 2] = [
    "https://api.github.com/repos/unxmaal/Y2Linux/releases?per_page=30",
    "https://api.github.com/repos/SchulzCode/Y2Linux/releases?per_page=30",
];

#[derive(Deserialize)]
struct Release {
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
}

/// The text of the release called `title` ("Y2Linux 1.0 Beta 9.3.35").
pub fn fetch(title: &str) -> Result<String, String> {
    fetch_from(title, crate::radio::fetch)
}

fn fetch_from(
    title: &str,
    mut get: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    let [fork, upstream] = RELEASES;
    let mut notes = |url| get(url).and_then(|bytes| find(&bytes, title));
    notes(fork).or_else(|_| notes(upstream))
}

fn find(bytes: &[u8], title: &str) -> Result<String, String> {
    let releases: Vec<Release> = serde_json::from_slice(bytes)
        .map_err(|_| "GitHub sent something unreadable.".to_owned())?;
    releases
        .into_iter()
        .find(|r| r.name == title)
        .map(|r| r.body)
        .ok_or_else(|| "These notes aren't online yet. Try again later.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forks_notes_come_first_and_upstreams_are_read_when_it_has_none() {
        let list = |body: &str| format!(r#"[{{"name":"Y2Linux 1","body":"{body}"}}]"#).into_bytes();
        let ask = |fork: Result<Vec<u8>, String>, upstream: Result<Vec<u8>, String>| {
            fetch_from("Y2Linux 1", |url| {
                if url.contains("unxmaal") {
                    fork.clone()
                } else {
                    upstream.clone()
                }
            })
        };
        let gone = || Err("offline".to_owned());
        assert_eq!(
            ask(Ok(list("ours")), Ok(list("theirs"))).as_deref(),
            Ok("ours")
        );
        assert_eq!(
            ask(Ok(b"[]".to_vec()), Ok(list("theirs"))).as_deref(),
            Ok("theirs")
        );
        assert_eq!(ask(gone(), Ok(list("theirs"))).as_deref(), Ok("theirs"));
        assert_eq!(ask(gone(), gone()), gone().map(|_: Vec<u8>| String::new()));
    }

    #[test]
    fn the_release_with_this_title() {
        let list = br#"[{"name":"Y2Linux 1.0 Beta 9.3.35","body":"new"},
                        {"name":"Y2Linux 1.0 Beta 9.3.34","body":"old","draft":false}]"#;
        assert_eq!(find(list, "Y2Linux 1.0 Beta 9.3.34").as_deref(), Ok("old"));
        assert!(
            find(list, "Y2Linux 1.0 Beta 9.3.3").is_err(),
            "the whole title only"
        );
        assert!(find(b"<html>", "x").is_err());
    }
}
