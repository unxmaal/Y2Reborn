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
            "Connect the charger or charge to half first",
        ),
    ] {
        assert_eq!(install_refusal(error), text);
    }
}
