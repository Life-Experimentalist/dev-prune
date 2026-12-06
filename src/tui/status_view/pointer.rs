// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Mouse handling for the `devp status` dashboard.
//
// A child module of the view so it can reach `StatusApp`'s private state, and kept
// apart from it so the view's own file only carries the hit-testing inputs.

use std::time::Instant;

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

use super::{StatusApp, ViewMode};
use crate::tui::mouse;

/// Rows between the table's top border and its first data row: the header and the
/// blank margin under it.
const TABLE_HEADER_ROWS: u16 = 2;

impl StatusApp<'_> {
    /// React to one mouse event.
    ///
    /// A left click selects the row under the pointer. A second click on the same row
    /// inside the double-click window does what Space does, which only exists in
    /// Prune-Select mode: in Browse mode it just selects, because entering Prune-Select
    /// pre-arms every candidate and Enter prunes without a second confirmation, so the
    /// mouse must never be the way into it. The wheel moves the selection three rows
    /// when the pointer is over the table and scrolls the inspector when it is over
    /// that. Everything else, the header, the borders and the scrollbar column
    /// included, is ignored.
    ///
    /// Mouse input is dropped while an `i` is waiting for its `y`, so that nothing but
    /// that answer can change what a prune is allowed to delete.
    pub(super) fn handle_mouse(&mut self, ev: MouseEvent, now: Instant) {
        if self.pending_ignore.is_some() {
            return;
        }
        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(row) = mouse::row_at(
                    self.table_area,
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
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = matches!(ev.kind, MouseEventKind::ScrollUp);
                if mouse::contains(self.table_area, ev.column, ev.row) {
                    self.table_state.select(mouse::wheel_step(
                        self.table_state.selected(),
                        up,
                        self.view.len(),
                    ));
                } else if self
                    .inspector_area
                    .is_some_and(|a| mouse::contains(a, ev.column, ev.row))
                {
                    let step = crate::constants::WHEEL_ROWS as u16;
                    self.details_scroll = if up {
                        self.details_scroll.saturating_sub(step)
                    } else {
                        self.details_scroll
                            .saturating_add(step)
                            .min(self.details_max_scroll)
                    };
                }
            }
            _ => {}
        }
    }
}
