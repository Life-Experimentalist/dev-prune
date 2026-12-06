// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// macOS LaunchAgent integration.

use crate::constants::{self, MACOS_LAUNCHD_LABEL as LABEL};
use crate::daemon::{DaemonStatus, Drift, definition_changes, get_exe_path, managed_program};
use anyhow::{Context, Result};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Get the path to the LaunchAgent plist file.
pub fn get_plist_path() -> Result<PathBuf> {
    let home = env::var("HOME").context("Could not find HOME directory")?;
    let mut path = PathBuf::from(home);
    path.push("Library");
    path.push("LaunchAgents");
    path.push(format!("{}.plist", LABEL));
    Ok(path)
}

/// Escape the five XML predefined entities so a path containing `&` or `<` cannot
/// produce a plist that `launchctl` refuses to parse.
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Generates the plist XML content.
pub fn generate_plist_content(exe_path: &str, interval_days: u64) -> String {
    let interval_secs = interval_days.max(1).saturating_mul(86_400);
    let folder = Path::new(exe_path)
        .parent()
        .map(|dir| dir.to_string_lossy().into_owned())
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| "/".to_string());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<!-- {} -->
<dict>
    <key>Label</key>
    <string>{}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>run</string>
        <string>--yes</string>
        <string>--daemon</string>
    </array>
    <key>StartInterval</key>
    <integer>{}</integer>
    <key>WorkingDirectory</key>
    <string>{}</string>
</dict>
</plist>"#,
        constants::SCHEDULER_DESCRIPTION,
        LABEL,
        xml_escape(exe_path),
        interval_secs,
        xml_escape(&folder)
    )
}

/// Installs the macOS LaunchAgent.
pub fn install(interval_days: u64) -> Result<()> {
    let exe_path = get_exe_path();
    let plist_content = generate_plist_content(&exe_path.to_string_lossy(), interval_days);
    let plist_path = get_plist_path()?;

    if let Some(parent) = plist_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&plist_path, plist_content)?;
    reload(&plist_path)
}

/// Make launchd read the plist again.
fn reload(plist_path: &Path) -> Result<()> {
    // `load` on a label that is already loaded is a no-op that leaves the OLD job
    // definition running, so a reinstall that changed the interval or repaired the
    // binary path would report success and change nothing. Unload first; failing
    // because nothing was loaded is the normal fresh-install case and is ignored.
    let _ = Command::new("launchctl")
        .args(["unload", &plist_path.to_string_lossy()])
        .output();

    let output = Command::new("launchctl")
        .args(["load", &plist_path.to_string_lossy()])
        .output()
        .context("Failed to execute launchctl load")?;

    if output.status.success() {
        Ok(())
    } else {
        anyhow::bail!(
            "launchctl load failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    }
}

/// The days between runs the plist asks for.
fn parse_interval_days(plist: &str) -> Option<u64> {
    let rest = &plist[plist.find("<key>StartInterval</key>")?..];
    let start = rest.find("<integer>")? + "<integer>".len();
    let end = start + rest[start..].find("</integer>")?;
    Some(rest[start..end].trim().parse::<u64>().ok()? / 86_400)
}

/// The plist as it should read, when the one on disk differs from it anywhere.
fn pending_update(interval_days: u64) -> Option<(PathBuf, String, Vec<String>)> {
    let path = get_plist_path().ok()?;
    let current = fs::read_to_string(&path).ok()?;
    let registered = parse_program_path(&current);
    let program = managed_program().or_else(|| registered.clone())?;
    let wanted = generate_plist_content(&program.to_string_lossy(), interval_days);
    if wanted == current {
        return None;
    }
    let changes = definition_changes(
        parse_interval_days(&current),
        interval_days,
        registered.as_deref(),
        &program,
    );
    Some((path, wanted, changes))
}

/// Rewrite and reload a plist that has drifted. Never creates one.
pub fn apply_registration(interval_days: u64) -> Result<Vec<String>> {
    let Some((path, wanted, changes)) = pending_update(interval_days) else {
        return Ok(Vec::new());
    };
    fs::write(&path, wanted)?;
    reload(&path)?;
    Ok(changes)
}

pub fn registration_drift(interval_days: u64) -> Option<Drift> {
    let (_, _, changes) = pending_update(interval_days)?;
    Some(Drift {
        changes,
        refused: false,
    })
}

pub fn describe_registration() -> Option<String> {
    let plist = fs::read_to_string(get_plist_path().ok()?).ok()?;
    Some(format!(
        "every {} day(s), runs {}",
        parse_interval_days(&plist)?,
        parse_program_path(&plist)?.display()
    ))
}

/// Uninstalls the macOS LaunchAgent.
pub fn uninstall() -> Result<()> {
    let plist_path = get_plist_path()?;
    if !plist_path.exists() {
        return Ok(());
    }

    let output = Command::new("launchctl")
        .args(["unload", &plist_path.to_string_lossy()])
        .output()
        .context("Failed to execute launchctl unload")?;

    // `unload` exits non-zero for "was not loaded", which for an uninstall is already
    // the desired state. What matters is not the exit code but whether the job is still
    // registered, so ask launchd directly before calling the failure genuine.
    if !output.status.success() {
        let still_loaded = Command::new("launchctl")
            .args(["list", LABEL])
            .output()
            .is_ok_and(|o| o.status.success());
        if still_loaded {
            anyhow::bail!(
                "launchctl unload failed and the job is still loaded: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    // The file goes last. Removing it before the unload was known good would leave a
    // job loaded in launchd with no plist on disk — invisible to `status`, impossible
    // to uninstall again, and still firing every interval.
    fs::remove_file(&plist_path)?;
    Ok(())
}

/// Checks the status of the macOS LaunchAgent.
///
/// A plist on disk is not a scheduled job — launchd has to have loaded it. When the file
/// is there but the label is not registered (a load that failed, or a plist restored from
/// a backup), the honest answer is `NotInstalled`: `install` is idempotent, so reporting
/// it that way lets the next setup pass load the agent instead of leaving a file that
/// looks installed and never runs.
pub fn status() -> Result<DaemonStatus> {
    let plist_path = get_plist_path()?;
    if !plist_path.exists() {
        return Ok(DaemonStatus::NotInstalled);
    }

    match Command::new("launchctl").args(["list", LABEL]).output() {
        Ok(output) if output.status.success() => Ok(DaemonStatus::Installed),
        // A non-zero exit from `launchctl list <label>` means exactly one thing: no job
        // by that label is loaded.
        Ok(_) => Ok(DaemonStatus::NotInstalled),
        // `launchctl` itself could not be run. That is genuinely unknown, and must not
        // be read as absent — reinstalling on every command would fail every time.
        Err(e) => Ok(DaemonStatus::Unknown(format!(
            "could not run launchctl: {e}"
        ))),
    }
}

/// Reverse [`xml_escape`]. `&amp;` last, or it would re-expand the ampersands the
/// earlier replacements just produced.
fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Pull the program out of the `ProgramArguments` array — the first `<string>` after the
/// key, which is the executable; the rest are `run --yes --daemon`.
fn parse_program_path(plist: &str) -> Option<PathBuf> {
    let rest = &plist[plist.find("<key>ProgramArguments</key>")?..];
    let start = rest.find("<string>")? + "<string>".len();
    let end = start + rest[start..].find("</string>")?;
    let program = rest[start..end].trim();
    if program.is_empty() {
        return None;
    }
    Some(PathBuf::from(xml_unescape(program)))
}

/// The binary the installed LaunchAgent will run, if there is a plist to read.
pub fn registered_exe_path() -> Option<PathBuf> {
    parse_program_path(&fs::read_to_string(get_plist_path().ok()?).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_plist_content() {
        let content = generate_plist_content("/usr/local/bin/dev-prune", 2);
        assert!(content.contains("<string>com.devprune.daemon</string>"));
        assert!(content.contains("<string>/usr/local/bin/dev-prune</string>"));
        assert!(content.contains("<string>run</string>"));
        assert!(content.contains("<string>--yes</string>"));
        assert!(content.contains("<string>--daemon</string>"));
        assert!(content.contains("<integer>172800</integer>"));
    }

    #[test]
    fn test_generate_plist_honours_interval() {
        assert!(generate_plist_content("/x", 7).contains("<integer>604800</integer>"));
        assert!(generate_plist_content("/x", 0).contains("<integer>86400</integer>"));
    }

    #[test]
    fn the_plist_says_what_it_is_and_where_it_runs() {
        let content = generate_plist_content("/usr/local/bin/dev-prune", 3);
        assert!(content.contains(constants::SCHEDULER_DESCRIPTION));
        assert!(content.contains("<key>WorkingDirectory</key>"));
        assert!(content.contains("<string>/usr/local/bin</string>"));
        assert_eq!(parse_interval_days(&content), Some(3));
    }

    #[test]
    fn test_generate_plist_escapes_xml() {
        let content = generate_plist_content("/home/a&b/dev-prune", 2);
        assert!(content.contains("<string>/home/a&amp;b/dev-prune</string>"));
    }

    #[test]
    fn the_registered_binary_is_read_back_out_of_what_we_wrote() {
        let plist = generate_plist_content("/usr/local/bin/dev-prune", 2);
        assert_eq!(
            parse_program_path(&plist),
            Some(PathBuf::from("/usr/local/bin/dev-prune"))
        );
    }

    #[test]
    fn the_label_is_not_mistaken_for_the_program() {
        // `Label` is the first `<string>` in the document; the program is the first one
        // after the `ProgramArguments` key, which is why the search starts there.
        let path = parse_program_path(&generate_plist_content("/x/dev-prune", 2)).unwrap();
        assert_eq!(path, PathBuf::from("/x/dev-prune"));
    }

    #[test]
    fn an_escaped_path_round_trips() {
        let plist = generate_plist_content("/home/a&b/dev-prune", 2);
        assert_eq!(
            parse_program_path(&plist),
            Some(PathBuf::from("/home/a&b/dev-prune"))
        );
    }

    #[test]
    fn a_plist_that_is_not_ours_answers_nothing() {
        assert!(parse_program_path("<plist><dict /></plist>").is_none());
    }
}
