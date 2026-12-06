// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// PlatformIO build and library adapter.
//
// PlatformIO keeps everything it generates for a project under `.pio/`. Two of the
// directories in there come back from what `platformio.ini` says: `.pio/build` is the
// compiler output for each environment and the next `pio run` writes it again, and
// `.pio/libdeps` is where each environment's `lib_deps` are installed, which the next
// `pio run` or `pio pkg install` fetches again.
//
// The claim is narrower than `.pio/` on purpose. The directory also holds state this
// adapter cannot vouch for, so only the two subdirectories above are claimed and `.pio`
// itself never is. The legacy `.pioenvs` and `.piolibdeps` names belong to PlatformIO
// versions this adapter has no evidence about, so they are not claimed either.
// `.pio/libdeps` is claimed only when `platformio.ini` declares `lib_deps` at all: with
// none, whatever sits in there was put there by hand or by a command that recorded
// nothing, and deleting it loses something the configuration cannot restore.
//
// Both defaults can be relocated with `build_dir` and `libdeps_dir`. A relocated tree is
// simply not found, because only the default locations are looked at.
//
// Opt-in, and held to `build_idle_days`. Getting the build tree back is a recompile of
// the firmware and the libraries come back over the network, which is the same cost class
// as the other compiler-output adapters.
//
// Proof of recoverability, in `enforce_lockfile` and with nothing executed: `platformio.ini`
// is tracked in git (so what regenerates the directories survives the delete), and no
// file under a claimed directory is tracked (so nothing committed is deleted). Anything
// git cannot answer is a refusal. PlatformIO has no lockfile, so a `lib_deps` entry with
// no version pin can restore a newer library than the one that was deleted.

use super::{BloatDir, EnforcePolicy, PackageManager, dir_size};
use crate::constants::{
    PLATFORMIO_BUILD_DIR, PLATFORMIO_CONFIG, PLATFORMIO_LIB_DEPS_KEY, PLATFORMIO_LIBDEPS_DIR,
};
use anyhow::{Result, anyhow};
use std::fs;
use std::path::Path;

/// Whether `path` is a real directory, not a symlink or junction pointing at one.
/// `is_dir` follows links, which is the wrong answer when the question is whether this
/// is storage the repository owns.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

/// Whether `dir` (relative, slash-separated) is claimable under `root`: a real
/// directory whose parent is a real directory too. `.pio` being a link to somewhere
/// else makes `.pio/build` an ordinary directory by the time it is reached.
fn is_claimable(root: &Path, dir: &str) -> bool {
    let full = root.join(dir);
    let parent_ok = full.parent().is_none_or(|p| p == root || is_real_dir(p));
    parent_ok && is_real_dir(&full)
}

/// Whether the `platformio.ini` in `root` sets `lib_deps` anywhere.
///
/// The option is looked for as a key at the start of a line, because a continuation line
/// of a multi-line value is indented and a commented-out option starts with `;` or `#`.
/// Reading it from `extra_configs` files is not attempted, so a project that declares its
/// libraries only there is treated as declaring none, which leaves `.pio/libdeps` alone.
fn declares_lib_deps(root: &Path) -> bool {
    let Ok(text) = fs::read_to_string(root.join(PLATFORMIO_CONFIG)) else {
        return false;
    };
    text.trim_start_matches('\u{feff}').lines().any(|line| {
        if line.starts_with(char::is_whitespace) || line.starts_with([';', '#']) {
            return false;
        }
        line.split(['=', ':'])
            .next()
            .is_some_and(|key| key.trim() == PLATFORMIO_LIB_DEPS_KEY)
    })
}

/// The directories this adapter would claim under `root`, before checking that they
/// exist. One list for both `bloat_dirs` and `enforce_lockfile`, so the directories that
/// get deleted are exactly the ones that were checked.
fn claimed_dirs(root: &Path) -> Vec<&'static str> {
    if !root.join(PLATFORMIO_CONFIG).is_file() {
        return Vec::new();
    }
    let mut dirs = vec![PLATFORMIO_BUILD_DIR];
    if declares_lib_deps(root) {
        dirs.push(PLATFORMIO_LIBDEPS_DIR);
    }
    dirs
}

/// A read-only git answer, with failure to ask treated as an error rather than "no".
fn git_stdout(root: &Path, args: &[&str]) -> Result<String> {
    let out = crate::scanner::git::git_output(root, args, crate::scanner::git::stall_ceiling())
        .map_err(|e| anyhow!("could not run `git {}`: {e}", args.join(" ")))?;
    if !out.status.success() {
        return Err(anyhow!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// PlatformIO build output and library install adapter. Opt-in; see the module comment.
pub struct PlatformIo;

impl PackageManager for PlatformIo {
    fn name(&self) -> &'static str {
        "platformio"
    }

    fn detect(&self, path: &Path) -> bool {
        path.join(PLATFORMIO_CONFIG).is_file()
    }

    fn bloat_dirs(&self, path: &Path) -> Vec<BloatDir> {
        claimed_dirs(path)
            .into_iter()
            .filter(|dir| is_claimable(path, dir))
            .map(|dir| {
                let full = path.join(dir);
                BloatDir {
                    name: dir.to_string(),
                    size_bytes: dir_size(&full),
                    path: full,
                    shared_bytes: 0,
                }
            })
            .collect()
    }

    /// Nothing is run: git is asked two read-only questions. Running `pio` here would
    /// build the project or download libraries in the middle of a delete pass.
    fn enforce_lockfile(&self, path: &Path, _policy: EnforcePolicy) -> Result<()> {
        let dirs = claimed_dirs(path);
        if dirs.is_empty() {
            return Err(anyhow!(
                "no `{PLATFORMIO_CONFIG}` here: nothing describes the environments that \
                 would rebuild the directories."
            ));
        }

        // `--error-unmatch` turns "not tracked" into a non-zero exit, so an untracked
        // config and a git that cannot answer both refuse.
        git_stdout(
            path,
            &["ls-files", "--error-unmatch", "--", PLATFORMIO_CONFIG],
        )
        .map_err(|e| {
            anyhow!(
                "`{PLATFORMIO_CONFIG}` is not tracked in git ({e}): without a tracked \
                 configuration nothing is known to regenerate the directories."
            )
        })?;

        let mut args = vec!["ls-files", "--"];
        args.extend(dirs);
        let tracked = git_stdout(path, &args)?;
        if let Some(first) = tracked.lines().find(|l| !l.trim().is_empty()) {
            return Err(anyhow!(
                "`{first}` is tracked in git: a committed file under a PlatformIO \
                 directory is not something a build or a library install recreates, so \
                 nothing here is deleted."
            ));
        }
        Ok(())
    }

    fn restore(&self, _path: &Path, _timeout: std::time::Duration) -> Result<()> {
        println!(
            "PlatformIO directories regenerate on their own: `pio run` rebuilds \
             {PLATFORMIO_BUILD_DIR} and installs the libraries `lib_deps` lists into \
             {PLATFORMIO_LIBDEPS_DIR}"
        );
        Ok(())
    }

    fn restore_named(
        &self,
        _path: &Path,
        dir_name: &str,
        _runtime: Option<&str>,
        _timeout: std::time::Duration,
    ) -> Result<()> {
        let hint = if dir_name == PLATFORMIO_LIBDEPS_DIR {
            "`pio run` or `pio pkg install` installs the libraries `lib_deps` lists"
        } else {
            "`pio run` rebuilds it"
        };
        println!("{dir_name} will come back: {hint}");
        Ok(())
    }

    fn lockfiles(&self) -> &'static [&'static str] {
        &[PLATFORMIO_CONFIG]
    }

    fn opt_in(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn git(root: &Path, args: &[&str]) {
        let out = crate::scanner::git::git_in(root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed");
    }

    const CONFIG_WITH_LIBS: &str = "[env:uno]\nplatform = atmelavr\nboard = uno\n\
         framework = arduino\nlib_deps =\n    bblanchon/ArduinoJson@^7.0.0\n";

    /// An initialised repository holding a tracked `platformio.ini` that declares
    /// `lib_deps`, with both default directories present and untracked.
    fn pio_repo(root: &Path) {
        git(root, &["init", "-q"]);
        fs::write(root.join(PLATFORMIO_CONFIG), CONFIG_WITH_LIBS).unwrap();
        fs::create_dir_all(root.join(".pio/build/uno")).unwrap();
        fs::write(root.join(".pio/build/uno/firmware.elf"), "x").unwrap();
        fs::create_dir_all(root.join(".pio/libdeps/uno/ArduinoJson")).unwrap();
        fs::write(root.join(".pio/libdeps/uno/ArduinoJson/library.json"), "{}").unwrap();
        git(root, &["add", PLATFORMIO_CONFIG]);
    }

    fn names(root: &Path) -> Vec<String> {
        let mut n: Vec<String> = PlatformIo
            .bloat_dirs(root)
            .into_iter()
            .map(|b| b.name)
            .collect();
        n.sort();
        n
    }

    fn enforce(root: &Path) -> Result<()> {
        PlatformIo.enforce_lockfile(root, EnforcePolicy::default())
    }

    #[test]
    fn is_opt_in_and_named() {
        assert!(PlatformIo.opt_in());
        assert_eq!(PlatformIo.name(), "platformio");
        assert_eq!(PlatformIo.lockfiles(), ["platformio.ini"]);
    }

    #[test]
    fn detects_on_the_project_configuration_only() {
        let dir = tempdir().unwrap();
        assert!(!PlatformIo.detect(dir.path()));
        fs::create_dir_all(dir.path().join(".pio/build")).unwrap();
        assert!(!PlatformIo.detect(dir.path()));
        fs::write(dir.path().join(PLATFORMIO_CONFIG), "").unwrap();
        assert!(PlatformIo.detect(dir.path()));
    }

    #[test]
    fn claims_only_the_build_and_libdeps_subdirectories() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        // Other things that live in `.pio` and are not claimed.
        fs::create_dir_all(dir.path().join(".pio/other")).unwrap();
        fs::create_dir_all(dir.path().join(".pioenvs")).unwrap();
        fs::create_dir_all(dir.path().join(".piolibdeps")).unwrap();

        assert_eq!(names(dir.path()), [".pio/build", ".pio/libdeps"]);
    }

    #[test]
    fn never_claims_the_pio_directory_itself() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        assert!(!names(dir.path()).iter().any(|n| n == ".pio"));
    }

    #[test]
    fn a_directory_without_the_configuration_is_not_claimed() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".pio/build")).unwrap();
        fs::create_dir_all(dir.path().join(".pio/libdeps")).unwrap();
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn libdeps_is_left_alone_when_nothing_declares_lib_deps() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        fs::write(
            dir.path().join(PLATFORMIO_CONFIG),
            "[env:uno]\nplatform = atmelavr\nboard = uno\n",
        )
        .unwrap();
        assert_eq!(names(dir.path()), [".pio/build"]);
    }

    #[test]
    fn a_commented_out_or_continued_lib_deps_does_not_count() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        fs::write(
            dir.path().join(PLATFORMIO_CONFIG),
            "[env:uno]\n; lib_deps = x\n# lib_deps = y\nbuild_flags =\n    lib_deps = z\nmy_lib_deps = w\n",
        )
        .unwrap();
        assert_eq!(names(dir.path()), [".pio/build"]);
    }

    #[test]
    fn lib_deps_counts_in_any_section_and_with_either_separator() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        fs::write(
            dir.path().join(PLATFORMIO_CONFIG),
            "[env]\nlib_deps=ArduinoJson\n",
        )
        .unwrap();
        assert_eq!(names(dir.path()), [".pio/build", ".pio/libdeps"]);
        fs::write(
            dir.path().join(PLATFORMIO_CONFIG),
            "\u{feff}[env]\nlib_deps : ArduinoJson\n",
        )
        .unwrap();
        assert_eq!(names(dir.path()), [".pio/build", ".pio/libdeps"]);
    }

    #[test]
    fn an_absent_directory_is_not_reported() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        fs::remove_dir_all(dir.path().join(".pio/libdeps")).unwrap();
        assert_eq!(names(dir.path()), [".pio/build"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_directory_or_parent_is_never_claimed() {
        use std::os::unix::fs::symlink;
        let dir = tempdir().unwrap();
        let elsewhere = tempdir().unwrap();
        fs::write(dir.path().join(PLATFORMIO_CONFIG), CONFIG_WITH_LIBS).unwrap();
        fs::create_dir_all(elsewhere.path().join("build")).unwrap();
        fs::create_dir_all(elsewhere.path().join("libdeps")).unwrap();

        // The leaves are links.
        fs::create_dir(dir.path().join(".pio")).unwrap();
        symlink(
            elsewhere.path().join("build"),
            dir.path().join(".pio/build"),
        )
        .unwrap();
        symlink(
            elsewhere.path().join("libdeps"),
            dir.path().join(".pio/libdeps"),
        )
        .unwrap();
        assert!(names(dir.path()).is_empty());

        // The parent is a link.
        let other = tempdir().unwrap();
        fs::write(other.path().join(PLATFORMIO_CONFIG), CONFIG_WITH_LIBS).unwrap();
        symlink(elsewhere.path(), other.path().join(".pio")).unwrap();
        assert!(names(other.path()).is_empty());
    }

    #[test]
    fn a_fully_proven_repository_passes() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        assert!(enforce(dir.path()).is_ok());
    }

    #[test]
    fn an_untracked_configuration_is_refused() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        git(dir.path(), &["rm", "-q", "--cached", PLATFORMIO_CONFIG]);
        let err = enforce(dir.path()).unwrap_err().to_string();
        assert!(err.contains("not tracked"), "{err}");
    }

    #[test]
    fn a_tracked_file_under_the_build_directory_is_refused() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        git(dir.path(), &["add", "-f", ".pio/build/uno/firmware.elf"]);
        let err = enforce(dir.path()).unwrap_err().to_string();
        assert!(err.contains(".pio/build/uno/firmware.elf"), "{err}");
    }

    #[test]
    fn a_tracked_file_under_the_libdeps_directory_is_refused() {
        let dir = tempdir().unwrap();
        pio_repo(dir.path());
        git(
            dir.path(),
            &["add", "-f", ".pio/libdeps/uno/ArduinoJson/library.json"],
        );
        let err = enforce(dir.path()).unwrap_err().to_string();
        assert!(
            err.contains(".pio/libdeps/uno/ArduinoJson/library.json"),
            "{err}"
        );
    }

    #[test]
    fn a_directory_git_cannot_answer_for_is_refused() {
        // Not a repository at all: git fails, and failing to ask is not "untracked".
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(PLATFORMIO_CONFIG), CONFIG_WITH_LIBS).unwrap();
        assert!(enforce(dir.path()).is_err());
    }

    #[test]
    fn no_configuration_at_all_is_refused() {
        let dir = tempdir().unwrap();
        assert!(enforce(dir.path()).is_err());
    }

    #[test]
    fn restore_names_the_command_that_brings_each_directory_back() {
        let dir = tempdir().unwrap();
        let t = std::time::Duration::from_secs(1);
        assert!(PlatformIo.restore(dir.path(), t).is_ok());
        assert!(
            PlatformIo
                .restore_named(dir.path(), ".pio/build", None, t)
                .is_ok()
        );
        assert!(
            PlatformIo
                .restore_named(dir.path(), ".pio/libdeps", None, t)
                .is_ok()
        );
    }
}
