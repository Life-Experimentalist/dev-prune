// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// The one thing dev-prune asks of the person using it: a star on GitHub.
//
// A request that repeats is an advertisement, and one printed into a pipe or a
// scheduled pass is noise nobody can answer. So the line is said once on a machine,
// only to someone at a terminal who has just had space handed back, and never opens
// anything or contacts anyone.

use std::io::IsTerminal;
use std::path::Path;

use crate::commands::trust::{self, Invocation};
use crate::config::Registry;
use crate::constants;
use crate::output;

/// Call after a command has deleted something and reported how much.
pub(crate) fn suggest_after_freeing(freed: u64, recommendations: bool, invocation: Invocation) {
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let unattended = crate::setup::unattended_environment().is_some();
    if !eligible(freed, recommendations, invocation, terminal, unattended) {
        return;
    }
    let Ok(dir) = Registry::config_dir() else {
        return;
    };
    if claim(&dir) {
        println!();
        output::print_info(&format!(
            "{} {}",
            constants::STAR_SUGGESTION,
            constants::REPO_URL
        ));
    }
}

fn eligible(
    freed: u64,
    recommendations: bool,
    invocation: Invocation,
    terminal: bool,
    unattended: bool,
) -> bool {
    freed > 0 && recommendations && trust::may_ask(invocation, terminal, unattended)
}

/// Take this machine's one turn.
///
/// The marker is created before anything is printed, and only the process that created
/// it prints. A config directory that cannot be written therefore means silence, never
/// a request repeated after every pass.
fn claim(dir: &Path) -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(constants::STAR_MARKER))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_once_on_a_machine() {
        let dir = tempfile::tempdir().unwrap();
        assert!(claim(dir.path()));
        assert!(!claim(dir.path()));
    }

    #[test]
    fn a_marker_that_cannot_be_written_means_silence() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!claim(&dir.path().join("missing")));
    }

    #[test]
    fn only_a_person_who_just_got_space_back_is_asked() {
        let by_hand = Invocation::default();
        assert!(eligible(1, true, by_hand, true, false));

        assert!(!eligible(0, true, by_hand, true, false), "nothing freed");
        assert!(
            !eligible(1, false, by_hand, true, false),
            "recommendations off"
        );
        assert!(!eligible(1, true, by_hand, false, false), "piped");
        assert!(!eligible(1, true, by_hand, true, true), "CI or a container");
        for quiet in [
            Invocation {
                json: true,
                ..by_hand
            },
            Invocation {
                daemon: true,
                ..by_hand
            },
            Invocation {
                yes: true,
                ..by_hand
            },
            Invocation {
                dry_run: true,
                ..by_hand
            },
        ] {
            assert!(!eligible(1, true, quiet, true, false), "{quiet:?}");
        }
    }
}
