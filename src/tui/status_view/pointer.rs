// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Mouse handling for the `devp status` dashboard.
//
// A child module of the view so it can reach `StatusApp`'s private state, and kept
// apart from it so the view's own file only carries the hit-testing inputs.

use std::time::Instant;

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use super::{StatusApp, ViewMode};
use crate::constants::WHEEL_ROWS;
use crate::tui::mouse;

/// Rows between the table's top border and its first data row: the header and the
/// blank margin under it.
const TABLE_HEADER_ROWS: u16 = 2;

impl StatusApp<'_> {
    /// React to one mouse event.
    ///
    /// A left click in the table selects the row under the pointer and hands the arrow
    /// keys back to the list; a left click in the inspector hands them to the details,
    /// the same as Tab does. A second click on the same row inside the double-click
    /// window does what Space does, which only exists in Prune-Select mode: in Browse
    /// mode it just selects, because entering Prune-Select pre-arms every candidate and
    /// Enter prunes without a second confirmation, so the mouse must never be the way
    /// into it. The wheel moves the selection three rows over the table, scrolls the
    /// columns sideways when it is horizontal or held with Shift, and scrolls the
    /// inspector over that. Everything else, the header, the borders and the scrollbar
    /// column included, is ignored.
    ///
    /// Mouse input is dropped while an `i` is waiting for its `y`, so that nothing but
    /// that answer can change what a prune is allowed to delete.
    pub(super) fn handle_mouse(&mut self, ev: MouseEvent, now: Instant) {
        if self.pending_ignore.is_some() {
            return;
        }
        let over_table = self
            .table_area
            .is_some_and(|a| mouse::contains(a, ev.column, ev.row));
        let over_inspector = self
            .inspector_area
            .is_some_and(|a| mouse::contains(a, ev.column, ev.row));
        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) if over_table => {
                self.details_focused = false;
                let Some(area) = self.table_area else { return };
                let Some(row) = mouse::row_at(
                    area,
                    TABLE_HEADER_ROWS,
                    self.table_state.offset(),
                    self.view.len(),
                    ev.column,
                    ev.row,
                ) else {
                    return;
                };
                self.table_state.select(Some(row));
                if self.clicks.click(row, now) && matches!(self.mode, ViewMode::PruneSelect) {
                    self.toggle_current();
                }
            }
            MouseEventKind::Down(MouseButton::Left) if over_inspector => {
                // Tab only moves into the details where there is something to scroll
                // to, and a click follows the same rule so the footer never promises
                // arrow-key scrolling over text that already fits.
                if self.details_max_scroll > 0 || !self.inspector_fits {
                    self.details_focused = true;
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if over_table => {
                let up = matches!(ev.kind, MouseEventKind::ScrollUp);
                if ev.modifiers.contains(KeyModifiers::SHIFT) {
                    self.scroll_columns(!up);
                } else {
                    self.table_state.select(mouse::wheel_step(
                        self.table_state.selected(),
                        up,
                        self.view.len(),
                    ));
                }
            }
            MouseEventKind::ScrollLeft if over_table => self.scroll_columns(false),
            MouseEventKind::ScrollRight if over_table => self.scroll_columns(true),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if over_inspector => {
                let step = WHEEL_ROWS as u16;
                self.details_scroll = if matches!(ev.kind, MouseEventKind::ScrollUp) {
                    self.details_scroll.saturating_sub(step)
                } else {
                    self.details_scroll
                        .saturating_add(step)
                        .min(self.details_max_scroll)
                };
            }
            _ => {}
        }
    }

    /// One column sideways, the same step and limits as the arrow keys.
    fn scroll_columns(&mut self, right: bool) {
        self.column_offset = if right {
            (self.column_offset + 1).min(self.max_column_offset)
        } else {
            self.column_offset.saturating_sub(1)
        };
    }
}
