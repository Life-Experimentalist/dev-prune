// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! How an installed AI skill is carried from one release to the next with no user action.
//!
//! Each case builds a throwaway "machine": a config directory and a home directory with a
//! `.claude` folder in it, both under a temp directory. `DEV_PRUNE_CONFIG_DIR` and
//! `DEV_PRUNE_HOME` point the binary at them, so nothing here can reach the developer's
//! real `~/.claude`. Unlike most of this suite these cases leave `DEV_PRUNE_NO_AUTO_SETUP`
//! unset, because the unattended maintenance is the thing under test; a case that sets it
//! says so.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Machine {
    _tmp: TempDir,
    config: PathBuf,
    home: PathBuf,
    /// `<home>/.claude/skills/dev-prune`, the root an agent reads.
    agent: PathBuf,
    cwd: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let config = tmp.path().join("config");
        let home = tmp.path().join("home");
        let cwd = tmp.path().join("cwd");
        let agent = home.join(".claude/skills/dev-prune");
        // The agent's own directory exists (the agent made it); the skill inside does not.
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        Machine {
            _tmp: tmp,
            config,
            home,
            agent,
            cwd,
        }
    }

    /// The binary against this machine, offline, with the setup pass unable to prompt.
    fn devp(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_dev-prune"));
        cmd.env_remove("DEV_PRUNE_NO_AUTO_SETUP")
            .env("DEV_PRUNE_OFFLINE", "1")
            .env("DEV_PRUNE_CONFIG_DIR", &self.config)
            .env("DEV_PRUNE_HOME", &self.home)
            .current_dir(&self.cwd)
            .args(args);
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.devp(args).output().expect("failed to run devp")
    }

    /// The pre-versioning layout: one `SKILL.md`, no manifest, no references.
    fn write_old_single_file(&self, root: &Path) {
        fs::create_dir_all(root).unwrap();
        fs::write(
            root.join("SKILL.md"),
            "---\nname: dev-prune\ndescription: the old one\n---\n\n**Skill version: 1.2.0.**\n",
        )
        .unwrap();
    }
}

/// Every file of the skill as it is in the repository this binary was built from.
fn shipped_files() -> Vec<(String, String)> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join(".agents/skills/dev-prune");
    let mut out = vec![(
        "SKILL.md".to_string(),
        fs::read_to_string(base.join("SKILL.md")).unwrap(),
    )];
    for entry in fs::read_dir(base.join("references")).unwrap() {
        let entry = entry.unwrap();
        let name = format!("references/{}", entry.file_name().to_string_lossy());
        out.push((name, fs::read_to_string(entry.path()).unwrap()));
    }
    out
}

fn assert_current_layout(root: &Path) {
    let files = shipped_files();
    assert!(files.len() > 1, "the skill must ship references");
    for (rel, content) in &files {
        let on_disk = fs::read_to_string(root.join(rel))
            .unwrap_or_else(|e| panic!("{} is missing from {}: {e}", rel, root.display()));
        assert_eq!(&on_disk, content, "{rel} in {}", root.display());
    }
    let manifest = fs::read_to_string(root.join("skill-manifest.json"))
        .unwrap_or_else(|e| panic!("no manifest in {}: {e}", root.display()));
    let parsed: serde_json::Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(parsed["version"], VERSION);
    assert_eq!(
        parsed["files"].as_object().unwrap().len(),
        files.len(),
        "the manifest lists every file devp wrote"
    );
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut acc, b| {
            let _ = write!(acc, "{b:02x}");
            acc
        })
}

fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn an_old_single_file_install_becomes_the_new_layout_with_no_user_command() {
    let m = Machine::new();
    m.write_old_single_file(&m.config);
    m.write_old_single_file(&m.agent);

    // An ordinary command, nothing about skills. This is all an upgrade ever gives us.
    let out = m.run(&["stats"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    assert_current_layout(&m.config);
    assert_current_layout(&m.agent);
}

#[test]
fn the_scheduler_invocation_migrates_too() {
    // `auto_update` swaps the binary at the end of a scheduled pass, and the next
    // unattended run is the first thing the new binary does on that machine.
    let m = Machine::new();
    m.write_old_single_file(&m.agent);

    // The exact arguments every scheduler registration carries (`src/daemon/`), on a
    // machine with nothing registered. It does nothing and still runs the maintenance,
    // which is the property under test.
    let _ = m.run(&["run", "--yes", "--daemon"]);

    assert_current_layout(&m.agent);
}

#[test]
fn auto_setup_off_in_the_config_still_maintains_an_existing_skill() {
    let m = Machine::new();
    assert!(
        m.run(&["config", "set", "auto_setup", "false"])
            .status
            .success()
    );
    m.write_old_single_file(&m.config);
    m.write_old_single_file(&m.agent);

    assert!(m.run(&["stats"]).status.success());

    assert_current_layout(&m.config);
    assert_current_layout(&m.agent);
}

#[test]
fn auto_setup_off_in_the_config_installs_nothing_where_there_is_no_skill() {
    let m = Machine::new();
    assert!(
        m.run(&["config", "set", "auto_setup", "false"])
            .status
            .success()
    );

    assert!(m.run(&["stats"]).status.success());

    assert!(!m.agent.exists());
    assert!(!m.config.join("SKILL.md").exists());
    assert!(!m.config.join("skill-manifest.json").exists());
}

#[test]
fn nothing_is_installed_where_no_skill_exists() {
    let m = Machine::new();
    let out = m.run(&["stats"]);
    assert!(out.status.success());

    assert!(
        !m.agent.exists(),
        "an agent with no skill must not acquire one"
    );
    assert!(
        !m.config.join("SKILL.md").exists(),
        "a machine that never exported must not get an export from maintenance"
    );
    assert!(!m.config.join("skill-manifest.json").exists());
}

#[test]
fn the_opt_out_variable_still_means_no_writes() {
    let m = Machine::new();
    m.write_old_single_file(&m.config);
    m.write_old_single_file(&m.agent);
    let before = (tree(&m.config), tree(&m.agent));

    let out = m
        .devp(&["stats"])
        .env("DEV_PRUNE_NO_AUTO_SETUP", "1")
        .output()
        .unwrap();
    assert!(out.status.success());

    assert_eq!(before, (tree(&m.config), tree(&m.agent)));
}

#[test]
fn machine_readable_runs_write_nothing() {
    // `status --json` and `stats --json` promise to change nothing at all.
    let m = Machine::new();
    m.write_old_single_file(&m.agent);
    let before = tree(&m.agent);

    let out = m.run(&["stats", "--json"]);
    assert!(out.status.success());

    assert_eq!(before, tree(&m.agent));
}

#[test]
fn drift_is_repaired_and_user_files_are_left_alone() {
    let m = Machine::new();
    m.run(&["skill"]);
    assert_current_layout(&m.agent);

    // An edited reference, a deleted one, and a file the user added themselves.
    let shipped = shipped_files();
    let edited = &shipped[1].0;
    let deleted = &shipped[2].0;
    fs::write(m.agent.join(edited), "scribbled over\n").unwrap();
    fs::remove_file(m.agent.join(deleted)).unwrap();
    fs::write(m.agent.join("references/my-notes.md"), "mine\n").unwrap();
    fs::write(m.agent.join("my-own-file.txt"), "also mine\n").unwrap();

    let out = m.run(&["stats"]);
    assert!(out.status.success());

    assert_current_layout(&m.agent);
    assert_eq!(
        fs::read_to_string(m.agent.join("references/my-notes.md")).unwrap(),
        "mine\n"
    );
    assert_eq!(
        fs::read_to_string(m.agent.join("my-own-file.txt")).unwrap(),
        "also mine\n"
    );
}

#[test]
fn a_file_a_newer_layout_dropped_is_removed_only_if_devp_wrote_it_unchanged() {
    let m = Machine::new();
    m.run(&["skill"]);

    // Two files an "earlier release" wrote and the current layout does not have: one still
    // as written, one the user has since edited. The manifest lists both.
    let written = "text devp wrote\n";
    fs::write(m.agent.join("references/retired-untouched.md"), written).unwrap();
    fs::write(
        m.agent.join("references/retired-edited.md"),
        "user rewrote this\n",
    )
    .unwrap();
    let manifest_path = m.agent.join("skill-manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["files"]["references/retired-untouched.md"] = sha256_hex(written.as_bytes()).into();
    manifest["files"]["references/retired-edited.md"] = sha256_hex(b"what devp wrote").into();
    fs::write(&manifest_path, manifest.to_string()).unwrap();

    assert!(m.run(&["stats"]).status.success());

    assert!(!m.agent.join("references/retired-untouched.md").exists());
    assert!(m.agent.join("references/retired-edited.md").exists());
    assert_current_layout(&m.agent);
}

#[test]
fn a_newer_installed_skill_is_never_downgraded() {
    let m = Machine::new();
    fs::create_dir_all(m.agent.join("references")).unwrap();
    let newer = "---\nname: dev-prune\nversion: 99.0.0\n---\nfrom the future\n";
    fs::write(m.agent.join("SKILL.md"), newer).unwrap();
    fs::write(m.agent.join("references/future.md"), "future\n").unwrap();
    let before = tree(&m.agent);

    // The unattended path, and the explicit command: neither may replace it.
    assert!(m.run(&["stats"]).status.success());
    assert_eq!(before, tree(&m.agent));

    let out = m.run(&["skill"]);
    assert!(out.status.success());
    assert_eq!(before, tree(&m.agent));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("99.0.0"),
        "the explicit command must say why it left the skill alone:\n{stdout}"
    );
}

#[test]
fn explicit_skill_command_installs_even_with_the_opt_out_set() {
    // A person typing `devp skill` is asking for it; the variable only stops the
    // unattended paths.
    let m = Machine::new();
    let out = m
        .devp(&["skill"])
        .env("DEV_PRUNE_NO_AUTO_SETUP", "1")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_current_layout(&m.config);
    assert_current_layout(&m.agent);
}

#[test]
fn a_stale_repository_rules_file_is_reported_and_never_rewritten() {
    let m = Machine::new();
    let repo = m.cwd.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .output();
    if git.map(|o| !o.status.success()).unwrap_or(true) {
        return; // no git on PATH: nothing to check
    }
    let stale = format!(
        "# Mine\n\n{}\nrules from an older devp\n{}\n",
        dev_prune::constants::RULES_BLOCK_START,
        dev_prune::constants::RULES_BLOCK_END
    );
    fs::write(repo.join("AGENTS.md"), &stale).unwrap();

    let out = m.run(&["doctor", repo.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("devp skill --agent agents-md"),
        "doctor should name the one command that refreshes it:\n{stdout}"
    );
    // And the unattended maintenance that ran first did not touch it.
    assert_eq!(fs::read_to_string(repo.join("AGENTS.md")).unwrap(), stale);
}
