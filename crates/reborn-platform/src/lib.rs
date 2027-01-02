pub mod allocation_counts;
pub mod avrcp;
pub mod bluetooth;
pub mod changes;
pub mod client;
pub mod codecs;
pub mod contract;
mod device;
pub mod fm;
pub mod geo;
pub mod haptics;
pub mod hardware;
pub mod input;
pub mod jack;
pub mod kernel_events;
pub mod lastfm;
pub mod listens;
pub mod lrclib;
pub mod memos;
pub mod music_sync;
mod native;
pub mod party;
pub mod playlists;
pub mod podcasts;
pub mod power;
pub mod power_history;
pub mod radio;
mod radiod;
mod reach;
pub use y2p_contract::radiod::Radio;
pub mod scrobble;
pub mod sd_window;
pub mod share;
pub mod skin_pictures;
pub mod sound;
pub mod stars;
pub mod storage;
pub mod tailnet;
pub mod whats_new;
pub mod wifi;
pub mod workload;

/// How a thread is scheduled against the rest of the player.
enum ThreadClass {
    /// Yields to playback and the UI: nice 10.
    Background,
    /// Runs before everything that is not real-time: SCHED_FIFO at the lowest priority.
    Audio,
}

/// Schedule the calling thread as `class`; whether the kernel took it.
fn schedule_thread(class: ThreadClass) -> bool {
    // SAFETY: both calls act on the calling thread only, with plain values; nothing is shared.
    unsafe {
        match class {
            ThreadClass::Background => {
                libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 10) == 0
            }
            ThreadClass::Audio => {
                let priority = libc::sched_param { sched_priority: 1 };
                libc::sched_setscheduler(0, libc::SCHED_FIFO, &priority) == 0
            }
        }
    }
}

/// A background helper thread (library scan workers) yields to playback and
/// the UI: nice 10 for this thread only.
pub fn lower_thread_priority() {
    schedule_thread(ThreadClass::Background);
}

/// The thread that writes audio to the output runs before the player's other work (a library
/// scan, covers, the UI), as a phone's mixer thread does: it writes a few milliseconds of audio
/// and sleeps, and when it is late the output runs dry. Threads it starts inherit this, which
/// is wanted: the Bluetooth output's transfer thread is started by its open. False where the
/// kernel refuses (not root: tests, a development host); the thread then runs as before.
pub fn audio_thread_priority() -> bool {
    schedule_thread(ThreadClass::Audio)
}

/// 64 random bits from the kernel's pool (getrandom), the clock if that fails.
pub fn random_u64() -> u64 {
    let mut value = [0u8; 8];
    // SAFETY: getrandom writes at most the buffer's length into it.
    let n = unsafe { libc::getrandom(value.as_mut_ptr().cast(), value.len(), 0) };
    if n == 8 {
        u64::from_ne_bytes(value)
    } else {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9e37_79b9_7f4a_7c15, |d| d.as_nanos() as u64)
    }
}
pub use native::{
    evdev_monotonic_clock, filesystem_uuid, free_bytes, install_signals, monotonic_seconds, space,
    stop_requested,
};

#[cfg(test)]
mod tests {
    /// A script a test runs. Another process writes it: a file this one had open for writing can be
    /// held by a child another test starts meanwhile, and running it then fails with ETXTBSY.
    pub(crate) fn write_program(path: &std::path::Path, text: &str) {
        use std::io::Write;
        let mut writer = std::process::Command::new("/bin/sh")
            .args(["-c", "cat >\"$0\" && chmod 755 \"$0\""])
            .arg(path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = writer.stdin.take().unwrap();
        input.write_all(text.as_bytes()).unwrap();
        drop(input);
        assert!(writer.wait().unwrap().success());
    }

    #[test]
    fn a_program_a_test_wrote_runs_while_other_tests_start_programs() {
        let dir = std::env::temp_dir().join(format!("reborn-programs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::thread::scope(|threads| {
            for n in 0..8 {
                let path = dir.join(format!("program-{n}"));
                threads.spawn(move || {
                    for _ in 0..50 {
                        write_program(&path, "#!/bin/sh\nexit 0\n");
                        assert!(std::process::Command::new(&path)
                            .status()
                            .unwrap()
                            .success());
                    }
                });
            }
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
