//! A Bluetooth device that asks to be let in: what the listener reads, and which question an answer
//! is for.
use super::*;
use bluetooth::{Command, Pairing};
use reborn_core::{Action, Effect};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};

const CAR: &str = "/org/bluez/hci0/dev_00_00_00_00_00_02";
const NO_CODE: &str =
    "My Car wants to connect without a code. Allow it only if this is your device.";

struct Asked {
    p: Player,
    states: SyncSender<bluetooth::Status>,
    commands: Receiver<Command>,
}
impl Asked {
    fn new(name: &str) -> Self {
        let mut p = Player::new(name, &[30], 0, RepeatMode::Off, false);
        let (mut service, commands) = bluetooth::Bluetooth::detached().unwrap();
        let (states, events) = sync_channel(4);
        service.events = events;
        p.rt.bluetooth = Some(service);
        Self {
            p,
            states,
            commands,
        }
    }
    /// The platform shows this question; what the listener reads.
    fn reads(&mut self, pending: Option<Pairing>) -> Option<String> {
        let now = bluetooth::Status {
            available: true,
            powered: true,
            devices: vec![bluetooth::Device {
                path: CAR.into(),
                name: "My Car".into(),
                ..Default::default()
            }],
            pending,
            ..Default::default()
        };
        self.states.send(now).unwrap();
        self.p.main.bluetooth(&mut self.p.rt);
        self.p.rt.ui.pairing.clone()
    }
    fn answers(&mut self, accept: bool) -> Option<u64> {
        self.p.rt.effect(Effect::ConfirmPairing(accept)).unwrap();
        let confirm = self.commands.try_iter().find_map(|c| match c {
            Command::Confirm {
                accept: said,
                question,
            } => Some((said, question)),
            _ => None,
        });
        let (said, question) = confirm.expect("an answer");
        assert_eq!(said, accept);
        question
    }
}

fn question(id: Option<u64>, display: &str) -> Pairing {
    Pairing {
        device: CAR.into(),
        display: display.into(),
        question: id,
        without_code: false,
        service: None,
    }
}

#[test]
fn a_request_without_a_code_is_not_shown_as_a_code() {
    let mut a = Asked::new("nocode");
    let code = a.reads(Some(question(Some(1), "482 913")));
    assert_eq!(
        code.as_deref(),
        Some("My Car shows code 482 913. Pair only if the code matches.")
    );
    let without = Pairing {
        without_code: true,
        ..question(Some(2), "none (it connects without a code)")
    };
    assert_eq!(a.reads(Some(without)).as_deref(), Some(NO_CODE));
    // A platform from before the field says it only in the text.
    let older = question(None, "Allow audio device?");
    assert_eq!(a.reads(Some(older)).as_deref(), Some(NO_CODE));
}

#[test]
fn a_paired_device_that_asks_for_something_says_for_what() {
    let mut a = Asked::new("service");
    let asks = Pairing {
        without_code: true,
        service: Some("remote control".into()),
        ..question(Some(1), "none")
    };
    assert_eq!(
        a.reads(Some(asks)).as_deref(),
        Some("My Car asks for remote control. Allow it only if this is your device.")
    );
}

#[test]
fn an_answer_names_the_question_that_was_read() {
    let mut a = Asked::new("names");
    a.reads(Some(question(Some(7), "1")));
    assert_eq!(a.answers(true), Some(7));
    a.reads(Some(question(Some(8), "2")));
    assert_eq!(a.answers(false), Some(8));
    // An older platform gets the answer it knows.
    a.reads(Some(question(None, "3")));
    assert_eq!(a.answers(true), None);
}

/// The next question may read the same: the wheel is back on Cancel all the same.
#[test]
fn another_question_with_the_same_words_starts_on_cancel() {
    let mut a = Asked::new("again");
    a.reads(Some(question(Some(1), "1")));
    let rt = &mut a.p.rt;
    let _ = rt.ui.action(&mut rt.model, &[], Action::NavigateUp);
    assert_eq!(a.p.rt.ui.pairing_focus, 0);
    a.reads(Some(question(Some(1), "1")));
    assert_eq!(a.p.rt.ui.pairing_focus, 0, "the same question stays");
    a.reads(Some(question(Some(2), "1")));
    assert_eq!(a.p.rt.ui.pairing_focus, 1);
}
