//! A card that was away is noticed only by a look without it or by another mount id. Y2Linux
//! keeps a changed card away for longer than the 10 s between two looks in the dark for this.
use super::music_owner_tests::{card, library, player, settle, start};
use super::*;

/// The main loop gets a look at the storages that found `sources`.
fn look(p: &mut Player, sources: &[Source]) {
    // The gate follows the sources first, or the look would count as an old one.
    p.main.observations(&mut p.rt);
    p.rt.power = Value::Null;
    let observation = Observation {
        request: p.rt.background.request().unwrap(),
        power: json!({"supplies": []}),
        // `true` would mount a card on the computer that runs the tests.
        media: Some((false, sources.to_vec())),
        elapsed_ms: 0.,
    };
    p.observer.try_send(observation).unwrap();
    p.main.observations(&mut p.rt);
    assert!(!p.rt.power.is_null(), "the look was not taken");
}

/// Whether a scan began with this look; it has ended on return.
fn scans(p: &mut Player, sources: &[Source]) -> bool {
    p.rt.model.library.last_scan = None;
    look(p, sources);
    let begun = p.rt.model.library.scanning || !p.rt.scanner.idle();
    settle(p);
    begun || p.rt.model.library.last_scan.is_some()
}

#[test]
fn a_changed_card_with_the_same_mount_id_is_scanned_only_after_a_look_without_it() {
    let mut p = player("same-card");
    let card = card(&p);
    let song = card.root.join("gone.wav");
    fs::copy(card.root.join("card.wav"), &song).unwrap();
    start(&mut p);
    settle(&mut p);
    let without = p.rt.model.sources.clone();
    let with = vec![without[0].clone(), card];
    assert!(with[1].mount_id.is_some());
    assert!(scans(&mut p, &with), "the card is put in");
    let all = ["1.wav", "card.wav", "gone.wav"];
    assert_eq!(library(&p), all);

    fs::remove_file(&song).unwrap();
    // Away and back between two looks: nothing tells the player.
    assert!(!scans(&mut p, &with), "a scan for the same source");
    assert_eq!(library(&p), all);

    scans(&mut p, &without);
    assert_eq!(library(&p), all, "a card that is out keeps its songs");
    assert!(scans(&mut p, &with), "no scan after the card was away");
    assert_eq!(library(&p), ["1.wav", "card.wav"]);
}
