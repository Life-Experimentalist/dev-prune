// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! Terminal hyperlinks never reach anything that is not a terminal.

use std::process::Command;
use tempfile::TempDir;

/// What a pipe, a redirect or a CI log would capture. Forcing links on proves the terminal
/// check holds even against the override meant for terminals that do not announce themselves.
fn piped(args: &[&str], force: &str) -> String {
    let tmp = TempDir::new().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_devp"))
        .args(args)
        .env("DEV_PRUNE_NO_AUTO_SETUP", "1")
        .env("DEV_PRUNE_OFFLINE", "1")
        .env("DEV_PRUNE_CONFIG_DIR", tmp.path())
        .env("FORCE_HYPERLINK", force)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn piped_output_carries_no_link_sequences_even_when_links_are_forced() {
    for args in [&["trust"][..], &["config", "show"][..]] {
        for force in ["1", "0"] {
            let text = piped(args, force);
            assert!(!text.is_empty(), "{args:?} printed nothing");
            assert!(
                !text.contains("\x1b]8"),
                "{args:?} with FORCE_HYPERLINK={force} printed a link sequence"
            );
        }
    }
}
