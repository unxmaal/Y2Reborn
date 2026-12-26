//! What the image build and a reader can rely on in a player that runs without root.
use std::{fs, path::Path};

#[test]
fn the_finished_program_says_it_can_run_without_root() {
    let program = fs::read(env!("CARGO_BIN_EXE_reborn")).unwrap();
    // In two parts, or a program built from this file would have it too.
    let text = ["reborn-without-", "root 1"].concat();
    let found = program.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(found, "{text} is not in the program");
}

fn sources(folder: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = fs::read_to_string(&path).unwrap();
            let ways = ["get-euid(", "get-uid(", "\"U-id:"].map(|way| way.replace('-', ""));
            let asks: usize = ways.iter().map(|way| text.matches(way).count()).sum();
            found.extend((0..asks).map(|_| path.file_name().unwrap().display().to_string()));
        }
    }
}

#[test]
fn only_the_start_asks_who_runs_the_player() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for folder in ["app", "crates"] {
        sources(&root.join(folder), &mut found);
    }
    assert_eq!(found, ["client.rs"]);
}
