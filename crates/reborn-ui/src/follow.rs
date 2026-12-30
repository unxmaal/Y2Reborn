//! What a menu, a choice or a move is about, when the list under it is read again.
use crate::{playlists_ui::PlaylistsView, RadioView, Ui};
use reborn_core::{AppModel, Modal, Track};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

fn place(key: &str, kind: &str) -> Option<usize> {
    key.strip_prefix(kind)?.strip_prefix(':')?.parse().ok()
}
/// A song's row: its kind and its place in the library.
fn song(key: &str) -> Option<(&'static str, usize)> {
    let of = |kind| place(key, kind).map(|at| (kind, at));
    of("track").or_else(|| of("hist"))
}

impl Ui {
    /// Every change of the playlists read.
    pub fn playlists_change(&mut self, m: &mut AppModel, change: impl FnOnce(&mut PlaylistsView)) {
        let paths = |ui: &Ui| -> Vec<PathBuf> {
            let lists = ui.playlists.lists.iter();
            lists.map(|p| p.path.clone()).collect()
        };
        let before = paths(self);
        let key = m.navigation.context_key.as_deref();
        let about = key.and_then(|key| place(key, "playlist"));
        let picks = m.navigation.modal == Some(Modal::PlaylistPicker);
        let focus = m.navigation.modal_focus;
        let picked = picks.then(|| self.picker_rows(m).into_iter().nth(focus));
        change(&mut self.playlists);
        let now = paths(self);
        if now != before {
            self.playlists.carried = None;
        }
        if let Some(about) = about {
            let path = before.get(about);
            match now.iter().position(|p| Some(p) == path) {
                Some(at) => m.navigation.context_key = Some(format!("playlist:{at}")),
                None => Self::close_modal(m),
            }
        }
        if let Some(picked) = picked.flatten() {
            // Gone: New Playlist, which asks for a name first.
            let rows = self.picker_rows(m);
            let at = rows.iter().position(|row| row.key == picked.key);
            m.navigation.modal_focus = at.unwrap_or(0);
        }
    }

    /// Before the library read again, `new`, takes the place of the old one.
    pub fn library_changes(&mut self, m: &mut AppModel, new: &[Track]) {
        let key = m.navigation.context_key.as_deref();
        let about = key.and_then(song);
        let chosen = self.selection.iter().flat_map(|s| &s.keys);
        let mut held: HashSet<usize> = chosen.filter_map(|k| song(k)).map(|(_, at)| at).collect();
        held.extend(about.map(|(_, at)| at));
        held.extend(&self.playlists.pending);
        if held.is_empty() {
            return;
        }
        let of = |t: &Track| (t.source_id.clone(), t.path.clone());
        let old = &m.library.tracks;
        let was: HashMap<(String, PathBuf), usize> = held
            .iter()
            .filter_map(|&at| Some((of(old.get(at)?), at)))
            .collect();
        let names: HashSet<&Path> = was.keys().map(|(_, path)| path.as_path()).collect();
        let to: HashMap<usize, usize> = new
            .iter()
            .enumerate()
            .filter(|(_, t)| names.contains(t.path.as_path()))
            .filter_map(|(at, t)| Some((*was.get(&of(t))?, at)))
            .collect();
        if let Some((kind, at)) = about {
            match to.get(&at) {
                Some(at) => m.navigation.context_key = Some(format!("{kind}:{at}")),
                None => Self::close_modal(m),
            }
        }
        if let Some(selection) = &mut self.selection {
            let keys = std::mem::take(&mut selection.keys).into_iter();
            let moved = keys.filter_map(|key| match song(&key) {
                Some((kind, at)) => to.get(&at).map(|at| format!("{kind}:{at}")),
                None => Some(key),
            });
            selection.keys = moved.collect();
        }
        let waiting = &mut self.playlists.pending;
        *waiting = waiting
            .iter()
            .filter_map(|at| to.get(at).copied())
            .collect();
        if waiting.is_empty() && m.navigation.modal == Some(Modal::PlaylistPicker) {
            Self::close_modal(m);
        }
    }

    /// A change of the stations shown that nobody asked for on their page.
    pub fn stations_change(&mut self, m: &mut AppModel, change: impl FnOnce(&mut RadioView)) {
        let key = m.navigation.context_key.as_deref();
        let about = key.and_then(|key| place(key, "station")).map(|at| {
            let station = self.radio.stations.get(at);
            station.map(|s| s.key().to_owned())
        });
        change(&mut self.radio);
        if let Some(about) = about {
            let mut stations = self.radio.stations.iter();
            match stations.position(|s| Some(s.key()) == about.as_deref()) {
                Some(at) => m.navigation.context_key = Some(format!("station:{at}")),
                None => Self::close_modal(m),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reborn_core::{playlist::Playlist, ConfirmAction};

    #[test]
    fn the_question_names_the_playlist() {
        let (mut ui, mut m) = (Ui::default(), AppModel::default());
        let path = PathBuf::from("/data/music/Playlists/Beta.m3u8");
        ui.playlists.set_lists(vec![Playlist {
            path: path.clone(),
            name: "Beta".into(),
            ..Default::default()
        }]);
        ui.playlists.target = Some(path);
        for action in [ConfirmAction::DeletePlaylist, ConfirmAction::ClearPlaylist] {
            m.navigation.modal = Some(Modal::Confirm(action));
            assert!(ui.modal_copy(&m).1.starts_with("“Beta”. "));
        }
    }

    #[test]
    fn a_menu_and_chosen_songs_go_with_their_song() {
        let (mut ui, mut m) = (Ui::default(), AppModel::default());
        let song = |name: &str| Track {
            path: name.into(),
            ..Default::default()
        };
        m.library.tracks = vec![song("a"), song("b")];
        m.navigation.modal = Some(Modal::ContextMenu);
        m.navigation.context_key = Some("track:0".into());
        ui.selection = Some(crate::Selection {
            screen: reborn_core::Screen::Tracks,
            filter: String::new(),
            keys: vec!["track:0".into(), "track:1".into()],
        });
        ui.library_changes(&mut m, &[song("c"), song("b")]);
        assert_eq!(m.navigation.modal, None);
        assert_eq!(ui.selection.unwrap().keys, ["track:1"]);
    }
}
