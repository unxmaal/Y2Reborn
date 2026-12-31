//! Headphones in a pocket and a car: which of two Bluetooth devices gets the sound.
use super::clocks_tests::{listen, passes, sounds};
use super::memos_tests as memos;
use super::*;
use crate::memos::{moving, recording};
use avrcp::{Press, RemoteAction};
use reborn_core::{Action, AudioOutput, BluetoothPcm, Effect, MemoRequest, Screen};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};

const PODS: &str = "00:00:00:00:00:01";
const CAR: &str = "00:00:00:00:00:02";

fn path(address: &str) -> String {
    format!("/dev_{}", address.replace(':', "_"))
}

struct Two {
    p: Player,
    states: SyncSender<bluetooth::Status>,
    now: bluetooth::Status,
    _commands: Receiver<bluetooth::Command>,
}
impl Two {
    /// One long song, paused, nothing connected.
    fn new(name: &str) -> Self {
        let mut p = Player::new(name, &[30, 30, 30], 0, RepeatMode::Off, false);
        p.until(1, 200);
        p.rt.pause();
        p.rt.listening.headphones = Some(false);
        Self::with(p)
    }
    fn with(mut p: Player) -> Self {
        let (mut service, commands) = bluetooth::Bluetooth::detached().unwrap();
        let (states, events) = sync_channel(4);
        service.events = events;
        p.rt.bluetooth = Some(service);
        let now = bluetooth::Status {
            available: true,
            powered: true,
            bluealsa: true,
            ..Default::default()
        };
        let mut two = Self {
            p,
            states,
            now,
            _commands: commands,
        };
        two.tell();
        two
    }
    fn tell(&mut self) {
        self.states.send(self.now.clone()).unwrap();
        self.pass();
    }
    fn pass(&mut self) {
        self.p.main.bluetooth(&mut self.p.rt);
        self.p.pass();
    }
    /// As in the log: first the device alone, then its stream.
    fn connects(&mut self, address: &str, name: &str) {
        let path = path(address);
        self.now.devices.retain(|d| d.address != address);
        self.now.devices.push(bluetooth::Device {
            path: path.clone(),
            address: address.into(),
            name: name.into(),
            connected: true,
            audio: true,
            paired: true,
            bonded: true,
            ..Default::default()
        });
        self.tell();
        self.now.pcms.push(BluetoothPcm {
            object: format!("/pcm{path}"),
            device: path,
            transport: "A2DP-source".into(),
            mode: "sink".into(),
            codec: Some("AAC".into()),
            format: Some(0x8210),
            rate: Some(44_100),
            channels: Some(2),
            transport_generation: self.now.pcms.len() as u64 + 1,
            ..Default::default()
        });
        self.tell();
    }
    fn leaves(&mut self, address: &str) {
        let device = (self.now.devices.iter_mut())
            .find(|d| d.address == address)
            .unwrap();
        device.connected = false;
        let path = device.path.clone();
        self.now.pcms.retain(|p| p.device != path);
        self.tell();
    }
    fn on(&self) -> Option<&str> {
        match &self.p.rt.model.output {
            AudioOutput::Bluetooth(address) => Some(address),
            AudioOutput::Wired => None,
        }
    }
    fn press(&mut self, action: RemoteAction, device: Option<&str>) {
        let device = device.map(path);
        self.p.rt.remote_press(Press { action, device }).unwrap();
        self.pass();
    }
    fn plays(&mut self) {
        self.p.rt.effect(Effect::TogglePlayback).unwrap();
        self.pass();
        // One change of the output at a time: the next step comes when this one is through.
        let limit = Instant::now() + Duration::from_secs(8);
        while self.p.rt.listening.pending_reconfiguration.is_some() {
            assert!(Instant::now() < limit, "the output opens");
            self.pass();
        }
        assert!(self.p.rt.music_active());
    }
    fn plug(&mut self, plugged: bool) {
        self.p.rt.listening.jack_pending = Some(plugged);
        self.p.main.ui_and_jack(&mut self.p.rt);
        self.pass();
    }
    fn select(&mut self) {
        let effect = (self.p.rt.ui).action(&mut self.p.rt.model, &[], Action::Select);
        self.p.rt.effect(effect).unwrap();
    }
    fn offer(&mut self) -> Option<String> {
        self.p.rt.ui.observe(&self.p.rt.model);
        let offer = self.p.rt.ui.sound_offer.as_ref()?;
        (self.p.rt.ui.notice == offer.text).then(|| offer.text.clone())
    }
}

/// 2026-12-30, 09:38: the headphones in the pocket first, then the car, then music.
#[test]
fn the_drive_home_plays_in_the_car() {
    let mut t = Two::new("two-drive");
    t.connects(PODS, "Pods");
    assert_eq!(t.on(), Some(PODS));
    t.connects(CAR, "Car");
    assert_eq!(t.on(), Some(CAR));
    t.plays();
    t.press(RemoteAction::Next, Some(CAR));
    assert_eq!((t.on(), t.p.playing()), (Some(CAR), 2));
}

#[test]
fn a_press_brings_the_sound_to_where_it_was_made() {
    for (action, song, moves) in [
        (RemoteAction::Next, 2, true),
        (RemoteAction::Previous, 1, true),
        (RemoteAction::Play, 1, true),
        (RemoteAction::Toggle, 1, true),
        (RemoteAction::Pause, 1, false),
    ] {
        let mut t = Two::new(&format!("two-press-{action:?}"));
        t.connects(PODS, "Pods");
        t.plays();
        t.connects(CAR, "Car");
        assert_eq!(t.on(), Some(PODS), "music stays where it is");
        t.press(action, None);
        assert_eq!(t.on(), Some(PODS), "not known from where");
        let mut t = Two::new(&format!("two-press-known-{action:?}"));
        t.connects(PODS, "Pods");
        t.plays();
        t.connects(CAR, "Car");
        t.press(action, Some(CAR));
        assert_eq!(t.on(), Some(if moves { CAR } else { PODS }), "{action:?}");
        assert_eq!(t.p.playing(), song, "{action:?}");
        assert_eq!(t.p.rt.music_active(), moves, "{action:?}");
    }
}

#[test]
fn a_press_in_a_pause_plays_where_it_was_made() {
    let mut t = Two::new("two-paused");
    t.connects(CAR, "Car");
    t.connects(PODS, "Pods");
    assert_eq!(t.on(), Some(PODS));
    t.press(RemoteAction::Play, Some(CAR));
    assert_eq!((t.on(), t.p.rt.music_active()), (Some(CAR), true));
}

#[test]
fn while_music_plays_a_second_device_is_offered_and_select_takes_it() {
    let mut t = Two::new("two-offer");
    t.connects(PODS, "Pods");
    t.plays();
    t.p.rt.model.screen_off = true;
    t.connects(CAR, "Car");
    t.p.rt.ui.notice.clear();
    assert_eq!(t.offer(), None, "not in the dark");
    assert_eq!(t.on(), Some(PODS));
    t.p.rt.model.screen_off = false;
    let text = t.offer().unwrap();
    assert_eq!(text, "Car connected. Press Select to use it.");
    // The press was on its way.
    t.select();
    assert_eq!(t.on(), Some(PODS));
    thread::sleep(Duration::from_millis(750));
    t.select();
    assert_eq!(t.on(), Some(CAR));
    assert!(t.p.rt.music_active() && t.offer().is_none());
}

#[test]
fn an_offer_goes_with_its_device() {
    let mut t = Two::new("two-offer-gone");
    t.connects(PODS, "Pods");
    t.plays();
    t.connects(CAR, "Car");
    t.p.rt.ui.notice.clear();
    assert!(t.offer().is_some());
    t.leaves(CAR);
    assert!(t.offer().is_none() && t.p.rt.ui.sound_offer.is_none());
    assert_eq!(t.on(), Some(PODS));
    assert!(t.p.rt.music_active());
}

#[test]
fn a_choice_by_hand_stays_until_its_device_goes() {
    let mut t = Two::new("two-hand");
    t.connects(PODS, "Pods");
    let output = AudioOutput::Bluetooth(PODS.into());
    t.p.rt.effect(Effect::Output(output)).unwrap();
    t.connects(CAR, "Car");
    assert_eq!(t.on(), Some(PODS));
    t.p.rt.ui.notice.clear();
    assert!(t.offer().is_some(), "but it is said");
    t.leaves(PODS);
    assert_eq!(t.on(), Some(CAR));
    assert!(!t.p.rt.music_active());
    t.connects(PODS, "Pods");
    assert_eq!(t.on(), Some(PODS), "the choice went with its device");
}

/// Out of the car with the headphones in the pocket: nothing plays into it.
#[test]
fn when_the_output_goes_the_music_pauses_and_the_other_device_waits() {
    let mut t = Two::new("two-lost");
    t.connects(PODS, "Pods");
    t.connects(CAR, "Car");
    t.plays();
    t.leaves(CAR);
    assert_eq!((t.on(), t.p.rt.music_active()), (Some(PODS), false));
    assert_eq!(t.p.rt.ui.notice, "Paused. Sound now goes to Pods");
    t.plays();
    assert_eq!(t.on(), Some(PODS));
}

/// A plug in the jack is a choice of its own.
#[test]
fn when_the_output_goes_a_plug_in_the_jack_comes_first() {
    let mut t = Two::new("two-jack");
    t.connects(PODS, "Pods");
    t.connects(CAR, "Car");
    t.p.rt.listening.headphones = Some(true);
    t.leaves(CAR);
    assert_eq!(t.on(), None);
}

/// AirPods wake in a pocket while music plays through the plug.
#[test]
fn music_in_plugged_headphones_stays_there_and_the_device_is_offered() {
    let mut t = Two::new("two-plug");
    t.plug(true);
    t.plays();
    t.connects(PODS, "Pods");
    assert!(t.on().is_none() && t.p.rt.music_active());
    assert_eq!(
        t.offer().unwrap(),
        "Pods connected. Press Select to use it."
    );
    // Declined, then paused: still in the ears.
    t.p.rt.ui.sound_offer = None;
    t.p.rt.pause();
    t.pass();
    assert_eq!(t.on(), None);
    // The plug goes: as when any other output goes.
    t.plays();
    t.plug(false);
    assert_eq!((t.on(), t.p.rt.music_active()), (Some(PODS), false));
    assert_eq!(t.p.rt.ui.notice, "Paused. Sound now goes to Pods");
}

#[test]
fn a_silent_plug_or_the_speaker_gives_way_a_plug_chosen_by_hand_does_not() {
    for (name, plug, plays, by_hand, goes) in [
        ("silent", true, false, false, true),
        ("speaker", false, true, false, true),
        ("chosen", true, false, true, false),
        ("chosen-speaker", false, false, true, true),
    ] {
        let mut t = Two::new(&format!("two-plug-{name}"));
        t.plug(plug);
        if by_hand {
            t.p.rt.effect(Effect::Output(AudioOutput::Wired)).unwrap();
        }
        if plays {
            t.plays();
        }
        t.connects(PODS, "Pods");
        assert_eq!(t.on().is_some(), goes, "{name}");
        assert_eq!(t.p.rt.music_active(), plays, "{name}");
    }
}

impl Two {
    /// The Bluetooth stream the music was opened on; none on the plug or the speaker.
    fn stream(&self) -> Option<u64> {
        self.p.rt.listening.active_transport_generation
    }
}

/// Play after a pause opens the output the player names, whatever the pause still held (y2r-kg2z:
/// the plug went, the player named the headphones, and the music went on in the speaker).
#[test]
fn play_after_a_pause_sounds_where_the_output_went() {
    for by in ["button", "headphones"] {
        let mut t = Two::new(&format!("two-held-{by}"));
        t.plug(true);
        t.plays();
        t.connects(PODS, "Pods");
        t.plug(false);
        assert_eq!((t.on(), t.p.rt.music_active()), (Some(PODS), false));
        match by {
            "button" => t.plays(),
            _ => t.press(RemoteAction::Play, Some(PODS)),
        }
        assert_eq!((t.on(), t.stream()), (Some(PODS), Some(1)), "{by}");
    }
}

#[test]
fn an_output_chosen_in_a_pause_gets_the_music() {
    let mut t = Two::new("two-held-chosen");
    t.plug(true);
    t.plays();
    t.connects(PODS, "Pods");
    t.p.rt.pause();
    let to = |output| Effect::Output(output);
    t.p.rt
        .effect(to(AudioOutput::Bluetooth(PODS.into())))
        .unwrap();
    t.plays();
    assert_eq!((t.on(), t.stream()), (Some(PODS), Some(1)));
    // Back to the plug in the next pause (no sound card here to open it).
    t.p.until(1, 400);
    t.p.rt.pause();
    assert!(t.p.rt.listening.playback.is_held());
    t.p.rt.effect(to(AudioOutput::Wired)).unwrap();
    assert!(t.on().is_none() && !t.p.rt.listening.playback.is_held());
}

/// The same headphones chosen again in a pause: their stream is still known, so another one in its
/// place (a new codec) is noticed and opened.
#[test]
fn the_same_output_chosen_again_in_a_pause_keeps_an_eye_on_its_stream() {
    let mut t = Two::new("two-held-again");
    t.connects(PODS, "Pods");
    t.plays();
    t.p.until(1, 400);
    t.p.rt.pause();
    assert!(t.p.rt.listening.playback.is_held());
    let pods = AudioOutput::Bluetooth(PODS.into());
    t.p.rt.effect(Effect::Output(pods)).unwrap();
    assert_eq!(t.stream(), Some(1), "still held, still known");
    t.now.pcms[0].transport_generation = 7;
    t.tell();
    t.plays();
    t.p.main.transport_epoch(&mut t.p.rt);
    assert_eq!((t.on(), t.stream()), (Some(PODS), Some(7)));
}

/// As for the equalizer: Play after the pause begins with the setting that was chosen in it.
#[test]
fn crossfade_and_gapless_changed_in_a_pause_count_from_the_next_play() {
    for effect in [Effect::SetCrossfade(4_000), Effect::SetGapless(false)] {
        let mut t = Two::new("two-held-setting");
        t.plug(true);
        t.plays();
        t.p.rt.pause();
        assert!(t.p.rt.listening.playback.is_held());
        t.p.rt.effect(effect.clone()).unwrap();
        assert!(!t.p.rt.listening.playback.is_held(), "{effect:?}");
    }
}

#[test]
fn a_pause_without_another_output_goes_on_in_place() {
    let mut t = Two::new("two-held-same");
    t.plug(true);
    t.plays();
    t.p.rt.pause();
    let before = t.p.rt.model.generation;
    t.p.rt.effect(Effect::Output(AudioOutput::Wired)).unwrap();
    t.plays();
    assert_eq!(t.p.rt.model.generation, before);
}

/// The choice ends with the plug.
#[test]
fn another_plug_is_not_the_one_that_was_chosen() {
    let mut t = Two::new("two-plug-again");
    t.plug(true);
    t.p.rt.effect(Effect::Output(AudioOutput::Wired)).unwrap();
    t.plug(false);
    t.plug(true);
    t.connects(PODS, "Pods");
    assert_eq!(t.on(), Some(PODS));
}

#[test]
fn a_recording_knows_nothing_of_a_device_that_connects_or_presses() {
    let (p, _) = memos::player("two-devices", memos::NOISE);
    let mut t = Two::with(p);
    t.p.rt.listening.headphones = Some(false);
    memos::ask(&mut t.p, MemoRequest::Record);
    passes(&mut t.p, "recording", memos::heard(500));
    t.connects(PODS, "Pods");
    t.connects(CAR, "Car");
    for action in [RemoteAction::Next, RemoteAction::Play, RemoteAction::Pause] {
        t.press(action, Some(CAR));
    }
    assert!(recording() && t.on().is_none() && !t.p.rt.music_active());
    assert!(t.p.rt.ui.sound_offer.is_none(), "Select would end it");
    passes(&mut t.p, "goes on", memos::heard(1_500));
    memos::ask(&mut t.p, MemoRequest::Stop);
    passes(&mut t.p, "saved", memos::done);
    t.pass();
    assert!(t.on().is_some() && !t.p.rt.music_active());
}

#[test]
fn a_memo_that_plays_is_heard_to_its_end_where_it_began() {
    let (mut p, _) = memos::player("two-devices-play", memos::NOISE);
    let out = listen(&mut p);
    let mut t = Two::with(p);
    memos::ask(&mut t.p, MemoRequest::Record);
    passes(&mut t.p, "recording", memos::heard(20_000));
    memos::ask(&mut t.p, MemoRequest::Stop);
    passes(&mut t.p, "saved", memos::done);
    memos::ask(&mut t.p, MemoRequest::Play(0));
    passes(&mut t.p, "sound", sounds(&out));
    t.connects(CAR, "Car");
    t.press(RemoteAction::Next, Some(CAR));
    assert!(moving() && t.on().is_none() && t.p.rt.ui.sound_offer.is_none());
    // Held from the car, and still no other output.
    t.press(RemoteAction::Toggle, Some(CAR));
    assert!(moving() && t.on().is_none() && !t.p.rt.music_active());
    t.p.rt.model.screen = Screen::Home;
    passes(&mut t.p, "left", |_| !moving());
    t.pass();
    assert!(t.on() == Some(CAR) && !t.p.rt.music_active());
}
