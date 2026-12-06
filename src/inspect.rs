// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! What the status inspector says about one repository beyond what the scan collects.
//!
//! The dashboard and `devp status --json` both read it from here, so a person and an
//! agent are told the same things about the same repository.

use std::path::{Path, PathBuf};

use crate::constants;
use crate::engine::{RepoStatusEntry, SkipReason};

/// How many weeks of commits the histogram covers: half a year shows whether a repository
/// was abandoned or is just quiet this month.
pub const HISTOGRAM_WEEKS: usize = 26;

/// How many of the largest entries inside the bloat directories are listed.
pub const LARGEST_ENTRIES: usize = 5;

/// The figures that cost a `git log` and a second look inside the bloat directories, so
/// the dashboard collects them for one repository at a time, when somebody looks.
#[derive(Debug, Default)]
pub struct RepoDetail {
    /// Commits per week, oldest first. `None` when git would not read the history.
    pub weekly_commits: Option<Vec<u32>>,
    /// The largest top-level entries inside the bloat directories, largest first, each
    /// named `<bloat dir>/<entry>`.
    pub largest: Vec<(String, u64)>,
    /// Each detected adapter and the lockfiles it would rebuild from, as paths inside
    /// the repository.
    pub lockfiles: Vec<(String, Vec<String>)>,
}

/// Whether there is anything on disk that can be asked about.
pub fn is_readable(repo: &RepoStatusEntry) -> bool {
    !matches!(
        repo.reason,
        SkipReason::PathMissing | SkipReason::UntrustedOwner
    )
}

/// The detail for one repository.
pub fn detail(repo: &RepoStatusEntry) -> RepoDetail {
    details(std::slice::from_ref(repo))
        .pop()
        .flatten()
        .unwrap_or_default()
}

/// [`detail`] for every repository in `repos`, in the same order. `None` for one that
/// cannot be read at all.
///
/// Every directory is sized in one shared walk rather than one walk per repository, so
/// asking about eighty repositories does not start eighty sets of sizing threads.
pub fn details(repos: &[RepoStatusEntry]) -> Vec<Option<RepoDetail>> {
    let readable: Vec<bool> = repos
        .iter()
        .map(|r| is_readable(r) && r.path.exists())
        .collect();
    let groups: Vec<Vec<(String, PathBuf)>> = repos
        .iter()
        .zip(&readable)
        .map(|(repo, ok)| {
            if !ok {
                return Vec::new();
            }
            repo.bloat_dirs
                .iter()
                .map(|b| (b.name.clone(), b.path.clone()))
                .collect()
        })
        .collect();
    let largest = largest_in_each(&groups, LARGEST_ENTRIES);
    let commits = crate::parallel::map_ordered(
        repos,
        crate::parallel::worker_count(repos.len()),
        |i, repo| readable[i].then(|| weekly_commits(&repo.path)),
    );

    repos
        .iter()
        .zip(commits)
        .zip(largest)
        .map(|((repo, weekly_commits), largest)| {
            Some(RepoDetail {
                weekly_commits: weekly_commits?,
                largest,
                lockfiles: lockfiles(repo),
            })
        })
        .collect()
}

/// Commits per week over the last [`HISTOGRAM_WEEKS`] weeks, oldest first, or `None` when
/// git will not read the repository.
fn weekly_commits(repo: &Path) -> Option<Vec<u32>> {
    // A stall gives no histogram rather than a view that waits on it forever.
    let output = crate::scanner::git::git_output(
        repo,
        &[
            "log",
            &format!("--since={HISTOGRAM_WEEKS}.weeks"),
            "--format=%ct",
        ],
        crate::scanner::git::stall_ceiling(),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let stamps: Vec<i64> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect();
    Some(bucket_by_week(
        &stamps,
        chrono::Utc::now().timestamp(),
        HISTOGRAM_WEEKS,
    ))
}

/// Count `stamps` (Unix seconds) into `weeks` week-long buckets ending at `now`, oldest
/// bucket first. Anything outside the window is dropped, including a commit dated in the
/// future by a skewed clock.
fn bucket_by_week(stamps: &[i64], now: i64, weeks: usize) -> Vec<u32> {
    const WEEK: i64 = 7 * 24 * 60 * 60;
    let mut buckets = vec![0u32; weeks];
    for &t in stamps {
        if t > now {
            continue;
        }
        let age = ((now - t) / WEEK) as usize;
        if age < weeks {
            buckets[weeks - 1 - age] += 1;
        }
    }
    buckets
}

/// For each group of bloat directories, its `n` largest top-level entries, largest first.
/// Top level only: inside `node_modules` that is one line per package, which is the level
/// a person can act on. Symlinked entries are not followed, the same as every other size
/// in this tool.
fn largest_in_each(groups: &[Vec<(String, PathBuf)>], n: usize) -> Vec<Vec<(String, u64)>> {
    let mut entries: Vec<Vec<(String, u64)>> = groups.iter().map(|_| Vec::new()).collect();
    // The directories among them are sized together afterwards; these say where each
    // size belongs.
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut owners: Vec<(usize, usize)> = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        for (name, dir) in group {
            let Ok(read) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in read.flatten() {
                let size = match entry.file_type() {
                    Ok(t) if t.is_dir() => {
                        dirs.push(entry.path());
                        owners.push((g, entries[g].len()));
                        0
                    }
                    Ok(t) if t.is_file() => entry.metadata().map(|m| m.len()).unwrap_or(0),
                    _ => 0,
                };
                entries[g].push((
                    format!("{name}/{}", entry.file_name().to_string_lossy()),
                    size,
                ));
            }
        }
    }
    let helpers = crate::parallel::worker_count(usize::MAX).saturating_sub(1);
    let sizes = crate::adapters::dir_sizes(&dirs, None, helpers);
    for ((g, i), size) in owners.into_iter().zip(sizes) {
        entries[g][i].1 = size;
    }
    for list in &mut entries {
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        list.truncate(n);
    }
    entries
}

/// Why a prune pass would leave this repository alone, in a sentence, or `None` for one
/// it would act on.
pub fn why_not_a_candidate(repo: &RepoStatusEntry) -> Option<String> {
    match &repo.reason {
        SkipReason::Candidate => None,
        SkipReason::Active => Some(match repo.last_activity {
            Some(at) => format!(
                "Last activity was {} days ago. It waits until {} days have passed.",
                (chrono::Utc::now() - at).num_days().max(0),
                repo.idle_days
            ),
            None => format!("It waits until {} idle days have passed.", repo.idle_days),
        }),
        SkipReason::Ignored => Some(ignored_by(repo)),
        SkipReason::NoBloat => {
            Some("No dependency or build folder large enough to remove was found here.".to_string())
        }
        SkipReason::PathMissing => Some(missing(repo)),
        SkipReason::ConfigError(e) => Some(format!("Its dev-prune config cannot be read: {e}")),
        SkipReason::UntrustedOwner => Some(
            "Git refuses to read it because another account owns the folder. \
             Run `devp trust --fix-ownership`."
                .to_string(),
        ),
    }
}

/// What happens next to an entry whose folder is gone, so that "Path missing" does not
/// read as something that stays forever. A drive that is not connected also reads as
/// missing here, and those entries do stay, so the sentence has to say both.
fn missing(repo: &RepoStatusEntry) -> String {
    let worktree = if repo.entry.main_git_dir.is_some() {
        format!(
            "It was a Git worktree, so it leaves {} day after Git stops listing it. ",
            constants::REMOVED_WORKTREE_GRACE_DAYS
        )
    } else {
        String::new()
    };
    format!(
        "The folder is not there any more. {worktree}On a connected drive it leaves this \
         list after {} days, or now with `devp unlink --missing`. An entry on a drive that \
         is not connected is kept.",
        constants::MISSING_ENTRY_GRACE_DAYS
    )
}

/// Which of the three ways of ignoring a repository is in force, in the order the scan
/// tests them.
fn ignored_by(repo: &RepoStatusEntry) -> String {
    if !repo.entry.enabled {
        "It is switched off in dev-prune's repository list.".to_string()
    } else if repo.path.join(constants::DEVPRUNE_IGNORE_FILE).exists() {
        format!(
            "It holds an `{}` marker file.",
            constants::DEVPRUNE_IGNORE_FILE
        )
    } else {
        "Its dev-prune config file says to ignore it.".to_string()
    }
}

/// The lockfiles each detected adapter would rebuild from. Looked for at the root and
/// beside each bloat directory, which is where the projects that hold something are.
fn lockfiles(repo: &RepoStatusEntry) -> Vec<(String, Vec<String>)> {
    if repo.adapters.is_empty() {
        return Vec::new();
    }
    let mut projects: Vec<&Path> = vec![repo.path.as_path()];
    for dir in &repo.bloat_dirs {
        if let Some(parent) = dir.path.parent()
            && !projects.contains(&parent)
        {
            projects.push(parent);
        }
    }

    crate::adapters::get_all_adapters()
        .iter()
        .filter(|adapter| repo.adapters.iter().any(|name| name == adapter.name()))
        .map(|adapter| {
            let found = projects
                .iter()
                .flat_map(|project| {
                    adapter
                        .lockfiles()
                        .iter()
                        .map(|file| project.join(file))
                        .filter(|path| path.is_file())
                })
                .map(|path| crate::workspace::relative_label(&repo.path, &path))
                .collect();
            (adapter.name().to_string(), found)
        })
        .collect()
}

/// The command that puts back what a prune removes here, or `None` where there is
/// nothing it could put back. It does not depend on whether a prune would act: restoring
/// is the way back, and stays on offer for a repository that has since been ignored.
pub fn restore_command(repo: &RepoStatusEntry) -> Option<String> {
    let has_something = repo.reclaimable_bytes > 0 || repo.entry.last_pruned_at.is_some();
    if !has_something || matches!(repo.reason, SkipReason::PathMissing) {
        return None;
    }
    let path = crate::output::clean_path(&repo.path);
    Some(if path.contains(' ') {
        format!("devp restore \"{path}\"")
    } else {
        format!("devp restore {path}")
    })
}

/// The drive a repository was last seen on, as a person would name it.
pub fn volume_name(repo: &RepoStatusEntry) -> Option<String> {
    let id = repo.entry.volume_id.as_deref()?;
    Some(match repo.entry.volume_label.as_deref() {
        Some(label) if !label.is_empty() => format!("{label} ({id})"),
        _ => id.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RepoEntry;

    fn repo(path: &Path, reason: SkipReason) -> RepoStatusEntry {
        RepoStatusEntry {
            path: path.to_path_buf(),
            entry: RepoEntry::new(),
            reason,
            adapters: Vec::new(),
            bloat_dirs: Vec::new(),
            reclaimable_bytes: 0,
            reclaimable_by_adapter: Vec::new(),
            last_activity: None,
            idle_days: 15,
            tools: Vec::new(),
        }
    }

    #[test]
    fn weeks_are_bucketed_oldest_first_and_the_window_is_strict() {
        const WEEK: i64 = 7 * 24 * 60 * 60;
        let now = 100 * WEEK;
        let stamps = [
            now,            // this week
            now - 10,       // this week
            now - WEEK - 1, // last week
            now - 3 * WEEK, // outside a 3-week window
            now + 60,       // a skewed clock in the future
        ];
        assert_eq!(bucket_by_week(&stamps, now, 3), vec![0, 1, 2]);
    }

    #[test]
    fn largest_entries_are_sorted_labelled_and_truncated_per_repository() {
        let dir = tempfile::tempdir().unwrap();
        let modules = dir.path().join("node_modules");
        std::fs::create_dir_all(modules.join("big")).unwrap();
        std::fs::write(modules.join("big").join("a.bin"), vec![0u8; 4096]).unwrap();
        std::fs::write(modules.join("small.txt"), vec![0u8; 10]).unwrap();
        std::fs::write(modules.join("mid.txt"), vec![0u8; 100]).unwrap();
        let other = dir.path().join("target");
        std::fs::create_dir_all(other.join("debug")).unwrap();
        std::fs::write(other.join("debug").join("b.bin"), vec![0u8; 8192]).unwrap();

        let groups = vec![
            vec![("node_modules".to_string(), modules)],
            Vec::new(),
            vec![("target".to_string(), other)],
        ];
        let top = largest_in_each(&groups, 2);
        let names: Vec<&str> = top[0].iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["node_modules/big", "node_modules/mid.txt"]);
        assert!(top[0][0].1 >= 4096);
        assert!(top[1].is_empty());
        assert_eq!(top[2][0].0, "target/debug");
        assert!(top[2][0].1 >= 8192);
    }

    #[test]
    fn only_a_candidate_has_no_reason_to_be_left_alone() {
        let here = Path::new("/code/r");
        assert_eq!(
            why_not_a_candidate(&repo(here, SkipReason::Candidate)),
            None
        );
        let mut active = repo(here, SkipReason::Active);
        active.last_activity = Some(chrono::Utc::now() - chrono::Duration::days(3));
        let why = why_not_a_candidate(&active).unwrap();
        assert!(
            why.contains("3 days ago") && why.contains("15 days"),
            "{why}"
        );
        let mut off = repo(here, SkipReason::Ignored);
        off.entry.enabled = false;
        assert!(why_not_a_candidate(&off).unwrap().contains("switched off"));
    }

    #[test]
    fn lockfiles_are_named_relative_to_the_repository() {
        let tmp = tempfile::TempDir::new().unwrap();
        let web = tmp.path().join("web");
        std::fs::create_dir_all(web.join("node_modules")).unwrap();
        std::fs::write(web.join("package-lock.json"), "{}").unwrap();
        let mut r = repo(tmp.path(), SkipReason::Candidate);
        r.adapters = vec!["npm".to_string()];
        r.bloat_dirs = vec![crate::adapters::BloatDir {
            name: "web/node_modules".to_string(),
            path: web.join("node_modules"),
            size_bytes: 1,
            shared_bytes: 0,
        }];
        assert_eq!(
            detail(&r).lockfiles,
            vec![("npm".to_string(), vec!["web/package-lock.json".to_string()])]
        );
    }

    #[test]
    fn a_restore_command_is_offered_only_where_it_can_do_something() {
        let mut r = repo(Path::new("/code/my app"), SkipReason::NoBloat);
        assert_eq!(restore_command(&r), None);
        r.entry.last_pruned_at = Some(chrono::Utc::now());
        assert!(restore_command(&r).unwrap().starts_with("devp restore \""));
        r.reason = SkipReason::PathMissing;
        assert_eq!(restore_command(&r), None);
    }

    #[test]
    fn details_come_back_in_the_order_asked_and_skip_what_is_gone() {
        let tmp = tempfile::TempDir::new().unwrap();
        let repos = vec![
            repo(&tmp.path().join("gone"), SkipReason::PathMissing),
            repo(tmp.path(), SkipReason::NoBloat),
        ];
        let found = details(&repos);
        assert!(found[0].is_none());
        assert!(found[1].is_some());
    }
}
