//! The program as started from a terminal.

use std::process::Command;

#[test]
fn help_is_an_answer_not_an_error() {
    for option in ["--help", "-h"] {
        let out = Command::new(env!("CARGO_BIN_EXE_syscarta"))
            .arg(option)
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{option}");
        assert!(text.contains("--json FILE"), "{option}: {text}");
        assert!(out.stderr.is_empty(), "{option}");
    }
}

#[test]
fn an_unknown_option_is_still_an_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_syscarta"))
        .arg("--nonsense")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8(out.stderr).unwrap();
    assert!(text.contains("Unknown option --nonsense"), "{text}");
}

/// The installer starts the program this way and waits for it to end.
#[test]
#[cfg(windows)]
fn the_installer_gets_a_quiet_answer() {
    for step in ["install", "updated", "obsolete", "uninstall"] {
        let out = Command::new(env!("CARGO_BIN_EXE_syscarta"))
            .args([&format!("--veloapp-{step}"), "0.1.0"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{step}: {said}");
        assert!(out.stdout.is_empty() && said.is_empty(), "{step}: {said}");
    }
}

/// A computer fresh from the shop does not have Microsoft's C++ files.
#[test]
#[cfg(windows)]
fn the_program_needs_no_extra_microsoft_files() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_syscarta")).unwrap();
    let text = String::from_utf8_lossy(&program).to_lowercase();
    assert!(!text.contains("vcruntime140.dll"));
}
