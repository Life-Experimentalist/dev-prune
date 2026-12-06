// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Machine-readable output for `--json`.
//
// This module is the whole contract. Every field an AI agent, CI step or script can rely
// on is built here, so there is exactly one place to look when asking "what does
// dev-prune emit?" and exactly one place to change when the answer moves.
//
// ## Stability
//
// `schema` is an integer that increases when a consumer would have to change to keep
// working: a field removed, renamed, or given a different meaning. *Adding* a field does
// not bump it, so parse permissively and ignore what you do not recognise.
//
// Paths are emitted through `output::clean_path`, which is what the human output shows,
// so the two never disagree about what a repository is called.

use serde_json::{Value, json};

use crate::config::{Registry, Settings};
use crate::constants;
use crate::engine::{PruneResult, PruneStatus, RepoStatusEntry, SkipReason};
use crate::inspect::{self, RepoDetail};
use crate::output::clean_path;

/// Current output schema version. See the module docs before changing it.
pub const SCHEMA_VERSION: u32 = 1;

/// The stable machine name for a prune outcome.
///
/// Deliberately not the `Display` string: the human text is free to be reworded, these
/// are not. Keep them lowercase snake_case and never reuse a retired one.
fn status_tag(status: &PruneStatus) -> &'static str {
    match status {
        PruneStatus::Pruned => "pruned",
        PruneStatus::SkippedActive => "skipped_active",
        PruneStatus::SkippedAdapterWindow(_) => "skipped_adapter_window",
        PruneStatus::SkippedDryRun => "skipped_dry_run",
        PruneStatus::LockfileError(_) => "lockfile_error",
        PruneStatus::ActivityCheckError(_) => "activity_check_error",
        PruneStatus::PathMissing => "path_missing",
        PruneStatus::NotARepo => "not_a_repo",
        PruneStatus::NoBloat => "no_bloat",
        PruneStatus::Disabled => "disabled",
        PruneStatus::SkippedIgnored => "ignored",
        PruneStatus::DeleteError(_) => "delete_error",
        PruneStatus::ConfigError(_) => "config_error",
        PruneStatus::SkippedSymlink(_) => "skipped_symlink",
        PruneStatus::SkippedDeclaration(_) => "skipped_declaration",
        PruneStatus::SkippedNestedRepo(_) => "skipped_nested_repo",
        PruneStatus::SkippedDrive(_) => "skipped_drive",
    }
}

/// The detail carried by the failure variants, if any.
fn status_message(status: &PruneStatus) -> Option<&str> {
    match status {
        PruneStatus::LockfileError(e)
        | PruneStatus::ActivityCheckError(e)
        | PruneStatus::DeleteError(e)
        | PruneStatus::ConfigError(e)
        | PruneStatus::SkippedSymlink(e)
        | PruneStatus::SkippedDeclaration(e)
        | PruneStatus::SkippedNestedRepo(e)
        | PruneStatus::SkippedDrive(e) => Some(e.trim()),
        _ => None,
    }
}

/// The command an agent should run to fix a failed lockfile check, or `None` when the
/// failure is not of that kind.
///
/// This is the single reason an agent can act on a `lockfile_error` without a human:
/// the fix is mechanical and the same one the human report prints.
///
/// Each of these is the *writing* form of that adapter's verification — the one
/// [`crate::adapters::enforce_two_tier`] refuses to run on the user's behalf unless
/// they set `allow_manifest_rewrite`. It resyncs the lockfile with the manifest, which
/// is exactly what a failed read-only verification is complaining about.
pub fn lockfile_fix_command(adapter: &str) -> Option<&'static str> {
    Some(match adapter {
        "npm" => "npm install --package-lock-only --ignore-scripts",
        "pnpm" => "pnpm install --lockfile-only",
        "yarn" => "yarn install --mode update-lockfile",
        // bun has no resolve-only write mode; a plain install is what refreshes
        // `bun.lock`, and unlike the others it also populates `node_modules`.
        "bun" => "bun install",
        // Same again for Deno: `deno install` is the only thing that rewrites
        // `deno.lock`, and it materialises `node_modules` while it is there.
        "deno" => "deno install",
        "uv" => "uv lock",
        "poetry" => "poetry lock",
        "pdm" => "pdm lock",
        "pipenv" => "pipenv lock",
        "cargo" => "cargo generate-lockfile",
        "go" => "go mod tidy",
        "composer" => "composer update --no-install",
        "bundler" => "bundle lock",
        "cocoapods" => "pod install",
        // Both Mix adapters refuse on a missing `mix.lock`, and one command writes it.
        "mix" | "mix_build" => "mix deps.get",
        // Writes the provider selections into `.terraform.lock.hcl` without touching
        // the backend, which is the whole of what this adapter needs proven.
        "terraform" => "terraform providers lock",
        // Like bun, pub has no resolve-only write mode: `pub get` is what writes
        // `pubspec.lock`, and it fills the machine-wide pub cache on the way past.
        "dart" => "dart pub get",
        // `pixi lock` re-solves from the manifest and writes the lockfile without
        // installing anything.
        "pixi" => "pixi lock",
        // venv has no lockfile to regenerate — the fix is to write `requirements.txt`,
        // which is authoring work, not a command we can hand over. gradle, maven, swift,
        // vcpkg, cmake_build, dotnet_build, the game engines, zig, stack, cabal, sbt,
        // nx_turbo and platformio verify the manifest, not lockfile sync — a missing manifest, or a `vcpkg.json`
        // that declares no dependencies, has no mechanical fix either. pycache verifies
        // that a `.py` file exists anywhere in the repository, which is proof, not a
        // lockfile: there's nothing to run.
        _ => return None,
    })
}

fn result_value(result: &PruneResult) -> Value {
    let mut obj = json!({
        "repository": clean_path(&result.repo_path),
        "adapter": result.adapter_name,
        "directory": result.bloat_dir,
        "status": status_tag(&result.status),
        "bytes": result.size_freed,
        "shared_bytes": result.shared_bytes,
    });

    if let Some(message) = status_message(&result.status) {
        obj["message"] = json!(message);
    }
    if matches!(result.status, PruneStatus::LockfileError(_))
        && let Some(fix) = lockfile_fix_command(&result.adapter_name)
    {
        obj["fix_command"] = json!(fix);
    }
    obj
}

/// The document emitted by `devp run --json`.
///
/// `summary.errors` counts results whose status is one of the four failure tags; a
/// consumer that only wants to know "did anything go wrong" can read that alone.
pub fn run_document(results: &[PruneResult], dry_run: bool) -> Value {
    let bytes_freed: u64 = results
        .iter()
        .filter(|r| matches!(r.status, PruneStatus::Pruned))
        .map(|r| r.size_freed)
        .sum();
    let directories_pruned = results
        .iter()
        .filter(|r| matches!(r.status, PruneStatus::Pruned))
        .count();
    let bytes_reclaimable: u64 = results
        .iter()
        .filter(|r| matches!(r.status, PruneStatus::SkippedDryRun))
        .map(|r| r.size_freed)
        .sum();
    let errors = results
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

    let mut doc = json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "run",
        "dry_run": dry_run,
        "results": results.iter().map(result_value).collect::<Vec<_>>(),
        "summary": {
            "bytes_freed": bytes_freed,
            "bytes_reclaimable": bytes_reclaimable,
            "directories_pruned": directories_pruned,
            "errors": errors,
        },
    });

    // Additive, and only when there is something to ask about: the paths an agent shows
    // the user before running the command, which writes their global Git config.
    let refused = crate::commands::trust::refused_in(results);
    if !refused.is_empty() {
        doc["git_ownership"] = json!({
            "paths": refused.iter().map(clean_path).collect::<Vec<_>>(),
            "fix_command": constants::FIX_OWNERSHIP_YES_COMMAND,
            "needs_consent": true,
        });
    }
    doc
}

/// Add the dry run's `recommendations` key: opt-in adapters detected but switched off.
///
/// Additive, and only on the bulk `run --dry-run` document, so every existing consumer
/// of the run schema keeps parsing untouched. Left out entirely when there is nothing
/// to recommend: an empty array would make "no key" and "empty list" two spellings of
/// the same fact.
pub fn attach_recommendations(doc: &mut Value, recommendations: &[(String, usize)]) {
    if recommendations.is_empty() {
        return;
    }
    if let Some(obj) = doc.as_object_mut() {
        let entries: Vec<Value> = recommendations
            .iter()
            .map(|(adapter, repositories)| {
                // Facts about this machine, not a finding: `tools_missing` is empty when
                // everything the ecosystem needs is on PATH, and `install_hint` is then
                // null. Never a reason the entry is withheld.
                let tooling = crate::adapters::tooling::facts(adapter);
                json!({
                    "adapter": adapter,
                    "setting": format!("enable_{adapter}"),
                    "command": format!("devp config set enable_{adapter} true"),
                    "repositories": repositories,
                    "tools_missing": tooling.tools_missing,
                    "install_hint": tooling.install_hint,
                })
            })
            .collect();
        obj.insert("recommendations".to_string(), Value::Array(entries));
    }
}

/// Add the `cache_trim` key: what the automatic cache size limit did, or would have done.
///
/// Additive, and present only when `cache_auto_trim` is on, so a run document from a
/// machine that never turned it on is byte-for-byte what it was. `status` is one of
/// `would_clear` (a dry run or an unconfirmed manual run), `cleared`, `partial` or
/// `failed`; the last two carry `problem`, and `freed_bytes` is what was really measured
/// to be gone, never the size it had before.
pub fn attach_cache_trim(doc: &mut Value, trim: &crate::commands::caches::TrimResult) {
    let caches: Vec<Value> = trim
        .plans
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut obj = json!({
                "manager": p.manager,
                "kind": p.kind,
                "path": clean_path(&p.path),
                "bytes": p.bytes,
                "command": &p.command,
            });
            match trim.outcomes.get(i) {
                None => obj["status"] = json!("would_clear"),
                Some(o) => {
                    obj["status"] = json!(match (&o.problem, o.freed()) {
                        (None, _) => "cleared",
                        (Some(_), 0) => "failed",
                        (Some(_), _) => "partial",
                    });
                    obj["freed_bytes"] = json!(o.freed());
                    if let Some(problem) = &o.problem {
                        obj["problem"] = json!(problem);
                    }
                }
            }
            obj
        })
        .collect();
    if let Some(obj) = doc.as_object_mut() {
        obj.insert(
            "cache_trim".to_string(),
            json!({
                "limit_gib": trim.limit_gib,
                "dry_run": trim.preview,
                "freed_bytes": trim.freed(),
                "caches": caches,
            }),
        );
    }
}

/// The stable machine name for why a repository is or is not a candidate.
fn reason_tag(reason: &SkipReason) -> &'static str {
    match reason {
        SkipReason::Candidate => "candidate",
        SkipReason::Active => "active",
        SkipReason::Ignored => "ignored",
        SkipReason::NoBloat => "no_bloat",
        SkipReason::PathMissing => "path_missing",
        SkipReason::ConfigError(_) => "config_error",
        SkipReason::UntrustedOwner => "untrusted_owner",
    }
}

fn settings_value(settings: &Settings) -> Value {
    json!({
        "idle_days": settings.idle_days,
        "check_interval_days": settings.check_interval_days,
        "auto_setup": settings.auto_setup,
        "auto_hooks": settings.auto_hooks,
        "auto_daemon": settings.auto_daemon,
        "require_confirmation": settings.require_confirmation,
        "command_timeout_secs": settings.command_timeout_secs,
        "min_size_mb": settings.min_size_mb,
        "update_check": settings.update_check,
    })
}

fn repo_value(registry: &Registry, entry: &RepoStatusEntry, detail: Option<&RepoDetail>) -> Value {
    let mut obj = json!({
        "path": clean_path(&entry.path),
        "state": reason_tag(&entry.reason),
        "enabled": entry.entry.enabled,
        "idle_days": entry.idle_days,
        "last_activity": entry.last_activity.map(|t| t.to_rfc3339()),
        "last_pruned_at": entry.entry.last_pruned_at.map(|t| t.to_rfc3339()),
        "bytes_freed": entry.entry.total_freed_bytes,
        "added_at": entry.entry.added_at.to_rfc3339(),
        "adapters": entry.adapters,
        "reclaimable_bytes": entry.reclaimable_bytes,
        "directories": entry.bloat_dirs.iter().map(|b| json!({
            "name": b.name,
            "path": clean_path(&b.path),
            "bytes": b.size_bytes,
            "shared_bytes": b.shared_bytes,
        })).collect::<Vec<_>>(),
        // Null, not zero, when this machine has never timed a restore for any adapter
        // this repository uses. Zero would read as "instant".
        "restore_estimate_secs": registry
            .estimate_restore(&entry.reclaimable_by_adapter)
            .map(|(secs, _)| secs.round() as u64),
        // Report-only: graphify and understand-anything output found at the repo root.
        // Always present, empty when neither is here. Never folded into
        // `reclaimable_bytes` or `directories`: there is no lockfile proof these can be
        // rebuilt, so nothing here is ever a prune candidate.
        "tools": entry.tools.iter().map(|t| json!({
            "name": t.name,
            "path": clean_path(&t.path),
            "bytes": t.size_bytes,
        })).collect::<Vec<_>>(),
    });
    add_inspector_values(&mut obj, entry, detail);

    // Present only on `config_error`, and absent rather than null everywhere else — the
    // same rule `result_value` follows for `message`, so one parser handles both
    // documents. It carries the actual parse failure, so an agent can report what is
    // wrong with the file instead of only the state word.
    if let SkipReason::ConfigError(e) = &entry.reason {
        obj["error"] = json!(e);
    }
    obj
}

/// Everything the dashboard's inspector shows about a repository beyond the keys above,
/// so an agent can answer the same questions a person can. Every key is always present:
/// null or empty where there is nothing to say.
fn add_inspector_values(obj: &mut Value, entry: &RepoStatusEntry, detail: Option<&RepoDetail>) {
    obj["why_not_candidate"] = json!(inspect::why_not_a_candidate(entry));
    obj["restore_command"] = json!(inspect::restore_command(entry));
    obj["identity"] = json!(entry.entry.identity);
    obj["volume"] = json!(entry.entry.volume_id.as_ref().map(|id| json!({
        "id": id,
        "label": entry.entry.volume_label,
    })));
    obj["missing_since"] = json!(entry.entry.missing_since.map(|t| t.to_rfc3339()));
    obj["lockfiles"] = detail
        .map(|d| d.lockfiles.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|(adapter, files)| json!({ "adapter": adapter, "files": files }))
        .collect();
    // Oldest week first. Null when git would not read the history.
    obj["commits_per_week"] = json!(detail.and_then(|d| d.weekly_commits.as_ref()));
    obj["largest"] = detail
        .map(|d| d.largest.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|(name, bytes)| json!({ "name": name, "bytes": bytes }))
        .collect();
}

/// The document emitted by `devp status --json`.
///
/// `daemon` and `hooks` are the same strings the dashboard shows; they describe the
/// state of the machine's integrations, which is what an agent needs to decide whether
/// to suggest `devp setup`.
///
/// `top` trims the `repositories` array only. `totals` is always computed over every
/// registered repository, and `top` is echoed back so a consumer can tell a short list
/// from a tidy machine.
pub fn status_document(
    registry: &Registry,
    repos: &[RepoStatusEntry],
    inactive: &crate::config::InactiveRepos,
    daemon: &str,
    hooks: &str,
    top: Option<usize>,
) -> Value {
    let reclaimable: u64 = repos.iter().map(|r| r.reclaimable_bytes).sum();
    let candidates = repos
        .iter()
        .filter(|r| matches!(r.reason, SkipReason::Candidate))
        .count();
    let listed = crate::engine::take_top(repos, top);
    let details = inspect::details(&listed);

    // Over every repository, like the rest of `totals`, and not over the trimmed list.
    let mut by_adapter: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    for repo in repos {
        for (adapter, bytes) in &repo.reclaimable_by_adapter {
            *by_adapter.entry(adapter.clone()).or_default() += bytes;
        }
    }
    let estimate = registry.estimate_restore(&by_adapter.into_iter().collect::<Vec<_>>());

    let mut doc = json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "status",
        "config_path": Registry::registry_path().map(|p| clean_path(&p)).ok(),
        "integrations": { "daemon": daemon, "git_hooks": hooks },
        "settings": settings_value(&registry.settings),
        "totals": {
            "repositories": registry.repo_count(),
            // Registered but on a drive that is not connected: counted in
            // `repositories`, absent from the array below and from every other total.
            "inactive_repositories": inactive.len(),
            "candidates": candidates,
            "reclaimable_bytes": reclaimable,
            "historical_bytes_freed": registry.total_freed_bytes,
            "prune_passes": registry.total_pruned_count,
            // Measured on this machine and nowhere else: `covered_bytes` is the part of
            // `reclaimable_bytes` whose adapters have actually been timed here, so a
            // consumer can tell a whole answer from a partial one instead of quoting
            // `seconds` as if it covered everything.
            "restore_estimate": estimate.map(|(secs, covered)| json!({
                "seconds": secs.round() as u64,
                "covered_bytes": covered,
                "samples": registry.restore_rates.values().map(|r| r.samples as u64).sum::<u64>(),
            })),
        },
        "repositories": listed
            .iter()
            .zip(&details)
            .map(|(r, d)| repo_value(registry, r, d.as_ref()))
            .collect::<Vec<_>>(),
        "inactive": inactive.by_drive().into_iter().flat_map(|(drive, paths)| {
            paths.into_iter().map(move |path| json!({
                "path": clean_path(&path),
                "drive": drive.clone(),
            }))
        }).collect::<Vec<_>>(),
    });

    // Absent rather than null when the whole list is present, the same rule `message`
    // and `note` follow elsewhere in this contract.
    if let Some(n) = top {
        doc["top"] = json!(n);
    }
    doc
}

/// Add what the last scheduled pass did to the status document.
///
/// Absent until a scheduled pass has been recorded, the same rule `top` follows.
pub fn attach_last_scheduled_pass(doc: &mut Value, report: &crate::scheduler_log::PassReport) {
    let mut value = serde_json::to_value(report).unwrap_or(Value::Null);
    if let Some(rows) = value["repositories"].as_array_mut() {
        for (row, repo) in rows.iter_mut().zip(&report.repositories) {
            row["path"] = json!(clean_path(&repo.path));
        }
    }
    value["devp_path"] = json!(clean_path(&report.devp_path));
    doc["last_scheduled_pass"] = value;
}

/// The document emitted by `devp stats --json`.
///
/// Three different vintages of number live here, and the field names say which is which.
/// `lifetime` has been accumulating since 1.0.0. `recent_passes` and the `bytes_freed`
/// inside `repositories` are only recorded from 1.1.0 onward, so on an upgraded machine
/// they start near zero while `lifetime` does not — `history_starts_at` names the version
/// that changed, so a consumer can say so rather than reporting a regression.
/// `lifetime.cache_bytes_freed` is the third vintage: 1.9.0 onward, and zero on every
/// machine that has not emptied a cache since upgrading.
///
/// `by_manager` and `by_trigger` are the fourth: they are summed from the prune log, so
/// they cover only the passes it holds — `detail_starts_at`, not `history_starts_at`. Each carries its own `passes_not_counted`,
/// and the two numbers differ on purpose — a pass can have a directory list without a
/// trigger, so the manager breakdown reaches back further than the trigger split does.
pub fn stats_document(registry: &Registry, passes: &[crate::history::Pass]) -> Value {
    let (managers, managers_uncounted) = crate::commands::stats::rank_managers(passes);
    let (triggers, triggers_uncounted) = crate::commands::stats::split_by_trigger(passes);

    let mut repos: Vec<(&std::path::PathBuf, &crate::config::RepoEntry)> =
        registry.repositories.iter().collect();
    repos.sort_by(|a, b| {
        b.1.total_freed_bytes
            .cmp(&a.1.total_freed_bytes)
            .then_with(|| a.0.cmp(b.0))
    });

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "stats",
        "history_starts_at": constants::HISTORY_STARTS_AT,
        // The other vintage, and the one `by_manager` and `by_trigger` are bounded by.
        // Same key and same meaning as in the history document.
        "detail_starts_at": constants::PRUNE_LOG_STARTS_AT,
        "lifetime": {
            "bytes_freed": registry.total_freed_bytes,
            // Its own key, never added to `bytes_freed`. Both are bytes this tool gave
            // back, but a consumer asking "how much did pruning save me" and one asking
            // "how much will I re-download" want different halves of the sum.
            "cache_bytes_freed": registry.total_cache_freed_bytes,
            "container_bytes_freed": registry.total_container_freed_bytes,
            // Same name and same number as `totals.prune_passes` in the status document.
            // One per pass that deleted something, wherever it was started from.
            "prune_passes": registry.total_pruned_count,
            "repositories": registry.repo_count(),
        },
        "last_prune": registry.last_prune.as_ref().map(|p| json!({
            "at": p.at.to_rfc3339(),
            "bytes_freed": p.dirs.iter().map(|d| d.size_freed).sum::<u64>(),
            "directories": p.dirs.len(),
        })),
        "recent_passes": registry.prune_history.iter().rev().map(|p| json!({
            "at": p.at.to_rfc3339(),
            "bytes_freed": p.bytes_freed,
            "directories": p.dirs_removed,
            "repositories": p.repos_touched,
        })).collect::<Vec<_>>(),
        "repositories": repos.iter().map(|(path, entry)| json!({
            "path": clean_path(path),
            "bytes_freed": entry.total_freed_bytes,
            "last_pruned_at": entry.last_pruned_at.map(|t| t.to_rfc3339()),
        })).collect::<Vec<_>>(),
        // Every manager, not the ten the text report ranks: a consumer that wanted a
        // top-ten can take one, and one that wanted the tail cannot get it back.
        "by_manager": {
            "passes_not_counted": managers_uncounted,
            "managers": managers.iter().map(|m| json!({
                "manager": m.manager,
                "bytes_freed": m.bytes,
                "directories": m.dirs,
            })).collect::<Vec<_>>(),
        },
        "by_trigger": {
            "passes_not_counted": triggers_uncounted,
            // Always all three, including the zeros. A missing `scheduled` key and one
            // reading zero mean the same thing here, and only one of them says it.
            "triggers": triggers.iter().map(|t| json!({
                "trigger": t.trigger.label(),
                "bytes_freed": t.bytes,
                "passes": t.passes,
            })).collect::<Vec<_>>(),
        },
    })
}

/// The full prune log, for `devp history --json` and `devp history --export`.
///
/// The whole log, not a page of it: this is the document the `--export` file holds and
/// the one an assistant is pointed at, and both of those want every pass. The compact
/// text report is where the trimming lives.
///
/// `detail: false` on a pass is the honest form of a gap. Passes older than
/// [`constants::PRUNE_LOG_STARTS_AT`] have their totals and no directory list, and a
/// consumer must be able to tell "this pass deleted nothing" from "nobody wrote down
/// what this pass deleted" — an empty `directories` array on its own says the first.
///
/// `only` narrows the document to one pass without renumbering it: `--pass 3 --json`
/// carries `"pass": 3`, the same number the text report and `--pass` itself use.
pub fn history_document(passes: &[crate::history::Pass], only: Option<usize>) -> Value {
    use crate::history::Pass;
    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "history",
        "detail_starts_at": constants::PRUNE_LOG_STARTS_AT,
        "passes": passes.iter().enumerate()
            .filter(|(index, _)| only.is_none_or(|n| n == index + 1))
            .map(|(index, pass)| {
            let mut entry = json!({
                // 1 is the newest, matching `devp history --pass N` exactly.
                "pass": index + 1,
                "at": pass.at().to_rfc3339(),
                "bytes_freed": pass.bytes_freed(),
                "directories": pass.dirs_removed(),
                "repositories": pass.repos_touched(),
                "detail": pass.dirs().is_some(),
            });
            let map = entry.as_object_mut().expect("json! built an object");
            if let Pass::Detailed(record) = pass {
                map.insert("trigger".into(), json!(record.trigger.label()));
                map.insert("argv".into(), json!(record.argv));
                map.insert("command_line".into(), json!(record.command_line()));
                map.insert("dev_prune_version".into(), json!(record.version));
            }
            if let Some(dirs) = pass.dirs() {
                map.insert("removed".into(), json!(dirs.iter().map(|d| json!({
                    "repo_path": clean_path(&d.repo_path),
                    "directory": d.bloat_dir,
                    "adapter": d.adapter,
                    "bytes_freed": d.size_freed,
                    "runtime": d.runtime,
                })).collect::<Vec<_>>()));
            }
            entry
        }).collect::<Vec<_>>(),
    })
}

/// One entry per container engine that is installed, for either document that carries
/// them.
///
/// An engine that is not installed is absent rather than present with `available:
/// false`: a consumer looping over this array is asking "what is on this machine", and a
/// row for every engine that is not would make every machine look like it had three.
///
/// `available: false` is the other case — installed, and its daemon did not answer — and
/// it carries `reason` instead of sizes. A consumer must not read a missing `total_bytes`
/// as zero; that is the difference between "Docker is holding nothing" and "dev-prune
/// could not find out".
fn container_engines(reports: &[crate::commands::containers::EngineReport]) -> Vec<Value> {
    use crate::commands::containers::EngineState;
    reports
        .iter()
        .map(|report| match &report.state {
            EngineState::Unavailable(reason) => json!({
                "engine": report.name,
                "available": false,
                "reason": reason,
            }),
            EngineState::Ready(rows) => json!({
                "engine": report.name,
                "available": true,
                "rows": rows.iter().map(|row| {
                    let mut obj = json!({ "kind": row.kind });
                    // Every one of these is absent rather than null when the engine did
                    // not say. `docker system df` reports no count for build cache on
                    // some versions, and a `"total": 0` there would be a number nobody
                    // produced.
                    if let Some(n) = row.total {
                        obj["total"] = json!(n);
                    }
                    if let Some(n) = row.active {
                        obj["active"] = json!(n);
                    }
                    if let Some(n) = row.bytes {
                        obj["bytes"] = json!(n);
                    }
                    if let Some(n) = row.reclaimable {
                        obj["reclaimable_bytes"] = json!(n);
                    }
                    obj
                }).collect::<Vec<_>>(),
                "total_bytes": report.total_bytes().unwrap_or(0),
                "reclaimable_bytes": report.reclaimable_bytes().unwrap_or(0),
            }),
        })
        .collect()
}

/// The document emitted by `devp caches docker --json` and its siblings.
///
/// Deliberately has no `clear_command` anywhere, unlike [`caches_document`]. The prune
/// commands are in the human report because a person reads them and decides; putting them
/// in a machine-readable document would be handing an agent an argv for `docker system
/// prune --volumes`, and no field in this contract should be one command substitution
/// away from deleting a database. An agent that wants to reclaim container disk should
/// say so to its human.
///
/// `kubernetes_contexts` carries names and no sizes, for the same reason the table does:
/// a local cluster's disk already belongs to one of the engines above.
pub fn containers_document(
    reports: &[crate::commands::containers::EngineReport],
    kubernetes_contexts: &[String],
) -> Value {
    let total: u64 = reports.iter().filter_map(|r| r.total_bytes()).sum();
    let reclaimable: u64 = reports.iter().filter_map(|r| r.reclaimable_bytes()).sum();

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "caches containers",
        "engines": container_engines(reports),
        "kubernetes_contexts": kubernetes_contexts,
        "summary": {
            "total_bytes": total,
            "reclaimable_bytes": reclaimable,
            "engines": reports.len(),
        },
    })
}

/// The document emitted by `devp caches --json`.
///
/// `clear_command` is the one field an agent can act on, and it is the only place in this
/// contract that carries a command dev-prune will not run itself: these caches are shared
/// by every project on the machine, so clearing one is a human's decision. `note` is
/// present only where there is a cost beyond time.
/// `registered_repositories` is the denominator behind every `dependents` field, and is
/// present only when there was a registry to count — a consumer that finds it absent knows
/// the counts are missing because nothing could be counted, not because nothing uses these
/// caches.
pub fn caches_document(
    reports: &[crate::commands::caches::CacheReport],
    registered_repositories: Option<usize>,
    containers: &[crate::commands::containers::EngineReport],
    volume: Option<&std::path::Path>,
) -> Value {
    let total: u64 = reports.iter().map(|r| r.bytes).sum();

    let caches: Vec<Value> = reports
        .iter()
        .map(|r| {
            let mut obj = json!({
                "manager": r.manager,
                "kind": r.kind,
                "path": clean_path(&r.path),
                "bytes": r.bytes,
                "clear_command": &r.clear_command,
            });
            // The drive or filesystem the cache sits on, so a consumer can group by it
            // without re-deriving a mount table from `path`. Absent where dev-prune
            // cannot tell, which on Windows means a path with no drive letter.
            if let Some(root) = crate::commands::caches::volume_root(&r.path) {
                obj["volume"] = json!(clean_path(&root));
            }
            if let Some(note) = r.note {
                obj["note"] = json!(note);
            }
            // Only when a cap is actually set. A `"cap_gb": null` on every row of every
            // report would read as a feature that is switched on and doing nothing.
            if let Some(gb) = r.cap_gb {
                obj["cap_gb"] = json!(gb);
                obj["over_cap"] = json!(r.over_cap);
            }
            // On every row, because `cache_limit_gib` always has a value (20 unless set).
            // `auto_trim_eligible` says whether the scheduled pass could ever empty it,
            // so a consumer does not have to know the allow-list to read `over_limit`.
            obj["over_limit"] = json!(r.over_limit);
            obj["auto_trim_eligible"] = json!(crate::commands::caches::trim_eligible(r));
            // Absent where dev-prune cannot attribute a cache to any adapter, for the same
            // reason: a `"dependents": 0` on a `pip` row would be read as "safe to clear"
            // by exactly the consumer this contract exists for.
            if let Some(n) = r.dependents {
                obj["dependents"] = json!(n);
            }
            obj
        })
        .collect();

    let mut summary = json!({
        "total_bytes": total,
        "count": reports.len(),
    });
    if let Some(n) = registered_repositories {
        summary["registered_repositories"] = json!(n);
    }
    // Present only under `--volume`, and its presence is the signal that every figure in
    // this document describes one drive rather than the machine.
    if let Some(root) = volume {
        summary["volume"] = json!(clean_path(root));
    }

    // Outside `summary.total_bytes` on purpose, and outside `caches` too. Container disk
    // is not a package manager cache, dev-prune will never clear it, and a consumer
    // summing one figure for "what devp caches could free" must not pick this up.
    let mut doc = json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "caches",
        "caches": caches,
        "summary": summary,
    });
    // Absent under `--volume`, for the same reason `registered_repositories` is absent
    // when there was no registry: an engine reports its disk from inside a VM image with
    // no path on this filesystem, so it belongs to no drive and was never measured here.
    // A `"containers": []` would say there are none installed, which is a different
    // claim and usually a false one.
    if volume.is_none() {
        doc["containers"] = json!(container_engines(containers));
    }
    doc
}
/// The caches `clear` reported but deliberately did not empty, and the reason for each.
///
/// A consumer that only reads `caches` would otherwise see a Maven repository silently
/// absent from a `clear all` and conclude there was none on the machine.
fn kept_caches(kept: &[crate::commands::caches::CacheReport]) -> Vec<Value> {
    use crate::commands::caches::Clear;
    kept.iter()
        .filter_map(|r| {
            let Clear::Manual { why } = r.clear else {
                return None;
            };
            Some(json!({
                "manager": r.manager,
                "kind": r.kind,
                "path": clean_path(&r.path),
                "bytes": r.bytes,
                "clear_command": &r.clear_command,
                "reason": why,
            }))
        })
        .collect()
}

/// `caches clear --dry-run --json`: what would be emptied, and nothing touched.
pub fn caches_clear_plan_document(
    reports: &[crate::commands::caches::CacheReport],
    kept: &[crate::commands::caches::CacheReport],
) -> Value {
    let total: u64 = reports.iter().map(|r| r.bytes).sum();

    let caches: Vec<Value> = reports
        .iter()
        .map(|r| {
            let mut obj = json!({
                "manager": r.manager,
                "kind": r.kind,
                "path": clean_path(&r.path),
                "bytes": r.bytes,
                "clear_command": &r.clear_command,
            });
            if let Some(n) = r.dependents {
                obj["dependents"] = json!(n);
            }
            obj
        })
        .collect();

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "caches clear",
        "dry_run": true,
        "caches": caches,
        "kept": kept_caches(kept),
        "summary": {
            "total_bytes": total,
            "count": reports.len(),
        },
    })
}

/// `caches clear --json`: what actually went.
///
/// `freed_bytes` is measured, not assumed — a `prune` keeps what is still referenced,
/// and a clear that failed half-way still freed part of it.
pub fn caches_clear_document(
    outcomes: &[crate::commands::caches::ClearOutcome],
    kept: &[crate::commands::caches::CacheReport],
) -> Value {
    let freed: u64 = outcomes.iter().map(|o| o.freed()).sum();
    let failed = outcomes.iter().filter(|o| o.problem.is_some()).count();

    let caches: Vec<Value> = outcomes
        .iter()
        .map(|o| {
            let mut obj = json!({
                "manager": o.manager,
                "kind": o.kind,
                "path": clean_path(&o.path),
                "bytes_before": o.before,
                "bytes_after": o.after,
                "freed_bytes": o.freed(),
                "cleared": o.problem.is_none(),
                "partial": o.partial(),
            });
            if let Some(problem) = &o.problem {
                obj["error"] = json!(problem);
            }
            obj
        })
        .collect();

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "caches clear",
        "dry_run": false,
        "caches": caches,
        "kept": kept_caches(kept),
        "summary": {
            "freed_bytes": freed,
            "count": outcomes.len(),
            "failed": failed,
        },
    })
}
/// `devp caches clear <engine> --json`: what was run, and what the disk gave back.
///
/// `freed_bytes` is the engine's own `system df` total before minus the same total after,
/// never the sum of what each prune command reported. Container layers are shared, so
/// those add up to more than the disk ever had — a consumer adding the step figures would
/// get a number that cannot be true.
///
/// `volumes_untouched` is stated rather than implied. It is the one promise this command
/// makes about what it did *not* do, and a consumer should be able to check it without
/// reading the argv table in the binary.
pub fn containers_clear_document(
    outcome: &crate::commands::containers::ClearOutcome,
    dry_run: bool,
) -> Value {
    let steps: Vec<Value> = outcome
        .steps
        .iter()
        .map(|s| {
            let mut obj = json!({
                "command": s.command,
                "reclaims": s.what,
                "ran": !dry_run && s.problem.is_none(),
            });
            if let Some(problem) = &s.problem {
                obj["error"] = json!(problem);
            }
            obj
        })
        .collect();

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "caches clear",
        "dry_run": dry_run,
        "engine": outcome.engine,
        "steps": steps,
        "summary": {
            "bytes_before": outcome.before,
            "bytes_after": outcome.after,
            "freed_bytes": if dry_run { 0 } else { outcome.freed() },
            "failed": outcome.steps.iter().filter(|s| s.problem.is_some()).count(),
            "volumes_untouched": true,
        },
    })
}

/// `devp trust --json`: what the tool guarantees, and what this machine has switched on.
///
/// Guarantees and machine state stay in separate arrays because they are different kinds
/// of claim — one is structural and one is a reading — and flattening them would let a
/// consumer treat a setting as a promise.
pub fn trust_document(report: &crate::commands::trust::TrustReport) -> Value {
    let rows = |rows: &[crate::commands::trust::TrustRow]| -> Vec<Value> {
        rows.iter()
            .map(|r| {
                json!({
                    "key": r.key,
                    "subject": r.subject,
                    "state": r.state,
                    "verdict": r.verdict_key(),
                })
            })
            .collect()
    };

    let widened = report.widened();

    // `sha256` is a field rather than part of a sentence because the whole point of it
    // is to be compared against a published `.sha256` by something other than a human.
    // Null when the file could not be read, never an empty string: absent and empty are
    // different answers and a consumer must be able to tell them apart.
    let binaries: Vec<Value> = report
        .binaries
        .iter()
        .map(|b| {
            json!({
                "role": b.role,
                "name": b.name,
                "path": b.path,
                "channel": b.channel,
                "sha256": b.sha256,
                // Null rather than absent for a build that predates the stamp, for the
                // same reason `sha256` is: "this copy does not say" and "this consumer
                // is reading an older schema" are different answers.
                "version": b.version,
                "marker": b.marker,
                "running": b.running,
                "scan_report": b.scan_url(),
                "note": b.note,
            })
        })
        .collect();

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "trust",
        "guarantees": rows(&report.guarantees),
        "machine": rows(&report.machine),
        "binaries": binaries,
        "summary": {
            "widened": widened,
            "widened_count": widened.len(),
        },
    })
}

/// `devp installs --json`: every devp found on the machine and who runs it.
///
/// `version` is null for a copy that could not state one, never a placeholder string, and
/// `roles` lists only the roles that hold. `launcher_only` marks the windowless
/// `devpw.exe` found alone in a folder: it is the scheduler's launcher, is never asked for
/// a version, and is not a command anyone types. `note` is the fixed statement of what the
/// search cannot find, so a consumer does not have to read "no other copy" as a guarantee.
pub fn installs_document(found: &crate::installs::Discovery) -> Value {
    let installs: Vec<Value> = found
        .installs
        .iter()
        .map(|i| {
            let mut roles: Vec<&str> = Vec::new();
            if i.roles.shell {
                roles.push("shell");
            }
            if i.roles.scheduler {
                roles.push("scheduler");
            }
            if i.roles.hook {
                roles.push("hook");
            }
            if i.roles.running {
                roles.push("running");
            }
            json!({
                "path": clean_path(&i.path),
                "canonical_path": clean_path(&i.canonical),
                "channel": i.channel.badge(),
                "version": i.version.map(|(a, b, c)| format!("{a}.{b}.{c}")),
                "on_path": i.on_path(),
                "path_position": i.path_position,
                "roles": roles,
                "launcher_only": i.windowless_only,
            })
        })
        .collect();

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "installs",
        "installs": installs,
        "scheduler_target": found.scheduler.as_deref().map(clean_path),
        "hook_target": found.hook.as_deref().map(clean_path),
        "summary": {
            "count": found.installs.iter().filter(|i| !i.windowless_only).count(),
            "consistent": crate::commands::installs::verdict(found).is_none(),
        },
        "note": constants::INSTALLS_SEARCH_LIMIT_NOTE,
    })
}

/// The document emitted by `devp status --drift --json`.
///
/// A separate document from plain `status` because it answers a different question:
/// not "what could a prune reclaim" but "what would a prune refuse, and why". An empty
/// `drift` array means nothing was *detected*, across the adapters that can compare an
/// environment against its lockfile from files alone.
pub fn drift_document(findings: &[crate::commands::status::ProjectDrift]) -> Value {
    let unrecorded_total: usize = findings.iter().map(|f| f.report.unrecorded.len()).sum();

    json!({
        "schema": SCHEMA_VERSION,
        "version": constants::VERSION,
        "command": "status --drift",
        "drift": findings.iter().map(|f| json!({
            "repository": clean_path(&f.repository),
            "project": f.project,
            "adapter": f.adapter,
            "directory": f.report.directory,
            "unrecorded": f.report.unrecorded,
            "record_command": f.report.record_command,
        })).collect::<Vec<_>>(),
        "summary": {
            "projects_with_drift": findings.len(),
            "unrecorded_packages": unrecorded_total,
        },
    })
}

/// Print a document to stdout as pretty JSON with a trailing newline.
///
/// Pretty rather than compact because a human reads this output far more often than a
/// parser does, and `jq` does not care either way.
///
/// When stdout is a terminal, the same document also lands on the clipboard: a pipe or
/// a redirect means a program is consuming the output, but a terminal means a *person*
/// asked for JSON, and the next thing they usually do is paste it somewhere. The
/// notice goes to stderr and the copy is skipped entirely when piped, so the stdout
/// contract — one document, byte-identical either way — holds.
pub fn emit(document: &Value) -> anyhow::Result<()> {
    use std::io::IsTerminal;
    let text = serde_json::to_string_pretty(document)?;
    println!("{text}");
    if std::io::stdout().is_terminal() && copy_to_clipboard(&text) {
        use colored::Colorize;
        eprintln!("{}", "(also copied to your clipboard)".dimmed());
    }
    Ok(())
}

/// Best-effort: put `text` on the system clipboard. Returns whether it worked.
///
/// Spawns the platform's own clipboard tool rather than linking a clipboard crate — a
/// native dependency is a heavy price for a nicety. `clip` on Windows, `pbcopy` on
/// macOS, then `wl-copy`/`xclip`/`xsel` in that order on Linux; a headless box has
/// none of them, and quietly not copying is the right behaviour there.
fn copy_to_clipboard(text: &str) -> bool {
    // `clip.exe` reads its input in the console codepage unless a BOM says otherwise;
    // UTF-16LE with a BOM is the one encoding it always honours, and repository paths
    // are not guaranteed to be ASCII.
    let bytes: Vec<u8> = if cfg!(windows) {
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        utf16
    } else {
        text.as_bytes().to_vec()
    };

    // On Windows the tool is named by full path: `CreateProcess` resolves a bare
    // program name through the *current directory* before PATH, and dev-prune is
    // routinely run from inside checkouts it has no reason to trust — a repository
    // carrying its own `clip.exe` must not become the thing that executes. Unix PATH
    // search never consults the current directory, so the bare names there are fine.
    let windows_clip = std::env::var("SystemRoot")
        .map(|root| format!("{root}\\System32\\clip.exe"))
        .unwrap_or_else(|_| String::from("C:\\Windows\\System32\\clip.exe"));
    let tools: Vec<Vec<&str>> = if cfg!(windows) {
        vec![vec![windows_clip.as_str()]]
    } else if cfg!(target_os = "macos") {
        vec![vec!["pbcopy"]]
    } else {
        vec![
            vec!["wl-copy"],
            vec!["xclip", "-selection", "clipboard"],
            vec!["xsel", "--clipboard", "--input"],
        ]
    };
    tools.iter().any(|tool| pipe_into(tool, &bytes))
}

/// Run `command`, feed `bytes` to its stdin, and report whether it exited cleanly.
fn pipe_into(command: &[&str], bytes: &[u8]) -> bool {
    use std::io::Write;
    use std::process::Stdio;
    let Ok(mut child) = crate::spawn::command(command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(bytes).is_ok());
    let exited_cleanly = child.wait().map(|status| status.success()).unwrap_or(false);
    wrote && exited_cleanly
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn result(status: PruneStatus, bytes: u64) -> PruneResult {
        PruneResult {
            repo_path: PathBuf::from("/tmp/repo"),
            adapter_name: "pnpm".to_string(),
            bloat_dir: "node_modules".to_string(),
            size_freed: bytes,
            shared_bytes: 0,
            runtime: None,
            status,
        }
    }

    #[test]
    fn every_status_has_a_distinct_stable_tag() {
        let all = [
            PruneStatus::Pruned,
            PruneStatus::SkippedActive,
            PruneStatus::SkippedAdapterWindow(45),
            PruneStatus::SkippedDryRun,
            PruneStatus::LockfileError("x".into()),
            PruneStatus::ActivityCheckError("x".into()),
            PruneStatus::PathMissing,
            PruneStatus::NotARepo,
            PruneStatus::NoBloat,
            PruneStatus::Disabled,
            PruneStatus::SkippedIgnored,
            PruneStatus::DeleteError("x".into()),
            PruneStatus::ConfigError("x".into()),
            PruneStatus::SkippedSymlink("x".into()),
            PruneStatus::SkippedDeclaration("x".into()),
            PruneStatus::SkippedNestedRepo("x".into()),
            PruneStatus::SkippedDrive("x".into()),
        ];
        let mut tags: Vec<&str> = all.iter().map(status_tag).collect();
        let count = tags.len();
        tags.sort_unstable();
        tags.dedup();
        assert_eq!(tags.len(), count, "two statuses share a JSON tag");
    }

    #[test]
    fn every_repository_state_has_a_distinct_stable_tag() {
        let all = [
            SkipReason::Candidate,
            SkipReason::Active,
            SkipReason::Ignored,
            SkipReason::NoBloat,
            SkipReason::PathMissing,
            SkipReason::ConfigError("x".into()),
            SkipReason::UntrustedOwner,
        ];
        let mut tags: Vec<&str> = all.iter().map(reason_tag).collect();
        let count = tags.len();
        tags.sort_unstable();
        tags.dedup();
        assert_eq!(tags.len(), count, "two repository states share a JSON tag");
    }

    #[test]
    fn only_an_unreadable_config_carries_an_error_field() {
        let entry = |reason| RepoStatusEntry {
            path: PathBuf::from("/tmp/repo"),
            entry: crate::config::RepoEntry::new(),
            reason,
            adapters: Vec::new(),
            bloat_dirs: Vec::new(),
            reclaimable_bytes: 0,
            reclaimable_by_adapter: Vec::new(),
            last_activity: None,
            idle_days: 15,
            tools: Vec::new(),
        };

        let registry = Registry::default();
        let broken = repo_value(
            &registry,
            &entry(SkipReason::ConfigError("bad json".into())),
            None,
        );
        assert_eq!(broken["state"], "config_error");
        assert_eq!(broken["error"], "bad json");

        // Absent, not null — the same shape rule `message` follows in the run document.
        let healthy = repo_value(&registry, &entry(SkipReason::Candidate), None);
        assert!(healthy.get("error").is_none());
    }

    #[test]
    fn run_summary_counts_only_real_deletions() {
        let doc = run_document(
            &[
                result(PruneStatus::Pruned, 100),
                result(PruneStatus::Pruned, 50),
                result(PruneStatus::SkippedActive, 0),
                result(PruneStatus::LockfileError("nope".into()), 0),
            ],
            false,
        );
        assert_eq!(doc["summary"]["bytes_freed"], 150);
        assert_eq!(doc["summary"]["directories_pruned"], 2);
        assert_eq!(doc["summary"]["errors"], 1);
    }

    #[test]
    fn dry_run_bytes_land_in_reclaimable_not_freed() {
        // A dry run must never claim to have freed anything — a CI step that adds up
        // `bytes_freed` across runs would otherwise report space that still exists.
        let doc = run_document(&[result(PruneStatus::SkippedDryRun, 4096)], true);
        assert_eq!(doc["summary"]["bytes_freed"], 0);
        assert_eq!(doc["summary"]["bytes_reclaimable"], 4096);
        assert_eq!(doc["dry_run"], true);
    }

    #[test]
    fn lockfile_errors_carry_the_fix_command() {
        let doc = run_document(
            &[result(PruneStatus::LockfileError("boom".into()), 0)],
            false,
        );
        assert_eq!(doc["results"][0]["message"], "boom");
        assert_eq!(
            doc["results"][0]["fix_command"],
            "pnpm install --lockfile-only"
        );
    }

    #[test]
    fn a_successful_result_carries_no_message_or_fix() {
        let doc = run_document(&[result(PruneStatus::Pruned, 1)], false);
        assert!(doc["results"][0].get("message").is_none());
        assert!(doc["results"][0].get("fix_command").is_none());
    }

    #[test]
    fn venv_has_no_mechanical_lockfile_fix() {
        // There is no command that writes a requirements.txt, so offering one would be
        // a lie an agent would then run.
        assert!(lockfile_fix_command("venv").is_none());
        assert!(lockfile_fix_command("nonsense").is_none());
    }

    #[test]
    fn the_cache_report_totals_what_it_lists() {
        use crate::commands::caches::{CacheReport, Clear};

        let doc = caches_document(
            &[
                CacheReport {
                    manager: "go",
                    kind: "module cache",
                    path: PathBuf::from("/home/dev/go/pkg/mod"),
                    bytes: 4_000,
                    clear_command: "go clean -modcache".to_string(),
                    clear: Clear::Command("go", &["clean", "-modcache"]),
                    note: None,
                    cap_gb: None,
                    over_cap: false,
                    over_limit: false,
                    dependents: None,
                    extra_args: Vec::new(),
                },
                CacheReport {
                    manager: "pnpm",
                    kind: "store",
                    path: PathBuf::from("/home/dev/.pnpm-store"),
                    bytes: 1_000,
                    clear_command: "pnpm store prune".to_string(),
                    clear: Clear::Command("pnpm", &["store", "prune"]),
                    note: Some("hardlinked"),
                    cap_gb: None,
                    over_cap: false,
                    over_limit: false,
                    dependents: None,
                    extra_args: Vec::new(),
                },
            ],
            Some(3),
            &[],
            None,
        );

        assert_eq!(doc["command"], "caches");
        assert_eq!(doc["summary"]["total_bytes"], 5_000);
        assert_eq!(doc["summary"]["count"], 2);
        // Absent rather than null where there is nothing to say, matching every other
        // optional field in this contract.
        assert!(doc["caches"][0].get("note").is_none());
        assert_eq!(doc["caches"][1]["note"], "hardlinked");
        assert_eq!(doc["caches"][0]["clear_command"], "go clean -modcache");
    }

    #[test]
    fn an_empty_cache_report_is_still_a_document() {
        // A machine with no package manager installed must produce a parseable zero, not
        // an absent `summary` a consumer would have to special-case.
        let doc = caches_document(&[], None, &[], None);
        assert_eq!(doc["summary"]["total_bytes"], 0);
        assert_eq!(doc["caches"].as_array().unwrap().len(), 0);
        assert_eq!(doc["containers"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn cache_clears_are_reported_beside_the_prune_total_not_inside_it() {
        let mut registry = crate::config::Registry {
            total_freed_bytes: 12_000_000_000,
            ..Default::default()
        };
        registry.record_cache_clear(6_000_000_000);

        let doc = stats_document(&registry, &[]);

        assert_eq!(doc["lifetime"]["bytes_freed"], 12_000_000_000u64);
        assert_eq!(doc["lifetime"]["cache_bytes_freed"], 6_000_000_000u64);
    }

    #[test]
    fn the_breakdowns_report_what_they_could_not_count() {
        use crate::config::PrunedDir;
        use crate::history::{Pass, PassRecord, Trigger};

        let registry = crate::config::Registry::default();
        let logged = Pass::Detailed(PassRecord {
            at: chrono::Utc::now(),
            trigger: Trigger::Scheduled,
            argv: vec!["run".to_string()],
            version: "1.17.0".to_string(),
            dirs: vec![PrunedDir {
                repo_path: std::path::PathBuf::from("/tmp/api"),
                bloat_dir: "node_modules".to_string(),
                adapter: "npm".to_string(),
                size_freed: 900,
                runtime: None,
            }],
        });
        // A pre-log pass, as `history::merged` reconstructs one: a total, and nothing to
        // attribute it to.
        let recovered = Pass::Summary {
            at: chrono::Utc::now() - chrono::Duration::days(1),
            bytes_freed: 100,
            dirs_removed: 1,
            repos_touched: 1,
            dirs: None,
        };

        let doc = stats_document(&registry, &[logged, recovered]);

        assert_eq!(doc["by_manager"]["managers"][0]["manager"], "npm");
        assert_eq!(doc["by_manager"]["managers"][0]["bytes_freed"], 900);
        assert_eq!(doc["by_manager"]["passes_not_counted"], 1);

        // All three triggers, and the one pass that has none accounted for separately.
        let triggers = doc["by_trigger"]["triggers"].as_array().unwrap();
        assert_eq!(triggers.len(), 3);
        let scheduled = triggers
            .iter()
            .find(|t| t["trigger"] == "scheduled")
            .unwrap();
        assert_eq!(scheduled["passes"], 1);
        assert_eq!(scheduled["bytes_freed"], 900);
        assert_eq!(doc["by_trigger"]["passes_not_counted"], 1);
    }

    #[test]
    fn container_disk_stays_out_of_the_cache_total() {
        use crate::commands::containers::{EngineReport, EngineState, Row};

        let docker = EngineReport {
            name: "docker",
            state: EngineState::Ready(vec![Row {
                kind: "Images".to_string(),
                total: Some(9),
                active: Some(2),
                bytes: Some(40_000_000_000),
                reclaimable: Some(38_000_000_000),
            }]),
        };
        let doc = caches_document(&[], None, std::slice::from_ref(&docker), None);

        // The whole point of the separate key. A consumer summing `summary.total_bytes`
        // is asking what `devp caches clear` could free, and 40 GB of images is not that
        // — dev-prune will never delete them.
        assert_eq!(doc["summary"]["total_bytes"], 0);
        assert_eq!(doc["containers"][0]["engine"], "docker");
        assert_eq!(doc["containers"][0]["total_bytes"], 40_000_000_000u64);
        assert_eq!(doc["containers"][0]["rows"][0]["kind"], "Images");
    }

    #[test]
    fn an_engine_that_did_not_answer_carries_no_zero() {
        use crate::commands::containers::{EngineReport, EngineState};

        let doc = containers_document(
            &[EngineReport {
                name: "docker",
                state: EngineState::Unavailable("daemon is not running".to_string()),
            }],
            &[],
        );

        assert_eq!(doc["command"], "caches containers");
        assert_eq!(doc["engines"][0]["available"], false);
        assert_eq!(doc["engines"][0]["reason"], "daemon is not running");
        // Absent, not zero: "dev-prune could not find out" and "Docker is holding
        // nothing" are different answers and a consumer must be able to tell them apart.
        assert!(doc["engines"][0].get("total_bytes").is_none());
        assert_eq!(doc["summary"]["total_bytes"], 0);
    }

    #[test]
    fn no_prune_command_reaches_the_json_contract() {
        use crate::commands::containers::{EngineReport, EngineState, Row};

        let doc = containers_document(
            &[EngineReport {
                name: "docker",
                state: EngineState::Ready(vec![Row {
                    kind: "Build Cache".to_string(),
                    total: Some(41),
                    active: Some(0),
                    bytes: Some(6_750_000_000),
                    reclaimable: Some(6_750_000_000),
                }]),
            }],
            &["kind-dev".to_string()],
        );

        // Deliberate: no field here should be one command substitution away from
        // `docker system prune --volumes`. The prune commands live in the human report.
        let text = serde_json::to_string(&doc).unwrap();
        assert!(!text.contains("prune"), "{text}");
        assert_eq!(doc["kubernetes_contexts"][0], "kind-dev");
        assert_eq!(doc["summary"]["reclaimable_bytes"], 6_750_000_000u64);
    }

    #[test]
    fn every_adapter_with_a_lockfile_has_a_fix_command() {
        for adapter in crate::adapters::get_all_adapters() {
            // venv, gradle, maven, swift, vcpkg, cmake_build, dotnet_build, the game
            // engines, zig, stack, cabal, sbt, nx_turbo, platformio and pycache verify without a
            // lockfile-sync step — see `lockfile_fix_command` for why each has
            // nothing mechanical to hand over.
            if matches!(
                adapter.name(),
                "venv"
                    | "gradle"
                    | "maven"
                    | "swift"
                    | "vcpkg"
                    | "cmake_build"
                    | "dotnet_build"
                    | "pycache"
                    | "godot"
                    | "unity"
                    | "unreal"
                    | "defold"
                    | "cocos"
                    | "zig"
                    | "stack"
                    | "cabal"
                    | "sbt"
                    | "nx_turbo"
                    | "platformio"
            ) {
                continue;
            }
            assert!(
                lockfile_fix_command(adapter.name()).is_some(),
                "{} has no fix command",
                adapter.name()
            );
        }
    }

    #[test]
    fn a_recommendation_carries_the_adapter_and_what_the_machine_lacks() {
        let mut doc = json!({});
        attach_recommendations(&mut doc, &[("gradle".to_string(), 2)]);
        let entry = &doc["recommendations"][0];
        assert_eq!(entry["adapter"], "gradle");
        assert_eq!(entry["setting"], "enable_gradle");
        assert_eq!(entry["repositories"], 2);
        // The facts depend on the machine running the test, so the shape is what is held:
        // an array, and a hint that exists only when something is missing.
        let missing = entry["tools_missing"]
            .as_array()
            .expect("an array, never absent");
        if missing.is_empty() {
            assert!(entry["install_hint"].is_null());
        }
    }

    #[test]
    fn no_recommendations_still_means_no_key() {
        let mut doc = json!({});
        attach_recommendations(&mut doc, &[]);
        assert!(doc.get("recommendations").is_none());
    }
}
