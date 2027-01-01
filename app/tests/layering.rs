//! Keeps operating system code in one place.

use std::fs;
use std::path::{Path, PathBuf};

fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
    found
}

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn assert_absent(files: Vec<PathBuf>, words: &[&str]) {
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for word in words {
            assert!(!text.contains(word), "{} contains {word}", file.display());
        }
    }
}

#[test]
fn os_conditions_stay_in_platforms() {
    let platforms = src().join("platforms");
    let files = sources(&src())
        .into_iter()
        .filter(|f| !f.starts_with(&platforms))
        .collect();
    assert_absent(
        files,
        &["target_os", "cfg(windows)", "cfg(unix)", "consts::OS"],
    );
}

#[test]
fn platforms_do_not_build_report_sections() {
    assert_absent(
        sources(&src().join("platforms")),
        &[
            "Section {",
            "Field {",
            "Section::new",
            "Field::new",
            "Sensitivity",
        ],
    );
}

#[test]
fn ui_and_export_do_not_read_facts() {
    let shown = ["ui", "export.rs", "redact.rs"].map(|p| src().join(p));
    let files = sources(&src())
        .into_iter()
        .filter(|f| shown.iter().any(|s| f.starts_with(s)))
        .collect::<Vec<_>>();
    assert!(files.len() >= 5, "the screens and exports were not found");
    assert_absent(files, &["crate::facts", "syscarta::facts"]);
}
