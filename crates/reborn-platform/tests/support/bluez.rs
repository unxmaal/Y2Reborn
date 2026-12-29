//! A private bus with a BlueZ on it that hears the player as BlueZ 5.87 does (its media.c and
//! avrcp-player.c) and keeps what a car would be told, with the time.
use dbus::{
    arg::{Dict, PropMap, RefArg, Variant},
    blocking::Connection,
    channel::{Channel, MatchingReceiver, Sender},
    message::MatchRule,
    Message, Path,
};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver},
        Arc, Mutex,
    },
    thread::{spawn, JoinHandle},
    time::{Duration, Instant},
};

const PLAYER: &str = "/org/reborn/player";

type Heard = Arc<Mutex<Vec<(Instant, String)>>>;

pub struct Bluez {
    pub address: String,
    heard: Heard,
    registered: Receiver<()>,
    end: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    bus: Child,
}

#[derive(Default)]
struct Known {
    status: String,
    title: String,
}

fn hear(known: &mut Known, name: &str, value: &dyn RefArg) -> Option<String> {
    match name {
        "PlaybackStatus" => {
            let status = value.as_str()?;
            (known.status != status).then(|| {
                known.status = status.to_owned();
                format!("{status} ({})", known.title)
            })
        }
        // Any metadata is a track change at position 0, the same song's too.
        "Metadata" => {
            let mut fields = value.as_iter()?;
            while let Some(key) = fields.next() {
                let field = fields.next()?;
                if key.as_str() == Some("xesam:title") {
                    known.title = field.as_str().unwrap_or_default().to_owned();
                }
            }
            Some(format!("track {}", known.title))
        }
        // Any position but 0 reaches the car as "seeking".
        "Position" => match value.as_i64()? {
            0 => Some("start".into()),
            _ => Some("seeking".into()),
        },
        _ => None,
    }
}

impl Bluez {
    pub fn start() -> Self {
        let mut bus = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(bus.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_owned();
        let mut channel = Channel::open_private(&address).unwrap();
        channel.register().unwrap();
        let service: Connection = channel.into();
        let known = Arc::new(Mutex::new(Known::default()));
        let (tell, registered) = sync_channel(4);
        let first = known.clone();
        service.start_receive(
            MatchRule::new_method_call(),
            Box::new(move |msg, c| {
                let mut reply = msg.method_return();
                match msg.member().as_deref() {
                    Some("GetManagedObjects") => {
                        let media =
                            HashMap::from([("org.bluez.Media1".to_owned(), PropMap::new())]);
                        reply =
                            reply.append1(HashMap::from([(Path::from("/org/bluez/hci0"), media)]));
                    }
                    Some("RegisterPlayer") => {
                        for (name, value) in properties(&msg) {
                            hear(&mut first.lock().unwrap(), &name, &value.0);
                        }
                        let _ = tell.try_send(());
                    }
                    _ => {}
                }
                let _ = c.send(reply);
                true
            }),
        );
        let heard = Heard::default();
        let notes = heard.clone();
        let mut signals =
            MatchRule::new_signal("org.freedesktop.DBus.Properties", "PropertiesChanged");
        signals.path = Some(PLAYER.into());
        service.add_match_no_cb(&signals.match_str()).unwrap();
        service.start_receive(
            signals,
            Box::new(move |msg, _| {
                for (name, value) in properties(&msg) {
                    if let Some(event) = hear(&mut known.lock().unwrap(), &name, &value.0) {
                        notes.lock().unwrap().push((Instant::now(), event));
                    }
                }
                true
            }),
        );
        service
            .request_name("org.bluez", false, true, false)
            .unwrap();
        let end = Arc::new(AtomicBool::new(false));
        let ending = end.clone();
        let worker = spawn(move || {
            while !ending.load(Ordering::Relaxed) {
                service.process(Duration::from_millis(5)).unwrap();
            }
        });
        Self {
            address,
            heard,
            registered,
            end,
            worker: Some(worker),
            bus,
        }
    }
    pub fn wait_registered(&self) {
        self.registered
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
    }
    /// What the car was told since the last call; `since` is time zero of the times printed.
    pub fn told(&self, case: &str, since: Instant) -> Vec<String> {
        let heard = std::mem::take(&mut *self.heard.lock().unwrap());
        for (at, event) in &heard {
            println!(
                "{case}: {:>5} ms {event}",
                at.duration_since(since).as_millis()
            );
        }
        heard.into_iter().map(|(_, event)| event).collect()
    }
}
impl Drop for Bluez {
    fn drop(&mut self) {
        self.end.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

/// The second argument's entries in the order they were sent.
fn properties(msg: &Message) -> Vec<(String, Variant<Box<dyn RefArg>>)> {
    let mut args = msg.iter_init();
    args.next();
    args.get::<Dict<String, Variant<Box<dyn RefArg>>, _>>()
        .map(|dict| dict.collect())
        .unwrap_or_default()
}
