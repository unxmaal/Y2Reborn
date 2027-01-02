//! Settings → Library → Sync Music: copies the playlists chosen on the computer over Wi-Fi.
use super::*;
use crate::{SyncStep, SyncView};

fn size(bytes: u64) -> String {
    match bytes {
        0..=999_999 => "under 1 MB".into(),
        1_000_000..=999_999_999 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{}.{} GB", bytes / 1_000_000_000, bytes / 100_000_000 % 10),
    }
}

fn songs(n: u64) -> String {
    crate::components::count(n as usize, "song", "songs")
}
fn photos(n: u64) -> String {
    crate::components::count(n as usize, "photo", "photos")
}

/// Why a sync ended early, in a title and a sentence. `why` is the program's word.
fn failure(why: &str, numbers: [u64; 2]) -> (&'static str, String) {
    match why {
        "not_paired" => (
            "Not Paired",
            "Set up this player in the sync program on your computer first.".into(),
        ),
        "no_wifi" => (
            "No Wi-Fi",
            "Connect the player to your home network.".into(),
        ),
        "no_clock" => (
            "Waiting for the Time",
            "The player gets the time over Wi-Fi first. Try again in a minute.".into(),
        ),
        "no_card" => ("No SD Card", "Insert the SD card and try again.".into()),
        "unreachable" => (
            "Computer Not Found",
            "It must be on, awake and on the same network. What was copied stays.".into(),
        ),
        "refused_key" => (
            "Not Accepted",
            "The computer no longer knows this player. Pair it again.".into(),
        ),
        "source" | "source_moved" => (
            "Music Changed",
            "The music on the computer changed or could not be read. Try again in a minute.".into(),
        ),
        "wrong_source" => (
            "Another Computer",
            "The songs here came from another computer. Nothing was changed.".into(),
        ),
        "no_space" => (
            "Not Enough Space",
            format!("{} needed, {} free.", size(numbers[0]), size(numbers[1])),
        ),
        "storage" => (
            "Card Problem",
            "The SD card could not be read or written.".into(),
        ),
        "busy" => ("Already Syncing", "Another sync is still running.".into()),
        "cancelled" => ("Sync Cancelled", "The songs already copied stay.".into()),
        _ => (
            "Sync Stopped",
            "Something went wrong. Your music is still there. Try again.".into(),
        ),
    }
}

pub(super) fn page(ui: &Ui, m: &AppModel) -> Page {
    let start = |label: &str| vec![row(label, "sync_start", "")];
    match &ui.sync {
        SyncView::Hidden => Page::hero("Sync Music", "Not available on this player."),
        SyncView::Ready { last } => Page {
            status: last.as_ref().map(|when| format!("Last sync: {when}")),
            ..Page::hero(
                "Sync Music",
                "Copies the playlists you chose on your computer over Wi-Fi.",
            )
            .with_rows(vec![
                row("Sync Now", "sync_start", ""),
                row("Sync Star Ratings", "sync_stars", "")
                    .with_kind(RowKind::Toggle(m.settings.sync_stars)),
            ])
        },
        SyncView::Working(step) => {
            let (title, body) = match step {
                SyncStep::Checking => ("Checking…", "Comparing with your computer.".to_owned()),
                SyncStep::Comparing { done, of } => ("Comparing Music…", {
                    let done = crate::screens::count_label(*done as usize);
                    format!("{done} of {} on the card", songs(*of))
                }),
                SyncStep::Copying { done, of, bytes } => (
                    "Copying Music…",
                    format!("{done} of {}, {}", songs(*of), size(*bytes)),
                ),
                SyncStep::Finishing { photos: false } => {
                    ("Finishing…", "Writing the playlists.".to_owned())
                }
                SyncStep::Finishing { photos: true } => (
                    "Looking for Photos…",
                    "The music is done. Your computer may need a minute or two.".to_owned(),
                ),
                SyncStep::Photos { done, of } => {
                    ("Copying Photos…", format!("{done} of {}", photos(*of)))
                }
                SyncStep::Cancelling => ("Cancelling…", "One moment.".to_owned()),
            };
            let rows = match step {
                SyncStep::Cancelling => vec![],
                _ => vec![row("Cancel", "sync_cancel", "")],
            };
            Page::hero(title, body).with_rows(rows)
        }
        SyncView::ManyRemovals { count, of } => Page::hero(
            format!("Remove {}?", songs(*count)),
            format!("{count} of {of} are no longer in your chosen playlists."),
        )
        .with_rows(vec![
            row("Keep Everything", "sync_dismiss", ""),
            row("Remove and Sync", "sync_confirm", ""),
        ]),
        SyncView::NewCard => Page::hero(
            "Use This SD Card?",
            "It has no synced music yet. The songs will be copied to a new folder on it.",
        )
        .with_rows(vec![
            row("Not Now", "sync_dismiss", ""),
            row("Use This Card", "sync_new_card", ""),
        ]),
        SyncView::Done(done) => {
            let changes =
                |(added, removed): (u64, u64), many: fn(u64) -> String| match (added, removed) {
                    (0, 0) => None,
                    (added, 0) => Some(format!("{} added.", many(added))),
                    (0, removed) => Some(format!("{} removed.", many(removed))),
                    (added, removed) => Some(format!("{} added, {removed} removed.", many(added))),
                };
            let mut said = vec![];
            said.extend(changes((done.added, done.removed), songs));
            said.extend(changes(done.photos, photos));
            if said.is_empty() {
                said.push("Everything is up to date.".into());
            }
            if done.stale {
                said.push("The computer's list was old, so nothing was removed.".into());
            }
            if done.deferred > 0 {
                said.push("The song that plays is updated next time.".into());
            }
            if done.kept > 0 {
                let files = crate::components::count(done.kept as usize, "file", "files");
                said.push(format!("{files} changed on the card and left alone."));
            }
            if done.stars_failed {
                said.push("The star ratings could not be synced.".into());
            }
            if done.stars_cut {
                said.push("Not all star ratings could be read.".into());
            }
            if done.photos_failed {
                said.push("The photos could not be synced.".into());
            }
            Page {
                status: done.scanning.then(|| "Adding to your library…".to_owned()),
                ..Page::hero("Sync Finished", said.join(" ")).with_rows(start("Sync Again"))
            }
        }
        SyncView::Failed { why, numbers } => {
            let (title, body) = failure(why, *numbers);
            let rows = match why.as_str() {
                "no_wifi" => vec![row("Connect to Wi-Fi", "radio_wifi", "")],
                "not_paired" => vec![row("Back", "share_stop", "")],
                _ => start("Try Again"),
            };
            Page::hero(title, body).with_rows(rows)
        }
    }
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
