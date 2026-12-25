//! Runs tests/setup-new.sh, the suite of `--setup-repo` and `--new`, against the build under test.

use std::process::Command;

#[test]
fn setup_repo_and_new() {
    let out = Command::new("bash")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/setup-new.sh"))
        .env("GH_AS_BIN", env!("CARGO_BIN_EXE_gh-as"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let last = text.lines().last().unwrap_or_default();
    assert!(
        out.status.success() && last.ends_with(" passed, 0 failed"),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
