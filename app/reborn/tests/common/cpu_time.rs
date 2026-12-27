//! For the tests that compare how long work takes. The crates take this file in.

/// What `work` gives, and the seconds of processor time it took this thread: neither other programs
/// nor other threads count, so not what `work` waits for either.
pub fn cpu_time<T>(work: impl FnOnce() -> T) -> (T, f64) {
    let before = used();
    let done = work();
    (done, used() - before)
}

#[cfg(target_os = "linux")]
fn used() -> f64 {
    // The kernel brings the number up to date when the thread leaves the processor.
    std::thread::sleep(std::time::Duration::from_nanos(1));
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    let nanoseconds = text.split(' ').next().unwrap();
    nanoseconds.parse::<u64>().unwrap() as f64 / 1e9
}

/// Elsewhere the time on the clock.
#[cfg(not(target_os = "linux"))]
fn used() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let start = START.get_or_init(std::time::Instant::now);
    start.elapsed().as_secs_f64()
}
