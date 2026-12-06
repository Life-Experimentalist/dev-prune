// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Cross-platform daemon/scheduler management.
//
// Installs, uninstalls, and checks the status of a background task that runs
// `dev-prune run` on a schedule. Platform-specific implementations:
// - Windows: Task Scheduler (schtasks)
// - macOS: LaunchAgent (.plist)
// - Linux: systemd user timer

// Each platform module is only compiled on its own OS. The alternative — compiling
// all three everywhere under `#![allow(dead_code)]` — silences the lint for genuinely
// dead items too, which is how orphaned helpers accumulate.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::scheduler_log;
use anyhow::Result;
use std::fmt;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::path::Path;

/// Status of the background daemon task.
pub enum DaemonStatus {
    Installed,
    NotInstalled,
    Unknown(String),
}

impl fmt::Display for DaemonStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DaemonStatus::Installed => write!(f, "Installed"),
            DaemonStatus::NotInstalled => write!(f, "Not Installed"),
            DaemonStatus::Unknown(msg) => write!(f, "Unknown: {}", msg),
        }
    }
}

/// How a registered entry differs from what this release and these settings would
/// register.
pub struct Drift {
    /// One "old -> new" line per difference.
    pub changes: Vec<String>,
    /// The scheduler refused exactly this update before, so it is not retried until an
    /// explicit `devp daemon install`.
    pub refused: bool,
}

/// Install the OS-native daemon/scheduled task, firing every `interval_days` days.
///
/// The scheduled command always passes `--yes`: there is no terminal attached to a
/// scheduler-launched process, so a run that stopped to ask for confirmation would
/// simply abort every time. Safety still comes from the idle check and lockfile
/// enforcement, both of which the daemon run performs normally.
pub fn install_daemon(interval_days: u64) -> Result<()> {
    let before = describe_registration();
    let result = register(interval_days.max(1));
    match &result {
        Ok(()) => scheduler_log::event(&format!(
            "scheduler: installed (before: {}; now: {})",
            before.as_deref().unwrap_or("not registered"),
            describe_registration()
                .as_deref()
                .unwrap_or("could not be read back"),
        )),
        Err(e) => scheduler_log::event(&format!("scheduler: install failed: {e:#}")),
    }
    result
}

fn register(interval_days: u64) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        windows::install(interval_days)
    }
    #[cfg(target_os = "macos")]
    {
        macos::install(interval_days)
    }
    #[cfg(target_os = "linux")]
    {
        linux::install(interval_days)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = interval_days;
        anyhow::bail!("Unsupported operating system for daemon installation");
    }
}

/// Uninstall the daemon/scheduled task.
pub fn uninstall_daemon() -> Result<()> {
    let before = describe_registration();
    let result = unregister();
    match &result {
        Ok(()) => {
            if let Some(before) = before {
                scheduler_log::event(&format!("scheduler: removed (was: {before})"));
            }
        }
        Err(e) => scheduler_log::event(&format!("scheduler: removal failed: {e:#}")),
    }
    result
}

fn unregister() -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        windows::uninstall()
    }
    #[cfg(target_os = "macos")]
    {
        macos::uninstall()
    }
    #[cfg(target_os = "linux")]
    {
        linux::uninstall()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        anyhow::bail!("Unsupported operating system for daemon uninstallation");
    }
}

/// Bring an existing registration up to date with this release and `interval_days`,
/// returning what changed. Never creates one: whether there should be a scheduler at all
/// is the caller's decision.
pub fn sync_registration(interval_days: u64) -> Result<Vec<String>> {
    let interval_days = interval_days.max(1);
    #[cfg(target_os = "windows")]
    let result = windows::apply_registration(interval_days, None);
    #[cfg(target_os = "macos")]
    let result = macos::apply_registration(interval_days);
    #[cfg(target_os = "linux")]
    let result = linux::apply_registration(interval_days);
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let result: Result<Vec<String>> = {
        let _ = interval_days;
        Ok(Vec::new())
    };
    match &result {
        Ok(changes) if !changes.is_empty() => {
            scheduler_log::event(&format!("scheduler: updated: {}", changes.join("; ")));
        }
        Ok(_) => {}
        Err(e) => scheduler_log::event(&format!("scheduler: update failed: {e:#}")),
    }
    result
}

/// How the registered entry differs from what it should be. `None` when it matches, and
/// when there is none to read.
pub fn registration_drift(interval_days: u64) -> Option<Drift> {
    let interval_days = interval_days.max(1);
    #[cfg(target_os = "windows")]
    {
        windows::registration_drift(interval_days)
    }
    #[cfg(target_os = "macos")]
    {
        macos::registration_drift(interval_days)
    }
    #[cfg(target_os = "linux")]
    {
        linux::registration_drift(interval_days)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = interval_days;
        None
    }
}

/// The registered entry in one line: how often it fires and what it runs.
pub fn describe_registration() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        windows::describe_registration()
    }
    #[cfg(target_os = "macos")]
    {
        macos::describe_registration()
    }
    #[cfg(target_os = "linux")]
    {
        linux::describe_registration()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// The managed copy of the binary, when it exists: what a launchd or systemd entry
/// should be running.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn managed_program() -> Option<std::path::PathBuf> {
    crate::setup::managed_exe_path()
        .ok()
        .filter(|path| path.is_file())
}

/// The "old -> new" lines for a launchd or systemd definition that no longer matches.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn definition_changes(
    old_interval: Option<u64>,
    new_interval: u64,
    old_program: Option<&Path>,
    new_program: &Path,
) -> Vec<String> {
    let mut changes = Vec::new();
    if old_interval != Some(new_interval) {
        let old = old_interval.map_or_else(|| "unknown".to_string(), |d| format!("{d} day(s)"));
        changes.push(format!("interval {old} -> every {new_interval} day(s)"));
    }
    if old_program != Some(new_program) {
        let old = old_program.map_or_else(|| "(none)".to_string(), |p| p.display().to_string());
        changes.push(format!("program {old} -> {}", new_program.display()));
    }
    if changes.is_empty() {
        changes.push("description and other fields -> the current dev-prune text".to_string());
    }
    changes
}

/// Check if the daemon is installed and its status.
pub fn daemon_status() -> Result<DaemonStatus> {
    #[cfg(target_os = "windows")]
    {
        windows::status()
    }
    #[cfg(target_os = "macos")]
    {
        macos::status()
    }
    #[cfg(target_os = "linux")]
    {
        linux::status()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        anyhow::bail!("Unsupported operating system for daemon status");
    }
}

/// The binary path to register with the scheduler.
///
/// Not `current_exe()`: a scheduled task outlives the process that created it, so the
/// path it records has to outlive it too. See [`crate::setup::stable_exe_path`] for what
/// goes wrong when it does not.
pub fn get_exe_path() -> std::path::PathBuf {
    crate::setup::stable_exe_path()
}

/// Whether the installed scheduler entry should be re-registered to stop it flashing a
/// console window at the logged-in user. Only Windows attaches a console to a scheduled
/// task; the other platforms' schedulers never open a terminal, so there the answer is
/// always no.
pub fn wants_windowless_upgrade() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::wants_windowless_upgrade()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Replace the windowless scheduler binary after an upgrade, when one is in use.
///
/// Windows-only: the twin (`devpw.exe`) is a separate build target shipped beside the
/// managed binary, so replacing that binary without replacing the twin would leave the
/// daemon running the previous release. The other platforms register the real binary
/// directly and have nothing to refresh.
///
/// It is *placed* from the delivery, never generated here — see the note on
/// `windows::place_windowless_twin` for the release that learnt why.
pub fn refresh_windowless_twin() {
    #[cfg(target_os = "windows")]
    {
        windows::refresh_windowless_twin();
    }
}

/// Place `shipped` at `twin` unless the twin there is the same build or a newer one.
///
/// For `setup`, which refreshes the managed twin from explicit paths: going through
/// [`refresh_windowless_twin`] would resolve the managed path by calling back into the
/// very function that is asking.
#[cfg(target_os = "windows")]
pub(crate) fn place_windowless_twin(
    shipped: &std::path::Path,
    twin: &std::path::Path,
) -> Option<std::path::PathBuf> {
    windows::place_windowless_twin(shipped, twin)
}

/// The binary the installed scheduler entry will actually run, when that can be read.
///
/// `None` means "could not determine", never "nothing is registered" — use
/// [`daemon_status`] for that question. This exists so `devp doctor` can tell a working
/// scheduler apart from one still pointing at a directory that has since been deleted,
/// which is otherwise completely silent: the task keeps reporting itself as `Ready` and
/// fails the instant it fires, every interval, forever.
pub fn registered_exe_path() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        windows::registered_exe_path()
    }
    #[cfg(target_os = "macos")]
    {
        macos::registered_exe_path()
    }
    #[cfg(target_os = "linux")]
    {
        linux::registered_exe_path()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_daemon_status_display() {
        assert_eq!(DaemonStatus::Installed.to_string(), "Installed");
        assert_eq!(DaemonStatus::NotInstalled.to_string(), "Not Installed");
        assert_eq!(
            DaemonStatus::Unknown("error".into()).to_string(),
            "Unknown: error"
        );
    }

    #[test]
    fn the_scheduler_description_fits_every_place_it_is_written() {
        let text = crate::constants::SCHEDULER_DESCRIPTION;
        // A plist comment, a systemd `Description=` and task XML all take it verbatim.
        assert!(!text.contains(['<', '>', '&', '\n']), "{text}");
        assert!(!text.contains("--"), "{text}");
        // A lost line continuation in the constant shows up as a run of spaces.
        assert!(!text.contains("  "), "{text}");
    }

    #[test]
    fn a_drifted_definition_names_the_old_and_the_new_value() {
        let program = Path::new("/new/dev-prune");
        assert_eq!(
            definition_changes(Some(2), 1, Some(Path::new("/old/dev-prune")), program),
            [
                "interval 2 day(s) -> every 1 day(s)",
                "program /old/dev-prune -> /new/dev-prune"
            ]
        );
        // The numbers match but the file does not: still worth a line.
        assert_eq!(
            definition_changes(Some(1), 1, Some(program), program).len(),
            1
        );
    }
}
