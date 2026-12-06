// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! `devp config recommended --detected` switches on only the build tools in use.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn devp(config: &Path, args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_devp"))
        .args(args)
        .env("DEV_PRUNE_NO_AUTO_SETUP", "1")
        .env("DEV_PRUNE_OFFLINE", "1")
        .env("DEV_PRUNE_CONFIG_DIR", config)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn value(config: &Path, key: &str) -> String {
    let out = devp(config, &["config", "get", key]);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn rust_repository(root: &Path) -> std::path::PathBuf {
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    dev_prune::scanner::git::git_in(&repo)
        .args(["init", "-q"])
        .output()
        .unwrap();
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    repo
}

#[test]
fn only_the_build_tools_a_registered_repository_uses_are_switched_on() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = rust_repository(tmp.path());
    devp(&config, &["link", repo.to_str().unwrap()]);

    let out = devp(&config, &["config", "recommended", "--detected"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("devp config set enable_godot true"), "{text}");
    assert!(value(&config, "enable_cargo").contains("= true"));
    assert!(value(&config, "enable_godot").contains("= false"));
    assert!(value(&config, "allow_manifest_rewrite").contains("= false"));

    // Run again: nothing to add, and what is on stays on.
    devp(
        &config,
        &["config", "recommended", "--detected", "--with-cautious"],
    );
    assert!(value(&config, "enable_cargo").contains("= true"));
    assert!(value(&config, "enable_godot").contains("= false"));
    assert!(value(&config, "allow_manifest_rewrite").contains("= true"));
}

#[test]
fn with_nothing_registered_no_build_tool_is_switched_on() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config, &["config", "recommended", "--detected"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("nothing to detect"), "{text}");
    assert!(value(&config, "enable_cargo").contains("= false"));
}

#[test]
fn a_switch_already_on_is_never_turned_off() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    devp(&config, &["config", "set", "enable_godot", "true"]);

    devp(&config, &["config", "recommended", "--detected"]);
    assert!(value(&config, "enable_godot").contains("= true"));
}
