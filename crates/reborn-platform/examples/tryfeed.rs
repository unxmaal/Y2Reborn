//! Reads real feeds and fetches the newest episode of each: `cargo run --example tryfeed -- URL...`
use reborn_platform::podcasts::{ending, fetch, Body, Cancel, Net, Wanted};

fn main() {
    for url in std::env::args().skip(1) {
        let get = |url: &str, most, episode| {
            let mut bytes = Vec::new();
            let wanted = Wanted {
                url,
                typed: None,
                etag: "",
                most,
                episode,
                within: if episode { 0 } else { 60 },
            };
            let body = Body::Memory(&mut bytes);
            let got = fetch(
                Net::default(),
                &wanted,
                body,
                &Cancel::default(),
                &mut |_| {},
            );
            (got, bytes)
        };
        println!("== {url}");
        let (got, bytes) = get(&url, reborn_core::feed::MAX_BYTES as u64, false);
        println!("{got:?}");
        let Some(feed) = reborn_core::feed::read(&bytes) else {
            println!("NO FEED");
            continue;
        };
        println!("{}: {} episodes", feed.title, feed.episodes.len());
        if let Some(e) = feed.episodes.first() {
            println!(
                "{:?} {:?} {:?} {}",
                e.published, e.seconds, e.bytes, e.title
            );
            let (got, bytes) = get(&e.url, 1_000_000_000, true);
            println!("{got:?} {:?}", ending(&bytes));
        }
    }
}
