// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Repositories Git refuses because of their owner on disk.
//
// The fix writes the global Git config, so every `devp` child here gets its own config
// directory and its own `GIT_CONFIG_GLOBAL` inside the sandbox. The variable that makes
// Git refuse is only ever added on top of that, never on its own.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

/// `devp` that can only see, and only write, the sandbox.
fn devp(sandbox: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dev-prune"));
    cmd.env("DEV_PRUNE_NO_AUTO_SETUP", "1")
        .env("DEV_PRUNE_OFFLINE", "1")
        .env("DEV_PRUNE_CONFIG_DIR", sandbox.join("config"))
        .env("GIT_CONFIG_GLOBAL", sandbox.join("gitconfig"))
        .env("GIT_CONFIG_SYSTEM", sandbox.join("no-system-gitconfig"))
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .current_dir(sandbox);
    cmd
}

/// The same, on a machine where every repository looks owned by somebody else.
fn devp_refused(sandbox: &Path) -> Command {
    let mut cmd = devp(sandbox);
    cmd.env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");
    cmd
}

/// A committed repository with something prunable in it, registered in the sandbox.
fn sandbox() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("project");
    fs::create_dir_all(repo.join(".venv/lib")).unwrap();
    fs::write(repo.join("requirements.txt"), "requests==2.32.3\n").unwrap();
    fs::write(repo.join(".venv/pyvenv.cfg"), "home = /usr\n").unwrap();
    fs::write(repo.join(".venv/lib/site.py"), vec![b'x'; 4096]).unwrap();
    let git = |args: &[&str]| {
        let never = repo.join("no-such-gitconfig");
        let out = dev_prune::scanner::git::git_in(&repo)
            .env("GIT_CONFIG_GLOBAL", &never)
            .env("GIT_CONFIG_SYSTEM", &never)
            .args(["-c", "user.name=Test", "-c", "user.email=test@test.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    };
    git(&["init"]);
    git(&["add", "requirements.txt"]);
    git(&["commit", "-m", "initial"]);

    let out = devp(tmp.path())
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    tmp
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn dry_run_json(tmp: &TempDir) -> serde_json::Value {
    let out = devp_refused(tmp.path())
        .args(["run", "--dry-run", "--json"])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", text(&out)))
}

#[test]
fn a_refused_repository_is_listed_for_an_agent_to_ask_about() {
    let tmp = sandbox();
    let doc = dry_run_json(&tmp);
    let ownership = &doc["git_ownership"];
    let paths = ownership["paths"]
        .as_array()
        .unwrap_or_else(|| panic!("{doc}"));
    assert_eq!(paths.len(), 1, "{doc}");
    assert!(paths[0].as_str().unwrap().ends_with("project"), "{doc}");
    assert_eq!(ownership["fix_command"], "devp trust --fix-ownership --yes");
    assert_eq!(ownership["needs_consent"], true);
}

#[test]
fn nothing_but_the_explicit_consent_writes_the_git_config() {
    let tmp = sandbox();
    for args in [
        &["run", "--dry-run", "--json"][..],
        &["run"],
        &["run", "--yes"],
        &["run", "--yes", "--json"],
        &["doctor"],
        &["doctor", "--fix"],
        &["trust", "--fix-ownership"],
    ] {
        let out = devp_refused(tmp.path()).args(args).output().unwrap();
        assert!(
            !tmp.path().join("gitconfig").exists(),
            "{args:?} wrote the git config: {}",
            text(&out)
        );
        if args == ["doctor"] {
            assert!(
                text(&out).contains("Git won't open 1 repository"),
                "{}",
                text(&out)
            );
        }
    }
}

#[test]
fn the_explicit_consent_lets_git_open_the_repository() {
    let tmp = sandbox();
    let out = devp_refused(tmp.path())
        .args(["trust", "--fix-ownership", "--yes"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let written = fs::read_to_string(tmp.path().join("gitconfig")).unwrap();
    assert!(
        written.contains("project") && !written.contains('*'),
        "{written}"
    );

    let again = devp_refused(tmp.path())
        .args(["trust", "--fix-ownership", "--yes"])
        .output()
        .unwrap();
    assert!(text(&again).contains("Nothing to fix"), "{}", text(&again));
    assert!(dry_run_json(&tmp)["git_ownership"].is_null());
}
