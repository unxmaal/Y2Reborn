//! Limits a helper process puts on itself before it reads files nobody vouches for.
use std::{fs, io};

/// Ends with `parent`, holds no inherited descriptor but the standard three, writes no file and
/// uses at most `memory` bytes of private memory. Call it before anything else opens a file.
pub fn confine(parent: u32, memory: u32) -> io::Result<()> {
    let inherited: Vec<libc::c_int> = fs::read_dir("/proc/self/fd")?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|fd| *fd > 2)
        .collect();
    let limit = |most: u32| libc::rlimit {
        rlim_cur: most as _,
        rlim_max: most as _,
    };
    // Short of memory, the kernel takes this process before the player.
    let _ = fs::write("/proc/self/oom_score_adj", "1000");
    // SAFETY: plain values and live structs; nothing in this process owns the closed descriptors.
    let done = unsafe {
        for fd in inherited {
            libc::close(fd);
        }
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) == 0
            && libc::setrlimit(libc::RLIMIT_DATA, &limit(memory)) == 0
            && libc::setrlimit(libc::RLIMIT_FSIZE, &limit(0)) == 0
            // Not 0: that still starts a piped crash reporter, which holds up this process's end.
            && libc::setrlimit(libc::RLIMIT_CORE, &limit(1)) == 0
    };
    if !done {
        return Err(io::Error::last_os_error());
    }
    // It may have died before the death signal was set.
    if std::os::unix::process::parent_id() != parent {
        return Err(io::Error::other("the player is gone"));
    }
    Ok(())
}
