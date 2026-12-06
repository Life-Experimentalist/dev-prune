// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Handler for `dev-prune doctor`.
//
// One command that answers "why is this not doing what I expect". Without a path it
// checks the installation — binary, alias, PATH, config, integrations, package managers,
// registry, release check. With a path it checks that one repository and ends by naming
// the reason it would or would not be pruned right now.
//
// The plain doctor is read-only. A diagnostic that repairs things as it goes cannot be
// run twice to see whether the first run helped, so diagnosis and treatment are two
// separate invocations: the report names every finding it could repair, and `--fix` is
// the explicit second step that repairs them. `--fix` only mends what is already
// installed but broken — a missing or stale twin binary, hooks or a scheduler
// registered against a binary that no longer exists, a drifted hook chain, a missing
// `SKILL.md` export, registry entries whose repository is gone. It never installs an
// integration for the first time (`devp setup` and the individual commands are the
// opt-in for that), and it never touches an unreadable `registry.json`, because
// guessing at a config it cannot read is exactly what dev-prune refuses to do.
//
// Nothing here runs a package manager either: `enforce_lockfile` invokes `npm`,
// `cargo` and friends, which is minutes of work and, for the opted-in adapters, writes
// to tracked files. The doctor reports what it can see.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Utc;

use crate::adapters;
use crate::channel::Channel;
use crate::commands::hook::{self, HookState};
use crate::config::{PerRepoConfig, Prunable, Registry};
use crate::constants;
use crate::daemon;
use crate::engine::{self, BYTES_PER_MIB, SkipReason};
use crate::installs::{self, Install, same_binary, same_dir};
use crate::output;
use crate::scanner::{self, git};
use crate::setup;
use crate::workspace;

/// One repair `--fix` knows how to make. Every variant mends something that is already
/// installed but broken; none of them installs an integration for the first time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repair {
    /// The `dev-prune`/`devp` pair is missing a member, or the alias is stale.
    Twin,
    /// A managed `SKILL.md` copy is missing, or is from a different release.
    SkillFile,
    /// Installed hooks point at a deleted binary, or a chain has drifted.
    Hooks,
    /// The installed scheduler points at a deleted binary.
    Scheduler,
    /// The windowless scheduler binary (`devpw.exe`) is behind the running release.
    WindowlessTwin,
    /// Registered paths that no longer exist on disk.
    UnlinkMissing,
    /// Registered repositories whose `.devprune.json` cannot be parsed.
    RepoConfigs,
    /// Registered repositories Git refuses to open because of their owner on disk.
    GitOwnership,
}

/// Tally of everything the report flagged, so the verdict is derived from the same
/// lines the user just read rather than recomputed from scratch.
#[derive(Default)]
struct Findings {
    warnings: Vec<String>,
    problems: Vec<String>,
    /// Repairs `--fix` would make, in the order their findings were reported.
    fixes: Vec<Repair>,
    /// Indices into `problems` that one of `fixes` addresses, so the repair verdict can
    /// tell "fixed by the pass that just ran" apart from "still needs a human".
    fixable_problems: Vec<usize>,
    /// The subset of `fixes` whose finding was a problem rather than a warning. A repair
    /// from this list that does not actually land leaves the problem standing, and the
    /// exit code has to say so.
    problem_repairs: Vec<Repair>,
}

impl Findings {
    /// A check that passed.
    fn ok(&mut self, label: &str, detail: &str) {
        output::clear_of_waiting_line(|| println!("  {label:<22} {} {detail}", "✓".green()));
    }

    /// Something to be aware of that is not stopping anything working.
    fn warn(&mut self, label: &str, detail: &str) {
        output::clear_of_waiting_line(|| println!("  {label:<22} {} {detail}", "!".yellow()));
        self.warnings.push(format!("{label}: {detail}"));
    }

    /// Something that is actually broken.
    fn problem(&mut self, label: &str, detail: &str) {
        output::clear_of_waiting_line(|| println!("  {label:<22} {} {detail}", "✗".red()));
        self.problems.push(format!("{label}: {detail}"));
    }

    /// Record that the most recent `warn` is one `--fix` can repair.
    fn fixable(&mut self, repair: Repair) {
        if !self.fixes.contains(&repair) {
            self.fixes.push(repair);
        }
    }

    /// Record that the most recent `problem` is one `--fix` can repair.
    ///
    /// Called immediately after the `problem` it belongs to, so the index bookkeeping
    /// stays next to the finding it describes.
    fn fixable_problem(&mut self, repair: Repair) {
        self.fixable(repair);
        if !self.problem_repairs.contains(&repair) {
            self.problem_repairs.push(repair);
        }
        if let Some(last) = self.problems.len().checked_sub(1)
            && !self.fixable_problems.contains(&last)
        {
            self.fixable_problems.push(last);
        }
    }

    /// A fact with no verdict attached.
    fn note(&self, label: &str, detail: &str) {
        output::clear_of_waiting_line(|| println!("  {label:<22}   {detail}"));
    }

    fn section(&self, title: &str) {
        output::clear_of_waiting_line(|| {
            println!();
            println!("{}", title.bold());
        });
    }
}

// `colored` is used through these three, so the trait import stays local to the file.
use colored::Colorize as _;

/// Run the `doctor` command.
///
/// `path` is whatever the user typed, already tilde-expanded. `None` means the global
/// installation; `Some(".")` is an ordinary path like any other. `fix` applies the
/// repairs the installation check found; clap refuses `--fix` alongside a path, because
/// the repository check has nothing it could safely repair.
pub fn run(path: Option<&str>, fix: bool) -> Result<()> {
    match path {
        Some(p) => check_repository(p),
        None => check_installation(fix),
    }
}

/// Print the verdict and pick the exit code.
///
/// Warnings exit `0`. A doctor that fails the build because the scheduler is not
/// installed is a doctor people stop running; only the things that stop dev-prune doing
/// its job are worth a non-zero status.
fn verdict(f: &Findings, all_clear: &str, headline: Option<&str>) -> Result<()> {
    f.section("Verdict");

    if let Some(line) = headline {
        println!("  {line}");
        println!();
    }

    if f.problems.is_empty() && f.warnings.is_empty() {
        output::print_success(all_clear);
        return Ok(());
    }

    for w in &f.warnings {
        println!("  {} {w}", "!".yellow());
    }
    for p in &f.problems {
        println!("  {} {p}", "✗".red());
    }

    if !f.fixes.is_empty() {
        println!();
        println!(
            "  {} of these can be repaired automatically — run `devp doctor --fix`.",
            f.fixes.len()
        );
    }

    println!();
    println!("  Troubleshooting: {}", constants::TROUBLESHOOTING_URL);

    if f.problems.is_empty() {
        println!();
        output::print_info(&format!(
            "{} {} — nothing broken.",
            f.warnings.len(),
            output::plural(f.warnings.len(), "warning", "warnings")
        ));
        return Ok(());
    }

    anyhow::bail!(
        "{} {} found.",
        f.problems.len(),
        output::plural(f.problems.len(), "problem", "problems")
    )
}

// ---------------------------------------------------------------------------
// Global installation
// ---------------------------------------------------------------------------

fn check_installation(fix: bool) -> Result<()> {
    output::print_header("dev-prune doctor");
    let mut f = Findings::default();

    // One waiting line for the whole report, renamed as each check starts. Asking the OS
    // scheduler and probing every package manager each take seconds on a busy machine,
    // and the findings print as they land, so without this the report stops mid-page
    // with nothing to say whether it is still working. The findings print through
    // `clear_of_waiting_line`, so they land above the line instead of through it.
    let waiting = output::Waiting::start(true, "Checking the dev-prune binary");
    check_binary(&mut f);
    waiting.say("Checking how devp was installed");
    check_install_channel(&mut f);
    waiting.say("Looking for other copies of devp");
    check_other_copies(&mut f);
    waiting.say("Reading the configuration");
    let registry = check_configuration(&mut f);
    check_registry_writer(&mut f);
    waiting.say("Asking the scheduler and Git for their hooks");
    check_integrations(&mut f, registry.as_ref());
    // One scan for the two sections that need it. It sizes every registered repository,
    // which is by far the slowest part of this command. It draws its own progress bar,
    // and two live lines cannot share the terminal, so the waiting line steps aside.
    drop(waiting);
    let scan = registry
        .as_ref()
        .filter(|r| r.repo_count() > 0)
        .map(scan_registry)
        .unwrap_or_default();
    let waiting = output::Waiting::start(true, "Asking each package manager for its version");
    check_package_managers(&mut f, registry.as_ref(), &scan);
    waiting.say("Checking the registry");
    check_registry_health(&mut f, registry.as_ref(), &scan);
    waiting.say("Checking for a newer release");
    check_release_state(&mut f, registry.as_ref());
    check_cache_limit(&mut f, registry.as_ref());
    drop(waiting);

    if fix && !f.fixes.is_empty() {
        return apply_repairs(&f, registry.as_ref());
    }
    if fix {
        // `--fix` with nothing repairable falls through to the ordinary verdict: what
        // remains (if anything) needs a human, and saying which things is the verdict's
        // whole job.
        return verdict(&f, "Everything checks out — nothing to repair.", None);
    }
    verdict(&f, "Everything checks out.", None)
}

/// Apply every repair the diagnosis recorded, then give the repair verdict.
///
/// Each repair goes through the same `setup::ensure_*` passes the automatic setup uses,
/// so a repair can never do something the setup pass would not — and like that pass,
/// each one re-checks the state itself before touching anything, so a finding that
/// healed between diagnosis and repair reports "already in place" rather than being
/// re-applied.
///
/// `DEV_PRUNE_NO_AUTO_SETUP` disables every self-installation path, and the repairs
/// that write outside the config directory — the twin binary, the git hooks, the OS
/// scheduler — are exactly that, so with the variable set they are skipped and named.
/// Bookkeeping inside dev-prune's own config directory (the `SKILL.md` export, dead
/// registry entries) is not an installation and still runs.
///
/// Exit code: `0` unless a repair failed outright, a *problem*-level finding was left
/// unrepaired, or a problem remains that no repair addresses. A skipped repair whose
/// finding was only a warning (the twin is a running executable) exits `0` like any
/// other warning — the report says what to do, and nothing is more broken than it
/// already was.
fn apply_repairs(f: &Findings, registry: Option<&Registry>) -> Result<()> {
    f.section("Repairs");

    let ok = |label: &str, detail: &str| println!("  {label:<22} {} {detail}", "✓".green());
    let skipped = |label: &str, detail: &str| println!("  {label:<22} {} {detail}", "!".yellow());
    let failed_line = |label: &str, detail: &str| println!("  {label:<22} {} {detail}", "✗".red());

    let chain = registry
        .map(|r| r.settings.auto_hooks_chain)
        .unwrap_or(false);
    let interval = registry
        .map(|r| r.settings.check_interval_days)
        .unwrap_or(constants::DEFAULT_CHECK_INTERVAL_DAYS);
    let installs_off = setup::no_auto_setup_requested();

    let mut repaired = 0usize;
    let mut failures = 0usize;
    let mut attention = 0usize;
    // Problems whose repair was skipped rather than failed. Failures already count
    // toward the exit code; a skipped problem has to as well, because the breakage the
    // diagnosis reported is still there.
    let mut skipped_problems = 0usize;

    for repair in &f.fixes {
        let is_problem = f.problem_repairs.contains(repair);
        let (label, manual) = match repair {
            Repair::Twin => ("Binary pair", "run `dev-prune setup` yourself"),
            Repair::SkillFile => ("SKILL.md", "run `devp skill` yourself"),
            Repair::Hooks => ("Git hooks", "run `devp hook install` yourself"),
            Repair::Scheduler => ("Scheduler", "run `devp daemon install` yourself"),
            Repair::WindowlessTwin => ("Scheduler binary", "run `devp update --install` yourself"),
            Repair::UnlinkMissing => {
                // The guard is dropped inside `stamp_missing_entries` before the unlink
                // below, which takes the lock itself and would otherwise find it held by
                // this very process.
                let stamped = stamp_missing_entries();
                match stamped.and_then(|()| crate::commands::link::run_unlink_missing()) {
                    Ok(()) => repaired += 1,
                    Err(e) => {
                        failed_line("Registry", &format!("{e:#}"));
                        failures += 1;
                    }
                }
                continue;
            }
            Repair::GitOwnership => ("Git ownership", "run `devp trust --fix-ownership` yourself"),
            Repair::RepoConfigs => {
                match heal_repo_configs() {
                    Ok(healed) => {
                        ok(
                            "Repo configs",
                            &format!(
                                "{healed} unreadable `.devprune.json` {} replaced with defaults — \
                                 the broken originals are kept beside them as \
                                 `.devprune.json.broken`",
                                output::plural(healed, "file", "files")
                            ),
                        );
                        repaired += 1;
                    }
                    Err(e) => {
                        failed_line("Repo configs", &format!("{e:#}"));
                        failures += 1;
                    }
                }
                continue;
            }
        };
        // These write outside the config directory, which is precisely what the
        // variable exists to forbid.
        if installs_off
            && matches!(
                repair,
                Repair::Twin
                    | Repair::Hooks
                    | Repair::Scheduler
                    | Repair::WindowlessTwin
                    | Repair::GitOwnership
            )
        {
            skipped(
                label,
                &format!("{} is set — {manual}", setup::ENV_NO_AUTO_SETUP),
            );
            attention += 1;
            if is_problem {
                skipped_problems += 1;
            }
            continue;
        }
        let outcome = match repair {
            Repair::Twin => setup::ensure_alias(),
            // The agent's own skills directory is outside the config directory, so with
            // installs off only the export is repaired.
            Repair::SkillFile if installs_off => setup::ensure_skill_file(),
            Repair::SkillFile => setup::ensure_skill_copies(),
            Repair::Hooks => setup::ensure_hooks(chain),
            Repair::Scheduler => setup::ensure_daemon(interval),
            Repair::WindowlessTwin => crate::commands::update::repair_windowless_twins(),
            Repair::GitOwnership => repair_git_ownership(registry),
            Repair::UnlinkMissing | Repair::RepoConfigs => unreachable!("handled above"),
        };
        match outcome {
            setup::Outcome::Installed => {
                ok(label, "repaired");
                repaired += 1;
            }
            setup::Outcome::AlreadyPresent => {
                ok(label, "already in place");
                repaired += 1;
            }
            setup::Outcome::Skipped(why) => {
                skipped(label, &why);
                attention += 1;
                if is_problem {
                    skipped_problems += 1;
                }
            }
            setup::Outcome::Failed(why) => {
                failed_line(label, &why);
                failures += 1;
            }
        }
    }

    f.section("Verdict");
    let unfixable: Vec<&String> = f
        .problems
        .iter()
        .enumerate()
        .filter(|(i, _)| !f.fixable_problems.contains(i))
        .map(|(_, p)| p)
        .collect();
    for p in &unfixable {
        println!("  {} {p} (not auto-repairable)", "✗".red());
    }
    if !unfixable.is_empty() {
        println!();
        println!("  Troubleshooting: {}", constants::TROUBLESHOOTING_URL);
    }
    println!();
    output::print_info(&format!(
        "{repaired} repaired, {attention} skipped, {failures} failed. \
         Run `devp doctor` to confirm."
    ));

    let unresolved = failures + skipped_problems + unfixable.len();
    if unresolved > 0 {
        anyhow::bail!(
            "{unresolved} {} could not be repaired.",
            output::plural(unresolved, "finding", "findings")
        );
    }
    Ok(())
}

fn check_binary(f: &mut Findings) {
    f.section("Installation");
    f.note("Version", constants::VERSION);

    // A 32-bit build runs fine on a 64-bit machine, so this is a warning and never a
    // problem — but nothing else on the machine would ever mention it, and the only
    // symptom is a 4 GB address-space ceiling and a slower binary.
    match crate::native_arch_if_emulated() {
        Some(native) => f.warn(
            "Architecture",
            &format!(
                "this is the {} build, but the machine is {native} — reinstall to get the \
                 native one: `devp update`",
                std::env::consts::ARCH
            ),
        ),
        None => f.ok("Architecture", std::env::consts::ARCH),
    }

    let Ok(exe) = std::env::current_exe() else {
        f.warn("Executable", "the running binary's own path is unavailable");
        return;
    };
    f.note("Executable", &output::clean_path(&exe));

    let Some(dir) = exe.parent() else { return };

    // The pair is one binary under two names, and either one can be the one running
    // right now. Looking for `devp` unconditionally made this check vacuous whenever
    // the user typed `devp doctor` — the file being looked for was the file doing the
    // looking, so it always "passed". Look for whichever name is *not* running.
    let running = if exe
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case("devp"))
    {
        "devp"
    } else {
        "dev-prune"
    };
    let twin_stem = if running == "devp" {
        "dev-prune"
    } else {
        "devp"
    };
    let twin = dir.join(if cfg!(windows) {
        format!("{twin_stem}.exe")
    } else {
        twin_stem.to_string()
    });
    if !twin.exists() {
        // The npm package is the one delivery that provides the second name without a
        // second file: it declares both commands in its own `bin` map and each client
        // writes a launcher for each. The directory being searched here is the platform
        // package, which is not on `PATH` at all, and anything written into it would be
        // discarded by the next global install — so a missing file here costs nothing
        // and there is nothing to repair. True of every client that installs that
        // package, not of npm alone.
        let channel = crate::channel::Channel::detect();
        if matches!(
            channel,
            crate::channel::Channel::Npm
                | crate::channel::Channel::Bun
                | crate::channel::Channel::Pnpm
                | crate::channel::Channel::Yarn
        ) {
            f.ok(
                twin_stem,
                &format!("provided by {} as a command of its own", channel.label()),
            );
        } else {
            f.warn(
                twin_stem,
                &format!("not installed next to {running} — run `{running} setup`"),
            );
            // Either name may recreate a twin that is missing outright.
            f.fixable(Repair::Twin);
        }
    } else {
        // Compared by build stamp when both sides carry one: `cargo install` links the
        // two names as separate images, so byte equality reports a healthy pair as
        // stale. The stamp is the fact actually being checked. Byte comparison remains
        // the fallback for copies built before stamping existed.
        let stamp = |p: &Path| {
            std::fs::read(p)
                .ok()
                .and_then(|b| crate::commands::trust::version_from_stamp(&b))
        };
        match (stamp(&exe), stamp(&twin)) {
            (Some(exe_v), Some(twin_v)) if exe_v == twin_v => {
                f.ok(twin_stem, &output::clean_path(&twin));
            }
            (Some(exe_v), Some(twin_v)) => {
                f.warn(
                    twin_stem,
                    &format!(
                        "{} is v{twin_v} while {} is v{exe_v}, so the stale name \
                         silently runs a different version. `dev-prune setup` refreshes \
                         `devp` from the canonical `dev-prune`.",
                        output::clean_path(&twin),
                        output::clean_path(&exe)
                    ),
                );
                // `ensure_alias` copies the canonical `dev-prune` over `devp`, so the
                // repair is offered only from the canonical side, and only when that
                // direction does not reinstall the older of the two versions.
                if running == "dev-prune"
                    && crate::commands::update::compare_versions(&exe_v, &twin_v)
                        != Some(std::cmp::Ordering::Less)
                {
                    f.fixable(Repair::Twin);
                }
            }
            _ if same_binary(&exe, &twin) => {
                f.ok(twin_stem, &output::clean_path(&twin));
            }
            _ => {
                // An upgrade that could not replace a running executable leaves exactly
                // this state, and the stale name silently runs the previous version
                // from then on.
                f.warn(
                    twin_stem,
                    &format!(
                        "{} is not the same binary as {} — one of the pair is stale and \
                         silently runs a different version. `dev-prune setup` refreshes `devp` \
                         from the canonical `dev-prune`.",
                        output::clean_path(&twin),
                        output::clean_path(&exe)
                    ),
                );
                // Only the canonical `dev-prune` may overwrite a differing twin — `devp`
                // refreshing `dev-prune` could reinstall the version an upgrade just replaced.
                // So this is repairable only from the canonical side.
                if running == "dev-prune" {
                    f.fixable(Repair::Twin);
                }
            }
        }
    }

    check_windowless_twin(f);

    let sep = if cfg!(windows) { ';' } else { ':' };
    let on_path = std::env::var("PATH")
        .unwrap_or_default()
        .split(sep)
        .any(|p| !p.is_empty() && same_dir(Path::new(p), dir));
    if on_path {
        f.ok("PATH", &output::clean_path(dir));
    } else if crate::pathenv::is_reachable(dir) {
        // The persisted side — the user PATH in the registry on Windows, the
        // `~/.local/bin` link on Unix — already makes new shells find `devp`; only
        // this shell, started before `setup` ran, is missing it. Warning here in the
        // very next command after a successful setup taught people the setup had
        // failed, and the "fix" it named was the command they had just run.
        f.ok(
            "PATH",
            &format!(
                "{} is not on this shell's PATH, but terminals opened from now on \
                 will find `devp` — this shell predates the change",
                output::clean_path(dir)
            ),
        );
    } else {
        // A warning, not a problem: the binary demonstrably runs — doctor is it
        // running. Off PATH is a convenience gap (portable installs, cargo target
        // dirs), not breakage, and exit 1 here would fail CI on a healthy install.
        f.warn(
            "PATH",
            &format!(
                "{} is not on PATH — `devp` will not resolve in a new shell. \
                 `dev-prune setup` adds it.",
                output::clean_path(dir)
            ),
        );
    }
}

/// Whether the windowless scheduler binary matches the running release.
///
/// `devpw.exe` is a separate `[[bin]]` image the scheduled task runs, so nothing the
/// console-pair check sees covers it: the pair can be fully current while every
/// scheduled pass still runs a release from months ago, and nothing on the machine
/// says so. Drift is a problem when the installed scheduler actually names a
/// `devpw.exe` (the stale copy runs unattended every night) and a warning otherwise.
/// Only existing files are checked: an installation without a twin is not missing one,
/// which is also what makes this compile everywhere rather than behind `cfg(windows)`.
/// No other platform ever has the file, so elsewhere the loop finds nothing.
fn check_windowless_twin(f: &mut Findings) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(managed) = setup::managed_exe_path()
        && let Some(dir) = managed.parent()
    {
        candidates.push(dir.join(constants::WINDOWS_WINDOWLESS_BIN));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let path = dir.join(constants::WINDOWS_WINDOWLESS_BIN);
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    }
    let scheduler_runs_devpw = crate::daemon::registered_exe_path().is_some_and(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(constants::WINDOWS_WINDOWLESS_BIN))
    });
    for twin in candidates {
        if !twin.is_file() {
            continue;
        }
        let stamped = std::fs::read(&twin)
            .ok()
            .and_then(|b| crate::commands::trust::version_from_stamp(&b));
        match stamped {
            Some(v) if v == constants::VERSION => {
                f.ok("Scheduler binary", &output::clean_path(&twin));
            }
            found => {
                let held = match &found {
                    Some(v) => format!("is v{v}"),
                    None => "has no readable build stamp (built before 1.17.0)".to_string(),
                };
                let detail = format!(
                    "{} {held} while this binary is v{}. The scheduled pass runs \
                     whatever that file is, so it can silently run old code every \
                     night. `devp update --install` brings it forward.",
                    output::clean_path(&twin),
                    constants::VERSION
                );
                if scheduler_runs_devpw {
                    f.problem("Scheduler binary", &detail);
                    f.fixable_problem(Repair::WindowlessTwin);
                } else {
                    f.warn("Scheduler binary", &detail);
                    f.fixable(Repair::WindowlessTwin);
                }
            }
        }
    }
}

/// Name the package manager that installed this copy, and the commands that upgrade and
/// remove it through that manager.
///
/// Never a warning. Every channel here is a supported one and an unrecognised location is
/// a perfectly valid way to run a binary — this reports what is true so the next question
/// ("how do I update this?") has an answer on the same screen, rather than sending the
/// user to guess between six install methods they may not remember choosing.
fn check_install_channel(f: &mut Findings) {
    let channel = Channel::detect();
    let detail = match (channel.upgrade_command(), channel.uninstall_command()) {
        (Some(upgrade), Some(uninstall)) => {
            format!(
                "{} — upgrade `{upgrade}`, remove `{uninstall}`",
                channel.label()
            )
        }
        // The installer's own copy: `devp uninstall` removes it, so there is no manager
        // command to name.
        (Some(upgrade), None) => format!("{} — upgrade `{upgrade}`", channel.label()),
        _ => format!(
            "{} — `devp update --install` still upgrades it in place",
            channel.label()
        ),
    };
    f.ok("Install channel", &detail);

    // Only for the copy the receipt actually describes. Any other channel's binary would
    // be shown a date belonging to a different file, which is worse than no date.
    if channel == Channel::Installer
        && let Some(receipt) = crate::receipt::load()
    {
        f.ok("Install receipt", &crate::receipt::summary(&receipt));
    }
}

/// Find every *other* `dev-prune` on the machine and report the ones running a
/// different version.
///
/// dev-prune ships through five channels and each one keeps its own copy. Upgrading via
/// `devp update --install` replaces the copy that matters — the managed one the hooks
/// and the scheduler invoke — plus the running copy's directory and cargo's `bin`, and
/// deliberately leaves every other channel's file alone, because rewriting another
/// manager's directory is how installations end up unrepairable. The cost of that
/// choice is a stale binary sitting on `PATH`, and if it
/// comes first the user types `devp` and silently gets the old release, with every
/// symptom pointing at dev-prune rather than at which copy answered.
///
/// So the copies are named. Nothing is deleted here: the search lives in
/// [`installs::discover`], shared with `devp installs`, which lists every copy and
/// removes the extras through the manager that installed each one.
fn check_other_copies(f: &mut Findings) {
    let found = installs::discover_machine();
    apply_install_report(
        f,
        summarize_installs(
            &found.installs,
            found.scheduler.as_deref(),
            found.hook.as_deref(),
        ),
    );
}

/// Say so when `registry.json` was last written by a newer devp than this one.
///
/// Every command that would save refuses in that case (see `Registry::save_to`), and the
/// refusal message sends the user here. Silence from the doctor would leave them with a
/// pointer to nowhere. A warning, never a problem: reads still work and nothing is broken.
fn check_registry_writer(f: &mut Findings) {
    let Ok(path) = Registry::registry_path() else {
        return;
    };
    let Some(found) = Registry::written_by_at(&path) else {
        return;
    };
    if let Some(line) = newer_registry_line(&found, constants::VERSION) {
        f.warn("Registry writer", &line);
    }
}

fn newer_registry_line(found: &str, this: &str) -> Option<String> {
    (crate::commands::update::compare_versions(found, this) == Some(Ordering::Greater)).then(|| {
        format!(
            "registry.json was last written by devp {found}, this is {this}. Commands \
                 that change it refuse until this install is updated or removed; \
                 `devp status` and the other read-only commands still work. The \"Other \
                 copies\" line shows where each install lives."
        )
    })
}

/// What the install list says. Split from the printing so the wording and the counting can
/// be tested against a list a test made up, without a machine full of package managers.
#[derive(Debug, PartialEq, Eq)]
enum InstallReport {
    /// Nothing besides the running binary, or nothing that states a version.
    Single,
    /// Several places, one release. Worth a line, not worth a warning: they behave alike.
    SameVersion(String),
    /// More than one release. Each can rewrite `registry.json` and the scheduler and hooks
    /// call only one of them, so this is the case that surprises people.
    Mixed(String),
}

fn version_text((major, minor, patch): (u64, u64, u64)) -> String {
    format!("v{major}.{minor}.{patch}")
}

/// Which install a path the scheduler or the hooks call belongs to: the same file, or the
/// install beside it, because the scheduler may run the windowless twin.
fn describe_target(target: Option<&Path>, installs: &[Install]) -> String {
    let Some(target) = target else {
        return "could not be read".to_string();
    };
    let version = installs::owner_of(installs, target).and_then(|i| installs[i].version);
    match version {
        Some(version) => format!("{} ({})", output::clean_path(target), version_text(version)),
        None => output::clean_path(target),
    }
}

fn summarize_installs(
    installs: &[Install],
    scheduler: Option<&Path>,
    hook: Option<&Path>,
) -> InstallReport {
    // A file that cannot state a version is far more likely to be something else entirely
    // (a shell wrapper, a package-manager proxy that refuses to run under another name)
    // than a dev-prune, so it takes no part in the comparison. `devp installs` still
    // lists it, as "version unknown".
    let known: Vec<(&Install, installs::Version)> = installs
        .iter()
        .filter_map(|i| i.version.map(|v| (i, v)))
        .collect();
    if known.len() < 2 {
        return InstallReport::Single;
    }
    let mut versions: Vec<installs::Version> = known.iter().map(|(_, v)| *v).collect();
    versions.sort_unstable();
    versions.dedup();

    if versions.len() == 1 {
        let places: Vec<String> = known
            .iter()
            .map(|(i, _)| output::clean_path(&i.path))
            .collect();
        return InstallReport::SameVersion(format!(
            "{} places, all {}: {}. `devp installs` lists them.",
            known.len(),
            version_text(versions[0]),
            places.join("; ")
        ));
    }

    let listed: Vec<String> = known
        .iter()
        .map(|(i, version)| {
            if i.roles.running {
                format!(
                    "{} ({}, running now)",
                    output::clean_path(&i.path),
                    version_text(*version)
                )
            } else {
                stale_copy_line(&i.path, *version, i.channel)
            }
        })
        .collect();
    InstallReport::Mixed(format!(
        "{} different releases installed: {}. The scheduled task runs {}; the git hook \
         shims call {}. Keep one and remove the others: `devp installs` lists every copy \
         and `devp installs clean` removes the extras one confirmed step at a time, \
         through whatever installed each. Two releases sharing one registry is how a \
         newer one's data gets rewritten by an older one.",
        versions.len(),
        listed.join("; "),
        describe_target(scheduler, installs),
        describe_target(hook, installs),
    ))
}

fn apply_install_report(f: &mut Findings, report: InstallReport) {
    match report {
        InstallReport::Single => {
            f.ok("Other copies", "none on PATH running a different version");
        }
        InstallReport::SameVersion(text) => f.note("Other copies", &text),
        InstallReport::Mixed(text) => f.warn("Other copies", &text),
    }
}

/// One line of the "Other copies" warning: where the copy is, which release it is, and
/// the command that removes it *through whatever put it there*.
///
/// Naming that command per copy is the whole value of the finding. "Remove each through
/// the manager that installed it" is true and useless: the reason a second copy goes
/// unnoticed for months is precisely that nobody remembers installing it, so the
/// instruction to remember is the one thing the user cannot follow.
fn stale_copy_line(path: &Path, version: (u64, u64, u64), channel: Channel) -> String {
    let (major, minor, patch) = version;
    // The upgrade comes first: a stale copy is usually one the user still wants, just on
    // the current release, and "remove" alone sent them to uninstall the binary they type.
    let remedy = match (channel.upgrade_command(), channel.uninstall_command()) {
        (Some(up), Some(cmd)) => format!(
            "from {}, upgrade with `{up}` or remove with `{cmd}`",
            channel.label()
        ),
        (None, Some(cmd)) => format!("from {}, remove with `{cmd}`", channel.label()),
        // The two channels that have no manager to ask. A copy inside the managed
        // directory never reaches here — `binaries_in` skips that directory outright
        // — but a second directory shaped like the installer's still can.
        (_, None) if channel == Channel::Installer => {
            "left by the install script, remove with `devp uninstall`".to_string()
        }
        (_, None) => "no package manager owns it; delete the file yourself".to_string(),
    };
    format!(
        "{} (v{major}.{minor}.{patch}, {remedy})",
        output::clean_path(path)
    )
}

/// Read the config directory and validate every stored setting.
///
/// Returns `None` when the registry cannot be read, which is the one failure that makes
/// every later section meaningless — they all need the settings.
fn check_configuration(f: &mut Findings) -> Option<Registry> {
    f.section("Configuration");

    let dir = match Registry::config_dir() {
        Ok(d) => d,
        Err(e) => {
            f.problem("Config directory", &format!("cannot be resolved: {e}"));
            return None;
        }
    };
    f.note("Config directory", &output::clean_path(&dir));
    if std::env::var(constants::ENV_CONFIG_DIR_OVERRIDE).is_ok() {
        f.note(
            "",
            &format!("(set by {})", constants::ENV_CONFIG_DIR_OVERRIDE),
        );
    }

    let path = dir.join(constants::REGISTRY_FILENAME);
    if !path.exists() {
        // Not a fault. Absent configuration means defaults, which is the documented
        // behaviour — it is an unreadable one that dev-prune refuses to guess about.
        f.ok("registry.json", "not created yet — defaults apply");
        return Some(Registry::default());
    }

    let registry = match Registry::load_from(&path) {
        Ok(r) => r,
        Err(e) => {
            f.problem(
                "registry.json",
                &format!(
                    "{} — dev-prune refuses to guess at a config it cannot read. \
                     Fix the syntax, or delete the file to start from defaults.",
                    root_cause(&e)
                ),
            );
            return None;
        }
    };

    f.ok(
        "registry.json",
        &format!(
            "readable — {} {} registered",
            registry.repo_count(),
            output::plural(registry.repo_count(), "repository", "repositories")
        ),
    );

    let invalid = crate::commands::config::invalid_settings(&registry.settings);
    if invalid.is_empty() {
        f.ok(
            "Settings",
            &format!(
                "all {} within range",
                crate::commands::config::setting_count()
            ),
        );
    } else {
        for (key, why) in &invalid {
            f.problem("Settings", &format!("{key}: {why}"));
        }
    }

    Some(registry)
}

fn check_integrations(f: &mut Findings, registry: Option<&Registry>) {
    f.section("Integrations");

    match setup::skill_path() {
        Ok(p) if p.exists() => {
            // Present is not the same as current. A copy left behind by an earlier
            // release reads as a working install and answers questions about flags
            // that were removed two versions ago.
            let stale = setup::stale_skill_copies();
            if stale.is_empty() {
                f.ok("SKILL.md", &output::clean_path(&p));
            } else {
                let paths: Vec<String> = stale.iter().map(output::clean_path).collect();
                f.warn(
                    "SKILL.md",
                    &format!(
                        "not from v{} — run `devp skill`: {}",
                        constants::VERSION,
                        paths.join(", ")
                    ),
                );
                f.fixable(Repair::SkillFile);
            }
        }
        _ => {
            f.warn("SKILL.md", "not exported — run `devp skill`");
            f.fixable(Repair::SkillFile);
        }
    }

    if crate::commands::icon::is_registered() {
        f.ok("File icons", "registered with the file manager");
    } else {
        f.warn("File icons", "not registered — run `devp icon`");
    }

    if !hook::git_available() {
        f.warn(
            "Git hooks",
            "git is not on PATH, so repositories cannot auto-register",
        );
    } else {
        match hook::state() {
            // Reported before the target check because it is the worse of the two: a
            // hook set installed before 1.4.0 looks perfectly healthy from here — the
            // files exist and name a live binary — while Git, which reads
            // `core.hooksPath` instead of `.git/hooks`, is silently running none of the
            // repository's own hooks.
            Ok(HookState::Active) if hook::shims_incomplete() => {
                f.warn(
                    "Git hooks",
                    concat!(
                        "active, but installed without passthrough shims — ",
                        "every repository's own `.git/hooks` is being ignored ",
                        "machine-wide. `devp hook install` rewrites them to forward."
                    ),
                );
                f.fixable(Repair::Hooks);
            }
            Ok(HookState::Active) => check_hook_target(f, "active"),
            Ok(HookState::Absent) => f.warn("Git hooks", "not installed — run `devp hook install`"),
            Ok(HookState::Chained { previous, drifted }) if drifted.is_empty() => {
                check_hook_target(f, &format!("active, chained to `{previous}`"))
            }
            Ok(HookState::Chained { previous, drifted }) => {
                f.warn(
                    "Git hooks",
                    &format!(
                        "chained to `{previous}`, but {} not forwarded ({}) — \
                         re-run `devp hook install --chain`",
                        drifted.len(),
                        drifted.join(", ")
                    ),
                );
                // The chain is installed and merely out of date; reinstalling it is the
                // same repair the automatic setup pass makes.
                f.fixable(Repair::Hooks);
            }
            Ok(HookState::Foreign(p)) => f.warn(
                "Git hooks",
                &format!(
                    "core.hooksPath belongs to `{p}` — install in front of it with \
                     `devp hook install --chain`"
                ),
            ),
            Err(e) => f.warn("Git hooks", &format!("state unknown ({e})")),
        }
    }

    match daemon::daemon_status() {
        Ok(daemon::DaemonStatus::Installed) => {
            // A task pointing at a deleted binary is re-registered whole, so listing
            // what else differs about it would only repeat the fix.
            if !check_scheduler_target(f) {
                check_scheduler_definition(
                    f,
                    registry.map_or(constants::DEFAULT_CHECK_INTERVAL_DAYS, |r| {
                        r.settings.check_interval_days
                    }),
                );
            }
        }
        Ok(daemon::DaemonStatus::NotInstalled) => f.warn(
            "Scheduler",
            "not installed — nothing prunes on its own. `devp daemon install` adds it.",
        ),
        Ok(daemon::DaemonStatus::Unknown(why)) => f.warn("Scheduler", &why),
        Err(e) => f.warn("Scheduler", &format!("state unknown ({e})")),
    }

    check_last_scheduled_pass(f);

    if let Some(r) = registry {
        f.note(
            "Automatic setup",
            &format!(
                "auto_setup={} auto_hooks={} auto_daemon={}",
                r.settings.auto_setup, r.settings.auto_hooks, r.settings.auto_daemon
            ),
        );
    }

    // Said out loud, because "auto_setup = true" next to integrations that never install
    // is a contradiction the user has no other way to explain.
    if let Some(why) = setup::unattended_environment() {
        f.note("", &format!("unattended installation is off because {why}"));
    }
    // The same presence test the suppression itself uses — `=true`, `=0` and even an
    // empty value all switch setup off, so all of them must be reported here.
    if setup::no_auto_setup_requested() {
        f.note(
            "",
            &format!(
                "{} is set — nothing installs by itself. `devp setup` still works.",
                setup::ENV_NO_AUTO_SETUP
            ),
        );
    }
}

/// Report an installed integration, and whether the binary it will run is still there.
///
/// An installed scheduler and an installed hook are both silent by construction — the
/// scheduled task has no console and the hook throws its own output away — so a recorded
/// path that has since been deleted produces no symptom whatsoever. Every interval, the
/// task fails instantly; every commit, the hook does nothing. This is the only place that
/// says so.
///
/// The path goes stale when the integration is installed from somewhere temporary:
/// `npx dev-prune`, `uvx dev-prune`, or a `target/debug` build during development. Those
/// no longer record the temporary path (see `setup::stable_exe_path`), but entries
/// registered before that are still out there, and a user can always delete the binary
/// out from under a perfectly ordinary install.
fn report_integration_target(
    f: &mut Findings,
    label: &str,
    installed: &str,
    recorded: Option<std::path::PathBuf>,
    repair: &str,
) -> bool {
    match recorded {
        // Nothing to report: the entry is unreadable on this machine, which is not
        // evidence of a problem. Saying so would be a warning nobody can act on.
        None => f.ok(label, installed),
        Some(path) if path.is_file() => f.ok(
            label,
            &format!("{installed} — {}", output::clean_path(&path)),
        ),
        Some(path) => {
            f.problem(
                label,
                &format!(
                    "registered, but `{}` no longer exists — it never runs. {repair}",
                    output::clean_path(&path)
                ),
            );
            return true;
        }
    }
    false
}

/// What the last scheduled pass did. A warning at most: the pass is history, and a
/// repository it could not prune is not a broken installation.
fn check_last_scheduled_pass(f: &mut Findings) {
    let Some(report) = crate::scheduler_log::last_pass() else {
        f.note("Last scheduled pass", "none recorded yet");
        return;
    };
    if report.needs_attention() {
        f.warn("Last scheduled pass", &report.headline());
    } else {
        f.ok("Last scheduled pass", &report.headline());
    }
    for line in report.failure_lines(constants::FAILURES_LISTED) {
        f.note("", &line);
    }
    if let Ok(path) = crate::scheduler_log::log_path()
        && path.exists()
    {
        f.note("Scheduler log", &output::clean_path(&path));
    }
}

/// Why the last scheduled pass did or did not prune this repository.
fn check_repo_last_pass(f: &mut Findings, key: &Path) {
    let Some(report) = crate::scheduler_log::last_pass() else {
        f.note("Last scheduled pass", "none recorded yet");
        return;
    };
    let when = report
        .started_at
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M");
    let mut said_anything = false;
    for row in report.about(key) {
        said_anything = true;
        let line = format!(
            "{when}: {}{}. {}",
            row.outcome.label(),
            row.directory
                .as_deref()
                .map(|d| format!(" [{d}]"))
                .unwrap_or_default(),
            row.reason.replace('\n', "\n      ")
        );
        if row.outcome == crate::scheduler_log::Outcome::Failed {
            f.warn("Last scheduled pass", &line);
        } else {
            f.note("Last scheduled pass", &line);
        }
    }
    if !said_anything {
        f.note("Last scheduled pass", &report.headline());
        f.note("", "that pass recorded nothing about this repository");
    }
}

fn check_scheduler_target(f: &mut Findings) -> bool {
    let dead = report_integration_target(
        f,
        "Scheduler",
        "installed",
        daemon::registered_exe_path(),
        "Re-register it with `devp daemon install`.",
    );
    if dead {
        f.fixable_problem(Repair::Scheduler);
    }
    dead
}

/// Whether the registered entry still says what this release and these settings would
/// register. An entry that fires on the old interval looks perfectly healthy otherwise.
fn check_scheduler_definition(f: &mut Findings, interval_days: u64) {
    let Some(drift) = daemon::registration_drift(interval_days) else {
        return;
    };
    let changes = drift.changes.join("; ");
    if drift.refused {
        f.warn(
            "Scheduler settings",
            &format!(
                "out of date, and the scheduler refused the last update ({changes}). \
                 `devp daemon install` registers it again."
            ),
        );
    } else {
        f.warn("Scheduler settings", &format!("out of date ({changes})"));
        f.fixable(Repair::Scheduler);
    }
}

fn check_hook_target(f: &mut Findings, installed: &str) {
    if report_integration_target(
        f,
        "Git hooks",
        installed,
        hook::registered_exe_path(),
        "Rewrite them with `devp hook install`.",
    ) {
        f.fixable_problem(Repair::Hooks);
    }
}

/// Every registered repository's status, with a progress bar while it is gathered.
fn scan_registry(registry: &Registry) -> Vec<engine::RepoStatusEntry> {
    let active = registry
        .repositories
        .len()
        .saturating_sub(registry.inactive_repos().len());
    let bar = output::create_progress_bar("Scanning repositories", active as u64);
    let scanned = crate::commands::status::scan_with_progress(registry, Some(&bar));
    bar.finish_and_clear();
    scanned
}

/// Check the package-manager binaries the registered repositories actually need.
///
/// Every adapter, not just the needed ones, would report `bun: not found` on a machine
/// with no JavaScript on it at all — a warning about a tool the user has deliberately not
/// installed. So the list comes from what is registered, and only falls back to all eight
/// when nothing is registered yet and there is nothing else to go on.
fn check_package_managers(
    f: &mut Findings,
    registry: Option<&Registry>,
    entries: &[engine::RepoStatusEntry],
) {
    f.section("Package managers");

    // `required` distinguishes a manager some registered repository actually depends on
    // from one merely listed for completeness. Warning that `go` is absent on a machine
    // with no Go project on it is noise the user cannot act on and would not want to.
    let (needed, required): (Vec<String>, bool) = match registry {
        Some(r) if r.repo_count() > 0 => {
            let mut names: Vec<String> = entries
                .iter()
                .flat_map(|e| e.adapters.iter().cloned())
                .collect();
            names.sort();
            names.dedup();
            (names, true)
        }
        _ => (
            adapters::get_all_adapters()
                .iter()
                .map(|a| a.name().to_string())
                .collect(),
            false,
        ),
    };

    if needed.is_empty() {
        f.note(
            "",
            "no package managers are needed by the registered repositories",
        );
        return;
    }
    if !required {
        f.note("", "nothing is registered yet, so this is the full list");
    }

    // Adapters the loop below already warned about, so the tooling note does not say the
    // same thing a second time in a gentler voice.
    let mut warned: Vec<String> = Vec::new();
    for status in adapters::scan_required_binaries(&needed) {
        if !status.available && required {
            warned.push(status.name.clone());
        }
        match (status.available, status.version) {
            (true, Some(v)) => f.ok(&status.name, &v),
            (true, None) => f.ok(&status.name, "available"),
            (false, _) if required => {
                let detail =
                    "not on PATH — projects using it cannot be verified, pruned or restored";
                match adapters::install_hint(&status.name) {
                    Some(hint) => f.warn(&status.name, &format!("{detail}. Install it: {hint}")),
                    None => f.warn(&status.name, detail),
                }
            }
            (false, _) => f.note(&status.name, "not installed"),
        }
    }

    // `venv` is filtered out of the binary scan because it is not a command; its restore
    // path still needs an interpreter, and that is worth saying once.
    if required && needed.iter().any(|n| n == "venv") && !adapters::binary_available("python") {
        f.warn(
            "python",
            "not on PATH — `devp restore` cannot rebuild a plain virtual environment. \
             Install it: https://www.python.org/downloads/",
        );
        warned.push("venv".to_string());
    }

    // What each ecosystem needs beyond the one restore binary, said as information: a
    // missing tool blocks nothing, and this exit code does not move for it.
    if required {
        for name in needed.iter().filter(|n| !warned.contains(n)) {
            let facts = adapters::tooling::facts(name);
            if facts.tools_missing.is_empty() {
                continue;
            }
            let needs = adapters::tooling::needs_line(&facts.tools_missing);
            let detail = match &facts.install_hint {
                Some(hint) => format!("{needs}, not on PATH. Install: {hint}"),
                None => format!("{needs}, not on PATH"),
            };
            f.note(name, &detail);
        }
    }
}

fn check_registry_health(
    f: &mut Findings,
    registry: Option<&Registry>,
    entries: &[engine::RepoStatusEntry],
) {
    f.section("Registered repositories");

    let Some(registry) = registry else { return };
    if registry.repo_count() == 0 {
        f.note("", "none yet — `devp init ~/Code` or `devp link .`");
        return;
    }

    // A note, never a warning: an unplugged backup drive is an ordinary state and
    // `devp doctor` exits 0 for it. Nothing to fix either, since the entries return to
    // normal when the drive does.
    let inactive = registry.inactive_repos();
    if !inactive.is_empty() {
        f.note(
            "Inactive",
            &format!(
                "{} {} on {} not connected, left out of every pass until it is",
                inactive.len(),
                output::plural(inactive.len(), "repository", "repositories"),
                inactive.drives_phrase()
            ),
        );
    }
    let count = |want: &SkipReason| {
        entries
            .iter()
            .filter(|e| std::mem::discriminant(&e.reason) == std::mem::discriminant(want))
            .count()
    };
    let reclaimable: u64 = entries.iter().map(|e| e.reclaimable_bytes).sum();

    f.note(
        "Total",
        &format!(
            "{} registered, {} reclaimable",
            entries.len(),
            output::format_bytes(reclaimable)
        ),
    );
    f.note(
        "Breakdown",
        &format!(
            "{} candidates, {} active, {} ignored, {} with no bloat",
            count(&SkipReason::Candidate),
            count(&SkipReason::Active),
            count(&SkipReason::Ignored),
            count(&SkipReason::NoBloat),
        ),
    );

    // A path that has gone is stale bookkeeping, not breakage: the pass reports it and
    // moves on, so this warns rather than failing. Listing thirty of them individually
    // buries every other finding, and thirty `devp unlink` lines is not a fix anyone will
    // run — so they collapse to a count and the one command that clears all of them.
    let missing: Vec<&Path> = entries
        .iter()
        .filter(|e| matches!(e.reason, SkipReason::PathMissing))
        .map(|e| e.path.as_path())
        .collect();

    match missing.len() {
        0 => {}
        1 => {
            f.warn(
                "Missing",
                &format!(
                    "{} no longer exists — `devp unlink {}`",
                    output::clean_path(missing[0]),
                    output::clean_path(missing[0])
                ),
            );
            f.fixable(Repair::UnlinkMissing);
        }
        n => {
            f.warn(
                "Missing",
                &format!(
                    "{n} registered paths no longer exist, starting with {} \
                     — `devp unlink --missing` clears all of them",
                    output::clean_path(missing[0])
                ),
            );
            f.fixable(Repair::UnlinkMissing);
        }
    }

    // An unreadable `.devprune.json` *is* breakage: the file that cannot be read may be
    // the one saying `"ignore": true`, so the repository is skipped until it is fixed.
    for entry in entries {
        if let SkipReason::ConfigError(e) = &entry.reason {
            f.problem(
                "Unreadable config",
                &format!("{}: {e}", output::clean_path(&entry.path)),
            );
            f.fixable_problem(Repair::RepoConfigs);
        }
    }

    // A warning: the repositories are fine and nothing is deleted from them. It is the
    // usual state after a reset or a move to a new machine, and invisible until said.
    let refused = crate::commands::trust::repositories_git_refuses(registry);
    if !refused.is_empty() {
        f.warn(
            "Git ownership",
            &format!(
                "{}. `{}` lists them and asks",
                crate::commands::trust::refusal_headline(refused.len()),
                constants::FIX_OWNERSHIP_COMMAND
            ),
        );
        f.fixable(Repair::GitOwnership);
    }
}

/// `--fix` is not the consent this one needs: it widens what every Git tool on the machine
/// opens, so it shows the list and asks, and without somebody to ask it only says how.
fn repair_git_ownership(registry: Option<&Registry>) -> setup::Outcome {
    use crate::commands::trust::{self, Offer};
    let Some(registry) = registry else {
        return setup::Outcome::Skipped("the registry could not be read".to_string());
    };
    let refused = trust::repositories_git_refuses(registry);
    if refused.is_empty() {
        return setup::Outcome::AlreadyPresent;
    }
    match trust::offer_ownership_fix(registry, &refused, trust::Invocation::default()) {
        Offer::NotAsked => setup::Outcome::Skipped(format!(
            "needs your answer, run `{}`",
            constants::FIX_OWNERSHIP_COMMAND
        )),
        Offer::Declined => setup::Outcome::Skipped("left as it was".to_string()),
        Offer::Written { failed: 0 } => setup::Outcome::Installed,
        Offer::Written { failed } => setup::Outcome::Failed(format!("{failed} could not be added")),
    }
}

/// What the scheduler's `devpw.exe` is, when it is not this release: `v1.23.1`, or
/// `a build with no stamp`. `None` when it matches, when it is absent, or when the
/// scheduler does not run it.
pub(crate) fn scheduler_binary_behind() -> Option<String> {
    let registered = crate::daemon::registered_exe_path()?;
    if !registered
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(constants::WINDOWS_WINDOWLESS_BIN))
    {
        return None;
    }
    let bytes = std::fs::read(&registered).ok()?;
    match crate::commands::trust::version_from_stamp(&bytes) {
        Some(v) if v == constants::VERSION => None,
        Some(v) => Some(format!("v{v}")),
        None => Some("a build with no stamp".to_string()),
    }
}

/// Say so when a cache the size limit applies to is past it. A note, never a warning:
/// a big build cache is not breakage, and the exit code stays what it was.
fn check_cache_limit(f: &mut Findings, registry: Option<&Registry>) {
    let Some(registry) = registry else { return };
    let limit = registry.settings.cache_limit_gib;
    let over = crate::commands::caches::over_limit_trimmable(limit);
    if over.is_empty() {
        return;
    }
    f.section("Cache size limit");
    // "The scheduled pass empties it" is only true when the file the scheduler runs knows
    // how. A scheduler left on a release from before the trim existed said exactly this
    // sentence while a Go build cache grew to 238 GiB, because the note described the
    // setting and never looked at what would act on it.
    let advice = if let Some(held) = scheduler_binary_behind() {
        format!(
            "cache_auto_trim is on, but the scheduler runs {held}, not this release, so it \
             may not trim. `devp update --install` brings it forward"
        )
    } else if registry.settings.cache_auto_trim {
        "the scheduled pass empties it".to_string()
    } else {
        "`devp config set cache_auto_trim true` lets the scheduled pass empty it".to_string()
    };
    let caps = &registry.settings.cache_max_gb;
    let uncapped: Vec<&str> = over
        .iter()
        .map(|&(manager, _, _)| manager)
        .filter(|manager| !crate::commands::caches::is_capped(caps, manager))
        .collect();
    for (manager, kind, bytes) in over {
        f.note(
            &format!("{manager} {kind}"),
            &format!(
                "{} is over your {limit} GiB limit; {advice}",
                output::format_bytes(bytes)
            ),
        );
    }
    if registry.settings.recommendations && !uncapped.is_empty() {
        f.note(
            "cache_max_gb",
            &format!(
                "no cap covers {}; `{}` marks it in `devp caches` once it is over",
                uncapped.join(", "),
                crate::commands::caches::cap_command(caps, &uncapped)
            ),
        );
    }
}

fn check_release_state(f: &mut Findings, registry: Option<&Registry>) {
    f.section("Release check");

    let Some(registry) = registry else { return };

    // Above the release check rather than beside it, because it outranks the answer:
    // whatever the check finds, a pinned copy is not going to install it.
    if registry.settings.version_lock {
        f.note(
            "version_lock",
            &format!(
                "on — this copy stays at v{}. auto_update, `devp update --install`, \
                 `devp install --channel` and the install scripts all stand down until \
                 `devp config set version_lock false`",
                constants::VERSION
            ),
        );
    }

    if !registry.settings.update_check {
        f.note(
            "update_check",
            "off — dev-prune opens no network connection",
        );
        return;
    }

    f.note(
        "update_check",
        &format!(
            "on, every {} {}",
            registry.settings.update_check_interval_days,
            output::plural(
                registry.settings.update_check_interval_days as usize,
                "day",
                "days"
            )
        ),
    );

    match registry.last_update_check {
        Some(at) => f.note(
            "Last checked",
            &format!(
                "{} ({} days ago)",
                at.format("%Y-%m-%d %H:%M UTC"),
                (Utc::now() - at).num_days()
            ),
        ),
        None => f.note("Last checked", "never"),
    }

    // Compared as versions, not as strings. `!=` reported the *cached* release as an
    // upgrade whenever it differed at all, so a machine running 1.2.0 with 1.1.0 still in
    // the cache was told to upgrade to 1.1.0 — and a development build one commit ahead of
    // the tag was told the same. Only "strictly newer" is an upgrade.
    match registry.latest_known_version.as_deref() {
        Some(latest) => {
            let latest_core = latest.trim_start_matches('v');
            match super::update::compare_versions(constants::VERSION, latest_core) {
                // Not a warning under a pin: being behind is the state that was
                // asked for, and doctor flagging it would be doctor arguing with the
                // configuration.
                Some(Ordering::Less) if registry.settings.version_lock => f.note(
                    "Latest release",
                    &format!(
                        "{latest} is available, and version_lock is holding this copy at v{}",
                        constants::VERSION
                    ),
                ),
                Some(Ordering::Less) => f.warn(
                    "Latest release",
                    &format!("{latest} is available — `devp update` shows how to upgrade"),
                ),
                Some(Ordering::Greater) => f.ok(
                    "Latest release",
                    &format!("{latest} — this build is newer than the last published one"),
                ),
                Some(Ordering::Equal) => f.ok("Latest release", &format!("{latest} — up to date")),
                None => f.note(
                    "Latest release",
                    &format!("{latest} — could not be compared to {}", constants::VERSION),
                ),
            }
        }
        None => f.note("Latest release", "not known yet"),
    }
}

// ---------------------------------------------------------------------------
// One repository
// ---------------------------------------------------------------------------

fn check_repository(path_str: &str) -> Result<()> {
    let path = Path::new(path_str)
        .canonicalize()
        .with_context(|| format!("Path not found: {path_str}"))?;

    output::print_header(&format!("dev-prune doctor ({})", output::clean_path(&path)));
    let mut f = Findings::default();

    // Loaded, not defaulted: a repository's verdict depends on the global thresholds, and
    // silently using the defaults would explain the wrong tool's behaviour.
    let registry = Registry::load().unwrap_or_default();

    let ctx = check_repo_basics(&mut f, &path, &registry);
    check_agent_rules(&mut f, &path);
    let projects = check_repo_projects(&mut f, &path, &ctx);
    let headline = repo_verdict(&ctx, &projects);

    verdict(
        &f,
        &format!("{} is in good shape.", output::clean_path(&ctx.path)),
        Some(&headline),
    )
}

/// Report editor rules files in this repository that an older devp wrote.
///
/// Only reports. A rules file is committed with the repository and shared with the team,
/// so it is rewritten when someone types the command, never by a background pass. Says
/// nothing when there are none, since most repositories have no rules file at all.
fn check_agent_rules(f: &mut Findings, repo: &Path) {
    let stale = super::skill::stale_rules(repo);
    if stale.is_empty() {
        return;
    }
    f.section("Agent rules");
    for (label, file, flag) in stale {
        f.warn(
            label,
            &format!(
                "`{file}` is from an older dev-prune. Refresh it with `devp skill --agent {flag}`"
            ),
        );
    }
}

/// Everything about the repository that is decided before any project is looked at.
struct RepoContext {
    path: PathBuf,
    is_git: bool,
    registered: bool,
    opted_out: Option<String>,
    config_broken: bool,
    idle: bool,
    idle_days: u64,
    min_size_bytes: u64,
    depth: usize,
    /// The effective `prunable` section, kept so the project pass can report declared
    /// directories. Without it, a repository that relies entirely on declarations is
    /// told there is nothing here — the opposite of what `devp run` would do.
    declared: Option<Prunable>,
    /// Global `build_idle_days`, so the project pass can hold each adapter to the
    /// same window the prune gate does.
    build_idle_days: u64,
    /// Global `adapter_idle_days`, same purpose.
    adapter_idle_days: std::collections::BTreeMap<String, u64>,
}

fn check_repo_basics(f: &mut Findings, path: &Path, registry: &Registry) -> RepoContext {
    f.section("Repository");

    let is_git = scanner::is_git_repo(path);
    if is_git {
        f.ok("Git repository", "yes");
    } else {
        f.problem(
            "Git repository",
            "no — dev-prune only ever touches Git repositories",
        );
    }

    let key = crate::config::canonical_key(path);
    let entry = registry.repositories.get(&key);
    match entry {
        Some(e) if e.enabled => f.ok(
            "Registered",
            &format!("yes, since {}", e.added_at.format("%Y-%m-%d")),
        ),
        Some(e) => f.warn(
            "Registered",
            &format!(
                "yes since {}, but disabled — `devp config project {} --update`",
                e.added_at.format("%Y-%m-%d"),
                output::clean_path(path)
            ),
        ),
        None => f.warn(
            "Registered",
            "no — a prune pass will not visit it. `devp link .` registers it.",
        ),
    }
    if let Some(at) = entry.and_then(|e| e.last_pruned_at) {
        f.note("Last pruned", &at.format("%Y-%m-%d %H:%M UTC").to_string());
    }
    if entry.is_some() {
        check_repo_last_pass(f, &key);
    }

    // Read exactly the way the prune pass reads it, refusal to guess included.
    let layers = crate::config::RepoConfigLayers::load(path).ok();
    let (per_repo, config_broken) = match &layers {
        Some(layers) => {
            // Each file reported under its own name, holding its own contents. The
            // merged view is what the verdict below is computed from, but "what does
            // this file say" is the question somebody has while editing one of them.
            if let Some(shared) = layers.project_config() {
                f.ok(
                    constants::PROJECT_REPO_CONFIG_FILE,
                    &describe_overrides(shared),
                );
            }
            match layers.personal_config() {
                Some(personal) => f.ok(
                    constants::PER_REPO_CONFIG_FILE,
                    &describe_overrides(personal),
                ),
                None => f.note(
                    constants::PER_REPO_CONFIG_FILE,
                    "absent — global settings apply",
                ),
            }
            for (name, cfg) in [
                (constants::PROJECT_REPO_CONFIG_FILE, layers.project_config()),
                (constants::PER_REPO_CONFIG_FILE, layers.personal_config()),
            ] {
                let Some(prunable) = cfg.and_then(|c| c.prunable.as_ref()) else {
                    continue;
                };
                let excluded: Vec<String> = prunable
                    .exclude
                    .iter()
                    .map(|raw| crate::declared::key(raw))
                    .collect();
                for dir in &prunable.directories {
                    if excluded.contains(&crate::declared::key(&dir.path)) {
                        f.warn(
                            name,
                            &format!(
                                "declares `{}` and excludes it in the same file. The exclusion wins, so the declaration never runs.",
                                dir.path
                            ),
                        );
                    }
                }
            }
            // A warning, not a problem: unknown keys are tolerated so a newer file
            // never bricks an older dev-prune — which makes doctor the only place a
            // typo'd key will ever be pointed out.
            for (name, key) in PerRepoConfig::unknown_keys(path) {
                f.warn(
                    name,
                    &format!(
                        "`{key}` is not a key dev-prune reads, so it does nothing — \
                         check the spelling against the file's `$schema`"
                    ),
                );
            }
            (layers.effective(), false)
        }
        None => {
            for (name, e) in PerRepoConfig::broken_files(path) {
                f.problem(
                    name,
                    &format!("{e} — the repository is skipped entirely until this parses"),
                );
            }
            (None, true)
        }
    };

    let mut opted_out = None;
    if path.join(constants::DEVPRUNE_IGNORE_FILE).exists() {
        opted_out = Some(format!("{} is present", constants::DEVPRUNE_IGNORE_FILE));
    } else if per_repo.as_ref().is_some_and(|c| c.ignore) {
        // Naming the wrong file here sends somebody to edit a file that does not decide
        // it, and `.devprune.json` losing to the committed one is precisely the case
        // where they would then swear the setting does nothing.
        let source = layers
            .as_ref()
            .map_or(constants::PER_REPO_CONFIG_FILE, |l| {
                l.source_of("ignore").label()
            });
        opted_out = Some(format!("\"ignore\": true in {source}"));
    } else if entry.is_some_and(|e| !e.enabled) {
        opted_out = Some("disabled in the registry".to_string());
    }
    match &opted_out {
        Some(why) => f.note("Opt-out", why),
        None => f.note("Opt-out", "none"),
    }

    // The same three-level resolution the engine performs: the repository's own file
    // beats its registry override, which beats the global setting.
    let idle_days = per_repo
        .as_ref()
        .and_then(|c| c.override_idle_days)
        .or_else(|| entry.and_then(|e| e.override_idle_days))
        .unwrap_or(registry.settings.idle_days);

    let activity = git::get_last_activity(path).ok().flatten();
    let idle = git::is_idle_at(activity, idle_days);
    match activity {
        Some(t) => {
            let days = chrono::DateTime::<Utc>::from(t);
            let ago = (Utc::now() - days).num_days();
            let detail = format!(
                "{} ({ago} {} ago), threshold {idle_days}",
                days.format("%Y-%m-%d"),
                output::plural(ago.unsigned_abs() as usize, "day", "days")
            );
            if idle {
                f.ok("Activity", &format!("{detail} — idle"));
            } else {
                f.note("Activity", &format!("{detail} — active"));
            }
        }
        None => f.note(
            "Activity",
            &format!("no commits or source edits found, threshold {idle_days}"),
        ),
    }

    let min_size_mb = per_repo
        .as_ref()
        .and_then(|c| c.min_size_mb)
        .unwrap_or(registry.settings.min_size_mb);
    f.note(
        "Size floor",
        &if min_size_mb == 0 {
            "none — every recognised directory counts".to_string()
        } else {
            format!("{min_size_mb} MiB")
        },
    );

    let depth = workspace::resolve_depth(path, registry.settings.scan_depth);
    f.note("Scan depth", &format!("{depth} levels below the root"));

    // Never a `problem`: a stray file breaks nothing, and `doctor` exits 1 only for
    // breakage. It is a warning because the person who wrote it believes it is in
    // force, and nothing else on this machine will ever tell them otherwise. Not moved
    // either — the paths inside are relative to wherever the file sits, so moving it up
    // silently changes what every one of them means.
    for stray in workspace::stray_config_files(path, depth) {
        f.warn(
            "Stray config",
            &format!(
                "{stray} — these files are read from the repository root only, so this one does nothing. Paths inside are relative to the root: check them before moving it up."
            ),
        );
    }

    RepoContext {
        path: path.to_path_buf(),
        is_git,
        registered: entry.is_some(),
        opted_out,
        config_broken,
        idle,
        idle_days,
        min_size_bytes: min_size_mb.saturating_mul(BYTES_PER_MIB),
        depth,
        declared: per_repo.as_ref().and_then(|c| c.prunable.clone()),
        build_idle_days: registry.settings.build_idle_days,
        adapter_idle_days: registry.settings.adapter_idle_days.clone(),
    }
}

/// One project's worth of findings, kept so the verdict can reason over all of them.
struct ProjectReport {
    /// Whether any bloat directory here is above the floor and not symlinked.
    prunable: bool,
    /// Whether anything was found at all.
    has_bloat: bool,
    /// Set when this project's bloat sits behind an adapter idle window the
    /// repository has not reached yet: the window, in days.
    held_days: Option<u64>,
}

fn check_repo_projects(f: &mut Findings, path: &Path, ctx: &RepoContext) -> Vec<ProjectReport> {
    f.section("Projects");

    if ctx.config_broken {
        f.note(
            "",
            "not scanned — the configuration above has to parse first",
        );
        return Vec::new();
    }

    let projects = workspace::discover_to_depth(path, ctx.depth);
    // Resolved with the same checks the prune pass runs, so what prints here is what
    // `devp run` would honour or refuse — not a re-reading of the config file.
    let declared: Vec<crate::declared::Declaration> = ctx
        .declared
        .as_ref()
        .map(|p| crate::declared::resolve(path, p))
        .unwrap_or_default();
    if projects.is_empty() && declared.is_empty() {
        f.note(
            "",
            &format!(
                "no recognised package-manager project within {} levels. \
                 Raise it with `devp config set scan_depth N`.",
                ctx.depth
            ),
        );
        return Vec::new();
    }

    let mut reports = Vec::new();
    for project in &projects {
        for adapter in &project.adapters {
            println!();
            println!("  {} ({})", project.relative.bold(), adapter.name());

            // Presence only. Proving a lockfile is *usable* means running the package
            // manager, which is minutes of work and, for cargo and go, a write.
            let missing: Vec<&str> = adapter
                .lockfiles()
                .iter()
                .copied()
                .filter(|n| !project.path.join(n).exists())
                .collect();
            match (adapter.lockfiles().is_empty(), missing.is_empty()) {
                (true, _) => f.note("    Lockfile", "no single file identifies this manager"),
                (false, true) => f.ok(
                    "    Lockfile",
                    &format!("{} present", adapter.lockfiles().join(", ")),
                ),
                // Every listed file absent — for bun, whose two spellings are
                // alternatives, that means neither is there.
                (false, false) if missing.len() == adapter.lockfiles().len() => f.problem(
                    "    Lockfile",
                    &format!(
                        "{} missing — nothing can prove the directory is rebuildable, \
                         so it will never be pruned",
                        missing.join(" / ")
                    ),
                ),
                (false, false) => f.ok(
                    "    Lockfile",
                    &format!(
                        "{} present",
                        adapter
                            .lockfiles()
                            .iter()
                            .filter(|n| !missing.contains(n))
                            .copied()
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ),
            }

            // The same merge the prune gate applies, read through the same
            // function: a pass holds this adapter to max(idle_days, build_idle_days
            // if opt-in, adapter_idle_days[name]), and a doctor that ignored it
            // answered "Yes" for repositories every pass then left alone.
            let window = engine::adapter_idle_threshold(
                adapter.name(),
                adapter.opt_in(),
                ctx.idle_days,
                ctx.build_idle_days,
                &ctx.adapter_idle_days,
            );
            let held = if ctx.idle
                && window > ctx.idle_days
                && !git::is_repo_idle(&ctx.path, window).unwrap_or(false)
            {
                Some(window)
            } else {
                None
            };
            if let Some(days) = held {
                f.warn(
                    "    Idle window",
                    &format!(
                        "{} waits for {days} idle days (`build_idle_days` / \
                         `adapter_idle_days`) and the repository is not idle that \
                         long yet — a pass leaves this project alone for now",
                        adapter.name()
                    ),
                );
            }

            let never_prune = ctx
                .declared
                .as_ref()
                .map(|p| p.exclude.as_slice())
                .unwrap_or_default();
            let bloat: Vec<_> = adapter
                .bloat_dirs(&project.path)
                .into_iter()
                .filter(|bd| !crate::declared::is_protected(path, &bd.path, never_prune))
                .collect();
            if bloat.is_empty() {
                f.note("    Bloat", "nothing installed — nothing to reclaim");
                reports.push(ProjectReport {
                    prunable: false,
                    has_bloat: false,
                    held_days: None,
                });
                continue;
            }

            let mut prunable = false;
            for bd in &bloat {
                let label = workspace::relative_label(path, &bd.path);
                let size = output::format_bytes(bd.size_bytes);

                if std::fs::symlink_metadata(&bd.path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    f.warn(
                        "    Bloat",
                        &format!(
                            "{label} ({size}) is a symlink — refused, because the storage \
                             it points at is not this repository's to delete"
                        ),
                    );
                } else if bd.size_bytes < ctx.min_size_bytes {
                    f.warn(
                        "    Bloat",
                        &format!("{label} ({size}) is below the size floor — left alone"),
                    );
                } else {
                    f.ok("    Bloat", &format!("{label} ({size})"));
                    prunable = true;
                }
            }
            reports.push(ProjectReport {
                prunable: prunable && held.is_none(),
                has_bloat: true,
                held_days: held,
            });
        }
    }

    for outcome in &declared {
        println!();
        match outcome {
            crate::declared::Declaration::Prunable(t) => {
                println!(
                    "  {} ({})",
                    t.label.bold(),
                    constants::DECLARED_ADAPTER_NAME
                );
                f.ok("    Rebuild", &format!("`{}`", t.rebuild));
                let size = output::format_bytes(t.size_bytes);
                if std::fs::symlink_metadata(&t.path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    f.warn(
                        "    Bloat",
                        &format!(
                            "{} ({size}) is a symlink — refused, because the storage \
                             it points at is not this repository's to delete",
                            t.label
                        ),
                    );
                    reports.push(ProjectReport {
                        prunable: false,
                        has_bloat: true,
                        held_days: None,
                    });
                } else if t.size_bytes < ctx.min_size_bytes {
                    f.warn(
                        "    Bloat",
                        &format!("{} ({size}) is below the size floor — left alone", t.label),
                    );
                    reports.push(ProjectReport {
                        prunable: false,
                        has_bloat: true,
                        held_days: None,
                    });
                } else {
                    f.ok("    Bloat", &format!("{} ({size})", t.label));
                    reports.push(ProjectReport {
                        prunable: true,
                        has_bloat: true,
                        held_days: None,
                    });
                }
            }
            // A warning, not a problem: the engine skips these and carries on, and
            // `doctor` exits 1 only for things that stop dev-prune working at all.
            crate::declared::Declaration::Refused { label, reason } => {
                println!("  {} ({})", label.bold(), constants::DECLARED_ADAPTER_NAME);
                f.warn("    Declared", reason);
                reports.push(ProjectReport {
                    prunable: false,
                    has_bloat: false,
                    held_days: None,
                });
            }
        }
    }

    reports
}

/// Name the one reason this repository would not be pruned right now.
///
/// In the order the prune pass applies them, so the answer matches what `devp run` would
/// actually do rather than listing everything that happens to be true.
fn repo_verdict(ctx: &RepoContext, projects: &[ProjectReport]) -> String {
    let clean = output::clean_path(&ctx.path);
    let no = |detail: String| format!("{} Would `devp run` prune this? {detail}", "✗".red());

    if !ctx.is_git {
        no("No — not a Git repository. Nothing else is even checked.".to_string())
    } else if ctx.config_broken {
        no(format!(
            "No — `{}` does not parse, and dev-prune will not guess at a config it \
             cannot read.",
            constants::PER_REPO_CONFIG_FILE
        ))
    } else if let Some(why) = &ctx.opted_out {
        no(format!("No — opted out: {why}."))
    } else if !ctx.registered {
        no(format!(
            "Not in a full pass — it is not registered. `devp link {clean}` adds it; \
             `devp run {clean}` prunes it once without registering."
        ))
    } else if !ctx.idle {
        no(format!(
            "No — active within the last {} {}. `devp --ignore-idle run {clean}` overrides \
             exactly that check and nothing else.",
            ctx.idle_days,
            output::plural(ctx.idle_days as usize, "day", "days")
        ))
    } else if projects.is_empty() {
        no("No — no package-manager project was found to prune.".to_string())
    } else if !projects.iter().any(|p| p.has_bloat) {
        no("No — every project here is already clean.".to_string())
    } else if !projects.iter().any(|p| p.prunable) {
        match projects.iter().filter_map(|p| p.held_days).min() {
            Some(days) => no(format!(
                "No — held by an adapter idle window: what was found waits for {days} \
                 idle days (`build_idle_days` / `adapter_idle_days`), and the \
                 repository is not idle that long yet. `devp --ignore-idle run \
                 {clean}` overrides."
            )),
            None => no(
                "No — everything found is symlinked or below the size floor. See above."
                    .to_string(),
            ),
        }
    } else {
        format!(
            "{} Would `devp run` prune this? Yes — subject to each lockfile verifying. \
             `devp run {clean} --dry-run` lists what would go.",
            "✓".green()
        )
    }
}

/// One line describing what a `.devprune.json` actually overrides.
fn describe_overrides(cfg: &PerRepoConfig) -> String {
    let mut parts = Vec::new();
    if let Some(name) = &cfg.project_name {
        parts.push(format!("name={name}"));
    }
    if let Some(days) = cfg.override_idle_days {
        parts.push(format!("idle_days={days}"));
    }
    if let Some(mb) = cfg.min_size_mb {
        parts.push(format!("min_size_mb={mb}"));
    }
    if let Some(depth) = cfg.scan_depth {
        parts.push(format!("scan_depth={depth}"));
    }
    if cfg.ignore {
        parts.push("ignore=true".to_string());
    }
    if cfg.disable_hooks {
        parts.push("disable_hooks=true".to_string());
    }
    if cfg.disable_daemon {
        parts.push("disable_daemon=true".to_string());
    }
    if let Some(prunable) = &cfg.prunable {
        if !prunable.directories.is_empty() {
            parts.push(format!("declares {}", prunable.directories.len()));
        }
        if !prunable.exclude.is_empty() {
            parts.push(format!("excludes {}", prunable.exclude.len()));
        }
    }
    if parts.is_empty() {
        "parses; overrides nothing".to_string()
    } else {
        format!("parses; {}", parts.join(", "))
    }
}

/// The innermost cause of an error, which is the part that says what is actually wrong.
///
/// `anyhow`'s `{:#}` prints the whole chain, and the outer links here are all "failed to
/// parse the registry at <path>" — which the report has already said.
fn root_cause(e: &anyhow::Error) -> String {
    e.chain().last().map(|c| c.to_string()).unwrap_or_default()
}

/// Stamp the registry entries whose directory has gone missing, the first half of the
/// `unlink --missing` repair.
///
/// Under the run lock because this saves the registry, and loaded after taking it so a
/// pass that finished in between is not written out of existence. A busy lock is an
/// error: the repair did not happen and the report says so. A registry that cannot be
/// saved is not, as before, because the unlink that follows reports that itself.
fn stamp_missing_entries() -> Result<()> {
    let _run_lock = crate::lock::acquire_interactive()?;
    if let Ok(mut reg) = Registry::load()
        && reg.heal(chrono::Utc::now()).dirty
    {
        let _ = reg.save();
    }
    Ok(())
}

/// Replace every registered repository's unreadable `.devprune.json` with a default.
///
/// The broken file is never destroyed: it is renamed to `.devprune.json.broken`
/// (numbered if that name is taken) beside the fresh one, because it may hold overrides
/// the user meant — an `"ignore": true` with a trailing comma is still a decision, and
/// the person who typed it is the only one who can retype it. The rename-then-write
/// order means a failure between the two leaves the repository with no config at all —
/// which is defaults, the same thing the fresh file says.
fn heal_repo_configs() -> Result<usize> {
    let registry = Registry::load()?;
    let mut healed = 0usize;
    let inactive = registry.inactive_repos();
    for repo in registry.repositories.keys() {
        // This writes into the repository. On a reused drive letter the path exists but
        // belongs to another volume, so existence alone is not permission to touch it.
        if inactive.contains(repo) {
            continue;
        }
        // Only ever the personal file. `project.devprune.json` is committed, and renaming
        // a tracked file aside to write a default over it would turn a syntax error into
        // an unexplained working-tree change on somebody else's branch; `devp doctor`
        // reports that one and leaves `git checkout` to fix it.
        if !repo.exists()
            || !PerRepoConfig::broken_files(repo)
                .iter()
                .any(|(name, _)| *name == constants::PER_REPO_CONFIG_FILE)
        {
            continue;
        }
        let file = repo.join(constants::PER_REPO_CONFIG_FILE);
        let mut backup_name = format!("{}.broken", constants::PER_REPO_CONFIG_FILE);
        let mut n = 1;
        while repo.join(&backup_name).exists() {
            n += 1;
            backup_name = format!("{}.broken-{n}", constants::PER_REPO_CONFIG_FILE);
        }
        let backup = repo.join(&backup_name);
        std::fs::rename(&file, &backup).with_context(|| {
            format!(
                "could not move the broken config aside: {}",
                output::clean_path(&file)
            )
        })?;
        PerRepoConfig::default()
            .save_to_repo(repo)
            .with_context(|| {
                format!(
                    "could not write a default config in {}",
                    output::clean_path(repo)
                )
            })?;
        let _ = crate::config::ensure_in_git_exclude(repo, &backup_name);
        output::print_info(&format!(
            "{}: broken config kept as `{}`, defaults written",
            output::clean_path(repo),
            backup_name
        ));
        healed += 1;
    }
    Ok(healed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn install(path: &str, version: (u64, u64, u64), channel: Channel, running: bool) -> Install {
        Install {
            path: PathBuf::from(path),
            canonical: PathBuf::from(path),
            channel,
            version: Some(version),
            path_position: None,
            roles: installs::Roles {
                running,
                ..installs::Roles::default()
            },
            windowless_only: false,
        }
    }

    #[test]
    fn two_different_releases_are_one_warning_naming_each_and_both_callers() {
        let installs = [
            install("/new/bin/devp", (1, 24, 0), Channel::Cargo, true),
            install("/old/bin/devp", (1, 20, 0), Channel::Npm, false),
        ];

        let report = summarize_installs(
            &installs,
            Some(Path::new("/old/bin/devpw")),
            Some(Path::new("/new/bin/devp")),
        );

        let InstallReport::Mixed(text) = report else {
            panic!("two releases must be a warning, got {report:?}");
        };
        assert!(text.contains("2 different releases"), "{text}");
        assert!(
            text.contains("v1.24.0") && text.contains("running now"),
            "{text}"
        );
        assert!(text.contains("v1.20.0") && text.contains("old"), "{text}");
        // The scheduler line resolves the windowless twin to the install beside it, so
        // the user can see it is the old one that keeps firing.
        assert!(
            text.contains("scheduled task runs")
                && text.contains("devpw")
                && text.contains("(v1.20.0)"),
            "{text}"
        );
        assert!(text.contains("git hook shims call"), "{text}");
        assert!(
            text.contains("`devp installs`") && text.contains("`devp installs clean`"),
            "{text}"
        );
    }

    #[test]
    fn a_copy_that_states_no_version_takes_no_part_in_the_comparison() {
        let mut unknown = install("/odd/bin/devp", (0, 0, 0), Channel::Unknown, false);
        unknown.version = None;
        let installs = [
            install("/a/bin/devp", (1, 24, 0), Channel::Cargo, true),
            unknown,
        ];
        assert_eq!(
            summarize_installs(&installs, None, None),
            InstallReport::Single
        );
    }

    #[test]
    fn a_mixed_install_list_is_a_warning_and_never_a_problem() {
        let mut f = Findings::default();
        let installs = [
            install("/new/bin/devp", (1, 24, 0), Channel::Cargo, true),
            install("/old/bin/devp", (1, 20, 0), Channel::Npm, false),
        ];

        apply_install_report(&mut f, summarize_installs(&installs, None, None));

        assert_eq!(f.warnings.len(), 1);
        assert!(f.problems.is_empty(), "doctor must still exit 0");
    }

    #[test]
    fn one_release_in_several_places_is_information_only() {
        let mut f = Findings::default();
        let installs = [
            install("/a/bin/devp", (1, 24, 0), Channel::Cargo, true),
            install("/b/bin/devp", (1, 24, 0), Channel::Npm, false),
        ];

        let report = summarize_installs(&installs, None, None);
        assert!(
            matches!(&report, InstallReport::SameVersion(t) if t.contains("2 places") && t.contains("v1.24.0")),
            "{report:?}"
        );

        apply_install_report(&mut f, report);
        assert!(f.warnings.is_empty() && f.problems.is_empty());
    }

    #[test]
    fn a_lone_install_has_nothing_to_report() {
        let installs = [install("/a/bin/devp", (1, 24, 0), Channel::Cargo, true)];
        assert_eq!(
            summarize_installs(&installs, None, None),
            InstallReport::Single
        );
        assert_eq!(summarize_installs(&[], None, None), InstallReport::Single);
    }

    #[test]
    fn an_unreadable_scheduler_or_hook_target_is_said_plainly() {
        let installs = [
            install("/new/bin/devp", (1, 24, 0), Channel::Cargo, true),
            install("/old/bin/devp", (1, 20, 0), Channel::Npm, false),
        ];
        let InstallReport::Mixed(text) = summarize_installs(&installs, None, None) else {
            panic!("expected a warning");
        };
        assert!(text.contains("could not be read"), "{text}");
    }

    #[test]
    fn the_registry_note_appears_only_for_a_newer_writer() {
        assert!(newer_registry_line("1.25.0", "1.24.0").is_some());
        assert!(newer_registry_line("1.24.0", "1.24.0").is_none());
        assert!(newer_registry_line("1.23.0", "1.24.0").is_none());
    }

    #[test]
    fn a_stale_copy_names_the_command_that_removes_it() {
        // The finding exists so the user can act on it without first remembering how
        // the copy got there, which is exactly what they have forgotten.
        let line = stale_copy_line(
            Path::new("/usr/local/bin/dev-prune"),
            (1, 6, 0),
            Channel::Cargo,
        );
        assert!(line.contains("v1.6.0"), "{line}");
        assert!(line.contains("cargo uninstall dev-prune"), "{line}");
        // binstall when it is installed, a compiling `cargo install` otherwise; either
        // way the exact command, with `--force` so cargo replaces what it already has.
        assert!(line.contains("upgrade with `cargo "), "{line}");
        assert!(line.contains("dev-prune --force"), "{line}");
    }

    #[test]
    fn a_copy_from_the_install_script_is_removed_by_devp_itself() {
        // `Channel::uninstall_command` is None here for a good reason -- there is no
        // manager to ask -- but None must not come out as silence.
        let line = stale_copy_line(
            Path::new("/home/a/.dev-prune/bin/dev-prune"),
            (1, 5, 0),
            Channel::Installer,
        );
        assert!(line.contains("devp uninstall"), "{line}");
    }

    #[test]
    fn a_copy_nothing_owns_says_so_rather_than_naming_a_command() {
        // A file somebody copied into place by hand. Inventing a manager command for it
        // would send the user to run something that reports the package is not installed.
        let line = stale_copy_line(Path::new("/opt/dev-prune"), (0, 9, 1), Channel::Unknown);
        assert!(line.contains("delete the file yourself"), "{line}");
        assert!(!line.contains("uninstall dev-prune"), "{line}");
    }

    #[test]
    fn an_integration_pointing_at_a_deleted_binary_is_a_problem_not_a_warning() {
        // The whole point of the check: this is broken, not merely worth knowing, so it
        // has to reach the non-zero exit code.
        let mut f = Findings::default();
        report_integration_target(
            &mut f,
            "Scheduler",
            "installed",
            Some(PathBuf::from("/nonexistent/dev-prune")),
            "Re-register it.",
        );
        assert_eq!(f.warnings.len(), 0);
        assert_eq!(f.problems.len(), 1);
        assert!(f.problems[0].contains("no longer exists"));
    }

    #[test]
    fn an_integration_whose_binary_is_present_passes() {
        let tmp = TempDir::new().unwrap();
        let exe = tmp.path().join("dev-prune");
        std::fs::write(&exe, b"binary").unwrap();

        let mut f = Findings::default();
        report_integration_target(&mut f, "Scheduler", "installed", Some(exe), "Re-register.");
        assert!(f.problems.is_empty() && f.warnings.is_empty());
    }

    #[test]
    fn an_unreadable_entry_is_not_reported_as_broken() {
        // `None` means the platform could not tell us, which is not evidence of a
        // problem — reporting it would be a warning nobody can act on.
        let mut f = Findings::default();
        report_integration_target(&mut f, "Scheduler", "installed", None, "Re-register.");
        assert!(f.problems.is_empty() && f.warnings.is_empty());
    }

    #[test]
    fn overrides_are_listed_by_name() {
        let mut cfg = PerRepoConfig::default();
        assert_eq!(describe_overrides(&cfg), "parses; overrides nothing");

        cfg.override_idle_days = Some(30);
        cfg.ignore = true;
        assert_eq!(
            describe_overrides(&cfg),
            "parses; idle_days=30, ignore=true"
        );
    }

    /// `min_size_mb: 0` is a value, not an absence — it opts a repository out of a global
    /// floor, so the report has to show it rather than treating it as unset.
    #[test]
    fn a_zero_floor_is_reported_as_an_override() {
        let cfg = PerRepoConfig {
            min_size_mb: Some(0),
            ..PerRepoConfig::default()
        };
        assert_eq!(describe_overrides(&cfg), "parses; min_size_mb=0");
    }

    /// A repository can have nothing an adapter recognises and still be prunable,
    /// because `prunable.directories` reaches the engine without an adapter. Before
    /// this, `doctor <repo>` told exactly those repositories "no package-manager
    /// project was found" — the opposite of what `devp run` would do there.
    #[test]
    fn a_declared_directory_counts_as_a_project() {
        let dir = TempDir::new().unwrap();
        // `git_in`, not a bare `git`: run from inside a git hook, an inherited
        // absolute `GIT_DIR` would write this fixture identity into the hook's own
        // repository configuration instead of the temporary one.
        for args in [
            ["init", "-q"].as_slice(),
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "t"],
        ] {
            crate::scanner::git::git_in(dir.path())
                .args(args)
                .output()
                .unwrap();
        }
        std::fs::create_dir(dir.path().join("scratch")).unwrap();
        std::fs::write(dir.path().join("scratch/blob.bin"), vec![0u8; 64]).unwrap();
        // A declared directory has to be one the project ignores.
        std::fs::write(
            dir.path().join(".gitignore"),
            "/scratch/
",
        )
        .unwrap();

        let ctx = RepoContext {
            path: dir.path().to_path_buf(),
            is_git: true,
            registered: false,
            opted_out: None,
            config_broken: false,
            idle: true,
            idle_days: 15,
            min_size_bytes: 0,
            depth: 6,
            declared: Some(Prunable {
                directories: vec![crate::config::DeclaredDir {
                    path: "scratch".to_string(),
                    rebuild: "echo not needed".to_string(),
                    why: None,
                }],
                exclude: Vec::new(),
            }),
            build_idle_days: 45,
            adapter_idle_days: std::collections::BTreeMap::new(),
        };
        let mut f = Findings::default();
        let reports = check_repo_projects(&mut f, dir.path(), &ctx);
        assert_eq!(reports.len(), 1, "the declaration never became a report");
        assert!(reports[0].has_bloat && reports[0].prunable);
    }

    #[test]
    fn a_repository_that_is_not_a_git_repo_is_the_first_thing_reported() {
        let dir = TempDir::new().unwrap();
        let ctx = RepoContext {
            path: dir.path().to_path_buf(),
            is_git: false,
            registered: false,
            opted_out: Some("ignore.devprune.json is present".to_string()),
            config_broken: true,
            idle: true,
            idle_days: 15,
            min_size_bytes: 0,
            depth: 6,
            declared: None,
            build_idle_days: 45,
            adapter_idle_days: std::collections::BTreeMap::new(),
        };
        // Three reasons are true at once; the verdict names the one the prune pass would
        // hit first, which is the one the user has to fix before any other matters.
        let line = repo_verdict(&ctx, &[]);
        assert!(line.contains("not a Git repository"), "{line}");
    }

    #[test]
    fn a_window_held_repository_names_the_window_not_the_size_floor() {
        let dir = TempDir::new().unwrap();
        let ctx = RepoContext {
            path: dir.path().to_path_buf(),
            is_git: true,
            registered: true,
            opted_out: None,
            config_broken: false,
            idle: true,
            idle_days: 15,
            min_size_bytes: 0,
            depth: 6,
            declared: None,
            build_idle_days: 45,
            adapter_idle_days: std::collections::BTreeMap::new(),
        };
        let line = repo_verdict(
            &ctx,
            &[ProjectReport {
                prunable: false,
                has_bloat: true,
                held_days: Some(45),
            }],
        );
        assert!(line.contains("45 idle days"), "{line}");

        // Without a window, the same shape keeps the size-floor explanation.
        let line = repo_verdict(
            &ctx,
            &[ProjectReport {
                prunable: false,
                has_bloat: true,
                held_days: None,
            }],
        );
        assert!(line.contains("size floor"), "{line}");
    }

    #[test]
    fn warnings_alone_do_not_fail_the_command() {
        let mut f = Findings::default();
        f.warn("Scheduler", "not installed");
        assert!(verdict(&f, "fine", None).is_ok());

        f.problem("PATH", "missing");
        assert!(verdict(&f, "fine", None).is_err());
    }
}
