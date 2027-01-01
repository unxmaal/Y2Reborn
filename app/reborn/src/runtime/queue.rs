//! Playlists and the queue: playing and queueing members, the history.
use crate::*;

impl Runtime {
    /// From the list the pages keep: grouping the whole library again took a second each time a
    /// book was opened, whatever its size, and at every checkpoint while one played (Y2Linux #192).
    pub(crate) fn book_by_key(&self, key: &str) -> Option<reborn_core::books::Book> {
        self.ui.book(&self.model.library.tracks, key)
    }

    /// Playlist requests from the Playlist screens and song menus.
    pub(crate) fn playlist(&mut self, request: reborn_core::PlaylistRequest) -> Result<(), String> {
        use reborn_core::PlaylistRequest as R;
        self.listening_note_playlist(&request);
        let worker = self
            .playlist_worker
            .as_ref()
            .ok_or("playlists unavailable")?;
        let job = match request {
            R::Refresh => {
                self.ui.playlists.loading = true;
                playlists::Job::Refresh(self.storage_roots())
            }
            R::Create { name, tracks } => {
                let dir = self
                    .model
                    .settings
                    .music_directory
                    .join(reborn_platform::playlists::FOLDER);
                let file = reborn_platform::playlists::file_name_for(&name)
                    .ok_or("Type a name for the playlist")?;
                let path = dir.join(format!("{file}.m3u8"));
                let roots = self.storage_roots();
                let entries = tracks
                    .iter()
                    .filter_map(|&i| self.model.library.tracks.get(i))
                    .filter(|t| !t.is_radio())
                    .map(|t| reborn_core::playlist::PlaylistEntry {
                        location: reborn_ui::playlist_index::location_for(&t.path, &path, &roots),
                        info: Some(reborn_ui::playlist_index::info_for(t)),
                        extra: vec![],
                    })
                    .collect();
                playlists::Job::Create { dir, name, entries }
            }
            R::Edit { path, edit, create } => playlists::Job::Edit { path, edit, create },
            R::Rename { path, name } => playlists::Job::Rename { path, name },
            R::Duplicate(path) => playlists::Job::Duplicate(path),
            R::Delete(path) => playlists::Job::Delete(path),
        };
        worker.send(job);
        self.dirty.mark_render();
        Ok(())
    }
    pub(crate) fn playlist_reply(&mut self, reply: playlists::Reply) {
        match reply {
            playlists::Reply::Listed(lists) => {
                self.ui
                    .playlists_change(&mut self.model, |p| p.set_lists(lists));
            }
            playlists::Reply::Saved { playlist, created } => {
                let path = playlist.path.clone();
                let name = playlist.name.clone();
                self.ui
                    .playlists_change(&mut self.model, |p| p.replace(playlist));
                if created && !reborn_ui::playlists_is_favorites(&path) {
                    self.ui.flash(format!("Created “{name}”"));
                    if self.model.screen == Screen::Playlists {
                        self.ui.show_playlist(&mut self.model, &path);
                    }
                }
            }
            playlists::Reply::Renamed { old, playlist } => {
                let new = playlist.path.clone();
                self.ui.playlists_change(&mut self.model, |p| {
                    p.remove(&old);
                    p.replace(playlist);
                });
                self.ui.playlist_moved(&mut self.model, &old, Some(&new));
                self.checkpoint();
            }
            playlists::Reply::Deleted(path) => {
                self.ui
                    .playlists_change(&mut self.model, |p| p.remove(&path));
                self.ui.playlist_moved(&mut self.model, &path, None);
                self.checkpoint();
                self.ui.flash("Playlist deleted");
            }
            playlists::Reply::Failed(error) => {
                self.ui.playlists.loading = false;
                self.refused("playlists", &error);
                self.ui.flash(error);
            }
        }
        self.dirty.mark_render();
    }
    /// Internal Storage and online SD cards, where Themes, Radio and EQ live.
    pub(crate) fn storage_roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.model.settings.music_directory.clone()];
        roots.extend(
            self.model
                .sources
                .iter()
                .filter(|s| s.online && matches!(s.kind, reborn_core::MediaSource::SdCard(_)))
                .map(|s| s.root.clone()),
        );
        roots
    }
    /// How many songs play, and of how many.
    pub(crate) fn play_members(
        &mut self,
        index: usize,
        members: Vec<usize>,
        shuffle: ShuffleMode,
        source: String,
        origin: Option<reborn_core::QueueOrigin>,
    ) -> Result<(usize, usize), String> {
        let online = self
            .model
            .library
            .tracks
            .get(index)
            .map(|track| track.online)
            .ok_or("invalid selection")?;
        if !online {
            return Err("media source offline".into());
        }
        // Positions first, songs last: a 28 600-song collection is cut to
        // MAX_QUEUE before any song is copied.
        let tracks = &self.model.library.tracks;
        let mut members = members
            .into_iter()
            .filter(|&member| tracks.get(member).is_some_and(|track| track.online))
            .collect::<Vec<_>>();
        let selected_position = members
            .iter()
            .position(|&member| member == index)
            .ok_or("selected track is not in the playback collection")?;
        // A Shuffle row says how; a song or Play follows the setting, except
        // that one album plays in its order (Y2Reborn #113, #63: its own
        // Shuffle row shuffles it), and so do films (the Videos list, #128).
        let force_shuffle = shuffle != ShuffleMode::Off;
        let mode = if force_shuffle {
            shuffle
        } else if reborn_core::queue::keeps_order(members.iter().map(|&m| &tracks[m])) {
            ShuffleMode::Off
        } else {
            self.model.settings.shuffle_mode()
        };
        // The source's own order, for Shuffle off later (by library index:
        // a whole card is 120 000 songs).
        let mut rank = vec![usize::MAX; tracks.len()];
        for (at, &member) in members.iter().enumerate() {
            rank[member] = at;
        }
        let (window, start) = if mode == ShuffleMode::Albums {
            // Whole albums in random order; a picked song's album first,
            // from that song on (Beta 8.39).
            let picked = {
                let refs: Vec<&Track> = members.iter().map(|&m| &tracks[m]).collect();
                reborn_core::queue::album_shuffle(
                    &refs,
                    (!force_shuffle).then_some(selected_position),
                    shuffle_seed(),
                )
            };
            members = picked.into_iter().map(|p| members[p]).collect();
            (0..members.len().min(reborn_core::MAX_QUEUE), 0)
        } else if mode == ShuffleMode::Songs {
            if force_shuffle {
                // A Shuffle row: any song may come first.
                shuffle_from(&mut members, 0, shuffle_seed());
            } else {
                // A song picked with Shuffle on plays first, the rest follow.
                let selected = members.remove(selected_position);
                members.insert(0, selected);
                shuffle_from(&mut members, 1, shuffle_seed());
            }
            (0..members.len().min(reborn_core::MAX_QUEUE), 0)
        } else {
            let window =
                reborn_core::queue_window(members.len(), selected_position, reborn_core::MAX_QUEUE);
            let start = selected_position - window.start;
            (window, start)
        };
        let all = members.len();
        let chosen = &members[window];
        let queue = chosen
            .iter()
            .filter_map(|&member| tracks.get(member).cloned())
            .collect::<Vec<_>>();
        let mut natural: Vec<usize> = (0..chosen.len()).collect();
        natural.sort_by_key(|&i| rank.get(chosen[i]).copied().unwrap_or(usize::MAX));
        self.save_book();
        self.model.replace_queue(queue, start)?;
        self.model.set_source(source, Some(&natural));
        self.model.queue_origin = origin;
        let playing = self.model.queue.len();
        self.load()?;
        Ok((playing, all))
    }

    /// A new song plays: the one before goes into the history.
    pub(crate) fn note_history(&mut self) {
        let now = self
            .model
            .current()
            .map(|t| (self.model.current_entry_id(), t.id));
        if now == self.history_seen {
            return;
        }
        if let Some(previous) = self.history_track.take() {
            self.model.note_played(&previous);
            self.dirty.mark_persistence();
        }
        self.history_seen = now;
        self.history_track = self.model.current().cloned();
    }

    /// The queue changed after the song playing: the decoder learns the
    /// songs to come without the song starting over.
    pub(crate) fn upcoming_changed(&mut self) {
        let (tracks, ids) = self.model.upcoming(UPCOMING);
        self.listening
            .playback
            .set_upcoming(self.model.generation, tracks, ids);
    }

    /// Play Next (`next`) or Add to Queue. An empty queue becomes the songs;
    /// Play Next then starts them.
    pub(crate) fn queue_songs(&mut self, members: Vec<usize>, next: bool) -> Result<(), String> {
        let library = &self.model.library.tracks;
        let mut members = members;
        members.retain(|&index| library.get(index).is_some_and(|track| track.online));
        let all = members.len();
        if all == 0 {
            return Err("media source offline".into());
        }
        members
            .truncate(reborn_core::MAX_QUEUE - self.model.queue.len().min(reborn_core::MAX_QUEUE));
        let count = members.len();
        if count == 0 {
            return Err("queue is full".into());
        }
        let tracks = members.iter().map(|&i| library[i].clone()).collect();
        let fresh = if next {
            self.model.queue_next(tracks)?
        } else {
            self.model.queue_last(tracks)?
        };
        if fresh && next {
            self.load()?;
        } else if fresh {
            self.model.playback = PlaybackState::Paused;
        } else {
            self.upcoming_changed();
        }
        self.ui.flash(match (next, count) {
            (true, n) if n < all => format!("The first {n} of {all} songs play next"),
            (false, n) if n < all => format!("The first {n} of {all} songs added to queue"),
            (true, 1) => "Plays next".to_owned(),
            (true, n) => format!("{n} songs play next"),
            (false, 1) => "Added to queue".to_owned(),
            (false, n) => format!("{n} songs added to queue"),
        });
        self.checkpoint();
        Ok(())
    }

    /// Something the owner asked for did not work and was told so, without being Reborn's failure:
    /// the screen, the action and why. A path in the reason is the owner's: what follows it stays.
    pub(crate) fn refused(&self, sub: &str, why: &str) {
        self.log.emit(
            Level::Warn,
            sub,
            "refused",
            without_paths(why).as_str(),
            None,
            json!({"screen":self.model.screen,"action":self.last_action}),
        );
    }

    pub(crate) fn fail(&mut self, sub: &str, error: String) {
        let peer_gone = selected_peer_gone(&self.model.output, &self.bt_state, &error);
        self.ui
            .flash(if self.listening.sound.refusal().as_ref() == Some(&error) {
                error.clone()
            } else {
                refused_card_error(&error, self.model.platform.snapshot.storage.sd)
                    .map_or_else(|| friendly_error(&error), str::to_owned)
            });
        self.log.emit(
            Level::Error,
            sub,
            "operation_failed",
            &error,
            None,
            json!({"state":self.model.playback,"recovery_attempted":peer_gone,
                "screen":self.model.screen,"action":self.last_action,
                "output":output_kind(&self.model.output)}),
        );
        if peer_gone {
            // The disconnect itself was never seen: recover as if it had been.
            self.bluetooth_peer_lost("paused_after_failed_start");
        }
        self.dirty.mark_render();
    }
}

/// `error` with every path in it taken out (a playlist's or a song's name).
fn without_paths(error: &str) -> String {
    let Some(from) = error.find(['/', '"', '\u{201c}']) else {
        return error.to_owned();
    };
    // What an I/O error says comes last, after a colon.
    let tail = error[from..]
        .rfind(": ")
        .map_or("", |at| &error[from + at..]);
    format!("{}[name]{tail}", &error[..from])
}

/// Which output, without the headset's address.
pub(crate) fn output_kind(output: &AudioOutput) -> &'static str {
    match output {
        AudioOutput::Bluetooth(_) => "bluetooth",
        _ => "wired",
    }
}

/// An effect's name without what it carries (a path, a title, an address).
pub(crate) fn effect_name(effect: &Effect) -> String {
    let text = format!("{effect:?}");
    text.chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect()
}

#[cfg(test)]
mod naming_tests {
    use super::{effect_name, without_paths};
    use reborn_core::{Effect, PlatformTask};

    #[test]
    fn a_refusal_and_an_action_name_no_file() {
        assert_eq!(without_paths("disk full"), "disk full");
        assert_eq!(
            without_paths(
                "Couldn't delete /media/sd/My Songs.m3u: Read-only file system (os error 30)"
            ),
            "Couldn't delete [name]: Read-only file system (os error 30)"
        );
        assert_eq!(without_paths("No file \"A Song\""), "No file [name]");
        assert_eq!(
            effect_name(&Effect::Platform(PlatformTask::Refresh)),
            "Platform"
        );
        assert_eq!(effect_name(&Effect::ScanLibrary), "ScanLibrary");
    }
}
