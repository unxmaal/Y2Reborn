//! Headphones in a pocket and a car: which of two Bluetooth devices gets the sound.
use super::*;
use avrcp::{Press, RemoteAction};
use reborn_core::{Action, AudioOutput, BluetoothPcm, Effect};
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
        assert!(self.p.rt.music_active());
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
    assert_eq!(text, "Car is connected. Press Select to hear it there.");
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
