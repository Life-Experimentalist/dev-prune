// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! The headlines of one version's `CHANGELOG.md` section.
//!
//! `build.rs` includes this file and runs it while compiling, so the binary carries the few
//! lines the first-run screen shows rather than a changelog of a quarter of a megabyte.

/// The bold lead of every entry under `## [version]`, in file order, with backticks taken
/// out. Entries for contributors are not news to anybody running the binary, so the list
/// stops there. Empty when the version has no section.
pub fn headlines(changelog: &str, version: &str) -> Vec<String> {
    let heading = format!("## [{version}]");
    let mut lines = changelog
        .lines()
        .skip_while(|line| !line.starts_with(&heading));
    if lines.next().is_none() {
        return Vec::new();
    }

    let mut found = Vec::new();
    // The lead of the entry being read, for as long as its closing `**` has not turned
    // up: a long one wraps onto the next line.
    let mut open: Option<String> = None;
    for line in lines.take_while(|line| {
        !line.starts_with("## ") && !line.starts_with("### For contributors")
    }) {
        if let Some(rest) = line.strip_prefix("- **") {
            open = Some(rest.to_string());
        } else if line.trim().is_empty() {
            open = None;
        } else if let Some(text) = &mut open {
            text.push(' ');
            text.push_str(line.trim());
        }
        if let Some(text) = &open
            && let Some(end) = text.find("**")
        {
            found.push(text[..end].replace('`', ""));
            open = None;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "# Changelog

## [Unreleased]

### Fixed

- **Not shipped yet.** Text.

## [2.0.0] - 2026-02-02

### Added

- **`devp thing` does a thing.** Why it matters, and **bold later** in the entry.

- **A headline long enough to wrap onto the
  next line.** Text.

- An entry with no bold lead, and **emphasis** in the middle of it.

### Fixed

- **A second group counts too.**

### For contributors

- **Nobody running the binary needs this.**

## [1.0.0] - 2026-01-01

- **Older.**
";

    #[test]
    fn the_leads_of_one_version_are_read_and_nothing_else() {
        assert_eq!(
            headlines(FIXTURE, "2.0.0"),
            [
                "devp thing does a thing.",
                "A headline long enough to wrap onto the next line.",
                "A second group counts too.",
            ]
        );
    }

    #[test]
    fn a_version_with_no_section_has_no_headlines() {
        assert!(headlines(FIXTURE, "3.0.0").is_empty());
        assert!(headlines(FIXTURE, "2.0").is_empty());
    }

    #[test]
    fn the_shipping_version_has_headlines() {
        // CI already refuses a version with no changelog section. This catches the section
        // being there in a shape the screen reads nothing out of.
        let changelog = include_str!("../CHANGELOG.md");
        assert!(!headlines(changelog, env!("CARGO_PKG_VERSION")).is_empty());
    }
}
