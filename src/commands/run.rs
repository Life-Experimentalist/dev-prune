// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Handler for the `dev-prune run` command.
//
// Executes a full prune pass across all registered repositories.
// Supports pre-deletion analysis, optimized ecosystem binary pre-checks,
// interactive TUI multi-selection, progressive deletion, shell-specific
// troubleshooting, and interactive error fallback.

use anyhow::Result;
use std::io::{self, IsTerminal, Write};
use std::path::Path;

use crate::adapters;
use crate::commands::caches;
use crate::config::Registry;
use crate::constants;
use crate::engine::{self, AdapterFilter, PruneOptions, PruneResult, PruneStatus};
use crate::i18n;
use crate::json;
use crate::output;
use crate::scheduler_log::{Journal, Outcome};
use crate::setup;
use crate::tui;

/// Everything `devp run` was asked to do.
///
/// A struct rather than nine positional parameters: the call site in `run_cli` reads as
/// a list of names, and adding a flag does not silently shift an argument.
pub struct RunArgs<'a> {
    /// Optional single workspace to act on instead of the whole registry.
    pub target_path: Option<&'a str>,
    /// Report sizes and stop.
    pub dry_run: bool,
    /// Bypass the idle threshold. Lockfile verification still applies.
    pub force: bool,
    /// Skip the confirmation prompt.
    pub yes: bool,
    /// This is the scheduled background pass.
    pub daemon: bool,
    /// Comma-separated adapters to act on exclusively.
    pub only: Option<&'a str>,
    /// Comma-separated adapters to leave alone.
    pub skip: Option<&'a str>,
    /// Size floor in MiB, overriding the configured `min_size_mb`.
    pub min_size_mb: Option<u64>,
    /// Comma-separated repositories to leave completely alone this pass.
    pub except: Option<&'a str>,
    /// Emit one JSON document instead of the human report.
    pub json: bool,
    /// Explain every decision and touch nothing.
    pub explain: bool,
}

/// Run the `run` command — prune all registered repos or a specific target directory (`devp run .`).
///
/// `daemon` marks the scheduled background pass; repositories that set `disable_daemon`
/// in `.devprune.json` are excluded from it but remain pruneable by hand.
pub fn run(args: RunArgs<'_>) -> Result<()> {
    let filter = AdapterFilter::new(args.only, args.skip)?;

    // In JSON mode there is no one to answer a prompt and no terminal to draw a selector
    // in, so deletion has to have been authorised on the command line. Failing loudly
    // beats either silently deleting or silently doing nothing.
    if args.json && !args.dry_run && !args.yes {
        return Err(anyhow::Error::new(crate::UsageError(
            "`--json` cannot ask for confirmation. Pass `--dry-run` to analyse, or `--yes` to delete."
                .to_string(),
        )));
    }

    if !args.json {
        output::print_banner();
        if args.force {
            print_ignore_idle_notice();
        }
    }

    if args.explain {
        return run_explain(&args, &filter);
    }

    // Held for the whole pass, dry runs included: a dry run still heals and re-saves the
    // registry. `--explain` returned above because it touches nothing.
    let pass = if args.daemon {
        crate::lock::Pass::Unattended
    } else {
        crate::lock::Pass::Interactive
    };
    // Only the real scheduled pass is journalled: it is the one nobody watches, and a
    // manual run or a preview must not overwrite what it left behind.
    let mut journal = if args.daemon && !args.dry_run && args.target_path.is_none() {
        Journal::scheduled()
    } else {
        Journal::off()
    };
    let result = crate::lock::run_exclusive(pass, args.json, || {
        journal.begin();
        // Inside the lock so the stamp is read by the one process allowed to write the
        // file, and before either pass can delete a directory. A dry run deletes nothing
        // and a newer registry is still readable, so only a real pass is refused.
        if !args.dry_run {
            refuse_newer_registry()?;
        }
        if let Some(target_str) = args.target_path {
            return run_targeted(&args, &filter, target_str);
        }
        run_registry(&args, &filter, &mut journal)
    });
    journal.finish(result.as_ref().err().map(|e| format!("{e:#}")).as_deref());
    result
}

/// Put one engine result into the scheduled pass's journal.
fn journal_result(journal: &mut Journal, registry: &Registry, result: &PruneResult) {
    let named = |value: &str| (value != "-").then(|| value.to_string());
    let (outcome, reason) = match &result.status {
        PruneStatus::Pruned => (
            Outcome::Pruned,
            format!("Freed {}.", output::format_bytes(result.size_freed)),
        ),
        PruneStatus::SkippedActive => (
            Outcome::Skipped,
            format!(
                "Used too recently: it has to be idle for {} days first.",
                effective_idle_days(registry, &result.repo_path)
            ),
        ),
        // Overwritten when its turn comes; what is left standing means it never came.
        PruneStatus::SkippedDryRun => (
            Outcome::Skipped,
            "Found, but the pass ended before pruning it.".to_string(),
        ),
        PruneStatus::LockfileError(e) => (
            Outcome::Failed,
            format!("The lockfile check failed, so nothing was deleted.\n{e}"),
        ),
        PruneStatus::ActivityCheckError(e) => match ActivityFailure::classify(e) {
            ActivityFailure::UntrustedOwner => (
                Outcome::Failed,
                "Git refuses this repository because another account owns it. \
                 `devp doctor` shows the fix."
                    .to_string(),
            ),
            ActivityFailure::NotARepository => (
                Outcome::Skipped,
                "The folder is no longer a git repository.".to_string(),
            ),
            ActivityFailure::Individual => (
                Outcome::Failed,
                format!("Its last activity could not be read.\n{e}"),
            ),
        },
        PruneStatus::DeleteError(e) => (Outcome::Failed, format!("Deleting failed.\n{e}")),
        PruneStatus::ConfigError(e) => (
            Outcome::Failed,
            format!("Its .devprune.json could not be read.\n{e}"),
        ),
        other => (Outcome::Skipped, other.to_string()),
    };
    journal.decide(
        &result.repo_path,
        named(&result.bloat_dir).as_deref(),
        named(&result.adapter_name).as_deref(),
        outcome,
        &reason,
    );
}

/// The idle window the engine applies to one repository.
fn effective_idle_days(registry: &Registry, repo_path: &Path) -> u64 {
    crate::config::PerRepoConfig::load_with_diagnostics(repo_path)
        .ok()
        .flatten()
        .and_then(|c| c.override_idle_days)
        .or_else(|| {
            registry
                .repositories
                .get(repo_path)
                .and_then(|e| e.override_idle_days)
        })
        .unwrap_or(registry.settings.idle_days)
}

/// Refuse a pass that would delete directories when `registry.json` was last written by
/// a newer devp.
///
/// `Registry::save_to` already refuses to overwrite such a file, but a pass saves only
/// after it has deleted: the per-repository saves are silent, so the refusal first shows
/// at the final save, when the directories are gone and nothing records them. Checking
/// here keeps an old copy left on a scheduler or hook from pruning at all, which is what
/// the 1.24.0 release note promises. `devp status` is the model for the read-only side:
/// it reads such a registry and carries on.
pub(crate) fn refuse_newer_registry() -> Result<()> {
    let Ok(path) = Registry::registry_path() else {
        return Ok(());
    };
    if let Some(found) = Registry::written_by_at(&path)
        && crate::commands::update::compare_versions(&found, constants::VERSION)
            == Some(std::cmp::Ordering::Greater)
    {
        return Err(crate::config::NewerRegistryError {
            found,
            this: constants::VERSION.to_string(),
        }
        .into());
    }
    Ok(())
}

/// What `--ignore-idle` does and, more usefully, what it does not.
///
/// Printed whenever the idle check is bypassed, because that is the moment someone is
/// most likely to be working around a problem rather than solving it — and the problem
/// they hit is almost always one of the three below. Suppressed in JSON mode, where the
/// document is the contract and prose on stdout would corrupt it.
fn print_ignore_idle_notice() {
    output::print_warning(
        "Idle check bypassed — repositories you are working in right now are fair game.",
    );
    println!(
        "  Still enforced: lockfile verification, `ignore.devprune.json`, `\"ignore\": true`,"
    );
    println!(
        "  symlinked directories, and nested repositories. This flag does not turn those off."
    );
    println!();
    println!("  If you reached for this because something would not prune, it is usually:");
    println!("    • \"lockfile verification failed\"  → run the fix command printed next to it;");
    println!("      it regenerates the lockfile so the reinstall is guaranteed to work.");
    println!("    • nothing listed at all            → the project is deeper than `scan_depth`,");
    println!("      or under `min_size_mb`. Try `devp status` to see what dev-prune can see.");
    println!("    • \"could not be examined\"          → `.devprune.json` has a syntax error.");
    println!();
    println!("  Still stuck? Point your AI assistant at the bundled skill — `devp skill`");
    println!("  exports a SKILL.md that teaches it this tool, exit codes and all. It has");
    println!("  read the manual more recently than either of us.");
    println!();
    // The same list the skill would work from, spelled out for someone who would rather
    // not hand their shell to a language model. Both audiences want the identical five
    // commands, so they are printed once, here, rather than kept only in SKILL.md.
    println!("  Or do it the old-school way — every step that skill would take, by hand:");
    println!("    • `devp run --explain`   the verdict for every repository and directory,");
    println!("                             and the one reason behind each of them.");
    println!("    • `devp status`          what is registered, how idle it is, what it holds.");
    println!("    • `devp doctor`          the install itself: hooks, scheduler, config, PATH.");
    println!("    • `devp config show`     every setting and the value it currently has.");
    println!("    • `devp man`             the full reference, offline.");
    println!();
}

/// `devp run <PATH>` — one workspace, no registry, no selector.
fn run_targeted(args: &RunArgs<'_>, filter: &AdapterFilter, target_str: &str) -> Result<()> {
    let raw = std::path::Path::new(target_str);
    // A WSL share is answered for by the engine's drive check without being touched:
    // `exists` or `is_git_repo` here would start the distribution, and a stopped one
    // would turn a skip into a "not a Git repository" error.
    let in_wsl = crate::volume::is_wsl_unc(raw);
    let path = if !in_wsl && raw.exists() {
        raw.canonicalize().unwrap_or_else(|_| raw.to_path_buf())
    } else {
        raw.to_path_buf()
    };

    let clean = output::clean_path(&path);
    if !in_wsl && !crate::scanner::is_git_repo(&path) {
        // Returning Ok here made `devp run <path>` exit 0 on a path it refused to
        // touch, which is invisible to any script or CI step checking the status.
        anyhow::bail!("{clean} is not a Git repository — dev-prune only prunes Git repos.");
    }

    // A targeted run still respects the configured idle threshold. Passing 0 here
    // would make every repo look idle and silently defeat the guard — `--ignore-idle` is
    // the documented way to prune a repo you are actively working in.
    let registry = Registry::load().ok();
    let idle_days = registry
        .as_ref()
        .map(|r| {
            r.repositories
                .get(&path)
                .and_then(|e| e.override_idle_days)
                .unwrap_or(r.settings.idle_days)
        })
        .unwrap_or(constants::DEFAULT_IDLE_DAYS);

    let mut opts = PruneOptions {
        idle_days,
        dry_run: args.dry_run,
        force: args.force,
        only_dirs: None,
        adapters: filter.clone(),
        min_size_bytes: resolve_min_size(args, registry.as_ref()),
        scan_depth: resolve_scan_depth(registry.as_ref()),
        allow_manifest_rewrite: resolve_manifest_rewrite(registry.as_ref()),
        command_timeout_secs: resolve_command_timeout(registry.as_ref()),
        build_idle_days: resolve_build_idle_days(registry.as_ref()),
        adapter_idle_days: resolve_adapter_idle_days(registry.as_ref()),
        // Only a registered repository has a recorded drive; a path nobody registered
        // is checked against nothing, as before.
        expected_volume: registry.as_ref().and_then(|r| {
            r.repositories
                .get(&crate::config::canonical_key(&path))
                .and_then(|e| e.volume_id.clone())
        }),
    };

    if !args.json {
        output::print_header(&i18n::tf(
            "run.header.targeted",
            &[("path", clean.as_str())],
        ));
        if let Some(desc) = filter.describe() {
            output::print_info(&format!("Adapter filter: {desc}"));
        }
    }

    // `devp run <path>` shows what it found and asks before touching any of it — the
    // same contract the registry pass has always had. `--yes` answers in advance,
    // `--dry-run` never deletes, `--json` was already required at the top of `run()` to
    // carry one of those two, and `require_confirmation false` is the standing form of
    // the answer.
    if !args.dry_run
        && !args.json
        && !args.yes
        && registry
            .as_ref()
            .is_none_or(|r| r.settings.require_confirmation)
    {
        let checking = output::Waiting::start(!args.daemon, "Checking what can be deleted");
        let preview = engine::prune_repo_with(
            &path,
            &PruneOptions {
                dry_run: true,
                ..opts.clone()
            },
        );
        drop(checking);
        let candidates: Vec<PruneResult> = preview
            .into_iter()
            .filter(|r| matches!(r.status, PruneStatus::SkippedDryRun))
            .collect();
        // Nothing deletable means nothing to confirm: fall through and let the real
        // pass report the skips and errors exactly as it always has.
        if !candidates.is_empty() {
            let total: u64 = candidates.iter().map(|c| c.size_freed).sum();
            report_candidates(&candidates);
            output::print_info(&i18n::tf(
                "run.reclaimable",
                &[("size", &output::format_bytes_styled(total))],
            ));
            output::print_info(
                "Everything above is rebuilt from a lockfile — `devp restore` brings it back.",
            );
            if !io::stdin().is_terminal() {
                anyhow::bail!(
                    "Deleting {} directories ({}) needs confirmation, and there is no \
                     terminal to ask on. Re-run with `--yes` to confirm, or `--dry-run` \
                     to only analyse.",
                    candidates.len(),
                    output::format_bytes(total)
                );
            }
            // The question goes to stderr: stdout may be a pipe, and a prompt written
            // into one is invisible on the terminal — the command just appears to hang.
            eprint!(
                "Proceed with deletion of {} directories ({})? [y/N]: ",
                candidates.len(),
                output::format_bytes(total)
            );
            io::stderr().flush()?;
            let mut input = String::new();
            io::stdin().read_line(&mut input)?;
            let trimmed = input.trim().to_lowercase();
            if trimmed != "y" && trimmed != "yes" {
                output::print_info("Prune pass aborted by user.");
                return Ok(());
            }
            // The real pass deletes exactly the list the user said yes to. Without
            // this, it re-derived candidates from scratch — and a directory that
            // became eligible while the prompt sat open was deleted unconfirmed.
            opts.only_dirs = Some(candidates.iter().map(|c| c.bloat_dir.clone()).collect());
        }
    }

    let working = output::Waiting::start(
        !args.json && !args.daemon,
        if args.dry_run {
            "Checking what can be deleted"
        } else {
            "Verifying lockfiles and deleting"
        },
    );
    let results = engine::prune_repo_with(&path, &opts);
    drop(working);

    // A directory that could not be verified or deleted is a failure of the command,
    // whichever output mode asked for it. `devp run <path>` used to exit 0 after a
    // lockfile or delete error, which a script or CI step has no way to notice.
    let error_count = results
        .iter()
        .filter(|r| {
            matches!(
                r.status,
                PruneStatus::LockfileError(_)
                    | PruneStatus::ActivityCheckError(_)
                    | PruneStatus::DeleteError(_)
                    | PruneStatus::ConfigError(_)
            )
        })
        .count();

    // Recorded before the output branches, so `--json` and the human report leave the
    // same registry behind. A targeted run used to update neither the lifetime totals nor
    // anything `restore` could read: `devp run .` freed two gigabytes and `devp status`
    // still said nothing had ever been pruned.
    record_targeted_prune(&path, &results, args.dry_run, args.daemon);

    if args.json {
        json::emit(&json::run_document(&results, args.dry_run))?;
        if error_count > 0 {
            anyhow::bail!("{error_count} directories in {clean} could not be pruned.");
        }
        return Ok(());
    }

    if results.is_empty() {
        output::print_info(&i18n::tf(
            "run.nothing.bloat.targeted",
            &[("path", clean.as_str())],
        ));
        return Ok(());
    }

    let mut total_freed = 0;
    for result in results {
        match &result.status {
            PruneStatus::Pruned => {
                total_freed += result.size_freed;
                output::print_success(&format!(
                    "{} → {} ({}) — {}{}",
                    output::clean_path(&result.repo_path),
                    result.bloat_dir,
                    output::format_bytes(result.size_freed),
                    result.adapter_name,
                    output::shared_note(result.shared_bytes, &result.adapter_name)
                ));
            }
            PruneStatus::SkippedDryRun => {
                output::print_info(&format!(
                    "  • {} → {} ({}) [{}] (Dry Run){}",
                    output::clean_path(&result.repo_path),
                    result.bloat_dir,
                    output::format_bytes(result.size_freed),
                    result.adapter_name,
                    output::shared_note(result.shared_bytes, &result.adapter_name)
                ));
            }
            PruneStatus::SkippedActive => {
                output::print_info(&format!(
                    "{clean} is currently active (not idle). Use `devp --ignore-idle run` to override."
                ));
            }
            PruneStatus::SkippedAdapterWindow(days) => {
                output::print_info(&format!(
                    "  • {} was not examined — it waits for {days} idle days \
                     (`build_idle_days` / `adapter_idle_days`), longer than this \
                     repository has been idle. `--ignore-idle` overrides.",
                    result.adapter_name
                ));
            }
            PruneStatus::LockfileError(e) => report_lockfile_failure(&result, e),
            PruneStatus::ActivityCheckError(e) => {
                output::print_error(&format!(
                    "{clean} skipped — its activity could not be determined:\n    {}",
                    e.trim()
                ));
            }
            PruneStatus::DeleteError(e) => {
                output::print_error(&format!("{clean} delete error: {e}"));
            }
            PruneStatus::ConfigError(e) => {
                output::print_error(&format!(
                    "{clean} skipped — its .devprune.json could not be read:\n    {}\n    \
                     Fix it, or run `devp config project {clean} --update` to reset it.",
                    e.trim()
                ));
            }
            PruneStatus::SkippedSymlink(e) => {
                output::print_warning(&format!("{clean} → {}", e.trim()));
            }
            PruneStatus::SkippedDeclaration(e) => {
                output::print_warning(&format!("{clean} → {}", e.trim()));
            }
            PruneStatus::SkippedNestedRepo(e) => {
                output::print_warning(&format!("{clean} → {}", e.trim()));
            }
            PruneStatus::SkippedDrive(e) => output::print_warning(e.trim()),
            _ => {}
        }
    }

    if !args.dry_run && total_freed > 0 {
        output::print_success(&i18n::tf(
            "run.freed.targeted",
            &[
                ("size", &output::format_bytes(total_freed)),
                ("path", clean.as_str()),
            ],
        ));
    }

    if error_count > 0 {
        anyhow::bail!("{error_count} directories in {clean} could not be pruned.");
    }

    Ok(())
}

/// Persist what a targeted run deleted: the lifetime totals and the `--last-run` record.
///
/// Silent on every failure. The directories are already gone by the time this is called,
/// and a registry that could not be written is not a reason to report the prune itself as
/// failed — it only costs the user `devp restore --last-run` for this one pass.
fn record_targeted_prune(
    path: &std::path::Path,
    results: &[PruneResult],
    dry_run: bool,
    daemon: bool,
) {
    if dry_run {
        return;
    }

    // A DeleteError with a non-zero size_freed is a delete that got half-way: the
    // directory is corrupt, not intact, so `restore --last-run` must know to rebuild it.
    let pruned: Vec<crate::config::PrunedDir> = results
        .iter()
        .filter(|r| {
            matches!(r.status, PruneStatus::Pruned)
                || (matches!(r.status, PruneStatus::DeleteError(_)) && r.size_freed > 0)
        })
        .map(|r| crate::config::PrunedDir {
            repo_path: r.repo_path.clone(),
            bloat_dir: r.bloat_dir.clone(),
            adapter: r.adapter_name.clone(),
            size_freed: r.size_freed,
            runtime: r.runtime.clone(),
        })
        .collect();

    if pruned.is_empty() {
        return;
    }

    let freed: u64 = pruned.iter().map(|d| d.size_freed).sum();
    // One timestamp for both records, so `devp history` and the registry agree on which
    // pass this was rather than describing it twice a millisecond apart.
    let pass_at = chrono::Utc::now();
    crate::history::record(pass_at, crate::history::Trigger::for_run(daemon), &pruned);
    if let Ok(mut registry) = Registry::load() {
        registry.mark_pruned(path, freed);
        registry.record_prune_progress(pass_at, pruned);
        let _ = registry.save();
    }
}

/// The size floor for this pass: `--min-size` if given, otherwise the global setting.
///
/// A per-repository `min_size_mb` still wins over both — that decision belongs to the
/// repository and is applied inside the engine.
fn resolve_min_size(args: &RunArgs<'_>, registry: Option<&Registry>) -> u64 {
    let mb = args
        .min_size_mb
        .or_else(|| registry.map(|r| r.settings.min_size_mb))
        .unwrap_or(constants::DEFAULT_MIN_SIZE_MB);
    mb.saturating_mul(engine::BYTES_PER_MIB)
}

/// Repositories named by `--except`, as a set of lowercased names and path fragments.
///
/// Empty when the flag was not passed.
///
/// Each entry is tilde-expanded first, because a comma-separated list arrives as one
/// argument and no shell expands a `~` sitting in the middle of it — not even bash.
fn parse_except(spec: Option<&str>) -> Vec<String> {
    spec.map(|s| {
        s.split(',')
            .map(|part| {
                crate::config::expand_tilde(part.trim())
                    .trim_end_matches(['/', '\\'])
                    .to_lowercase()
            })
            .filter(|part| !part.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

/// Whether `--except` names this repository.
///
/// Matched three ways because there are three things a user reasonably types: the folder
/// name (`api`), a path fragment (`work/api`), or the full path they see in `devp status`.
/// Case-insensitive, and `/` and `\` are treated as the same separator, so the flag
/// behaves the same in PowerShell and in bash.
fn is_excepted(repo_path: &Path, except: &[String]) -> bool {
    if except.is_empty() {
        return false;
    }
    let full = output::clean_path(repo_path)
        .to_lowercase()
        .replace('\\', "/");
    let name = repo_path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    except.iter().any(|want| {
        let want = want.replace('\\', "/");
        name == want || full == want || full.ends_with(&format!("/{want}"))
    })
}

/// The global scan depth, falling back to the default when there is no registry yet.
fn resolve_scan_depth(registry: Option<&Registry>) -> usize {
    registry
        .map(|r| r.settings.scan_depth)
        .unwrap_or(constants::DEFAULT_SCAN_DEPTH)
}

/// The idle window for adapters holding compiler output, in days.
fn resolve_build_idle_days(registry: Option<&Registry>) -> u64 {
    registry
        .map(|r| r.settings.build_idle_days)
        .unwrap_or(constants::DEFAULT_BUILD_IDLE_DAYS)
}

/// The user's per-adapter idle windows, empty when there is no registry yet.
fn resolve_adapter_idle_days(
    registry: Option<&Registry>,
) -> std::collections::BTreeMap<String, u64> {
    registry
        .map(|r| r.settings.adapter_idle_days.clone())
        .unwrap_or_default()
}

fn resolve_command_timeout(registry: Option<&Registry>) -> u64 {
    registry
        .map(|r| r.settings.command_timeout_secs)
        .unwrap_or(constants::DEFAULT_COMMAND_TIMEOUT_SECS)
}

/// Whether an adapter may run its lockfile-rewriting sync command.
fn resolve_manifest_rewrite(registry: Option<&Registry>) -> bool {
    registry
        .map(|r| r.settings.allow_manifest_rewrite)
        .unwrap_or(constants::DEFAULT_ALLOW_MANIFEST_REWRITE)
}

/// One plain line when the registry dropped entries that stayed missing past the grace
/// period. Said every time it happens, because a registry row vanishing unannounced reads
/// as data loss; the line also says nothing on disk was touched.
pub(crate) fn report_expired_entries(expired: &[std::path::PathBuf]) {
    if expired.is_empty() {
        return;
    }
    output::print_info(&format!(
        "Dropped {} registry {} (gone or no longer a git checkout for over {} days, or a \
         removed Git worktree; nothing on disk was touched): {}.",
        expired.len(),
        output::plural(expired.len(), "entry", "entries"),
        constants::MISSING_ENTRY_GRACE_DAYS,
        expired
            .iter()
            .map(output::clean_path)
            .collect::<Vec<_>>()
            .join(", ")
    ));
}

/// One plain line per drive that came back under another letter, said every time: the
/// registry rows moved, and a row changing path unannounced reads as data loss.
pub(crate) fn report_repointed(repointed: &[(std::path::PathBuf, std::path::PathBuf)]) {
    for (old, new) in repointed {
        output::print_info(&format!(
            "Found the drive of {} again at {}; its history was carried over.",
            output::clean_path(old),
            output::clean_path(new)
        ));
    }
}

/// One info line when repositories are skipped because their drive is not connected.
///
/// Silent otherwise. The line is informational on purpose: an unplugged backup drive is
/// an ordinary state, not a failure, and the scheduled pass must not turn red for it.
pub(crate) fn report_inactive_skipped(inactive: &crate::config::InactiveRepos) {
    if inactive.is_empty() {
        return;
    }
    output::print_info(&format!(
        "Skipped {} inactive {} ({} not connected). They return to normal when the drive does.",
        inactive.len(),
        output::plural(inactive.len(), "repository", "repositories"),
        inactive.drives_phrase()
    ));
}

/// The status view's inactive groups: one per drive, each naming its repositories.
///
/// Kept apart from the live table so a repository on an unplugged drive is never read
/// as having nothing to reclaim.
pub(crate) fn print_inactive_groups(inactive: &crate::config::InactiveRepos) {
    for (drive, paths) in inactive.by_drive() {
        output::print_info(&format!(
            "Inactive (drive {drive} not connected): {} {}",
            paths.len(),
            output::plural(paths.len(), "repository", "repositories")
        ));
        for path in &paths {
            println!("    {}", output::clean_path(path));
        }
    }
    if !inactive.is_empty() {
        println!();
    }
}

/// `devp run` — the full pass over every registered repository.
fn run_registry(args: &RunArgs<'_>, filter: &AdapterFilter, journal: &mut Journal) -> Result<()> {
    if !args.json {
        if args.dry_run {
            output::print_header(i18n::t("run.header.dry"));
        } else {
            output::print_header(i18n::t("run.header"));
        }
    }

    let mut registry = Registry::load()?;
    journal.settings(&registry.settings);

    // Auto-heal moved repositories (e.g. moved to Archive) and purge dead ephemeral AI worktrees.
    let healed = registry.heal(chrono::Utc::now());
    if healed.dirty {
        let _ = registry.save();
    }
    if !args.json {
        report_expired_entries(&healed.expired);
        report_repointed(&healed.repointed);
    }
    // Asked for again rather than taken from `heal`: the engine below asks the same
    // question for itself, and this is the count it will skip.
    let inactive = registry.inactive_repos();
    if !args.json {
        report_inactive_skipped(&inactive);
    }
    for (drive, paths) in inactive.by_drive() {
        for path in paths {
            let reason = format!("Its drive ({drive}) is not connected.");
            journal.decide(&path, None, None, Outcome::Skipped, &reason);
        }
    }

    // A repository `git init` created fires no Git hook and so never registered itself.
    // Picking it up here is what keeps `devp run` from reporting "No repositories
    // registered" while standing inside one. See `link::adopt_enclosing_repo`.
    let adopted = crate::commands::link::adopt_enclosing_repo(&mut registry);
    if adopted.is_some() {
        registry.save()?;
    }
    if let Some(path) = &adopted
        && !args.json
    {
        crate::commands::link::report_cwd_adoption(path);
        println!();
    }

    // Suppressed in JSON mode: the document is a contract, and a version notice printed
    // into it would corrupt the output.
    if !args.json && crate::commands::update::notify_if_outdated(&mut registry) {
        let _ = registry.save();
    }

    // Only the scheduled pass, and only when asked for. A manual `devp run` walking the
    // user's disk looking for repositories would be a surprise; the unattended pass is
    // the one place where "you never registered it" is otherwise indistinguishable from
    // "there is nothing to clean up", and the Git hook cannot close that gap — it fires
    // on commit, so a repository you cloned and never committed to stays invisible
    // forever, which is precisely the idle repository worth pruning.
    //
    // `DEV_PRUNE_NO_AUTO_SETUP` switches it off along with everything else unattended.
    // The variable means "dev-prune manages nothing on this machine by itself", and a
    // pass that walks the disk and writes rows into the registry is exactly that; it is
    // also what keeps a test suite from ever scanning the machine running it.
    if args.daemon && registry.settings.auto_discover && !setup::no_auto_setup_requested() {
        let found = crate::discovery::discover(&registry)?;
        let registered = registry.register_discovered(found.found);
        let added = registered.added;
        if added > 0 || !registered.moved.is_empty() {
            registry.save()?;
            if !args.json {
                if added > 0 {
                    output::print_info(&format!(
                        "Discovered and registered {added} new {}.",
                        output::plural(added, "repository", "repositories")
                    ));
                }
                for (old, new) in &registered.moved {
                    output::print_info(&format!(
                        "Found {} at its new location {}; its history was carried over.",
                        output::clean_path(old),
                        output::clean_path(new)
                    ));
                }
            }
        }
    }

    if registry.repo_count() == 0 {
        if args.json {
            return json::emit(&json::run_document(&[], args.dry_run));
        }
        output::print_warning(
            "No repositories registered. Run `devp init` here, or `devp init --auto` to find them.",
        );
        return Ok(());
    }

    // Validated against the registry *before* anything is analysed. A name that matches
    // nothing is a typo, and the cost of a silent typo here is the one repository the
    // user was trying to protect getting pruned — so it is an error, not a no-op.
    let except = parse_except(args.except);
    if !except.is_empty() {
        let unmatched: Vec<&String> = except
            .iter()
            .filter(|want| {
                !registry
                    .repositories
                    .keys()
                    .any(|p| is_excepted(p, std::slice::from_ref(*want)))
            })
            .collect();
        if !unmatched.is_empty() {
            anyhow::bail!(
                "`--except` names no registered repository: {}\n  \
                 Run `devp status` to see the registered names.",
                unmatched
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }

    let min_size_bytes = resolve_min_size(args, Some(&registry));
    let analysis = PruneOptions {
        idle_days: 0, // replaced per repository from the registry
        dry_run: true,
        force: args.force,
        only_dirs: None,
        adapters: filter.clone(),
        min_size_bytes,
        scan_depth: resolve_scan_depth(Some(&registry)),
        allow_manifest_rewrite: resolve_manifest_rewrite(Some(&registry)),
        command_timeout_secs: resolve_command_timeout(Some(&registry)),
        build_idle_days: resolve_build_idle_days(Some(&registry)),
        adapter_idle_days: resolve_adapter_idle_days(Some(&registry)),
        expected_volume: None, // set per repository by the registry pass
    };

    if !args.json {
        output::print_info(&format!(
            "Scanning {} registered repositories for prune candidates...",
            registry.repo_count().saturating_sub(inactive.len())
        ));
        if let Some(desc) = filter.describe() {
            output::print_info(&format!("Adapter filter: {desc}"));
        }
        if min_size_bytes > 0 {
            output::print_info(&format!(
                "Size floor: ignoring directories under {}",
                output::format_bytes(min_size_bytes)
            ));
        }
    }

    // Pre-run analysis (dry-run mode first to compute exact savings)
    //
    // Two lists come out of it, and both are reported. A repository the analysis refused
    // to examine — an unreadable `.devprune.json`, most often — used to be dropped here
    // along with every other non-candidate state, so a pass that had quietly skipped it
    // still ended on "No idle repositories or pruneable bloat directories found." and
    // exit 0. The execution loop further down knows how to report these states, but it
    // only ever sees selected candidates, so it never got the chance.
    let mut candidates: Vec<PruneResult> = Vec::new();
    let mut blocked: Vec<PruneResult> = Vec::new();
    let mut left_alone: Vec<PruneResult> = Vec::new();
    let mut missing: Vec<PruneResult> = Vec::new();
    let mut orphaned: Vec<PruneResult> = Vec::new();
    let checking = output::Waiting::start(!args.json && !args.daemon, "Checking repositories");
    let analysed = engine::prune_all_watched(&mut registry, &analysis, &|index, total, path| {
        checking.say(format!(
            "Checking repository {}/{total}: {}",
            index + 1,
            output::folder_name(path)
        ));
    });
    drop(checking);
    for result in analysed {
        // An excepted repository leaves the pass entirely — including its failures. The
        // user said not to touch it, so a broken config in there is not this run's
        // problem and must not fail an otherwise clean exit code.
        if is_excepted(&result.repo_path, &except) {
            let reason = "Left out of this pass with `--except`.";
            journal.decide(&result.repo_path, None, None, Outcome::Skipped, reason);
            continue;
        }
        journal_result(journal, &registry, &result);
        match result.status {
            PruneStatus::SkippedDryRun => candidates.push(result),
            // Git's own "not a git repository" from the activity check is the same standing
            // state as `NotARepo` below: a clone deleted and recreated by hand. Counting it
            // as blocked turned the scheduled pass red every night until someone ran
            // `devp unlink`, which nobody does because nobody watches that pass.
            PruneStatus::ActivityCheckError(ref e)
                if ActivityFailure::classify(e) == ActivityFailure::NotARepository =>
            {
                orphaned.push(result)
            }
            PruneStatus::ConfigError(_)
            | PruneStatus::LockfileError(_)
            | PruneStatus::ActivityCheckError(_)
            | PruneStatus::DeleteError(_) => blocked.push(result),
            // Reported, never failed on: the link is permanent and deliberate, and a
            // "failure" here made every scheduled pass over the repo exit 1 forever.
            // A refused declaration joins it for the same reason — it is a standing
            // state of the repository's own config, not something this pass did wrong.
            // So does a vendored checkout inside a bloat directory: the nested repo
            // stays until somebody moves it, and it used to be a `DeleteError` that
            // kept every scheduled pass red.
            PruneStatus::SkippedSymlink(_)
            | PruneStatus::SkippedDeclaration(_)
            | PruneStatus::SkippedNestedRepo(_)
            | PruneStatus::SkippedDrive(_) => left_alone.push(result),
            // Same reasoning: a deleted clone stays deleted, and failing on it would
            // keep every scheduled pass red until the entry is unlinked.
            PruneStatus::PathMissing => missing.push(result),
            // The directory is still there but its `.git` is not — a standing state of
            // the registry, exactly as permanent as a missing path, and it kept every
            // scheduled pass red the same way back when it counted as blocked.
            PruneStatus::NotARepo => orphaned.push(result),
            _ => {}
        }
    }

    if !args.json && !except.is_empty() {
        output::print_info(&format!("Leaving alone: {}", except.join(", ")));
    }

    if args.daemon {
        let before = candidates.len();
        candidates.retain(|c| {
            // An unreadable config drops the candidate. The engine already refuses such a
            // repository outright, so this cannot fire today; if that ever changes, the
            // unattended pass must not be the code path that guesses.
            let (keep, reason) =
                match crate::config::PerRepoConfig::load_with_diagnostics(&c.repo_path) {
                    Ok(Some(cfg)) => (
                        !cfg.disable_daemon,
                        "Its .devprune.json sets `disable_daemon`.",
                    ),
                    Ok(None) => (true, ""),
                    Err(_) => (false, "Its .devprune.json could not be read."),
                };
            if !keep {
                journal.decide(
                    &c.repo_path,
                    Some(&c.bloat_dir),
                    Some(&c.adapter_name),
                    Outcome::Skipped,
                    reason,
                );
            }
            keep
        });
        let skipped = before - candidates.len();
        if skipped > 0 && !args.json {
            output::print_info(&format!(
                "Skipped {skipped} bloat directories in repositories that set `disable_daemon`."
            ));
        }
    }

    // A repository the engine returned nothing for still gets a line: "why was this one
    // not pruned" has to have an answer for every registered repository.
    let silent: Vec<std::path::PathBuf> = registry
        .repositories
        .keys()
        .filter(|path| !journal.mentions(path))
        .cloned()
        .collect();
    for path in silent {
        let reason = if min_size_bytes > 0 {
            format!(
                "No dependency directory to prune: none found, or each is under the {} floor.",
                output::format_bytes(min_size_bytes)
            )
        } else {
            "No dependency directory to prune.".to_string()
        };
        journal.decide(&path, None, None, Outcome::Skipped, &reason);
    }
    journal.save();

    // A dry run stops here in both output modes: sizes are known, nothing was verified.
    if args.dry_run {
        // An empty list renders as nothing in both output modes, so switching the
        // setting off is one branch here rather than a guard at every report site.
        let recommendations = if registry.settings.recommendations {
            // A second walk of every repository, at its scan depth. Measured at 25 seconds of
            // nothing on screen with 160 repositories and three of 120,000 files.
            output::while_waiting(
                !args.json && !args.daemon,
                format!(
                    "Looking for adapters that are switched off in {} repositories",
                    registry.repo_count()
                ),
                || opt_in_recommendations(&registry, &except),
            )
        } else {
            Vec::new()
        };
        let trim = cache_trim_step(args, &registry);
        if args.json {
            let mut doc = json::run_document(
                &[candidates, blocked, left_alone, missing, orphaned].concat(),
                true,
            );
            json::attach_recommendations(&mut doc, &recommendations);
            if let Some(t) = &trim {
                json::attach_cache_trim(&mut doc, t);
            }
            json::emit(&doc)?;
            return Ok(());
        }
        if candidates.is_empty()
            && blocked.is_empty()
            && left_alone.is_empty()
            && missing.is_empty()
            && orphaned.is_empty()
        {
            output::print_info(i18n::t("run.nothing"));
            // The one moment this hint matters most: a machine full of Rust or Unity
            // reads "nothing found" precisely because the adapter that would find it
            // is off.
            report_recommendations(&recommendations);
            report_cache_trim(trim.as_ref());
            return Ok(());
        }
        if !candidates.is_empty() {
            report_candidates(&candidates);
        }
        let total: u64 = candidates.iter().map(|c| c.size_freed).sum();
        output::print_header(i18n::t("run.summary.dry"));
        output::print_info(&i18n::tf(
            "run.would_free",
            &[
                ("size", &output::format_bytes(total)),
                ("count", &candidates.len().to_string()),
            ],
        ));
        // Reported, but not an error: a dry run's job is to say what it found, and it
        // found this too.
        report_blocked(&blocked);
        report_left_alone(&left_alone);
        report_missing(&missing);
        report_orphaned(&orphaned);
        report_recommendations(&recommendations);
        report_cache_trim(trim.as_ref());
        return Ok(());
    }

    if candidates.is_empty() {
        // Nothing was pruned and the registry is already saved, so the cache step has no
        // ordering to respect here.
        let trim = cache_trim_step(args, &registry);
        if args.json {
            let mut doc = json::run_document(
                &[blocked.clone(), left_alone, missing, orphaned].concat(),
                false,
            );
            if let Some(t) = &trim {
                json::attach_cache_trim(&mut doc, t);
            }
            json::emit(&doc)?;
            return fail_if_blocked(&blocked);
        }
        if blocked.is_empty() && left_alone.is_empty() && missing.is_empty() && orphaned.is_empty()
        {
            output::print_info(i18n::t("run.nothing"));
            report_cache_trim(trim.as_ref());
            crate::commands::update::maybe_auto_update(&registry);
            return Ok(());
        }
        output::print_info(i18n::t("run.nothing.bloat"));
        report_blocked(&blocked);
        report_left_alone(&left_alone);
        report_missing(&missing);
        report_orphaned(&orphaned);
        report_cache_trim(trim.as_ref());
        offer_ownership(args, &registry, &blocked);
        crate::commands::update::maybe_auto_update(&registry);
        return fail_if_blocked(&blocked);
    }

    let total_reclaimable: u64 = candidates.iter().map(|c| c.size_freed).sum();

    if !args.json {
        report_binaries(&candidates, !args.daemon);
        report_candidates(&candidates);
        output::print_info(&i18n::tf(
            "run.reclaimable",
            &[("size", &output::format_bytes_styled(total_reclaimable))],
        ));
        report_blocked(&blocked);
        report_left_alone(&left_alone);
        report_missing(&missing);
        report_orphaned(&orphaned);
    }

    // Determine target candidates to prune (either interactive TUI selection or all).
    // `--json` short-circuits both: it was already required to carry `--yes`.
    let target_candidates: Vec<PruneResult> = if args.json
        || args.yes
        || !registry.settings.require_confirmation
    {
        candidates
    } else if tui::full_screen_is_usable() {
        eprintln!();
        eprintln!(
            "  Loading interactive selector... (↑↓ navigate, Space toggle, Enter confirm, q cancel)"
        );
        eprintln!();
        let selected = tui::selection_view::select_candidates_tui(&candidates)?;
        if selected.is_empty() {
            output::print_info("Prune pass cancelled by user (0 candidates selected).");
            return Ok(());
        }
        selected
    } else {
        // Reaching here means stdout is piped or `DEV_PRUNE_NO_TUI` is set. If stdin
        // is gone too, there is nobody to answer: the read hits EOF at once, and the
        // old code then reported "aborted by user" about a user who was never asked.
        // Failing with the fix beats that.
        if !io::stdin().is_terminal() {
            anyhow::bail!(
                "Deleting {} directories ({}) needs confirmation, and there is no \
                 terminal to ask on. Re-run with `--yes` to confirm, or `--dry-run` \
                 to only analyse.",
                candidates.len(),
                output::format_bytes(total_reclaimable)
            );
        }
        println!();
        output::print_warning("CAUTION: Deleting bloat directories cannot be undone directly.");
        output::print_info(
            "Note: You can re-install missing dependencies anytime using `dev-prune restore`.",
        );
        // The question goes to stderr: stdout can be a pipe here, and a prompt written
        // into a pipe is invisible on the terminal, so the command just appears to hang.
        eprint!(
            "Proceed with deletion of {} directories ({})? [y/N]: ",
            candidates.len(),
            output::format_bytes(total_reclaimable)
        );
        io::stderr().flush()?;

        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        let trimmed = input.trim().to_lowercase();
        if trimmed != "y" && trimmed != "yes" {
            output::print_info("Prune pass aborted by user.");
            return Ok(());
        }
        candidates
    };

    if !args.json {
        let selected_total_bytes: u64 = target_candidates.iter().map(|c| c.size_freed).sum();
        output::print_header(&i18n::tf(
            "run.header.deleting",
            &[
                ("repos", &target_candidates.len().to_string()),
                ("size", &output::format_bytes(selected_total_bytes)),
            ],
        ));
    }

    // Execute deletion ONLY on the selected bloat directories.
    //
    // The selector works per bloat directory, so group the selection by repo and pass
    // the chosen directory names down — pruning the whole repo would delete dirs the
    // user explicitly unticked.
    let mut selection: Vec<(std::path::PathBuf, Vec<String>)> = Vec::new();
    for candidate in &target_candidates {
        match selection
            .iter_mut()
            .find(|(p, _)| *p == candidate.repo_path)
        {
            Some((_, dirs)) => dirs.push(candidate.bloat_dir.clone()),
            None => selection.push((
                candidate.repo_path.clone(),
                vec![candidate.bloat_dir.clone()],
            )),
        }
    }

    // Seeded with what the analysis pass could not get past. Those repositories belong in
    // the document and in the exit code exactly as much as a failure from the loop below.
    // Left-alone directories ride along for the document only — they are not errors.
    let mut error_count = blocked.len();
    let mut all_results: Vec<PruneResult> = blocked;
    all_results.extend(left_alone);
    all_results.extend(missing);
    all_results.extend(orphaned);
    let mut total_freed: u64 = 0;
    let mut pruned_count = 0;
    let mut pruned_dirs: Vec<crate::config::PrunedDir> = Vec::new();
    // One timestamp identifies the whole pass, so every incremental save below
    // supersedes the previous one instead of counting as its own pass.
    let pass_at = chrono::Utc::now();
    let trigger = crate::history::Trigger::for_run(args.daemon);

    for (index, (repo_path, dirs)) in selection.iter().enumerate() {
        let recorded_before = pruned_dirs.len();
        // The idle check runs again here, not just at analysis: the selector can sit
        // open for hours, and a repository someone started working in between analysis
        // and Enter must not be pruned on the strength of a stale answer. Only
        // `--ignore-idle` skips it, exactly as it skipped the first check.
        let idle_days = registry
            .repositories
            .get(repo_path)
            .and_then(|e| e.override_idle_days)
            .unwrap_or(registry.settings.idle_days);
        let working = output::Waiting::start(
            !args.json && !args.daemon,
            format!(
                "Verifying and pruning {} ({}/{})",
                output::folder_name(repo_path),
                index + 1,
                selection.len()
            ),
        );
        let single_results = engine::prune_repo_with(
            repo_path,
            &PruneOptions {
                idle_days,
                dry_run: false,
                force: args.force,
                only_dirs: Some(dirs.clone()),
                adapters: filter.clone(),
                min_size_bytes: 0,
                scan_depth: analysis.scan_depth,
                allow_manifest_rewrite: analysis.allow_manifest_rewrite,
                command_timeout_secs: analysis.command_timeout_secs,
                build_idle_days: analysis.build_idle_days,
                adapter_idle_days: analysis.adapter_idle_days.clone(),
                // Checked here as well as at analysis: the selector can sit open while a
                // disk is swapped, and this is the call that deletes.
                expected_volume: registry
                    .repositories
                    .get(repo_path)
                    .and_then(|e| e.volume_id.clone()),
            },
        );
        // A selected directory the engine no longer reports at all.
        if single_results.iter().all(|r| r.bloat_dir != "-") {
            for dir in dirs {
                if !single_results.iter().any(|r| r.bloat_dir == *dir) {
                    let reason = "It was gone, or no longer qualified, when its turn came.";
                    journal.decide(repo_path, Some(dir), None, Outcome::Skipped, reason);
                }
            }
        }
        drop(working);
        for result in single_results {
            journal_result(journal, &registry, &result);
            if matches!(result.status, PruneStatus::Pruned) {
                journal.freed(result.size_freed);
            }
            match &result.status {
                PruneStatus::Pruned => {
                    total_freed += result.size_freed;
                    pruned_count += 1;
                    registry.mark_pruned(&result.repo_path, result.size_freed);
                    pruned_dirs.push(crate::config::PrunedDir {
                        repo_path: result.repo_path.clone(),
                        bloat_dir: result.bloat_dir.clone(),
                        adapter: result.adapter_name.clone(),
                        size_freed: result.size_freed,
                        runtime: result.runtime.clone(),
                    });
                    if !args.json {
                        output::print_success(&format!(
                            "{} → {} ({}) — {}{}",
                            output::clean_path(&result.repo_path),
                            result.bloat_dir,
                            output::format_bytes(result.size_freed),
                            result.adapter_name,
                            output::shared_note(result.shared_bytes, &result.adapter_name)
                        ));
                    }
                }
                PruneStatus::LockfileError(e) => {
                    error_count += 1;
                    if !args.json {
                        report_lockfile_failure(&result, e);
                    }
                }
                PruneStatus::ActivityCheckError(e) => {
                    error_count += 1;
                    if !args.json {
                        output::print_error(&format!(
                            "{} skipped — its activity could not be determined:\n    {}",
                            output::clean_path(&result.repo_path),
                            e.trim()
                        ));
                    }
                }
                PruneStatus::DeleteError(e) => {
                    error_count += 1;
                    // A non-zero size_freed on a delete error means the delete got
                    // half-way: the directory is corrupt, not intact. Record it so
                    // `devp restore --last-run` knows to rebuild it — while the error
                    // above still fails the pass.
                    if result.size_freed > 0 {
                        pruned_dirs.push(crate::config::PrunedDir {
                            repo_path: result.repo_path.clone(),
                            bloat_dir: result.bloat_dir.clone(),
                            adapter: result.adapter_name.clone(),
                            size_freed: result.size_freed,
                            runtime: result.runtime.clone(),
                        });
                    }
                    if !args.json {
                        output::print_error(&format!(
                            "{} → delete failed: {}",
                            output::clean_path(&result.repo_path),
                            e,
                        ));
                    }
                }
                PruneStatus::ConfigError(e) => {
                    error_count += 1;
                    if !args.json {
                        let clean_p = output::clean_path(&result.repo_path);
                        output::print_error(&format!(
                            "{clean_p} skipped — its .devprune.json could not be read:\n    {}",
                            e.trim()
                        ));
                        output::print_info(&format!(
                            "  Fix command:       devp config project {clean_p} --update"
                        ));
                    }
                }
                // The repo saw activity between analysis and execution — the re-check
                // above caught it. A protective skip, not a failure.
                PruneStatus::SkippedActive if !args.json => {
                    output::print_info(&format!(
                        "{} became active since the analysis — left alone. \
                         Use `--ignore-idle` to prune it anyway.",
                        output::clean_path(&result.repo_path)
                    ));
                }
                // Already in `all_results`: the analysis pass reports every refused
                // declaration, and the execution pass re-emits them even under its
                // `only` selection (deliberately, so a refusal is never silent).
                // Keeping this copy too listed the same refusal twice in `--json`.
                PruneStatus::SkippedDeclaration(_) => continue,
                // A window hold is a standing state, not something this pass did: the
                // analysis partition already drops it (exactly as it drops
                // `SkippedActive`), and keeping this execution-pass copy would put it
                // in `--json` only for repositories that also had a candidate.
                // `--explain`, `status` and `doctor` are where the window is named.
                PruneStatus::SkippedAdapterWindow(_) => continue,
                // The drive was swapped after the analysis. Not an error: nothing was
                // touched, and the line already names the repository.
                PruneStatus::SkippedDrive(e) if !args.json => output::print_warning(e.trim()),
                _ => {}
            }
            all_results.push(result);
        }

        // Persisted after every repository, not once at the end. A pass killed
        // half-way through used to leave the registry describing the *previous*
        // pass, so `devp restore --last-run` offered to reinstall directories that
        // were never deleted and said nothing about the ones that were. A save
        // failure here is silent — the final save below reports it.
        if pruned_dirs.len() > recorded_before {
            registry.record_prune_progress(pass_at, pruned_dirs.clone());
            crate::history::record(pass_at, trigger, &pruned_dirs);
            let _ = registry.save();
        }
        journal.save();
    }

    crate::history::record(pass_at, trigger, &pruned_dirs);
    registry.record_prune_progress(pass_at, pruned_dirs);
    // The save result is checked *after* the JSON document is out. The deletions have
    // already happened, and a registry that cannot be written must not swallow the
    // only machine-readable record of what this pass deleted.
    let saved = registry.save();

    // After the save, never before it: crediting the freed bytes loads the registry from
    // disk, adds to it and saves, so a copy saved after that would erase the credit. It
    // is also after every deletion the pass made, so a pass that failed half-way has
    // already recorded what it did before any cache is touched.
    let trim = if saved.is_ok() {
        cache_trim_step(args, &registry)
    } else {
        None
    };

    if args.json {
        let mut doc = json::run_document(&all_results, false);
        if let Some(t) = &trim {
            json::attach_cache_trim(&mut doc, t);
        }
        json::emit(&doc)?;
        saved?;
        // The document already carries `summary.errors`; a non-zero exit keeps the
        // shell contract identical in both output modes.
        if error_count > 0 {
            anyhow::bail!("{error_count} repositories could not be pruned.");
        }
        return Ok(());
    }
    saved?;

    output::print_header(i18n::t("run.summary"));
    output::print_success(&i18n::tf(
        "run.freed",
        &[
            ("size", &output::format_bytes_styled(total_freed)),
            ("count", &pruned_count.to_string()),
        ],
    ));
    report_cache_trim(trim.as_ref());
    offer_ownership(args, &registry, &all_results);

    // After the pass, never before it: an upgrade mid-run would swap the binary out
    // from under the work the user actually asked for. Running it before the error bail
    // ensures workspace errors do not prevent the tool itself from receiving bug fixes.
    crate::commands::update::maybe_auto_update(&registry);

    if error_count > 0 {
        output::print_warning(&i18n::tf(
            "run.not_pruned",
            &[("count", &error_count.to_string())],
        ));

        // Only when a lockfile was actually the problem. `error_count` also counts
        // unreadable configs and failed deletions, and a lecture about lockfiles in front
        // of a JSON syntax error sends the user to the wrong file.
        if all_results
            .iter()
            .any(|r| matches!(r.status, PruneStatus::LockfileError(_)))
        {
            // Lockfile enforcement is not overridable — `--ignore-idle` only bypasses the idle
            // check. Without a lockfile a deleted dependency tree cannot be rebuilt, so
            // point at the fix instead of offering an override that does not exist.
            output::print_info(
                "Lockfile verification cannot be bypassed: without a lockfile the deleted \
                 dependencies could not be reinstalled. Run the fix command shown above for \
                 each repo, then re-run `devp run`.",
            );
        }
        // Exit non-zero so a scheduled or scripted run surfaces the failure.
        anyhow::bail!("{error_count} repositories could not be pruned.");
    }

    crate::commands::star::suggest_after_freeing(
        total_freed,
        registry.settings.recommendations,
        invocation(args),
    );

    Ok(())
}

/// Why a repository's activity could not be read, when the reason is one that every
/// affected repository shares.
///
/// Git prints its "dubious ownership" refusal as twelve lines, ten of which are word for
/// word identical for every repository it refuses — the same explanation, the same two
/// account identifiers, the same `git config` invitation. On a machine where one Windows
/// reinstall left twenty-one repositories with a stale owner, printing that per
/// repository buries the only line that differs (the path) in two hundred that do not.
/// One cause with one fix should read as one paragraph, however many repositories it
/// covers.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum ActivityFailure {
    /// Git refuses the working tree because it is owned by another account.
    UntrustedOwner,
    /// The registered path is no longer a working tree.
    NotARepository,
    /// Anything else: reported individually, with git's own words.
    Individual,
}

impl ActivityFailure {
    /// Classify one activity-check failure from Git's own stderr.
    ///
    /// Deliberately a substring match on Git's wording rather than a parse. The
    /// alternative is asking Git a second question per repository, and the cost of a
    /// wrong guess here is a message that reads slightly less well — never a wrong
    /// deletion, because a repository in this list is one nothing was done to.
    fn classify(message: &str) -> Self {
        let lower = message.to_lowercase();
        if lower.contains(constants::GIT_DUBIOUS_OWNERSHIP) {
            Self::UntrustedOwner
        } else if lower.contains(constants::GIT_NOT_A_REPOSITORY) {
            Self::NotARepository
        } else {
            Self::Individual
        }
    }
}

/// How many paths a grouped cause lists before it stops and says how many are left.
///
/// Eight is enough to recognise a pattern — one directory tree, one old drive — without
/// the list becoming the thing that has to be scrolled past.
const GROUPED_PATHS_SHOWN: usize = 8;

/// The one y/N for repositories this pass could not date because of their owner. The gate
/// that keeps it away from unattended and `--yes` passes lives with the writer, in `trust`.
fn offer_ownership(args: &RunArgs<'_>, registry: &Registry, results: &[PruneResult]) {
    use crate::commands::trust;
    trust::offer_ownership_fix(registry, &trust::refused_in(results), invocation(args));
}

fn invocation(args: &RunArgs<'_>) -> crate::commands::trust::Invocation {
    crate::commands::trust::Invocation {
        json: args.json,
        daemon: args.daemon,
        yes: args.yes,
        dry_run: args.dry_run,
    }
}

/// Report the repositories the analysis pass could not get past, with the fix for each.
///
/// Silent for an empty list, so callers do not have to guard it.
fn report_blocked(blocked: &[PruneResult]) {
    if blocked.is_empty() {
        return;
    }
    output::print_header(&i18n::tf(
        "run.header.blocked",
        &[("count", &blocked.len().to_string())],
    ));

    let grouped = |failure: ActivityFailure| -> Vec<&PruneResult> {
        blocked
            .iter()
            .filter(|r| match &r.status {
                PruneStatus::ActivityCheckError(e) => ActivityFailure::classify(e) == failure,
                _ => false,
            })
            .collect()
    };

    let untrusted = grouped(ActivityFailure::UntrustedOwner);
    if !untrusted.is_empty() {
        let n = untrusted.len();
        output::print_error(&format!("{}.", crate::commands::trust::refusal_headline(n)));
        list_paths(&untrusted);
        output::print_wrapped("    ", "Nothing is wrong with the repositories themselves.");
        output::print_wrapped(
            "    ",
            "dev-prune dates a repository by its last commit, so one Git will not open \
             has no known age — and nothing is ever deleted from a repository whose age is \
             unknown.",
        );
        output::print_info(&format!(
            "  Fix all {n} at once:  devp trust --fix-ownership"
        ));
    }

    let orphaned = grouped(ActivityFailure::NotARepository);
    if !orphaned.is_empty() {
        if !untrusted.is_empty() {
            println!();
        }
        let n = orphaned.len();
        output::print_error(&format!(
            "{n} registered {} not {} git {} any more.",
            output::plural(n, "path is", "paths are"),
            output::plural(n, "a", ""),
            output::plural(n, "repository", "repositories")
        ));
        list_paths(&orphaned);
        output::print_wrapped(
            "    ",
            "The directory is still there; its `.git` is not — a clone deleted and \
             recreated by hand, or a worktree `git worktree prune` has since removed. The \
             registry entry outlived what it pointed at.",
        );
        // Not `--missing`: that clears entries whose *directory* has gone, and these
        // directories are still on disk. Naming the wrong repair here would have the
        // user run a command that reports it removed nothing.
        output::print_info(&format!(
            "  Drop {} from the registry:  devp unlink <path>",
            output::plural(n, "it", "them")
        ));
        // Unlink is not the only sane answer: the directory may hold files worth
        // keeping. `git init` on an existing directory touches no working files, so
        // offering it costs nothing and saves the user working out that it is safe.
        output::print_info(&format!(
            "  Or keep {} tracked:  git init <path> makes it a repository again",
            output::plural(n, "it", "them")
        ));
    }

    for result in blocked {
        let clean_p = output::clean_path(&result.repo_path);
        match &result.status {
            PruneStatus::ConfigError(e) => {
                output::print_error(&format!(
                    "{clean_p} skipped — its .devprune.json could not be read:
    {}",
                    e.trim()
                ));
                output::print_info(&format!(
                    "  Fix command:       devp config project {clean_p} --update"
                ));
            }
            PruneStatus::LockfileError(e) => report_lockfile_failure(result, e),
            PruneStatus::ActivityCheckError(e)
                if ActivityFailure::classify(e) == ActivityFailure::Individual =>
            {
                output::print_error(&format!(
                    "{clean_p} skipped — its activity could not be determined:
    {}",
                    output::condense_tool_output(e, 4)
                ));
            }
            PruneStatus::DeleteError(e) => {
                output::print_error(&format!("{clean_p} → delete failed: {e}"));
            }
            // Everything else was covered by one of the grouped causes above.
            _ => {}
        }
    }
}

/// Print the paths of one grouped cause, indented, stopping at [`GROUPED_PATHS_SHOWN`].
///
/// `--json` is named as the way to see the rest rather than a `--verbose` flag, because
/// it already lists every result and is the output a script would be reading anyway.
fn list_paths(results: &[&PruneResult]) {
    for result in results.iter().take(GROUPED_PATHS_SHOWN) {
        println!("    {}", output::styled_path(&result.repo_path));
    }
    if let Some(rest) = results
        .len()
        .checked_sub(GROUPED_PATHS_SHOWN)
        .filter(|n| *n > 0)
    {
        output::print_dimmed(&format!(
            "    … and {rest} more — `devp run --dry-run --json` lists every one."
        ));
    }
}

/// Report directories that were deliberately left alone: symlinks, declarations that
/// did not pass their checks, and directories holding a nested git repository.
///
/// Informational only, never part of the exit code. The storage a link points at is not
/// this repository's to delete; a declaration dev-prune refuses is a standing fact about
/// the repository's own config. Both are permanent until somebody changes something, and
/// failing on either would turn every scheduled pass over such a repo red forever.
fn report_left_alone(left_alone: &[PruneResult]) {
    for result in left_alone {
        // The drive line already leads with the repository, so it is printed as it is.
        if let PruneStatus::SkippedDrive(e) = &result.status {
            output::print_warning(e.trim());
        } else if let PruneStatus::SkippedSymlink(e)
        | PruneStatus::SkippedDeclaration(e)
        | PruneStatus::SkippedNestedRepo(e) = &result.status
        {
            output::print_warning(&format!(
                "{} → {}",
                output::clean_path(&result.repo_path),
                e.trim()
            ));
        }
    }
}

/// Report registered paths that no longer exist on disk.
///
/// Informational only, never part of the exit code: the clone is already gone, the state
/// does not fix itself, and failing on it would keep every scheduled pass red until the
/// user notices. The fix is one command, so name it.
fn report_missing(missing: &[PruneResult]) {
    if missing.is_empty() {
        return;
    }
    println!();
    let n = missing.len();
    output::print_warning(&format!(
        "{n} registered {} no longer {} on disk.",
        output::plural(n, "path", "paths"),
        output::plural(n, "exists", "exist")
    ));
    // One line per path was fine for the one or two a person deletes by hand. It stopped
    // being fine the first time a tool that clones into a temporary directory registered
    // thirty of them: the report ended in thirty near-identical lines carrying one
    // instruction, repeated thirty times.
    for result in missing.iter().take(GROUPED_PATHS_SHOWN) {
        println!("    {}", output::styled_path(&result.repo_path));
    }
    if let Some(rest) = missing
        .len()
        .checked_sub(GROUPED_PATHS_SHOWN)
        .filter(|n| *n > 0)
    {
        output::print_dimmed(&format!(
            "    … and {rest} more — `devp run --dry-run --json` lists every one."
        ));
    }
    output::print_info(&format!(
        "  Clear {} from the registry:  devp unlink --missing",
        output::plural(n, "it", "them all")
    ));
}

/// Report registered paths that still exist but no longer hold a git repository.
///
/// Informational only, never part of the exit code — same reasoning as
/// [`report_missing`]: the state does not fix itself, and while it counted as blocked
/// it kept every scheduled pass red until the user noticed. The hint is deliberately
/// different, though: `devp unlink --missing` clears entries whose *directory* has
/// gone, and these directories are still on disk — naming it here would have the user
/// run a command that reports it removed nothing.
fn report_orphaned(orphaned: &[PruneResult]) {
    if orphaned.is_empty() {
        return;
    }
    println!();
    let n = orphaned.len();
    output::print_warning(&format!(
        "{n} registered {} not {} git {} any more.",
        output::plural(n, "path is", "paths are"),
        output::plural(n, "a", ""),
        output::plural(n, "repository", "repositories")
    ));
    for result in orphaned.iter().take(GROUPED_PATHS_SHOWN) {
        println!("    {}", output::styled_path(&result.repo_path));
    }
    if let Some(rest) = orphaned
        .len()
        .checked_sub(GROUPED_PATHS_SHOWN)
        .filter(|n| *n > 0)
    {
        output::print_dimmed(&format!(
            "    … and {rest} more — `devp run --dry-run --json` lists every one."
        ));
    }
    output::print_info(&format!(
        "  Drop {} from the registry:  devp unlink <path>",
        output::plural(n, "it", "them")
    ));
    // Same reasoning as the dry-run report: `git init` on an existing directory is
    // non-destructive, and it is the repair for the user who wants the entry kept.
    output::print_info(&format!(
        "  Or keep {} tracked:  git init <path> makes it a repository again",
        output::plural(n, "it", "them")
    ));
}

/// Count, per dormant opt-in adapter, the registered repositories that use it.
///
/// A disabled opt-in adapter never reaches the engine, so the pass above cannot have
/// produced a row for it; this is a second, read-only walk asking the one question that
/// pass could not. It skips exactly what the pass skips (disabled entries, missing
/// paths, the `--except` list, `ignore.devprune.json`, a per-repo `ignore`) and resolves
/// depth the same way, so a repository the user has opted out never generates a nag.
pub(crate) fn opt_in_recommendations(
    registry: &Registry,
    except: &[String],
) -> Vec<(String, usize)> {
    let mut counts: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    // A path on another disk's letter can exist and be a different project; a repository
    // on a drive that is not connected is not examined at all.
    let inactive = registry.inactive_repos();
    for (path, entry) in &registry.repositories {
        if !entry.enabled
            || inactive.contains(path)
            || !path.exists()
            || is_excepted(path, except)
            || path.join(constants::DEVPRUNE_IGNORE_FILE).exists()
        {
            continue;
        }
        let per_repo = match crate::config::PerRepoConfig::load_with_diagnostics(path) {
            Ok(cfg) => cfg,
            // The pass refuses an unreadable config; a hint must not read past it.
            Err(_) => continue,
        };
        if per_repo.as_ref().is_some_and(|c| c.ignore) {
            continue;
        }
        let depth = crate::workspace::clamp_depth(
            per_repo
                .as_ref()
                .and_then(|c| c.scan_depth)
                .unwrap_or(registry.settings.scan_depth),
        );
        let mut here: std::collections::BTreeSet<&'static str> = std::collections::BTreeSet::new();
        for project in crate::workspace::discover_dormant_opt_in_to_depth(path, depth) {
            for adapter in &project.adapters {
                here.insert(adapter.name());
            }
        }
        for name in here {
            *counts.entry(name).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .map(|(name, n)| (name.to_string(), n))
        .collect()
}

/// Close the dry-run report with what being switched off is hiding.
///
/// One line per adapter with the exact command, because the alternative is a user whose
/// dry run says "nothing found" on a disk full of `target/` directories and no clue
/// that a single setting is why.
fn report_recommendations(recommendations: &[(String, usize)]) {
    if recommendations.is_empty() {
        return;
    }
    println!();
    output::print_header("Detected, but switched off");
    for (adapter, repos) in recommendations {
        output::print_info(&format!(
            "  {adapter}: {repos} {}. Enable with:  devp config set enable_{adapter} true",
            output::plural(*repos, "repository", "repositories")
        ));
    }
    output::print_wrapped(
        "  ",
        "These adapters claim build trees, which come back by recompiling rather than \
         re-downloading, so they ship disabled until you opt in. `devp config` shows \
         the same switches in a full-screen picker.",
    );
}

/// Turn a non-empty blocked list into the process's failure exit.
///
/// A pass that skipped a repository the user asked it to handle has not succeeded, and a
/// scheduled or scripted run has to be able to see that.
/// The cache size limit step that closes a whole-registry pass, or `None` when
/// `cache_auto_trim` is off (in which case nothing is measured).
///
/// It runs in the scheduled pass and in `devp run`. A dry run only previews it. So does a
/// manual run nobody has confirmed: `--yes`, `--json`, the scheduled pass or
/// `require_confirmation false` are the ways this tool already treats a run as pre-approved,
/// and the prompt a person answers names repositories, not caches. A cache that will not
/// clear is a line in the result and never an error here, so it cannot fail the pass.
fn cache_trim_step(args: &RunArgs<'_>, registry: &Registry) -> Option<caches::TrimResult> {
    let approved = args.json || args.yes || args.daemon || !registry.settings.require_confirmation;
    caches::trim_caches(
        args.dry_run || !approved,
        !args.dry_run && !approved,
        !args.json,
    )
}

fn report_cache_trim(trim: Option<&caches::TrimResult>) {
    if let Some(t) = trim {
        caches::print_trim(t);
    }
}

fn fail_if_blocked(blocked: &[PruneResult]) -> Result<()> {
    if blocked.is_empty() {
        return Ok(());
    }
    anyhow::bail!("{} repositories could not be examined.", blocked.len());
}

/// Report which ecosystem binaries the pass will need and whether they are present.
fn report_binaries(candidates: &[PruneResult], show_progress: bool) {
    let adapter_names: Vec<String> = candidates.iter().map(|c| c.adapter_name.clone()).collect();
    // Every package manager is asked for its version before the first line is printed.
    let binary_statuses = output::while_waiting(
        show_progress,
        "Asking each package manager for its version",
        || adapters::scan_required_binaries(&adapter_names),
    );
    if binary_statuses.is_empty() {
        return;
    }
    output::print_header(i18n::t("run.header.binaries"));
    for b in &binary_statuses {
        if b.available {
            output::print_success(&format!(
                "  {} — available ({})",
                b.name,
                b.version.as_deref().unwrap_or("detected")
            ));
        } else {
            output::print_warning(&format!(
                "  {} — missing (lockfile fallback active)",
                b.name
            ));
        }
    }
}

fn report_candidates(candidates: &[PruneResult]) {
    output::print_header(i18n::t("run.header.candidates"));
    for candidate in candidates {
        output::print_info(&format!(
            "  • {} → {} ({}) [{}]{}",
            output::styled_path(&candidate.repo_path),
            candidate.bloat_dir,
            output::format_bytes_styled(candidate.size_freed),
            output::styled_adapter(&candidate.adapter_name),
            output::shared_note(candidate.shared_bytes, &candidate.adapter_name)
        ));
    }
}

pub(crate) fn report_lockfile_failure(result: &PruneResult, error: &str) {
    // The project directory, not the repository root: a monorepo reports
    // `backend/.venv`, and `uv lock` at the root would not fix it.
    let project = output::clean_path(result.project_dir());

    output::print_error(&format!(
        "{} → {} lockfile sync failed:\n    {}",
        project,
        result.adapter_name,
        error.trim(),
    ));
    match json::lockfile_fix_command(&result.adapter_name) {
        Some(sync_cmd) => {
            // `;` on PowerShell, `&&` on a POSIX shell — pasted, either has to work as
            // typed or the `cd` is decoration.
            #[cfg(windows)]
            let manual_cmd = format!("cd \"{project}\"; {sync_cmd}");
            #[cfg(not(windows))]
            let manual_cmd = format!("cd \"{project}\" && {sync_cmd}");
            output::print_info(&format!("  Fix command:       {manual_cmd}"));
        }
        // venv, gradle, maven and swift have no mechanical fix — saying where still
        // beats sending someone to the repository root to go looking.
        None => output::print_info(&format!("  Fix it in:         {project}")),
    }
    output::print_info(&format!(
        "  Troubleshooting:   {}",
        constants::TROUBLESHOOTING_URL
    ));
}

/// `devp run --explain` — the decision for every repository and directory, with
/// nothing done.
///
/// The prune pass keeps quiet about the states that are not its job to fix — a
/// repository still active, one opted out, a directory under the size floor — which is
/// exactly what someone staring at "no candidates found" needs to hear about. This mode
/// runs the same analysis and reports every verdict instead of only the actionable
/// ones. Read-only by construction: the engine runs in dry-run mode, and the size floor
/// is applied here in the report rather than in the engine, so a too-small directory is
/// named as too small instead of silently missing.
fn run_explain(args: &RunArgs<'_>, filter: &AdapterFilter) -> Result<()> {
    output::print_header(i18n::t("run.header.reasons"));
    if let Some(desc) = filter.describe() {
        output::print_info(&format!("Adapter filter: {desc}"));
    }

    if let Some(target_str) = args.target_path {
        let raw = Path::new(target_str);
        let path = if raw.exists() {
            raw.canonicalize().unwrap_or_else(|_| raw.to_path_buf())
        } else {
            raw.to_path_buf()
        };
        if !crate::scanner::is_git_repo(&path) {
            anyhow::bail!(
                "{} is not a Git repository — dev-prune only prunes Git repos.",
                output::clean_path(&path)
            );
        }
        let registry = Registry::load().ok();
        let idle_days = registry
            .as_ref()
            .map(|r| {
                r.repositories
                    .get(&path)
                    .and_then(|e| e.override_idle_days)
                    .unwrap_or(r.settings.idle_days)
            })
            .unwrap_or(constants::DEFAULT_IDLE_DAYS);
        let floor = resolve_min_size(args, registry.as_ref());
        let results = output::while_waiting(
            !args.json && !args.daemon,
            "Checking what can be deleted",
            || {
                engine::prune_repo_with(
                    &path,
                    &PruneOptions {
                        idle_days,
                        dry_run: true,
                        force: args.force,
                        only_dirs: None,
                        adapters: filter.clone(),
                        min_size_bytes: 0,
                        scan_depth: resolve_scan_depth(registry.as_ref()),
                        allow_manifest_rewrite: resolve_manifest_rewrite(registry.as_ref()),
                        command_timeout_secs: resolve_command_timeout(registry.as_ref()),
                        build_idle_days: resolve_build_idle_days(registry.as_ref()),
                        adapter_idle_days: resolve_adapter_idle_days(registry.as_ref()),
                        expected_volume: None, // a dry-run explanation deletes nothing
                    },
                )
            },
        );
        let refs: Vec<&PruneResult> = results.iter().collect();
        explain_repo(&path, &refs, floor, idle_days);
        print_explain_footer();
        return Ok(());
    }

    let mut registry = Registry::load()?;
    if registry.repo_count() == 0 {
        output::print_warning("No repositories registered. Run `dev-prune init` first.");
        return Ok(());
    }

    let except = parse_except(args.except);
    let global_floor = resolve_min_size(args, Some(&registry));
    let analysis = PruneOptions {
        idle_days: 0, // replaced per repository from the registry
        dry_run: true,
        force: args.force,
        only_dirs: None,
        adapters: filter.clone(),
        min_size_bytes: 0,
        scan_depth: resolve_scan_depth(Some(&registry)),
        allow_manifest_rewrite: resolve_manifest_rewrite(Some(&registry)),
        command_timeout_secs: resolve_command_timeout(Some(&registry)),
        build_idle_days: resolve_build_idle_days(Some(&registry)),
        adapter_idle_days: resolve_adapter_idle_days(Some(&registry)),
        expected_volume: None, // set per repository by the registry pass
    };
    // Names the repository in hand, so one with 100,000 files reads as slow rather than stuck.
    let checking = output::Waiting::start(
        !args.json && !args.daemon,
        format!("Checking {} repositories", registry.repo_count()),
    );
    let results = engine::prune_all_watched(&mut registry, &analysis, &|index, total, path| {
        checking.say(format!(
            "Checking repository {}/{total}: {}",
            index + 1,
            output::folder_name(path)
        ));
    });
    drop(checking);

    let mut by_repo: std::collections::HashMap<&Path, Vec<&PruneResult>> =
        std::collections::HashMap::new();
    for r in &results {
        by_repo.entry(r.repo_path.as_path()).or_default().push(r);
    }

    let inactive = registry.inactive_repos();
    let mut repos: Vec<&std::path::PathBuf> = registry.repositories.keys().collect();
    repos.sort();
    for path in repos {
        if let Some(drive) = inactive.drive_of(path) {
            println!();
            output::print_info(&output::clean_path(path));
            println!(
                "  • inactive: drive {drive} is not connected, so nothing here is examined \
                 or pruned until it is"
            );
            continue;
        }
        if is_excepted(path, &except) {
            println!();
            output::print_info(&output::clean_path(path));
            println!("  • left completely alone this pass (`--except`)");
            continue;
        }
        let idle_days = registry
            .repositories
            .get(path)
            .and_then(|e| e.override_idle_days)
            .unwrap_or(registry.settings.idle_days);
        let empty = Vec::new();
        let repo_results = by_repo.get(path.as_path()).unwrap_or(&empty);
        explain_repo(path, repo_results, global_floor, idle_days);
    }
    print_explain_footer();
    Ok(())
}

/// One repository's verdicts, one line per decision.
fn explain_repo(path: &Path, results: &[&PruneResult], floor: u64, idle_days: u64) {
    println!();
    output::print_info(&output::clean_path(path));

    if results.is_empty() {
        println!(
            "  • idle, but no known bloat directories were found. A project deeper than \
             `scan_depth` is not examined — `devp status` shows what dev-prune can see."
        );
        return;
    }

    for r in results {
        match &r.status {
            PruneStatus::SkippedDryRun => {
                if r.size_freed >= floor {
                    output::print_success(&format!(
                        "would prune {} ({}) [{}]{}",
                        r.bloat_dir,
                        output::format_bytes(r.size_freed),
                        r.adapter_name,
                        output::shared_note(r.shared_bytes, &r.adapter_name)
                    ));
                } else {
                    println!(
                        "  • {} ({}) is under the size floor of {} — the reinstall would \
                         cost more than the space is worth. `--min-size 0` includes it.",
                        r.bloat_dir,
                        output::format_bytes(r.size_freed),
                        output::format_bytes(floor)
                    );
                }
            }
            PruneStatus::SkippedActive => {
                let age = crate::scanner::git::get_last_activity(path)
                    .ok()
                    .flatten()
                    .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
                    .map(|d| d.as_secs() / 86_400);
                match age {
                    Some(0) => println!(
                        "  • active — there was activity today, and the idle \
                         threshold is {idle_days} days. `--ignore-idle` overrides."
                    ),
                    Some(days) => println!(
                        "  • active — last activity {days} day{} ago, and the idle \
                         threshold is {idle_days} days. `--ignore-idle` overrides.",
                        if days == 1 { "" } else { "s" }
                    ),
                    None => println!(
                        "  • active (not idle for {idle_days} days yet). \
                         `--ignore-idle` overrides."
                    ),
                }
            }
            PruneStatus::SkippedAdapterWindow(days) => println!(
                "  • {}: not examined — this adapter waits for {days} idle days \
                 (`build_idle_days` / `adapter_idle_days`), and the repository is not \
                 idle that long yet. `--ignore-idle` overrides.",
                r.adapter_name
            ),
            other => println!("  • {other}"),
        }
    }
}

/// The one-line contract of `--explain`, printed after the verdicts.
fn print_explain_footer() {
    println!();
    output::print_info(
        "Nothing was verified or deleted. `devp run --dry-run` verifies candidates; \
         `devp run` prunes.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gits_ownership_refusal_is_recognised_whatever_the_path() {
        // The whole grouped report hangs off this substring. If Git ever reworded the
        // message, twenty-one repositories would silently go back to printing twelve
        // lines each, and nothing else in the suite would notice.
        let message = "git could not read `V:/x`: fatal: detected dubious ownership in repository \
                       at 'V:/x'";
        assert_eq!(
            ActivityFailure::classify(message),
            ActivityFailure::UntrustedOwner
        );
    }

    #[test]
    fn a_path_that_lost_its_git_directory_is_its_own_cause() {
        // Deliberately distinct from UntrustedOwner: the two have different fixes, and
        // pointing the user at `devp unlink --missing` for a directory that still exists
        // is a command that reports it removed nothing.
        let message = "fatal: not a git repository (or any of the parent directories): .git";
        assert_eq!(
            ActivityFailure::classify(message),
            ActivityFailure::NotARepository
        );
    }

    #[test]
    fn an_unfamiliar_failure_is_still_printed_in_full() {
        assert_eq!(
            ActivityFailure::classify("fatal: unable to read tree"),
            ActivityFailure::Individual
        );
    }
}
