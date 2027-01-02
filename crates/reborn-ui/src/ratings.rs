//! Stars for songs: the Rating row of the song menus and its picker (`Modal::Rating`).
use crate::canvas::Canvas;
use crate::text::Face;
use crate::*;
use reborn_core::marks::{stars_text, MOST_STARS};

pub(crate) const ROW: &str = "rating";
const PICK: &str = "stars:";

pub(crate) fn row(m: &AppModel, track: &Track) -> Item {
    let stars = match m.marks.stars(track) {
        0 => "None".into(),
        n => stars_text(n),
    };
    Item::new("Rating", ROW).with_secondary(stars)
}
/// A song's stars where there is room for them; empty for one without.
pub(crate) fn label(m: &AppModel, track: &Track) -> String {
    match m.marks.stars(track) {
        0 => String::new(),
        n => stars_text(n),
    }
}

pub(crate) fn picker() -> Vec<Item> {
    (0..=MOST_STARS)
        .map(|n| {
            let label = if n == 0 {
                "No Rating".into()
            } else {
                "★".repeat(n.into())
            };
            Item::new(label, format!("{PICK}{n}"))
        })
        .collect()
}

/// How wide a song row's end is (`row_end`).
pub(crate) fn row_end_width(m: &AppModel, track: &Track) -> f32 {
    words_width(m, track) + crate::components::cloud_width(track)
}
fn words_width(m: &AppModel, track: &Track) -> f32 {
    let time = crate::components::time(track.duration_ms);
    text::width(Face::R11, &time).max(text::width(Face::R11, &label(m, track)))
}
/// A song row's end, right-aligned at `x`: its length, its stars under it, and
/// before both the cloud of one an app keeps here.
pub(crate) fn row_end(c: &mut Canvas, m: &AppModel, track: &Track, x: f32, y: f32, tint: u32) {
    let time = crate::components::time(track.duration_ms);
    let stars = label(m, track);
    let up = if stars.is_empty() { 0. } else { 8. };
    c.text_mid_right(x, y - up, &time, Face::R11, tint);
    c.text_mid_right(x, y + 10., &stars, Face::R11, tint);
    if track.app().is_some() {
        crate::components::cloud(c, x - words_width(m, track) - 6., y);
    }
}

impl Ui {
    /// A library song's Rating row, for a menu that has its place in `tracks`.
    pub(crate) fn rating_row(m: &AppModel, tracks: &[Track], index: Option<usize>) -> Option<Item> {
        let track = tracks.get(index?)?;
        track.is_music().then(|| row(m, track))
    }
    /// The song of the menu open: the one playing, or the row's.
    fn rating_song<'a>(
        &self,
        m: &'a AppModel,
        tracks: &'a [Track],
        key: &str,
    ) -> Option<&'a Track> {
        if m.screen == Screen::NowPlaying {
            return m.current();
        }
        let index = match key.strip_prefix("pl_entry:") {
            Some(entry) => self.playlist_song(m, tracks, entry.parse().ok()?),
            None => self.menu_song(m, tracks, key),
        };
        tracks.get(index?)
    }
    /// It opens on the stars the song has, so a quick Select changes nothing.
    pub(crate) fn open_rating(&mut self, m: &mut AppModel, tracks: &[Track], key: &str) -> Effect {
        let song = self.rating_song(m, tracks, key).cloned();
        let Some(song) = song.filter(|t| !t.is_radio()) else {
            Self::close_modal(m);
            return Effect::None;
        };
        let stars = m.marks.stars(&song);
        self.rating = Some(song);
        Self::open_modal(m, Modal::Rating);
        m.navigation.modal_focus = stars.into();
        Effect::None
    }
    pub(crate) fn rate(&mut self, m: &mut AppModel, key: &str) -> Effect {
        Self::close_modal(m);
        let stars = key.strip_prefix(PICK).and_then(|n| n.parse().ok());
        let (Some(song), Some(stars)) = (self.rating.take(), stars) else {
            return Effect::None;
        };
        m.marks.rate_at(&song, stars, m.smart.now());
        Effect::SaveSoon
    }
    pub(crate) fn rating_title(&self) -> (String, String) {
        let song = self.rating.as_ref().map(|t| track_title(t).to_owned());
        ("Rating".into(), song.unwrap_or_default())
    }
}

#[cfg(test)]
#[path = "ratings_tests.rs"]
mod tests;
