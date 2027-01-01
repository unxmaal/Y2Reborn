//! What the owner reads when an install or a rollback did not go on.
use super::*;

#[test]
fn a_lost_answer_does_not_say_that_nothing_was_changed() {
    let text = install_refusal(client::INSTALL_UNKNOWN);
    assert!(!text.contains("Nothing was changed"), "{text}");
    assert_eq!(text, client::INSTALL_UNKNOWN);
}

#[test]
fn a_refusal_reads_as_before() {
    for (error, text) in [
        (
            "Not ready yet. Try again in a moment.",
            "The update couldn't start. Nothing was changed.",
        ),
        ("The signature is wrong", "The update couldn't be verified"),
        (
            "update_needs_charger_or_half_battery",
            "Connect a charger or charge to at least 50%",
        ),
    ] {
        assert_eq!(install_refusal(error), text);
    }
}

#[test]
fn a_refusal_keeps_its_reason_on_the_way_to_the_owner() {
    for (code, text) in [
        (
            "update_needs_charger_or_half_battery",
            "Connect a charger or charge to at least 50%",
        ),
        ("signature_invalid", "The update couldn't be verified"),
        (
            "update_maintenance_required",
            "Use a computer to update this player",
        ),
        (
            "something_new",
            "The update couldn't start. Nothing was changed.",
        ),
    ] {
        assert_eq!(
            install_refusal(&client::install_error(code)),
            text,
            "{code}"
        );
    }
}
