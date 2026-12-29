//! For a test that compares how long work takes: what it says when it fails. A crate takes this file in.

/// How often this thread was given a new page of memory; 0 where the system does not tell.
pub fn page_faults() -> u64 {
    let text = std::fs::read_to_string("/proc/thread-self/stat").unwrap_or_default();
    let after_name = text.rsplit(')').next().unwrap_or_default();
    let field = after_name.split_whitespace().nth(7);
    field.and_then(|n| n.parse().ok()).unwrap_or(0)
}
