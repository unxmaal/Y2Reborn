//! How a long folder is cut for a car's browser.
//!
//! A car asks for a whole folder again before it opens a row, so all rows have to fit one answer.
//! A longer folder is cut into pieces that do, and shows ranges of them: "Abba – Blue".

use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Bytes of rows in an answer: a car was seen to take 945 with its header.
pub const ROOM: usize = 940;
/// Bytes of a folder's row besides its name.
pub const ROW: usize = 17;
/// Folders shown together.
pub const FULL: usize = 20;
/// Songs shown together: a song is played without asking for its folder again.
pub const SONGS: usize = 200;
/// Ranges shown together.
pub const RANGES: usize = 25;
/// Bytes of a range's name, if there is room.
const LABEL: usize = 40;
const TO: &str = " – ";

/// The pieces each row of a folder stands for, when it holds the pieces `all`.
pub fn groups(all: Range<u32>) -> Vec<Range<u32>> {
    let n = all.len();
    let mut each = 1;
    while n.div_ceil(each) > RANGES {
        each *= RANGES;
    }
    let count = n.div_ceil(each);
    let at = |i: usize| all.start + (i * n / count) as u32;
    (0..count).map(|i| at(i)..at(i + 1)).collect()
}
/// Bytes for the name of each of `count` ranges.
pub fn label_room(count: usize) -> usize {
    (ROOM / count.max(1)).saturating_sub(ROW).min(LABEL)
}
/// "First – Last", in `room` bytes.
pub fn label(first: &str, last: &str, room: usize) -> String {
    let room = room.saturating_sub(TO.len());
    let first = cut(first, (room / 2).max(room.saturating_sub(last.len())));
    let last = cut(last, room - first.len());
    if first == last {
        return first.into();
    }
    format!("{first}{TO}{last}")
}
/// How many of these rows, a name and who it is by, fit one answer with their whole names.
pub fn fitting(rows: &[(String, String)], longest: usize) -> usize {
    let bytes = |n| -> usize {
        let names = distinct(&rows[..n], longest);
        names.iter().map(|name| name.len() + ROW).sum()
    };
    let most = rows.len().min(FULL);
    (1..=most).rev().find(|&n| bytes(n) <= ROOM).unwrap_or(1)
}

/// The names with no two alike: with who it is by where that tells them apart, else numbered.
pub fn distinct(rows: &[(String, String)], longest: usize) -> Vec<String> {
    let mut by: HashMap<&str, (usize, HashSet<&str>)> = HashMap::new();
    for (name, who) in rows {
        let alike = by.entry(name).or_default();
        alike.0 += 1;
        alike.1.insert(who);
    }
    if by.len() == rows.len() {
        return rows.iter().map(|(name, _)| name.clone()).collect();
    }
    let named: Vec<String> = (rows.iter())
        .map(|(name, who)| {
            if by[&**name].1.len() > 1 && !who.is_empty() {
                let who = format!("{TO}{}", cut(who, longest / 2));
                return ended(name, &who, longest);
            }
            name.clone()
        })
        .collect();
    let mut taken: HashSet<String> = named.iter().cloned().collect();
    let mut seen: HashMap<String, u32> = HashMap::new();
    (named.into_iter())
        .map(|name| {
            let n = seen.entry(name.clone()).or_insert(0);
            *n += 1;
            if *n == 1 {
                return name;
            }
            loop {
                let other = ended(&name, &format!(" ({n})"), longest);
                if taken.insert(other.clone()) {
                    return other;
                }
                *n += 1;
            }
        })
        .collect()
}
fn ended(name: &str, end: &str, longest: usize) -> String {
    format!("{}{end}", cut(name, longest.saturating_sub(end.len())))
}
/// The first bytes of a name, never half a character.
fn cut(name: &str, mut bytes: usize) -> &str {
    if name.len() <= bytes {
        return name;
    }
    while !name.is_char_boundary(bytes) {
        bytes -= 1;
    }
    name[..bytes].trim_end()
}
