//! Own smart playlists (y2r-qnwh.11): their rows, and the pages that change one. Every choice is
//! a list, so the wheel and Select do it all; only words that no list holds are typed.
use crate::{keyboard, play_options, Item, Ui};
use reborn_core::smart::{
    DateField, Entry, Facts, Found, Limit, LimitUnit, NumberField, NumberOp, Pick, Rule, SmartList,
    TextField, TextOp, Unit, STAR,
};
use reborn_core::sort::{sort_key, SortAs};
use reborn_core::{marks::stars_text, AppModel, Effect, QueueOrigin, Screen, Track};
use std::collections::BTreeMap;

/// The Songs filter of an own list, before its id.
pub(crate) const OWN: &str = "own:";
const UNREAD: &str = "unread:";
/// The Playlists filters of the pages that change one.
const EDIT: &str = "smart:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Rules,
    Field,
    Op,
    Value,
    Limit,
    Order,
    Delete,
}
const PAGES: [(Page, &str); 7] = [
    (Page::Rules, "rules"),
    (Page::Field, "field"),
    (Page::Op, "op"),
    (Page::Value, "value"),
    (Page::Limit, "limit"),
    (Page::Order, "order"),
    (Page::Delete, "delete"),
];

/// A page as its filter names it: which rule of the list, and what is chosen of it so far.
#[derive(Debug, Clone, PartialEq, Eq)]
struct At {
    page: Page,
    rule: usize,
    field: usize,
    op: usize,
    id: String,
}
impl At {
    fn new(page: Page, id: &str) -> Self {
        Self {
            page,
            rule: 0,
            field: 0,
            op: 0,
            id: id.into(),
        }
    }
    fn read(filter: &str) -> Option<Self> {
        let mut parts = filter.strip_prefix(EDIT)?.splitn(5, ':');
        let name = parts.next()?;
        let page = PAGES.iter().find(|(_, n)| *n == name)?.0;
        let mut number = || parts.next()?.parse::<usize>().ok();
        let (rule, field, op) = (number()?, number()?, number()?);
        (field < FIELDS.len() && op < OPS).then_some(())?;
        Some(Self {
            page,
            rule,
            field,
            op,
            id: parts.next()?.into(),
        })
    }
    fn filter(&self) -> String {
        let name = PAGES.iter().find(|(p, _)| *p == self.page);
        let name = name.map_or("", |(_, n)| n);
        let Self {
            rule,
            field,
            op,
            id,
            ..
        } = self;
        format!("{EDIT}{name}:{rule}:{field}:{op}:{id}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Text(TextField),
    Number(NumberField),
    Time(DateField),
}
/// What a rule can ask, in the page's order; the last ones only come from a computer.
const FIELDS: [(Field, &str); 15] = [
    (Field::Number(NumberField::Rating), "Rating"),
    (Field::Text(TextField::Genre), "Genre"),
    (Field::Text(TextField::Artist), "Artist"),
    (Field::Text(TextField::Album), "Album"),
    (Field::Text(TextField::AlbumArtist), "Album Artist"),
    (Field::Text(TextField::Composer), "Composer"),
    (Field::Text(TextField::Title), "Title"),
    (Field::Number(NumberField::Year), "Year"),
    (Field::Number(NumberField::Plays), "Plays"),
    (Field::Number(NumberField::Skips), "Skips"),
    (Field::Time(DateField::LastPlayed), "Last Played"),
    (Field::Time(DateField::LastSkipped), "Last Skipped"),
    (Field::Number(NumberField::Seconds), "Length"),
    (Field::Text(TextField::Kind), "Format"),
    (Field::Number(NumberField::Size), "Size"),
];
const OFFERED: usize = 14;
/// More than any field has.
const OPS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Text(TextOp),
    Number(NumberOp),
    /// In the last days, or not.
    Within(bool),
}
fn ops(field: Field) -> Vec<(Op, &'static str)> {
    let (more, less) = match field {
        Field::Number(NumberField::Year) => ("is after", "is before"),
        Field::Number(NumberField::Seconds) => ("is longer than", "is shorter than"),
        // Kept as more than and less than: "three stars and up" is more than two.
        Field::Number(NumberField::Rating) => ("is at least", "is at most"),
        _ => ("is more than", "is less than"),
    };
    match field {
        Field::Text(_) => vec![
            (Op::Text(TextOp::Is), "is"),
            (Op::Text(TextOp::IsNot), "is not"),
            (Op::Text(TextOp::Contains), "contains"),
            (Op::Text(TextOp::DoesNotContain), "does not contain"),
            (Op::Text(TextOp::StartsWith), "starts with"),
            (Op::Text(TextOp::EndsWith), "ends with"),
        ],
        // To the second is no use; one from a computer is shown all the same.
        Field::Number(NumberField::Rating | NumberField::Seconds | NumberField::Size) => vec![
            (Op::Number(NumberOp::Greater), more),
            (Op::Number(NumberOp::Less), less),
            (Op::Number(NumberOp::Is), "is"),
            (Op::Number(NumberOp::IsNot), "is not"),
        ],
        Field::Number(_) => vec![
            (Op::Number(NumberOp::Is), "is"),
            (Op::Number(NumberOp::IsNot), "is not"),
            (Op::Number(NumberOp::Greater), more),
            (Op::Number(NumberOp::Less), less),
        ],
        Field::Time(_) => vec![
            (Op::Within(true), "in the last"),
            (Op::Within(false), "not in the last"),
        ],
    }
}

const PICKS: [(Pick, &str); 8] = [
    (Pick::HighestRating, "Best Rated First"),
    (Pick::LowestRating, "Lowest Rated First"),
    (Pick::MostPlayed, "Most Played First"),
    (Pick::LeastPlayed, "Least Played First"),
    (Pick::LastPlayedNewest, "Last Played First"),
    (Pick::LastPlayedOldest, "Longest Not Played First"),
    (Pick::AddedNewest, "Latest Added First"),
    (Pick::AddedOldest, "First Added First"),
];
const AS_IN_SONGS: &str = "As in Songs";
fn order_text(pick: Option<Pick>) -> &'static str {
    let named = PICKS.iter().find(|(p, _)| Some(*p) == pick);
    named.map_or(AS_IN_SONGS, |(_, text)| text)
}

const LIMITS: [(u64, LimitUnit); 15] = [
    (10, LimitUnit::Songs),
    (25, LimitUnit::Songs),
    (50, LimitUnit::Songs),
    (100, LimitUnit::Songs),
    (200, LimitUnit::Songs),
    (500, LimitUnit::Songs),
    (30, LimitUnit::Minutes),
    (60, LimitUnit::Minutes),
    (90, LimitUnit::Minutes),
    (120, LimitUnit::Minutes),
    (240, LimitUnit::Minutes),
    (500, LimitUnit::Megabytes),
    (1_000, LimitUnit::Megabytes),
    (4_000, LimitUnit::Megabytes),
    (16_000, LimitUnit::Megabytes),
];
fn limit_text(amount: u64, unit: LimitUnit) -> String {
    match unit {
        LimitUnit::Songs => count(amount, "Song"),
        LimitUnit::Minutes if amount > 60 && amount.is_multiple_of(60) => {
            count(amount / 60, "Hour")
        }
        LimitUnit::Minutes => count(amount, "Minute"),
        LimitUnit::Megabytes if amount >= 1_000 && amount.is_multiple_of(1_000) => {
            format!("{} GB", amount / 1_000)
        }
        LimitUnit::Megabytes => format!("{amount} MB"),
    }
}
fn count(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

const SPANS: [(u32, Unit); 11] = [
    (1, Unit::Days),
    (2, Unit::Days),
    (3, Unit::Days),
    (1, Unit::Weeks),
    (2, Unit::Weeks),
    (30, Unit::Days),
    (2, Unit::Months),
    (3, Unit::Months),
    (6, Unit::Months),
    (12, Unit::Months),
    (24, Unit::Months),
];
fn span_text(n: u32, unit: Unit) -> String {
    match unit {
        Unit::Days => count(n.into(), "Day"),
        Unit::Weeks => count(n.into(), "Week"),
        Unit::Months => count(n.into(), "Month"),
    }
}

fn number_text(field: NumberField, n: u64) -> String {
    match field {
        NumberField::Rating if n == 0 => "No Stars".into(),
        // One from a computer may lie between two stars.
        NumberField::Rating if n.is_multiple_of(STAR) => stars_text((n / STAR).min(5) as u8),
        NumberField::Rating => format!("{n} of 100"),
        NumberField::Seconds if n.is_multiple_of(60) => count(n / 60, "Minute"),
        NumberField::Seconds => format!("{}:{:02}", n / 60, n % 60),
        NumberField::Size => format!("{} MB", n / 1_000_000),
        NumberField::Year | NumberField::Plays | NumberField::Skips => n.to_string(),
    }
}

/// A rule as (field, comparison, value): where the first two are in their lists, and the key
/// of the third. None: a group of rules, or one this page has no words for.
fn parts(rule: &Rule) -> Option<(usize, usize, String)> {
    let (field, op, value) = match rule {
        Rule::Text { field, op, value } => {
            (Field::Text(*field), Op::Text(*op), format!("sv:{value}"))
        }
        Rule::Number { field, op, value } => (
            Field::Number(*field),
            Op::Number(*op),
            format!("sn:{value}"),
        ),
        Rule::InTheLast {
            field,
            count,
            unit,
            not,
        } => (
            Field::Time(*field),
            Op::Within(!not),
            span_key(*count, *unit),
        ),
        _ => return None,
    };
    let at = FIELDS.iter().position(|(f, _)| *f == field)?;
    let op = ops(field).iter().position(|(o, _)| *o == op)?;
    Some((at, op, value))
}
fn span_key(count: u32, unit: Unit) -> String {
    let unit = match unit {
        Unit::Days => "d",
        Unit::Weeks => "w",
        Unit::Months => "m",
    };
    format!("st:{unit}:{count}")
}
/// The rule those three make.
fn made(at: &At, key: &str) -> Option<Rule> {
    let field = FIELDS[at.field].0;
    let (kind, value) = key.split_once(':')?;
    let op = ops(field).get(at.op)?.0;
    match (field, op, kind) {
        (Field::Text(field), Op::Text(op), "sv") => Some(Rule::Text {
            field,
            op,
            value: value.into(),
        }),
        (Field::Number(field), Op::Number(op), "sn") => Some(Rule::Number {
            field,
            op,
            value: value.parse().ok()?,
        }),
        (Field::Time(field), Op::Within(yes), "st") => {
            let (unit, count) = value.split_once(':')?;
            let unit = match unit {
                "d" => Unit::Days,
                "w" => Unit::Weeks,
                _ => Unit::Months,
            };
            Some(Rule::InTheLast {
                field,
                count: count.parse().ok()?,
                unit,
                not: !yes,
            })
        }
        _ => None,
    }
}
fn rule_text(rule: &Rule) -> String {
    let words = parts(rule).map(|(field, at, _)| {
        let (field, name) = FIELDS[field];
        let value = value_text(rule);
        // One from a computer that is not a whole number of stars.
        let op = match rule {
            Rule::Number {
                field: NumberField::Rating,
                op,
                value,
            } if least_or_most(NumberField::Rating, *op, *value).is_none() => match op {
                NumberOp::Greater => "is more than",
                NumberOp::Less => "is less than",
                _ => ops(field)[at].1,
            },
            _ => ops(field)[at].1,
        };
        format!("{name} {op} {value}")
    });
    words.unwrap_or_else(|| match rule {
        Rule::All(rules) => format!("All of {}", count(rules.len() as u64, "Rule")),
        Rule::Any(rules) => format!("Any of {}", count(rules.len() as u64, "Rule")),
        _ => "Another Rule".into(),
    })
}

/// The rules one level deep, and whether one of them is enough.
fn rules(list: &SmartList) -> (&[Rule], bool) {
    match &list.rule {
        Rule::All(rules) => (rules, false),
        Rule::Any(rules) => (rules, true),
        one => (std::slice::from_ref(one), false),
    }
}
fn set_rules(list: &mut SmartList, all: Vec<Rule>, any: bool) {
    list.rule = if any { Rule::Any(all) } else { Rule::All(all) };
}

/// The songs of an own list.
pub(crate) fn find(m: &AppModel, tracks: &[Track], list: &SmartList) -> Found {
    let facts = Facts {
        tracks,
        stats: &m.play_stats,
        marks: &m.marks,
        now: m.smart.now(),
    };
    facts.find(list)
}
pub(crate) fn songs(m: &AppModel, tracks: &[Track], filter: &str) -> Option<Vec<usize>> {
    let id = filter.strip_prefix(OWN)?;
    let list = m.smart.get(id);
    Some(list.map_or(vec![], |list| find(m, tracks, list).songs))
}
pub(crate) fn title(m: &AppModel, filter: &str) -> Option<String> {
    if let Some(id) = filter.strip_prefix(OWN) {
        return Some(m.smart.get(id).map_or("Smart Playlist", |l| &l.name).into());
    }
    let at = At::read(filter)?;
    Some(match at.page {
        Page::Rules => title(m, &format!("{OWN}{}", at.id))?,
        Page::Field => "Songs Whose…".into(),
        Page::Op => format!("{}…", FIELDS[at.field].1),
        Page::Value => {
            let (field, name) = FIELDS[at.field];
            let op = ops(field).get(at.op).map_or("", |(_, op)| op);
            format!("{name} {op}…")
        }
        Page::Limit => "Limit".into(),
        Page::Order => "Order".into(),
        Page::Delete => "Delete Playlist?".into(),
    })
}
fn timed(rule: &Rule) -> bool {
    match rule {
        Rule::All(rules) | Rule::Any(rules) => rules.iter().any(timed),
        rule => matches!(rule, Rule::InTheLast { .. }),
    }
}
/// Changes with whatever the songs of the own lists come from; for lists that ask for days also
/// each hour. Each part only grows, so the sum tells.
pub(crate) fn follows(m: &AppModel, filter: &str) -> Option<u64> {
    let id = match filter.strip_prefix(OWN) {
        Some(id) => Some(id.to_owned()),
        None if filter.starts_with(EDIT) => At::read(filter).map(|at| at.id),
        None if filter == crate::playlists_ui::SMART => return Some(m.smart.generation()),
        None => return None,
    };
    let list = id.and_then(|id| m.smart.get(&id));
    let now = list.filter(|l| timed(&l.rule)).and_then(|_| m.smart.now());
    let hours = now.map_or(0, |now| (now / 3600).unsigned_abs());
    Some(m.smart.generation() + m.marks.generation() + m.play_stats.generation() + hours)
}
/// What an own list without a song says.
pub(crate) fn empty(m: &AppModel, filter: &str) -> Option<(&'static str, &'static str)> {
    let list = m.smart.get(filter.strip_prefix(OWN)?)?;
    Some(if timed(&list.rule) && m.smart.now().is_none() {
        (
            "The Clock Isn't Set",
            "This list asks when songs were played. Connect to Wi-Fi or set the time.",
        )
    } else {
        (
            "No Song Fits",
            "Hold Select on the list in Smart Playlists to change its rules.",
        )
    })
}
fn found_text(found: &Found) -> String {
    let songs = found.songs.len() as u64;
    let songs = format!("{songs} song{}", if songs == 1 { "" } else { "s" });
    match found.undated {
        0 => songs,
        n => format!("{songs} · {n} left out, played at an unknown time"),
    }
}

/// The rows of the own lists, after the ready ones.
pub(crate) fn list_rows(m: &AppModel) -> Vec<Item> {
    let mut rows: Vec<Item> = (m.smart.entries().iter().enumerate())
        .map(|(n, entry)| match entry {
            Entry::List(list) => {
                let (rules, any) = rules(list);
                let words: Vec<String> = rules.iter().map(rule_text).collect();
                Item::new(&list.name, format!("list:{OWN}{}", list.id))
                    .with_secondary(words.join(if any { " or " } else { " · " }))
            }
            Entry::Unread(name, ..) => Item::new(name, format!("list:{UNREAD}{n}"))
                .with_secondary("Can't be used on this player"),
        })
        .collect();
    rows.push(
        Item::new("New Smart Playlist", "smart_new").with_secondary("Choose what its songs have"),
    );
    rows
}

/// The rows of a page that changes a list; none for another filter.
pub(crate) fn rows(m: &AppModel, tracks: &[Track], filter: &str) -> Option<Vec<Item>> {
    let at = At::read(filter)?;
    let list = m.smart.get(&at.id);
    let choices = |keys: Vec<(String, String)>| -> Vec<Item> {
        let mut rows: Vec<Item> = vec![];
        // A value from a computer that the page does not offer.
        if let (Page::Value, Some(now)) = (at.page, chosen(m, filter)) {
            if keys.iter().all(|(_, key)| *key != now) {
                if let Some(text) = made(&at, &now).map(|r| value_text(&r)) {
                    rows.push(Item::new(text, now));
                }
            }
        }
        rows.extend(keys.into_iter().map(|(text, key)| Item::new(text, key)));
        rows
    };
    Some(match at.page {
        // Deleted, or from a session of another day.
        Page::Rules if list.is_none() => list_rows(m),
        Page::Rules => {
            let list = list?;
            let (rules, any) = rules(list);
            let mut rows = vec![Item::new("Show Songs", format!("list:{OWN}{}", list.id))
                .with_secondary(found_text(&find(m, tracks, list)))];
            for (n, rule) in rules.iter().enumerate() {
                let row = Item::new(rule_text(rule), format!("smart_rule:{n}"));
                rows.push(row.with_secondary(rule_note(rule)));
            }
            rows.push(Item::new("Add Rule", "smart_add"));
            if rules.len() > 1 {
                let match_text = if any { "Any Rule" } else { "All Rules" };
                rows.push(Item::new("Songs Match", "smart_match").with_secondary(match_text));
            }
            let limit = list.limit.as_ref();
            let text = limit.map_or("None".into(), |l| limit_text(l.amount, l.unit));
            rows.push(Item::new("Limit", "smart_limit").with_secondary(text));
            let order = order_text(limit.map(|l| l.pick).or(list.order));
            rows.push(Item::new("Order", "smart_order").with_secondary(order));
            rows.push(Item::new("Name", "smart_name").with_secondary(&list.name));
            rows
        }
        Page::Field => {
            let fields = FIELDS[..OFFERED].iter().enumerate();
            let mut rows = choices(
                fields
                    .map(|(n, (_, name))| ((*name).to_owned(), format!("sf:{n}")))
                    .collect(),
            );
            if list.is_some_and(|l| rules(l).0.len() > 1 && at.rule < rules(l).0.len()) {
                rows.push(Item::new("Remove This Rule", "smart_remove"));
            }
            rows
        }
        Page::Op => {
            let field = FIELDS[at.field].0;
            let all = ops(field);
            let shown = match field {
                Field::Number(NumberField::Seconds | NumberField::Size) => 2,
                _ => all.len(),
            };
            let named = all[..shown].iter().enumerate();
            choices(
                named
                    .map(|(n, (_, name))| {
                        let mut name = (*name).to_owned();
                        name[..1].make_ascii_uppercase();
                        (name, format!("so:{n}"))
                    })
                    .collect(),
            )
        }
        Page::Value => match FIELDS[at.field].0 {
            Field::Text(field) => {
                let mut rows = vec![Item::new("Type…", "smart_type")];
                rows.extend(choices(
                    (names(tracks, field).into_iter())
                        .map(|name| (name.clone(), format!("sv:{name}")))
                        .collect(),
                ));
                rows
            }
            Field::Number(field) => {
                let op = ops(FIELDS[at.field].0)[at.op].0;
                let values = match (field, op) {
                    (NumberField::Rating, Op::Number(NumberOp::Greater)) => (0..5).collect(),
                    (NumberField::Rating, Op::Number(NumberOp::Less)) => (2..=5).collect(),
                    _ => vec![],
                };
                let values: Vec<u64> = match values.is_empty() {
                    true => numbers(tracks, field),
                    false => values.into_iter().map(|n: u64| n * STAR).collect(),
                };
                let named = values.into_iter().map(|n| format!("sn:{n}"));
                choices(
                    named
                        .filter_map(|key| Some((value_text(&made(&at, &key)?), key)))
                        .collect(),
                )
            }
            Field::Time(_) => choices(
                (SPANS.iter())
                    .map(|&(n, unit)| (span_text(n, unit), span_key(n, unit)))
                    .collect(),
            ),
        },
        Page::Limit => {
            let mut keys = vec![("No Limit".to_owned(), "sl:none".to_owned())];
            keys.extend(
                (LIMITS.iter())
                    .enumerate()
                    .map(|(n, &(amount, unit))| (limit_text(amount, unit), format!("sl:{n}"))),
            );
            choices(keys)
        }
        Page::Order => {
            let picks = PICKS.iter().enumerate();
            let mut keys: Vec<_> = picks
                .map(|(n, (_, text))| ((*text).to_owned(), format!("sp:{n}")))
                .collect();
            // A limit needs an order to know what stays.
            if list.is_some_and(|l| l.limit.is_none()) {
                keys.insert(0, (AS_IN_SONGS.into(), "sp:none".into()));
            }
            choices(keys)
        }
        Page::Delete => vec![
            Item::new("Keep It", "smart_keep"),
            Item::new("Delete", "smart_delete").with_secondary("The songs stay on the player"),
        ],
    })
}
fn value_text(rule: &Rule) -> String {
    match rule {
        Rule::Text { value, .. } => value.clone(),
        Rule::Number { field, op, value } => match least_or_most(*field, *op, *value) {
            Some(stars) => number_text(*field, stars),
            None => number_text(*field, *value),
        },
        Rule::InTheLast { count, unit, .. } => span_text(*count, *unit),
        _ => String::new(),
    }
}
/// The stars of "at least" and "at most", which are kept as more than and less than.
fn least_or_most(field: NumberField, op: NumberOp, value: u64) -> Option<u64> {
    let whole = field == NumberField::Rating && value.is_multiple_of(STAR);
    match op {
        NumberOp::Greater if whole && value < 5 * STAR => Some(value + STAR),
        NumberOp::Less if whole && (STAR..=5 * STAR).contains(&value) => Some(value - STAR),
        _ => None,
    }
}
/// What a rule takes in that its words do not say.
fn rule_note(rule: &Rule) -> &'static str {
    match rule {
        Rule::InTheLast {
            field, not: true, ..
        } => match field {
            DateField::LastSkipped => "Songs never skipped fit too",
            _ => "Songs never played fit too",
        },
        Rule::Number {
            field: NumberField::Rating,
            op: NumberOp::Less,
            value,
        } if *value > 0 => "Songs without stars fit too",
        _ => "",
    }
}
/// The library's names for `field`, each once.
fn names(tracks: &[Track], field: TextField) -> Vec<String> {
    let sort = match field {
        TextField::Artist | TextField::AlbumArtist => SortAs::Artist,
        _ => SortAs::Title,
    };
    let mut seen = std::collections::HashSet::new();
    for t in tracks.iter().filter(|t| t.is_music() && !t.is_radio()) {
        match field {
            TextField::Genre => seen.extend(t.genres()),
            TextField::Composer => seen.extend(t.composers()),
            TextField::Artist => drop(seen.insert(t.artist.as_str())),
            TextField::AlbumArtist => drop(seen.insert(t.album_artist.as_str())),
            TextField::Album => drop(seen.insert(t.album.as_str())),
            TextField::Kind => drop(seen.insert(t.codec.as_str())),
            // As many as songs: typed.
            TextField::Title => {}
        }
    }
    seen.remove("");
    let sorted: BTreeMap<(String, &str), ()> = seen
        .into_iter()
        .map(|name| ((sort_key(name, sort), name), ()))
        .collect();
    sorted
        .into_keys()
        .map(|(_, name)| name.to_owned())
        .collect()
}
fn numbers(tracks: &[Track], field: NumberField) -> Vec<u64> {
    match field {
        NumberField::Rating => (0..=5).map(|n| n * STAR).collect(),
        NumberField::Year => {
            let years = tracks.iter().filter(|t| t.is_music() && t.year > 0);
            let years: std::collections::BTreeSet<u64> = years.map(|t| t.year.into()).collect();
            years.into_iter().rev().collect()
        }
        NumberField::Plays | NumberField::Skips => {
            vec![0, 1, 2, 3, 4, 5, 10, 15, 20, 25, 50, 100]
        }
        NumberField::Seconds => [1, 2, 3, 4, 5, 6, 7, 8, 10, 15, 20, 30, 60]
            .map(|minutes| minutes * 60)
            .into(),
        NumberField::Size => vec![],
    }
}

/// On a page of choices, the key of the one that holds now.
pub(crate) fn chosen(m: &AppModel, filter: &str) -> Option<String> {
    let at = At::read(filter)?;
    let list = m.smart.get(&at.id)?;
    let rule = rules(list).0.get(at.rule).and_then(parts);
    match at.page {
        Page::Field => rule.map(|(field, ..)| format!("sf:{field}")),
        Page::Op => rule
            .filter(|r| r.0 == at.field)
            .map(|(_, op, _)| format!("so:{op}")),
        Page::Value => rule.filter(|r| r.0 == at.field).map(|(.., value)| value),
        Page::Limit => {
            let place = |l: &Limit| LIMITS.iter().position(|x| *x == (l.amount, l.unit));
            match &list.limit {
                None => Some("sl:none".into()),
                Some(limit) => place(limit).map(|n| format!("sl:{n}")),
            }
        }
        Page::Order => {
            let pick = list.limit.map(|l| l.pick).or(list.order);
            let place = PICKS.iter().position(|(p, _)| Some(*p) == pick);
            Some(place.map_or("sp:none".into(), |n| format!("sp:{n}")))
        }
        Page::Rules | Page::Delete => None,
    }
}
/// Whether the page shows choices, which have a check mark in place of a picture.
pub(crate) fn is_choice(filter: &str) -> bool {
    At::read(filter).is_some_and(|at| !matches!(at.page, Page::Rules | Page::Delete))
}

/// Whether another page follows this row.
pub(crate) fn leads_on(key: &str) -> bool {
    let last = ["sv:", "sn:", "st:", "sl:", "sp:"];
    let acts = ["smart_match", "smart_remove", "smart_keep", "smart_delete"];
    !last.iter().any(|l| key.starts_with(l)) && !acts.contains(&key)
}

impl Ui {
    /// To a page of the editor, on what holds now.
    fn smart_go(&mut self, m: &mut AppModel, tracks: &[Track], at: &At) -> Effect {
        let filter = at.filter();
        Self::go(m, Screen::Playlists, filter.clone());
        if at.page != Page::Rules {
            let rows = rows(m, tracks, &filter).unwrap_or_default();
            let now = chosen(m, &filter);
            let place = rows.iter().position(|r| Some(&r.key) == now.as_ref());
            m.navigation.focus = place.unwrap_or(0);
            m.navigation.scroll = 0;
        }
        Effect::None
    }
    /// Back to the list's own page, whatever was chosen on the way.
    fn smart_rules(&mut self, m: &mut AppModel, tracks: &[Track], id: &str) -> Effect {
        while m.screen == Screen::Playlists
            && m.navigation.filter.starts_with(EDIT)
            && !m.navigation.history.is_empty()
        {
            Self::back(m);
        }
        self.smart_go(m, tracks, &At::new(Page::Rules, id));
        Effect::SaveSoon
    }

    /// Select on `key`, on Smart Playlists and the pages that change one.
    pub(crate) fn smart_select(
        &mut self,
        m: &mut AppModel,
        tracks: &[Track],
        key: &str,
    ) -> Option<Effect> {
        if let Some(own) = key.strip_prefix("list:") {
            if let Some(n) = own.strip_prefix(UNREAD) {
                if let Some(Entry::Unread(_, why, _)) =
                    m.smart.entries().get(n.parse::<usize>().ok()?)
                {
                    self.flash(why.clone());
                }
                return Some(Effect::None);
            }
            let list = m.smart.get(own.strip_prefix(OWN)?)?.clone();
            let found = match timed(&list.rule) {
                true => find(m, tracks, &list),
                false => Found::default(),
            };
            if found.undated > 0 && !found.songs.is_empty() {
                let left = found.undated;
                self.flash(format!("{left} left out: played at an unknown time"));
            }
            Self::go(m, Screen::Tracks, own);
            return Some(Effect::None);
        }
        if key == "smart_new" {
            let at = At::new(Page::Field, &m.smart.free_id());
            return Some(self.smart_go(m, tracks, &at));
        }
        let at = At::read(&m.navigation.filter)?;
        let list = m.smart.get(&at.id).cloned();
        let go = |page| At { page, ..at.clone() };
        if let Some(n) = key.strip_prefix("smart_rule:") {
            let rule = n.parse().ok()?;
            let next = At {
                rule,
                ..go(Page::Field)
            };
            return Some(self.smart_go(m, tracks, &next));
        }
        if let Some(n) = key.strip_prefix("sf:") {
            let field = n.parse().ok()?;
            let next = At {
                field,
                ..go(Page::Op)
            };
            return Some(self.smart_go(m, tracks, &next));
        }
        if let Some(n) = key.strip_prefix("so:") {
            let op = n.parse().ok()?;
            let next = At {
                op,
                ..go(Page::Value)
            };
            // Parts of a name are typed.
            if op > 1 && matches!(FIELDS[at.field].0, Field::Text(_)) {
                self.smart_go(m, tracks, &next);
                self.smart_type(m, &next);
                return Some(Effect::None);
            }
            return Some(self.smart_go(m, tracks, &next));
        }
        if key == "smart_type" {
            self.smart_type(m, &at);
            return Some(Effect::None);
        }
        if at.page == Page::Value {
            let rule = made(&at, key)?;
            return Some(self.smart_rule(m, tracks, &at, rule));
        }
        let mut list = list?;
        let (all, any) = rules(&list);
        let (mut all, any) = (all.to_vec(), any);
        match key {
            "smart_add" => {
                let next = At {
                    rule: all.len(),
                    ..go(Page::Field)
                };
                return Some(self.smart_go(m, tracks, &next));
            }
            "smart_limit" => return Some(self.smart_go(m, tracks, &go(Page::Limit))),
            "smart_order" => return Some(self.smart_go(m, tracks, &go(Page::Order))),
            "smart_name" => {
                self.smart_name(&list);
                return Some(Effect::None);
            }
            "smart_match" => {
                set_rules(&mut list, all, !any);
                m.smart.put(list);
                return Some(Effect::SaveSoon);
            }
            "smart_remove" => {
                all.remove(at.rule);
                set_rules(&mut list, all, any);
            }
            "smart_keep" => {
                Self::back(m);
                return Some(Effect::None);
            }
            "smart_delete" => {
                Self::back(m);
                m.smart.remove(&at.id);
                return Some(Effect::SaveSoon);
            }
            _ => {
                let pick = |n: &str| PICKS.get(n.parse::<usize>().ok()?).map(|(p, _)| *p);
                if let Some(n) = key.strip_prefix("sp:") {
                    match &mut list.limit {
                        Some(limit) => limit.pick = pick(n)?,
                        None => list.order = pick(n),
                    }
                } else {
                    let order = list.limit.map(|l| l.pick).or(list.order);
                    let n = key.strip_prefix("sl:")?;
                    let limit = n.parse::<usize>().ok().and_then(|n| LIMITS.get(n));
                    list.limit = limit.map(|&(amount, unit)| Limit {
                        amount,
                        unit,
                        pick: order.unwrap_or(Pick::HighestRating),
                    });
                    list.order = if limit.is_some() { None } else { order };
                }
            }
        }
        m.smart.put(list);
        Some(self.smart_rules(m, tracks, &at.id))
    }
    /// `rule` in its place, in a new list where there is none yet.
    fn smart_rule(&mut self, m: &mut AppModel, tracks: &[Track], at: &At, rule: Rule) -> Effect {
        let mut list = m.smart.get(&at.id).cloned().unwrap_or_else(|| SmartList {
            id: at.id.clone(),
            name: rule_text(&rule).chars().take(60).collect(),
            rule: Rule::All(vec![]),
            only_checked: false,
            limit: None,
            order: None,
        });
        let (all, any) = rules(&list);
        let mut all = all.to_vec();
        match all.get_mut(at.rule) {
            Some(old) => *old = rule,
            None => all.push(rule),
        }
        set_rules(&mut list, all, any);
        m.smart.put(list);
        self.smart_rules(m, tracks, &at.id)
    }
    fn smart_type(&mut self, m: &AppModel, at: &At) {
        let now = chosen(m, &at.filter()).unwrap_or_default();
        let text = now.strip_prefix("sv:").unwrap_or("").to_owned();
        self.keyboard = Some(keyboard::Keyboard::new(keyboard::Purpose::SmartValue, text));
    }
    fn smart_name(&mut self, list: &SmartList) {
        self.smart_named = Some(list.id.clone());
        let purpose = keyboard::Purpose::SmartName;
        self.keyboard = Some(keyboard::Keyboard::new(purpose, list.name.clone()));
    }
    /// The keyboard is done.
    pub(crate) fn smart_typed(
        &mut self,
        m: &mut AppModel,
        tracks: &[Track],
        purpose: &keyboard::Purpose,
        text: String,
    ) -> Effect {
        if *purpose == keyboard::Purpose::SmartName {
            let list = self.smart_named.take().and_then(|id| m.smart.get(&id));
            let Some(mut list) = list.cloned() else {
                return Effect::None;
            };
            list.name = text;
            m.smart.put(list);
            return Effect::SaveSoon;
        }
        let at = At::read(&m.navigation.filter);
        let rule = at.as_ref().and_then(|at| made(at, &format!("sv:{text}")));
        match (at, rule) {
            (Some(at), Some(rule)) => self.smart_rule(m, tracks, &at, rule),
            _ => Effect::None,
        }
    }

    /// Hold Select on an own list.
    pub(crate) fn smart_menu(m: &AppModel, key: &str) -> Option<Vec<Item>> {
        let own = key.strip_prefix("list:")?.strip_prefix(OWN)?;
        m.smart.get(own)?;
        let mut rows = play_options::menu(play_options::Family::Playlist, true);
        rows.push(Item::new("Edit Rules", "smart_edit"));
        rows.push(Item::new("Rename", "smart_name"));
        rows.push(Item::new("Delete Playlist", "smart_ask"));
        Some(rows)
    }
    pub(crate) fn smart_menu_action(
        &mut self,
        m: &mut AppModel,
        tracks: &[Track],
        key: &str,
        menu: &str,
    ) -> Option<Effect> {
        let filter = key.strip_prefix("list:")?;
        let list = m.smart.get(filter.strip_prefix(OWN)?)?.clone();
        if let Some(choice) = play_options::choice(play_options::Family::Playlist, menu) {
            let songs = find(m, tracks, &list).songs;
            if songs.is_empty() {
                Self::close_modal(m);
                self.flash("No song fits");
                return Some(Effect::None);
            }
            let origin = QueueOrigin {
                screen: Screen::Tracks,
                filter: filter.into(),
            };
            return Some(self.play_choice(m, choice, songs, list.name, Some(origin)));
        }
        Self::close_modal(m);
        let page = match menu {
            "smart_edit" => Page::Rules,
            "smart_ask" => Page::Delete,
            "smart_name" => {
                self.smart_name(&list);
                return Some(Effect::None);
            }
            _ => return None,
        };
        Some(self.smart_go(m, tracks, &At::new(page, &list.id)))
    }
}

#[cfg(test)]
#[path = "smart_ui_tests.rs"]
mod tests;
