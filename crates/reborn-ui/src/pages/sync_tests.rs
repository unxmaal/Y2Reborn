use super::*;
use crate::SyncDone;

fn shown(view: SyncView) -> (String, String, Vec<String>) {
    let ui = Ui {
        sync: view,
        ..Ui::default()
    };
    let page = page(&ui, &AppModel::default());
    let hero = page.hero.unwrap();
    let rows = page.rows.into_iter().map(|row| row.key).collect();
    (hero.title, hero.body, rows)
}
fn failed(why: &str) -> (String, String, Vec<String>) {
    shown(SyncView::Failed {
        why: why.into(),
        numbers: [9_300_000_000, 122_000_000],
    })
}

#[test]
fn every_failure_has_its_own_words() {
    let words = [
        "not_paired",
        "no_wifi",
        "no_clock",
        "no_card",
        "unreachable",
        "refused_key",
        "source",
        "wrong_source",
        "no_space",
        "storage",
        "busy",
        "cancelled",
        "a new word",
    ];
    let titles: std::collections::BTreeSet<_> = words.iter().map(|why| failed(why).0).collect();
    assert_eq!(titles.len(), words.len());
    assert_eq!(failed("no_space").1, "9.3 GB needed, 122 MB free.");
}

#[test]
fn many_removals_keep_the_music_unless_asked() {
    let (title, _, rows) = shown(SyncView::ManyRemovals { count: 40, of: 60 });
    assert_eq!(title, "Remove 40 songs?");
    assert_eq!(rows, ["sync_dismiss", "sync_confirm"]);
}

#[test]
fn a_new_card_is_used_only_when_asked() {
    assert_eq!(
        shown(SyncView::NewCard).2,
        ["sync_dismiss", "sync_new_card"]
    );
}

#[test]
fn a_running_sync_can_be_cancelled_once() {
    let copying = SyncStep::Copying {
        done: 3,
        of: 25,
        bytes: 14_000_000,
    };
    let (_, body, rows) = shown(SyncView::Working(copying));
    assert_eq!((&*body, &*rows[0]), ("3 of 25 songs, 14 MB", "sync_cancel"));
    let comparing = SyncStep::Comparing {
        done: 12_450,
        of: 14_000,
    };
    let (title, body, rows) = shown(SyncView::Working(comparing));
    assert_eq!((&*title, &*rows[0]), ("Comparing Music…", "sync_cancel"));
    assert_eq!(body, "12\u{a0}450 of 14\u{a0}000 songs on the card");
    assert!(shown(SyncView::Working(SyncStep::Cancelling)).2.is_empty());
}

#[test]
fn a_finished_sync_says_what_it_left() {
    let done = SyncDone {
        added: 1,
        removed: 2,
        kept: 1,
        deferred: 1,
        stale: false,
        scanning: true,
        ..SyncDone::default()
    };
    let said = "1 song added, 2 removed. The song that plays is updated next time. \
                1 file changed on the card and left alone.";
    assert_eq!(shown(SyncView::Done(done)).1, said);
    assert_eq!(
        shown(SyncView::Done(SyncDone::default())).1,
        "Everything is up to date."
    );
}

#[test]
fn photos_have_their_own_words() {
    let working = |step| shown(SyncView::Working(step));
    let looking = working(SyncStep::Finishing { photos: true });
    assert_eq!(looking.0, "Looking for Photos…");
    assert_eq!(looking.2, ["sync_cancel"]);
    let (title, body, _) = working(SyncStep::Photos { done: 3, of: 52 });
    assert_eq!((&*title, &*body), ("Copying Photos…", "3 of 52 photos"));
    let done = |added, photos, photos_failed| {
        let done = SyncDone {
            added,
            photos,
            photos_failed,
            ..SyncDone::default()
        };
        shown(SyncView::Done(done)).1
    };
    assert_eq!(done(0, (1, 0), false), "1 photo added.");
    assert_eq!(done(2, (0, 3), false), "2 songs added. 3 photos removed.");
    let failed = "Everything is up to date. The photos could not be synced.";
    assert_eq!(done(0, (0, 0), true), failed);
}

#[test]
fn star_ratings_are_synced_when_switched_on() {
    let ui = Ui {
        sync: SyncView::Ready { last: None },
        ..Ui::default()
    };
    let mut m = AppModel::default();
    let kind = |m: &AppModel| page(&ui, m).rows.remove(1).kind;
    assert_eq!(kind(&m), RowKind::Toggle(false));
    m.settings.sync_stars = true;
    assert_eq!(kind(&m), RowKind::Toggle(true));
    let done = |stars_failed| {
        shown(SyncView::Done(SyncDone {
            stars_failed,
            ..Default::default()
        }))
    };
    assert_eq!(done(false).1, "Everything is up to date.");
    assert!(done(true)
        .1
        .ends_with(" The star ratings could not be synced."));
}
