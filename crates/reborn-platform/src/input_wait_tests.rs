use super::*;
use std::{
    io::Write,
    os::{fd::AsFd, unix::net::UnixStream},
    thread,
};

#[test]
fn without_buttons_the_others_still_end_the_wait() {
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let wait = |timeout| wait_any(None, timeout, std::iter::once(reader.as_fd())).unwrap();
    assert!(!wait(Duration::from_millis(2)));
    let writing = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        writer.write_all(b"x").unwrap();
        writer
    });
    assert!(wait(Duration::from_secs(10)));
    writing.join().unwrap();
}
