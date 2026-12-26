use std::{env, fs, path::PathBuf, process::Command};

fn lock_case(case: &str) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let output = env::temp_dir().join(format!("reborn-lock-{case}-{}", std::process::id()));
    fs::create_dir(&output).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "alsa"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    let binary = output.join("test");
    let compiled = Command::new("cc")
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fsanitize=undefined",
        ])
        .arg(root.join("tests/lock.c"))
        .args(String::from_utf8(flags.stdout).unwrap().split_whitespace())
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run = Command::new(binary)
        .arg(&output)
        .arg(case)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    eprint!("{said}");
    assert!(run.status.success(), "{}: {said}", run.status);
    fs::remove_dir_all(output).unwrap();
}

#[test]
fn an_existing_lock_that_may_only_be_read_is_taken() {
    lock_case("read-only");
}

#[test]
fn a_link_is_refused() {
    lock_case("link");
}

#[test]
fn a_lock_held_by_sleep_is_busy() {
    lock_case("busy");
}

#[test]
fn a_missing_lock_is_made_as_before() {
    lock_case("missing");
}
