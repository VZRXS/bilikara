// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use std::env::{self, VarError};
use std::path::Path;
use std::process::{Command, Output};

const DECLARED: &str = "BILIKARA_SOURCE_COMMIT";
// CI pins the checkout commit before running multiple build and packaging steps.
const CHECKED_OUT: &str = "BILIKARA_BUILD_CHECKOUT_COMMIT";

fn git(args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("Cannot run Git to resolve {DECLARED}: {error}"))
}

fn git_text(output: &Output) -> &str {
    assert!(
        output.status.success(),
        "Cannot resolve the checked-out source commit. Set {DECLARED} to the full source SHA: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    std::str::from_utf8(&output.stdout).expect("Git output must be UTF-8")
}

fn checkout_commit() -> String {
    let output = git(&[
        "rev-parse",
        "--path-format=absolute",
        "HEAD",
        "--git-path",
        "HEAD",
    ]);
    let mut lines = git_text(&output).lines();
    let commit = lines.next().expect("Git HEAD commit");
    println!(
        "cargo:rerun-if-changed={}",
        lines.next().expect("Git HEAD path")
    );

    let symbolic = git(&["symbolic-ref", "--quiet", "HEAD"]);
    if symbolic.status.code() != Some(1) {
        let paths = git(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            git_text(&symbolic).trim(),
            "--git-path",
            "packed-refs",
        ]);
        let mut paths = git_text(&paths).lines();
        let branch = Path::new(paths.next().expect("Git branch ref path"));
        if branch.is_file() {
            println!("cargo:rerun-if-changed={}", branch.display());
        } else {
            println!(
                "cargo:rerun-if-changed={}",
                paths.next().expect("Git packed-refs path")
            );
            // A commit to a packed branch can create a new loose ref.
            if let Some(directory) = branch.ancestors().skip(1).find(|path| path.is_dir()) {
                println!("cargo:rerun-if-changed={}", directory.display());
            }
        }
    }
    commit.to_owned()
}

fn read_commit(variable: &str) -> Option<String> {
    match env::var(variable) {
        Ok(commit) => Some(commit),
        Err(VarError::NotPresent) => None,
        Err(VarError::NotUnicode(_)) => {
            panic!("{variable} must be a 40-character lowercase hex SHA")
        }
    }
}

// Compile only translation identifiers into native Host diagnostics. Client-supplied
// keys and codes must match this checkout's vocabulary, irrespective of language.
fn diagnostic_keys() {
    let path = "../static/i18n.json";
    println!("cargo:rerun-if-changed={path}");
    let catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).expect("read i18n catalog"))
            .expect("parse i18n catalog");
    let mut keys: Vec<_> = catalog["languages"]["en"]
        .as_object()
        .expect("English catalog")
        .keys()
        .collect();
    keys.sort_unstable();
    std::fs::write(
        Path::new(&env::var_os("OUT_DIR").unwrap()).join("diagnostic_keys.rs"),
        format!("&{keys:?}"),
    )
    .expect("write diagnostic key allowlist");
}

fn main() {
    if env::var_os("CARGO_FEATURE_NATIVE_HOST").is_some() {
        diagnostic_keys();
    }
    if env::var_os("CARGO_FEATURE_CAST_SKIA").is_some() {
        // Its build script would otherwise download without any check.
        println!("cargo:rerun-if-env-changed=SKIA_BINARIES_URL");
        let archive = env::var("SKIA_BINARIES_URL").unwrap_or_default();
        assert!(
            archive.starts_with("file://"),
            "cast-skia needs the archive that `cargo run --manifest-path xtask/Cargo.toml -- cast-skia` verifies"
        );
    }
    println!("cargo:rerun-if-env-changed={DECLARED}");
    println!("cargo:rerun-if-env-changed={CHECKED_OUT}");
    let (commit, origin, input) = match read_commit(DECLARED) {
        Some(commit) => (commit, "declared", DECLARED),
        None => (
            read_commit(CHECKED_OUT).unwrap_or_else(checkout_commit),
            "checkout",
            "Git checkout SHA",
        ),
    };
    assert!(
        commit.len() == 40
            && commit
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
        "{input} must be a 40-character lowercase hex SHA"
    );
    println!("cargo:rustc-env={DECLARED}={commit}");
    println!("cargo:rustc-env=BILIKARA_SOURCE_COMMIT_ORIGIN={origin}");
}
