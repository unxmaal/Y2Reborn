//! Asks the platform about Tailscale, on a thread: a sign-in takes many seconds.
use crate::client::{connect, exchange};
use serde::Deserialize;
use std::sync::mpsc::{channel, Receiver};
pub use y2p_contract::request::Request;

/// The longest sign-in address the page can show, as a code and in letters.
pub const ADDRESS_LIMIT: usize = 213;

/// The platform's answer. No `Debug`: the sign-in address must not reach a log.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Told {
    pub state: String,
    /// Seconds until it switches itself off.
    pub ends_in: Option<i64>,
    pub name: Option<String>,
    pub address: Option<String>,
    pub login_url: Option<String>,
    /// After a sign-out: whether the network knows.
    pub network_told: Option<bool>,
}

pub type Answer = Result<Told, String>;
pub type Asker = fn(Request) -> Receiver<Answer>;

/// The answer, or the platform's word for what went wrong. A lost thread is a closed channel.
pub fn ask(request: Request) -> Receiver<Answer> {
    let (tell, told) = channel();
    let _ = std::thread::Builder::new()
        .name("tailnet".into())
        .spawn(move || tell.send(call(y2p_contract::request::SOCKET, &request)));
    told
}

/// The player is reached from afar: an SSH session over Tailscale is open, or Tailscale runs until
/// it is switched off. Two looks at files, nothing is asked; the platform keeps no state of it that
/// the player may read.
pub fn reached_from_afar() -> bool {
    let sockets = std::fs::read_to_string("/proc/net/tcp").unwrap_or_default();
    afar(&sockets, || std::path::Path::new(TIMED).exists())
}
/// There while Tailscale runs for a time only (`tailnet on MINUTES`).
const TIMED: &str = "/run/y2/tailnet.json";

fn afar(sockets: &str, timed: impl Fn() -> bool) -> bool {
    // 127.0.0.1:22 with a peer; tailscaled's proxy listening on 127.0.0.1:1055.
    let has = |local: &str, state: &str| {
        sockets.lines().any(|line| {
            let mut words = line.split_ascii_whitespace().skip(1);
            words.next() == Some(local) && words.nth(1) == Some(state)
        })
    };
    has("0100007F:0016", "01") || (has("0100007F:041F", "0A") && !timed())
}

fn call(socket: &str, request: &Request) -> Answer {
    let client = connect(socket).ok_or("no_answer")?;
    let (answer, output) = exchange(client, request)?;
    match answer.failure {
        Some(failure) => Err(failure),
        None => read(&output, answer.exit == Some(0)),
    }
}

fn read(output: &[u8], success: bool) -> Answer {
    #[derive(Deserialize)]
    struct Refusal {
        reason: String,
    }
    if !success {
        let refusal = serde_json::from_slice::<Refusal>(output);
        return Err(refusal.map_or_else(|_| "unreadable".into(), |r| r.reason));
    }
    let told: Told = serde_json::from_slice(output).map_err(|_| "unreadable")?;
    let usable = |url: &String| {
        let web = url.starts_with("https://") || url.starts_with("http://");
        web && url.len() <= ADDRESS_LIMIT && url.bytes().all(|b| b.is_ascii_graphic())
    };
    if !told.login_url.iter().all(usable) {
        return Err("no_usable_address".into());
    }
    Ok(told)
}

#[cfg(test)]
#[path = "tailnet_tests.rs"]
mod tests;
