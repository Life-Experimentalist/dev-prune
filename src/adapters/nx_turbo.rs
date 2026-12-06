// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Nx and Turborepo task-cache adapter.
//
// Both monorepo task runners keep a local cache of what each task produced: Nx under
// `.nx/cache` (with the project graph it computed under `.nx/workspace-data`), Turborepo
// under `.turbo/cache`. Both are written only by the runner, both are what `nx reset`
// and a deleted `.turbo/cache` throw away, and both are refilled the next time the
// target runs: a cache miss simply executes the task again and stores the result.
//
// The claim is narrower than the two directory names, on purpose:
//
// - `.nx/` holds more than those two directories (`installation/`, for one). Only
//   `cache` and `workspace-data` are claimed, because they are the ones `nx reset`
//   documents as cleared; whatever else lives there is not ours to judge.
// - `.turbo/` holds more than `cache` (`config.json`, for one). Only `cache`, the
//   documented default of Turborepo's `cacheDir`, is claimed.
//
// A directory is claimed only beside the configuration file of the tool that owns it
// (`nx.json`; `turbo.json` or `turbo.jsonc`), so a `.turbo/cache` somebody made for an
// unrelated purpose is left alone. It is never the build output: `dist/` and friends are
// out of scope for this tool, and this adapter claims what the runner stored a copy of,
// not the output directory the project itself builds into.
//
// Opt-in, and held to `build_idle_days`. The stored entries are task outputs, so getting
// them back means running every cached task again (a compile, a bundle, a test run), not
// downloading anything. That is the same cost class as `.zig-cache` and Gradle's
// `build/`, and the same switch-off-by-default. Pycache is default-on because bytecode
// is cheap to regenerate; a monorepo's task cache is not.
//
// Proof of recoverability, in `enforce_lockfile` and with nothing executed: the runner's
// configuration file is tracked in git (so the task graph that regenerates the cache
// survives the delete), a JavaScript lockfile sits beside it (so the tools themselves
// reinstall to the pinned versions), and no file under a claimed directory is tracked
// (so nothing committed is deleted). Anything git cannot answer is a refusal.

use super::{BloatDir, EnforcePolicy, PackageManager, dir_size};
use anyhow::{Result, anyhow};
use std::fs;
use std::path::Path;

/// One runner's claim: the configuration files that identify it, and the directories
/// it regenerates, relative to the project root.
struct Claim {
    configs: &'static [&'static str],
    dirs: &'static [&'static str],
}

const CLAIMS: &[Claim] = &[
    Claim {
        configs: &["nx.json"],
        dirs: &[".nx/cache", ".nx/workspace-data"],
    },
    Claim {
        configs: &["turbo.json", "turbo.jsonc"],
        dirs: &[".turbo/cache"],
    },
];

/// Whether `path` is a real directory, not a symlink or junction pointing at one.
/// `is_dir` follows links, which is the wrong answer when the question is whether this
/// is storage the repository owns.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

/// Whether `dir` (relative, slash-separated) is claimable under `root`: a real
/// directory whose parent is a real directory too. `.nx` being a link to somewhere
/// else makes `.nx/cache` an ordinary directory by the time it is reached.
fn is_claimable(root: &Path, dir: &str) -> bool {
    let full = root.join(dir);
    let parent_ok = full.parent().is_none_or(|p| p == root || is_real_dir(p));
    parent_ok && is_real_dir(&full)
}

/// The config file of `claim` that exists in `root`, if any.
fn present_config(root: &Path, claim: &Claim) -> Option<&'static str> {
    claim
        .configs
        .iter()
        .copied()
        .find(|name| root.join(name).is_file())
}

/// Every claim that has its config file in `root`, with the config found.
fn active_claims(root: &Path) -> Vec<(&'static Claim, &'static str)> {
    CLAIMS
        .iter()
        .filter_map(|claim| present_config(root, claim).map(|cfg| (claim, cfg)))
        .collect()
}

/// The JavaScript lockfiles, taken from the adapters that own them so a new spelling
/// added there is honoured here.
fn js_lockfiles() -> Vec<&'static str> {
    [
        super::npm::Npm.lockfiles(),
        super::pnpm::Pnpm.lockfiles(),
        super::yarn::Yarn.lockfiles(),
        super::bun::Bun.lockfiles(),
    ]
    .concat()
}

/// A read-only git answer, with failure to ask treated as an error rather than "no".
fn git_stdout(root: &Path, args: &[&str]) -> Result<String> {
    let out = crate::scanner::git::git_output(root, args, crate::scanner::git::stall_ceiling())
        .map_err(|e| anyhow!("could not run `git {}`: {e}", args.join(" ")))?;
    if !out.status.success() {
        return Err(anyhow!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Nx and Turborepo task-cache adapter. Opt-in; see the module comment.
pub struct NxTurbo;

impl PackageManager for NxTurbo {
    fn name(&self) -> &'static str {
        "nx_turbo"
    }

    fn detect(&self, path: &Path) -> bool {
        !active_claims(path).is_empty()
    }

    fn bloat_dirs(&self, path: &Path) -> Vec<BloatDir> {
        active_claims(path)
            .into_iter()
            .flat_map(|(claim, _)| claim.dirs.iter().copied())
            .filter(|dir| is_claimable(path, dir))
            .map(|dir| {
                let full = path.join(dir);
                BloatDir {
                    name: dir.to_string(),
                    size_bytes: dir_size(&full),
                    path: full,
                    shared_bytes: 0,
                }
            })
            .collect()
    }

    /// Nothing is run: git is asked three read-only questions and the lockfile is looked
    /// for. Running `nx` or `turbo` here would start a task in the middle of a delete
    /// pass, and could fill the very cache being cleared.
    fn enforce_lockfile(&self, path: &Path, _policy: EnforcePolicy) -> Result<()> {
        let claims = active_claims(path);
        if claims.is_empty() {
            return Err(anyhow!(
                "no `nx.json`, `turbo.json` or `turbo.jsonc` here: nothing describes the \
                 tasks that would refill the cache."
            ));
        }

        for (_, config) in &claims {
            // `--error-unmatch` turns "not tracked" into a non-zero exit, so an
            // untracked config and a git that cannot answer both refuse.
            git_stdout(path, &["ls-files", "--error-unmatch", "--", config]).map_err(|e| {
                anyhow!(
                    "`{config}` is not tracked in git ({e}): without a tracked task \
                     configuration nothing is known to regenerate the cache."
                )
            })?;
        }

        if !js_lockfiles().iter().any(|name| path.join(name).is_file()) {
            return Err(anyhow!(
                "no JavaScript lockfile ({}) beside the task configuration: the runner \
                 cannot be reinstalled at a pinned version.",
                js_lockfiles().join(", ")
            ));
        }

        let mut args = vec!["ls-files", "--"];
        let dirs: Vec<&str> = claims
            .iter()
            .flat_map(|(claim, _)| claim.dirs.iter().copied())
            .collect();
        args.extend(dirs);
        let tracked = git_stdout(path, &args)?;
        if let Some(first) = tracked.lines().find(|l| !l.trim().is_empty()) {
            return Err(anyhow!(
                "`{first}` is tracked in git: a committed file under the cache directory \
                 is not something a task run recreates, so nothing here is deleted."
            ));
        }
        Ok(())
    }

    fn restore(&self, _path: &Path, _timeout: std::time::Duration) -> Result<()> {
        println!(
            "Nx and Turborepo caches refill on their own: Nx on the next `nx <target>`, \
             Turborepo on the next `turbo run <task>`; the first run recomputes every \
             task the cache used to answer"
        );
        Ok(())
    }

    fn restore_named(
        &self,
        _path: &Path,
        dir_name: &str,
        _runtime: Option<&str>,
        _timeout: std::time::Duration,
    ) -> Result<()> {
        let hint = if dir_name.starts_with(".nx") {
            "Nx refills it on the next `nx <target>`"
        } else {
            "Turborepo refills it on the next `turbo run <task>`"
        };
        println!("{dir_name} will come back: {hint}");
        Ok(())
    }

    fn lockfiles(&self) -> &'static [&'static str] {
        &["nx.json", "turbo.json", "turbo.jsonc"]
    }

    fn opt_in(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn git(root: &Path, args: &[&str]) {
        let out = crate::scanner::git::git_in(root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed");
    }

    /// An initialised repository holding a tracked `nx.json` and a lockfile, with the
    /// two Nx cache directories present and untracked.
    fn nx_repo(root: &Path) {
        git(root, &["init", "-q"]);
        fs::write(root.join("nx.json"), "{}").unwrap();
        fs::write(root.join("package-lock.json"), "{}").unwrap();
        fs::create_dir_all(root.join(".nx/cache")).unwrap();
        fs::write(root.join(".nx/cache/entry"), "x").unwrap();
        fs::create_dir_all(root.join(".nx/workspace-data")).unwrap();
        fs::write(root.join(".nx/workspace-data/graph"), "x").unwrap();
        git(root, &["add", "nx.json", "package-lock.json"]);
    }

    fn names(root: &Path) -> Vec<String> {
        let mut n: Vec<String> = NxTurbo
            .bloat_dirs(root)
            .into_iter()
            .map(|b| b.name)
            .collect();
        n.sort();
        n
    }

    #[test]
    fn is_opt_in_and_named() {
        assert!(NxTurbo.opt_in());
        assert_eq!(NxTurbo.name(), "nx_turbo");
    }

    #[test]
    fn detects_on_either_runners_config() {
        let dir = tempdir().unwrap();
        assert!(!NxTurbo.detect(dir.path()));
        fs::write(dir.path().join("package.json"), "{}").unwrap();
        assert!(!NxTurbo.detect(dir.path()));
        fs::write(dir.path().join("nx.json"), "{}").unwrap();
        assert!(NxTurbo.detect(dir.path()));

        let other = tempdir().unwrap();
        fs::write(other.path().join("turbo.jsonc"), "{}").unwrap();
        assert!(NxTurbo.detect(other.path()));
    }

    #[test]
    fn claims_only_the_cache_directories_beside_their_config() {
        let dir = tempdir().unwrap();
        nx_repo(dir.path());
        // Other state that lives in the same directories and is not claimed.
        fs::create_dir_all(dir.path().join(".nx/installation")).unwrap();
        fs::create_dir_all(dir.path().join(".turbo/cache")).unwrap();
        fs::write(dir.path().join(".turbo/config.json"), "{}").unwrap();

        // `.turbo/cache` has no `turbo.json` beside it, so it is not Turborepo's.
        assert_eq!(names(dir.path()), [".nx/cache", ".nx/workspace-data"]);

        fs::write(dir.path().join("turbo.json"), "{}").unwrap();
        assert_eq!(
            names(dir.path()),
            [".nx/cache", ".nx/workspace-data", ".turbo/cache"]
        );
    }

    #[test]
    fn never_claims_build_output_or_the_parent_directories() {
        let dir = tempdir().unwrap();
        nx_repo(dir.path());
        fs::create_dir(dir.path().join("dist")).unwrap();
        fs::create_dir(dir.path().join("node_modules")).unwrap();
        let claimed = names(dir.path());
        assert!(!claimed.iter().any(|n| n == ".nx" || n == "dist"));
    }

    #[test]
    fn a_config_less_cache_directory_is_not_claimed() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".nx/cache")).unwrap();
        fs::create_dir_all(dir.path().join(".turbo/cache")).unwrap();
        assert!(names(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_cache_or_parent_is_never_claimed() {
        use std::os::unix::fs::symlink;
        let dir = tempdir().unwrap();
        let elsewhere = tempdir().unwrap();
        fs::write(dir.path().join("nx.json"), "{}").unwrap();
        fs::create_dir_all(elsewhere.path().join("cache")).unwrap();
        fs::create_dir_all(elsewhere.path().join("workspace-data")).unwrap();

        // The leaf is a link.
        fs::create_dir(dir.path().join(".nx")).unwrap();
        symlink(elsewhere.path().join("cache"), dir.path().join(".nx/cache")).unwrap();
        assert!(names(dir.path()).is_empty());

        // The parent is a link.
        let other = tempdir().unwrap();
        fs::write(other.path().join("nx.json"), "{}").unwrap();
        symlink(elsewhere.path(), other.path().join(".nx")).unwrap();
        assert!(names(other.path()).is_empty());
    }

    #[test]
    fn a_fully_proven_repository_passes() {
        let dir = tempdir().unwrap();
        nx_repo(dir.path());
        assert!(
            NxTurbo
                .enforce_lockfile(dir.path(), EnforcePolicy::default())
                .is_ok()
        );
    }

    #[test]
    fn an_untracked_config_is_refused() {
        let dir = tempdir().unwrap();
        nx_repo(dir.path());
        git(dir.path(), &["rm", "-q", "--cached", "nx.json"]);
        let err = NxTurbo
            .enforce_lockfile(dir.path(), EnforcePolicy::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("not tracked"), "{err}");
    }

    #[test]
    fn a_missing_javascript_lockfile_is_refused() {
        let dir = tempdir().unwrap();
        nx_repo(dir.path());
        fs::remove_file(dir.path().join("package-lock.json")).unwrap();
        let err = NxTurbo
            .enforce_lockfile(dir.path(), EnforcePolicy::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("lockfile"), "{err}");

        // Any of the four managers' lockfiles will do.
        fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        assert!(
            NxTurbo
                .enforce_lockfile(dir.path(), EnforcePolicy::default())
                .is_ok()
        );
    }

    #[test]
    fn a_tracked_file_under_the_cache_directory_is_refused() {
        let dir = tempdir().unwrap();
        nx_repo(dir.path());
        git(dir.path(), &["add", "-f", ".nx/cache/entry"]);
        let err = NxTurbo
            .enforce_lockfile(dir.path(), EnforcePolicy::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains(".nx/cache/entry"), "{err}");
    }

    #[test]
    fn a_tracked_file_under_a_turbo_cache_is_refused() {
        let dir = tempdir().unwrap();
        nx_repo(dir.path());
        fs::write(dir.path().join("turbo.json"), "{}").unwrap();
        fs::create_dir_all(dir.path().join(".turbo/cache")).unwrap();
        fs::write(dir.path().join(".turbo/cache/blob"), "x").unwrap();
        git(
            dir.path(),
            &["add", "turbo.json", "-f", ".turbo/cache/blob"],
        );
        assert!(
            NxTurbo
                .enforce_lockfile(dir.path(), EnforcePolicy::default())
                .is_err()
        );
    }

    #[test]
    fn a_directory_git_cannot_answer_for_is_refused() {
        // Not a repository at all: git fails, and failing to ask is not "untracked".
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("nx.json"), "{}").unwrap();
        fs::write(dir.path().join("package-lock.json"), "{}").unwrap();
        assert!(
            NxTurbo
                .enforce_lockfile(dir.path(), EnforcePolicy::default())
                .is_err()
        );
    }

    #[test]
    fn no_config_at_all_is_refused() {
        let dir = tempdir().unwrap();
        assert!(
            NxTurbo
                .enforce_lockfile(dir.path(), EnforcePolicy::default())
                .is_err()
        );
    }

    #[test]
    fn restore_names_the_runner_that_refills_it() {
        let dir = tempdir().unwrap();
        let t = std::time::Duration::from_secs(1);
        assert!(NxTurbo.restore(dir.path(), t).is_ok());
        assert!(
            NxTurbo
                .restore_named(dir.path(), ".nx/cache", None, t)
                .is_ok()
        );
        assert!(
            NxTurbo
                .restore_named(dir.path(), ".turbo/cache", None, t)
                .is_ok()
        );
    }
}
