use super::LogoFetcher;

/// A logo that cannot be fetched is settled: asking again sends nothing
/// and finishing it asks for no new frame (the redraw loop of 5.1–6).
#[test]
fn a_failed_logo_is_never_asked_for_again() {
    let cache = std::env::temp_dir().join(format!("reborn-logos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    let mut fetcher = LogoFetcher::spawn(cache.clone()).unwrap();
    let key = reborn_core::logo_key("not a web address");
    fetcher.want(key, "not a web address");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut frames = 0;
    while !fetcher.is_settled(key) && std::time::Instant::now() < deadline {
        frames += fetcher.finished();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(fetcher.is_settled(key));
    assert_eq!(frames, 0, "a failure asks for no frame");
    fetcher.want(key, "not a web address");
    assert!(fetcher.pending.is_empty(), "never sent again");
    let _ = std::fs::remove_dir_all(cache);
}

/// Wi-Fi back or the cache cleared: a failed logo may be asked for again.
#[test]
fn a_failed_logo_is_asked_for_again_once_forgotten() {
    let cache = std::env::temp_dir().join(format!("reborn-logos-again-{}", std::process::id()));
    let mut fetcher = LogoFetcher::spawn(cache.clone()).unwrap();
    fetcher.settle(7);
    fetcher.want(7, "not a web address");
    assert!(fetcher.pending.is_empty());
    fetcher.forget_failures();
    fetcher.want(7, "not a web address");
    assert!(fetcher.pending.contains(&7));
    drop(fetcher);
    let _ = std::fs::remove_dir_all(cache);
}

#[test]
fn clearing_the_cache_removes_covers_and_logos_and_nothing_else() {
    let root = std::env::temp_dir().join(format!("reborn-clear-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cache = root.join("cache");
    let logo = reborn_platform::radio::logo_file(&cache, 1);
    std::fs::create_dir_all(logo.parent().unwrap()).unwrap();
    std::fs::create_dir_all(cache.join("other")).unwrap();
    let missing = logo.with_extension("none");
    let (cover, kept) = (cache.join("thumb4-1.t128"), cache.join("other/file"));
    for file in [&cover, &logo, &missing, &kept] {
        std::fs::write(file, b"x").unwrap();
    }
    super::clear_cache(&cache).unwrap();
    assert!(!cover.exists(), "covers");
    assert!(!logo.exists() && !missing.exists(), "logos");
    assert!(kept.exists(), "another folder is not touched");
    std::fs::remove_dir_all(root).unwrap();
}
