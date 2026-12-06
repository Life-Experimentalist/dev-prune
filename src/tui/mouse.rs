// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Mouse helpers shared by the full-screen views.
//
// Everything here is pure: the views hand in the rectangle they last drew and the
// event they received, so the hit-testing can be tested with synthetic events and no
// terminal.

use std::ffi::OsStr;
use std::time::{Duration, Instant};

use ratatui::layout::{Position, Rect};

use crate::constants::{DOUBLE_CLICK_MS, WHEEL_ROWS};

/// Whether mouse capture should be switched on, given `DEV_PRUNE_NO_MOUSE`.
///
/// Takes the variable's value rather than reading it so the decision can be tested
/// without mutating the process environment. Any value, even empty, turns it off,
/// the same as `DEV_PRUNE_NO_TUI`.
pub fn capture_wanted(no_mouse: Option<&OsStr>) -> bool {
    no_mouse.is_none()
}

/// Remembers the last left click so a second one on the same row can be recognised.
///
/// Terminals report clicks only, never double clicks, so the pair is timed here.
#[derive(Debug, Default)]
pub struct ClickTracker {
    last: Option<(usize, Instant)>,
}

impl ClickTracker {
    /// Record a left click on `row`; true when it completes a double click.
    ///
    /// A completed double click clears the memory, so a third quick click starts a new
    /// pair instead of toggling again: three fast clicks must not undo themselves.
    pub fn click(&mut self, row: usize, now: Instant) -> bool {
        let double = matches!(
            self.last,
            Some((prev, at)) if prev == row
                && now.saturating_duration_since(at) <= Duration::from_millis(DOUBLE_CLICK_MS)
        );
        self.last = if double { None } else { Some((row, now)) };
        double
    }
}

/// Which data row of a bordered list or table a screen cell falls on.
///
/// `header_rows` is the number of rows between the top border and the first data row
/// (the table's header plus its margin; zero for a plain list). Returns the index into
/// the underlying items, with the scroll `offset` applied, or `None` for the border,
/// the header, anything outside `area`, and rows past `len`.
pub fn row_at(
    area: Rect,
    header_rows: u16,
    offset: usize,
    len: usize,
    col: u16,
    row: u16,
) -> Option<usize> {
    // The borders take one cell on every side, so the data region is the inner rect
    // minus the header. Anything on the border, such as a scrollbar column, is outside.
    let first_row = area.y.checked_add(1 + header_rows)?;
    let last_row = area.bottom().checked_sub(1)?; // exclusive: the bottom border
    let inside_x = col > area.x && col < area.right().saturating_sub(1);
    if !inside_x || row < first_row || row >= last_row {
        return None;
    }
    let idx = offset + usize::from(row - first_row);
    (idx < len).then_some(idx)
}

/// Whether the screen cell is inside `area`.
pub fn contains(area: Rect, col: u16, row: u16) -> bool {
    area.contains(Position::new(col, row))
}

/// Move a selection by one wheel notch, clamped to the list rather than wrapping.
///
/// The keyboard wraps from the last row to the first; a wheel does not, because an
/// inertial scroll wheel would otherwise spin the cursor around the list.
pub fn wheel_step(selected: Option<usize>, up: bool, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let cur = selected.unwrap_or(0);
    let next = if up {
        cur.saturating_sub(WHEEL_ROWS)
    } else {
        (cur + WHEEL_ROWS).min(len - 1)
    };
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_value_of_the_variable_turns_capture_off() {
        assert!(capture_wanted(None));
        assert!(!capture_wanted(Some(OsStr::new("1"))));
        assert!(!capture_wanted(Some(OsStr::new(""))));
    }

    #[test]
    fn two_quick_clicks_on_one_row_are_a_double_click() {
        let mut t = ClickTracker::default();
        let t0 = Instant::now();
        assert!(!t.click(2, t0));
        assert!(t.click(2, t0 + Duration::from_millis(DOUBLE_CLICK_MS - 1)));
    }

    #[test]
    fn a_slow_pair_or_a_pair_on_different_rows_is_not() {
        let mut t = ClickTracker::default();
        let t0 = Instant::now();
        assert!(!t.click(2, t0));
        assert!(!t.click(2, t0 + Duration::from_millis(DOUBLE_CLICK_MS + 1)));
        assert!(!t.click(3, t0 + Duration::from_millis(DOUBLE_CLICK_MS + 2)));
    }

    #[test]
    fn a_third_quick_click_starts_a_new_pair() {
        let mut t = ClickTracker::default();
        let t0 = Instant::now();
        assert!(!t.click(1, t0));
        assert!(t.click(1, t0 + Duration::from_millis(50)));
        assert!(!t.click(1, t0 + Duration::from_millis(100)));
    }

    #[test]
    fn rows_account_for_the_border_the_header_and_the_scroll_offset() {
        let area = Rect::new(0, 2, 40, 10);
        // Table: border at y=2, header at 3, margin at 4, first data row at 5.
        assert_eq!(row_at(area, 2, 0, 20, 5, 5), Some(0));
        assert_eq!(row_at(area, 2, 7, 20, 5, 6), Some(8));
        assert_eq!(row_at(area, 2, 0, 20, 5, 4), None); // header margin
        assert_eq!(row_at(area, 2, 0, 20, 5, 3), None); // header
        assert_eq!(row_at(area, 2, 0, 20, 5, 11), None); // bottom border
        assert_eq!(row_at(area, 2, 0, 20, 0, 5), None); // left border
        assert_eq!(row_at(area, 2, 0, 20, 39, 5), None); // right border
        assert_eq!(row_at(area, 2, 0, 2, 5, 7), None); // past the last item
        // Plain list: the first row is directly under the border.
        assert_eq!(row_at(area, 0, 0, 20, 5, 3), Some(0));
    }

    #[test]
    fn the_wheel_clamps_instead_of_wrapping() {
        assert_eq!(wheel_step(Some(1), true, 10), Some(0));
        assert_eq!(wheel_step(Some(8), false, 10), Some(9));
        assert_eq!(wheel_step(Some(4), false, 10), Some(7));
        assert_eq!(wheel_step(None, false, 0), None);
    }
}
