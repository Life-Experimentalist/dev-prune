// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// What a scheduled pass leaves behind, end to end through the real binary. Every
// repository and the config directory are temporary, and `DEV_PRUNE_NO_AUTO_SETUP`
// keeps the binary away from the developer's own scheduler and hooks.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

fn devp(config_dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dev-prune"));
    cmd.env("DEV_PRUNE_NO_AUTO_SETUP", "1");
    cmd.env("DEV_PRUNE_OFFLINE", "1");
    cmd.env("DEV_PRUNE_CONFIG_DIR", config_dir);
    cmd.current_dir(std::env::temp_dir());
    cmd
}

fn run(config_dir: &Path, args: &[&str]) -> String {
    let out: Output = devp(config_dir).args(args).output().unwrap();
    let shown = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{args:?} failed:\n{shown}");
    shown
}

fn git(path: &Path, args: &[&str]) {
    // Neither the developer's global config nor its `core.hooksPath` may be read.
    let mut cmd = dev_prune::scanner::git::git_in(path);
    cmd.env("GIT_CONFIG_GLOBAL", path.join("no-such-gitconfig"))
        .env("GIT_CONFIG_SYSTEM", path.join("no-such-gitconfig"));
    assert!(
        cmd.args(args).output().unwrap().status.success(),
        "{args:?}"
    );
}

/// A committed repository holding a venv project, whose lockfile check is pure file
/// inspection, so no package manager has to be installed for a pass to prune it.
fn repo_with_venv(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    fs::create_dir_all(repo.join("api/.venv/lib")).unwrap();
    fs::write(repo.join("api/requirements.txt"), "requests==2.32.3\n").unwrap();
    fs::write(repo.join("api/.venv/pyvenv.cfg"), "home = /usr\n").unwrap();
    fs::write(repo.join("api/.venv/lib/site.py"), vec![b'x'; 4096]).unwrap();
    git(&repo, &["init"]);
    git(&repo, &["add", "."]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@test.com",
            "commit",
            "-m",
            "initial",
        ],
    );
    repo
}

fn status(config_dir: &Path) -> Value {
    let out = devp(config_dir)
        .args(["status", "--json"])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_scheduled_pass_says_why_it_skipped_and_what_it_pruned() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = repo_with_venv(tmp.path());
    run(&config, &["link", repo.to_str().unwrap()]);
    assert!(status(&config).get("last_scheduled_pass").is_none());

    run(&config, &["run", "--daemon", "--yes"]);
    let pass = status(&config)["last_scheduled_pass"].clone();
    assert_eq!(pass["state"], "finished", "{pass}");
    assert_eq!(pass["repositories"][0]["outcome"], "skipped", "{pass}");
    let reason = pass["repositories"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("Used too recently"), "{reason}");
    assert!(repo.join("api/.venv").exists());

    // A manual run is not the scheduled pass and must leave its record alone.
    run(&config, &["--ignore-idle", "run", "--dry-run"]);
    assert_eq!(status(&config)["last_scheduled_pass"], pass);

    run(&config, &["--ignore-idle", "run", "--daemon", "--yes"]);
    let pass = status(&config)["last_scheduled_pass"].clone();
    assert!(!repo.join("api/.venv").exists(), "{pass}");
    assert_eq!(pass["repositories"][0]["outcome"], "pruned", "{pass}");
    assert!(pass["bytes_freed"].as_u64().unwrap() > 0, "{pass}");

    let log = fs::read_to_string(config.join("scheduler.log")).unwrap();
    assert!(log.contains("pass: ended"), "{log}");

    let doctor = devp(&config).arg("doctor").arg(&repo).output().unwrap();
    let shown = String::from_utf8_lossy(&doctor.stdout);
    assert!(shown.contains("Last scheduled pass"), "{shown}");
}

#[test]
fn changing_the_interval_leaves_the_schedule_alone_when_installs_are_off() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["config", "set", "check_interval_days", "3"])
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("the background schedule was left as it is"),
        "{text}"
    );

    // The same value again is no change, so there is nothing to say about the schedule.
    let out = devp(&config)
        .args(["config", "set", "check_interval_days", "3"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).contains("background schedule was left"));
}
