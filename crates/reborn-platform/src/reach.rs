#![forbid(unsafe_code)]
//! Where an address from outside may lead: every step is looked up and checked here, and curl connects
//! to exactly the address that was checked.
use crate::podcasts::Failure;
use reborn_core::feed::web_address;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs, UdpSocket};
use std::process::{Command, Stdio};

/// Redirects that are followed.
pub(crate) const MAX_HOPS: usize = 5;

/// The addresses of a name.
pub type Found = Result<Vec<IpAddr>, Failure>;

/// How names are looked up, which addresses are at home, and curl; replaced in tests.
#[derive(Clone, Copy)]
pub struct Net {
    pub look_up: fn(&str, u16) -> Found,
    pub at_home: fn(IpAddr) -> bool,
    pub curl: Option<&'static str>,
}
impl Default for Net {
    fn default() -> Self {
        Self {
            look_up,
            at_home: |ip| at_home(ip) || in_own_network(ip),
            curl: None,
        }
    }
}
pub(crate) fn look_up(host: &str, port: u16) -> Found {
    let host = host.trim_matches(['[', ']']);
    let found = (host, port).to_socket_addrs();
    Ok(found
        .map_err(|_| Failure::NotFound)?
        .map(|a| a.ip())
        .collect())
}

/// Every address that is not one of the open internet: private, this device, the local link,
/// a provider's inner network, multicast, reserved, and all of it wrapped in IPv6.
pub fn at_home(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            matches!(a, 0 | 10 | 127 | 224..=255)
                || (a, b) == (169, 254)
                || (a, b) == (192, 168)
                || (a, b, c) == (192, 0, 0)
                || a == 172 && (16..32).contains(&b)
                || a == 100 && (64..128).contains(&b)
                || a == 198 && (18..20).contains(&b)
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            let inner = |high: u16, low: u16| {
                let [a, b] = high.to_be_bytes();
                let [c, d] = low.to_be_bytes();
                at_home(IpAddr::V4(Ipv4Addr::new(a, b, c, d)))
            };
            match s {
                [0, 0, 0, 0, 0, 0xffff, h, l] | [0x64, 0xff9b, 0, 0, 0, 0, h, l] => inner(h, l),
                [0x2002, h, l, ..] => inner(h, l),
                // Only 2000::/3 is given out; Teredo hides an address of its own.
                [0x2001, 0, ..] => true,
                _ => s[0] & 0xe000 != 0x2000,
            }
        }
    }
}

/// The parts of an address that decide where it leads. Anything curl could read otherwise is refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) secure: bool,
    pub(crate) host: String,
    pub(crate) port: u16,
}
pub(crate) fn target(url: &str) -> Option<Target> {
    if !web_address(url) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let secure = scheme.eq_ignore_ascii_case("https");
    let authority = rest.split(['/', '?', '#']).next()?;
    let place = authority.rsplit_once('@').map_or(authority, |(_, p)| p);
    let (host, port) = if place.starts_with('[') {
        let end = place.find(']')? + 1;
        let (host, port) = place.split_at(end);
        host[1..end - 1].parse::<Ipv6Addr>().ok()?;
        (
            host,
            port.strip_prefix(':').or(port.is_empty().then_some("")),
        )
    } else {
        let (host, port) = place.split_once(':').unwrap_or((place, ""));
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
        if host.is_empty() || host.starts_with('-') || !host.bytes().all(plain) {
            return None;
        }
        (host, Some(port))
    };
    let port = match port? {
        "" if secure => 443,
        "" => 80,
        port => port.parse().ok().filter(|&p| p != 0)?,
    };
    // A backslash or a second @ is where readers of addresses disagree.
    if authority.contains('\\') || authority.matches('@').count() > 1 {
        return None;
    }
    Some(Target {
        secure,
        host: host.to_ascii_lowercase(),
        port,
    })
}
/// The host of an address, as `Wanted::typed` takes it.
pub fn host(url: &str) -> Option<String> {
    target(url).map(|t| t.host)
}

/// An address of this player, or of the IPv6 network it is in: those look like any other.
fn in_own_network(ip: IpAddr) -> bool {
    // Only an address of its own can be bound.
    UdpSocket::bind((ip, 0)).is_ok()
        || match ip {
            IpAddr::V4(_) => false,
            IpAddr::V6(ip) => std::fs::read_to_string("/proc/net/if_inet6")
                .is_ok_and(|interfaces| in_a_network_of(&interfaces, ip)),
        }
}
/// `interfaces`: lines of address, index and length of the network part, all in hex.
fn in_a_network_of(interfaces: &str, ip: Ipv6Addr) -> bool {
    interfaces.lines().any(|line| {
        let mut words = line.split_whitespace();
        let own = words.next().and_then(|w| u128::from_str_radix(w, 16).ok());
        let length = words.nth(1).and_then(|w| u32::from_str_radix(w, 16).ok());
        let (Some(own), Some(length @ 1..=128)) = (own, length) else {
            return false;
        };
        (own ^ u128::from(ip)) >> (128 - length) == 0
    })
}

/// The way from a first address over redirects and playlists.
#[derive(Clone, Debug, Default)]
pub(crate) struct Trail {
    typed: Option<String>,
    /// Where the typed host is: the same device under another name is the same device.
    device: Option<IpAddr>,
    /// Once out in the internet nothing leads back home.
    outside: bool,
    secure: bool,
    /// Http may follow on https: a station's sound, which the directory names without https too.
    plain: bool,
}
/// Where `url` may be fetched from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) addresses: Vec<IpAddr>,
    pub(crate) port: u16,
    pub(crate) home: bool,
}
impl Trail {
    /// `typed`: the host the owner named; only its device may be at home.
    pub(crate) fn new(typed: Option<&str>) -> Self {
        Self {
            typed: typed.map(str::to_owned),
            ..Self::default()
        }
    }
    pub(crate) fn plain(mut self) -> Self {
        self.plain = true;
        self
    }
    /// The addresses `url` may be fetched from, in the order the name server gave them.
    pub(crate) fn step(
        &mut self,
        at_home: fn(IpAddr) -> bool,
        look_up: &dyn Fn(&str, u16) -> Found,
        url: &str,
    ) -> Result<Place, Failure> {
        let to = target(url).ok_or(Failure::BadAddress)?;
        if self.secure && !to.secure && !self.plain {
            return Err(Failure::Unprotected);
        }
        let mut addresses = look_up(&to.host, to.port)?;
        if addresses.is_empty() {
            return Err(Failure::NotFound);
        }
        let typed = self.typed.as_deref() == Some(to.host.as_str());
        let own = |ip: IpAddr| !self.outside && (typed || self.device == Some(ip));
        addresses.retain(|&ip| own(ip) || !at_home(ip));
        let first = *addresses.first().ok_or(Failure::Home)?;
        // Never both: afterwards it is known whether the way has left home.
        let home = at_home(first);
        addresses.retain(|&ip| at_home(ip) == home);
        self.secure = to.secure;
        self.outside |= !home;
        if typed && home {
            self.device = Some(first);
        }
        Ok(Place {
            addresses,
            port: to.port,
            home,
        })
    }
}

/// The address of a `Location`, which may leave out what stays as in `from`. Curl itself takes the
/// dots out of a path.
pub(crate) fn follow(from: &str, location: &str) -> String {
    let (path, query) = location.split_once('?').unwrap_or((location, ""));
    let mut location = path.replace(' ', "%20");
    if !query.is_empty() {
        location = format!("{location}?{}", query.replace(' ', "+"));
    }
    let scheme = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.');
    let absolute = location.split_once("://");
    if absolute.is_some_and(|(s, _)| !s.is_empty() && s.bytes().all(scheme)) {
        return location;
    }
    let Some((scheme, rest)) = from.split_once("://") else {
        return location;
    };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (server, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    if location.starts_with("//") {
        format!("{scheme}:{location}")
    } else if location.starts_with('/') {
        format!("{scheme}://{server}{location}")
    } else if location.starts_with('?') {
        format!("{scheme}://{server}{path}{location}")
    } else {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        format!("{scheme}://{server}{folder}/{location}")
    }
}

/// The player's curl for http(s), one request to what stands in its `config` on standard input. It
/// follows nothing by itself.
pub(crate) fn curl(net: Net) -> Command {
    let mut command = Command::new(net.curl.map_or_else(crate::radio::curl, str::to_owned));
    command
        .args(["-q", "--silent", "--globoff", "--noproxy", "*"])
        .args(["--proto", "=http,https", "--connect-timeout", "10"])
        .args(["--user-agent", crate::radio::USER_AGENT])
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// A line of curl's own configuration. A value with a control character could become a second line.
fn setting(out: &mut String, name: &str, value: &str) -> Result<(), Failure> {
    if value.contains(char::is_control) {
        return Err(Failure::BadAddress);
    }
    let value = value.replace('\\', "\\\\").replace('"', "\\\"");
    out.push_str(&format!("{name} = \"{value}\"\n"));
    Ok(())
}

/// What must not stand in the list of processes.
pub(crate) fn config(url: &str, to: &Place, etag: &str) -> Result<String, Failure> {
    let mut config = String::new();
    setting(&mut config, "url", url)?;
    // Whatever the name says now: the addresses that were checked. No name server knows this one.
    let port = to.port;
    setting(
        &mut config,
        "connect-to",
        &format!("::checked.invalid:{port}"),
    )?;
    let ips = to.addresses.iter().map(|ip| match ip {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    });
    let ips = ips.collect::<Vec<_>>().join(",");
    setting(
        &mut config,
        "resolve",
        &format!("checked.invalid:{port}:{ips}"),
    )?;
    if !etag.is_empty() {
        setting(&mut config, "header", &format!("If-None-Match: {etag}"))?;
    }
    Ok(config)
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
