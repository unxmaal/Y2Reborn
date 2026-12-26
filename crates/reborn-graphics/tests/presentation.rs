use std::{env, fs, path::PathBuf, process::Command};

#[test]
fn actual_native_presentation_requires_completion_even_on_first_modeset() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let output = env::temp_dir().join(format!("reborn-present-{}", std::process::id()));
    fs::create_dir(&output).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "libdrm", "gbm", "egl", "glesv2"])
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
        .arg(root.join("tests/presentation.c"))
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
    assert!(Command::new(binary).status().unwrap().success());
    fs::remove_dir_all(output).unwrap();
}

#[test]
fn the_splash_handoff_sends_the_card_and_reads_who_owns_the_display() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let output = env::temp_dir().join(format!("reborn-handoff-{}", std::process::id()));
    fs::create_dir(&output).unwrap();
    let binary = output.join("test");
    let compiled = Command::new("cc")
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fsanitize=undefined",
            "-pthread",
        ])
        .arg(root.join("tests/splash_handoff.c"))
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run = Command::new(binary).arg(&output).output().unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    fs::remove_dir_all(output).unwrap();
}
