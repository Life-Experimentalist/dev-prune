// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! What the scheduler did, written down.
//!
//! The scheduled pass runs without a console, so everything it printed went nowhere. A
//! repository it skipped on every pass for two weeks left no trace but a task result
//! code, and the only way to ask why was to guess. Two files in the config directory
//! answer that now:
//!
//! - `scheduler.log`, plain lines for a person to read: passes, per-repository
//!   decisions, self-updates and changes to the schedule. Size-bounded: at the cap it
//!   moves to `scheduler.log.1`, replacing the one before.
//! - `last-scheduled-pass.json`, the most recent scheduled pass as data, which
//!   `devp doctor`, `devp daemon status` and `devp status --json` read. Manual passes
//!   never touch it, so typing `devp run` cannot erase the evidence.
//!
//! Nothing here is load-bearing: every write is best-effort, because a pass that cannot
//! write down what it did must still be able to do it.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{Registry, Settings};
use crate::constants;

/// What happened to one repository, or one directory in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Pruned,
    /// Left alone for a reason that is not a fault.
    Skipped,
    /// Wanted pruning and could not be pruned.
    Failed,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Pruned => "pruned",
            Outcome::Skipped => "skipped",
            Outcome::Failed => "failed",
        }
    }
}

/// One line of the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoOutcome {
    pub path: PathBuf,
    /// The directory within the repository, or `None` when the decision covers all of it.
    pub directory: Option<String>,
    pub adapter: Option<String>,
    pub outcome: Outcome,
    /// A plain sentence, with a failed command's own last words where there are any.
    pub reason: String,
}

/// Where a pass had got to when the report was last written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PassState {
    /// Still going, or stopped from outside before it could say how it ended.
    Running,
    Finished,
    /// Ended with an error, which includes any repository that could not be pruned.
    Failed,
    /// Never started on the repositories at all.
    Skipped,
}

/// The settings that decide what a pass does, as they were when it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsSnapshot {
    pub idle_days: u64,
    pub check_interval_days: u64,
    pub allow_manifest_rewrite: bool,
    pub command_timeout_secs: u64,
    pub min_size_mb: u64,
    pub require_confirmation: bool,
    pub auto_update: bool,
}

impl SettingsSnapshot {
    fn of(settings: &Settings) -> Self {
        Self {
            idle_days: settings.idle_days,
            check_interval_days: settings.check_interval_days,
            allow_manifest_rewrite: settings.allow_manifest_rewrite,
            command_timeout_secs: settings.command_timeout_secs,
            min_size_mb: settings.min_size_mb,
            require_confirmation: settings.require_confirmation,
            auto_update: settings.auto_update,
        }
    }

    fn describe(&self) -> String {
        format!(
            "idle_days={} check_interval_days={} allow_manifest_rewrite={} \
             command_timeout_secs={} min_size_mb={} require_confirmation={} auto_update={}",
            self.idle_days,
            self.check_interval_days,
            self.allow_manifest_rewrite,
            self.command_timeout_secs,
            self.min_size_mb,
            self.require_confirmation,
            self.auto_update
        )
    }
}

/// The most recent scheduled pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassReport {
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub state: PassState,
    /// Why the pass failed or was skipped.
    pub message: Option<String>,
    pub devp_version: String,
    pub devp_path: PathBuf,
    /// Absent when the pass ended before the registry was read.
    pub settings: Option<SettingsSnapshot>,
    pub bytes_freed: u64,
    pub repositories: Vec<RepoOutcome>,
}

impl PassReport {
    pub fn count(&self, outcome: Outcome) -> usize {
        self.repositories
            .iter()
            .filter(|r| r.outcome == outcome)
            .count()
    }

    /// What this pass said about one repository.
    pub fn about<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a RepoOutcome> {
        self.repositories.iter().filter(move |r| r.path == path)
    }

    /// Whether something went wrong that a person would want to hear about.
    pub fn needs_attention(&self) -> bool {
        self.state != PassState::Finished || self.count(Outcome::Failed) > 0
    }

    /// The failures, one line each, at most `limit` of them and then how many are left.
    pub fn failure_lines(&self, limit: usize) -> Vec<String> {
        let failed: Vec<&RepoOutcome> = self
            .repositories
            .iter()
            .filter(|r| r.outcome == Outcome::Failed)
            .collect();
        let mut lines: Vec<String> = failed
            .iter()
            .take(limit)
            .map(|r| {
                format!(
                    "{}{}: {}",
                    crate::output::clean_path(&r.path),
                    r.directory
                        .as_deref()
                        .map(|d| format!(" [{d}]"))
                        .unwrap_or_default(),
                    r.reason.lines().next().unwrap_or_default()
                )
            })
            .collect();
        if failed.len() > limit {
            lines.push(format!("and {} more", failed.len() - limit));
        }
        lines
    }

    /// One line saying how the pass went.
    pub fn headline(&self) -> String {
        let when = self
            .started_at
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M");
        let counts = format!(
            "{} pruned ({}), {} skipped, {} failed",
            self.count(Outcome::Pruned),
            crate::output::format_bytes(self.bytes_freed),
            self.count(Outcome::Skipped),
            self.count(Outcome::Failed)
        );
        match self.state {
            PassState::Finished => format!("{when}: {counts}"),
            PassState::Failed => format!("{when}: ended with an error, {counts}"),
            PassState::Running => {
                format!("{when}: no end recorded (still running, or stopped part-way), {counts}")
            }
            PassState::Skipped => format!(
                "{when}: did not run. {}",
                self.message.as_deref().unwrap_or_default()
            ),
        }
    }
}

pub fn log_path() -> Result<PathBuf> {
    Ok(Registry::config_dir()?.join(constants::SCHEDULER_LOG_FILENAME))
}

pub fn report_path() -> Result<PathBuf> {
    Ok(Registry::config_dir()?.join(constants::LAST_SCHEDULED_PASS_FILENAME))
}

/// The last scheduled pass, or `None` when none is recorded or the file cannot be read.
pub fn last_pass() -> Option<PassReport> {
    load_report(&report_path().ok()?).ok().flatten()
}

pub fn load_report(path: &Path) -> Result<Option<PassReport>> {
    if !path.exists() {
        return Ok(None);
    }
    let raw =
        fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    serde_json::from_str(&raw)
        .map(Some)
        .with_context(|| format!("Failed to parse {}", path.display()))
}

/// Add one event to the scheduler log.
pub fn event(message: &str) {
    if let Ok(path) = log_path() {
        let _ = append_line(
            &path,
            message,
            Utc::now(),
            constants::SCHEDULER_LOG_MAX_BYTES,
        );
    }
}

/// [`event`] against an explicit file and ceiling. The testable half.
pub fn append_line(
    path: &Path,
    message: &str,
    at: DateTime<Utc>,
    max_bytes: u64,
) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let flat = redact(message)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    let line = format!("{} {flat}\n", at.to_rfc3339_opts(SecondsFormat::Secs, true));
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size > 0 && size + line.len() as u64 > max_bytes {
        let rotated = path.with_file_name(constants::SCHEDULER_LOG_ROTATED_FILENAME);
        fs::rename(path, rotated)?;
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

/// Blank anything in a tool's output that looks like a credential.
///
/// Package managers quote registry URLs and configuration back in their errors, and this
/// text is now kept on disk and shown by `doctor`, which people paste into bug reports.
/// It errs towards blanking: losing a harmless word costs nothing.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // Set by a word that announces a credential in the one after it.
    let mut value_follows = false;
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end_matches(char::is_whitespace);
        let space = &piece[word.len()..];
        if word.is_empty() {
            out.push_str(piece);
            continue;
        }
        let lower = word.to_ascii_lowercase();
        let is_scheme = constants::SECRET_SCHEMES.contains(&lower.as_str());
        if value_follows && !is_scheme {
            out.push_str(constants::REDACTED);
            value_follows = false;
        } else if is_scheme || lower.ends_with(constants::SECRET_HEADER) {
            out.push_str(word);
            value_follows = true;
        } else {
            let (clean, announces) = redact_word(word);
            out.push_str(&clean);
            value_follows = announces;
        }
        out.push_str(space);
    }
    out
}

/// One word of [`redact`]. The flag says the value is in the next word.
fn redact_word(word: &str) -> (String, bool) {
    let mut word = word.to_string();

    // `scheme://user:password@host`.
    let mut from = 0;
    while let Some(found) = word[from..].find("://") {
        let start = from + found + 3;
        let end = word[start..]
            .find(['/', '?', '#', '"', '\''])
            .map_or(word.len(), |i| start + i);
        if let Some(at) = word[start..end].rfind('@') {
            word.replace_range(start..start + at, constants::REDACTED);
        }
        from = start;
    }

    // `_authToken=…`, `password: …`, `"token":"…"`.
    let lower = word.to_ascii_lowercase();
    for key in constants::SECRET_KEYS {
        let Some(found) = lower.find(key) else {
            continue;
        };
        let rest = &word[found + key.len()..];
        let after_quote = rest.trim_start_matches(['"', '\'']);
        let Some(value) = after_quote.strip_prefix(['=', ':']) else {
            continue;
        };
        let value = value.trim_start_matches(['"', '\'']);
        if value.is_empty() {
            return (word, true);
        }
        let start = word.len() - value.len();
        let end = value
            .find(['&', '"', '\''])
            .map_or(word.len(), |i| start + i);
        word.replace_range(start..end, constants::REDACTED);
        return (word, false);
    }

    // A token pasted on its own, recognisable by its issuer's prefix.
    for prefix in constants::SECRET_PREFIXES {
        if let Some(found) = word.find(prefix) {
            let body = word[found + prefix.len()..]
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .count();
            if body >= constants::SECRET_MIN_BODY {
                word.replace_range(found.., constants::REDACTED);
                break;
            }
        }
    }
    (word, false)
}

/// A reason fit to keep: credentials blanked, and bounded.
///
/// Past the cap the middle goes. The first line names the command that failed and the end
/// of its output is where a package manager says why.
pub fn tidy_reason(text: &str) -> String {
    let clean = redact(text.trim());
    let max = constants::SCHEDULER_REASON_MAX_CHARS;
    if clean.chars().count() <= max {
        return clean;
    }
    let first: String = clean
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(max / 4)
        .collect();
    let keep = max - first.chars().count();
    let skip = clean.chars().count() - keep;
    let tail: String = clean.chars().skip(skip).collect();
    format!("{first}\n...\n{tail}")
}

/// Write the report the way the registry is written: a temporary file, then a rename.
fn write_report(path: &Path, report: &PassReport) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create config dir {}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let json = serde_json::to_vec_pretty(report).context("Failed to serialize the pass report")?;
    {
        let mut file =
            fs::File::create(&tmp).with_context(|| format!("Failed to write {}", tmp.display()))?;
        file.write_all(&json)
            .with_context(|| format!("Failed to write {}", tmp.display()))?;
        file.sync_all()
            .with_context(|| format!("Failed to flush {}", tmp.display()))?;
    }
    fs::rename(&tmp, path).with_context(|| format!("Failed to rename into {}", path.display()))
}

/// The record of one pass as it happens.
///
/// Inactive for everything but a real scheduled pass, so the pass code calls it without
/// asking which kind it is.
pub struct Journal {
    active: Option<Active>,
}

struct Active {
    dir: PathBuf,
    report: PassReport,
    begun: bool,
}

impl Journal {
    /// A journal that records nothing.
    pub fn off() -> Self {
        Self { active: None }
    }

    /// The journal of a scheduled pass, in the real config directory.
    pub fn scheduled() -> Self {
        Registry::config_dir().map_or_else(|_| Self::off(), Self::in_dir)
    }

    pub fn in_dir(dir: PathBuf) -> Self {
        Self {
            active: Some(Active {
                dir,
                report: PassReport {
                    started_at: Utc::now(),
                    finished_at: None,
                    state: PassState::Running,
                    message: None,
                    devp_version: constants::VERSION.to_string(),
                    devp_path: std::env::current_exe().unwrap_or_default(),
                    settings: None,
                    bytes_freed: 0,
                    repositories: Vec::new(),
                },
                begun: false,
            }),
        }
    }

    /// The pass has the run lock and is about to start.
    ///
    /// Written before any work, so a pass that is killed, loses power or hangs still
    /// leaves the fact that it started.
    pub fn begin(&mut self) {
        let Some(active) = &mut self.active else {
            return;
        };
        active.begun = true;
        active.log(&format!(
            "pass: started, trigger=scheduled version={} exe={}",
            active.report.devp_version,
            active.report.devp_path.display()
        ));
        active.save();
    }

    pub fn settings(&mut self, settings: &Settings) {
        let Some(active) = &mut self.active else {
            return;
        };
        let snapshot = SettingsSnapshot::of(settings);
        active.log(&format!("pass: settings {}", snapshot.describe()));
        active.report.settings = Some(snapshot);
        active.save();
    }

    /// Record a decision, replacing any earlier one about the same thing.
    ///
    /// A decision about a whole repository (no directory, no adapter) replaces what was
    /// said about its directories: "it became active again" is the truth about every
    /// candidate found in it.
    pub fn decide(
        &mut self,
        path: &Path,
        directory: Option<&str>,
        adapter: Option<&str>,
        outcome: Outcome,
        reason: &str,
    ) {
        let Some(active) = &mut self.active else {
            return;
        };
        let reason = tidy_reason(reason);
        active.log(&format!(
            "repo: {} {}{}: {reason}",
            outcome.label(),
            path.display(),
            directory.map(|d| format!(" [{d}]")).unwrap_or_default()
        ));
        let whole = directory.is_none() && adapter.is_none();
        active.report.repositories.retain(|r| {
            if r.path != path {
                return true;
            }
            if whole || (r.directory.is_none() && r.adapter.is_none()) {
                return false;
            }
            // A note about one adapter (it waits longer) stands beside the directories
            // of the others. A directory is one thing whoever reports on it.
            match directory {
                Some(_) => r.directory.as_deref() != directory,
                None => r.directory.is_some() || r.adapter.as_deref() != adapter,
            }
        });
        active.report.repositories.push(RepoOutcome {
            path: path.to_path_buf(),
            directory: directory.map(str::to_string),
            adapter: adapter.map(str::to_string),
            outcome,
            reason,
        });
    }

    /// Whether anything has been said about this repository yet.
    pub fn mentions(&self, path: &Path) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.report.repositories.iter().any(|r| r.path == path))
    }

    pub fn freed(&mut self, bytes: u64) {
        if let Some(active) = &mut self.active {
            active.report.bytes_freed = active.report.bytes_freed.saturating_add(bytes);
        }
    }

    /// Persist what is known so far.
    pub fn save(&self) {
        if let Some(active) = &self.active {
            active.save();
        }
    }

    /// Close the report with how the pass ended. A journal that never began means the
    /// pass body never ran, which on this path means another devp held the run lock.
    pub fn finish(&mut self, error: Option<&str>) {
        let Some(active) = &mut self.active else {
            return;
        };
        let (state, message) = match error {
            Some(error) => (PassState::Failed, Some(tidy_reason(error))),
            None if active.begun => (PassState::Finished, None),
            None => (
                PassState::Skipped,
                Some(
                    "Another devp was already running a pass on this device; the next \
                     scheduled pass will try again."
                        .to_string(),
                ),
            ),
        };
        active.report.state = state;
        active.report.message = message;
        active.report.finished_at = Some(Utc::now());
        active.report.repositories.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.directory.cmp(&b.directory))
        });
        let line = format!(
            "pass: ended, {}{}",
            active.report.headline(),
            active
                .report
                .message
                .as_deref()
                .filter(|_| state == PassState::Failed)
                .map(|m| format!(" ({m})"))
                .unwrap_or_default()
        );
        active.log(&line);
        active.save();
    }
}

impl Active {
    fn log(&self, message: &str) {
        let path = self.dir.join(constants::SCHEDULER_LOG_FILENAME);
        let _ = append_line(
            &path,
            message,
            Utc::now(),
            constants::SCHEDULER_LOG_MAX_BYTES,
        );
    }

    fn save(&self) {
        let path = self.dir.join(constants::LAST_SCHEDULED_PASS_FILENAME);
        let _ = write_report(&path, &self.report);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn report_in(dir: &TempDir) -> PassReport {
        load_report(&dir.path().join(constants::LAST_SCHEDULED_PASS_FILENAME))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn credentials_never_reach_the_log() {
        let secrets = [
            "GET https://ci:hunter2secret@registry.example.com/pkg failed",
            "//registry.example.com/:_authToken=abc123secret",
            "Authorization: Bearer abc123secret",
            "password: abc123secret",
            "{\"token\":\"abc123secret\"}",
            "bad token ghp_abc123secretabc123secretabc123 rejected",
            "https://example.com/x?access_token=abc123secret&page=2",
        ];
        for secret in secrets {
            let clean = redact(secret);
            assert!(
                !clean.contains("abc123secret") && !clean.contains("hunter2secret"),
                "{secret} -> {clean}"
            );
        }
    }

    #[test]
    fn ordinary_tool_output_is_left_as_it_was() {
        let text = "npm error code EALLOWREMOTE\n\
                    npm error Refusing to fetch \"https://registry.npmjs.org/@tailwindcss/oxide/-/oxide-4.2.4.tgz\"\n\
                    V:\\Code\\token-server  npm_config_registry is set";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn a_long_reason_keeps_the_command_and_the_last_words() {
        let long = format!(
            "npm install failed (exit code 1):\n{}\nthe real cause",
            "noise\n".repeat(2000)
        );
        let tidy = tidy_reason(&long);
        assert!(tidy.starts_with("npm install failed"), "{tidy}");
        assert!(tidy.ends_with("the real cause"), "{tidy}");
        assert!(tidy.chars().count() <= constants::SCHEDULER_REASON_MAX_CHARS + 5);
    }

    #[test]
    fn the_log_stops_growing_at_its_ceiling() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(constants::SCHEDULER_LOG_FILENAME);
        for n in 0..200 {
            append_line(&path, &format!("event {n}\nsecond line"), Utc::now(), 1024).unwrap();
        }
        assert!(fs::metadata(&path).unwrap().len() <= 1024);
        let rotated = dir.path().join(constants::SCHEDULER_LOG_ROTATED_FILENAME);
        assert!(fs::metadata(rotated).unwrap().len() <= 1024);
        let current = fs::read_to_string(&path).unwrap();
        assert!(current.contains("event 199 | second line"), "{current}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_pass_that_is_killed_still_says_it_started() {
        let dir = TempDir::new().unwrap();
        let mut journal = Journal::in_dir(dir.path().to_path_buf());
        journal.begin();
        let report = report_in(&dir);
        assert_eq!(report.state, PassState::Running);
        assert!(report.finished_at.is_none());
    }

    #[test]
    fn a_pass_that_never_got_the_lock_is_recorded_as_skipped() {
        let dir = TempDir::new().unwrap();
        Journal::in_dir(dir.path().to_path_buf()).finish(None);
        assert_eq!(report_in(&dir).state, PassState::Skipped);
    }

    #[test]
    fn a_later_decision_replaces_the_earlier_one() {
        let dir = TempDir::new().unwrap();
        let repo = Path::new("/code/app");
        let mut journal = Journal::in_dir(dir.path().to_path_buf());
        journal.begin();
        for name in ["node_modules", "web/node_modules"] {
            journal.decide(repo, Some(name), Some("npm"), Outcome::Skipped, "found");
        }
        journal.decide(
            repo,
            Some("node_modules"),
            Some("npm"),
            Outcome::Pruned,
            "done",
        );
        journal.finish(None);
        let report = report_in(&dir);
        assert_eq!(report.repositories.len(), 2);
        assert_eq!(report.count(Outcome::Pruned), 1);

        journal.decide(repo, None, Some("cargo"), Outcome::Skipped, "waits longer");
        journal.save();
        assert_eq!(report_in(&dir).repositories.len(), 3);

        journal.decide(repo, None, None, Outcome::Skipped, "active again");
        journal.save();
        assert_eq!(report_in(&dir).repositories.len(), 1);
    }

    #[test]
    fn the_failures_of_a_pass_are_listed_and_counted() {
        let dir = TempDir::new().unwrap();
        let mut journal = Journal::in_dir(dir.path().to_path_buf());
        journal.begin();
        for n in 0..4 {
            let repo = PathBuf::from(format!("/code/app{n}"));
            journal.decide(&repo, None, None, Outcome::Failed, "first line\nsecond");
        }
        journal.finish(None);
        let report = report_in(&dir);
        assert!(report.needs_attention());
        let lines = report.failure_lines(3);
        assert_eq!(lines.len(), 4);
        assert!(lines[0].ends_with(": first line"), "{}", lines[0]);
        assert_eq!(lines[3], "and 1 more");
        assert_eq!(report.about(Path::new("/code/app2")).count(), 1);

        let mut doc = serde_json::json!({});
        crate::json::attach_last_scheduled_pass(&mut doc, &report);
        assert_eq!(doc["last_scheduled_pass"]["state"], "finished");
        assert_eq!(
            doc["last_scheduled_pass"]["repositories"][0]["outcome"],
            "failed"
        );
    }

    #[test]
    fn a_journal_that_is_off_writes_nothing() {
        let mut journal = Journal::off();
        journal.begin();
        journal.decide(Path::new("/code/app"), None, None, Outcome::Failed, "x");
        journal.finish(Some("x"));
        assert!(!journal.mentions(Path::new("/code/app")));
    }
}
