// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Handler for the `dev-prune daemon` command.
//
// Manages the OS-native background scheduler (install, uninstall, status).

use anyhow::Result;

use crate::constants;
use crate::daemon;
use crate::output;

/// Show daemon status.
pub fn run_status() -> Result<()> {
    output::print_header("dev-prune daemon status");
    let status = output::while_waiting(true, "Asking the scheduler", daemon::daemon_status)?;
    output::print_info(&format!("Status: {status}"));
    if matches!(status, daemon::DaemonStatus::Installed) {
        print_registration();
    }
    print_last_pass();
    Ok(())
}

/// What is registered, and whether it still matches the settings.
fn print_registration() {
    if let Some(entry) = daemon::describe_registration() {
        output::print_info(&format!("Registered: {entry}"));
    }
    let interval = crate::config::Registry::load()
        .map(|r| r.settings.check_interval_days)
        .unwrap_or(constants::DEFAULT_CHECK_INTERVAL_DAYS);
    if let Some(drift) = daemon::registration_drift(interval) {
        let fix = if drift.refused {
            "devp daemon install"
        } else {
            "devp doctor --fix"
        };
        output::print_warning(&format!(
            "Out of date ({}). `{fix}` updates it.",
            drift.changes.join("; ")
        ));
    }
}

/// What the scheduler last did, and where the full record is.
fn print_last_pass() {
    match crate::scheduler_log::last_pass() {
        Some(report) => {
            output::print_info(&format!("Last scheduled pass: {}", report.headline()));
            for line in report.failure_lines(constants::FAILURES_LISTED) {
                output::print_warning(&line);
            }
            output::print_info(
                "`devp doctor <repository>` says why one repository was not pruned.",
            );
        }
        None => output::print_info("Last scheduled pass: none recorded yet."),
    }
    if let Ok(path) = crate::scheduler_log::log_path()
        && path.exists()
    {
        output::print_info(&format!("Scheduler log: {}", output::clean_path(&path)));
    }
}

/// Install the daemon.
pub fn run_install() -> Result<()> {
    output::print_header("dev-prune daemon install");
    let settings = crate::config::Registry::load()
        .map(|r| r.settings)
        .unwrap_or_default();
    output::while_waiting(true, "Registering the scheduled pass", || {
        daemon::install_daemon(settings.check_interval_days)
    })?;
    output::print_success("Background daemon installed successfully");
    output::print_info(&format!(
        "dev-prune will run automatically every {} day(s), pruning repos idle for {}+ days.",
        settings.check_interval_days.max(1),
        settings.idle_days
    ));
    output::print_info(
        "Background runs are non-interactive: they prune every idle repo whose lockfile \
         verifies, without asking. Change the cadence with `devp config set check_interval_days <n>`, \
         or remove it with `devp daemon uninstall`.",
    );
    Ok(())
}

/// Uninstall the daemon.
pub fn run_uninstall() -> Result<()> {
    output::print_header("dev-prune daemon uninstall");
    output::while_waiting(
        true,
        "Removing the scheduled pass",
        daemon::uninstall_daemon,
    )?;
    output::print_success("Background daemon removed");
    Ok(())
}
