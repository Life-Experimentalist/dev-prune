// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// The status table's columns: what each one holds and how many fit on a terminal.
//
// Fixed widths gave the repository name whatever was left over, which on a wide screen was
// most of it while the adapter list next to it was cut off. Every column is sized to what
// it holds instead, and the ones that do not fit are reached sideways.

use ratatui::text::Span;

use crate::engine::RepoStatusEntry;
use crate::output::format_bytes;

/// The columns that move sideways, in screen order. The row number and the repository name
/// stay put, so whatever scrolls into view can still be matched to its repository.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Column {
    Status,
    Adapters,
    Bloat,
    LastActivity,
    LastPruned,
}

pub(super) const SCROLLABLE: [Column; 5] = [
    Column::Status,
    Column::Adapters,
    Column::Bloat,
    Column::LastActivity,
    Column::LastPruned,
];

/// The `▶ ` in front of the highlighted row.
const HIGHLIGHT_WIDTH: u16 = 2;
/// The row number, or the checkbox while selecting.
pub(super) const NUMBER_WIDTH: u16 = 4;
/// What the repository column shrinks to before another column is pushed off screen.
const NAME_COMFORT_WIDTH: u16 = 24;
/// Below this a name no longer identifies anything.
const NAME_MIN_WIDTH: u16 = 12;

impl Column {
    pub(super) fn title(self) -> &'static str {
        match self {
            Column::Status => "Status / Reason",
            Column::Adapters => "Adapters",
            Column::Bloat => "Bloat",
            Column::LastActivity => "Last Activity",
            Column::LastPruned => "Last Pruned",
        }
    }

    pub(super) fn text(self, repo: &RepoStatusEntry) -> String {
        let date = |d: chrono::DateTime<chrono::Utc>| d.format("%Y-%m-%d").to_string();
        match self {
            Column::Status => repo.reason.to_string(),
            Column::Adapters if repo.adapters.is_empty() => "-".to_string(),
            Column::Adapters => repo.adapters.join(", "),
            Column::Bloat if repo.reclaimable_bytes == 0 => "-".to_string(),
            Column::Bloat => format_bytes(repo.reclaimable_bytes),
            Column::LastActivity => repo.last_activity.map_or_else(|| "-".to_string(), date),
            Column::LastPruned => repo
                .entry
                .last_pruned_at
                .map_or_else(|| "Never".to_string(), date),
        }
    }
}

/// How many terminal columns `text` takes.
pub(super) fn width_of(text: &str) -> u16 {
    u16::try_from(Span::raw(text).width()).unwrap_or(u16::MAX)
}

/// The width each scrollable column needs to show every repository's value in full.
/// Measured over the whole list rather than the rows on screen, so columns do not change
/// width while scrolling or filtering.
pub(super) fn natural_widths(repos: &[RepoStatusEntry]) -> [u16; 5] {
    SCROLLABLE.map(|column| {
        repos
            .iter()
            .map(|repo| width_of(&column.text(repo)))
            .fold(width_of(column.title()), u16::max)
    })
}

/// What one frame of the table shows.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ColumnPlan {
    pub name_width: u16,
    /// The scrollable columns on screen, with the width of each.
    pub columns: Vec<(Column, u16)>,
    pub hidden_left: usize,
    pub hidden_right: usize,
    /// The furthest the columns can be moved: from there the last one is on screen.
    pub max_offset: usize,
}

/// Choose the columns that fit in a table `inner` columns wide, starting `offset`
/// scrollable columns in. A column is shown whole or not at all, so a value never looks
/// complete when it is not.
pub(super) fn plan(inner: u16, name_natural: u16, widths: &[u16; 5], offset: usize) -> ColumnPlan {
    // Each column after the first costs one more for the gap in front of it.
    let room = inner.saturating_sub(HIGHLIGHT_WIDTH + NUMBER_WIDTH + 1);
    let cost = |from: usize| -> u16 {
        widths[from..]
            .iter()
            .fold(0u16, |sum, w| sum.saturating_add(w.saturating_add(1)))
    };
    let widest = widths.iter().copied().max().unwrap_or(0);
    let name_floor = name_natural
        .min(NAME_COMFORT_WIDTH)
        // Give up name before any column becomes too wide to ever be shown whole.
        .min(room.saturating_sub(widest.saturating_add(1)))
        .max(name_natural.min(NAME_MIN_WIDTH));
    let free = room.saturating_sub(name_floor);

    let max_offset = (0..widths.len())
        .find(|&from| cost(from) <= free)
        .unwrap_or(widths.len() - 1);
    let offset = offset.min(max_offset);

    let mut columns = Vec::new();
    let mut used = 0u16;
    for (column, &width) in SCROLLABLE.iter().zip(widths).skip(offset) {
        let next = used.saturating_add(width.saturating_add(1));
        if next > free {
            // A terminal too narrow for even one column still shows it, clipped.
            if columns.is_empty() {
                columns.push((*column, free.saturating_sub(1)));
                used = free;
            }
            break;
        }
        columns.push((*column, width));
        used = next;
    }

    ColumnPlan {
        name_width: name_natural.min(room.saturating_sub(used)).max(name_floor),
        hidden_left: offset,
        hidden_right: widths.len() - offset - columns.len(),
        columns,
        max_offset,
    }
}

/// `text` cut to `width` terminal columns, ending in `…` when anything was cut.
pub(super) fn fit(text: &str, width: u16) -> String {
    if width_of(text) <= width {
        return text.to_string();
    }
    let mut kept = String::new();
    for c in text.chars() {
        kept.push(c);
        if width_of(&kept) >= width {
            kept.pop();
            break;
        }
    }
    kept.push('…');
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTHS: [u16; 5] = [18, 24, 10, 13, 11];

    #[test]
    fn everything_shows_when_it_fits_and_the_name_takes_only_what_it_needs() {
        let plan = plan(200, 30, &WIDTHS, 3);
        assert_eq!(plan.columns.len(), 5);
        assert_eq!(plan.name_width, 30);
        assert_eq!((plan.hidden_left, plan.hidden_right), (0, 0));
        assert_eq!(plan.max_offset, 0);
    }

    #[test]
    fn a_long_name_gives_way_before_a_column_does() {
        // 7 for the marker, number and gap, 81 for the columns, which leaves 30.
        let plan = plan(118, 70, &WIDTHS, 0);
        assert_eq!(plan.columns.len(), 5);
        assert_eq!(plan.name_width, 30);
    }

    #[test]
    fn every_column_is_whole_at_some_offset() {
        for inner in [53, 82, 98] {
            let first = plan(inner, 70, &WIDTHS, 0);
            assert!(first.max_offset > 0, "nothing to scroll at {inner}");
            let mut seen = Vec::new();
            for offset in 0..=first.max_offset {
                let at = plan(inner, 70, &WIDTHS, offset);
                for (column, width) in at.columns {
                    let index = SCROLLABLE.iter().position(|c| *c == column).unwrap();
                    assert_eq!(width, WIDTHS[index], "{column:?} was clipped at {inner}");
                    seen.push(column);
                }
            }
            for column in SCROLLABLE {
                assert!(seen.contains(&column), "{column:?} unreachable at {inner}");
            }
        }
    }

    #[test]
    fn scrolling_stops_once_the_last_column_is_on_screen() {
        let plan = plan(82, 70, &WIDTHS, 99);
        assert_eq!(plan.hidden_left, plan.max_offset);
        assert_eq!(plan.hidden_right, 0);
        assert_eq!(plan.columns.last().unwrap().0, Column::LastPruned);
    }

    #[test]
    fn a_tiny_terminal_still_shows_one_column() {
        let plan = plan(24, 70, &WIDTHS, 0);
        assert_eq!(plan.columns.len(), 1);
    }

    #[test]
    fn a_cut_name_says_it_was_cut() {
        assert_eq!(fit("hyd-foodie", 20), "hyd-foodie");
        assert_eq!(fit("hyd-foodie", 6), "hyd-f…");
    }
}
