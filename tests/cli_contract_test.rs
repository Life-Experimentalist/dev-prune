// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// End-to-end coverage for the machine-readable and filtering surface of the CLI:
// `--json`, `--only` / `--skip`, `--min-size` / `min_size_mb`, and the release check.
//
// These drive the real binary. Every one of them points `DEV_PRUNE_CONFIG_DIR` at a
// temporary directory and sets `DEV_PRUNE_NO_AUTO_SETUP`, so the suite can neither read
// nor write the developer's own registry, scheduler or git hooks.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn devp(config_dir: &Path) -> Command {
    let exe = Path::new(env!("CARGO_BIN_EXE_dev-prune"));
    let mut cmd = Command::new(exe);
    cmd.env("DEV_PRUNE_NO_AUTO_SETUP", "1");
    // Each test gets a fresh config dir, so the interval-gated release check would be
    // "due" on every invocation — and a test suite must not touch the network.
    cmd.env("DEV_PRUNE_OFFLINE", "1");
    cmd.env("DEV_PRUNE_CONFIG_DIR", config_dir);

    // The working directory is not neutral any more: `status` and `run` register the
    // repository they are standing in, which is how a repository created by `git init`
    // is ever seen (Git has no `post-init` hook). Inherited from cargo, that directory
    // is this crate's own root — so three tests were quietly measuring the developer's
    // 21 GB `target/` instead of their fixture. Any test that cares about the working
    // directory sets its own after this, which wins.
    cmd.current_dir(std::env::temp_dir());

    // `doctor` warns when the running executable's own directory is not on PATH. The
    // test binary lives in `target/debug`, which is on PATH only because cargo puts it
    // there so Windows can find DLLs. Linux and macOS get `LD_LIBRARY_PATH`/`DYLD_*`
    // instead, so without this the doctor tests would assert one report on one platform
    // and a different one on the other two.
    if let Some(dir) = exe.parent() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let inherited = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{}{sep}{inherited}", dir.display()));
    }
    cmd
}

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// Fill a file with `bytes` of payload so size floors have something to measure.
fn write_sized(path: &Path, bytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; bytes]).unwrap();
}

/// A `git` that cannot see the developer's own configuration.
///
/// dev-prune installs a *global* `core.hooksPath`. Without this isolation, committing in a
/// fixture repository fires the real `post-commit` hook, which registers the temporary
/// directory in the developer's real registry — leaving a dead entry behind after the
/// fixture is deleted. `GIT_CONFIG_GLOBAL`/`GIT_CONFIG_SYSTEM` pointing at files that do
/// not exist is how git is told to read neither.
///
/// Built on `git_in` because tests also run from inside a git hook (a local pre-push
/// gate that runs `cargo test`), where an inherited absolute `GIT_DIR` would aim every
/// fixture command at the hook's own repository instead of the fixture.
fn git(path: &Path) -> Command {
    let mut cmd = dev_prune::scanner::git::git_in(path);
    cmd.env("GIT_CONFIG_GLOBAL", path.join("no-such-gitconfig"))
        .env("GIT_CONFIG_SYSTEM", path.join("no-such-gitconfig"));
    cmd
}

fn git_repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path).args(["init"]).output().unwrap();
    // The directory name, not a constant: two repositories with the same tree, author and
    // commit message made in the same second get the *same* commit hash, and `link`
    // recognises a repository by its root commit. Identical fixtures made a moved-repo
    // relink fire between unrelated test repositories, on whichever machine was fast
    // enough to create them inside one second.
    fs::write(
        path.join("README.md"),
        format!("# {}", path.file_name().unwrap().to_string_lossy()),
    )
    .unwrap();
    git(path).args(["add", "."]).output().unwrap();
    git(path)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@test.com",
            "commit",
            "-m",
            "initial",
        ])
        .output()
        .unwrap();
}

/// A pip/venv project. Its lockfile check is pure file inspection, so this is the one
/// ecosystem that can be analysed without the package manager installed.
fn venv_project(dir: &Path, payload_bytes: usize) {
    write(&dir.join("requirements.txt"), "requests==2.32.3\n");
    write(&dir.join(".venv/pyvenv.cfg"), "home = /usr\n");
    write_sized(&dir.join(".venv/lib/site.py"), payload_bytes);
}

fn cargo_project(dir: &Path, payload_bytes: usize) {
    write(
        &dir.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
    );
    write(&dir.join("Cargo.lock"), "version = 3\n");
    write_sized(&dir.join("target/debug/artifact"), payload_bytes);
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Parse stdout as JSON, failing with the whole output rather than a bare parse error.
fn parse_json(out: &Output) -> serde_json::Value {
    serde_json::from_str(&stdout_of(out))
        .unwrap_or_else(|e| panic!("stdout was not JSON ({e}):\n{}", combined(out)))
}

/// A registered repository holding a venv project and a cargo project.
fn fixture(tmp: &TempDir) -> (std::path::PathBuf, std::path::PathBuf) {
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);
    venv_project(&repo.join("api"), 4096);
    cargo_project(&repo.join("cli"), 4096);

    let out = devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "link failed:\n{}", combined(&out));

    // Cargo is opt-in, and this fixture's whole point is to offer two ecosystems. The
    // switch is set through the CLI rather than by writing the file, so the fixture
    // also proves `config set` reaches the adapter gate.
    let out = devp(&config)
        .args(["config", "set", "enable_cargo", "true"])
        .output()
        .unwrap();
    assert!(out.status.success(), "enable failed:\n{}", combined(&out));
    (config, repo)
}

#[test]
fn cargo_finds_nothing_until_its_switch_is_on() {
    // The opt-in has to hold at the point of discovery, not at the point of deletion:
    // an adapter that detects and then refuses is one that shows up in every total.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);
    cargo_project(&repo.join("cli"), 4096);
    let out = devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "link failed:\n{}", combined(&out));

    let out = devp(&config)
        .args(["--force", "run", "--json", "--dry-run", "--only", "cargo"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        parse_json(&out)["results"].as_array().unwrap().is_empty(),
        "cargo was pruned without enable_cargo:\n{}",
        combined(&out)
    );
}

// ---------------------------------------------------------------------------
// --json
// ---------------------------------------------------------------------------

#[test]
fn status_json_is_parseable_and_carries_its_schema_version() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    let out = devp(&config).args(["status", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let doc = parse_json(&out);
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["command"], "status");
    assert_eq!(doc["totals"]["repositories"], 1);
    assert_eq!(doc["repositories"].as_array().unwrap().len(), 1);
    assert!(
        doc["repositories"][0]["path"]
            .as_str()
            .unwrap()
            .contains(repo.file_name().unwrap().to_str().unwrap())
    );
    // Every setting a caller might branch on is present.
    for key in ["idle_days", "min_size_mb", "update_check", "auto_setup"] {
        assert!(doc["settings"].get(key).is_some(), "missing setting {key}");
    }
}

#[test]
fn status_json_carries_what_the_inspector_shows() {
    // An agent answering "why is this one not being pruned, and how do I get it back"
    // has only this document to go on.
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config).args(["status", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let repo = parse_json(&out)["repositories"][0].clone();

    for key in [
        "why_not_candidate",
        "restore_command",
        "identity",
        "volume",
        "missing_since",
        "lockfiles",
        "commits_per_week",
        "largest",
        "added_at",
        "bytes_freed",
        "tools",
    ] {
        assert!(repo.get(key).is_some(), "missing {key}: {repo}");
    }
    assert_eq!(repo["state"], "active");
    assert!(repo["why_not_candidate"].as_str().unwrap().contains("days"));
    assert!(
        repo["restore_command"]
            .as_str()
            .unwrap()
            .starts_with("devp restore ")
    );
    assert_eq!(repo["commits_per_week"].as_array().unwrap().len(), 26);
    assert!(!repo["largest"].as_array().unwrap().is_empty(), "{repo}");
    let lockfiles = repo["lockfiles"].as_array().unwrap();
    assert!(
        lockfiles
            .iter()
            .any(|l| l["adapter"] == "cargo" && l["files"][0] == "cli/Cargo.lock"),
        "{repo}"
    );
}

#[test]
fn status_json_prints_nothing_but_the_document() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config).args(["status", "--json"]).output().unwrap();
    let text = stdout_of(&out);
    // No banner, no ANSI colour, no version notice — the first byte is the document.
    assert!(text.starts_with('{'), "stdout began with: {text:.80}");
    assert!(!text.contains('\u{1b}'), "escape codes leaked into JSON");
}

#[test]
fn piped_output_carries_no_waiting_animation() {
    // The waiting line is for a person at a terminal. A spinner frame in a pipe or a
    // log file is noise somebody has to filter out again.
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    for args in [&["doctor"][..], &["status"][..], &["run", "--dry-run"][..]] {
        let out = devp(&config).args(args).output().unwrap();
        let text = combined(&out);
        assert!(
            !text.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c)),
            "{args:?} drew a spinner into a pipe:\n{text}"
        );
    }
}

#[test]
fn status_says_when_git_refuses_the_owner_instead_of_offering_a_prune() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);
    let empty = tmp.path().join("gitconfig");
    write(&empty, "");

    // Git's own test switch for "somebody else owns this directory", with the
    // developer's configuration out of reach so no `safe.directory` can excuse it.
    let out = devp(&config)
        .args(["status", "--json"])
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();

    let doc = parse_json(&out);
    let repo = &doc["repositories"][0];
    assert_eq!(repo["state"], "untrusted_owner", "{doc}");
    assert_eq!(repo["reclaimable_bytes"], 0, "{doc}");
}

#[test]
fn run_json_reports_every_candidate_with_a_stable_status_tag() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config)
        .args(["--force", "run", "--json", "--dry-run"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let doc = parse_json(&out);
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["command"], "run");
    assert_eq!(doc["dry_run"], true);

    let results = doc["results"].as_array().unwrap();
    assert!(!results.is_empty(), "no results in {doc}");
    for r in results {
        assert_eq!(r["status"], "skipped_dry_run", "unexpected status in {r}");
        assert!(r["adapter"].is_string());
        assert!(r["repository"].is_string());
        assert!(r["directory"].is_string());
        assert!(r["bytes"].as_u64().is_some());
    }

    // A dry run frees nothing and reclaims everything it found.
    assert_eq!(doc["summary"]["bytes_freed"], 0);
    assert_eq!(doc["summary"]["directories_pruned"], 0);
    assert!(doc["summary"]["bytes_reclaimable"].as_u64().unwrap() > 0);
}

#[test]
fn run_json_refuses_to_delete_without_an_explicit_go_ahead() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    // No `--dry-run`, no `--yes`: there is no prompt and no TUI in JSON mode, so this
    // must fail loudly rather than delete silently or do nothing silently.
    let out = devp(&config).args(["run", "--json"]).output().unwrap();
    // A missing flag combination is a usage error, not a runtime failure: scripts
    // branch on the difference, so the exact code is pinned.
    assert_eq!(out.status.code(), Some(2));
    assert!(
        combined(&out).contains("--dry-run"),
        "error did not say how to proceed:\n{}",
        combined(&out)
    );
}

// ---------------------------------------------------------------------------
// Tools (graphify, understand-anything): report-only, never a prune candidate
// ---------------------------------------------------------------------------

#[test]
fn tools_are_reported_but_never_counted_as_reclaimable() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    // graphify's own output directory, per its SKILL.md. No lockfile proves this can be
    // rebuilt for free, so it must show up in `tools`, never in `reclaimable_bytes` or
    // `directories`, and never as a `run --dry-run` candidate.
    write_sized(&repo.join("graphify-out/graph.json"), 4096);

    let out = devp(&config).args(["status", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let doc = parse_json(&out);
    let repo_entry = &doc["repositories"][0];

    let tools = repo_entry["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1, "expected one tool footprint: {repo_entry}");
    assert_eq!(tools[0]["name"], "graphify");
    assert!(tools[0]["bytes"].as_u64().unwrap() > 0);

    // The fixture's cargo/venv bloat is the only thing reclaimable: graphify's 4096
    // bytes must not have been folded in.
    let reclaimable = repo_entry["reclaimable_bytes"].as_u64().unwrap();
    let dir_names: Vec<_> = repo_entry["directories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap().to_string())
        .collect();
    assert!(
        !dir_names.iter().any(|n| n.contains("graphify")),
        "graphify leaked into `directories`: {dir_names:?}"
    );
    assert!(reclaimable > 0, "fixture's own bloat went missing");

    let out = devp(&config)
        .args(["--force", "run", "--json", "--dry-run"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let doc = parse_json(&out);
    for r in doc["results"].as_array().unwrap() {
        let dir = r["directory"].as_str().unwrap();
        assert!(
            !dir.contains("graphify"),
            "graphify-out was offered as a prune candidate: {r}"
        );
    }
}

// ---------------------------------------------------------------------------
// --only / --skip
// ---------------------------------------------------------------------------

#[test]
fn only_restricts_the_pass_to_the_named_adapters() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config)
        .args(["--force", "run", "--json", "--dry-run", "--only", "cargo"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let doc = parse_json(&out);
    let adapters: Vec<&str> = doc["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["adapter"].as_str().unwrap())
        .collect();
    assert!(!adapters.is_empty(), "filtered everything out: {doc}");
    assert!(
        adapters.iter().all(|a| *a == "cargo"),
        "saw {adapters:?}, expected only cargo"
    );
}

#[test]
fn skip_excludes_the_named_adapters_and_keeps_the_rest() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config)
        .args(["--force", "run", "--json", "--dry-run", "--skip", "cargo"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let doc = parse_json(&out);
    let adapters: Vec<&str> = doc["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["adapter"].as_str().unwrap())
        .collect();
    assert!(!adapters.is_empty(), "filtered everything out: {doc}");
    assert!(!adapters.contains(&"cargo"), "saw {adapters:?}");
    assert!(adapters.contains(&"venv"), "saw {adapters:?}");
}

#[test]
fn an_unknown_adapter_name_is_an_error_listing_the_real_ones() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config)
        .args(["run", "--dry-run", "--only", "nmp"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "a typo silently pruned nothing");
    let text = combined(&out);
    assert!(text.contains("nmp"), "{text}");
    assert!(
        text.contains("npm"),
        "the valid names were not offered:\n{text}"
    );
}

#[test]
fn only_and_skip_cannot_be_combined() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config)
        .args(["run", "--dry-run", "--only", "cargo", "--skip", "venv"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

// ---------------------------------------------------------------------------
// Size floor
// ---------------------------------------------------------------------------

#[test]
fn the_size_floor_hides_directories_that_are_not_worth_reinstalling() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    // The fixture's directories are a few KiB, so a 1 MiB floor excludes all of them.
    let out = devp(&config)
        .args(["--force", "run", "--json", "--dry-run", "--min-size", "1"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let doc = parse_json(&out);
    assert_eq!(
        doc["results"].as_array().unwrap().len(),
        0,
        "floor did not apply: {doc}"
    );
    assert_eq!(doc["summary"]["bytes_reclaimable"], 0);
}

#[test]
fn the_global_floor_and_status_agree_with_the_run_that_follows_it() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    let out = devp(&config)
        .args(["config", "set", "min_size_mb", "1"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    // `status` must not advertise space that `run` will then decline to reclaim.
    let status = parse_json(&devp(&config).args(["status", "--json"]).output().unwrap());
    assert_eq!(status["settings"]["min_size_mb"], 1);
    assert_eq!(status["totals"]["reclaimable_bytes"], 0);

    let run = parse_json(
        &devp(&config)
            .args(["--force", "run", "--json", "--dry-run"])
            .output()
            .unwrap(),
    );
    assert_eq!(run["summary"]["bytes_reclaimable"], 0);
}

#[test]
fn a_repository_can_opt_out_of_a_global_floor() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    devp(&config)
        .args(["config", "set", "min_size_mb", "1"])
        .output()
        .unwrap();
    // `0` here is a value, not an absence: it turns the floor off for this repository.
    write(&repo.join(".devprune.json"), "{\n  \"min_size_mb\": 0\n}\n");

    let doc = parse_json(
        &devp(&config)
            .args(["--force", "run", "--json", "--dry-run"])
            .output()
            .unwrap(),
    );
    assert!(
        doc["summary"]["bytes_reclaimable"].as_u64().unwrap() > 0,
        "the per-repo override was ignored: {doc}"
    );
}

// ---------------------------------------------------------------------------
// restore --last-run
// ---------------------------------------------------------------------------

#[test]
fn last_run_says_so_when_no_pass_has_been_recorded() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["restore", "--last-run"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "claimed to restore nothing");
    let text = combined(&out);
    assert!(text.contains("No prune pass"), "{text}");
    // And points at the command that does work without a record.
    assert!(text.contains("devp restore"), "{text}");
}

#[test]
fn last_run_and_a_path_are_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    // Silently ignoring the path would restore the wrong thing — everything the last
    // pass touched instead of the one project the user named.
    let out = devp(&config)
        .args(["restore", "--last-run", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

#[test]
fn a_targeted_run_records_what_it_deleted() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    // venv is the one ecosystem whose verification is pure file inspection, so this
    // really deletes a directory without needing a package manager installed.
    let out = devp(&config)
        .args([
            "--ignore-idle",
            "run",
            repo.to_str().unwrap(),
            "--yes",
            "--only",
            "venv",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(!repo.join("api/.venv").exists(), "nothing was deleted");

    let registry: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(config.join("registry.json")).unwrap()).unwrap();

    // A targeted run used to update neither the lifetime totals nor anything `restore`
    // could read.
    assert!(
        registry["total_freed_bytes"].as_u64().unwrap() > 0,
        "{registry}"
    );
    let dirs = registry["last_prune"]["dirs"].as_array().unwrap();
    assert_eq!(dirs.len(), 1, "{registry}");
    assert_eq!(dirs[0]["adapter"], "venv");
    assert_eq!(dirs[0]["bloat_dir"], "api/.venv");
    assert!(dirs[0]["size_freed"].as_u64().unwrap() > 0);
}

#[test]
fn a_targeted_run_needs_no_registration() {
    // The kondo-style use: point it at a repository it has never heard of. Making the
    // user `devp link` first would be setup standing between them and one cleanup.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("never-linked");
    git_repo(&repo);
    venv_project(&repo.join("api"), 4096);

    let out = devp(&config)
        .args([
            "--ignore-idle",
            "run",
            repo.to_str().unwrap(),
            "--yes",
            "--only",
            "venv",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(!repo.join("api/.venv").exists(), "nothing was deleted");
}

#[test]
fn a_targeted_run_without_yes_and_without_a_terminal_deletes_nothing() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    // A test process has no terminal on stdin, so the confirmation the targeted run
    // now asks for has nobody to answer it. The only safe outcome is a refusal that
    // names the flag — never a delete.
    let out = devp(&config)
        .args([
            "--ignore-idle",
            "run",
            repo.to_str().unwrap(),
            "--only",
            "venv",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success(), "deleted without being told it could");
    assert!(
        repo.join("api/.venv").exists(),
        "the directory is gone despite the refusal"
    );
    let text = combined(&out);
    assert!(text.contains("--yes"), "{text}");
}

#[test]
fn a_dry_run_records_nothing_to_restore() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    devp(&config)
        .args(["--ignore-idle", "run", repo.to_str().unwrap(), "--dry-run"])
        .output()
        .unwrap();

    let out = devp(&config)
        .args(["restore", "--last-run"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "a dry run left something to undo");
    assert!(
        combined(&out).contains("No prune pass"),
        "{}",
        combined(&out)
    );
}

#[test]
fn explain_conflicts_with_json_as_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["run", "--explain", "--json"])
        .output()
        .unwrap();
    // A clap conflict, so the usage exit code — the two flags describe two different
    // output contracts and picking one silently would betray the other.
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

#[test]
fn explain_reports_the_active_state_and_deletes_nothing() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    // The fixture commit is seconds old, so the repository is active — the state a
    // normal pass swallows and `--explain` exists to surface.
    let out = devp(&config).args(["run", "--explain"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("active"), "{text}");
    assert!(text.contains("--ignore-idle"), "{text}");
    assert!(
        repo.join("api/.venv").exists(),
        "--explain deleted something"
    );
}

#[test]
fn explain_lists_candidates_without_touching_them() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    let out = devp(&config)
        .args(["--ignore-idle", "run", "--explain"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(combined(&out).contains("would prune"), "{}", combined(&out));
    assert!(
        repo.join("api/.venv").exists() && repo.join("cli/target").exists(),
        "--explain deleted something"
    );
}

#[test]
fn explain_names_a_directory_under_the_size_floor() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    // The fixture directories hold a few KiB, so a 1 MiB floor puts them under it —
    // and unlike a normal pass, `--explain` says so instead of listing nothing.
    let out = devp(&config)
        .args(["--ignore-idle", "run", "--explain", "--min-size", "1"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(combined(&out).contains("size floor"), "{}", combined(&out));
    assert!(
        repo.join("api/.venv").exists(),
        "--explain deleted something"
    );
}

// ---------------------------------------------------------------------------
// skill --agent
// ---------------------------------------------------------------------------

#[test]
fn skill_agent_writes_cursor_rules_into_the_repo() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);

    let out = devp(&config)
        .args(["skill", "--agent", "cursor"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let written = fs::read_to_string(repo.join(".cursor/rules/dev-prune.mdc")).unwrap();
    assert!(
        written.starts_with(
            "---
"
        ),
        "mdc frontmatter missing"
    );
    assert!(written.contains("devp run --dry-run"), "{written}");
}

#[test]
fn skill_agent_copilot_owns_a_block_and_never_the_rest_of_the_file() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);
    let target = repo.join(".github").join("copilot-instructions.md");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(
        &target,
        "# Our own instructions

Keep these.
",
    )
    .unwrap();

    let run = || {
        devp(&config)
            .args(["skill", "--agent", "copilot"])
            .current_dir(&repo)
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    // A second run replaces the block instead of stacking another copy.
    assert!(run().status.success());

    let written = fs::read_to_string(&target).unwrap();
    assert!(written.starts_with("# Our own instructions"), "{written}");
    assert!(written.contains("Keep these."), "{written}");
    assert_eq!(written.matches("<!-- dev-prune:rules:start -->").count(), 1);
    assert_eq!(written.matches("<!-- dev-prune:rules:end -->").count(), 1);
}

#[test]
fn skill_agent_outside_a_repository_is_an_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let not_a_repo = tmp.path().join("plain");
    fs::create_dir_all(&not_a_repo).unwrap();

    let out = devp(&config)
        .args(["skill", "--agent", "windsurf"])
        .current_dir(&not_a_repo)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!not_a_repo.join(".windsurf").exists());
}

#[test]
fn skill_agent_with_an_unknown_editor_is_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let out = devp(&config)
        .args(["skill", "--agent", "emacs"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(combined(&out).contains("cursor"), "{}", combined(&out));
}

// ---------------------------------------------------------------------------
// skill --prompt / --copy / --rules-file
// ---------------------------------------------------------------------------

#[test]
fn skill_prompt_workspace_is_bare_and_writes_nothing() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let out = devp(&config)
        .args(["skill", "--prompt", "workspace"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let stdout = stdout_of(&out);
    assert!(stdout.contains("devp init --auto"), "{stdout}");
    // No header, no checkmark, no fence: just the prompt text, fit to pipe or redirect.
    assert!(!stdout.contains("Onboarding Prompts"), "{stdout}");
    assert!(!stdout.contains("```"), "{stdout}");
    assert!(!stdout.contains('\u{2713}'), "{stdout}");
    // `--prompt` only resolves where SKILL.md would live; it never exports it.
    assert!(!config.join("SKILL.md").exists());
}

#[test]
fn skill_prompt_agent_is_bare_and_writes_nothing() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let out = devp(&config)
        .args(["skill", "--prompt", "agent"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let stdout = stdout_of(&out);
    assert!(stdout.contains("--rules-file"), "{stdout}");
    assert!(!stdout.contains("```"), "{stdout}");
    assert!(!config.join("SKILL.md").exists());
}

#[test]
fn skill_prompt_and_agent_together_is_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let out = devp(&config)
        .args(["skill", "--prompt", "agent", "--agent", "cursor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn skill_copy_without_prompt_is_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let out = devp(&config).args(["skill", "--copy"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn skill_rules_file_and_agent_together_is_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let out = devp(&config)
        .args([
            "skill",
            "--rules-file",
            ".windsurfrules",
            "--agent",
            "cursor",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn skill_rules_file_writes_a_marked_block_and_is_idempotent() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);

    let run = || {
        devp(&config)
            .args(["skill", "--rules-file", ".windsurfrules"])
            .current_dir(&repo)
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    let first = fs::read_to_string(repo.join(".windsurfrules")).unwrap();
    assert!(first.contains("<!-- dev-prune:rules:start -->"), "{first}");
    assert!(first.contains("devp run --dry-run"), "{first}");

    // A second run replaces the block instead of stacking another copy.
    assert!(run().status.success());
    let second = fs::read_to_string(repo.join(".windsurfrules")).unwrap();
    assert_eq!(first, second);
    assert_eq!(second.matches("<!-- dev-prune:rules:start -->").count(), 1);
}

#[test]
fn skill_rules_file_outside_a_repository_is_an_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let not_a_repo = tmp.path().join("plain");
    fs::create_dir_all(&not_a_repo).unwrap();

    let out = devp(&config)
        .args(["skill", "--rules-file", ".windsurfrules"])
        .current_dir(&not_a_repo)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!not_a_repo.join(".windsurfrules").exists());
}

#[test]
fn skill_rules_file_cannot_escape_the_repository() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);

    let traversal = devp(&config)
        .args(["skill", "--rules-file", "../escape.md"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(!traversal.status.success());
    assert!(!tmp.path().join("escape.md").exists());

    let outside = tmp.path().join("outside.md");
    let absolute = devp(&config)
        .args(["skill", "--rules-file", outside.to_str().unwrap()])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(!absolute.status.success());
    assert!(!outside.exists());
}

// ---------------------------------------------------------------------------
// auto_config and doctor --fix on repo configs
// ---------------------------------------------------------------------------

#[test]
fn auto_config_writes_a_default_config_on_link() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);

    // Off by default: linking writes nothing into the repository.
    devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!repo.join(".devprune.json").exists());

    devp(&config)
        .args(["config", "set", "auto_config", "true"])
        .output()
        .unwrap();
    devp(&config)
        .args(["unlink", repo.to_str().unwrap()])
        .output()
        .unwrap();
    let out = devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let written = fs::read_to_string(repo.join(".devprune.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert!(parsed.get("$schema").is_some());
}

#[test]
fn auto_config_never_overwrites_an_existing_config() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);
    fs::write(repo.join(".devprune.json"), "{ this is not json").unwrap();

    devp(&config)
        .args(["config", "set", "auto_config", "true"])
        .output()
        .unwrap();
    devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();

    assert_eq!(
        fs::read_to_string(repo.join(".devprune.json")).unwrap(),
        "{ this is not json"
    );
}

#[test]
fn doctor_fix_replaces_a_broken_repo_config_and_keeps_the_original() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);
    devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    fs::write(repo.join(".devprune.json"), "{ not json at all").unwrap();

    // The report names the breakage and offers --fix, without touching the file.
    let report = devp(&config).arg("doctor").output().unwrap();
    let text = combined(&report);
    assert!(text.contains("Unreadable config"), "{text}");
    assert!(text.contains("--fix"), "{text}");
    assert_eq!(
        fs::read_to_string(repo.join(".devprune.json")).unwrap(),
        "{ not json at all"
    );

    let out = devp(&config).args(["doctor", "--fix"]).output().unwrap();
    let text = combined(&out);
    assert!(text.contains(".devprune.json.broken"), "{text}");

    // Defaults written, the broken original preserved beside them verbatim.
    let healed = fs::read_to_string(repo.join(".devprune.json")).unwrap();
    assert!(serde_json::from_str::<serde_json::Value>(&healed).is_ok());
    assert_eq!(
        fs::read_to_string(repo.join(".devprune.json.broken")).unwrap(),
        "{ not json at all"
    );
}

// ---------------------------------------------------------------------------
// config recommended
// ---------------------------------------------------------------------------

#[test]
fn recommended_takes_the_safe_tier_and_leaves_the_cautious_one() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["config", "recommended"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let out = devp(&config)
        .args(["config", "get", "enable_cargo"])
        .output()
        .unwrap();
    assert!(
        stdout_of(&out).contains("enable_cargo = true"),
        "the safe tier was not applied:\n{}",
        combined(&out)
    );

    // The whole point of the second tier: a command nobody passed a flag to must not
    // be the thing that starts editing files Git tracks.
    let out = devp(&config)
        .args(["config", "get", "allow_manifest_rewrite"])
        .output()
        .unwrap();
    assert!(
        stdout_of(&out).contains("allow_manifest_rewrite = false"),
        "the cautious tier arrived without --with-cautious:\n{}",
        combined(&out)
    );
}

#[test]
fn recommended_with_cautious_includes_the_one_it_holds_back() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["config", "recommended", "--with-cautious"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let out = devp(&config)
        .args(["config", "get", "allow_manifest_rewrite"])
        .output()
        .unwrap();
    assert!(
        stdout_of(&out).contains("allow_manifest_rewrite = true"),
        "--with-cautious did not apply it:\n{}",
        combined(&out)
    );
}

#[test]
fn recommended_is_a_shortcut_past_the_walkthrough_not_a_substitute_for_it() {
    // It must not mark the settings reviewed: the configurator is what puts the
    // decisions in front of somebody, and a machine set up from a script is still owed
    // that. Running it twice is also a no-op, not an error.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    devp(&config)
        .args(["config", "recommended"])
        .output()
        .unwrap();
    let out = devp(&config)
        .args(["config", "recommended"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        !config.join("config-reviewed").exists(),
        "`config recommended` marked the settings reviewed"
    );
}

// ---------------------------------------------------------------------------
// doctor
// ---------------------------------------------------------------------------

#[test]
fn doctor_reports_a_healthy_installation_without_touching_it() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).arg("doctor").output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let text = combined(&out);
    for section in ["Installation", "Configuration", "Integrations", "Verdict"] {
        assert!(text.contains(section), "no {section} section:\n{text}");
    }

    // A diagnostic that creates the thing it is diagnosing cannot be trusted about it.
    assert!(
        !config.join("registry.json").exists(),
        "doctor wrote a registry"
    );
}

#[test]
fn doctor_fails_on_a_registry_it_cannot_parse() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    write(&config.join("registry.json"), "{ not json");

    let out = devp(&config).arg("doctor").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("registry.json"), "{text}");
    assert!(text.contains("1 problem"), "{text}");
}

#[test]
fn doctor_flags_a_setting_that_only_a_hand_edit_could_produce() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    // `devp config set` refuses this; writing the file directly does not.
    write(
        &config.join("registry.json"),
        r#"{"version":"1.0","settings":{"idle_days":15,"check_interval_days":2,
           "auto_daemon":true,"scan_depth":0},"repositories":{}}"#,
    );

    let out = devp(&config).arg("doctor").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(combined(&out).contains("scan_depth"), "{}", combined(&out));
}

#[test]
fn doctor_on_a_path_names_the_reason_it_would_not_be_pruned() {
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    // A repository committed to seconds ago is active, which is the first gate a prune
    // pass hits after registration.
    let out = devp(&config)
        .args(["doctor", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("--ignore-idle"), "{text}");
    assert!(text.contains("venv"), "no project listing:\n{text}");
    assert!(
        text.contains("requirements.txt"),
        "no lockfile line:\n{text}"
    );
}

#[test]
fn doctor_names_a_config_that_declares_and_excludes_the_same_path() {
    // Across the two files an exclusion is the designed veto. Inside one file it is a
    // typo whose only symptom is a declaration that never runs, so the report is the
    // only place it can ever surface.
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    fs::write(
        repo.join("project.devprune.json"),
        r#"{"prunable":{"directories":[{"path":"tools/vendor","rebuild":"echo rebuilt"}],"exclude":["tools/vendor"]}}"#,
    )
    .unwrap();

    let out = devp(&config)
        .args(["doctor", repo.to_str().unwrap()])
        .output()
        .unwrap();
    let text = combined(&out);
    assert!(
        text.contains("excludes it in the same file"),
        "no contradiction warning:\n{text}"
    );
    // A warning, never a problem: nothing here is broken, and `doctor` exits 1 only for
    // breakage.
    assert!(out.status.success(), "{text}");
}

#[test]
fn doctor_names_a_config_file_that_is_not_at_the_repository_root() {
    // The paths inside are relative to the root, so a copy one directory down parses
    // cleanly and is read by nothing. `git status` stays clean and no other command
    // will ever mention it.
    let tmp = TempDir::new().unwrap();
    let (config, repo) = fixture(&tmp);

    fs::write(repo.join("api/.devprune.json"), r#"{"ignore":true}"#).unwrap();

    let out = devp(&config)
        .args(["doctor", repo.to_str().unwrap()])
        .output()
        .unwrap();
    let text = combined(&out);
    assert!(text.contains("Stray config"), "no stray warning:\n{text}");
    assert!(text.contains("api/.devprune.json"), "{text}");
    assert!(out.status.success(), "{text}");

    // And it is named rather than moved: moving it up a level would change what every
    // path inside it means.
    assert!(repo.join("api/.devprune.json").exists());
}

#[test]
fn doctor_on_a_non_repository_says_so_rather_than_scanning_it() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let plain = tmp.path().join("not-a-repo");
    fs::create_dir_all(&plain).unwrap();

    let out = devp(&config)
        .args(["doctor", plain.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("Git repository"),
        "{}",
        combined(&out)
    );
}

#[test]
fn doctor_on_a_missing_path_is_an_error_not_an_empty_report() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let out = devp(&config)
        .args(["doctor", tmp.path().join("nope").to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", combined(&out));
    assert!(
        combined(&out).contains("Path not found"),
        "{}",
        combined(&out)
    );
}

/// A registry can accumulate entries for directories that were later deleted. Doctor must
/// call that out without burying every other finding under one line per dead path, and
/// must not call it breakage: the prune pass reports those entries and carries on.
#[test]
fn doctor_collapses_dead_registry_entries_into_one_actionable_warning() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    for name in ["gone-a", "gone-b", "gone-c"] {
        let repo = tmp.path().join(name);
        git_repo(&repo);
        devp(&config)
            .args(["link", repo.to_str().unwrap()])
            .output()
            .unwrap();
        fs::remove_dir_all(&repo).unwrap();
    }

    let out = devp(&config).args(["doctor"]).output().unwrap();
    let text = combined(&out);

    assert_eq!(
        out.status.code(),
        Some(0),
        "stale entries are not breakage\n{text}"
    );
    assert!(
        text.contains("3 registered paths no longer exist"),
        "expected one collapsed line, got:\n{text}"
    );
    assert!(
        text.contains("devp unlink --missing"),
        "the warning must name the command that fixes all three\n{text}"
    );
}

/// A registered directory that lost its `.git` — a clone deleted and recreated by
/// hand, or a worktree `git worktree prune` removed — is a standing fact of the
/// registry, not a failure of this pass. It used to count as a blocking error, which
/// turned every scheduled pass red until the user happened to go looking for why.
#[test]
fn run_reports_a_registered_non_repo_without_failing_the_pass() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("was-a-repo");
    git_repo(&repo);
    devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    fs::remove_dir_all(repo.join(".git")).unwrap();

    let out = devp(&config).args(["run", "--yes"]).output().unwrap();
    let text = combined(&out);
    assert_eq!(
        out.status.code(),
        Some(0),
        "a dead registry entry is not a failed pass\n{text}"
    );
    assert!(
        text.contains("not a git repository any more"),
        "the entry must be reported, not silently skipped\n{text}"
    );
    assert!(
        text.contains("devp unlink") && !text.contains("unlink --missing"),
        "the fix is `devp unlink <path>` — `--missing` would remove nothing here\n{text}"
    );

    let out = devp(&config)
        .args(["run", "--dry-run", "--json", "--yes"])
        .output()
        .unwrap();
    assert!(
        combined(&out).contains("\"not_a_repo\""),
        "{}",
        combined(&out)
    );
}

#[test]
fn unlink_missing_removes_every_dead_entry_and_leaves_the_live_ones() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let live = tmp.path().join("live");
    let dead = tmp.path().join("dead");
    for repo in [&live, &dead] {
        git_repo(repo);
        devp(&config)
            .args(["link", repo.to_str().unwrap()])
            .output()
            .unwrap();
    }
    fs::remove_dir_all(&dead).unwrap();

    let out = devp(&config)
        .args(["unlink", "--missing"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        combined(&out).contains("Removed 1 registry entry"),
        "{}",
        combined(&out)
    );

    let registry = fs::read_to_string(config.join("registry.json")).unwrap();
    assert!(
        registry.contains("live"),
        "the live repository must survive"
    );
    assert!(!registry.contains("dead"), "the dead entry must be gone");
}

/// Registry keys are canonicalized paths, and a deleted directory can no longer be
/// canonicalized — so unregistering it by name has to fall back to a lexical match
/// instead of telling the user the path they are looking at "is not registered".
#[test]
fn unlink_by_name_still_works_after_the_directory_is_deleted() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let repo = tmp.path().join("erased");
    git_repo(&repo);
    devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    fs::remove_dir_all(&repo).unwrap();

    let out = devp(&config)
        .args(["unlink", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(combined(&out).contains("Unlinked:"), "{}", combined(&out));

    let registry = fs::read_to_string(config.join("registry.json")).unwrap();
    assert!(!registry.contains("erased"), "the entry must be gone");
}

/// A binary that demonstrably just ran is not broken; being off PATH is a warning with
/// the command that fixes it, never an exit-1. The harness normally prepends the test
/// binary's directory to PATH — this test strips it back out to simulate the off-PATH
/// install.
#[test]
fn doctor_off_path_is_a_warning_not_a_failure() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let exe = Path::new(env!("CARGO_BIN_EXE_dev-prune"));
    let exe_dir = exe.parent().unwrap();
    let sep = if cfg!(windows) { ';' } else { ':' };
    let matches_exe_dir = |entry: &str| {
        let norm = |s: &str| {
            let s = s.trim_end_matches(['/', '\\']).replace('\\', "/");
            if cfg!(windows) { s.to_lowercase() } else { s }
        };
        norm(entry) == norm(&exe_dir.to_string_lossy())
    };
    let stripped: String = std::env::var("PATH")
        .unwrap_or_default()
        .split(sep)
        .filter(|p| !matches_exe_dir(p))
        .collect::<Vec<_>>()
        .join(&sep.to_string());

    let out = devp(&config)
        .env("PATH", stripped)
        .arg("doctor")
        .output()
        .unwrap();
    let text = combined(&out);
    assert_eq!(
        out.status.code(),
        Some(0),
        "off-PATH must warn, not fail\n{text}"
    );
    assert!(
        text.contains("dev-prune setup"),
        "the warning must name the command that fixes it\n{text}"
    );
}

// ---------------------------------------------------------------------------
// status --drift and doctor --fix
// ---------------------------------------------------------------------------

/// `--drift` answers a different question than the dashboard, so combining it with a
/// dashboard-shaping flag is a usage error, not a silent pick between the two.
#[test]
fn status_drift_and_top_are_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["status", "--drift", "--top", "5"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

/// The repository check has nothing `--fix` could safely repair, so the pair is refused
/// up front rather than the flag being silently ignored.
#[test]
fn doctor_fix_and_a_path_are_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["doctor", "--fix", "."])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

/// Drift is a report, not a failure: unrecorded packages exit `0`, and the `--json`
/// document names the package, the directory, the adapter and the recording command.
#[test]
fn status_drift_reports_unrecorded_packages_and_exits_zero() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let repo = tmp.path().join("repo");
    git_repo(&repo);

    let proj = repo.join("api");
    write(&proj.join("requirements.txt"), "requests==2.32.3\n");
    write(&proj.join(".venv/pyvenv.cfg"), "home = /usr\n");
    for dist in ["requests-2.32.3.dist-info", "sneaky_pkg-1.0.dist-info"] {
        fs::create_dir_all(proj.join(".venv/Lib/site-packages").join(dist)).unwrap();
    }

    let out = devp(&config)
        .args(["link", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "link failed:\n{}", combined(&out));

    let out = devp(&config)
        .args(["status", "--drift", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", combined(&out));
    let doc = parse_json(&out);
    assert_eq!(doc["command"], "status --drift");
    let drift = doc["drift"].as_array().expect("drift must be an array");
    let venv = drift
        .iter()
        .find(|d| d["adapter"] == "venv")
        .unwrap_or_else(|| panic!("no venv drift entry in {doc}"));
    assert_eq!(venv["directory"], ".venv");
    assert!(
        venv["unrecorded"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "sneaky-pkg"),
        "sneaky-pkg must be listed:\n{doc}"
    );
    assert_eq!(venv["record_command"], "pip freeze > requirements.txt");
    assert!(doc["summary"]["unrecorded_packages"].as_u64().unwrap() >= 1);

    // The human report carries the same recording command, and still exits 0.
    let out = devp(&config).args(["status", "--drift"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", combined(&out));
    assert!(
        combined(&out).contains("pip freeze > requirements.txt"),
        "{}",
        combined(&out)
    );
}

/// `doctor --fix` clears the stale bookkeeping the diagnosis flagged — and because the
/// suite sets `DEV_PRUNE_NO_AUTO_SETUP`, anything that would write outside the config
/// directory is skipped and named rather than installed.
#[test]
fn doctor_fix_clears_dead_registry_entries_without_installing_anything() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let live = tmp.path().join("live");
    let dead = tmp.path().join("dead");
    for repo in [&live, &dead] {
        git_repo(repo);
        devp(&config)
            .args(["link", repo.to_str().unwrap()])
            .output()
            .unwrap();
    }
    fs::remove_dir_all(&dead).unwrap();

    let out = devp(&config).args(["doctor", "--fix"]).output().unwrap();
    let text = combined(&out);
    assert!(text.contains("Repairs"), "no repairs section:\n{text}");

    let registry = fs::read_to_string(config.join("registry.json")).unwrap();
    assert!(!registry.contains("dead"), "the dead entry must be gone");
    assert!(
        registry.contains("live"),
        "the live repository must survive"
    );
}

// ---------------------------------------------------------------------------
// Release check
// ---------------------------------------------------------------------------

#[test]
fn the_release_check_is_on_by_default_and_can_be_turned_off() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["config", "get", "update_check"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(stdout_of(&out).contains("update_check = true"));

    devp(&config)
        .args(["config", "set", "update_check", "false"])
        .output()
        .unwrap();
    let out = devp(&config)
        .args(["config", "get", "update_check"])
        .output()
        .unwrap();
    assert!(stdout_of(&out).contains("update_check = false"));
}

#[test]
fn update_offline_still_prints_the_upgrade_commands() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["update", "--offline"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let text = combined(&out);
    assert!(text.contains("Installed version"));
    assert!(text.contains("cargo install dev-prune"));
    assert!(
        text.contains("--offline"),
        "did not say the check was skipped"
    );
}

#[test]
fn update_with_yes_and_nothing_newer_only_prints_the_report() {
    // The harness sets DEV_PRUNE_OFFLINE, so the check fails and no newer release can be
    // known. `-y` then has nothing to answer: exit 0, the report, no prompt, no install.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).args(["update", "-y"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let text = combined(&out);
    assert!(text.contains("Installed version"));
    assert!(text.contains("cargo install dev-prune"));
    assert!(!text.contains("[y/N]"), "asked anyway:\n{text}");
    assert!(!text.contains("Upgrading"), "installed anyway:\n{text}");
}

#[test]
fn a_pinned_copy_is_told_it_is_pinned_instead_of_how_to_upgrade() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let set = devp(&config)
        .args(["config", "set", "version_lock", "true"])
        .output()
        .unwrap();
    assert!(set.status.success(), "{}", combined(&set));

    let out = devp(&config)
        .args(["update", "--offline"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    // The upgrade command is the one command that undoes the pin, so `devp update`
    // stops offering it and names the pin instead.
    let text = combined(&out);
    assert!(text.contains("version_lock"), "{text}");
    assert!(!text.contains("cargo install dev-prune"), "{text}");
}

#[test]
fn a_pinned_copy_refuses_to_replace_its_own_binary() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    devp(&config)
        .args(["config", "set", "version_lock", "true"])
        .output()
        .unwrap();

    let out = devp(&config)
        .args(["update", "--install"])
        .output()
        .unwrap();
    // Not doing what was asked is a failure, the same as the offline refusal beside it:
    // the exit code is what a provisioning script reads, and it must not read as done.
    let text = combined(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("version_lock"), "{text}");
}

#[test]
fn doctor_reports_a_pin_without_calling_it_a_problem() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    devp(&config)
        .args(["config", "set", "version_lock", "true"])
        .output()
        .unwrap();

    let out = devp(&config).arg("doctor").output().unwrap();
    let text = combined(&out);
    // A deliberate pin is a fact to report, not breakage: exit 0, and named where
    // somebody looking for "why has this not updated" would actually look.
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("version_lock"), "{text}");
}

// ---------------------------------------------------------------------------
// Cache report
// ---------------------------------------------------------------------------
//
// Deliberately no end-to-end run of `devp caches` here. It walks every package manager
// cache on the machine it runs on — 28 seconds and 27 GiB on the developer laptop this
// was written on — so a test that invoked it would take longer than the rest of the
// suite put together, and would measure the runner's disk rather than dev-prune. The
// document it emits is pinned in `json.rs`, where it is deterministic and free; what is
// worth asserting out here is the flag surface and the exit codes.

#[test]
fn caches_advertises_its_json_form_and_that_it_deletes_nothing() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).args(["caches", "--help"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let text = combined(&out);
    assert!(text.contains("--json"), "{text}");
    // The one promise this command makes. If the wording ever drifts away from saying
    // so, the safety claim in the docs is no longer visible where people read it.
    assert!(
        text.contains("deletes nothing") || text.contains("read-only"),
        "the help text no longer says it is read-only:\n{text}"
    );
}

#[test]
fn an_unknown_caches_flag_is_a_usage_error_not_a_report() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["caches", "--delete-them-all"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

/// `--volume` narrows the report, and there is nothing for it to narrow in `clear`,
/// `docker` or `containers`. Refused rather than accepted-and-ignored, because a `clear`
/// handed a drive would otherwise empty every drive.
#[test]
fn a_volume_with_a_caches_subcommand_is_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    for args in [
        vec!["caches", "--volume", "C:", "clear", "npm"],
        vec!["caches", "--drive", "C:", "docker"],
        vec!["caches", "--volume", "C:", "containers"],
    ] {
        let out = devp(&config).args(&args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "{:?}
{}",
            args,
            combined(&out)
        );
    }
}

/// A drive that does not parse is a usage error, not an empty report: "no caches on
/// that drive" and "that is not a drive" are different answers, and only one of them
/// tells the reader to fix what they typed.
#[test]
fn a_volume_that_is_not_a_drive_is_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["caches", "--volume", "definitely-not-a-drive"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

// The container report runs on whatever the runner happens to have. Docker is present
// and running on the Linux runners, present with a stopped daemon on the Windows and
// macOS ones, and absent on a developer machine without it — so nothing below asserts a
// number. What is worth pinning is that all three shapes exit `0`, that the read-only
// promise survives whatever the engine said, and that no path can be talked into
// deleting anything.

#[test]
fn the_container_report_exits_zero_whether_or_not_an_engine_answers() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    for args in [
        vec!["caches", "docker"],
        vec!["caches", "podman"],
        vec!["caches", "containers"],
        vec!["caches", "containers", "docker"],
    ] {
        let out = devp(&config).args(&args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "`devp {}` did not exit 0:\n{}",
            args.join(" "),
            combined(&out)
        );
    }
}

#[test]
fn the_container_report_says_it_deleted_nothing() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["caches", "containers"])
        .output()
        .unwrap();
    let text = combined(&out);

    // Printed on every path — engine running, engine stopped, no engine at all. This is
    // the whole safety claim of the command, and it must not be something only the
    // machines that happen to have Docker running get told.
    assert!(
        text.contains("deleted")
            || text.contains("not installed")
            || text.contains("No container engine"),
        "the report said neither what it found nor that it deleted nothing:\n{text}"
    );
}

#[test]
fn an_engine_dev_prune_does_not_know_is_a_usage_error() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["caches", "containers", "lxd"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
    // Naming the three it does know is the difference between a dead end and a typo
    // the reader can fix without opening the docs.
    let text = combined(&out);
    assert!(text.contains("docker"), "{text}");
    assert!(text.contains("podman"), "{text}");
}

#[test]
fn clearing_a_container_engine_refuses_the_selections_that_cannot_apply() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    // Neither of these reaches an engine, so the answer is the same on a machine with
    // Docker running and on one without it — which is why they are the two the contract
    // pins. `--over-cap` reads `cache_max_gb` and `--unused` counts the repositories that
    // need a cache; an image is not covered by either idea, and silently ignoring the
    // flag would let `clear docker --unused` delete every image on the disk while the
    // user believed they had narrowed it to the ones nothing needs.
    for engine in ["docker", "podman", "nerdctl"] {
        for flag in ["--over-cap", "--unused"] {
            let out = devp(&config)
                .args(["caches", "clear", engine, flag, "--yes"])
                .output()
                .unwrap();
            assert_eq!(
                out.status.code(),
                Some(2),
                "`devp caches clear {engine} {flag}` was not a usage error:\n{}",
                combined(&out)
            );
            let text = combined(&out);
            assert!(
                text.contains(engine),
                "the refusal did not name the engine it was about:\n{text}"
            );
        }
    }
}

/// The clear target takes a comma list (`npm,uv`) and `all` takes `--except` — a
/// one-time whitelist and blacklist. Every way of holding that pair wrong is exit `2`
/// with a message that names the fix, and every case below returns before a single
/// cache is measured, which is what makes them safe to run end to end.
#[test]
fn a_clear_list_held_wrong_is_a_usage_error_before_anything_is_measured() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    for args in [
        // `--except` subtracts from `all`; a named list already says what to clear.
        vec!["caches", "clear", "npm", "--except", "uv"],
        // `all` inside a list decides nothing.
        vec!["caches", "clear", "npm,all"],
        // Unknown names are refused in the list and in `--except` alike.
        vec!["caches", "clear", "npm,nonesuch"],
        vec!["caches", "clear", "all", "--except", "nonesuch"],
        // An engine is cleared by naming it alone; `all` never reaches one.
        vec!["caches", "clear", "npm,docker"],
        vec!["caches", "clear", "all", "--except", "docker"],
        // maven in writing is not quieter consent than maven alone.
        vec!["caches", "clear", "npm,maven"],
        // A target of separators names nothing.
        vec!["caches", "clear", ","],
    ] {
        let out = devp(&config)
            .args(&args)
            .args(["--yes", "--dry-run"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "`devp {}` was not a usage error:\n{}",
            args.join(" "),
            combined(&out)
        );
    }
}

#[test]
fn clearing_a_container_engine_as_json_still_demands_an_answer() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    // The same rule `caches clear` follows for package managers, checked here because
    // this path is a different function: `--json` cannot stop to ask, so it must refuse
    // rather than either hang on a prompt nobody can see or delete without one.
    let out = devp(&config)
        .args(["caches", "clear", "docker", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "`--json` without `--yes` was not refused:\n{}",
        combined(&out)
    );
    let text = combined(&out);
    assert!(text.contains("--yes"), "{text}");
    assert!(text.contains("--dry-run"), "{text}");
}

#[test]
fn include_volumes_needs_one_engine_named_alone() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    // A package manager has no volumes and `all` never reaches an engine, so both
    // spellings are the same misunderstanding; the refusal names the shape that works.
    for target in ["npm", "all"] {
        let out = devp(&config)
            .args(["caches", "clear", target, "--include-volumes"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "`clear {target} --include-volumes` was not a usage error:\n{}",
            combined(&out)
        );
        let text = combined(&out);
        assert!(text.contains("--include-volumes"), "{text}");
    }
}

#[test]
fn include_volumes_refuses_every_unattended_way_in() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    // The flag's whole design is that a person types each volume's number at a
    // terminal, so the three ways of not being that person are refused, and refused
    // before the engine is even looked for: the answer is the same on a machine with
    // Docker running and on one without it. The bare spelling lands here too: a test
    // harness owns stdin, which is exactly the piped-stdin case the contract pins.
    for (extra, must_name) in [
        (Some("--json"), "--json"),
        (Some("--yes"), "--yes"),
        (None, "terminal"),
        // The refusal also has to name the way out: `--dry-run` is how an agent or a
        // script prepares the hand-off a person then runs at a terminal.
        (None, "--dry-run"),
    ] {
        let mut cmd = devp(&config);
        cmd.args(["caches", "clear", "docker", "--include-volumes"]);
        if let Some(flag) = extra {
            cmd.arg(flag);
        }
        let out = cmd.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "`clear docker --include-volumes {}` was not a usage error:\n{}",
            extra.unwrap_or("(piped stdin)"),
            combined(&out)
        );
        let text = combined(&out);
        assert!(text.contains(must_name), "{text}");
    }
}

#[test]
fn an_engine_that_cannot_name_unused_volumes_says_so() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    // nerdctl's `volume ls` filter cannot narrow to dangling volumes, so a pick list
    // through dev-prune would show volumes that are still in use. The refusal hands
    // the user the engine's own listing instead.
    let out = devp(&config)
        .args(["caches", "clear", "nerdctl", "--include-volumes"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
    let text = combined(&out);
    assert!(text.contains("nerdctl volume ls"), "{text}");
}

#[test]
fn the_container_json_document_carries_no_command_to_run() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["caches", "containers", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", combined(&out));

    let doc: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("not JSON: {e}\n{}", combined(&out)));
    assert_eq!(doc["command"], "caches containers");
    assert!(doc["engines"].is_array(), "{doc}");
    assert!(doc["kubernetes_contexts"].is_array(), "{doc}");

    // The prune commands are in the human report on purpose. A field here would be one
    // command substitution away from `docker system prune --volumes` in an agent's hands.
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("prune"), "{text}");
}

#[test]
fn caches_help_names_the_container_report() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).args(["caches", "--help"]).output().unwrap();
    let text = combined(&out);
    for expected in ["docker", "podman", "containers"] {
        assert!(
            text.contains(expected),
            "`devp caches --help` does not mention `{expected}`:\n{text}"
        );
    }
}

#[test]
fn a_disabled_check_keeps_run_and_status_off_the_network() {
    let tmp = TempDir::new().unwrap();
    let (config, _repo) = fixture(&tmp);

    devp(&config)
        .args(["config", "set", "update_check", "false"])
        .output()
        .unwrap();

    // With the check off, the registry must carry no evidence of one having run.
    devp(&config).args(["status"]).output().unwrap();
    let registry: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(config.join("registry.json")).unwrap()).unwrap();
    assert!(registry["last_update_check"].is_null(), "{registry}");
}

/// `--yes` alone must be a usage error, not a silent no-op.
///
/// It exists to skip one confirmation, and the confirmation belongs to `--fix-ownership`.
/// Accepting it on its own would let `devp trust --yes` look like it had agreed to
/// something when it had done nothing at all.
#[test]
fn trust_yes_requires_fix_ownership() {
    let dir = TempDir::new().unwrap();
    let out = devp(dir.path()).args(["trust", "--yes"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "usage errors exit 2");
}

/// `--fix-ownership` writes to git's config; `--json` promises one document on stdout.
/// Asking for both is a contradiction, and clap should say so rather than pick one.
#[test]
fn trust_cannot_repair_and_emit_json_at_once() {
    let dir = TempDir::new().unwrap();
    let out = devp(dir.path())
        .args(["trust", "--fix-ownership", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "usage errors exit 2");
}

/// With nothing registered there is nothing Git could be refusing, so the repair reports
/// that and exits 0 — a clean machine is not a failure.
#[test]
fn trust_fix_ownership_is_clean_on_an_empty_registry() {
    let dir = TempDir::new().unwrap();
    let out = devp(dir.path())
        .args(["trust", "--fix-ownership", "--yes"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Nothing to fix"), "unexpected output: {text}");
}

/// The global `-y` is the same promise as the repair's own `--yes`, and it must be
/// accepted wherever a user plausibly puts it. It used to parse before the subcommand
/// and then be ignored by the dispatch, so `devp -y trust --fix-ownership` stopped and
/// asked anyway.
#[test]
fn trust_fix_ownership_accepts_the_global_yes_in_either_position() {
    for args in [
        ["-y", "trust", "--fix-ownership"],
        ["trust", "--fix-ownership", "-y"],
    ] {
        let dir = TempDir::new().unwrap();
        let out = devp(dir.path()).args(args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "devp {args:?}: {}",
            combined(&out)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("Nothing to fix"), "devp {args:?}: {text}");
    }
}

// ---------------------------------------------------------------------------
// Discovery: `devp init --auto`, and the opt-out honoured at registration.
// ---------------------------------------------------------------------------

#[test]
fn a_bulk_scan_leaves_a_repository_that_opted_out_unregistered() {
    // The opt-out is checked before deletion everywhere else. Checking it before
    // *registration* too is what makes automatic discovery safe to leave on: a
    // repository that has said no should not reappear in `devp status` after every pass.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let tree = tmp.path().join("tree");

    let wanted = tree.join("wanted");
    let declined = tree.join("declined");
    git_repo(&wanted);
    git_repo(&declined);
    fs::write(declined.join("ignore.devprune.json"), "{}").unwrap();

    let out = devp(&config)
        .args(["init", tree.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", combined(&out));

    let out = devp(&config).args(["status", "--json"]).output().unwrap();
    let text = stdout_of(&out);
    assert!(text.contains("wanted"), "{text}");
    assert!(
        !text.contains("declined"),
        "the opt-out was not honoured at registration:\n{text}"
    );
}

#[test]
fn init_offers_to_work_out_the_paths_itself() {
    // `--auto` is the entry point an assistant uses when nobody has told it where the
    // repositories are, so its presence is part of the CLI contract.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).args(["init", "--help"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(combined(&out).contains("--auto"), "{}", combined(&out));
}

#[test]
fn the_scheduled_pass_discovers_nothing_when_auto_setup_is_suppressed() {
    // `devp run --daemon` is the one code path that walks the disk looking for
    // repositories nobody registered, which is exactly what a test suite must never let
    // happen on the machine running it. `DEV_PRUNE_NO_AUTO_SETUP` is what holds it back
    // — every test in this file sets it, so this branch is load-bearing for all of them
    // and had no test of its own.
    //
    // The working directory is a plain directory *containing* a repository rather than
    // being one, so the only thing that could register it is discovery: `run` already
    // registers the repository it is standing in, and that would pass this test for the
    // wrong reason.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let workspace = tmp.path().join("workspace");
    git_repo(&workspace.join("project"));

    let out = devp(&config)
        .current_dir(&workspace)
        .args(["run", "--daemon", "--dry-run"])
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        combined(&out).contains("No repositories registered"),
        "the suppressed daemon pass registered something:\n{}",
        combined(&out)
    );
}

#[test]
fn scores_succeeds_even_before_anything_was_ever_pruned() {
    // An empty record book is still a record book: `0`, never a failure a script
    // would have to special-case on a fresh machine.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).arg("scores").output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    assert!(
        combined(&out).contains("No prune passes recorded"),
        "{}",
        combined(&out)
    );
}

#[test]
fn scores_json_is_the_history_scores_document() {
    // `devp scores` is `devp history --scores` under a shorter name, and the JSON
    // document says so: the `command` key carries the long spelling, so a consumer
    // keying on it sees one document shape no matter which name produced it.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).args(["scores", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let doc = parse_json(&out);
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["command"], "history --scores");
}

#[test]
fn scores_and_a_pass_number_are_a_usage_error() {
    // The record book is not a pass to open: naming one alongside `--scores` is
    // ambiguous, and silently preferring either reading would be wrong half the time.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["history", "--scores", "--pass", "1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

#[test]
fn installs_json_is_one_document_with_the_running_binary_in_it() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).args(["installs", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let doc = parse_json(&out);
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["command"], "installs");
    let installs = doc["installs"].as_array().expect("installs is an array");
    assert!(
        installs.iter().any(|i| i["roles"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x == "running"))),
        "the binary answering the command is always listed: {doc}"
    );
    for install in installs {
        for key in [
            "path",
            "canonical_path",
            "channel",
            "version",
            "on_path",
            "path_position",
            "roles",
            "launcher_only",
        ] {
            assert!(install.get(key).is_some(), "missing {key}: {install}");
        }
    }
    // The windowless scheduler launcher is listed but is not a second copy of devp.
    let copies = installs
        .iter()
        .filter(|i| i["launcher_only"] == false)
        .count();
    assert_eq!(doc["summary"]["count"], copies);
    // The honest limit travels with the data, not only with the help text.
    assert!(
        doc["note"].as_str().unwrap().contains("cannot be found"),
        "{doc}"
    );
}

#[test]
fn installs_table_states_the_limit_of_the_search() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).arg("installs").output().unwrap();
    assert!(out.status.success(), "{}", combined(&out));
    let text = stdout_of(&out);
    assert!(text.contains("Copies of devp on this machine"), "{text}");
    assert!(text.contains("cannot be found"), "{text}");
}

#[test]
fn installs_is_in_the_front_page_and_its_own_help_states_the_limit() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let front = devp(&config).arg("--help").output().unwrap();
    assert!(
        stdout_of(&front).contains("installs"),
        "{}",
        stdout_of(&front)
    );

    let help = devp(&config).args(["installs", "--help"]).output().unwrap();
    assert!(help.status.success(), "{}", combined(&help));
    let text = stdout_of(&help);
    assert!(text.contains("cannot be found"), "{text}");
    assert!(text.contains("clean"), "{text}");

    let clean = devp(&config)
        .args(["installs", "clean", "--help"])
        .output()
        .unwrap();
    let text = stdout_of(&clean);
    assert!(text.contains("--keep"), "{text}");
    assert!(text.contains("cargo uninstall dev-prune"), "{text}");
}

#[test]
fn installs_clean_without_a_terminal_or_yes_refuses_before_doing_anything() {
    // Stdin is not a terminal under `.output()`. The refusal comes before discovery, so
    // this never even looks at the machine's installs, let alone removes one.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config).args(["installs", "clean"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
    assert!(combined(&out).contains("--yes"), "{}", combined(&out));
}

#[test]
fn installs_clean_has_no_json_form() {
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");

    let out = devp(&config)
        .args(["installs", "clean", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
}

#[test]
fn installs_clean_keep_must_name_a_listed_copy() {
    // `--dry-run` as well, so that even a regression in the check cannot run a manager.
    let tmp = TempDir::new().unwrap();
    let config = tmp.path().join("config");
    let nowhere = tmp.path().join("no-such-devp");

    let out = devp(&config)
        .args(["installs", "clean", "--dry-run", "--keep"])
        .arg(&nowhere)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", combined(&out));
    assert!(
        combined(&out).contains("devp installs"),
        "{}",
        combined(&out)
    );
}
