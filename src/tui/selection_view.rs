// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Interactive TUI candidate selection view.
//
// Provides a terminal UI for users to selectively check/uncheck
// repositories before executing a prune pass.

use std::io;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    self, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::prelude::*;
use ratatui::widgets::*;

use crate::engine::PruneResult;
use crate::output;
use crate::tui::mouse::{self, ClickTracker};
use crate::tui::{Tui, row_position, vertical_scrollbar};

/// Candidate item for the selection list.
#[derive(Debug, Clone)]
pub struct SelectableCandidate {
    pub candidate: PruneResult,
    pub selected: bool,
}

/// Renders an interactive TUI list allowing the user to toggle which candidates to prune.
/// Returns the list of candidates that the user selected for deletion.
pub fn select_candidates_tui(candidates: &[PruneResult]) -> Result<Vec<PruneResult>> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let mut items: Vec<SelectableCandidate> = candidates
        .iter()
        .map(|c| SelectableCandidate {
            candidate: c.clone(),
            selected: true, // Default all selected
        })
        .collect();

    let mut list_state = ListState::default();
    list_state.select(Some(0));

    // The guard owns raw mode, the alternate screen and the panic hook, and puts all
    // three back on every exit path — including the `?` below.
    let mut tui = Tui::new_with_mouse()?;
    tui.drain_stale_input(Duration::from_millis(300));

    let confirmed = run_selection_loop(&mut tui.terminal, &mut items, &mut list_state)?;
    if confirmed {
        let selected_results = items
            .into_iter()
            .filter(|item| item.selected)
            .map(|item| item.candidate)
            .collect();
        Ok(selected_results)
    } else {
        // User cancelled with ESC / q
        Ok(Vec::new())
    }
}

fn run_selection_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    items: &mut [SelectableCandidate],
    list_state: &mut ListState,
) -> Result<bool> {
    // The list's rectangle as last drawn, which is what a click is tested against.
    let mut list_area = Rect::default();
    let mut clicks = ClickTracker::default();
    loop {
        terminal.draw(|frame| {
            list_area = render_ui(frame, items, list_state);
        })?;

        if event::poll(Duration::from_millis(100))?
            && let Some(key) = crate::tui::read_key(|ev| {
                handle_mouse(
                    ev,
                    list_area,
                    items,
                    list_state,
                    &mut clicks,
                    Instant::now(),
                )
            })?
        {
            // Ignore KeyRelease events (common on Windows console)
            if key.kind == KeyEventKind::Release {
                continue;
            }

            // Raw mode delivers Ctrl-C as a key event rather than a signal, so
            // without this the one key everybody reaches for to escape does nothing.
            if key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
            {
                return Ok(false);
            }

            let last = items.len().saturating_sub(1);
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    let i = match list_state.selected() {
                        Some(i) => {
                            if i == 0 {
                                items.len() - 1
                            } else {
                                i - 1
                            }
                        }
                        None => 0,
                    };
                    list_state.select(Some(i));
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    let i = match list_state.selected() {
                        Some(i) => {
                            if i >= items.len() - 1 {
                                0
                            } else {
                                i + 1
                            }
                        }
                        None => 0,
                    };
                    list_state.select(Some(i));
                }
                KeyCode::Home | KeyCode::Char('g') => list_state.select(Some(0)),
                KeyCode::End | KeyCode::Char('G') => list_state.select(Some(last)),
                KeyCode::PageUp => {
                    let i = list_state.selected().unwrap_or(0).saturating_sub(10);
                    list_state.select(Some(i));
                }
                KeyCode::PageDown => {
                    let i = (list_state.selected().unwrap_or(0) + 10).min(last);
                    list_state.select(Some(i));
                }
                KeyCode::Char(' ') => {
                    if let Some(i) = list_state.selected() {
                        items[i].selected = !items[i].selected;
                    }
                }
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    let all_selected = items.iter().all(|item| item.selected);
                    for item in items.iter_mut() {
                        item.selected = !all_selected;
                    }
                }
                KeyCode::Enter => {
                    return Ok(true);
                }
                KeyCode::Esc | KeyCode::Char('q') => {
                    return Ok(false);
                }
                _ => {}
            }
        }
    }
}

/// React to one mouse event over the candidate list.
///
/// A left click moves the cursor to the row; a second click on the same row inside the
/// double-click window toggles its mark, the mouse form of Space. The wheel moves the
/// cursor three rows and stops at the ends. `now` is a parameter so tests need no sleep.
fn handle_mouse(
    ev: MouseEvent,
    list_area: Rect,
    items: &mut [SelectableCandidate],
    list_state: &mut ListState,
    clicks: &mut ClickTracker,
    now: Instant,
) {
    match ev.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            // The border, the footer and the gap below the last row all come back as
            // `None` and are ignored.
            let Some(i) = mouse::row_at(
                list_area,
                0,
                list_state.offset(),
                items.len(),
                ev.column,
                ev.row,
            ) else {
                return;
            };
            list_state.select(Some(i));
            if clicks.click(i, now) {
                items[i].selected = !items[i].selected;
            }
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            if mouse::contains(list_area, ev.column, ev.row) =>
        {
            let up = matches!(ev.kind, MouseEventKind::ScrollUp);
            list_state.select(mouse::wheel_step(list_state.selected(), up, items.len()));
        }
        _ => {}
    }
}

/// Draws the picker and returns the list's rectangle for hit-testing.
fn render_ui(frame: &mut Frame, items: &[SelectableCandidate], list_state: &mut ListState) -> Rect {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header banner
            Constraint::Min(5),    // Interactive candidate list
            Constraint::Length(5), // Footer & space calculation summary
        ])
        .split(frame.area());

    // 1. Header
    let header_text = Line::from(vec![
        Span::styled(
            " dev-prune ",
            Style::default()
                .bg(Color::Cyan)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            " Select Repositories to Prune ",
            // Default foreground, not white: this sits on the terminal's own
            // background, and white text vanishes on a light theme.
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("(v{})", crate::constants::VERSION),
            Style::default().fg(Color::DarkGray),
        ),
    ]);
    let header = Paragraph::new(header_text).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan)),
    );
    frame.render_widget(header, chunks[0]);

    // 2. List items
    // The highlighted row gets a fixed dark-blue background, so its path needs
    // explicitly light text; every other row sits on the terminal's own background,
    // where only the default foreground is readable on both light and dark themes.
    let highlighted = list_state.selected();

    let list_items: Vec<ListItem> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let checkbox = if item.selected {
                Span::styled(
                    "[x] ",
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled("[ ] ", Style::default().fg(Color::DarkGray))
            };

            // `clean_path`, not `display()`: every other surface abbreviates the home
            // directory, and a full path here pushes the size and adapter columns off
            // the edge of an ordinary terminal.
            let repo_path = output::clean_path(&item.candidate.repo_path);
            let size_str = output::format_bytes(item.candidate.size_freed);

            let content = Line::from(vec![
                checkbox,
                Span::styled(
                    output::pad_display(&repo_path, 40),
                    if highlighted == Some(i) {
                        Style::default().fg(Color::White)
                    } else {
                        Style::default()
                    },
                ),
                // One meaning per colour, and the row reads left to right: cyan is
                // the directory about to be deleted, green is the space it gives back,
                // and the arrow and the adapter tag are furniture. Four hues on one
                // line — yellow, cyan, magenta and white — made none of them mean
                // anything.
                Span::styled(" → ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    output::pad_display(&item.candidate.bloat_dir, 15),
                    Style::default().fg(Color::Cyan),
                ),
                Span::styled(
                    format!("({:>10}) ", size_str),
                    Style::default().fg(Color::Green),
                ),
                Span::styled(
                    format!("[{}]", item.candidate.adapter_name),
                    Style::default().fg(Color::DarkGray),
                ),
            ]);

            ListItem::new(content)
        })
        .collect();

    let frame_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));
    let inner = frame_block.inner(chunks[1]);
    let list = List::new(list_items)
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(30, 40, 60))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    frame.render_stateful_widget(list, inner, list_state);

    // The border goes on afterwards, because its title says where the list ended up.
    let visible = usize::from(inner.height);
    let first = list_state.offset();
    let overflowing = items.len() > visible && visible > 0;
    let mut block = frame_block.title(" Prune Candidates ");
    if overflowing {
        block = block.title_bottom(
            Line::styled(
                row_position(first, visible, items.len()),
                Style::default().fg(Color::Cyan),
            )
            .right_aligned(),
        );
    }
    frame.render_widget(block, chunks[1]);
    if overflowing {
        let rail = Rect {
            x: chunks[1].x,
            y: inner.y,
            width: chunks[1].width,
            height: inner.height,
        };
        vertical_scrollbar(frame, rail, first, items.len() - visible, visible);
    }
    // Hit-testing wants the bordered rect: it skips the border cells itself, so the
    // scrollbar column on the right edge is never mistaken for a row.
    let list_area = chunks[1];

    // 3. Footer summary
    let selected_count = items.iter().filter(|i| i.selected).count();
    let selected_bytes: u64 = items
        .iter()
        .filter(|i| i.selected)
        .map(|i| i.candidate.size_freed)
        .sum();

    let footer_text = vec![
        Line::from(vec![
            Span::styled("Selected: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                // Directories, not repositories: one monorepo contributes a row per
                // ecosystem, so "3 of 5 repos" would be wrong on exactly the layout
                // this tool is built for.
                format!("{} of {} directories", selected_count, items.len()),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::raw("  |  "),
            Span::styled("Reclaimable Space: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                output::format_bytes(selected_bytes),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Controls: ", Style::default().fg(Color::DarkGray)),
            Span::styled("[↑↓ j k]", Style::default().fg(Color::Cyan)),
            Span::raw(" Move  "),
            Span::styled("[PgUp PgDn]", Style::default().fg(Color::Cyan)),
            Span::raw(" Page  "),
            Span::styled("[Home End g G]", Style::default().fg(Color::Cyan)),
            Span::raw(" Top/bottom"),
        ]),
        // Two lines, because one ran off the edge before it reached the way out.
        Line::from(vec![
            Span::raw("          "),
            Span::styled("[Space]", Style::default().fg(Color::Cyan)),
            Span::raw(" Toggle  "),
            Span::styled("[a]", Style::default().fg(Color::Cyan)),
            Span::raw(" Toggle All  "),
            Span::styled(
                "[Enter]",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" Prune Selected  "),
            Span::styled("[q/Esc/Ctrl-C]", Style::default().fg(Color::Cyan)),
            Span::raw(" Cancel"),
        ]),
    ];

    let footer = Paragraph::new(footer_text).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Green)),
    );
    frame.render_widget(footer, chunks[2]);
    list_area
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn candidates(n: usize) -> Vec<SelectableCandidate> {
        (0..n)
            .map(|i| SelectableCandidate {
                candidate: PruneResult {
                    repo_path: PathBuf::from(format!("/test/repo{i}")),
                    adapter_name: "npm".to_string(),
                    bloat_dir: "node_modules".to_string(),
                    size_freed: 1024,
                    shared_bytes: 0,
                    runtime: None,
                    status: crate::engine::PruneStatus::SkippedDryRun,
                },
                selected: true,
            })
            .collect()
    }

    fn mouse_at(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// Draw through the real `render_ui`, so the rectangle under test is the one the
    /// layout produced rather than one the test made up.
    fn drawn(items: &[SelectableCandidate], state: &mut ListState) -> Rect {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(100, 20)).expect("test terminal");
        let mut area = Rect::default();
        terminal
            .draw(|f| area = render_ui(f, items, state))
            .expect("draw");
        area
    }

    #[test]
    fn a_click_moves_the_cursor_and_a_double_click_toggles_the_mark() {
        let mut items = candidates(5);
        let mut state = ListState::default();
        state.select(Some(0));
        let area = drawn(&items, &mut state);
        let mut clicks = ClickTracker::default();
        let t0 = Instant::now();
        // Row 3 of the list sits three lines under the first data row.
        let (x, y) = (area.x + 5, area.y + 1 + 3);

        let click = mouse_at(MouseEventKind::Down(MouseButton::Left), x, y);
        handle_mouse(click, area, &mut items, &mut state, &mut clicks, t0);
        assert_eq!(state.selected(), Some(3));
        assert!(items[3].selected, "one click only moves the cursor");

        handle_mouse(
            click,
            area,
            &mut items,
            &mut state,
            &mut clicks,
            t0 + Duration::from_millis(100),
        );
        assert!(!items[3].selected, "the second click toggles the mark");
    }

    #[test]
    fn clicks_on_the_border_or_below_the_rows_do_nothing() {
        let mut items = candidates(2);
        let mut state = ListState::default();
        state.select(Some(1));
        let area = drawn(&items, &mut state);
        let mut clicks = ClickTracker::default();
        let t0 = Instant::now();
        for (x, y) in [(area.x + 5, area.y), (area.x + 5, area.y + 1 + 2)] {
            let click = mouse_at(MouseEventKind::Down(MouseButton::Left), x, y);
            handle_mouse(click, area, &mut items, &mut state, &mut clicks, t0);
        }
        assert_eq!(state.selected(), Some(1));
        assert!(items.iter().all(|i| i.selected));
    }

    #[test]
    fn the_wheel_moves_three_rows_and_stops_at_the_ends() {
        let mut items = candidates(10);
        let mut state = ListState::default();
        state.select(Some(0));
        let area = drawn(&items, &mut state);
        let mut clicks = ClickTracker::default();
        let t0 = Instant::now();
        let (x, y) = (area.x + 5, area.y + 2);

        let down = mouse_at(MouseEventKind::ScrollDown, x, y);
        handle_mouse(down, area, &mut items, &mut state, &mut clicks, t0);
        assert_eq!(state.selected(), Some(3));
        for _ in 0..5 {
            handle_mouse(down, area, &mut items, &mut state, &mut clicks, t0);
        }
        assert_eq!(state.selected(), Some(9));
        let up = mouse_at(MouseEventKind::ScrollUp, x, y);
        handle_mouse(up, area, &mut items, &mut state, &mut clicks, t0);
        assert_eq!(state.selected(), Some(6));

        // Over the header it is somebody else's pixels.
        let off = mouse_at(MouseEventKind::ScrollUp, x, 0);
        handle_mouse(off, area, &mut items, &mut state, &mut clicks, t0);
        assert_eq!(state.selected(), Some(6));
    }

    fn candidate(n: usize) -> SelectableCandidate {
        SelectableCandidate {
            candidate: PruneResult {
                repo_path: PathBuf::from(format!("/code/r{n}")),
                adapter_name: "npm".to_string(),
                bloat_dir: "node_modules".to_string(),
                size_freed: 1024,
                shared_bytes: 0,
                runtime: None,
                status: crate::engine::PruneStatus::SkippedDryRun,
            },
            selected: true,
        }
    }

    fn screen(items: &[SelectableCandidate], list: &mut ListState) -> String {
        let backend = ratatui::backend::TestBackend::new(100, 16);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                render_ui(frame, items, list);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..16)
            .map(|y| {
                (0..100)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_long_list_says_where_it_is_and_every_key_fits() {
        let items: Vec<_> = (0..30).map(candidate).collect();
        let mut list = ListState::default();
        list.select(Some(0));
        let top = screen(&items, &mut list);
        assert!(top.contains("rows 1-"), "{top}");
        assert!(!top.contains("(end)"), "{top}");
        assert!(top.contains("[q/Esc/Ctrl-C] Cancel"), "{top}");

        list.select(Some(29));
        let bottom = screen(&items, &mut list);
        assert!(bottom.contains("of 30 (end)"), "{bottom}");
    }

    #[test]
    fn test_selectable_candidate_struct() {
        let res = PruneResult {
            repo_path: PathBuf::from("/test/repo"),
            adapter_name: "npm".to_string(),
            bloat_dir: "node_modules".to_string(),
            size_freed: 1024,
            shared_bytes: 0,
            runtime: None,
            status: crate::engine::PruneStatus::SkippedDryRun,
        };
        let selectable = SelectableCandidate {
            candidate: res.clone(),
            selected: true,
        };
        assert!(selectable.selected);
        assert_eq!(selectable.candidate.size_freed, 1024);
    }
}
