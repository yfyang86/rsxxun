//! Regression tests for the project identity: the crate is `xxun`, the
//! binary is `xxun`, the license is Apache-2.0, and the `XXUN_*`
//! environment variables are honored. If any of these fail, the identity
//! drifted.

use std::process::Command;

#[test]
fn package_identity_is_xxun() {
    assert_eq!(env!("CARGO_PKG_NAME"), "xxun");
    assert_eq!(env!("CARGO_PKG_LICENSE"), "Apache-2.0");
    assert_eq!(env!("CARGO_PKG_AUTHORS"), "Yifan Yang");
}

#[test]
fn binary_is_named_xxun_and_reports_the_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_xxun"))
        .arg("--version")
        .output()
        .expect("spawn xxun --version");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        text.starts_with("xxun 0."),
        "--version must identify as `xxun <version>`: {text}"
    );
    assert!(out.status.success());
}

#[test]
fn xxun_environment_variable_is_honored() {
    // XXUN_BIG_BYTES below the file size forces even a small document
    // through the subprocess-isolation path.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let status = Command::new(env!("CARGO_BIN_EXE_xxun"))
        .args(["pdf"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample1.docx"))
        .arg("-o")
        .arg(&out)
        .args(["--nthread", "1", "--mem-limit", "16"])
        .env("XXUN_BIG_BYTES", "1000")
        .output()
        .expect("spawn xxun pdf");
    assert!(status.status.success(), "run failed");
    let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
    assert!(
        timing.contains("isolated subprocess"),
        "small file must go through the subprocess path\n{timing}"
    );
}

#[test]
fn default_threshold_converts_in_process() {
    // Without a threshold override the fixture converts in-process.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let status = Command::new(env!("CARGO_BIN_EXE_xxun"))
        .args(["pdf"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample1.docx"))
        .arg("-o")
        .arg(&out)
        .args(["--nthread", "1", "--mem-limit", "16"])
        .output()
        .expect("spawn xxun pdf");
    assert!(status.status.success());
    let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
    assert!(
        !timing.contains("isolated subprocess"),
        "in-process conversion expected\n{timing}"
    );
}
