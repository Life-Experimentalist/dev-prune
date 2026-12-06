// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! Which executables each adapter's ecosystem needs on this machine.
//!
//! Auto mode (`devp config recommended --detected`, the first-run screen, the skill)
//! switches an opt-in adapter on only where its project files exist, and a repository full
//! of Gradle projects on a machine with no Java is a repository nobody can build. This
//! table answers the second half of that question.
//!
//! It is advice and nothing more. A missing tool never blocks an adapter, never switches
//! one off, and never turns a doctor run into a failure: a user who enabled `cargo` by
//! hand keeps it, tool or no tool. It is deliberately separate from `ADAPTER_BINARIES` in
//! the parent module, which names the one program that *restores* an adapter's directory;
//! this table names what the ecosystem needs to exist at all, and the two disagree (`venv`
//! restores through nothing in particular, but needs Python to be worth keeping).

use std::path::{Path, PathBuf};

const PYTHON: &[&str] = &["python", "python3"];

/// The executables an adapter wants. The outer slice is all-of, each inner slice is
/// any-of: `[["uv"], ["python", "python3"]]` is "uv, and one of the two Pythons".
///
/// An empty requirement means the ecosystem has no command-line tool to find. Unity,
/// Unreal, Defold, Cocos and Godot are editors that are rarely on `PATH`, so their rows
/// are empty rather than wrong: those adapters are judged by project files alone.
type Requirement = &'static [&'static [&'static str]];

/// One row per adapter, and `every_adapter_has_a_row` keeps it that way.
const REQUIREMENTS: [(&str, Requirement); 38] = [
    ("bun", &[&["bun"]]),
    ("bundler", &[&["bundle"]]),
    ("cabal", &[&["cabal"]]),
    ("cargo", &[&["cargo"]]),
    ("cmake_build", &[&["cmake"]]),
    ("cocoapods", &[&["pod"]]),
    ("cocos", &[]),
    ("composer", &[&["composer"]]),
    ("dart", &[&["dart", "flutter"]]),
    ("defold", &[]),
    ("deno", &[&["deno"]]),
    ("dotnet_build", &[&["dotnet"]]),
    ("go", &[&["go"]]),
    ("godot", &[]),
    // The wrapper script ships with the project, but it still needs a JVM to run.
    ("gradle", &[&["gradle", "java"]]),
    ("maven", &[&["mvn", "java"]]),
    // Nothing is executed to claim the caches; the lockfile and config in git are the proof.
    ("nx_turbo", &[]),
    ("mix", &[&["mix"]]),
    ("mix_build", &[&["mix"]]),
    ("npm", &[&["node"], &["npm"]]),
    ("pdm", &[&["pdm"], PYTHON]),
    ("pipenv", &[&["pipenv"], PYTHON]),
    ("pixi", &[&["pixi"]]),
    // The same program under two names: `pio` is the short one, and `platformio` is what
    // the pip package installs alongside it.
    ("platformio", &[&["pio", "platformio"]]),
    ("pnpm", &[&["pnpm"]]),
    ("poetry", &[&["poetry"], PYTHON]),
    ("pycache", &[PYTHON]),
    ("sbt", &[&["sbt"]]),
    ("stack", &[&["stack"]]),
    ("swift", &[&["swift"]]),
    ("terraform", &[&["terraform", "tofu"]]),
    ("unity", &[]),
    ("unreal", &[]),
    ("uv", &[&["uv"], PYTHON]),
    ("vcpkg", &[&["vcpkg"]]),
    ("venv", &[PYTHON]),
    ("yarn", &[&["yarn"]]),
    ("zig", &[&["zig"]]),
];

/// The operating system a hint is written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// Package-manager names for a tool: (tool, winget id, brew formula, apt package).
///
/// An empty string means there is no package worth naming on that system, and the hint
/// falls back to the adapter's official link in `INSTALL_HINTS`. Naming a package that
/// does not exist is worse than naming none, so only ones known to be published are here.
const PACKAGES: [(&str, &str, &str, &str); 24] = [
    ("node", "OpenJS.NodeJS.LTS", "node", "nodejs"),
    ("npm", "OpenJS.NodeJS.LTS", "node", "npm"),
    ("pnpm", "pnpm.pnpm", "pnpm", ""),
    ("yarn", "Yarn.Yarn", "yarn", ""),
    ("bun", "Oven-sh.Bun", "oven-sh/bun/bun", ""),
    ("deno", "DenoLand.Deno", "deno", ""),
    ("python", "Python.Python.3.13", "python", "python3"),
    ("uv", "astral-sh.uv", "uv", ""),
    ("poetry", "", "poetry", ""),
    ("pdm", "", "pdm", ""),
    ("pipenv", "", "pipenv", ""),
    ("pixi", "prefix-dev.pixi", "pixi", ""),
    ("cargo", "Rustlang.Rustup", "rustup", ""),
    ("go", "GoLang.Go", "go", "golang-go"),
    ("composer", "", "composer", "composer"),
    ("bundle", "", "ruby", "ruby"),
    ("mix", "", "elixir", "elixir"),
    ("terraform", "Hashicorp.Terraform", "terraform", ""),
    ("dotnet", "Microsoft.DotNet.SDK.9", "dotnet", ""),
    ("cmake", "Kitware.CMake", "cmake", "cmake"),
    ("java", "Microsoft.OpenJDK.21", "openjdk", "default-jdk"),
    ("mvn", "", "maven", "maven"),
    ("gradle", "", "gradle", "gradle"),
    ("zig", "zig.zig", "zig", ""),
];

/// The group's display name: its alternatives joined, so "python or python3".
fn group_label(group: &[&str]) -> String {
    group.join(" or ")
}

fn requirement(adapter: &str) -> Requirement {
    REQUIREMENTS
        .iter()
        .find(|(name, _)| *name == adapter)
        .map_or(&[], |(_, groups)| *groups)
}

/// Whether `dir` is where Windows keeps the app execution aliases, and that alias is the
/// Store's placeholder rather than a Python that is installed.
///
/// A fresh Windows 11 has `python.exe` and `python3.exe` in `...\Microsoft\WindowsApps`
/// that do nothing but open the Microsoft Store. Counting them as Python would switch on
/// the Python adapters for a machine with no interpreter. The same alias file also fronts
/// a real Store install, and the difference is the package folder the Store creates beside
/// it (`PythonSoftwareFoundation.Python.3.x_...`), so that folder's presence is the test.
/// Known limit: a Store Python installed for another user, or one whose package folder was
/// removed by hand, is read as absent, which only costs a suggestion.
///
/// A pure path predicate apart from that one directory listing, so it behaves the same on
/// every operating system and the tests need no Windows.
pub(crate) fn is_store_stub(candidate: &Path) -> bool {
    let Some(parent) = candidate.parent() else {
        return false;
    };
    let in_windows_apps = parent.file_name().is_some_and(|n| {
        n.to_string_lossy()
            .eq_ignore_ascii_case(crate::constants::WINDOWS_APPS_DIR)
    });
    let is_python = candidate.file_stem().is_some_and(|stem| {
        let stem = stem.to_string_lossy();
        stem.eq_ignore_ascii_case("python") || stem.eq_ignore_ascii_case("python3")
    });
    if !in_windows_apps || !is_python {
        return false;
    }
    let has_package = std::fs::read_dir(parent).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with(crate::constants::STORE_PYTHON_PACKAGE_PREFIX)
        })
    });
    !has_package
}

#[cfg(unix)]
fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(path: &Path) -> bool {
    path.is_file()
}

/// Whether `name` is an executable in one of `dirs`.
///
/// `exts` is the extension list to try after the bare name, each with its dot (`.exe`),
/// and an empty string for "the name as written". On Windows it comes from `PATHEXT`,
/// because npm and friends are `.cmd` shims and a lookup for `npm.exe` alone reports Node
/// as missing on every machine that has it. Taking both as arguments, rather than reading
/// the environment, keeps this testable: edition 2024 makes `set_var` unsafe and tests run
/// in parallel.
pub(crate) fn find_tool(name: &str, dirs: &[PathBuf], exts: &[String]) -> bool {
    dirs.iter().any(|dir| {
        exts.iter().any(|ext| {
            let candidate = dir.join(format!("{name}{ext}"));
            runnable(&candidate) && !is_store_stub(&candidate)
        })
    })
}

/// The directories on `PATH` and the extensions to try, as this process sees them.
fn environment() -> (Vec<PathBuf>, Vec<String>) {
    let dirs = std::env::var_os(crate::constants::ENV_PATH)
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let exts = if cfg!(windows) {
        let raw = std::env::var(crate::constants::ENV_PATHEXT)
            .unwrap_or_else(|_| crate::constants::DEFAULT_PATHEXT.to_string());
        raw.split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    (dirs, exts)
}

/// The groups of an adapter's requirement that nothing in `dirs` satisfies, each as its
/// display label.
pub(crate) fn missing_in(adapter: &str, dirs: &[PathBuf], exts: &[String]) -> Vec<String> {
    requirement(adapter)
        .iter()
        .filter(|group| !group.iter().any(|tool| find_tool(tool, dirs, exts)))
        .map(|group| group_label(group))
        .collect()
}

/// What `adapter` needs and this machine lacks, read from the real `PATH`.
pub fn missing_tools(adapter: &str) -> Vec<String> {
    let (dirs, exts) = environment();
    missing_in(adapter, &dirs, &exts)
}

/// The one-line advice for a missing tool, or `None` when nothing is missing.
///
/// A package-manager command for this operating system where one is known, otherwise the
/// adapter's official link. The first missing group only: one command to run, not a list.
/// Never run by dev-prune.
pub fn install_hint_for(adapter: &str, missing: &[String], os: Os) -> Option<String> {
    let first = missing.first()?;
    let tool = first.split(" or ").next().unwrap_or(first);
    let row = PACKAGES.iter().find(|(name, ..)| *name == tool);
    let command = row.and_then(|(_, winget, brew, apt)| match os {
        Os::Windows if !winget.is_empty() => Some(format!("winget install {winget}")),
        Os::Mac if !brew.is_empty() => Some(format!("brew install {brew}")),
        Os::Linux if !apt.is_empty() => Some(format!("sudo apt install {apt}")),
        _ => None,
    });
    command.or_else(|| {
        super::install_hint(adapter)
            .or_else(|| super::install_hint(tool))
            .map(str::to_string)
    })
}

/// Everything the surfaces print about one adapter's tooling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolingFacts {
    pub adapter: String,
    pub tools_missing: Vec<String>,
    pub install_hint: Option<String>,
}

/// The facts for `adapter` on this machine.
pub fn facts(adapter: &str) -> ToolingFacts {
    let tools_missing = missing_tools(adapter);
    let install_hint = install_hint_for(adapter, &tools_missing, Os::current());
    ToolingFacts {
        adapter: adapter.to_string(),
        tools_missing,
        install_hint,
    }
}

/// "needs node, npm" for the missing groups, the phrase every surface shares.
pub fn needs_line(missing: &[String]) -> String {
    format!("needs {}", missing.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// A directory holding stub executables with these exact file names.
    fn bin_dir(files: &[&str]) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            fs::write(&path, "").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        dir
    }

    fn plain() -> Vec<String> {
        vec![String::new()]
    }

    fn windows_exts() -> Vec<String> {
        [".com", ".exe", ".bat", ".cmd"]
            .map(str::to_string)
            .to_vec()
    }

    #[test]
    fn every_adapter_has_a_row() {
        // Keyed by the registry rather than a count: an adapter added without a row would
        // read as "needs nothing" and be recommended on a machine that cannot use it.
        for name in super::super::all_adapter_names() {
            assert!(
                REQUIREMENTS.iter().any(|(n, _)| *n == name),
                "adapter {name} has no row in REQUIREMENTS"
            );
        }
        for (name, _) in REQUIREMENTS {
            assert!(
                super::super::all_adapter_names().contains(&name),
                "REQUIREMENTS names {name}, which is not an adapter"
            );
        }
    }

    #[test]
    fn python_or_python3_satisfies_the_python_adapters() {
        let only_three = bin_dir(&["python3"]);
        let dirs = vec![only_three.path().to_path_buf()];
        assert!(missing_in("pycache", &dirs, &plain()).is_empty());
        assert!(missing_in("venv", &dirs, &plain()).is_empty());
        let only_two = bin_dir(&["python"]);
        let dirs = vec![only_two.path().to_path_buf()];
        assert!(missing_in("pycache", &dirs, &plain()).is_empty());
        let neither = bin_dir(&[]);
        let dirs = vec![neither.path().to_path_buf()];
        assert_eq!(
            missing_in("pycache", &dirs, &plain()),
            ["python or python3"]
        );
    }

    #[test]
    fn uv_needs_both_uv_and_a_python() {
        let uv_only = bin_dir(&["uv"]);
        let dirs = vec![uv_only.path().to_path_buf()];
        assert_eq!(missing_in("uv", &dirs, &plain()), ["python or python3"]);
        let python_only = bin_dir(&["python3"]);
        let dirs = vec![python_only.path().to_path_buf()];
        assert_eq!(missing_in("uv", &dirs, &plain()), ["uv"]);
        // Found in two different directories counts: that is how a real PATH looks.
        let dirs = vec![
            uv_only.path().to_path_buf(),
            python_only.path().to_path_buf(),
        ];
        assert!(missing_in("uv", &dirs, &plain()).is_empty());
    }

    #[test]
    fn npm_needs_node_and_npm_and_poetry_needs_python_too() {
        let node_only = bin_dir(&["node"]);
        let dirs = vec![node_only.path().to_path_buf()];
        assert_eq!(missing_in("npm", &dirs, &plain()), ["npm"]);
        let poetry_only = bin_dir(&["poetry"]);
        let dirs = vec![poetry_only.path().to_path_buf()];
        assert_eq!(missing_in("poetry", &dirs, &plain()), ["python or python3"]);
    }

    #[test]
    fn single_tool_adapters_need_just_their_tool() {
        let dir = bin_dir(&["cargo", "go", "pnpm"]);
        let dirs = vec![dir.path().to_path_buf()];
        for adapter in ["cargo", "go", "pnpm"] {
            assert!(missing_in(adapter, &dirs, &plain()).is_empty(), "{adapter}");
        }
        assert_eq!(missing_in("deno", &dirs, &plain()), ["deno"]);
    }

    #[test]
    fn either_name_of_the_platformio_command_satisfies_it() {
        for name in ["pio", "platformio"] {
            let dir = bin_dir(&[name]);
            let dirs = vec![dir.path().to_path_buf()];
            assert!(
                missing_in("platformio", &dirs, &plain()).is_empty(),
                "{name}"
            );
        }
        let neither = bin_dir(&[]);
        let dirs = vec![neither.path().to_path_buf()];
        let missing = missing_in("platformio", &dirs, &plain());
        assert_eq!(missing, ["pio or platformio"]);
        // No package-manager row, so the hint is the adapter's own install line.
        let hint = install_hint_for("platformio", &missing, Os::Linux).unwrap();
        assert!(hint.contains("pip install platformio"), "{hint}");
        assert!(hint.contains("platformio.org/install/cli"), "{hint}");
    }

    #[test]
    fn an_editor_adapter_is_never_missing_a_tool() {
        let empty = bin_dir(&[]);
        let dirs = vec![empty.path().to_path_buf()];
        for adapter in ["unity", "unreal", "defold", "cocos", "godot"] {
            assert!(missing_in(adapter, &dirs, &plain()).is_empty(), "{adapter}");
        }
    }

    #[test]
    fn pathext_finds_cmd_shims_that_a_bare_name_would_miss() {
        let dir = bin_dir(&["node.exe", "npm.cmd"]);
        let dirs = vec![dir.path().to_path_buf()];
        assert!(missing_in("npm", &dirs, &windows_exts()).is_empty());
        // Without the extension list the shim is invisible, which is the bug PATHEXT fixes.
        assert_eq!(missing_in("npm", &dirs, &plain()), ["node", "npm"]);
    }

    #[test]
    fn the_microsoft_store_stub_is_not_python() {
        let root = tempfile::tempdir().unwrap();
        let apps = root.path().join("Microsoft").join("WindowsApps");
        fs::create_dir_all(&apps).unwrap();
        for name in ["python.exe", "python3.exe"] {
            fs::write(apps.join(name), "").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(apps.join(name), fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let dirs = vec![apps.clone()];
        assert_eq!(
            missing_in("pycache", &dirs, &windows_exts()),
            ["python or python3"]
        );
        assert!(is_store_stub(&apps.join("python.exe")));
    }

    #[test]
    fn a_store_python_with_its_package_folder_is_real_python() {
        let root = tempfile::tempdir().unwrap();
        let apps = root.path().join("WindowsApps");
        fs::create_dir_all(apps.join("PythonSoftwareFoundation.Python.3.13_qbz5n2kfra8p0"))
            .unwrap();
        fs::write(apps.join("python.exe"), "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(apps.join("python.exe"), fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let dirs = vec![apps.clone()];
        assert!(missing_in("pycache", &dirs, &windows_exts()).is_empty());
        assert!(!is_store_stub(&apps.join("python.exe")));
    }

    #[test]
    fn other_programs_in_windowsapps_are_not_stubs() {
        let root = tempfile::tempdir().unwrap();
        let apps = root.path().join("WindowsApps");
        fs::create_dir_all(&apps).unwrap();
        fs::write(apps.join("winget.exe"), "").unwrap();
        assert!(!is_store_stub(&apps.join("winget.exe")));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_without_the_executable_bit_is_not_a_tool() {
        let dir = bin_dir(&[]);
        fs::write(dir.path().join("cargo"), "").unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        assert_eq!(missing_in("cargo", &dirs, &plain()), ["cargo"]);
    }

    #[test]
    fn the_hint_is_a_package_command_for_the_system_or_the_official_link() {
        let missing = vec!["node".to_string()];
        assert_eq!(
            install_hint_for("npm", &missing, Os::Windows).as_deref(),
            Some("winget install OpenJS.NodeJS.LTS")
        );
        assert_eq!(
            install_hint_for("npm", &missing, Os::Mac).as_deref(),
            Some("brew install node")
        );
        assert_eq!(
            install_hint_for("npm", &missing, Os::Linux).as_deref(),
            Some("sudo apt install nodejs")
        );
        // No apt package named: the adapter's link, not a made-up command.
        let missing = vec!["uv".to_string()];
        let hint = install_hint_for("uv", &missing, Os::Linux).unwrap();
        assert!(hint.contains("astral.sh"), "{hint}");
        assert!(install_hint_for("uv", &[], Os::Linux).is_none());
    }

    #[test]
    fn a_python_group_hints_at_python_itself() {
        let missing = vec!["python or python3".to_string()];
        assert_eq!(
            install_hint_for("uv", &missing, Os::Mac).as_deref(),
            Some("brew install python")
        );
    }

    #[test]
    fn needs_line_lists_the_missing_groups() {
        let missing = vec!["node".to_string(), "npm".to_string()];
        assert_eq!(needs_line(&missing), "needs node, npm");
    }
}
