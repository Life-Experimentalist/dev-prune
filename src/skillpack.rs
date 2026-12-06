// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! The AI skill as a versioned set of files, and the one place that keeps an installed
//! copy of it current.
//!
//! The skill is a lean `SKILL.md` plus `references/*.md` that an agent opens on demand.
//! Every copy of it on a machine (the config directory export and each agent's own skills
//! directory) is a *root*, and a root is kept in step with the binary by [`sync_root`].
//!
//! Three rules shape everything here, and each one comes from a way this could go wrong
//! on someone's machine:
//!
//! - **Only files devp wrote are ever removed.** A root carries a manifest of what devp
//!   put there and the hash of each file. A file a newer layout dropped is deleted only if
//!   the manifest lists it and its bytes still match; one the user edited, and anything
//!   they added themselves, is left alone.
//! - **An older binary never downgrades a newer skill.** Several installs of devp often
//!   share one agent directory, and the one that ran last must not win by being old.
//! - **Writes are atomic.** An agent can open the skill at any moment, including in the
//!   middle of an upgrade, so a file is staged beside its destination and renamed into
//!   place; nobody ever reads half of one.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::commands::skill::EMBEDDED_SKILL_MD;
use crate::commands::trust::sha256_of_bytes;
use crate::commands::update::compare_versions;
use crate::constants;

/// One file of the skill: its path inside a root, and its bytes.
#[derive(Debug, Clone, Copy)]
pub struct SkillFile {
    pub rel: &'static str,
    pub content: &'static str,
}

/// Embeds one reference file. Listed by hand rather than discovered, because `include_str!`
/// is resolved at compile time and `cargo package` only ships what `Cargo.toml` names.
macro_rules! reference {
    ($name:literal) => {
        SkillFile {
            rel: concat!("references/", $name),
            content: include_str!(concat!("../.agents/skills/dev-prune/references/", $name)),
        }
    };
}

/// Every file of the skill this binary carries. A new reference file goes here, and in the
/// `include` list of `Cargo.toml` so it is packaged.
pub const FILES: &[SkillFile] = &[
    SkillFile {
        rel: constants::SKILL_FILE_NAME,
        content: EMBEDDED_SKILL_MD,
    },
    reference!("adapters.md"),
    reference!("agent-rules.md"),
    reference!("automation.md"),
    reference!("caches.md"),
    reference!("changing-settings.md"),
    reference!("commands.md"),
    reference!("config.md"),
    reference!("docs.md"),
    reference!("install-and-update.md"),
    reference!("json.md"),
    reference!("safety.md"),
    reference!("troubleshooting.md"),
];

/// A skill release: the version it was written for and the files that make it up.
///
/// A value rather than constants so the tests can stand an older and a newer release side
/// by side; production only ever uses [`BUNDLED`].
#[derive(Debug, Clone, Copy)]
pub struct Pack {
    pub version: &'static str,
    pub files: &'static [SkillFile],
}

/// The skill this binary was built with.
pub const BUNDLED: Pack = Pack {
    version: env!("CARGO_PKG_VERSION"),
    files: FILES,
};

/// What a sync may do about a root that has no skill in it yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Create the skill where it is missing. For a setup pass the user consented to.
    Install,
    /// Bring an existing skill forward and install nothing where none exists. For the
    /// machine that turned auto-setup off: replacing a file it already accepted is
    /// maintenance, creating one is a new integration.
    Maintain,
}

/// The result of syncing one root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Synced {
    /// `Maintain` found no skill here, so nothing was written.
    Absent,
    /// Every file already matched.
    Current,
    /// Files were written or retired.
    Updated,
    /// The root holds a skill from a newer release than this binary, and was left alone.
    /// Carries that release's version.
    Newer(String),
    Failed(String),
}

/// What [`state`] finds in a root, without changing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootState {
    /// No skill is installed here.
    Missing,
    Current,
    /// Differs from this release. Names the files that a sync would write or remove.
    Stale(Vec<String>),
    /// A newer release than this binary is installed. Carries its version.
    Newer(String),
}

/// What devp recorded when it last wrote a root.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Manifest {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    version: String,
    /// Path relative to the root (forward slashes) to the SHA-256 of what devp wrote.
    #[serde(default)]
    files: BTreeMap<String, String>,
}

fn manifest_path(root: &Path) -> PathBuf {
    root.join(constants::SKILL_MANIFEST_FILENAME)
}

/// A missing, unreadable or malformed manifest is "devp has not recorded this root", the
/// same as a root from before manifests existed. It is never an error: the files it would
/// have described are rewritten by content comparison anyway.
fn read_manifest(root: &Path) -> Option<Manifest> {
    let text = fs::read_to_string(manifest_path(root)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The release a `SKILL.md` was written for: its frontmatter `version:` line.
fn frontmatter_version(skill_md: &str) -> Option<&str> {
    let mut lines = skill_md.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    lines
        .take_while(|l| l.trim() != "---")
        .find_map(|l| l.strip_prefix("version:"))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// Whether a manifest key may be joined to the root. The manifest is a file on the user's
/// disk that anything could have written, and a retired-file removal follows its paths, so
/// only plain relative paths count.
fn is_plain_relative(rel: &str) -> bool {
    !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

#[derive(Debug, Default)]
struct Plan {
    /// Whether the root holds a skill at all.
    present: bool,
    /// Set when the root must not be touched because a newer release owns it.
    newer: Option<String>,
    writes: Vec<&'static SkillFile>,
    removals: Vec<String>,
    /// The manifest text to write, when it differs from what is on disk.
    manifest: Option<String>,
}

impl Plan {
    fn is_empty(&self) -> bool {
        self.writes.is_empty() && self.removals.is_empty() && self.manifest.is_none()
    }

    fn touched(&self) -> Vec<String> {
        let mut names: Vec<String> = self.writes.iter().map(|f| f.rel.to_string()).collect();
        names.extend(self.removals.iter().cloned());
        if self.manifest.is_some() && names.is_empty() {
            names.push(constants::SKILL_MANIFEST_FILENAME.to_string());
        }
        names
    }
}

fn is_newer(installed: &str, ours: &str) -> bool {
    compare_versions(installed, ours) == Some(Ordering::Greater)
}

fn plan(root: &Path, pack: Pack) -> Plan {
    let manifest = read_manifest(root);
    let installed_skill = fs::read_to_string(root.join(constants::SKILL_FILE_NAME)).ok();
    let mut plan = Plan {
        present: installed_skill.is_some() || manifest.is_some(),
        ..Plan::default()
    };

    // The installed release: what the skill itself says, else what the manifest recorded.
    let installed_version = installed_skill
        .as_deref()
        .and_then(frontmatter_version)
        .map(str::to_string)
        .or_else(|| {
            manifest
                .as_ref()
                .map(|m| m.version.clone())
                .filter(|v| !v.is_empty())
        });
    if let Some(v) = installed_version
        && is_newer(&v, pack.version)
    {
        plan.newer = Some(v);
        return plan;
    }
    // A manifest from a layout this binary does not understand is a newer devp's, even if
    // its version string was lost.
    if let Some(m) = &manifest
        && m.schema > constants::SKILL_MANIFEST_SCHEMA
    {
        plan.newer = Some(m.version.clone());
        return plan;
    }

    for file in pack.files {
        let current = fs::read(root.join(file.rel)).ok();
        if current.as_deref() != Some(file.content.as_bytes()) {
            plan.writes.push(file);
        }
    }

    // Retired files: ones an earlier layout wrote that this one no longer has.
    if let Some(m) = &manifest {
        for (rel, recorded) in &m.files {
            if pack.files.iter().any(|f| f.rel == rel) || !is_plain_relative(rel) {
                continue;
            }
            // Removed only while it is still exactly what devp wrote. A differing hash
            // means someone edited it, and it is theirs now.
            if fs::read(root.join(rel)).is_ok_and(|b| sha256_of_bytes(&b) == *recorded) {
                plan.removals.push(rel.clone());
            }
        }
    }

    let wanted = render_manifest(pack);
    if fs::read_to_string(manifest_path(root)).ok().as_deref() != Some(wanted.as_str()) {
        plan.manifest = Some(wanted);
    }
    plan
}

fn render_manifest(pack: Pack) -> String {
    let manifest = Manifest {
        schema: constants::SKILL_MANIFEST_SCHEMA,
        version: pack.version.to_string(),
        files: pack
            .files
            .iter()
            .map(|f| (f.rel.to_string(), sha256_of_bytes(f.content.as_bytes())))
            .collect(),
    };
    let mut text = serde_json::to_string_pretty(&manifest).unwrap_or_default();
    text.push('\n');
    text
}

/// What is installed in `root`, without changing it.
pub fn state(root: &Path, pack: Pack) -> RootState {
    let plan = plan(root, pack);
    if let Some(v) = plan.newer {
        return RootState::Newer(v);
    }
    if !plan.present {
        return RootState::Missing;
    }
    if plan.is_empty() {
        RootState::Current
    } else {
        RootState::Stale(plan.touched())
    }
}

/// Bring `root` in line with `pack`.
pub fn sync_root(root: &Path, pack: Pack, mode: Mode) -> Synced {
    let plan = plan(root, pack);
    if let Some(v) = plan.newer {
        return Synced::Newer(v);
    }
    if !plan.present && mode == Mode::Maintain {
        return Synced::Absent;
    }
    if plan.is_empty() {
        return Synced::Current;
    }
    match apply(root, &plan) {
        Ok(()) => Synced::Updated,
        Err(e) => Synced::Failed(format!("could not update {}: {e}", root.display())),
    }
}

/// Files first, then removals, the manifest last: an interruption leaves a root the next
/// plan still sees as out of date, never one that claims to be current and is not.
fn apply(root: &Path, plan: &Plan) -> std::io::Result<()> {
    for file in &plan.writes {
        write_atomic(&root.join(file.rel), file.content.as_bytes())?;
    }
    for rel in &plan.removals {
        let path = root.join(rel);
        fs::remove_file(&path)?;
        // `references/` goes with its last file; a directory holding anything else stays.
        if let Some(parent) = path.parent()
            && parent != root
        {
            let _ = fs::remove_dir(parent);
        }
    }
    if let Some(text) = &plan.manifest {
        write_atomic(&manifest_path(root), text.as_bytes())?;
    }
    Ok(())
}

/// Stage next to the destination and rename into place, so a reader sees the old file or
/// the new one and never a torn one. The staging name carries the pid, so two devp
/// processes syncing at once do not write the same temporary file.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staging = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let staged = (|| {
        let mut f = fs::File::create(&staging)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&staging, path)
    })();
    if staged.is_err() {
        let _ = fs::remove_file(&staging);
    }
    staged
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD_FILES: &[SkillFile] = &[
        SkillFile {
            rel: "SKILL.md",
            content: "---\nname: dev-prune\nversion: 1.0.0\n---\nold body\n",
        },
        SkillFile {
            rel: "references/gone.md",
            content: "retired later\n",
        },
        SkillFile {
            rel: "references/kept.md",
            content: "kept v1\n",
        },
    ];
    const NEW_FILES: &[SkillFile] = &[
        SkillFile {
            rel: "SKILL.md",
            content: "---\nname: dev-prune\nversion: 2.0.0\n---\nnew body\n",
        },
        SkillFile {
            rel: "references/kept.md",
            content: "kept v2\n",
        },
        SkillFile {
            rel: "references/added.md",
            content: "added in v2\n",
        },
    ];
    const OLD: Pack = Pack {
        version: "1.0.0",
        files: OLD_FILES,
    };
    const NEW: Pack = Pack {
        version: "2.0.0",
        files: NEW_FILES,
    };

    fn read(root: &Path, rel: &str) -> String {
        fs::read_to_string(root.join(rel)).unwrap()
    }

    #[test]
    fn bundled_pack_is_self_consistent() {
        assert_eq!(
            frontmatter_version(EMBEDDED_SKILL_MD),
            Some(env!("CARGO_PKG_VERSION")),
            "SKILL.md frontmatter must carry the Cargo.toml version"
        );
        let mut seen = std::collections::HashSet::new();
        for f in FILES {
            assert!(seen.insert(f.rel), "{} listed twice", f.rel);
            assert!(is_plain_relative(f.rel));
            assert!(!f.content.contains('\u{2014}'), "{} has an em dash", f.rel);
        }
        assert_eq!(FILES[0].rel, constants::SKILL_FILE_NAME);
    }

    #[test]
    fn every_file_on_disk_is_embedded() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(".agents/skills/dev-prune/references");
        let on_disk: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| format!("references/{}", e.unwrap().file_name().to_string_lossy()))
            .collect();
        for rel in &on_disk {
            assert!(FILES.iter().any(|f| f.rel == rel), "{rel} is not embedded");
        }
        assert_eq!(on_disk.len(), FILES.len() - 1);
    }

    #[test]
    fn install_writes_every_file_and_a_manifest() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(state(root.path(), NEW), RootState::Missing);
        assert_eq!(sync_root(root.path(), NEW, Mode::Install), Synced::Updated);
        for f in NEW_FILES {
            assert_eq!(read(root.path(), f.rel), f.content);
        }
        let manifest = read_manifest(root.path()).expect("manifest written");
        assert_eq!(manifest.version, "2.0.0");
        assert_eq!(manifest.files.len(), NEW_FILES.len());
        assert_eq!(state(root.path(), NEW), RootState::Current);
        assert_eq!(sync_root(root.path(), NEW, Mode::Install), Synced::Current);
    }

    #[test]
    fn maintain_installs_nothing_where_nothing_exists() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(sync_root(root.path(), NEW, Mode::Maintain), Synced::Absent);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn maintain_adds_references_to_a_single_file_install() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("SKILL.md"),
            "old single file, no version\n",
        )
        .unwrap();
        assert_eq!(sync_root(root.path(), NEW, Mode::Maintain), Synced::Updated);
        for f in NEW_FILES {
            assert_eq!(read(root.path(), f.rel), f.content);
        }
        assert!(read_manifest(root.path()).is_some());
    }

    #[test]
    fn drift_is_repaired() {
        let root = tempfile::tempdir().unwrap();
        sync_root(root.path(), NEW, Mode::Install);
        fs::remove_file(root.path().join("references/added.md")).unwrap();
        fs::write(root.path().join("references/kept.md"), "scribbled\n").unwrap();
        fs::remove_file(manifest_path(root.path())).unwrap();

        let RootState::Stale(names) = state(root.path(), NEW) else {
            panic!("expected stale");
        };
        assert!(names.contains(&"references/added.md".to_string()));
        assert!(names.contains(&"references/kept.md".to_string()));

        assert_eq!(sync_root(root.path(), NEW, Mode::Maintain), Synced::Updated);
        assert_eq!(read(root.path(), "references/kept.md"), "kept v2\n");
        assert_eq!(read(root.path(), "references/added.md"), "added in v2\n");
        assert_eq!(state(root.path(), NEW), RootState::Current);
    }

    #[test]
    fn upgrade_retires_only_files_devp_wrote_and_left_untouched() {
        let root = tempfile::tempdir().unwrap();
        sync_root(root.path(), OLD, Mode::Install);
        fs::write(root.path().join("references/mine.md"), "user notes\n").unwrap();

        assert_eq!(sync_root(root.path(), NEW, Mode::Maintain), Synced::Updated);
        assert!(!root.path().join("references/gone.md").exists());
        assert_eq!(read(root.path(), "references/mine.md"), "user notes\n");
        assert_eq!(read(root.path(), "references/kept.md"), "kept v2\n");
        let manifest = read_manifest(root.path()).unwrap();
        assert!(!manifest.files.contains_key("references/gone.md"));
    }

    #[test]
    fn a_retired_file_the_user_edited_is_kept() {
        let root = tempfile::tempdir().unwrap();
        sync_root(root.path(), OLD, Mode::Install);
        fs::write(root.path().join("references/gone.md"), "my edits\n").unwrap();

        sync_root(root.path(), NEW, Mode::Maintain);
        assert_eq!(read(root.path(), "references/gone.md"), "my edits\n");
        // And it is now theirs: the manifest stops listing it.
        assert!(
            !read_manifest(root.path())
                .unwrap()
                .files
                .contains_key("references/gone.md")
        );
    }

    #[test]
    fn a_file_with_no_manifest_entry_is_never_removed() {
        let root = tempfile::tempdir().unwrap();
        sync_root(root.path(), NEW, Mode::Install);
        fs::write(
            root.path().join("references/old-layout.md"),
            "from nowhere\n",
        )
        .unwrap();
        sync_root(root.path(), NEW, Mode::Maintain);
        assert!(root.path().join("references/old-layout.md").exists());
    }

    #[test]
    fn retirement_removes_an_emptied_references_directory_only() {
        let root = tempfile::tempdir().unwrap();
        const ONLY_OLD: &[SkillFile] = &[
            OLD_FILES[0],
            SkillFile {
                rel: "references/solo.md",
                content: "solo\n",
            },
        ];
        const ONLY_NEW: &[SkillFile] = &[NEW_FILES[0]];
        sync_root(
            root.path(),
            Pack {
                version: "1.0.0",
                files: ONLY_OLD,
            },
            Mode::Install,
        );
        sync_root(
            root.path(),
            Pack {
                version: "2.0.0",
                files: ONLY_NEW,
            },
            Mode::Maintain,
        );
        assert!(!root.path().join("references").exists());
    }

    #[test]
    fn manifest_paths_that_escape_the_root_are_ignored() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("skill");
        fs::create_dir_all(&root).unwrap();
        let victim = outer.path().join("victim.txt");
        fs::write(&victim, "precious").unwrap();
        let hash = sha256_of_bytes(b"precious");
        fs::write(
            manifest_path(&root),
            format!(r#"{{"schema":1,"version":"1.0.0","files":{{"../victim.txt":"{hash}"}}}}"#),
        )
        .unwrap();
        sync_root(&root, NEW, Mode::Maintain);
        assert_eq!(fs::read_to_string(&victim).unwrap(), "precious");
    }

    #[test]
    fn an_older_binary_never_downgrades() {
        let root = tempfile::tempdir().unwrap();
        sync_root(root.path(), NEW, Mode::Install);
        let before = read(root.path(), "SKILL.md");

        assert_eq!(
            sync_root(root.path(), OLD, Mode::Install),
            Synced::Newer("2.0.0".to_string())
        );
        assert_eq!(
            sync_root(root.path(), OLD, Mode::Maintain),
            Synced::Newer("2.0.0".to_string())
        );
        assert_eq!(state(root.path(), OLD), RootState::Newer("2.0.0".into()));
        assert_eq!(read(root.path(), "SKILL.md"), before);
        assert_eq!(read(root.path(), "references/kept.md"), "kept v2\n");
    }

    #[test]
    fn a_manifest_from_a_newer_schema_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            manifest_path(root.path()),
            r#"{"schema":99,"version":"","files":{}}"#,
        )
        .unwrap();
        assert!(matches!(
            sync_root(root.path(), NEW, Mode::Install),
            Synced::Newer(_)
        ));
        assert!(!root.path().join("SKILL.md").exists());
    }

    #[test]
    fn a_corrupt_manifest_is_rewritten_not_fatal() {
        let root = tempfile::tempdir().unwrap();
        sync_root(root.path(), NEW, Mode::Install);
        fs::write(manifest_path(root.path()), "{ not json").unwrap();
        assert_eq!(sync_root(root.path(), NEW, Mode::Maintain), Synced::Updated);
        assert!(read_manifest(root.path()).is_some());
    }

    #[test]
    fn no_staging_files_are_left_behind() {
        let root = tempfile::tempdir().unwrap();
        sync_root(root.path(), NEW, Mode::Install);
        for dir in [root.path().to_path_buf(), root.path().join("references")] {
            for entry in fs::read_dir(dir).unwrap() {
                let name = entry.unwrap().file_name().to_string_lossy().into_owned();
                assert!(!name.ends_with(".tmp"), "left behind: {name}");
            }
        }
    }

    #[test]
    fn frontmatter_version_reads_only_the_frontmatter() {
        assert_eq!(
            frontmatter_version("---\nname: x\nversion: 3.4.5\n---\nversion: 9.9.9\n"),
            Some("3.4.5")
        );
        assert_eq!(
            frontmatter_version("---\nname: x\n---\nversion: 9.9.9\n"),
            None
        );
        assert_eq!(
            frontmatter_version("no frontmatter\nversion: 1.0.0\n"),
            None
        );
    }
}
