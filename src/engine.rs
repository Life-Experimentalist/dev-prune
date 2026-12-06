// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Pruning engine — orchestrates the full prune pass.
//
// This module is the "brain" of dev-prune. It coordinates:
// 1. Git repo validation
// 2. Activity/idle checking
// 3. Adapter detection
// 4. Lockfile enforcement
// 5. Safe bloat directory deletion
//
// The engine enforces all safety invariants described in the project spec.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Result;
use chrono::{DateTime, Utc};

use crate::adapters::BloatDir;
use crate::config::{Registry, RepoEntry};
use crate::constants;
use crate::scanner;
use crate::scanner::git;
use crate::volume::{SystemVolumes, VolumeView};
use crate::workspace;

/// The outcome of pruning a single bloat directory.
#[derive(Debug, Clone)]
pub enum PruneStatus {
    /// Successfully deleted the bloat directory.
    Pruned,
    /// Skipped because the repo is still active (not idle).
    SkippedActive,
    /// Skipped because it's a dry run.
    SkippedDryRun,
    /// Skipped because lockfile enforcement failed.
    LockfileError(String),
    /// Skipped because the repository's last activity could not be determined.
    ///
    /// Not a `LockfileError`: that tag carries a `fix_command` an agent is told it can
    /// run, and "git failed to answer" has no such mechanical fix.
    ActivityCheckError(String),
    /// The registered path no longer exists on disk.
    PathMissing,
    /// The registered path still exists on disk but no longer holds a `.git`.
    ///
    /// A standing state, not an error: the clone was deleted and recreated by hand, or
    /// it was a worktree `git worktree prune` has since removed — and reporting it as
    /// a failure made every scheduled pass exit non-zero forever, for a directory
    /// nothing could ever have been touched in. Same reasoning as
    /// [`Self::PathMissing`], but its own variant because the fix is different:
    /// `devp unlink --missing` only clears entries whose directory has gone, and this
    /// one is still there.
    NotARepo,
    /// An adapter that waits for a longer idle window than the repository's own
    /// threshold was not examined, because the repository has not been idle that long
    /// yet. Carries the window, in days.
    ///
    /// This was a bare `continue` with no row behind it, and every surface downstream
    /// then disagreed about the repository: `--explain` said "idle, but no known bloat
    /// directories were found", `status` said Candidate, `doctor` said Yes — and a run
    /// touched nothing. Worded as "not examined" rather than "skipped bloat"
    /// deliberately: the gate fires before the adapter is asked for its directories,
    /// so there may be nothing behind it at all.
    SkippedAdapterWindow(u64),
    /// Skipped because the bloat directory doesn't exist.
    NoBloat,
    /// Repo is disabled in the registry.
    Disabled,
    /// Repo has a `ignore.devprune.json` file — opted out.
    SkippedIgnored,
    /// Error during deletion.
    DeleteError(String),
    /// The bloat directory is a symlink or junction, so it was deliberately left alone.
    ///
    /// A skip, not an error: the storage it points at is not this repository's to
    /// delete, and the situation is permanent — reporting it as a failure made every
    /// scheduled pass over such a repo exit non-zero forever.
    SkippedSymlink(String),
    /// `.devprune.json` exists but could not be parsed, so the repo was left alone.
    ConfigError(String),
    /// A directory the project declared prunable did not survive its checks.
    ///
    /// Not a `LockfileError` even though it is the same kind of refusal: that tag
    /// carries a `fix_command` in `--json`, and there is no command that fixes "your
    /// repository declares its own source directory".
    SkippedDeclaration(String),
    /// The directory holds a git repository of its own, so it was deliberately left
    /// alone.
    ///
    /// A skip, not a `DeleteError`: a vendored checkout — a pip `-e git+…` install
    /// under `.venv/src/`, a `file:` dependency — is a permanent fact of the
    /// repository, and reporting it as a failure made every scheduled pass over such
    /// a repo exit non-zero forever while `--dry-run` over the same repo exited 0.
    SkippedNestedRepo(String),
    /// The repository's drive is not the one it was registered on, or is no longer
    /// connected, or the path is inside WSL. Carries the plain line to show.
    ///
    /// A skip, never an error: the drive may simply have been unplugged, nothing was
    /// touched, and failing the pass for it would turn every scheduled run red until
    /// somebody plugs the disk back in. See [`drive_skip`].
    SkippedDrive(String),
}

impl std::fmt::Display for PruneStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PruneStatus::Pruned => write!(f, "Pruned"),
            PruneStatus::SkippedActive => write!(f, "Skipped (active)"),
            PruneStatus::SkippedDryRun => write!(f, "Skipped (dry run)"),
            PruneStatus::LockfileError(e) => write!(f, "Lockfile error: {e}"),
            PruneStatus::ActivityCheckError(e) => write!(f, "Activity check failed: {e}"),
            PruneStatus::PathMissing => {
                write!(
                    f,
                    "Path no longer exists (`devp unlink --missing` clears it)"
                )
            }
            PruneStatus::NotARepo => {
                write!(
                    f,
                    "No longer a git repository (`devp unlink` removes the entry; \
                     `git init` there makes it a repository again)"
                )
            }
            PruneStatus::SkippedAdapterWindow(days) => {
                write!(f, "Not examined (adapter idle window: {days} days)")
            }
            PruneStatus::NoBloat => write!(f, "No bloat found"),
            PruneStatus::Disabled => write!(f, "Disabled"),
            PruneStatus::SkippedIgnored => write!(
                f,
                "Ignored (ignore.devprune.json or ignore config in .devprune.json)"
            ),
            PruneStatus::DeleteError(e) => write!(f, "Delete error: {e}"),
            PruneStatus::SkippedSymlink(e) => write!(f, "Skipped (symlink): {e}"),
            PruneStatus::ConfigError(e) => write!(f, "Unreadable .devprune.json: {e}"),
            PruneStatus::SkippedDeclaration(e) => write!(f, "Skipped (declaration): {e}"),
            PruneStatus::SkippedNestedRepo(e) => write!(f, "Skipped (nested repository): {e}"),
            PruneStatus::SkippedDrive(e) => write!(f, "{e}"),
        }
    }
}

/// Bytes in one mebibyte. The size floor is configured in MiB because that is the unit
/// `format_bytes` prints, so a user who sets `10` sees the same number they typed.
pub const BYTES_PER_MIB: u64 = 1024 * 1024;

/// Which package managers a pass is allowed to act on.
///
/// The default allows everything. Built through [`AdapterFilter::new`], which rejects
/// names no adapter answers to — a typo like `--only pmpm` silently matching nothing
/// looks exactly like "there was no bloat", and that is the wrong thing to believe about
/// a tool that deletes directories.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdapterFilter {
    only: Option<Vec<String>>,
    skip: Vec<String>,
}

impl AdapterFilter {
    /// Build a filter from comma-separated `--only` / `--skip` values.
    ///
    /// Names are matched case-insensitively. Listing the same adapter in both lists is
    /// a contradiction rather than a precedence puzzle, so it is rejected outright.
    pub fn new(only: Option<&str>, skip: Option<&str>) -> Result<Self> {
        // `declared` is not a package manager and has no adapter, but it fills the
        // same column of the same report, and a user who can see `declared` in
        // `devp status` will reasonably try to `--only` it.
        let known: Vec<&'static str> = crate::adapters::get_all_adapters()
            .iter()
            .map(|a| a.name())
            .chain(std::iter::once(constants::DECLARED_ADAPTER_NAME))
            .collect();

        let parse = |raw: &str, flag: &str| -> Result<Vec<String>> {
            let mut out = Vec::new();
            for token in raw.split(',') {
                let name = token.trim().to_lowercase();
                if name.is_empty() {
                    continue;
                }
                if !known.contains(&name.as_str()) {
                    anyhow::bail!(
                        "`--{flag} {name}` names no known package manager. Available: {}.",
                        known.join(", ")
                    );
                }
                if !out.contains(&name) {
                    out.push(name);
                }
            }
            if out.is_empty() {
                anyhow::bail!("`--{flag}` was given no adapter names.");
            }
            Ok(out)
        };

        let only = only.map(|raw| parse(raw, "only")).transpose()?;
        let skip = skip
            .map(|raw| parse(raw, "skip"))
            .transpose()?
            .unwrap_or_default();

        if let Some(only) = &only
            && let Some(clash) = only.iter().find(|n| skip.contains(n))
        {
            anyhow::bail!("`{clash}` is in both --only and --skip; pick one.");
        }

        Ok(Self { only, skip })
    }

    /// Whether this filter would let `name` through.
    pub fn allows(&self, name: &str) -> bool {
        if self.skip.iter().any(|s| s == name) {
            return false;
        }
        match &self.only {
            Some(only) => only.iter().any(|o| o == name),
            None => true,
        }
    }

    /// Whether the filter restricts anything at all.
    pub fn is_unrestricted(&self) -> bool {
        self.only.is_none() && self.skip.is_empty()
    }

    /// Human-readable summary for the run header, or `None` when nothing is filtered.
    pub fn describe(&self) -> Option<String> {
        if self.is_unrestricted() {
            return None;
        }
        let mut parts = Vec::new();
        if let Some(only) = &self.only {
            parts.push(format!("only {}", only.join(", ")));
        }
        if !self.skip.is_empty() {
            parts.push(format!("skipping {}", self.skip.join(", ")));
        }
        Some(parts.join("; "))
    }
}

/// Everything that shapes a prune pass beyond the repository itself.
///
/// `Default` is written out rather than derived: `scan_depth` has a real default that is
/// not zero, and a derived one would have made every `..Default::default()` call site
/// quietly walk a single level and report a monorepo as empty.
#[derive(Debug, Clone)]
pub struct PruneOptions {
    /// Days of inactivity required before the repository is eligible.
    pub idle_days: u64,
    /// Report sizes and stop. Nothing is verified and nothing is deleted.
    pub dry_run: bool,
    /// Bypass the idle check. Lockfile verification still applies.
    pub force: bool,
    /// Restrict the pass to these repository-relative bloat directory labels.
    ///
    /// `Some` means a caller has already chosen — the interactive selector, or the
    /// second phase of `devp run`. The size floor is not applied on top of an explicit
    /// choice, because the caller has already decided these directories are wanted.
    pub only_dirs: Option<Vec<String>>,
    /// Which package managers may act.
    pub adapters: AdapterFilter,
    /// Smallest directory worth deleting. `0` disables the floor.
    pub min_size_bytes: u64,
    /// How deep to walk each repository looking for projects.
    ///
    /// The global setting. A repository's own `.devprune.json` may raise or lower it —
    /// see [`workspace::resolve_depth`], which this is fed into.
    pub scan_depth: usize,
    /// Whether an adapter may run the sync command that rewrites its tracked lockfile.
    pub allow_manifest_rewrite: bool,
    /// Ceiling on any one package-manager command, in seconds.
    ///
    /// The user's `command_timeout_secs`. It was settable, displayed by `devp status`
    /// and named in the timeout message long before anything actually read it here.
    pub command_timeout_secs: u64,
    /// Idle days required before *build-tree* directories are touched.
    ///
    /// Applied as `max(build_idle_days, idle_days)`, only to adapters that answer
    /// [`crate::adapters::PackageManager::opt_in`]. A recompile costs more than a
    /// reinstall, so those directories wait longer.
    pub build_idle_days: u64,
    /// Per-adapter idle windows, keyed by adapter name; the user's `adapter_idle_days`.
    ///
    /// A floor on top of everything else, never a bypass — see
    /// [`PruneOptions::idle_threshold_for`].
    pub adapter_idle_days: BTreeMap<String, u64>,
    /// The volume identity the registry recorded for this repository, if any.
    ///
    /// Set per repository by the caller that holds the registry entry. When present,
    /// [`prune_repo_with_volumes`] asks the real volume for its identity just before
    /// touching anything, and skips the repository if it no longer matches. `None` (an
    /// entry with no recorded volume, or a path that is not registered) checks nothing.
    pub expected_volume: Option<String>,
}

impl Default for PruneOptions {
    fn default() -> Self {
        Self {
            idle_days: 0,
            dry_run: false,
            force: false,
            only_dirs: None,
            adapters: AdapterFilter::default(),
            min_size_bytes: 0,
            scan_depth: crate::constants::DEFAULT_SCAN_DEPTH,
            allow_manifest_rewrite: crate::constants::DEFAULT_ALLOW_MANIFEST_REWRITE,
            command_timeout_secs: crate::constants::DEFAULT_COMMAND_TIMEOUT_SECS,
            build_idle_days: crate::constants::DEFAULT_BUILD_IDLE_DAYS,
            adapter_idle_days: BTreeMap::new(),
            expected_volume: None,
        }
    }
}

impl PruneOptions {
    /// How many idle days this adapter needs before its directories may be deleted.
    ///
    /// Three rules, applied in order and each one only ever able to raise the bar:
    ///
    /// 1. the repository-level window (`idle_days`, or the repo's own override), which
    ///    every adapter has already had to clear before this is asked;
    /// 2. `build_idle_days` for an adapter holding compiler output;
    /// 3. this adapter's own entry in `adapter_idle_days`, if there is one.
    ///
    /// Only ever raise, because the repository-level check runs once for the whole
    /// repository and is the gate that makes "active work is never touched" true. An
    /// adapter that could lower it would be a bypass of that gate wearing a
    /// preference's clothes, so a smaller number is accepted and does nothing.
    fn idle_threshold_for(&self, name: &str, opt_in: bool, base: u64) -> u64 {
        adapter_idle_threshold(
            name,
            opt_in,
            base,
            self.build_idle_days,
            &self.adapter_idle_days,
        )
    }

    /// The common case: prune everything eligible in this repository.
    pub fn new(idle_days: u64, dry_run: bool, force: bool) -> Self {
        Self {
            idle_days,
            dry_run,
            force,
            ..Self::default()
        }
    }
}

/// The idle threshold one adapter is held to, in days.
///
/// The one place the merge lives: the prune gate, `status_for_repo` and `devp doctor`
/// all answer "how long must this repository be idle before this adapter is touched?"
/// through this function. Each used to compute its own answer — the gate correctly,
/// the other two not at all — which is how a window-held repository was a Candidate
/// on the dashboard and a "Yes" in doctor while every pass left it alone.
pub(crate) fn adapter_idle_threshold(
    name: &str,
    opt_in: bool,
    base: u64,
    build_idle_days: u64,
    adapter_idle_days: &BTreeMap<String, u64>,
) -> u64 {
    let mut days = base;
    if opt_in {
        days = days.max(build_idle_days);
    }
    if let Some(&explicit) = adapter_idle_days.get(name) {
        days = days.max(explicit);
    }
    days
}

/// Result of pruning a single bloat directory in a single repo.
#[derive(Debug, Clone)]
pub struct PruneResult {
    /// Path to the repository.
    pub repo_path: PathBuf,
    /// Name of the adapter that handled this.
    pub adapter_name: String,
    /// The bloat directory that was (or would be) pruned.
    pub bloat_dir: String,
    /// Bytes freed (0 if not pruned).
    pub size_freed: u64,
    /// Bytes hardlinked into a package-manager store outside the pruned directory.
    /// The store keeps them, so they are excluded from `size_freed` — this carries
    /// them separately so reports can say why the number is smaller than `du` says.
    pub shared_bytes: u64,
    /// The language runtime the directory was built against, captured before the delete.
    /// Only the Python managers set it; see [`crate::config::PrunedDir::runtime`].
    pub runtime: Option<String>,
    /// What happened.
    pub status: PruneStatus,
}

impl PruneResult {
    /// The directory a fix command has to be run from.
    ///
    /// `bloat_dir` is the label relative to the repository root, so in a monorepo it is
    /// `backend/.venv`, not `.venv` — and `uv lock` run at the repository root would
    /// rebuild a different project, or find nothing at all. Its parent is the project
    /// directory the adapter actually detected. A fix command you can only run after
    /// working out which directory it meant is not a fix command.
    pub fn project_dir(&self) -> PathBuf {
        self.repo_path
            .join(&self.bloat_dir)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.repo_path.clone())
    }
}

/// Prune a single repository. Returns results for each bloat directory found.
///
/// # Safety Invariants
/// 1. The path MUST contain a valid `.git` directory
/// 2. The repo must be idle (unless `force` is true)
/// 3. Lockfile enforcement MUST succeed before any deletion
pub fn prune_repo(
    repo_path: &Path,
    idle_days: u64,
    dry_run: bool,
    force: bool,
) -> Vec<PruneResult> {
    prune_repo_with(repo_path, &PruneOptions::new(idle_days, dry_run, force))
}

/// Prune a repository, optionally restricted to a specific set of bloat directories.
///
/// `only` is a list of `BloatDir::name` values. When `Some`, any bloat directory whose
/// name is not in the list is left untouched and produces no result — this is what makes
/// the interactive selector's per-directory choices meaningful. When `None`, every
/// detected bloat directory is pruned.
///
/// Same safety invariants as [`prune_repo`].
pub fn prune_repo_selected(
    repo_path: &Path,
    idle_days: u64,
    dry_run: bool,
    force: bool,
    only: Option<&[String]>,
) -> Vec<PruneResult> {
    prune_repo_with(
        repo_path,
        &PruneOptions {
            only_dirs: only.map(<[String]>::to_vec),
            ..PruneOptions::new(idle_days, dry_run, force)
        },
    )
}

/// Prune a repository under a full set of [`PruneOptions`].
///
/// This is the single implementation; [`prune_repo`] and [`prune_repo_selected`] are
/// thin wrappers for the two common shapes.
pub fn prune_repo_with(repo_path: &Path, opts: &PruneOptions) -> Vec<PruneResult> {
    prune_repo_with_volumes(repo_path, opts, &SystemVolumes)
}

/// Why `repo_path` must not be touched right now because of the drive it is on, as the
/// plain line to show, or `None` to go on.
///
/// Two reasons. A path on a WSL share is another environment's disk. And a repository
/// registered on a known volume (`recorded`) is only touched if the volume at its root
/// answers with that same identity right now: an unplugged disk, a swapped one, or a
/// root that no longer reads as anything all skip. When in doubt, skip.
///
/// This is the only place that decides it, so a prune, a restore and a hand-picked
/// `devp run <path>` cannot disagree. Cheap on purpose: one identity lookup per
/// repository, and the macOS lookup is cached by device and creation time, so it never
/// spawns `diskutil` per repository.
pub fn drive_skip(
    repo_path: &Path,
    recorded: Option<&str>,
    view: &dyn VolumeView,
) -> Option<String> {
    if crate::volume::is_wsl_unc(repo_path) {
        return Some(format!(
            "{}: {}",
            crate::output::clean_path(repo_path),
            constants::WSL_SKIP_NOTE
        ));
    }
    let wanted = recorded?;
    let root = crate::config::volume_root(repo_path);
    if view.identity_at(&root).as_deref() == Some(wanted) {
        return None;
    }
    Some(format!(
        "drive for {} changed or is no longer connected, skipped",
        crate::output::clean_path(repo_path)
    ))
}

/// [`prune_repo_with`] reading volumes from `view`.
///
/// The drive check comes before anything on disk is looked at, so a repository on a
/// swapped drive reports the drive and not a misleading "path missing".
pub fn prune_repo_with_volumes(
    repo_path: &Path,
    opts: &PruneOptions,
    view: &dyn VolumeView,
) -> Vec<PruneResult> {
    let idle_days = opts.idle_days;
    let dry_run = opts.dry_run;
    let force = opts.force;
    let only = opts.only_dirs.as_deref();
    let mut results = Vec::new();

    if let Some(line) = drive_skip(repo_path, opts.expected_volume.as_deref(), view) {
        results.push(PruneResult {
            repo_path: repo_path.to_path_buf(),
            adapter_name: "-".to_string(),
            bloat_dir: "-".to_string(),
            size_freed: 0,
            shared_bytes: 0,
            runtime: None,
            status: PruneStatus::SkippedDrive(line),
        });
        return results;
    }

    // A registered path that is gone gets a visible line, not silence. Returning empty
    // results made the repository vanish from the run report entirely, which reads as
    // "handled" when the truth is "not found".
    if !repo_path.exists() {
        results.push(PruneResult {
            repo_path: repo_path.to_path_buf(),
            adapter_name: "-".to_string(),
            bloat_dir: "-".to_string(),
            size_freed: 0,
            shared_bytes: 0,
            runtime: None,
            status: PruneStatus::PathMissing,
        });
        return results;
    }

    // A registered path whose `.git` has gone (deleted by hand, or a worktree pruned
    // by `git worktree prune`) must not vanish from the report the way it once did —
    // same reasoning as the PathMissing line above: silence reads as "handled". It was
    // an `ActivityCheckError` for a while, which read fine but counted as a blocking
    // failure — so one dead registry entry turned every scheduled pass red until the
    // user happened to look at why.
    if !scanner::is_git_repo(repo_path) {
        results.push(PruneResult {
            repo_path: repo_path.to_path_buf(),
            adapter_name: "-".to_string(),
            bloat_dir: "-".to_string(),
            size_freed: 0,
            shared_bytes: 0,
            runtime: None,
            status: PruneStatus::NotARepo,
        });
        return results;
    }

    // Instant 0ms Check: if `ignore.devprune.json` exists in repo root, skip immediately without parsing any JSON files!
    if repo_path.join(constants::DEVPRUNE_IGNORE_FILE).exists() {
        results.push(PruneResult {
            repo_path: repo_path.to_path_buf(),
            adapter_name: "-".to_string(),
            bloat_dir: "-".to_string(),
            size_freed: 0,
            shared_bytes: 0,
            runtime: None,
            status: PruneStatus::SkippedIgnored,
        });
        return results;
    }

    // A `.devprune.json` that does not parse is a refusal to guess, not a missing file.
    // Falling back to defaults would drop `"ignore": true` and prune a repository the
    // user explicitly opted out of, so an unreadable config skips the repo entirely.
    let per_repo_config = match crate::config::PerRepoConfig::load_with_diagnostics(repo_path) {
        Ok(cfg) => cfg,
        Err(e) => {
            results.push(PruneResult {
                repo_path: repo_path.to_path_buf(),
                adapter_name: "-".to_string(),
                bloat_dir: "-".to_string(),
                size_freed: 0,
                shared_bytes: 0,
                runtime: None,
                status: PruneStatus::ConfigError(e),
            });
            return results;
        }
    };
    if per_repo_config.as_ref().map(|c| c.ignore).unwrap_or(false) {
        results.push(PruneResult {
            repo_path: repo_path.to_path_buf(),
            adapter_name: "-".to_string(),
            bloat_dir: "-".to_string(),
            size_freed: 0,
            shared_bytes: 0,
            runtime: None,
            status: PruneStatus::SkippedIgnored,
        });
        return results;
    }

    // Effective idle days from per-repo config or parameter
    let effective_idle_days = per_repo_config
        .as_ref()
        .and_then(|c| c.override_idle_days)
        .unwrap_or(idle_days);

    // A repository may set its own floor, including `0` to opt out of a global one.
    // An explicit directory selection overrides both: the caller already chose.
    let min_size_bytes = if only.is_some() {
        0
    } else {
        per_repo_config
            .as_ref()
            .and_then(|c| c.min_size_mb)
            .map(|mb| mb.saturating_mul(BYTES_PER_MIB))
            .unwrap_or(opts.min_size_bytes)
    };

    // Check if repo is idle (skip if active, unless forced)
    if !force {
        match git::is_repo_idle(repo_path, effective_idle_days) {
            Ok(false) => {
                results.push(PruneResult {
                    repo_path: repo_path.to_path_buf(),
                    adapter_name: "-".to_string(),
                    bloat_dir: "-".to_string(),
                    size_freed: 0,
                    shared_bytes: 0,
                    runtime: None,
                    status: PruneStatus::SkippedActive,
                });
                return results;
            }
            Ok(true) => {} // Continue — repo is idle
            Err(e) => {
                results.push(PruneResult {
                    repo_path: repo_path.to_path_buf(),
                    adapter_name: "-".to_string(),
                    bloat_dir: "-".to_string(),
                    size_freed: 0,
                    shared_bytes: 0,
                    runtime: None,
                    status: PruneStatus::ActivityCheckError(e.to_string()),
                });
                return results;
            }
        }
    }

    // The user's own never-prune paths, read once per repository. The built-in
    // protected names need no list: `is_protected` knows them.
    let never_prune: Vec<String> = per_repo_config
        .as_ref()
        .and_then(|c| c.prunable.as_ref())
        .map(|p| p.exclude.clone())
        .unwrap_or_default();

    // A repository can hold several projects at several depths — `frontend/` on pnpm,
    // `services/api/` on uv, `cli/` on cargo — and each is verified and pruned on its
    // own terms.
    let projects = workspace::discover_to_depth(
        repo_path,
        workspace::resolve_depth(repo_path, opts.scan_depth),
    );

    // Two adapters can legitimately claim the same directory (e.g. a cargo workspace
    // member and its workspace root both resolving to the same `target`). Without this
    // guard the size is counted twice and the second delete fails with "not found".
    let mut claimed: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();

    // One `git log` walk per distinct threshold, computed lazily. Before per-adapter
    // windows there was only ever one extra threshold to check; now a repository with
    // cargo at 45 days and npm pinned to 30 needs two, and each is worth caching because
    // the walk is the expensive part of a pass that finds nothing.
    let mut idle_at: BTreeMap<u64, bool> = BTreeMap::new();

    // One row per held adapter, not one per project: a monorepo with thirty cargo
    // members would otherwise report the same window thirty times.
    let mut window_reported: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for project in &projects {
        for adapter in &project.adapters {
            if !opts.adapters.allows(adapter.name()) {
                continue;
            }

            // Build trees come back by recompiling, and any adapter may carry a window
            // of its own, so each one is asked what it needs. `force` bypasses this
            // exactly as it bypasses the normal idle check; verification still applies.
            let threshold =
                opts.idle_threshold_for(adapter.name(), adapter.opt_in(), effective_idle_days);
            if threshold > effective_idle_days && !force {
                let idle_enough = *idle_at
                    .entry(threshold)
                    .or_insert_with(|| git::is_repo_idle(repo_path, threshold).unwrap_or(false));
                if !idle_enough {
                    // Held, not silent. This `continue` used to be the whole story,
                    // and nothing downstream could say why the pass left the
                    // repository alone.
                    if window_reported.insert(adapter.name().to_string()) {
                        results.push(PruneResult {
                            repo_path: repo_path.to_path_buf(),
                            adapter_name: adapter.name().to_string(),
                            bloat_dir: "-".to_string(),
                            size_freed: 0,
                            shared_bytes: 0,
                            runtime: None,
                            status: PruneStatus::SkippedAdapterWindow(threshold),
                        });
                    }
                    continue;
                }
            }

            // Labels are repo-relative (`node_modules`, `frontend/node_modules`) so that
            // two directories with the same basename in different projects stay
            // distinguishable — both on screen and in the `only` selection.
            //
            // The size floor is applied before `claimed`, so a directory rejected for
            // being too small does not also block a second adapter from considering it.
            let bloat_dirs: Vec<(String, BloatDir)> = adapter
                .bloat_dirs(&project.path)
                .into_iter()
                .filter(|bd| !crate::declared::is_protected(repo_path, &bd.path, &never_prune))
                .map(|bd| (workspace::relative_label(repo_path, &bd.path), bd))
                .filter(|(label, _)| only.is_none_or(|names| names.contains(label)))
                .filter(|(_, bd)| bd.size_bytes >= min_size_bytes)
                .filter(|(_, bd)| claimed.insert(bd.path.clone()))
                .collect();

            if bloat_dirs.is_empty() {
                continue;
            }

            // Both refusals run before the dry-run branch AND before lockfile
            // enforcement. Before dry-run, because an analysis that counted a
            // symlinked or nested-git directory as reclaimable promised space the
            // real pass then refused to touch. Before enforcement, because with
            // `allow_manifest_rewrite` the enforcement step may rewrite a tracked
            // lockfile — and rewriting one in service of directories that are then
            // every one refused leaves a modified tracked file behind with nothing
            // deleted, the exact background-pass surprise the config forbids.
            let mut deletable: Vec<(String, BloatDir)> = Vec::new();
            for (label, bd) in bloat_dirs {
                if let Some(status) = shared_storage_refusal(repo_path, &bd.path) {
                    results.push(PruneResult {
                        repo_path: repo_path.to_path_buf(),
                        adapter_name: adapter.name().to_string(),
                        bloat_dir: label,
                        size_freed: 0,
                        shared_bytes: 0,
                        runtime: None,
                        status,
                    });
                    continue;
                }

                deletable.push((label, bd));
            }

            if deletable.is_empty() {
                continue;
            }

            // Enforce lockfile BEFORE any deletion (skipped in dry-run — analysis only)
            if !dry_run {
                let policy = crate::adapters::EnforcePolicy {
                    allow_rewrite: opts.allow_manifest_rewrite,
                    timeout: crate::adapters::command_timeout(opts.command_timeout_secs),
                };
                if let Err(e) = adapter.enforce_lockfile(&project.path, policy) {
                    for (label, _) in &deletable {
                        results.push(PruneResult {
                            repo_path: repo_path.to_path_buf(),
                            adapter_name: adapter.name().to_string(),
                            bloat_dir: label.clone(),
                            size_freed: 0,
                            shared_bytes: 0,
                            runtime: None,
                            status: PruneStatus::LockfileError(e.to_string()),
                        });
                    }
                    continue;
                }
            }

            for (label, bd) in deletable {
                if dry_run {
                    results.push(PruneResult {
                        repo_path: repo_path.to_path_buf(),
                        adapter_name: adapter.name().to_string(),
                        bloat_dir: label,
                        size_freed: bd.size_bytes,
                        shared_bytes: bd.shared_bytes,
                        runtime: None,
                        status: PruneStatus::SkippedDryRun,
                    });
                    continue;
                }

                // Asked *before* the delete: the record of which interpreter built a
                // virtual environment lives inside the environment, so a moment later
                // there is nothing left to ask.
                let runtime = adapter.runtime_tag(&project.path, &bd.name);
                results.push(delete_bloat(repo_path, adapter.name(), label, &bd, runtime));
            }
        }
    }

    results.extend(prune_declarations(
        repo_path,
        per_repo_config.as_ref(),
        opts,
        min_size_bytes,
        only,
        &mut claimed,
    ));

    // Nothing recognised, or recognised but nothing on disk to reclaim.
    if results.is_empty() {
        results.push(PruneResult {
            repo_path: repo_path.to_path_buf(),
            adapter_name: "-".to_string(),
            bloat_dir: "-".to_string(),
            size_freed: 0,
            shared_bytes: 0,
            runtime: None,
            status: PruneStatus::NoBloat,
        });
    }

    results
}

/// The refusals that apply to any directory, whoever nominated it.
///
/// Shared by the adapter loop, the declared-directory pass and `collect_bloat`, because
/// the three of them disagreeing is exactly the bug this prevents: what `devp status`
/// counts as reclaimable has to be what `devp run` actually deletes, and a directory
/// declared by hand is no more deletable than one an adapter found.
///
/// `None` means nothing here stands in the way.
fn shared_storage_refusal(repo_path: &Path, path: &Path) -> Option<PruneStatus> {
    // A symlinked/junctioned directory points at storage we do not own — in a monorepo
    // it is usually the workspace root's real `node_modules`. Refuse rather than risk a
    // recursive delete outside the repo.
    if fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Some(PruneStatus::SkippedSymlink(format!(
            "`{}` is a symlink to storage dev-prune does not own — left alone. Remove \
             the link yourself if you really want it gone.",
            crate::output::clean_path(path)
        )));
    }

    // The leaf check above cannot see a link further up. `vendor/bundle` where `vendor`
    // is a junction, or `.terraform/providers` where `.terraform` is a symlink, is an
    // ordinary directory by the time the walk reaches the last component. Resolving the
    // whole path is the only check that answers for every component at once, and it
    // also catches an alias for `.git` (a symlink to it, or the 8.3 short name `GIT~1`
    // on Windows), which no amount of comparing spellings can.
    match resolved_inside(repo_path, path) {
        Ok(()) => {}
        Err(why) => {
            return Some(PruneStatus::SkippedSymlink(format!(
                "`{}` {why} — left alone.",
                crate::output::clean_path(path)
            )));
        }
    }

    // A mount point is the same problem wearing different clothes: the name is inside
    // the repository but the storage is somebody else's, and here there is no link to
    // remove — unmounting is the only way out, which is a decision for whoever mounted
    // it.
    if is_mount_point(path) {
        return Some(PruneStatus::SkippedSymlink(format!(
            "`{}` is a mount point — it is on a different filesystem than the repository \
             around it, so its contents are shared with whatever mounted it. Left alone.",
            crate::output::clean_path(path)
        )));
    }

    // Invariant 7 keeps the *walk* out of nested repositories, but the directory about
    // to be deleted can hold one inside it — a `file:` dependency, a vendored checkout —
    // with its own unpushed history. No lockfile rebuilds somebody else's git history,
    // so refuse.
    if let Some(nested) = find_nested_git(path) {
        let mut msg = format!(
            "`{}` contains a git repository at `{}` — refusing to delete it. Move or \
             remove that checkout yourself if it holds nothing you need.",
            crate::output::clean_path(path),
            crate::output::clean_path(&nested)
        );
        // A package-manager cache kept inside the project (uv with `cache-dir =
        // ".uv-cache"` is the case that surfaced this) accumulates sdist checkouts,
        // so the refusal fires on every pass until the cache moves. The name is the
        // only signal this code has for "this is a cache", but it is enough to point
        // at the lasting fix instead of leaving the user to re-hit the warning.
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("cache"))
        {
            msg.push_str(
                " If this directory is a package manager's cache configured to live \
                 inside the project (uv's `cache-dir`, for example), relocating the \
                 cache outside the repository clears this warning for good.",
            );
        }
        return Some(PruneStatus::SkippedNestedRepo(msg));
    }

    None
}

/// Does `path`, with every link in it followed, still sit inside `repo_path` and clear
/// of `.git`? `Err` carries the reason, phrased to follow the path in a sentence.
///
/// An unresolvable path is a refusal, not a pass: "I could not tell where this points"
/// is not evidence that it points somewhere safe.
fn resolved_inside(repo_path: &Path, path: &Path) -> Result<(), &'static str> {
    let (Ok(real), Ok(root)) = (path.canonicalize(), repo_path.canonicalize()) else {
        return Err("could not be resolved to a real location");
    };
    let Ok(rel) = real.strip_prefix(&root) else {
        return Err("resolves to a location outside the repository");
    };
    if rel
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
    {
        return Err("resolves to a location inside `.git`");
    }
    Ok(())
}

/// Walk a tree clearing the Windows read-only attribute so `remove_dir_all` can finish.
///
/// Never steps through a symlink or junction: the storage behind one belongs to
/// something else, and clearing attributes across it would touch files this prune has
/// no claim on. Errors are ignored on purpose — the retry that follows reports honestly
/// whatever still cannot be deleted.
#[cfg(windows)]
fn clear_readonly_attributes(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.permissions().readonly() {
        let mut perms = meta.permissions();
        // This flips FILE_ATTRIBUTE_READONLY and nothing else; the world-writable
        // hazard the lint warns about is Unix behaviour, and this function does not
        // compile there.
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        let _ = fs::set_permissions(path, perms);
    }
    if meta.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.flatten() {
            clear_readonly_attributes(&entry.path());
        }
    }
}

/// Delete one directory and report what happened, with one retry.
fn delete_bloat(
    repo_path: &Path,
    adapter_name: &str,
    label: String,
    bd: &BloatDir,
    runtime: Option<String>,
) -> PruneResult {
    let size = bd.size_bytes;
    // `remove_dir_all` is not atomic: one locked file — an antivirus scan, an editor's
    // file watcher — aborts it half-way, leaving a directory that is neither usable nor
    // gone. Retry once after a beat, because such locks are usually released within
    // moments of being hit — and a back-to-back retry lost the race to the very
    // scanners it was meant to outwait.
    let delete = fs::remove_dir_all(&bd.path).or_else(|_| {
        std::thread::sleep(std::time::Duration::from_millis(250));
        fs::remove_dir_all(&bd.path)
    });
    // On Windows a single read-only file vetoes the whole delete — `go mod` writes
    // module directories read-only on purpose, and the odd npm package ships one.
    // Strip the attribute the way rimraf does and try once more; anything still
    // failing after that is a real error and falls through to the honest report.
    #[cfg(windows)]
    let delete = delete.or_else(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            clear_readonly_attributes(&bd.path);
            fs::remove_dir_all(&bd.path)
        } else {
            Err(e)
        }
    });
    // "Not found" after a failed first attempt means the delete *did* complete — treat
    // both the same.
    let (size_freed, shared_bytes, status) = match delete {
        Ok(()) => (size, bd.shared_bytes, PruneStatus::Pruned),
        Err(_) if !bd.path.exists() => (size, bd.shared_bytes, PruneStatus::Pruned),
        Err(e) => {
            // Say what state the failure left behind. A half-deleted `node_modules` is
            // corrupt whatever caused the abort, so the honest report is "no longer
            // usable, rebuild it" — and the bytes already freed, so callers can record
            // the partial pass and `devp restore` knows what to rebuild.
            let remaining = crate::adapters::dir_size(&bd.path);
            let freed = size.saturating_sub(remaining);
            let message = if freed > 0 {
                format!(
                    "{e} — `{}` was partially deleted ({} of {} remains) and is no \
                     longer usable. Close whatever holds it open, then run `devp \
                     restore` to rebuild it.",
                    crate::output::clean_path(&bd.path),
                    crate::output::format_bytes(remaining),
                    crate::output::format_bytes(size)
                )
            } else {
                e.to_string()
            };
            (freed, 0, PruneStatus::DeleteError(message))
        }
    };
    PruneResult {
        repo_path: repo_path.to_path_buf(),
        adapter_name: adapter_name.to_string(),
        bloat_dir: label,
        size_freed,
        shared_bytes,
        runtime,
        status,
    }
}

/// The directories this repository declared prunable, checked and then treated as bloat.
///
/// Runs after the adapters and shares their `claimed` set, so a project that declares
/// something an adapter already found is not charged for it twice — and so the adapter's
/// version, which has a lockfile behind it, is the one that wins.
fn prune_declarations(
    repo_path: &Path,
    config: Option<&crate::config::PerRepoConfig>,
    opts: &PruneOptions,
    min_size_bytes: u64,
    only: Option<&[String]>,
    claimed: &mut std::collections::HashSet<PathBuf>,
) -> Vec<PruneResult> {
    let name = constants::DECLARED_ADAPTER_NAME;
    if !opts.adapters.allows(name) {
        return Vec::new();
    }
    let Some(declared) = config.and_then(|c| c.prunable.as_ref()) else {
        return Vec::new();
    };

    let mut results = Vec::new();
    for outcome in crate::declared::resolve(repo_path, declared) {
        let target = match outcome {
            crate::declared::Declaration::Prunable(target) => target,
            // Printed even under `--only`, and even when the directory is below the
            // size floor: a refusal means the repository asked for something dev-prune
            // will not do, and silently doing nothing is how that stays unnoticed.
            crate::declared::Declaration::Refused { label, reason } => {
                results.push(PruneResult {
                    repo_path: repo_path.to_path_buf(),
                    adapter_name: name.to_string(),
                    bloat_dir: label,
                    size_freed: 0,
                    shared_bytes: 0,
                    runtime: None,
                    status: PruneStatus::SkippedDeclaration(reason),
                });
                continue;
            }
        };

        if only.is_some_and(|names| !names.contains(&target.label)) {
            continue;
        }
        if target.size_bytes < min_size_bytes {
            continue;
        }
        if !claimed.insert(target.path.clone()) {
            continue;
        }

        let bd = BloatDir {
            name: target.label.clone(),
            path: target.path.clone(),
            size_bytes: target.size_bytes,
            shared_bytes: 0,
        };
        if let Some(status) = shared_storage_refusal(repo_path, &bd.path) {
            results.push(PruneResult {
                repo_path: repo_path.to_path_buf(),
                adapter_name: name.to_string(),
                bloat_dir: target.label,
                size_freed: 0,
                shared_bytes: 0,
                runtime: None,
                status,
            });
            continue;
        }
        if opts.dry_run {
            results.push(PruneResult {
                repo_path: repo_path.to_path_buf(),
                adapter_name: name.to_string(),
                bloat_dir: target.label,
                size_freed: target.size_bytes,
                shared_bytes: 0,
                runtime: None,
                status: PruneStatus::SkippedDryRun,
            });
            continue;
        }

        // The rebuild command travels with the result the way an adapter's runtime tag
        // does. It is the only record of how to put this directory back, and once the
        // directory is gone the config file is the only place left holding it — which
        // is no help at all to somebody reading a finished run report.
        results.push(delete_bloat(
            repo_path,
            name,
            target.label.clone(),
            &bd,
            Some(target.rebuild.clone()),
        ));
    }
    results
}

/// Does `path` sit on a different filesystem from the directory that holds it?
///
/// Nothing inside a repository should: `node_modules` is an ordinary directory on the
/// same volume as its parent. A mismatch means something was *mounted* there — a
/// container's `-v shared_modules:/app/node_modules`, an NFS export, a bind mount
/// pointing two checkouts at one cache — and what lives under it belongs to whoever
/// set that up, not to this repository. A lockfile can rebuild this checkout's copy;
/// it cannot rebuild the other consumers' copy, because there is only one copy.
///
/// Windows expresses the same idea as a reparse point, which the symlink refusal
/// already catches, so this is a Unix-only check.
#[cfg(unix)]
fn is_mount_point(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(parent) = path.parent() else {
        return false;
    };
    match (fs::symlink_metadata(path), fs::symlink_metadata(parent)) {
        (Ok(here), Ok(above)) => here.dev() != above.dev(),
        // Unreadable is not evidence of a mount; the delete will fail on its own terms.
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_mount_point(_path: &Path) -> bool {
    false
}

/// The first git repository found anywhere inside `dir`, if there is one.
///
/// `.git` as a directory is a full repository; as a file it is a submodule or worktree
/// gitlink. Either way the history it anchors lives (at least partly) in the tree that
/// is about to be deleted, and no lockfile can rebuild that.
fn find_nested_git(dir: &Path) -> Option<PathBuf> {
    walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .flatten()
        .find(|e| e.file_name().eq_ignore_ascii_case(".git"))
        .map(|e| e.into_path())
}

/// Every bloat directory in a repository, across every nested project.
///
/// Returns the distinct adapter names in play alongside the deduplicated directories,
/// each labelled with its repository-relative path, and how many bytes each adapter
/// accounts for. Directories under `min_size_bytes` are omitted so that what `devp
/// status` reports as reclaimable is what `devp run` would actually offer to delete.
///
/// The per-adapter tally exists for the restore estimate: `node_modules` and `target`
/// come back at wildly different speeds, so a repository's total tells you nothing about
/// how long it takes to put back until it is split by who puts it back.
fn collect_bloat(
    repo_path: &Path,
    min_size_bytes: u64,
    depth: usize,
) -> (Vec<String>, Vec<BloatDir>, Vec<(String, u64)>) {
    let mut adapter_names: Vec<String> = Vec::new();
    let mut bloat: Vec<BloatDir> = Vec::new();
    let mut by_adapter: BTreeMap<String, u64> = BTreeMap::new();
    let mut claimed: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    // Loaded up front for the never-prune list; the declared pass below reuses it.
    let declared = crate::config::PerRepoConfig::load_with_diagnostics(repo_path)
        .ok()
        .flatten()
        .and_then(|c| c.prunable)
        .unwrap_or_default();

    for project in workspace::discover_to_depth(repo_path, depth) {
        for adapter in &project.adapters {
            let name = adapter.name();
            if !adapter_names.iter().any(|existing| existing == name) {
                adapter_names.push(name.to_string());
            }
            for bd in adapter.bloat_dirs(&project.path) {
                if bd.size_bytes < min_size_bytes {
                    continue;
                }
                // Same gate as the prune pass: a protected directory is not reclaimable,
                // so it must not be counted as if it were.
                if crate::declared::is_protected(repo_path, &bd.path, &declared.exclude) {
                    continue;
                }
                // The same refusals the prune pass applies, for the same reason the
                // size floor is applied here: what `devp status` reports as reclaimable
                // must be what `devp run` would actually delete. A junctioned
                // `node_modules` even sizes somebody else's storage, so counting it
                // overstates the dashboard twice over.
                if shared_storage_refusal(repo_path, &bd.path).is_some() {
                    continue;
                }
                if claimed.insert(bd.path.clone()) {
                    *by_adapter.entry(name.to_string()).or_default() += bd.size_bytes;
                    bloat.push(BloatDir {
                        name: workspace::relative_label(repo_path, &bd.path),
                        ..bd
                    });
                }
            }
        }
    }

    // Declared directories count towards the dashboard exactly as adapter-found ones
    // do. A repository whose largest reclaimable tree is a declared one would otherwise
    // read as empty in `devp status` and then delete gigabytes in `devp run`.
    for outcome in crate::declared::resolve(repo_path, &declared) {
        let crate::declared::Declaration::Prunable(target) = outcome else {
            continue;
        };
        if target.size_bytes < min_size_bytes
            || shared_storage_refusal(repo_path, &target.path).is_some()
            || !claimed.insert(target.path.clone())
        {
            continue;
        }
        let name = constants::DECLARED_ADAPTER_NAME;
        if !adapter_names.iter().any(|existing| existing == name) {
            adapter_names.push(name.to_string());
        }
        *by_adapter.entry(name.to_string()).or_default() += target.size_bytes;
        bloat.push(BloatDir {
            name: target.label,
            path: target.path,
            size_bytes: target.size_bytes,
            shared_bytes: 0,
        });
    }

    (adapter_names, bloat, by_adapter.into_iter().collect())
}

/// Run a prune pass across all registered repositories.
///
/// Each repository's own idle threshold applies; everything else in `opts` — the
/// adapter filter, the size floor, dry-run and force — is shared by the whole pass.
pub fn prune_all_with(registry: &mut Registry, opts: &PruneOptions) -> Vec<PruneResult> {
    prune_all_with_volumes(registry, opts, &SystemVolumes)
}

/// [`prune_all_with`] reading volumes from `view`.
///
/// A repository on a drive that is not connected, or whose letter now belongs to a
/// different volume, is inactive and never reaches [`prune_repo_with`]: the path may
/// exist on the other drive, and pruning there would delete somebody else's files. Each
/// pass asks for itself instead of trusting an earlier `heal`, because the drive can go
/// away between the two.
pub fn prune_all_with_volumes(
    registry: &mut Registry,
    opts: &PruneOptions,
    view: &dyn VolumeView,
) -> Vec<PruneResult> {
    prune_all_reporting(registry, opts, view, &|_, _, _| {})
}

/// [`prune_all_with`] calling `on_repo(index, total, path)` as it reaches each
/// repository, so a caller can say which one a long pass is on.
pub fn prune_all_watched(
    registry: &mut Registry,
    opts: &PruneOptions,
    on_repo: &dyn Fn(usize, usize, &Path),
) -> Vec<PruneResult> {
    prune_all_reporting(registry, opts, &SystemVolumes, on_repo)
}

fn prune_all_reporting(
    registry: &mut Registry,
    opts: &PruneOptions,
    view: &dyn VolumeView,
    on_repo: &dyn Fn(usize, usize, &Path),
) -> Vec<PruneResult> {
    let mut all_results = Vec::new();
    let inactive = registry.inactive_repos_with(view);

    // Collect paths first to avoid borrow issues.
    //
    // Sorted, because `repositories` is a HashMap: without this the output of two
    // identical runs lists the same repositories in a different order, which makes the
    // summary hard to read and the JSON document impossible to diff.
    let mut repos: Vec<(PathBuf, u64, bool, Option<String>)> = registry
        .repositories
        .iter()
        .filter(|(path, _)| !inactive.contains(path))
        .map(|(path, entry)| {
            let idle_days = entry
                .override_idle_days
                .unwrap_or(registry.settings.idle_days);
            (
                path.clone(),
                idle_days,
                entry.enabled,
                entry.volume_id.clone(),
            )
        })
        .collect();
    repos.sort_by(|a, b| a.0.cmp(&b.0));

    let total = repos.len();
    for (index, (path, idle_days, enabled, volume_id)) in repos.into_iter().enumerate() {
        on_repo(index, total, &path);
        if !enabled {
            all_results.push(PruneResult {
                repo_path: path.clone(),
                adapter_name: "-".to_string(),
                bloat_dir: "-".to_string(),
                size_freed: 0,
                shared_bytes: 0,
                runtime: None,
                status: PruneStatus::Disabled,
            });
            continue;
        }

        // Asked again here, per repository, because the pass can be long and a disk can
        // be swapped after the inactive check above.
        let results = prune_repo_with_volumes(
            &path,
            &PruneOptions {
                idle_days,
                expected_volume: volume_id,
                ..opts.clone()
            },
            view,
        );

        let path_freed: u64 = results
            .iter()
            .filter(|r| matches!(r.status, PruneStatus::Pruned))
            .map(|r| r.size_freed)
            .sum();

        if path_freed > 0 {
            registry.mark_pruned(&path, path_freed);
        }

        all_results.extend(results);
    }

    all_results
}

/// Run a prune pass across all registered repositories with default options.
pub fn prune_all(registry: &mut Registry, dry_run: bool, force: bool) -> Vec<PruneResult> {
    prune_all_with(registry, &PruneOptions::new(0, dry_run, force))
}

/// Restore dependencies across every project in a tree.
///
/// Mirrors pruning: if `frontend/`, `services/api/` and `cli/` were each pruned, each is
/// restored by its own manager. The returned label is the adapter name for a project at
/// the root and `adapter (relative/path)` for a nested one.
///
/// Restore must reach at least as deep as the prune did. A repository configured to a
/// depth of 10 and pruned at 10, then restored at the default 6, comes back with its
/// deepest projects still empty — and nothing would have said so. `timeout` is the
/// user's `command_timeout_secs` for the same reason: a full reinstall is the longest
/// command this tool ever runs, and it used to be the only one that ignored the setting.
pub fn restore_project_to_depth(
    project_path: &Path,
    global_depth: usize,
    timeout: std::time::Duration,
) -> Result<Vec<(String, Result<()>)>> {
    restore_project_watched(project_path, global_depth, timeout, |_| ())
}

/// [`restore_project_to_depth`] holding whatever `watch` returns for each reinstall, so a
/// caller can show that one is running: the manager's own output is captured.
pub fn restore_project_watched<G>(
    project_path: &Path,
    global_depth: usize,
    timeout: std::time::Duration,
    watch: impl Fn(&str) -> G,
) -> Result<Vec<(String, Result<()>)>> {
    let depth = workspace::resolve_depth(project_path, global_depth);
    let projects = workspace::discover_to_depth(project_path, depth);

    if projects.is_empty() {
        anyhow::bail!(
            "No recognized package manager found in {}",
            project_path.display()
        );
    }

    let mut results = Vec::new();
    for project in &projects {
        for adapter in &project.adapters {
            let label = if project.relative == "." {
                adapter.name().to_string()
            } else {
                format!("{} ({})", adapter.name(), project.relative)
            };
            let watching = watch(&label);
            let result = adapter.restore(&project.path, timeout);
            drop(watching);
            results.push((label, result));
        }
    }

    Ok(results)
}

/// The project directory that owns a bloat directory, as a repository-relative label.
///
/// Every adapter puts its bloat directory immediately inside the project it belongs to —
/// `node_modules`, `target`, `.venv`, `vendor` — so the owner is the label's parent.
/// `"node_modules"` belongs to the repository root, `"frontend/node_modules"` to
/// `frontend/`. Labels are `/`-separated on every platform; see
/// [`workspace::relative_label`].
fn owning_project(bloat_label: &str) -> &str {
    match bloat_label.rsplit_once('/') {
        Some((parent, _)) => parent,
        None => ".",
    }
}

/// Restore exactly the projects a previous pass emptied, and nothing else.
///
/// `deleted` is the `(bloat directory label, adapter name)` pairs recorded at prune time.
/// [`restore_project_to_depth`] would reinstall every project in the tree; a repository
/// where one of five projects was pruned does not want the other four rebuilt, which on a
/// monorepo is the difference between one `npm ci` and five.
///
/// A recorded pair that no longer matches anything in the tree — the project was deleted,
/// renamed, or its manifest removed since the prune — comes back as an `Err` under its
/// own label rather than being dropped, because a restore that silently skips half its
/// work is the failure mode this whole command exists to avoid.
/// One recorded directory's restore: what was attempted, whether it worked, and what it
/// cost.
///
/// The cost is carried out of the engine rather than measured by the caller because this
/// is the only place that knows where one directory's rebuild starts and ends. A caller
/// timing the whole pass would learn the average of a `node_modules` and a `target`,
/// which is a number about nothing.
pub struct RestoreOutcome {
    /// `adapter (repo/relative/dir)`, as the command prints it.
    pub label: String,
    /// The adapter that owned the directory.
    pub adapter: String,
    /// Bytes the prune recorded for it — what this restore is putting back.
    pub bytes: u64,
    /// How long the rebuild took, successful or not.
    pub elapsed: std::time::Duration,
    /// Whether it worked.
    pub result: Result<()>,
}

pub fn restore_deleted(
    repo_path: &Path,
    deleted: &[crate::config::PrunedDir],
    global_depth: usize,
    timeout: std::time::Duration,
) -> Vec<RestoreOutcome> {
    restore_deleted_watched(repo_path, deleted, global_depth, timeout, |_| ())
}

/// [`restore_deleted`] holding whatever `watch` returns for each directory's rebuild.
pub fn restore_deleted_watched<G>(
    repo_path: &Path,
    deleted: &[crate::config::PrunedDir],
    global_depth: usize,
    timeout: std::time::Duration,
    watch: impl Fn(&str) -> G,
) -> Vec<RestoreOutcome> {
    let depth = workspace::resolve_depth(repo_path, global_depth);
    let projects = workspace::discover_to_depth(repo_path, depth);

    let mut results = Vec::new();
    for dir in deleted {
        let (bloat_label, adapter_name) = (&dir.bloat_dir, &dir.adapter);
        // Closure rather than a helper: it captures the record being restored, and the
        // three call sites below differ only in what they pass for `result`.
        let timed = |result: Result<()>, started: std::time::Instant| RestoreOutcome {
            label: format!("{adapter_name} ({bloat_label})"),
            adapter: adapter_name.clone(),
            bytes: dir.size_freed,
            elapsed: started.elapsed(),
            result,
        };
        let runtime = dir.runtime.as_deref();
        let wanted = owning_project(bloat_label);
        // The deleted directory's own name, so an adapter that supports several
        // (venv's `.venv`/`venv`/`my_env`) rebuilds the one that was actually there.
        let dir_name = bloat_label
            .rsplit_once('/')
            .map_or(bloat_label.as_str(), |(_, name)| name);

        let found = projects
            .iter()
            .filter(|p| p.relative == wanted)
            .flat_map(|p| p.adapters.iter().map(move |a| (p, a)))
            .find(|(_, a)| a.name() == adapter_name);

        if let Some((project, adapter)) = found {
            let watching = watch(bloat_label);
            let started = std::time::Instant::now();
            let result = adapter.restore_named(&project.path, dir_name, runtime, timeout);
            drop(watching);
            results.push(timed(result, started));
            continue;
        }

        // Re-detection can fail *because* the prune succeeded: deleting a virtual
        // environment removes the very `pyvenv.cfg` that venv detection looks for. The
        // recorded adapter passed detection and lockfile verification at prune time, so
        // when the project directory still exists, trust the record over a re-detect
        // that is looking at the hole the prune left.
        let project_dir = if wanted == "." {
            repo_path.to_path_buf()
        } else {
            repo_path.join(wanted)
        };
        let recorded = crate::adapters::get_all_adapters()
            .into_iter()
            .find(|a| a.name() == adapter_name);
        match recorded {
            Some(adapter) if project_dir.is_dir() => {
                let watching = watch(bloat_label);
                let started = std::time::Instant::now();
                let result = adapter.restore_named(&project_dir, dir_name, runtime, timeout);
                drop(watching);
                results.push(timed(result, started));
            }
            _ => results.push(timed(
                Err(anyhow::anyhow!(
                    "`{wanted}` in {} is no longer a {adapter_name} project — it may have been \
                     moved or removed since the prune. Restore it by hand if it still exists.",
                    repo_path.display()
                )),
                std::time::Instant::now(),
            )),
        }
    }

    results
}

/// Reason why a repo was not selected as a prune candidate.
#[derive(Debug, Clone, PartialEq)]
pub enum SkipReason {
    /// Has pruneable bloat — this IS a candidate.
    Candidate,
    /// Repo has been active recently.
    Active,
    /// Opted out: either registry-disabled OR `ignore.devprune.json` file present OR `.devprune.json` ignore config.
    /// Both are treated identically.
    Ignored,
    /// No recognised package manager / bloat dirs found.
    NoBloat,
    /// Path no longer exists on disk.
    PathMissing,
    /// `.devprune.json` exists but does not parse, so nothing about this repo is known.
    ConfigError(String),
    /// Git refuses to read the repository because another account owns the directory.
    UntrustedOwner,
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkipReason::Candidate => write!(f, "Candidate"),
            SkipReason::Active => write!(f, "Active (not idle)"),
            SkipReason::Ignored => write!(f, "Ignored"),
            SkipReason::NoBloat => write!(f, "No bloat found"),
            SkipReason::PathMissing => write!(f, "Path missing"),
            SkipReason::ConfigError(_) => write!(f, "Unreadable .devprune.json"),
            SkipReason::UntrustedOwner => write!(f, "Blocked by Git (owner)"),
        }
    }
}

/// Full status entry for a single registered repository.
#[derive(Debug, Clone)]
pub struct RepoStatusEntry {
    /// Repository path.
    pub path: PathBuf,
    /// Registry metadata.
    pub entry: RepoEntry,
    /// Why this repo was/wasn't selected as a prune candidate.
    pub reason: SkipReason,
    /// Adapter names detected (e.g. ["npm", "uv"]).
    pub adapters: Vec<String>,
    /// Bloat directories and sizes (empty if not a candidate).
    pub bloat_dirs: Vec<BloatDir>,
    /// Total reclaimable bytes.
    pub reclaimable_bytes: u64,
    /// Reclaimable bytes split by the adapter that would have to put them back, sorted
    /// by adapter name. Empty whenever `bloat_dirs` is.
    pub reclaimable_by_adapter: Vec<(String, u64)>,
    /// Last git/file-system activity time.
    pub last_activity: Option<DateTime<Utc>>,
    /// Idle threshold that applies to this repo (days).
    pub idle_days: u64,
    /// AI-assistant tool output found at the repo root (graphify, understand-anything).
    /// Report-only: never counted in `reclaimable_bytes` or `bloat_dirs`, and never a
    /// prune candidate. Empty whenever `path` does not exist.
    pub tools: Vec<crate::tools::ToolFootprint>,
}

/// Compute full status for ALL registered repositories.
///
/// Unlike `get_space_summary`, this includes every repo — active, disabled,
/// ignored, or missing — with a human-readable reason for each.
/// Everything `status` needs to say about one registered repository.
///
/// Split out of [`get_full_status`] so the scan can run several at once; it reads the
/// registry and the file system and writes nothing, which is what makes that safe.
fn status_for_repo(registry: &Registry, path: &Path, reg_entry: &RepoEntry) -> RepoStatusEntry {
    let registry_idle_days = reg_entry
        .override_idle_days
        .unwrap_or(registry.settings.idle_days);

    // Path missing? Checked before the config is read, because a directory that is
    // gone has no config to read.
    if !path.exists() {
        return RepoStatusEntry {
            path: path.to_path_buf(),
            entry: reg_entry.clone(),
            reason: SkipReason::PathMissing,
            adapters: Vec::new(),
            bloat_dirs: Vec::new(),
            reclaimable_by_adapter: Vec::new(),
            reclaimable_bytes: 0,
            last_activity: None,
            idle_days: registry_idle_days,
            tools: Vec::new(),
        };
    }

    // The same refusal-to-guess the prune pass makes. Reading this with
    // `load_from_repo` treated a broken file as "no config", so a repo that
    // `devp run` would refuse to touch showed up in the dashboard as a healthy
    // candidate with a reclaimable size next to it.
    let per_repo_config = match crate::config::PerRepoConfig::load_with_diagnostics(path) {
        Ok(cfg) => cfg,
        Err(e) => {
            return RepoStatusEntry {
                path: path.to_path_buf(),
                entry: reg_entry.clone(),
                reason: SkipReason::ConfigError(e),
                adapters: Vec::new(),
                bloat_dirs: Vec::new(),
                reclaimable_by_adapter: Vec::new(),
                reclaimable_bytes: 0,
                last_activity: last_activity_time(path),
                idle_days: registry_idle_days,
                tools: crate::tools::scan(path),
            };
        }
    };
    let idle_days = per_repo_config
        .as_ref()
        .and_then(|c| c.override_idle_days)
        .unwrap_or(registry_idle_days);

    // Disabled in registry, ignore.devprune.json present, OR .devprune.json ignore=true
    let is_ignored = !reg_entry.enabled
        || path.join(constants::DEVPRUNE_IGNORE_FILE).exists()
        || per_repo_config.as_ref().map(|c| c.ignore).unwrap_or(false);
    if is_ignored {
        return RepoStatusEntry {
            path: path.to_path_buf(),
            entry: reg_entry.clone(),
            reason: SkipReason::Ignored,
            adapters: Vec::new(),
            bloat_dirs: Vec::new(),
            reclaimable_by_adapter: Vec::new(),
            reclaimable_bytes: 0,
            last_activity: last_activity_time(path),
            idle_days,
            tools: crate::tools::scan(path),
        };
    }

    // Activity check. One computation drives both the column and the decision —
    // they used to be computed separately, from different rules, so a repo with
    // uncommitted edits was correctly held back as "Active" while the column next
    // to it showed the last *commit*, months earlier.
    let activity = match git::get_last_activity(path) {
        Ok(activity) => activity,
        // A refusal is not an empty history. Read as one, it made the repository look
        // idle and listed it as a candidate that `devp run` then declined to touch.
        Err(e) if is_ownership_refusal(&e) => {
            return RepoStatusEntry {
                path: path.to_path_buf(),
                entry: reg_entry.clone(),
                reason: SkipReason::UntrustedOwner,
                adapters: Vec::new(),
                bloat_dirs: Vec::new(),
                reclaimable_by_adapter: Vec::new(),
                reclaimable_bytes: 0,
                last_activity: None,
                idle_days,
                tools: crate::tools::scan(path),
            };
        }
        Err(_) => None,
    };
    let activity_time = to_utc(activity);
    let is_idle = git::is_idle_at(activity, idle_days);

    // Detect adapters & bloat across every project in the repository
    let min_size_bytes = per_repo_config
        .as_ref()
        .and_then(|c| c.min_size_mb)
        .unwrap_or(registry.settings.min_size_mb)
        .saturating_mul(BYTES_PER_MIB);
    // Same resolution order as the size floor just above: the repository's own
    // config first, the global setting otherwise. The dashboard and a run must walk
    // to the same depth or `status` will list projects `run` never sees.
    let depth = workspace::clamp_depth(
        per_repo_config
            .as_ref()
            .and_then(|c| c.scan_depth)
            .unwrap_or(registry.settings.scan_depth),
    );
    let (adapter_names, all_bloat, by_adapter) = collect_bloat(path, min_size_bytes, depth);
    let reclaimable: u64 = all_bloat.iter().map(|b| b.size_bytes).sum();

    // A repository idle past its own threshold can still be entirely held back by
    // adapter windows — `build_idle_days` for the opt-in build adapters, or an
    // `adapter_idle_days` entry. The dashboard used to call that a Candidate while a
    // run touched nothing. No new SkipReason: being held by a longer window *is*
    // being active, just against a higher bar — so the entry reports Active with
    // `idle_days` raised to the lowest window still unmet, which is the threshold
    // that actually decides this repository. A partial hold stays Candidate, because
    // a run would still prune the adapters whose window is met.
    let opt_in_names = crate::adapters::opt_in_adapter_names();
    let lowest_unmet_window = (is_idle && !by_adapter.is_empty())
        .then(|| {
            by_adapter
                .iter()
                .map(|(name, _)| {
                    let threshold = adapter_idle_threshold(
                        name,
                        opt_in_names.contains(&name.as_str()),
                        idle_days,
                        registry.settings.build_idle_days,
                        &registry.settings.adapter_idle_days,
                    );
                    (!git::is_idle_at(activity, threshold)).then_some(threshold)
                })
                .collect::<Option<Vec<u64>>>()
                .and_then(|unmet| unmet.into_iter().min())
        })
        .flatten();

    let reason = if !is_idle || lowest_unmet_window.is_some() {
        SkipReason::Active
    } else if all_bloat.is_empty() {
        SkipReason::NoBloat
    } else {
        SkipReason::Candidate
    };

    RepoStatusEntry {
        path: path.to_path_buf(),
        entry: reg_entry.clone(),
        reason,
        adapters: adapter_names,
        bloat_dirs: all_bloat,
        reclaimable_bytes: reclaimable,
        reclaimable_by_adapter: by_adapter,
        last_activity: activity_time,
        idle_days: lowest_unmet_window.unwrap_or(idle_days),
        tools: crate::tools::scan(path),
    }
}

fn is_ownership_refusal(error: &anyhow::Error) -> bool {
    format!("{error:#}")
        .to_lowercase()
        .contains(constants::GIT_DUBIOUS_OWNERSHIP)
}

/// How many threads the status scan should use for `total` repositories.
///
/// Each repository is an independent read of the file system and the pass is bound by
/// I/O, not by the CPU — so oversubscribing the cores still helps, up to the point where
/// the disk becomes the queue rather than the processor. The multiplier is the ramp:
/// a machine that reports more parallelism gets proportionally more, and the ceiling
/// stops a 64-core box from starting more threads than any disk can usefully serve.
///
/// Never more threads than there are repositories: a registry of three should not start
/// thirty-two of them to do nothing. Never fewer than one, because the calling thread is
/// itself the first worker.
///
/// [`constants::STATUS_SCAN_THREADS_ENV`] overrides the whole calculation, clamped the
/// same way — the escape hatch for a machine where the guess is wrong in either
/// direction: a network filesystem that wants far more requests in flight, or a spinning
/// disk that is fastest with one.
fn scan_thread_count(total: usize) -> usize {
    let requested = std::env::var(constants::STATUS_SCAN_THREADS_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(4)
                .saturating_mul(constants::STATUS_SCAN_THREADS_PER_CORE)
        });
    clamp_scan_threads(requested, total)
}

/// The clamping half of [`scan_thread_count`], without the environment read, so the
/// bounds can be tested without mutating process-wide state.
fn clamp_scan_threads(requested: usize, total: usize) -> usize {
    requested
        .clamp(1, constants::STATUS_SCAN_MAX_THREADS)
        .min(total.max(1))
}

/// One event in the parallel status scan, as [`get_full_status_reporting`] reports it.
pub enum ScanStep<'a> {
    /// A worker has begun scanning this repository.
    Started(&'a Path),
    /// A worker finished this repository; `done` of `total` are now complete.
    Finished {
        path: &'a Path,
        done: usize,
        total: usize,
    },
}

pub fn get_full_status(registry: &Registry) -> Vec<RepoStatusEntry> {
    get_full_status_reporting(registry, &|_step| {})
}

/// [`get_full_status`], reporting each repository as it finishes.
///
/// The scan is dominated by `collect_bloat`, which walks and sizes every dependency tree
/// it finds; on a registry of eighty repositories that was half a minute of silence
/// before anything appeared. The callback is what lets `devp status` draw a progress bar
/// over it instead — a dashboard that looks hung is one people kill before it renders.
///
/// The callback is invoked from several threads at once. `Finished` carries the number
/// of repositories finished, not the index of this one: workers finish out of order.
/// `Started` is what lets the caller say which repository a slow scan is sitting in.
pub fn get_full_status_reporting(
    registry: &Registry,
    progress: &(dyn Fn(ScanStep) + Sync),
) -> Vec<RepoStatusEntry> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Inactive repositories are not scanned (their drive is not there to read); the
    // caller shows them as one group from `Registry::inactive_repos`.
    let inactive = registry.inactive_repos();
    let repos: Vec<(&PathBuf, &RepoEntry)> = registry
        .repositories
        .iter()
        .filter(|(path, _)| !inactive.contains(path))
        .collect();
    let total = repos.len();
    let workers = scan_thread_count(total);

    // Work-stealing off a shared cursor rather than a fixed slice per thread, because the
    // cost per repository varies by orders of magnitude — one repository in a real
    // registry held a 2 GiB virtualenv while thirty others held nothing at all. A static
    // split leaves every other thread idle waiting for whichever one drew that repo.
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);

    let take_work = || {
        let mut mine = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= total {
                break;
            }
            let (path, reg_entry) = repos[i];
            progress(ScanStep::Started(path));
            mine.push(status_for_repo(registry, path, reg_entry));
            progress(ScanStep::Finished {
                path,
                done: done.fetch_add(1, Ordering::Relaxed) + 1,
                total,
            });
        }
        mine
    };

    let chunks: Vec<Vec<RepoStatusEntry>> = std::thread::scope(|scope| {
        // `Builder::spawn_scoped` rather than `scope.spawn`, which panics when the OS
        // refuses a thread — under a low `ulimit -u`, in a constrained container, on a
        // machine already at its process limit. Refusing to draw a dashboard because the
        // system was busy is not an acceptable outcome, so a refusal here just means
        // fewer workers: whatever did start keeps pulling off the same cursor, and the
        // calling thread below is always one of them. In the worst case — nothing at all
        // would start — the scan runs single-threaded and still finishes.
        let mut handles = Vec::with_capacity(workers.saturating_sub(1));
        for n in 1..workers {
            match std::thread::Builder::new()
                .name(format!("devp-scan-{n}"))
                .spawn_scoped(scope, take_work)
            {
                Ok(handle) => handles.push(handle),
                Err(_) => break,
            }
        }

        // The calling thread is a worker too, not a supervisor waiting on them. That is
        // what makes zero spawned threads a slow scan rather than a hung one.
        let mut chunks = vec![take_work()];
        chunks.extend(
            handles
                .into_iter()
                // A panicking worker takes the whole scan down with it. A dashboard for a
                // tool that deletes things must never quietly return a short list.
                .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))),
        );
        chunks
    });

    let mut entries: Vec<RepoStatusEntry> = chunks.into_iter().flatten().collect();

    // Sort: what you can act on, then what is merely there, then what is gone — and by
    // path within each band. Path order alone put thirty-four dead entries at the top of
    // one dashboard, because `C:\Users\…\Temp` sorts before `V:\Code`, and the rows
    // that mattered started below the fold.
    fn rank(reason: &SkipReason) -> u8 {
        match reason {
            SkipReason::Candidate => 0,
            SkipReason::PathMissing => 2,
            _ => 1,
        }
    }
    entries.sort_by(|a, b| {
        rank(&a.reason)
            .cmp(&rank(&b.reason))
            .then_with(|| a.path.cmp(&b.path))
    });

    entries
}

/// The `n` repositories with the most reclaimable space, or all of them when `top` is
/// `None`.
///
/// `devp status` lists every registered repository, which on a machine tracking a hundred
/// of them pushes the handful actually worth pruning off the screen. Selection is by
/// reclaimable bytes, descending; the survivors are then put back into the order
/// [`get_full_status`] produced, so a truncated dashboard reads like a shorter version of
/// the full one rather than a differently-sorted one.
pub fn take_top(repos: &[RepoStatusEntry], top: Option<usize>) -> Vec<RepoStatusEntry> {
    let Some(n) = top else {
        return repos.to_vec();
    };

    let mut ranked: Vec<usize> = (0..repos.len()).collect();
    ranked.sort_by_key(|&i| std::cmp::Reverse(repos[i].reclaimable_bytes));
    ranked.truncate(n);
    ranked.sort_unstable();
    ranked.into_iter().map(|i| repos[i].clone()).collect()
}

/// Compute crisp, disambiguated project names for a repository path.
///
/// Uses `.devprune.json` custom `project_name` if present. Otherwise defaults to folder name.
/// If multiple repositories share the exact same folder name, disambiguates by including parent folder.
pub fn compute_display_name(repo_path: &Path, all_paths: &[PathBuf]) -> String {
    // A label, so a config that does not parse just falls through to the folder name —
    // the states that matter are reported by the caller.
    if let Some(cfg) = crate::config::PerRepoConfig::load_with_diagnostics(repo_path)
        .ok()
        .flatten()
        && let Some(custom) = cfg.project_name
        && !custom.trim().is_empty()
    {
        return custom;
    }

    let folder_name = repo_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| crate::output::clean_path(repo_path));

    // Check if duplicate folder names exist
    let duplicate_count = all_paths
        .iter()
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .as_deref()
                == Some(&folder_name)
        })
        .count();

    if duplicate_count > 1
        && let Some(parent) = repo_path.parent()
        && let Some(parent_name) = parent.file_name()
    {
        return format!("{}/{}", parent_name.to_string_lossy(), folder_name);
    }

    folder_name
}

/// Best-effort last activity time for a repo: the later of its last commit and the
/// newest source file mtime, which is the same value the idle check uses.
fn last_activity_time(path: &Path) -> Option<DateTime<Utc>> {
    to_utc(git::get_last_activity(path).ok().flatten())
}

/// A `SystemTime` as the UTC timestamp the status entries carry.
fn to_utc(system_time: Option<SystemTime>) -> Option<DateTime<Utc>> {
    system_time.map(|st| {
        let duration = st
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        DateTime::from_timestamp(duration.as_secs() as i64, 0).unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// Restore in these tests either fails before running anything or runs against an
    /// empty project; none of them should ever sit anywhere near this long.
    const TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

    #[test]
    fn an_ordinary_directory_is_not_a_mount_point() {
        // The check has to be silent on the only case that ever really happens; a real
        // mount cannot be created in a test without root, so this pins the negative.
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("node_modules");
        fs::create_dir_all(&dir).unwrap();
        assert!(!is_mount_point(&dir));
    }

    #[test]
    fn a_filesystem_root_is_not_reported_as_a_mount_point() {
        // `/` has no parent, so the comparison has nothing to compare against. It must
        // answer "no" rather than panic on the `None`.
        let root = Path::new(std::path::MAIN_SEPARATOR_STR);
        assert!(!is_mount_point(root));
    }

    #[cfg(windows)]
    #[test]
    fn a_read_only_file_does_not_stop_the_delete() {
        // `go mod` writes module directories read-only on purpose, and the odd npm
        // package ships a read-only file. `remove_dir_all` refuses those with Access
        // Denied, so before the attribute-clearing fallback one such file failed the
        // whole prune.
        let tmp = TempDir::new().unwrap();
        let bloat = tmp.path().join("node_modules");
        fs::create_dir_all(bloat.join("pkg")).unwrap();
        let file = bloat.join("pkg").join("locked.js");
        fs::write(&file, "x").unwrap();
        let mut perms = fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&file, perms).unwrap();

        let bd = BloatDir {
            name: "node_modules".into(),
            path: bloat.clone(),
            size_bytes: 1,
            shared_bytes: 0,
        };
        let result = delete_bloat(tmp.path(), "npm", "node_modules".into(), &bd, None);
        assert!(
            matches!(result.status, PruneStatus::Pruned),
            "expected Pruned, got {:?}",
            result.status
        );
        assert!(!bloat.exists(), "the directory must be gone");
    }

    /// `git_in`, not a bare `git`: run from inside a git hook, an inherited absolute
    /// `GIT_DIR` would aim these fixture commands (the commit included) at the hook's
    /// own repository. The config isolation keeps the commit from firing the
    /// developer's real global `post-commit` hook.
    fn create_git_repo_with_commit(path: &Path) {
        fs::create_dir_all(path).unwrap();
        let git = |args: &[&str]| {
            crate::scanner::git::git_in(path)
                .env("GIT_CONFIG_GLOBAL", path.join("no-such-gitconfig"))
                .env("GIT_CONFIG_SYSTEM", path.join("no-such-gitconfig"))
                .args(args)
                .output()
                .unwrap();
        };
        git(&["init"]);
        fs::write(path.join("README.md"), "# Test").unwrap();
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@test.com",
            "commit",
            "-m",
            "initial",
        ]);
    }

    /// A repository with an npm project at its root and one under `.remember/`, each
    /// holding a `node_modules`.
    fn npm_repo_with_a_remember_project(root: &Path) {
        for dir in [root.to_path_buf(), root.join(".remember")] {
            fs::create_dir_all(dir.join("node_modules")).unwrap();
            fs::write(dir.join("package.json"), "{}").unwrap();
            fs::write(dir.join("package-lock.json"), "{}").unwrap();
            fs::write(dir.join("node_modules").join("x.js"), "x").unwrap();
        }
    }

    #[test]
    fn nothing_under_dot_remember_is_ever_reported_as_reclaimable() {
        let tmp = TempDir::new().unwrap();
        npm_repo_with_a_remember_project(tmp.path());
        let (_, bloat, _) = collect_bloat(tmp.path(), 0, 4);
        let labels: Vec<&str> = bloat.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(labels, ["node_modules"], "got {labels:?}");
    }

    #[test]
    fn a_users_never_prune_path_keeps_the_adapter_found_directory_it_names() {
        let tmp = TempDir::new().unwrap();
        npm_repo_with_a_remember_project(tmp.path());
        fs::write(
            tmp.path().join(".devprune.json"),
            r#"{ "prunable": { "exclude": ["node_modules"] } }"#,
        )
        .unwrap();
        let (_, bloat, _) = collect_bloat(tmp.path(), 0, 4);
        assert!(
            bloat.is_empty(),
            "got {:?}",
            bloat.iter().map(|b| &b.name).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_bloat_label_names_the_project_that_owns_it() {
        assert_eq!(owning_project("node_modules"), ".");
        assert_eq!(owning_project("frontend/node_modules"), "frontend");
        assert_eq!(
            owning_project("packages/@scope/app/.venv"),
            "packages/@scope/app"
        );
    }

    #[test]
    fn restore_deleted_touches_only_the_projects_that_were_pruned() {
        // Two npm projects, one of which was pruned. Restoring the whole tree would
        // reinstall both; only the recorded one may be attempted.
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        for name in ["frontend", "docs"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), "{}").unwrap();
            fs::write(dir.join("package-lock.json"), "{}").unwrap();
        }

        let deleted = vec![crate::config::PrunedDir {
            repo_path: root.to_path_buf(),
            bloat_dir: "frontend/node_modules".to_string(),
            adapter: "npm".to_string(),
            size_freed: 0,
            runtime: None,
        }];
        let results = restore_deleted(root, &deleted, 4, TEST_TIMEOUT);

        assert_eq!(results.len(), 1, "one recorded directory, one attempt");
        assert_eq!(results[0].label, "npm (frontend/node_modules)");
    }

    #[test]
    fn restore_deleted_reports_a_project_that_is_no_longer_there() {
        // Recorded at prune time, gone by restore time. Reported, never dropped: a
        // restore that quietly skips half its work is the failure this command prevents.
        let tmp = TempDir::new().unwrap();
        let deleted = vec![crate::config::PrunedDir {
            repo_path: tmp.path().to_path_buf(),
            bloat_dir: "services/api/.venv".to_string(),
            adapter: "uv".to_string(),
            size_freed: 0,
            runtime: None,
        }];
        let results = restore_deleted(tmp.path(), &deleted, 4, TEST_TIMEOUT);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].label, "uv (services/api/.venv)");
        let err = results[0].result.as_ref().unwrap_err().to_string();
        assert!(err.contains("services/api"), "names the missing project");
        assert!(err.contains("uv"), "names the adapter that owned it");
    }

    #[test]
    fn test_prune_status_display() {
        assert_eq!(PruneStatus::Pruned.to_string(), "Pruned");
        assert_eq!(PruneStatus::SkippedActive.to_string(), "Skipped (active)");
        assert_eq!(PruneStatus::SkippedDryRun.to_string(), "Skipped (dry run)");
        assert_eq!(
            PruneStatus::SkippedAdapterWindow(45).to_string(),
            "Not examined (adapter idle window: 45 days)"
        );
    }

    #[test]
    fn test_prune_repo_non_git() {
        // A directory that is not a git repository produces a visible error line, not
        // silence — an empty result reads as "handled" in the run report.
        let tmp = TempDir::new().unwrap();
        let results = prune_repo(tmp.path(), 15, false, false);
        assert_eq!(results.len(), 1);
        assert!(matches!(results[0].status, PruneStatus::NotARepo));
    }

    #[test]
    fn test_prune_repo_active_skipped() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        // Just committed — active
        let results = prune_repo(&repo, 15, false, false);
        assert_eq!(results.len(), 1);
        assert!(matches!(results[0].status, PruneStatus::SkippedActive));
    }

    /// An unreadable `.devprune.json` must never fall back to defaults: the file may have
    /// said `"ignore": true`, and guessing would delete from a repo that opted out.
    #[test]
    fn test_unparseable_per_repo_config_skips_the_repo() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        fs::create_dir(repo.join("target")).unwrap();
        fs::write(repo.join("target").join("dummy"), "data").unwrap();
        fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"t\"\nversion = \"0.1.0\"",
        )
        .unwrap();
        fs::write(repo.join("Cargo.lock"), "# lockfile").unwrap();
        // Trailing comma — valid-looking, but not valid JSON.
        fs::write(repo.join(".devprune.json"), "{ \"ignore\": true, }").unwrap();

        // Forced, non-dry-run: everything else would have this repo pruned.
        let results = prune_repo(&repo, 15, false, true);

        assert_eq!(results.len(), 1);
        assert!(
            matches!(results[0].status, PruneStatus::ConfigError(_)),
            "expected ConfigError, got {:?}",
            results[0].status
        );
        assert!(repo.join("target").exists(), "target must survive");
    }

    /// The dashboard and the prune pass have to agree about a broken config file.
    /// Reporting it as a healthy candidate with a size next to it invites the user to
    /// select a repository that `devp run` will then refuse to touch.
    #[test]
    fn a_broken_config_is_reported_by_status_and_not_as_a_candidate() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        create_python_project(&repo);
        fs::write(repo.join(".devprune.json"), "{ \"ignore\": true, }").unwrap();

        let mut registry = Registry::default();
        registry.add_repo(repo.clone());

        let entries = get_full_status(&registry);
        assert_eq!(entries.len(), 1);
        assert!(
            matches!(entries[0].reason, SkipReason::ConfigError(_)),
            "expected ConfigError, got {:?}",
            entries[0].reason
        );
        assert_eq!(entries[0].reclaimable_bytes, 0);
    }

    #[test]
    fn test_prune_repo_dry_run() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        // Go rather than Cargo: `target/` belongs to an opt-in adapter now, and a
        // fixture nothing detects would make this test pass for the wrong reason.
        create_go_project(&repo);
        // Force + dry run → should report what WOULD be pruned
        let results = prune_repo(&repo, 15, true, true);
        let dry_run_results: Vec<_> = results
            .iter()
            .filter(|r| matches!(r.status, PruneStatus::SkippedDryRun))
            .collect();
        assert!(!dry_run_results.is_empty());
        // vendor should still exist
        assert!(repo.join("vendor").exists());
    }

    #[test]
    fn an_unmet_adapter_window_reports_one_row_per_adapter_not_one_per_project() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        // Two go projects, one window: the gate fires per project, the report must
        // not repeat itself.
        create_go_project(&repo);
        create_go_project(&repo.join("sub"));

        // Base threshold 0: a just-committed repository already counts as idle, so
        // the pass reaches the per-adapter gate — where go's pinned 10 000-day window
        // is unmet and nothing behind it may even be looked at.
        let mut opts = PruneOptions::new(0, true, false);
        opts.adapter_idle_days.insert("go".to_string(), 10_000);
        let results = prune_repo_with(&repo, &opts);

        let windows: Vec<_> = results
            .iter()
            .filter(|r| matches!(r.status, PruneStatus::SkippedAdapterWindow(_)))
            .collect();
        assert_eq!(windows.len(), 1, "{results:?}");
        assert_eq!(windows[0].adapter_name, "go");
        assert!(matches!(
            windows[0].status,
            PruneStatus::SkippedAdapterWindow(10_000)
        ));
        assert!(
            !results
                .iter()
                .any(|r| matches!(r.status, PruneStatus::SkippedDryRun)),
            "a held adapter must not also report candidates: {results:?}"
        );
    }

    /// A Python project with a populated `requirements.txt` and a virtual environment.
    ///
    /// The venv adapter verifies its lockfile by reading files rather than by shelling
    /// out, so it is the one ecosystem that can be pruned for real inside a test.
    fn create_python_project(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("requirements.txt"), "requests==2.32.3\n").unwrap();
        let venv = dir.join(".venv");
        fs::create_dir_all(&venv).unwrap();
        fs::write(venv.join("pyvenv.cfg"), "home = /usr\n").unwrap();
        fs::write(venv.join("payload.bin"), vec![0u8; 4096]).unwrap();
    }

    /// A Go module with a vendored dependency tree.
    ///
    /// `modules.txt` is not decoration: the adapter refuses a `vendor/` without it,
    /// because only a `go mod vendor` product carries one.
    fn create_go_project(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("go.mod"), "module example.com/x\n\ngo 1.22\n").unwrap();
        fs::write(dir.join("go.sum"), "").unwrap();
        let vendor = dir.join("vendor");
        fs::create_dir_all(&vendor).unwrap();
        fs::write(vendor.join("modules.txt"), "# example.com/dep v1.0.0\n").unwrap();
        fs::write(vendor.join("payload.bin"), vec![0u8; 4096]).unwrap();
    }

    /// The `bloat_dir` labels of every result, sorted.
    fn labels(results: &[PruneResult]) -> Vec<String> {
        let mut out: Vec<String> = results.iter().map(|r| r.bloat_dir.clone()).collect();
        out.sort();
        out
    }

    #[test]
    fn test_prune_finds_several_ecosystems_at_the_repo_root() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);

        create_go_project(&repo);
        fs::write(repo.join("package.json"), "{}").unwrap();
        fs::write(repo.join("package-lock.json"), "{}").unwrap();
        fs::create_dir(repo.join("node_modules")).unwrap();
        create_python_project(&repo);

        let results = prune_repo(&repo, 15, true, true);
        assert_eq!(labels(&results), vec![".venv", "node_modules", "vendor"]);
    }

    #[test]
    fn test_prune_finds_ecosystems_at_different_depths() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);

        fs::create_dir_all(repo.join("frontend")).unwrap();
        fs::write(repo.join("frontend/package.json"), "{}").unwrap();
        fs::write(repo.join("frontend/pnpm-lock.yaml"), "").unwrap();
        fs::create_dir(repo.join("frontend/node_modules")).unwrap();

        create_go_project(&repo.join("tools/cli"));

        create_python_project(&repo.join("services/api"));

        let results = prune_repo(&repo, 15, true, true);
        assert_eq!(
            labels(&results),
            vec![
                "frontend/node_modules",
                "services/api/.venv",
                "tools/cli/vendor",
            ]
        );
    }

    #[test]
    fn test_prune_deletes_only_the_selected_nested_directory() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        create_python_project(&repo.join("a"));
        create_python_project(&repo.join("b"));

        let results = prune_repo_selected(&repo, 0, false, true, Some(&["a/.venv".to_string()]));

        assert_eq!(labels(&results), vec!["a/.venv"]);
        assert!(matches!(results[0].status, PruneStatus::Pruned));
        assert!(!repo.join("a/.venv").exists());
        assert!(repo.join("b/.venv").exists());
    }

    #[test]
    fn test_prune_ignores_bloat_inside_a_nested_repository() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        create_python_project(&repo.join("outer"));

        // A submodule is its own repository with its own activity history — pruning it
        // as part of the parent would ignore that.
        let nested = repo.join("nested");
        create_git_repo_with_commit(&nested);
        create_python_project(&nested);

        let results = prune_repo(&repo, 15, true, true);
        assert_eq!(labels(&results), vec!["outer/.venv"]);
    }

    #[test]
    fn test_prune_repo_no_adapters() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        // Force prune but no package manager files
        let results = prune_repo(&repo, 15, false, true);
        assert!(
            results
                .iter()
                .any(|r| matches!(r.status, PruneStatus::NoBloat))
        );
    }

    #[test]
    fn test_prune_all_disabled() {
        let tmp = TempDir::new().unwrap();
        let _registry_path = tmp.path().join("registry.json");

        let mut registry = Registry::default();
        let repo_path = PathBuf::from("/nonexistent/repo");
        registry.add_repo(repo_path.clone());
        registry.repositories.get_mut(&repo_path).unwrap().enabled = false;

        let results = prune_all(&mut registry, false, false);
        assert!(
            results
                .iter()
                .any(|r| matches!(r.status, PruneStatus::Disabled))
        );
    }

    /// Every drive reports one fixed identity, as if a single volume were mounted.
    struct OneDrive(&'static str);

    impl VolumeView for OneDrive {
        fn identity_at(&self, _root: &Path) -> Option<String> {
            Some(self.0.to_string())
        }
        fn label_at(&self, _root: &Path) -> Option<String> {
            None
        }
        fn mounted(&self) -> Vec<(PathBuf, String)> {
            Vec::new()
        }
    }

    #[test]
    fn prune_all_never_hands_the_engine_a_repository_on_another_volume() {
        const REGISTERED_ON: &str = "win:AAAA-0001:NTFS";
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        create_go_project(&repo);
        let mut registry = Registry::default();
        registry.add_repo_with(repo.clone(), &OneDrive(REGISTERED_ON));

        // The registered drive is there: the pass reaches the repository.
        let reached = prune_all_with_volumes(
            &mut registry,
            &PruneOptions::new(0, true, true),
            &OneDrive(REGISTERED_ON),
        );
        assert!(
            reached
                .iter()
                .any(|r| matches!(r.status, PruneStatus::SkippedDryRun))
        );

        // The letter now belongs to a different volume, and the same relative path exists
        // on it: the repository there is somebody else's and must not be touched.
        let results = prune_all_with_volumes(
            &mut registry,
            &PruneOptions::new(0, false, true),
            &OneDrive("win:BBBB-0002:NTFS"),
        );
        assert!(results.is_empty(), "inactive: {results:?}");
        assert!(repo.join("vendor").exists(), "nothing was deleted");
    }

    /// Answers `before` for the first `swap_after` identity lookups and `after` for every
    /// one after that: a drive pulled out and another put in while a pass is running.
    struct SwappedMidPass {
        before: &'static str,
        after: Option<&'static str>,
        swap_after: usize,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl SwappedMidPass {
        fn new(before: &'static str, after: Option<&'static str>, swap_after: usize) -> Self {
            Self {
                before,
                after,
                swap_after,
                calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }
        fn lookups(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl VolumeView for SwappedMidPass {
        fn identity_at(&self, _root: &Path) -> Option<String> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n < self.swap_after {
                Some(self.before.to_string())
            } else {
                self.after.map(str::to_string)
            }
        }
        fn label_at(&self, _root: &Path) -> Option<String> {
            None
        }
        fn mounted(&self) -> Vec<(PathBuf, String)> {
            Vec::new()
        }
    }

    const SWAP_ID: &str = "win:AAAA-0001:NTFS";

    /// A registry holding one repository that has something to prune, registered on `SWAP_ID`.
    fn registry_with_one_prunable_repo(tmp: &TempDir) -> (Registry, PathBuf) {
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        create_go_project(&repo);
        let mut registry = Registry::default();
        registry.add_repo_with(repo.clone(), &OneDrive(SWAP_ID));
        (registry, repo)
    }

    #[test]
    fn a_drive_swapped_after_the_pass_started_is_skipped_and_nothing_is_written() {
        for after in [Some("win:BBBB-0002:NTFS"), None] {
            let tmp = TempDir::new().unwrap();
            let (mut registry, repo) = registry_with_one_prunable_repo(&tmp);

            // How many lookups the start of a pass makes, so the swap lands after them and
            // before the repository is touched.
            let probe = SwappedMidPass::new(SWAP_ID, Some(SWAP_ID), usize::MAX);
            let _ = registry.inactive_repos_with(&probe);
            let view = SwappedMidPass::new(SWAP_ID, after, probe.lookups());

            let results =
                prune_all_with_volumes(&mut registry, &PruneOptions::new(0, false, true), &view);

            assert_eq!(results.len(), 1, "{results:?}");
            let PruneStatus::SkippedDrive(line) = &results[0].status else {
                panic!("expected a drive skip, got {:?}", results[0].status);
            };
            assert_eq!(
                line,
                &format!(
                    "drive for {} changed or is no longer connected, skipped",
                    // The registry stores the canonical form; on Windows runners the temp
                    // dir is an 8.3 short path that canonicalizes to the long one.
                    crate::output::clean_path(repo.canonicalize().unwrap())
                )
            );
            assert!(repo.join("vendor").exists(), "nothing may be deleted");
            let entry = registry
                .repositories
                .get(&crate::config::canonical_key(&repo))
                .unwrap();
            assert!(entry.last_pruned_at.is_none(), "no registry write");
            assert_eq!(registry.total_freed_bytes, 0);
        }
    }

    #[test]
    fn a_repository_on_the_drive_it_was_registered_on_is_pruned_as_before() {
        let tmp = TempDir::new().unwrap();
        let (mut registry, repo) = registry_with_one_prunable_repo(&tmp);

        let results = prune_all_with_volumes(
            &mut registry,
            &PruneOptions::new(0, false, true),
            &OneDrive(SWAP_ID),
        );

        assert!(
            results
                .iter()
                .any(|r| matches!(r.status, PruneStatus::Pruned)),
            "{results:?}"
        );
        assert!(!repo.join("vendor").exists());
    }

    #[test]
    fn an_entry_with_no_recorded_drive_is_never_asked_about_one() {
        let tmp = TempDir::new().unwrap();
        let (_registry, repo) = registry_with_one_prunable_repo(&tmp);

        // A view that answers nothing at all: a recorded drive would be skipped here.
        let view = SwappedMidPass::new(SWAP_ID, None, 0);
        let results = prune_repo_with_volumes(
            &repo,
            &PruneOptions {
                expected_volume: None,
                ..PruneOptions::new(0, false, true)
            },
            &view,
        );

        assert!(
            results
                .iter()
                .any(|r| matches!(r.status, PruneStatus::Pruned)),
            "{results:?}"
        );
        assert_eq!(
            view.lookups(),
            0,
            "no identity lookup without a recorded id"
        );
    }

    #[test]
    fn a_path_inside_wsl_is_skipped_without_touching_the_disk() {
        let wsl = Path::new(r"\\wsl$\Ubuntu\home\me\proj");
        let results = prune_repo_with_volumes(
            wsl,
            &PruneOptions::new(0, false, true),
            &SwappedMidPass::new(SWAP_ID, Some(SWAP_ID), usize::MAX),
        );
        assert_eq!(results.len(), 1);
        let PruneStatus::SkippedDrive(line) = &results[0].status else {
            panic!("expected a skip, got {:?}", results[0].status);
        };
        assert!(line.contains(constants::WSL_SKIP_NOTE), "{line}");
        assert!(
            drive_skip(
                Path::new(r"\\wsl.localhost\Debian\x"),
                None,
                &OneDrive(SWAP_ID)
            )
            .is_some()
        );
        assert!(drive_skip(Path::new(r"\\server\share\x"), None, &OneDrive(SWAP_ID)).is_none());
    }

    #[test]
    fn the_status_scan_leaves_out_repositories_on_a_drive_that_is_not_connected() {
        let gone = if cfg!(windows) {
            ('D'..='Z')
                .rev()
                .find(|c| !Path::new(&format!("{c}:\\")).exists())
                .map(|c| PathBuf::from(format!("{c}:\\devp-gone\\proj")))
                .expect("a free drive letter")
        } else {
            PathBuf::from("/mnt/devp-absent-volume/proj")
        };
        let mut registry = Registry::default();
        registry.repositories.insert(gone.clone(), RepoEntry::new());

        assert!(get_full_status(&registry).is_empty());
        assert!(registry.inactive_repos().contains(&gone));
    }

    #[test]
    fn test_restore_project_no_adapters() {
        let tmp = TempDir::new().unwrap();
        let result = restore_project_to_depth(
            tmp.path(),
            crate::constants::DEFAULT_SCAN_DEPTH,
            TEST_TIMEOUT,
        );
        assert!(result.is_err());
    }

    #[test]
    fn restore_deleted_trusts_the_record_when_the_prune_erased_detection() {
        // Deleting a venv removes the very pyvenv.cfg that detection looks for, so
        // re-detection finds nothing. The recorded adapter must still be attempted —
        // not reported as "no longer a venv project".
        let tmp = TempDir::new().unwrap();
        let api = tmp.path().join("api");
        fs::create_dir_all(&api).unwrap();
        fs::write(api.join("requirements.txt"), "requests==2.32.3\n").unwrap();
        // No .venv on disk — the prune already removed it.

        let deleted = vec![crate::config::PrunedDir {
            repo_path: tmp.path().to_path_buf(),
            bloat_dir: "api/.venv".to_string(),
            adapter: "venv".to_string(),
            size_freed: 0,
            runtime: None,
        }];
        // A zero timeout kills the rebuild the moment it starts; the test is about
        // which branch routes, not whether python can build an environment here.
        let results = restore_deleted(tmp.path(), &deleted, 4, std::time::Duration::ZERO);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].label, "venv (api/.venv)");
        if let Err(e) = &results[0].result {
            assert!(
                !e.to_string().contains("no longer a"),
                "the recorded adapter must be attempted, got: {e}"
            );
        }
    }

    #[test]
    fn a_git_repository_inside_a_bloat_directory_refuses_the_delete() {
        // A vendored checkout inside the directory about to be deleted carries its own
        // history, which no lockfile rebuilds. The whole delete must be refused.
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        create_git_repo_with_commit(&repo);
        create_python_project(&repo);
        fs::create_dir_all(repo.join(".venv/src/vendored/.git")).unwrap();

        let results = prune_repo_selected(&repo, 0, false, true, Some(&[".venv".to_string()]));

        assert_eq!(results.len(), 1);
        let PruneStatus::SkippedNestedRepo(msg) = &results[0].status else {
            panic!("expected a refusal, got {:?}", results[0].status);
        };
        assert!(msg.contains("git repository"), "says why: {msg}");
        assert!(repo.join(".venv").exists(), "nothing may be deleted");
        assert_eq!(results[0].size_freed, 0);
    }

    fn status_entry(name: &str, reclaimable: u64) -> RepoStatusEntry {
        RepoStatusEntry {
            path: PathBuf::from(name),
            entry: RepoEntry::new(),
            reason: SkipReason::Candidate,
            adapters: Vec::new(),
            bloat_dirs: Vec::new(),
            reclaimable_by_adapter: Vec::new(),
            reclaimable_bytes: reclaimable,
            last_activity: None,
            idle_days: 15,
            tools: Vec::new(),
        }
    }

    #[test]
    fn take_top_selects_by_size_but_keeps_the_dashboard_order() {
        let repos = [
            status_entry("small", 10),
            status_entry("big", 300),
            status_entry("mid", 200),
        ];
        let names: Vec<String> = take_top(&repos, Some(2))
            .iter()
            .map(|e| e.path.display().to_string())
            .collect();
        // Selection is by reclaimable bytes; the survivors come back in the order the
        // full dashboard had them, so a truncated list reads like a shorter version of
        // the full one rather than a differently-sorted one.
        assert_eq!(names, vec!["big", "mid"]);
    }

    #[test]
    fn take_top_without_a_limit_or_with_an_oversized_one_returns_everything() {
        let repos = [status_entry("a", 1), status_entry("b", 2)];
        assert_eq!(take_top(&repos, None).len(), 2);
        assert_eq!(take_top(&repos, Some(10)).len(), 2);
        assert_eq!(take_top(&repos, Some(0)).len(), 0);
    }

    #[test]
    fn test_restore_project_with_npm() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("package.json"), "{}").unwrap();
        fs::write(tmp.path().join("package-lock.json"), "{}").unwrap();
        let results = restore_project_to_depth(
            tmp.path(),
            crate::constants::DEFAULT_SCAN_DEPTH,
            TEST_TIMEOUT,
        );
        // Will fail because npm isn't available in test env, but shouldn't panic
        assert!(results.is_ok());
        let results = results.unwrap();
        assert!(!results.is_empty());
        assert_eq!(results[0].0, "npm");
    }

    #[test]
    fn the_scan_never_starts_more_threads_than_there_is_work() {
        // A registry of three should not start thirty-two of them to do nothing.
        assert_eq!(clamp_scan_threads(32, 3), 3);
        // Nor fewer than one on an empty registry: the calling thread is worker zero, and
        // a count of zero would mean the work loop never ran at all.
        assert_eq!(clamp_scan_threads(0, 0), 1);
        assert_eq!(clamp_scan_threads(0, 50), 1);
    }

    #[test]
    fn an_absurd_thread_request_is_clamped_rather_than_honoured() {
        // `DEV_PRUNE_SCAN_THREADS=9999` is a typo, not an instruction.
        assert_eq!(
            clamp_scan_threads(9_999, 500),
            constants::STATUS_SCAN_MAX_THREADS
        );
    }

    #[test]
    fn a_registry_of_one_repository_is_scanned_on_the_calling_thread_alone() {
        assert_eq!(clamp_scan_threads(16, 1), 1);
    }
}
