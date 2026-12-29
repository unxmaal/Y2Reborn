//! Podcast feeds (RSS, Atom) and lists of them (OPML, plain text). All of it is untrusted: every
//! length, depth and number has a limit, and what is broken or cut off gives what was read.
use crate::clock;

/// The most that is read of a feed; the newest episodes stand first.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_EPISODES: usize = 200;
pub const MAX_FEEDS: usize = 100;
/// Longer texts, and addresses in feeds and lists, are cut or left out.
const MAX_VALUE: usize = 2048;
const MAX_DEPTH: usize = 32;
const MAX_NAME: usize = 200;
const MAX_ID: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Feed {
    pub title: String,
    /// In the feed's order, most often the newest first.
    pub episodes: Vec<Episode>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Episode {
    /// What tells it from the others: its id, else its address.
    pub id: String,
    pub title: String,
    pub url: String,
    /// The size the feed gives for the file.
    pub bytes: Option<u64>,
    /// Unix seconds.
    pub published: Option<i64>,
    pub seconds: Option<u32>,
}

/// The signed addresses servers send the player on to are longer than those in feeds.
pub const MAX_URL: usize = 8000;

/// An http or https address of a sensible length, without a blank in it.
pub fn web_address(url: &str) -> bool {
    let rest = ["http://", "https://"].iter().find_map(|scheme| {
        url.get(..scheme.len())
            .filter(|s| s.eq_ignore_ascii_case(scheme))
            .map(|s| &url[s.len()..])
    });
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with(['/', '?', '#']))
        && url.len() <= MAX_URL
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn feed_address(url: &str) -> bool {
    url.len() <= MAX_VALUE && web_address(url)
}

/// `text` as a show's name. Some lists and feeds put the address there, which may hold a secret:
/// that counts as no name.
fn show_name(text: &str) -> String {
    let name = line(text);
    let address = |w: &str| w.contains("://") || w.split_once('/').is_some_and(|(h, _)| dotted(h));
    let bare = !name.contains(' ') && name.contains('.') && name.contains(['@', '=']);
    if bare || name.split(' ').any(address) {
        String::new()
    } else {
        name
    }
}
/// "feeds.example.com", also with a port or a login.
fn dotted(host: &str) -> bool {
    host.split_once('.')
        .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
}

/// One line for the screen: no control or direction characters, at most `MAX_NAME` letters.
fn line(text: &str) -> String {
    let hidden = |c: char| {
        matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}')
            || matches!(c, '\u{2066}'..='\u{2069}' | '\u{feff}')
    };
    let shown: String = text
        .chars()
        .filter(|&c| !hidden(c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_NAME * 8)
        .collect();
    let words: Vec<&str> = shown.split_whitespace().collect();
    words.join(" ").chars().take(MAX_NAME).collect()
}

// ------------------------------------------------------------------- XML

enum Token<'a> {
    Open {
        name: &'a str,
        attributes: &'a str,
        empty: bool,
    },
    Close,
    /// As written, or from CDATA (then nothing in it is an entity).
    Text(&'a str, bool),
}

/// The tags and texts of a document. Comments, instructions and a DTD are passed over, so an entity
/// of its own is never expanded.
struct Tokens<'a> {
    rest: &'a str,
}
impl<'a> Tokens<'a> {
    fn after(&mut self, end: &str) -> Option<&'a str> {
        let (inside, rest) = self.rest.split_once(end)?;
        self.rest = rest;
        Some(inside)
    }
    /// The inside of a tag: a `>` in quotes does not end it.
    fn tag(&mut self) -> Option<&'a str> {
        let mut quote = None;
        for (at, b) in self.rest.bytes().enumerate() {
            match (quote, b) {
                (None, b'>') => {
                    let inside = &self.rest[..at];
                    self.rest = &self.rest[at + 1..];
                    return Some(inside);
                }
                (None, b'"' | b'\'') => quote = Some(b),
                (Some(q), _) if q == b => quote = None,
                _ => {}
            }
        }
        None
    }
}
impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;
    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            if self.rest.is_empty() {
                return None;
            }
            let Some(rest) = self.rest.strip_prefix('<') else {
                let end = self.rest.find('<').unwrap_or(self.rest.len());
                let (text, rest) = self.rest.split_at(end);
                self.rest = rest;
                return Some(Token::Text(text, false));
            };
            self.rest = rest;
            if let Some(rest) = rest.strip_prefix("![CDATA[") {
                self.rest = rest;
                return self.after("]]>").map(|text| Token::Text(text, true));
            }
            if let Some(rest) = rest.strip_prefix("!--") {
                self.rest = rest;
                self.after("-->")?;
                continue;
            }
            if rest.starts_with('?') {
                self.after("?>")?;
                continue;
            }
            let inside = self.tag()?;
            if inside.starts_with('!') {
                continue;
            }
            if inside.starts_with('/') {
                return Some(Token::Close);
            }
            let empty = inside.ends_with('/');
            let inside = inside.strip_suffix('/').unwrap_or(inside);
            let end = inside
                .find(|c: char| c.is_whitespace())
                .unwrap_or(inside.len());
            let (name, attributes) = inside.split_at(end);
            return Some(Token::Open {
                name,
                attributes,
                empty,
            });
        }
    }
}

/// The value of an attribute, its entities read.
fn attribute(attributes: &str, wanted: &str) -> Option<String> {
    let mut rest = attributes.trim_start();
    while let Some((name, value)) = rest.split_once('=') {
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (inside, after) = value[1..].split_once(quote)?;
        if name.trim().eq_ignore_ascii_case(wanted) {
            return Some(plain(inside));
        }
        rest = after.trim_start();
    }
    None
}

/// `text` with the entities of XML, a blank of HTML and numbers read; others stay as they are.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        match end.and_then(|end| Some((entity(&rest[1..end])?, end))) {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            char::from_u32(code.ok()?)?
        }
    })
}

/// The letters of a document in UTF-8, or in Latin-1 when it is no UTF-8.
fn letters(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        // Cut off in the middle of a letter is still UTF-8.
        Err(e) if e.error_len().is_none() => {
            String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned()
        }
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

// ----------------------------------------------------------------- feeds

/// The feed in `bytes`; `None` when it is none (a web page, a list, rubbish).
pub fn read(bytes: &[u8]) -> Option<Feed> {
    let text = letters(&bytes[..bytes.len().min(MAX_BYTES)]);
    let mut feed = Feed::default();
    let mut open: Vec<String> = Vec::new();
    let mut episode: Option<Episode> = None;
    let mut value = String::new();
    let mut known = false;
    for token in (Tokens { rest: &text }) {
        match token {
            Token::Open {
                name,
                attributes,
                empty,
            } => {
                let name = name.to_ascii_lowercase();
                known |= matches!(name.as_str(), "rss" | "feed" | "rdf:rdf");
                if !known || open.len() >= MAX_DEPTH {
                    break;
                }
                if matches!(name.as_str(), "item" | "entry") && episode.is_none() && !empty {
                    if feed.episodes.len() >= MAX_EPISODES {
                        break;
                    }
                    episode = Some(Episode::default());
                }
                if let Some(e) = &mut episode {
                    enclosure(e, &name, attributes);
                }
                value.clear();
                if !empty {
                    open.push(name);
                }
            }
            Token::Text(text, as_is) => {
                if value.len() <= MAX_VALUE {
                    let part: String = text.chars().take(MAX_VALUE).collect();
                    value.push_str(&if as_is { part } else { plain(&part) });
                }
            }
            Token::Close => {
                let Some(name) = open.pop() else {
                    break;
                };
                let parent = open.last().map_or("", String::as_str);
                if matches!(parent, "item" | "entry") {
                    if let Some(e) = &mut episode {
                        field(e, &name, &value);
                    }
                } else if matches!(name.as_str(), "item" | "entry") {
                    feed.episodes.extend(episode.take().and_then(whole));
                } else if name == "title" && matches!(parent, "channel" | "feed") {
                    feed.title = show_name(&value);
                }
                value.clear();
            }
        }
    }
    known.then_some(feed)
}

/// The sound file of an episode: the first one that is no picture, film or page.
fn enclosure(e: &mut Episode, name: &str, attributes: &str) {
    let address = match name {
        "enclosure" => "url",
        "link" if attribute(attributes, "rel").is_some_and(|r| r == "enclosure") => "href",
        _ => return,
    };
    let kind = attribute(attributes, "type").unwrap_or_default();
    let kind = kind.trim().to_ascii_lowercase();
    let url = attribute(attributes, address).unwrap_or_default();
    let other = ["image/", "video/", "text/"];
    if e.url.is_empty() && feed_address(url.trim()) && !other.iter().any(|k| kind.starts_with(k)) {
        e.url = url.trim().to_owned();
        e.bytes = attribute(attributes, "length").and_then(|l| l.trim().parse().ok());
        e.bytes = e.bytes.filter(|&b| b > 0);
    }
}

fn field(e: &mut Episode, name: &str, value: &str) {
    match name {
        "title" => e.title = line(value),
        "itunes:title" if e.title.is_empty() => e.title = line(value),
        "guid" | "id" => e.id = value.trim().chars().take(MAX_ID).collect(),
        "pubdate" | "published" | "dc:date" => e.published = date(value),
        "updated" if e.published.is_none() => e.published = date(value),
        "itunes:duration" => e.seconds = duration(value),
        _ => {}
    }
}

/// An episode with something to download.
fn whole(mut e: Episode) -> Option<Episode> {
    if e.url.is_empty() {
        return None;
    }
    if e.id.is_empty() {
        e.id = e.url.chars().take(MAX_ID).collect();
    }
    if e.title.is_empty() {
        e.title = "Untitled Episode".into();
    }
    Some(e)
}

/// "1:02:03", "62:03" or seconds.
fn duration(text: &str) -> Option<u32> {
    let mut seconds: u32 = 0;
    for part in text.trim().splitn(3, ':') {
        let whole = part.split('.').next()?;
        seconds = seconds.checked_mul(60)?.checked_add(whole.parse().ok()?)?;
    }
    (1..=7 * 86_400).contains(&seconds).then_some(seconds)
}

// ----------------------------------------------------------------- dates

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// "Tue, 29 Dec 2026 07:00:00 +0100" or "2026-12-29T07:00:00Z", as Unix seconds.
fn date(text: &str) -> Option<i64> {
    let text = text.trim();
    if !text.is_ascii() || text.len() > 60 {
        return None;
    }
    if text.as_bytes().get(4) == Some(&b'-') {
        let (day, clock) = text.split_at_checked(10)?;
        let mut day = day.split('-');
        let (y, m, d) = (day.next()?, day.next()?, day.next()?);
        let clock = clock.trim_start_matches(['T', 't', ' ']);
        let zone = clock.find(['Z', 'z', '+', '-']).unwrap_or(clock.len());
        let day = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
        return moment(day, &clock[..zone], &clock[zone..]);
    }
    let mut words = text
        .split_once(',')
        .map_or(text, |(_, rest)| rest)
        .split_whitespace();
    let day = words.next()?.parse().ok()?;
    let month = words.next()?.get(..3)?.to_ascii_lowercase();
    let month = MONTHS.iter().position(|&m| m == month)? as u8 + 1;
    let year = match words.next()?.parse::<i32>().ok()? {
        y @ 0..=69 => y + 2000,
        y @ 70..=99 => y + 1900,
        y => y,
    };
    let clock = words.next().unwrap_or("");
    moment((year, month, day), clock, words.next().unwrap_or(""))
}

fn moment((year, month, day): (i32, u8, u8), time: &str, zone: &str) -> Option<i64> {
    let good = (1970..=2100).contains(&year) && (1..=12).contains(&month);
    if !good || !(1..=clock::days_in_month(year, month)).contains(&day) {
        return None;
    }
    let mut seconds = 0;
    let mut parts = time.split(':');
    for most in [23, 59, 60] {
        let part = parts.next().and_then(|p| p.split('.').next()?.parse().ok());
        seconds = seconds * 60 + part.filter(|n| (0..=most).contains(n)).unwrap_or(0);
    }
    Some(clock::days_from(year, month, day) * 86_400 + seconds - offset(zone))
}

/// Seconds east of Greenwich; a zone nobody knows counts as Greenwich.
fn offset(zone: &str) -> i64 {
    let american: [(&str, i64); 8] = [
        ("EDT", 4),
        ("EST", 5),
        ("CDT", 5),
        ("CST", 6),
        ("MDT", 6),
        ("MST", 7),
        ("PDT", 7),
        ("PST", 8),
    ];
    if let Some((_, hours)) = american.iter().find(|(name, _)| *name == zone) {
        return -hours * 3600;
    }
    let sign = match zone.as_bytes().first() {
        Some(b'+') => 1,
        Some(b'-') => -1,
        _ => return 0,
    };
    let digits: String = zone.chars().filter(char::is_ascii_digit).take(4).collect();
    let number: i64 = digits.parse().unwrap_or(0);
    let (h, m) = match digits.len() {
        0..=2 => (number, 0),
        _ => (number / 100, number % 100),
    };
    if h > 14 || m > 59 {
        return 0;
    }
    sign * (h * 3600 + m * 60)
}

// ----------------------------------------------------------------- lists

/// The feeds a list names, each once: (name, address). An OPML file, or a text with one address a
/// line; the name is empty where none is given.
pub fn list(bytes: &[u8]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    if bytes.len() > MAX_BYTES {
        return found;
    }
    let text = letters(bytes);
    let mut add = |name: String, url: &str| {
        let url = url.trim();
        if found.len() < MAX_FEEDS && feed_address(url) && !found.iter().any(|(_, u)| u == url) {
            found.push((name, url.to_owned()));
        }
    };
    if !text.trim_start().starts_with('<') {
        text.lines().for_each(|l| add(String::new(), l));
        return found;
    }
    for token in (Tokens { rest: &text }) {
        let Token::Open {
            name, attributes, ..
        } = token
        else {
            continue;
        };
        if name.eq_ignore_ascii_case("outline") {
            let get = |wanted| attribute(attributes, wanted);
            let names = ["text", "title"].into_iter().filter_map(get);
            let name = names.map(|n| show_name(&n)).find(|n| !n.is_empty());
            add(name.unwrap_or_default(), &get("xmlUrl").unwrap_or_default());
        }
    }
    found
}

#[cfg(test)]
#[path = "feed_tests.rs"]
mod tests;
