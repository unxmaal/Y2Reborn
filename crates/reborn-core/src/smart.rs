//! The listener's own smart playlists (y2r-qnwh.11): rules, and the songs they name. A list has
//! the names ponticello gives it, and may come from there; `order` is this player's own.
use crate::{copies, marks::Marks, play_stats::PlayStats, Track};
use serde::{Deserialize, Serialize};
use serde_json::value::{to_raw_value, RawValue};
use std::cmp::Reverse;
use std::path::Path;

macro_rules! names {
    ($name:ident, $case:literal: $($value:ident)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = $case)]
        pub enum $name { $($value),* }
    };
}
names!(TextField, "camelCase": Title Artist Album AlbumArtist Genre Composer Kind);
names!(TextOp, "camelCase": Is IsNot Contains DoesNotContain StartsWith EndsWith);
names!(NumberField, "camelCase": Year Seconds Size Rating Plays Skips);
names!(NumberOp, "camelCase": Is IsNot Greater Less);
names!(DateField, "camelCase": LastPlayed LastSkipped Added);
names!(Unit, "lowercase": Days Weeks Months);
names!(FlagField, "camelCase": Favorite Checked);
names!(LimitUnit, "lowercase": Songs Minutes Megabytes);
names!(Pick, "camelCase": HighestRating LowestRating MostPlayed LeastPlayed LastPlayedNewest
    LastPlayedOldest AddedNewest AddedOldest);

/// `Rating` runs from 0 to 100, 20 a star.
pub const STAR: u64 = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Rule {
    All(Vec<Rule>),
    Any(Vec<Rule>),
    Text {
        field: TextField,
        op: TextOp,
        value: String,
    },
    Number {
        field: NumberField,
        op: NumberOp,
        value: u64,
    },
    InTheLast {
        field: DateField,
        count: u32,
        unit: Unit,
        not: bool,
    },
    Flag {
        field: FlagField,
        value: bool,
    },
    InPlaylist {
        id: String,
        not: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limit {
    pub amount: u64,
    pub unit: LimitUnit,
    /// Which songs stay when there are more, and the list's order.
    pub pick: Pick,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SmartList {
    pub id: String,
    pub name: String,
    pub rule: Rule,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Limit>,
    /// The order without a limit; none: as in Songs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Pick>,
}

/// A list of the file: one this player reads, or one it keeps as it is.
#[derive(Debug, Clone)]
pub enum Entry {
    List(SmartList),
    /// Its name, what is wrong with it, and what the file says.
    Unread(String, String, Box<RawValue>),
}
/// What can be told of a list this player does not read.
#[derive(Default, Deserialize)]
struct Head {
    id: Option<String>,
    name: Option<String>,
}
impl Head {
    fn of(text: &RawValue) -> Self {
        serde_json::from_str(text.get()).unwrap_or_default()
    }
}

/// The lists in the file's order.
#[derive(Debug, Clone, Default)]
pub struct SmartLists {
    entries: Vec<Entry>,
    generation: u64,
    unsaved: bool,
    clock_set: bool,
}

impl SmartLists {
    pub fn load(path: &Path) -> Self {
        copies::load(path, Self::read).unwrap_or_default()
    }
    fn read(bytes: &[u8]) -> Option<Self> {
        let values: Vec<Box<RawValue>> = serde_json::from_slice(bytes).ok()?;
        let entry = |text: Box<RawValue>| match serde_json::from_str::<SmartList>(text.get()) {
            Ok(list) => match wrong(&list) {
                None => Entry::List(list),
                Some(why) => Entry::Unread(list.name, why.into(), text),
            },
            Err(why) => {
                let name = Head::of(&text).name;
                let name = name.unwrap_or_else(|| "A list without a name".into());
                Entry::Unread(name, why.to_string(), text)
            }
        };
        Some(Self {
            entries: values.into_iter().map(entry).collect(),
            ..Self::default()
        })
    }
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        let value = |entry: &Entry| match entry {
            Entry::List(list) => to_raw_value(list),
            Entry::Unread(_, _, text) => Ok(text.clone()),
        };
        let values: Result<Vec<_>, _> = self.entries.iter().map(value).collect();
        let bytes = serde_json::to_vec_pretty(&values.map_err(std::io::Error::other)?)?;
        copies::save(path, &bytes, |b| {
            Self::read(b).map(|l| !l.entries.is_empty())
        })?;
        self.unsaved = false;
        Ok(())
    }
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    /// Changes with every edit.
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn get(&self, id: &str) -> Option<&SmartList> {
        self.entries.iter().find_map(|e| match e {
            Entry::List(list) if list.id == id => Some(list),
            _ => None,
        })
    }
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }
    /// Now in Unix seconds, from a clock that is set.
    pub fn now(&self) -> Option<i64> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let now = now.ok().filter(|_| self.clock_set)?;
        i64::try_from(now.as_secs()).ok()
    }
    pub fn clock_set(&self) -> bool {
        self.clock_set
    }
    pub fn clock_is_set(&mut self, set: bool) {
        if self.clock_set != set {
            self.clock_set = set;
            self.generation += 1;
        }
    }
    fn changed(&mut self) {
        self.generation += 1;
        self.unsaved = true;
    }
    /// The list in the place of the one with its id, or at the end.
    pub fn put(&mut self, list: SmartList) {
        self.changed();
        let same = |e: &&mut Entry| matches!(e, Entry::List(l) if l.id == list.id);
        match self.entries.iter_mut().find(same) {
            Some(entry) => *entry = Entry::List(list),
            None => self.entries.push(Entry::List(list)),
        }
    }
    pub fn remove(&mut self, id: &str) {
        self.changed();
        self.entries
            .retain(|e| !matches!(e, Entry::List(l) if l.id == id));
    }
    /// An id no list of the file has.
    pub fn free_id(&self) -> String {
        let taken = |id: &str| {
            self.entries.iter().any(|e| match e {
                Entry::List(l) => l.id == id,
                Entry::Unread(_, _, text) => Head::of(text).id.as_deref() == Some(id),
            })
        };
        let mut ids = (1..).map(|n| format!("y2-{n}"));
        ids.find(|id| !taken(id)).unwrap_or_default()
    }
}

/// What the player cannot do with the list, in words for the listener.
fn wrong(list: &SmartList) -> Option<&'static str> {
    if list.limit.is_some_and(|l| l.amount == 0) {
        return Some("Its limit is zero.");
    }
    if list.only_checked {
        return Some("It takes checked songs only. This player has no check marks.");
    }
    fn rule(r: &Rule) -> Option<&'static str> {
        match r {
            Rule::All(rules) | Rule::Any(rules) if rules.is_empty() => {
                Some("It has a group without rules.")
            }
            Rule::All(rules) | Rule::Any(rules) => rules.iter().find_map(rule),
            Rule::InTheLast { count: 0, .. } => Some("It asks for a time of zero days."),
            Rule::InTheLast {
                field: DateField::Added,
                ..
            } => Some("It asks when a song was added. This player knows only the order."),
            Rule::Flag { .. } => Some("It asks for favorites or check marks."),
            Rule::InPlaylist { .. } => Some("It asks for the songs of another playlist."),
            _ => None,
        }
    }
    rule(&list.rule)
}

/// The songs of a list as places in the library, and how many were left out because nobody knows
/// when they were played or skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub songs: Vec<usize>,
    pub undated: usize,
}

/// What rules are judged by; `now` is in seconds, and only from a clock that is set.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub tracks: &'a [Track],
    pub stats: &'a PlayStats,
    pub marks: &'a Marks,
    pub now: Option<i64>,
}

const DAY: i64 = 86_400;

/// A span of days as the plays bound it: those after `inside` lie in it, those before `outside`
/// do not, also when their own time is unknown.
struct Span {
    from: i64,
    inside: u64,
    outside: u64,
}

impl Facts<'_> {
    pub fn find(&self, list: &SmartList) -> Found {
        let rule = self.prepare(&list.rule);
        let mut found = Found::default();
        for (i, t) in self.tracks.iter().enumerate() {
            if !t.is_music() || t.is_radio() {
                continue;
            }
            match self.holds(&rule, t) {
                Some(true) => found.songs.push(i),
                Some(false) => {}
                None => found.undated += 1,
            }
        }
        match (&list.limit, list.order) {
            (Some(limit), _) => {
                self.sort(&mut found.songs, limit.pick);
                self.cut(&mut found.songs, limit);
            }
            (None, Some(order)) => self.sort(&mut found.songs, order),
            (None, None) => {}
        }
        found
    }

    fn prepare(&self, rule: &Rule) -> Ready {
        match rule {
            Rule::All(rules) => Ready::All(rules.iter().map(|r| self.prepare(r)).collect()),
            Rule::Any(rules) => Ready::Any(rules.iter().map(|r| self.prepare(r)).collect()),
            Rule::Text { field, op, value } => Ready::Text(*field, *op, value.to_lowercase()),
            Rule::Number { field, op, value } => Ready::Number(*field, *op, *value),
            Rule::InTheLast {
                field,
                count,
                unit,
                not,
            } => {
                let days = match unit {
                    Unit::Days => DAY,
                    Unit::Weeks => 7 * DAY,
                    Unit::Months => 2_628_000,
                };
                let span = self.now.map(|now| {
                    let from = now.saturating_sub(i64::from(*count).saturating_mul(days));
                    let (outside, inside) = self.stats.bounds(from, now + DAY);
                    Span {
                        from,
                        inside,
                        outside,
                    }
                });
                Ready::InTheLast(*field == DateField::LastSkipped, span, *not)
            }
            // `wrong` keeps lists with these away.
            Rule::Flag { .. } | Rule::InPlaylist { .. } => Ready::Any(vec![]),
        }
    }

    /// None: nobody knows, for want of a time.
    fn holds(&self, rule: &Ready, t: &Track) -> Option<bool> {
        match rule {
            Ready::All(rules) => {
                let mut all = Some(true);
                for r in rules {
                    match self.holds(r, t) {
                        Some(false) => return Some(false),
                        None => all = None,
                        Some(true) => {}
                    }
                }
                all
            }
            Ready::Any(rules) => {
                let mut any = Some(false);
                for r in rules {
                    match self.holds(r, t) {
                        Some(true) => return Some(true),
                        None => any = None,
                        Some(false) => {}
                    }
                }
                any
            }
            Ready::Text(field, op, want) => Some(match field {
                TextField::Title => text(*op, &t.title, want),
                TextField::Artist => text(*op, &t.artist, want),
                TextField::Album => text(*op, &t.album, want),
                TextField::AlbumArtist => text(*op, &t.album_artist, want),
                TextField::Kind => text(*op, &t.codec, want),
                // A song of several genres or composers is of each.
                TextField::Genre | TextField::Composer => {
                    let not = matches!(op, TextOp::IsNot | TextOp::DoesNotContain);
                    let names = match field {
                        TextField::Composer => t.composers(),
                        _ => t.genres(),
                    };
                    let mut each = names.iter().map(|name| text(*op, name, want));
                    match (not, names.is_empty()) {
                        (_, true) => text(*op, "", want),
                        (true, _) => each.all(|yes| yes),
                        (false, _) => each.any(|yes| yes),
                    }
                }
            }),
            Ready::Number(field, op, want) => {
                let have = match field {
                    NumberField::Year => t.year.into(),
                    NumberField::Seconds => t.duration_ms / 1000,
                    NumberField::Size => t.size,
                    NumberField::Rating => u64::from(self.marks.stars(t)) * STAR,
                    NumberField::Plays => self.stats.plays_known(t).into(),
                    NumberField::Skips => self.stats.skips(t),
                };
                Some(match op {
                    NumberOp::Is => have == *want,
                    NumberOp::IsNot => have != *want,
                    NumberOp::Greater => have > *want,
                    NumberOp::Less => have < *want,
                })
            }
            Ready::InTheLast(skips, span, not) => {
                let (happened, at, seq) = if *skips {
                    (self.stats.skips(t) > 0, self.stats.skipped_at(t), None)
                } else {
                    let seq = self.stats.last_seq(t);
                    (
                        self.stats.plays_known(t) > 0,
                        self.stats.played_at(t),
                        Some(seq),
                    )
                };
                if !happened {
                    return Some(*not);
                }
                let span = span.as_ref()?;
                let now = self.now?;
                let within = match (at, seq) {
                    // A time from the future is a clock that was wrong.
                    (Some(at), _) if at <= now + DAY => at >= span.from,
                    (_, Some(seq)) if seq > span.inside => true,
                    (_, Some(seq)) if seq < span.outside => false,
                    _ => return None,
                };
                Some(within != *not)
            }
        }
    }

    fn sort(&self, songs: &mut [usize], pick: Pick) {
        let t = |i: usize| &self.tracks[i];
        let rating = |i: usize| i64::from(self.marks.stars(t(i)));
        let plays = |i: usize| i64::from(self.stats.plays_known(t(i)));
        let last = |i: usize| self.stats.last_seq(t(i)) as i64;
        // Equal ones stay as in Songs.
        match pick {
            Pick::HighestRating => songs.sort_by_cached_key(|&i| Reverse(rating(i))),
            Pick::LowestRating => songs.sort_by_cached_key(|&i| rating(i)),
            Pick::MostPlayed => songs.sort_by_cached_key(|&i| Reverse(plays(i))),
            Pick::LeastPlayed => songs.sort_by_cached_key(|&i| plays(i)),
            Pick::LastPlayedNewest => songs.sort_by_cached_key(|&i| Reverse(last(i))),
            Pick::LastPlayedOldest => songs.sort_by_cached_key(|&i| last(i)),
            Pick::AddedNewest => songs.sort_by_key(|&i| Reverse((t(i).added, t(i).mtime))),
            Pick::AddedOldest => songs.sort_by_key(|&i| (t(i).added, t(i).mtime)),
        }
    }

    fn cut(&self, songs: &mut Vec<usize>, limit: &Limit) {
        let (each, unit): (fn(&Track) -> u128, u128) = match limit.unit {
            LimitUnit::Songs => (|_| 1, 1),
            LimitUnit::Minutes => (|t| u128::from(t.duration_ms), 60_000),
            LimitUnit::Megabytes => (|t| u128::from(t.size), 1_000_000),
        };
        let room = u128::from(limit.amount) * unit;
        let mut used = 0;
        let fits = |&&i: &&usize| {
            used += each(&self.tracks[i]);
            used <= room
        };
        let count = songs.iter().take_while(fits).count();
        songs.truncate(count);
    }
}

/// A rule with what is the same for every song worked out.
enum Ready {
    All(Vec<Ready>),
    Any(Vec<Ready>),
    Text(TextField, TextOp, String),
    Number(NumberField, NumberOp, u64),
    /// Of skips, not plays; none: the clock is not set.
    InTheLast(bool, Option<Span>, bool),
}

/// `want` is in small letters.
fn text(op: TextOp, have: &str, want: &str) -> bool {
    let lower;
    let have = if have.bytes().any(|b| b.is_ascii_uppercase() || b >= 0x80) {
        lower = have.to_lowercase();
        &lower
    } else {
        have
    };
    match op {
        TextOp::Is => have == want,
        TextOp::IsNot => have != want,
        TextOp::Contains => have.contains(want),
        TextOp::DoesNotContain => !have.contains(want),
        TextOp::StartsWith => have.starts_with(want),
        TextOp::EndsWith => have.ends_with(want),
    }
}

#[cfg(test)]
#[path = "smart_tests.rs"]
mod tests;
