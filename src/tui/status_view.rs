// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Terminal UI for the `dev-prune status` command.
//
// Renders a full interactive, scrollable table of all registered repositories
// showing: status, reason skipped, last activity, last pruned, bloat size,
// and adapters. Users can also select candidates and trigger a prune pass
// directly from this view.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::event::{self, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::prelude::*;
use ratatui::widgets::*;

use crate::constants;
use crate::engine::{RepoStatusEntry, SkipReason};
use crate::inspect::{self, HISTOGRAM_WEEKS, RepoDetail};
use crate::output::format_bytes;
use crate::tui::mouse::ClickTracker;
use crate::tui::status_columns::{self as columns, Column};
use crate::tui::{Tui, row_position, vertical_scrollbar};

mod pointer;

/// Mode the status view is in.
enum ViewMode {
    /// Browsing the table — 'p' enters PruneSelect mode.
    Browse,
    /// User is selecting candidates to prune.
    PruneSelect,
}

/// Which column the table is ordered by.
///
/// `Default` is the order [`crate::engine::get_full_status`] produced — actionable
/// first, then everything merely present, then everything gone. It is first in the
/// cycle and it is where the view starts, because that ordering is the one answer to
/// "what should I look at" and no sort the user picks should be hard to get back to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SortKey {
    Default,
    /// Largest reclaim first.
    Size,
    /// Least recently touched first — the repositories nobody has opened in months.
    Activity,
    /// By path, A to Z.
    Name,
}

impl SortKey {
    fn next(self) -> Self {
        match self {
            SortKey::Default => SortKey::Size,
            SortKey::Size => SortKey::Activity,
            SortKey::Activity => SortKey::Name,
            SortKey::Name => SortKey::Default,
        }
    }

    fn label(self) -> &'static str {
        match self {
            SortKey::Default => "relevance",
            SortKey::Size => "size ↓",
            SortKey::Activity => "idle longest ↓",
            SortKey::Name => "name ↑",
        }
    }
}

/// Which rows the table shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    /// Only what a prune would act on.
    Candidates,
    /// Anything holding reclaimable bytes, candidate or not — including the repositories
    /// still active, which is the list you want before deciding to wait.
    WithBloat,
    /// The rows that need a decision rather than a prune: a path that is gone, a config
    /// file that does not parse.
    Problems,
}

impl Filter {
    fn next(self) -> Self {
        match self {
            Filter::All => Filter::Candidates,
            Filter::Candidates => Filter::WithBloat,
            Filter::WithBloat => Filter::Problems,
            Filter::Problems => Filter::All,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Filter::All => "all",
            Filter::Candidates => "candidates",
            Filter::WithBloat => "has bloat",
            Filter::Problems => "problems",
        }
    }

    fn accepts(self, repo: &RepoStatusEntry) -> bool {
        match self {
            Filter::All => true,
            Filter::Candidates => matches!(repo.reason, SkipReason::Candidate),
            Filter::WithBloat => repo.reclaimable_bytes > 0,
            Filter::Problems => matches!(
                repo.reason,
                SkipReason::PathMissing | SkipReason::ConfigError(_) | SkipReason::UntrustedOwner
            ),
        }
    }
}

struct StatusApp<'a> {
    repos: &'a [RepoStatusEntry],
    /// Display name per index into `repos`, worked out once per load. A name reads the
    /// repository's `.devprune.json` and compares against every other path, which is far
    /// too much to repeat for every row on every redraw.
    names: Vec<String>,
    /// Indices into `repos`, filtered and sorted — the rows actually on screen.
    ///
    /// The table addresses this, everything else addresses `repos`. Keeping the two
    /// apart is what lets a filter hide a row without disturbing which repositories are
    /// checked for pruning, and what stops the confirmed selection from meaning
    /// something different depending on how the table happened to be sorted.
    view: Vec<usize>,
    table_state: TableState,
    /// Which rows are checked for prune (indexed to `repos`).
    selected: Vec<bool>,
    mode: ViewMode,
    sort: SortKey,
    filter: Filter,
    /// Case-insensitive substring matched against the path and the adapter names.
    search: String,
    /// True while keystrokes are going into `search` rather than being commands.
    searching: bool,
    /// If `Some`, the user confirmed and we return these indices.
    confirmed_indices: Option<Vec<usize>>,
    /// One line explaining the last refused keypress, shown in the prune-mode footer.
    notice: Option<String>,
    /// Set to true when the user toggles ignore config in .devprune.json or presence of ignore.devprune.json so caller can reload.
    pub should_reload: bool,
    /// On by default because the table only has room for one number per repository, and
    /// "why is this one so big" needs the breakdown. Tab hides it for anyone who wants the
    /// full-width table back.
    pub show_inspector: bool,
    /// How many scrollable columns are off the left edge.
    column_offset: usize,
    /// The furthest `column_offset` can go on the last frame drawn.
    max_column_offset: usize,
    /// The arrow keys scroll the inspector instead of the list. Entered with Tab, and only
    /// where there is something to scroll to, so Tab stays a plain show and hide on a
    /// terminal tall enough for everything.
    details_focused: bool,
    /// Rows the inspector is scrolled down, and how far it can go.
    details_scroll: u16,
    details_max_scroll: u16,
    /// Rows the inspector shows at once, which is what PageUp and PageDown move by.
    details_page: u16,
    /// The repository `details_scroll` belongs to.
    details_repo: Option<usize>,
    /// Whether the terminal can hold the table and the inspector together.
    inspector_fits: bool,
    /// Whether the last frame had room to draw the inspector. `show_inspector` is only
    /// the wish; on a small terminal nobody would see what the worker collected.
    inspector_drawn: bool,
    /// What the inspector shows beyond the status scan, per index into `repos`. Filled
    /// lazily by a worker thread, because a commit histogram and a walk of every bloat
    /// directory cost far too much to collect for eighty repositories up front.
    details: HashMap<usize, RepoDetail>,
    /// The repository whose details a worker is collecting now. One at a time: holding
    /// the arrow key down the list would otherwise start a disk walk per row passed.
    inflight: Option<usize>,
    detail_tx: mpsc::Sender<(usize, RepoDetail)>,
    detail_rx: mpsc::Receiver<(usize, RepoDetail)>,
    /// A pending `i`: the repository and whether the keypress would ignore it (`true`) or
    /// stop ignoring it. `i` changes what every later pass is allowed to delete, and it
    /// sits one key away from `j` and `k`, so it waits for a `y`.
    pending_ignore: Option<(usize, bool)>,
    /// Where the table and the inspector were drawn on the last frame, so a mouse event
    /// can be matched to the pane under the pointer. `None` for a pane that was not drawn.
    table_area: Option<Rect>,
    inspector_area: Option<Rect>,
    /// Times a pair of clicks into a double click, which terminals do not report.
    clicks: ClickTracker,
}

/// Why this repository cannot be checked for pruning, or `None` if it can be.
///
/// Selectable is deliberately wider than `SkipReason::Candidate`. An *active*
/// repository is one the engine would skip on the idle threshold alone, and the
/// dashboard's own executor already runs with `force: true` — so offering it here
/// promises nothing the prune cannot deliver. On a machine whose repositories are all
/// worked in daily, candidate-only selection left the mode with nothing to select at
/// all, which is indistinguishable from a dead feature.
///
/// Everything else stays refused because pruning it genuinely would not work:
/// verification still applies to every row this function accepts.
fn refusal(repo: &RepoStatusEntry) -> Option<String> {
    match &repo.reason {
        SkipReason::Candidate | SkipReason::Active if repo.reclaimable_bytes > 0 => None,
        SkipReason::Candidate | SkipReason::Active | SkipReason::NoBloat => {
            Some("nothing to reclaim here".to_string())
        }
        SkipReason::Ignored => Some("ignored — press [i] to un-ignore it".to_string()),
        SkipReason::PathMissing => {
            Some("path is missing — `devp unlink --missing` clears it".to_string())
        }
        SkipReason::ConfigError(e) => Some(format!("config error: {e}")),
        SkipReason::UntrustedOwner => {
            Some("Git refuses this folder's owner. Run `devp trust --fix-ownership`.".to_string())
        }
    }
}

impl<'a> StatusApp<'a> {
    fn new(repos: &'a [RepoStatusEntry]) -> Self {
        let selected = vec![false; repos.len()];
        let mut table_state = TableState::default();
        table_state.select(Some(0));
        let (detail_tx, detail_rx) = mpsc::channel();
        let all_paths: Vec<_> = repos.iter().map(|r| r.path.clone()).collect();
        let names = repos
            .iter()
            .map(|r| crate::engine::compute_display_name(&r.path, &all_paths))
            .collect();
        let mut app = Self {
            repos,
            names,
            view: Vec::new(),
            table_state,
            selected,
            mode: ViewMode::Browse,
            sort: SortKey::Default,
            filter: Filter::All,
            search: String::new(),
            searching: false,
            confirmed_indices: None,
            notice: None,
            should_reload: false,
            show_inspector: true,
            column_offset: 0,
            max_column_offset: 0,
            details_focused: false,
            details_scroll: 0,
            details_max_scroll: 0,
            details_page: 0,
            details_repo: None,
            inspector_fits: false,
            inspector_drawn: false,
            details: HashMap::new(),
            inflight: None,
            detail_tx,
            detail_rx,
            pending_ignore: None,
            table_area: None,
            inspector_area: None,
            clicks: ClickTracker::default(),
        };
        app.rebuild_view();
        app
    }

    /// Recompute the visible rows after a change to the sort, the filter or the query.
    ///
    /// Keeps the cursor on the same *repository* rather than the same row number. A
    /// filter that removes four rows above the cursor would otherwise slide the
    /// selection onto a different repository under the user's hands — and `i` and the
    /// prune toggle both act on whatever is selected.
    fn rebuild_view(&mut self) {
        let anchor = self.cursor_repo();
        let needle = self.search.to_lowercase();

        let mut view: Vec<usize> = (0..self.repos.len())
            .filter(|&i| {
                let repo = &self.repos[i];
                if !self.filter.accepts(repo) {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                // Adapters as well as the path, so `/uv` finds every Python project
                // without anyone having to remember where they live.
                repo.path.to_string_lossy().to_lowercase().contains(&needle)
                    || repo
                        .adapters
                        .iter()
                        .any(|a| a.to_lowercase().contains(&needle))
            })
            .collect();

        match self.sort {
            // Already in this order: `get_full_status` sorted the slice before it got
            // here, and `view` was built by walking it forwards.
            SortKey::Default => {}
            SortKey::Size => view.sort_by(|&a, &b| {
                self.repos[b]
                    .reclaimable_bytes
                    .cmp(&self.repos[a].reclaimable_bytes)
                    .then_with(|| self.repos[a].path.cmp(&self.repos[b].path))
            }),
            // `None` is a repository whose activity could not be read at all, which is
            // not evidence of being idle — so it sorts last rather than first.
            SortKey::Activity => view.sort_by(|&a, &b| {
                let key = |i: usize| {
                    self.repos[i]
                        .last_activity
                        .map(|t| (0, t))
                        .unwrap_or((1, chrono::DateTime::<chrono::Utc>::MIN_UTC))
                };
                key(a)
                    .cmp(&key(b))
                    .then_with(|| self.repos[a].path.cmp(&self.repos[b].path))
            }),
            SortKey::Name => view.sort_by(|&a, &b| self.repos[a].path.cmp(&self.repos[b].path)),
        }

        self.view = view;
        let row = anchor
            .and_then(|repo_idx| self.view.iter().position(|&i| i == repo_idx))
            .unwrap_or(0);
        // `then`, not `then_some`: the argument to `then_some` is evaluated whether the
        // condition holds or not, and on an empty view that subtraction underflows.
        self.table_state
            .select((!self.view.is_empty()).then(|| row.min(self.view.len() - 1)));
    }

    /// Index into `repos` of the highlighted row, or `None` when the view is empty.
    fn cursor_repo(&self) -> Option<usize> {
        self.view.get(self.table_state.selected()?).copied()
    }

    fn move_up(&mut self) {
        let i = match self.table_state.selected() {
            Some(i) => {
                if i == 0 {
                    self.view.len().saturating_sub(1)
                } else {
                    i - 1
                }
            }
            None => 0,
        };
        self.table_state.select(Some(i));
    }

    fn move_down(&mut self) {
        let i = match self.table_state.selected() {
            Some(i) => {
                if i >= self.view.len().saturating_sub(1) {
                    0
                } else {
                    i + 1
                }
            }
            None => 0,
        };
        self.table_state.select(Some(i));
    }

    fn toggle_current(&mut self) {
        let Some(i) = self.cursor_repo() else {
            return;
        };
        match refusal(&self.repos[i]) {
            // Silently refusing every keypress is what made this mode look broken: a
            // machine whose repositories are all worked-in daily has no candidates, so
            // Space did nothing on every row and there was no way to find out why.
            Some(why) => self.notice = Some(why),
            None => {
                self.selected[i] = !self.selected[i];
                self.notice = None;
            }
        }
    }

    /// Check, or uncheck, every candidate currently on screen.
    ///
    /// Deliberately scoped to the view: with a filter or a search active, "all" has to
    /// mean the rows the user can see. Selecting thirty repositories they filtered out
    /// on a keypress labelled *Toggle All* is how a prune becomes a surprise.
    ///
    /// Candidates only, even though Space can now check an active repository too.
    /// Enter prunes immediately — there is no second confirmation — so one stray `a`
    /// must never arm every repository that merely has something to reclaim, including
    /// the one the user is working in right now. Actives are opted into a row at a time.
    fn toggle_all_candidates(&mut self) {
        let visible: Vec<usize> = self
            .view
            .iter()
            .copied()
            .filter(|&i| matches!(self.repos[i].reason, SkipReason::Candidate))
            .collect();
        let any_selected = visible.iter().any(|&i| self.selected[i]);
        self.notice = None;
        for i in visible {
            self.selected[i] = !any_selected;
        }
    }

    fn confirm_prune(&mut self) {
        let indices: Vec<usize> = self
            .selected
            .iter()
            .enumerate()
            .filter(|&(_, s)| *s)
            .map(|(i, _)| i)
            .collect();
        self.confirmed_indices = Some(indices);
    }

    fn selected_bytes(&self) -> u64 {
        self.repos
            .iter()
            .enumerate()
            .filter(|(i, _)| self.selected[*i])
            .map(|(_, r)| r.reclaimable_bytes)
            .sum()
    }

    fn selected_count(&self) -> usize {
        self.selected.iter().filter(|&&s| s).count()
    }

    fn candidate_count(&self) -> usize {
        self.repos
            .iter()
            .filter(|r| matches!(r.reason, SkipReason::Candidate))
            .count()
    }

    /// How many rows Space would accept — the honest denominator for the footer.
    fn selectable_count(&self) -> usize {
        self.repos.iter().filter(|r| refusal(r).is_none()).count()
    }

    /// What Tab does next, which depends on what is on screen: show the details, move into
    /// them if they do not all fit, or put them away.
    fn press_tab(&mut self) {
        if self.details_focused {
            self.details_focused = false;
            if self.inspector_fits {
                self.show_inspector = false;
            }
        } else if !self.inspector_fits {
            // No room beside or below the table, so the details take its place.
            self.details_focused = true;
        } else if !self.show_inspector {
            self.show_inspector = true;
        } else if self.details_max_scroll > 0 {
            self.details_focused = true;
        } else {
            self.show_inspector = false;
        }
    }

    /// A key pressed while the arrows belong to the details.
    fn scroll_details(&mut self, key: KeyCode) {
        let page = self.details_page.max(1);
        let to = match key {
            KeyCode::Up | KeyCode::Char('k') => self.details_scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.details_scroll.saturating_add(1),
            KeyCode::PageUp => self.details_scroll.saturating_sub(page),
            KeyCode::PageDown => self.details_scroll.saturating_add(page),
            KeyCode::Home | KeyCode::Char('g') => 0,
            KeyCode::End | KeyCode::Char('G') => self.details_max_scroll,
            _ => return,
        };
        self.details_scroll = to.min(self.details_max_scroll);
    }

    /// Store whatever the worker finished, and start one for the highlighted repository
    /// if nothing is running and its details are not known yet. Called once per loop
    /// turn, so the inspector fills in on the next redraw without blocking a keypress.
    fn pump_details(&mut self) {
        while let Ok((idx, detail)) = self.detail_rx.try_recv() {
            self.details.insert(idx, detail);
            if self.inflight == Some(idx) {
                self.inflight = None;
            }
        }
        if !self.inspector_drawn || self.inflight.is_some() {
            return;
        }
        let Some(idx) = self.cursor_repo() else {
            return;
        };
        let repo = &self.repos[idx];
        if self.details.contains_key(&idx) || !inspect::is_readable(repo) {
            return;
        }
        let repo = repo.clone();
        let tx = self.detail_tx.clone();
        self.inflight = Some(idx);
        std::thread::spawn(move || {
            let detail = inspect::detail(&repo);
            // The receiver is gone once the user quits or the view reloads; the
            // answer is simply no longer wanted.
            let _ = tx.send((idx, detail));
        });
    }
}

/// One character per bucket, scaled to the busiest one. An empty week is a dot rather
/// than the lowest bar, so a quiet week cannot be mistaken for a week with one commit.
fn sparkline(counts: &[u32]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let max = counts.iter().copied().max().unwrap_or(0);
    counts
        .iter()
        .map(|&c| {
            if c == 0 {
                '·'
            } else {
                let step = ((c as u64 * (BARS.len() as u64 - 1)) / max as u64) as usize;
                BARS[step]
            }
        })
        .collect()
}

/// Split the reclaimable total into what a prune would free *now* and everything.
///
/// Two very different numbers that were being shown as one. The grand total counts the
/// dependency directories in every registered repository, including the ones worked in
/// this morning — a figure nothing is going to act on. What people are reading the
/// dashboard for is the other one: the repositories that have gone idle long enough to
/// be candidates, whose bytes `devp run` would reclaim on its next pass.
///
/// Always over the whole registry, never over the filtered view. A header that shrank
/// when a filter was applied would make the machine look tidier than it is.
fn reclaimable_split(repos: &[RepoStatusEntry]) -> (u64, u64) {
    let ready = repos
        .iter()
        .filter(|r| matches!(r.reason, SkipReason::Candidate))
        .map(|r| r.reclaimable_bytes)
        .sum();
    let total = repos.iter().map(|r| r.reclaimable_bytes).sum();
    (ready, total)
}

/// Total bytes and repository count per tool name (graphify, understand-anything),
/// across every repository passed in, in the order the tools were first seen. Report-
/// only figures: never added to [`reclaimable_split`], never a prune candidate.
fn tools_summary(repos: &[RepoStatusEntry]) -> Vec<(&'static str, u64, usize)> {
    let mut totals: Vec<(&'static str, u64, usize)> = Vec::new();
    for repo in repos {
        for tool in &repo.tools {
            match totals.iter_mut().find(|(name, _, _)| *name == tool.name) {
                Some((_, bytes, count)) => {
                    *bytes += tool.size_bytes;
                    *count += 1;
                }
                None => totals.push((tool.name, tool.size_bytes, 1)),
            }
        }
    }
    totals
}

/// Render the full interactive status view.
///
/// Returns `Some` with the selected repositories' paths if the user confirmed a
/// prune, or `None` if they just quit. Paths, not indices: every `i` toggle
/// reloads the list, and an ignored repository entering or leaving it renumbers
/// everything — indices handed to the caller would address the list it loaded
/// before any of that happened.
///
/// Re-runs automatically when the user toggles ignore config in `devprune.json` so the
/// status reflects the change immediately.
///
/// `scanned` is the scan the caller has already done and shown progress for. `rescan` is
/// only for the reload after a toggle, and has to show its own progress: a scan takes
/// tens of seconds on a large registry, and the first version of this ran a second one
/// behind a blank screen before the dashboard appeared.
pub fn render_status_tui(
    scanned: &[RepoStatusEntry],
    rescan: &dyn Fn() -> Vec<RepoStatusEntry>,
) -> Result<Option<Vec<PathBuf>>> {
    let mut reloaded: Option<Vec<RepoStatusEntry>> = None;
    loop {
        let repos = reloaded.as_deref().unwrap_or(scanned);

        if repos.is_empty() {
            return Ok(None);
        }

        let mut app = StatusApp::new(repos);
        {
            // Scoped so the terminal is restored before anything below prints, and on
            // every exit path from the loop — return, error, or panic.
            let mut tui = Tui::new_with_mouse()?;
            tui.drain_stale_input(Duration::from_millis(100));
            run_status_loop(&mut tui.terminal, &mut app)?;
        }

        if app.should_reload {
            // User toggled ignore — reload and re-render
            drop(app);
            reloaded = Some(rescan());
            continue;
        }

        // Resolved against `repos` — the list this iteration actually displayed —
        // while it is still in scope, so a reload can never desynchronise them.
        return Ok(app
            .confirmed_indices
            .map(|indices| indices.into_iter().map(|i| repos[i].path.clone()).collect()));
    }
}

fn run_status_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut StatusApp,
) -> Result<()> {
    loop {
        app.pump_details();
        let linked = crate::links::stdout_draws_links();
        terminal.draw(|frame| {
            render_ui(frame, app);
            if linked {
                crate::links::link_credit_cells(frame.buffer_mut());
            }
        })?;

        if event::poll(Duration::from_millis(100))?
            && let Some(key) = crate::tui::read_key(|ev| app.handle_mouse(ev, Instant::now()))?
        {
            if key.kind == KeyEventKind::Release {
                continue;
            }
            // Raw mode delivers Ctrl-C as a key event rather than a signal, so
            // without this the one key everybody reaches for to escape does nothing.
            if key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
            {
                return Ok(());
            }
            // Only `y` or Enter confirms. Every other key cancels, so a stray keypress can
            // never be the one that changes what a pass may delete.
            if let Some((idx, would_ignore)) = app.pending_ignore.take() {
                if matches!(
                    key.code,
                    KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter
                ) {
                    apply_ignore_toggle(&app.repos[idx], would_ignore)?;
                    app.should_reload = true;
                    return Ok(());
                }
                continue;
            }
            // While the query line is open every printable key is text, not a command.
            // Checked before the command table below, because otherwise typing `q` in a
            // search would quit and typing `p` would arm a prune.
            if app.searching {
                match key.code {
                    KeyCode::Char(c) => {
                        app.search.push(c);
                        app.rebuild_view();
                    }
                    KeyCode::Backspace => {
                        app.search.pop();
                        app.rebuild_view();
                    }
                    // Enter keeps the filter and hands the keyboard back; Esc abandons
                    // it. A query you cannot undo in one key is a query people restart
                    // the whole command to escape.
                    KeyCode::Enter => app.searching = false,
                    KeyCode::Esc => {
                        app.searching = false;
                        app.search.clear();
                        app.rebuild_view();
                    }
                    _ => {}
                }
                continue;
            }
            // A notice answers the key before it, so the next key retires it.
            app.notice = None;
            if app.details_focused {
                match key.code {
                    KeyCode::Tab => app.press_tab(),
                    KeyCode::Esc => app.details_focused = false,
                    KeyCode::Char('q') => return Ok(()),
                    code => app.scroll_details(code),
                }
                continue;
            }
            match key.code {
                KeyCode::Left => app.column_offset = app.column_offset.saturating_sub(1),
                KeyCode::Right => {
                    app.column_offset = (app.column_offset + 1).min(app.max_column_offset);
                }
                KeyCode::Up | KeyCode::Char('k') => app.move_up(),
                KeyCode::Down | KeyCode::Char('j') => app.move_down(),
                KeyCode::Home | KeyCode::Char('g') => app.table_state.select(Some(0)),
                KeyCode::End | KeyCode::Char('G') => {
                    app.table_state
                        .select(Some(app.view.len().saturating_sub(1)));
                }
                KeyCode::PageUp => {
                    let i = app.table_state.selected().unwrap_or(0).saturating_sub(10);
                    app.table_state.select(Some(i));
                }
                KeyCode::PageDown => {
                    let i = (app.table_state.selected().unwrap_or(0) + 10)
                        .min(app.view.len().saturating_sub(1));
                    app.table_state.select(Some(i));
                }
                KeyCode::Char('s') | KeyCode::Char('S') => {
                    app.sort = app.sort.next();
                    app.rebuild_view();
                }
                KeyCode::Char('f') | KeyCode::Char('F') => {
                    app.filter = app.filter.next();
                    app.rebuild_view();
                }
                KeyCode::Char('/') => app.searching = true,
                KeyCode::Char(' ') => {
                    if matches!(app.mode, ViewMode::PruneSelect) {
                        app.toggle_current();
                    }
                }
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    if matches!(app.mode, ViewMode::PruneSelect) {
                        app.toggle_all_candidates();
                    }
                }
                KeyCode::Char('p') | KeyCode::Char('P') => {
                    app.mode = ViewMode::PruneSelect;
                    // Auto-select the candidates on screen — not every candidate in the
                    // registry. Someone who filtered or searched their way down to four
                    // repositories asked for those four.
                    //
                    // Candidates only: an active repository is selectable but never
                    // pre-checked, because entering a mode must not arm a repository
                    // the user is still working in.
                    let mut armed = 0;
                    for i in app.view.clone() {
                        if matches!(app.repos[i].reason, SkipReason::Candidate) {
                            app.selected[i] = true;
                            armed += 1;
                        }
                    }
                    // Arming nothing used to be silent, and looked exactly like a mode
                    // that had failed to open. Say which it is.
                    app.notice = (armed == 0).then(|| {
                        if app.view.iter().any(|&i| refusal(&app.repos[i]).is_none()) {
                            "No repository is past the idle threshold — press [Space] \
                             to select one you are still working in."
                                .to_string()
                        } else {
                            "Nothing here can be pruned — press [f] to widen the filter."
                                .to_string()
                        }
                    });
                }
                KeyCode::Char('i') | KeyCode::Char('I') => {
                    // Asks first; the write happens on `y`, in the branch above.
                    if let Some(idx) = app.cursor_repo() {
                        match ignore_toggle_for(&app.repos[idx])? {
                            Some(would_ignore) => app.pending_ignore = Some((idx, would_ignore)),
                            None => app.notice = Some(why_ignore_is_fixed(&app.repos[idx])),
                        }
                    }
                }
                KeyCode::Enter => {
                    if matches!(app.mode, ViewMode::PruneSelect) && app.selected_count() > 0 {
                        app.confirm_prune();
                        return Ok(());
                    }
                }
                KeyCode::Esc => {
                    if matches!(app.mode, ViewMode::PruneSelect) {
                        // Exit prune-select mode, go back to browse
                        app.mode = ViewMode::Browse;
                        app.selected.fill(false);
                        app.notice = None;
                    } else {
                        return Ok(());
                    }
                }
                KeyCode::Tab => app.press_tab(),
                KeyCode::Char('q') => return Ok(()),
                _ => {}
            }
        }
    }
}

/// What `i` would do to `repo`: `Some(true)` to ignore it, `Some(false)` to stop ignoring
/// it, or `None` when the key has nothing it can honestly change.
fn ignore_toggle_for(repo: &RepoStatusEntry) -> Result<Option<bool>> {
    // A missing repository has no directory to write the config into; propagating that
    // write error would tear the whole TUI down over a row that says "Path Missing"
    // right on it.
    if matches!(repo.reason, SkipReason::PathMissing) {
        return Ok(None);
    }
    let (layers, per_repo) = load_personal_config(repo)?;
    // A committed `project.devprune.json` that names `ignore` wins over anything this key
    // could write, so writing it anyway would leave a personal file disagreeing with the
    // row it did not change. The help pane says which file to edit instead.
    if layers.source_of("ignore") == crate::config::ConfigSource::Project {
        return Ok(None);
    }
    // The legacy marker file still counts as "ignored". Reading only the config key made
    // `i` on such a row write `ignore: true` and delete the marker, leaving it ignored.
    let legacy = repo.path.join(crate::constants::DEVPRUNE_IGNORE_FILE);
    Ok(Some(!(per_repo.ignore || legacy.exists())))
}

/// Why `i` did nothing on a row [`ignore_toggle_for`] has no answer for.
fn why_ignore_is_fixed(repo: &RepoStatusEntry) -> String {
    if matches!(repo.reason, SkipReason::PathMissing) {
        "That folder is gone, so there is nothing to write the setting into.".to_string()
    } else {
        "Ignore is set by the committed project.devprune.json. Edit that file to change it."
            .to_string()
    }
}

/// Write the answer to a confirmed `i`.
fn apply_ignore_toggle(repo: &RepoStatusEntry, ignore: bool) -> Result<()> {
    let (_, mut per_repo) = load_personal_config(repo)?;
    per_repo.ignore = ignore;
    // Both writes are propagated rather than swallowed. A silent failure here redraws the
    // table unchanged, which reads as a dead key; worse, a repository the user just
    // un-ignored would still be pruned on the next pass.
    per_repo.save_to_repo(&repo.path).with_context(|| {
        format!(
            "Could not write the config for {}",
            crate::output::clean_path(&repo.path)
        )
    })?;
    // The marker goes either way, so the config key is the one place the answer lives.
    let legacy_ignore = repo.path.join(crate::constants::DEVPRUNE_IGNORE_FILE);
    if legacy_ignore.exists() {
        std::fs::remove_file(&legacy_ignore).with_context(|| {
            format!(
                "Could not remove {}",
                crate::output::clean_path(&legacy_ignore)
            )
        })?;
    }
    Ok(())
}

/// The repository's config layers and its personal layer, defaults when it has none.
///
/// Refuses a config that does not parse. Starting from the defaults would write a fresh
/// file over the broken one, discarding every other override it held, and the dashboard
/// already shows such a repository as `config_error`.
fn load_personal_config(
    repo: &RepoStatusEntry,
) -> Result<(
    crate::config::RepoConfigLayers,
    crate::config::PerRepoConfig,
)> {
    let layers = crate::config::RepoConfigLayers::load(&repo.path)
        .map_err(|e| anyhow::anyhow!(e))
        .with_context(|| {
            format!(
                "Could not toggle ignore for {}",
                crate::output::clean_path(&repo.path)
            )
        })?;
    let per_repo = layers.personal_config().cloned().unwrap_or_default();
    Ok((layers, per_repo))
}

/// Three tiers, not six colours: green is actionable, red and yellow are broken, and
/// everything that is merely normal is the terminal's own colour or grey. A distinct hue
/// per variant looks like a legend the reader has to learn, and it spends the loud
/// colours on rows that need nothing.
fn reason_color(reason: &SkipReason) -> Color {
    match reason {
        SkipReason::Candidate => Color::Green,
        SkipReason::Active => Color::Reset,
        SkipReason::Ignored | SkipReason::NoBloat => Color::DarkGray,
        SkipReason::PathMissing => Color::Red,
        // Actionable rather than broken: the repo is fine, its config file is not.
        SkipReason::ConfigError(_) | SkipReason::UntrustedOwner => Color::Yellow,
    }
}

fn render_ui(frame: &mut Frame, app: &mut StatusApp) {
    let is_prune_mode = matches!(app.mode, ViewMode::PruneSelect);

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // header
            Constraint::Min(5),    // table
            // Five content lines plus the border: the sort/filter/search line, the
            // keybindings, the mode-specific line, and the credit line.
            Constraint::Length(7), // footer
        ])
        .split(frame.area());

    // ── Header ───────────────────────────────────────────────────────────────
    let mode_label = if is_prune_mode {
        Span::styled(
            " PRUNE-SELECT MODE ",
            Style::default()
                .bg(Color::Yellow)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            " BROWSE MODE ",
            Style::default()
                .bg(Color::Cyan)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        )
    };

    let (ready, total) = reclaimable_split(app.repos);
    let tools = tools_summary(app.repos);
    let mut header_spans = vec![
        Span::styled(
            " dev-prune ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        mode_label,
        Span::styled(
            format!(
                "  {}  |  {} candidates  |  ",
                // "showing 4 of 80" only when they differ — on an unfiltered view the
                // qualifier is noise, and it is the filtered view that needs to say
                // plainly that the numbers beside it are not the whole machine.
                if app.view.len() == app.repos.len() {
                    format!("{} repos", app.repos.len())
                } else {
                    format!("showing {} of {} repos", app.view.len(), app.repos.len())
                },
                app.candidate_count(),
            ),
            Style::default().fg(Color::DarkGray),
        ),
        // The actionable figure, and the only coloured one in the header: this is what
        // pressing `p` right now would free.
        Span::styled(
            format!("{} ready now", format_bytes(ready)),
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  |  {} reclaimable in all", format_bytes(total)),
            Style::default().fg(Color::DarkGray),
        ),
    ];
    // Report-only: never folded into `ready`/`total` above, and omitted entirely when
    // no repository has a graphify or understand-anything output directory.
    if !tools.is_empty() {
        let summary = tools
            .iter()
            .map(|(name, bytes, count)| {
                format!(
                    "{} {} in {} repo{}",
                    name,
                    format_bytes(*bytes),
                    count,
                    if *count == 1 { "" } else { "s" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        header_spans.push(Span::styled(
            format!("  |  Tools: {summary}"),
            Style::default().fg(Color::DarkGray),
        ));
    }
    let header_line = Line::from(header_spans);

    let header_widget =
        Paragraph::new(header_line).block(Block::default().borders(Borders::ALL).border_style(
            Style::default().fg(if is_prune_mode {
                Color::Yellow
            } else {
                Color::Cyan
            }),
        ));
    frame.render_widget(header_widget, outer[0]);

    // ── Table and inspector ──────────────────────────────────────────────────
    // Beside the table when there is room for both, below it on a narrow but tall
    // terminal, and in its place, on Tab, when neither fits.
    let body = outer[1];
    let beside = frame.area().width >= 110;
    app.inspector_fits = beside || body.height >= 24;
    let (table_area, inspector_area) = if !app.inspector_fits {
        if app.details_focused {
            (None, Some(body))
        } else {
            (Some(body), None)
        }
    } else if !app.show_inspector {
        (Some(body), None)
    } else {
        let (direction, table_share) = if beside {
            (Direction::Horizontal, 60)
        } else {
            (Direction::Vertical, 55)
        };
        let split = Layout::default()
            .direction(direction)
            .constraints([
                Constraint::Percentage(table_share),
                Constraint::Percentage(100 - table_share),
            ])
            .split(body);
        (Some(split[0]), Some(split[1]))
    };
    app.inspector_drawn = inspector_area.is_some();
    app.table_area = table_area;
    app.inspector_area = inspector_area;

    if let Some(area) = table_area {
        render_table(frame, area, app);
    }
    if let Some(area) = inspector_area {
        render_inspector(frame, area, app);
    } else {
        app.details_focused = false;
    }

    // ── Footer ───────────────────────────────────────────────────────────────
    // Every key that does something right now, in plain words, in a width that fits a
    // 100 column terminal.
    let key = |k: &'static str| {
        Span::styled(
            k,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    };
    let hints = |pairs: &[(&'static str, &'static str)]| {
        Line::from(
            pairs
                .iter()
                .flat_map(|&(k, what)| [key(k), Span::raw(format!(" {what}  "))])
                .collect::<Vec<_>>(),
        )
    };
    let notice = app
        .notice
        .as_ref()
        .map(|msg| Line::styled(format!("⚠ {msg}"), Style::default().fg(Color::Yellow)));
    let mut footer_lines = if app.details_focused {
        vec![
            Line::styled(
                "Reading the details. The list stays where it was.",
                Style::default().fg(Color::DarkGray),
            ),
            hints(&[
                ("[↑↓ j k]", "Scroll details"),
                ("[PgUp PgDn]", "Page"),
                ("[Home End g G]", "Top/bottom"),
            ]),
            hints(&[("[Tab Esc]", "Back to the list"), ("[q Ctrl-C]", "Quit")]),
        ]
    } else {
        let navigate = hints(&[
            ("[↑↓ j k]", "Move"),
            ("[←→]", "More columns"),
            ("[PgUp PgDn]", "Page"),
            ("[Home End g G]", "Top/bottom"),
        ]);
        if is_prune_mode {
            vec![
                notice.unwrap_or_else(|| {
                    Line::from(vec![
                        Span::styled("Selected: ", Style::default().fg(Color::DarkGray)),
                        // Bold carries the count; green carries the bytes, the same as it
                        // does in every other view.
                        Span::styled(
                            // "of N candidates" undercounted the moment Space started
                            // accepting active repositories, and on a machine with no
                            // idle repository at all it read "0 of 0" while rows were
                            // plainly selectable.
                            format!(
                                "{} of {} selectable  ",
                                app.selected_count(),
                                app.selectable_count()
                            ),
                            Style::default().add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("({})", format_bytes(app.selected_bytes())),
                            Style::default()
                                .fg(Color::Green)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ])
                }),
                navigate,
                hints(&[
                    ("[Space]", "Select"),
                    ("[a]", "All"),
                    ("[Enter]", "Prune"),
                    ("[Tab]", "Details"),
                    ("[i]", "Ignore"),
                    ("[Esc]", "Back"),
                    ("[q Ctrl-C]", "Quit"),
                ]),
            ]
        } else {
            vec![
                notice.unwrap_or_else(|| {
                    Line::from(vec![
                        Span::styled("Legend: ", Style::default().fg(Color::DarkGray)),
                        Span::styled("■ Candidate", Style::default().fg(Color::Green)),
                        Span::raw("  "),
                        Span::styled("■ Active", Style::default().fg(Color::Reset)),
                        Span::raw("  "),
                        // One swatch, because these two share a colour: neither needs
                        // anything from you.
                        Span::styled("■ Ignored / No Bloat", Style::default().fg(Color::DarkGray)),
                        Span::raw("  "),
                        Span::styled("■ Path Missing", Style::default().fg(Color::Red)),
                    ])
                }),
                navigate,
                hints(&[
                    ("[p]", "Choose to prune"),
                    ("[Tab]", "Details"),
                    ("[i]", "Ignore/un-ignore"),
                    ("[q Esc Ctrl-C]", "Quit"),
                ]),
            ]
        }
    };

    // The state of the view, on both footers. Without it a filtered or searched table is
    // indistinguishable from a machine that simply has fewer repositories on it — and
    // the count in the header would then read as a fact about the machine.
    let mut state_line = vec![
        Span::styled(
            "[s]",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" Sort: "),
        Span::styled(app.sort.label(), Style::default().fg(Color::Green)),
        Span::raw("   "),
        Span::styled(
            "[f]",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" Filter: "),
        Span::styled(app.filter.label(), Style::default().fg(Color::Green)),
        Span::raw("   "),
        Span::styled(
            "[/]",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" Search: "),
    ];
    if app.searching {
        // A block for the caret, because raw mode gives the terminal's own cursor
        // nowhere useful to sit — the table has it.
        state_line.push(Span::styled(
            format!("{}█", app.search),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
        state_line.push(Span::styled(
            "  (Enter to keep, Esc to clear)",
            Style::default().fg(Color::DarkGray),
        ));
    } else if app.search.is_empty() {
        state_line.push(Span::styled("—", Style::default().fg(Color::DarkGray)));
    } else {
        state_line.push(Span::styled(
            app.search.clone(),
            Style::default().fg(Color::Yellow),
        ));
    }
    if app.view.is_empty() {
        // The one state where the table itself says nothing at all. Silence here reads
        // as a crash, so the footer has to explain what hid the rows.
        state_line.push(Span::styled(
            "   no repositories match",
            Style::default().fg(Color::Red),
        ));
    }
    // Not while the details have the keyboard: these three keys do nothing then.
    if !app.details_focused {
        footer_lines.push(Line::from(state_line));
    }

    // The credit, on both footers, in the dimmest colour the theme has. It is one
    // constant and one push — a fork that does not want it deletes these two lines and
    // nothing else in the binary cares.
    footer_lines.push(Line::from(Span::styled(
        constants::ATTRIBUTION_LINE,
        Style::default().fg(Color::DarkGray),
    )));

    let footer =
        Paragraph::new(footer_lines).block(Block::default().borders(Borders::ALL).border_style(
            Style::default().fg(if is_prune_mode {
                Color::Yellow
            } else {
                Color::Green
            }),
        ));
    frame.render_widget(footer, outer[2]);

    if let Some((idx, would_ignore)) = app.pending_ignore {
        let repo = &app.repos[idx];
        let name = &app.names[idx];
        let (title, question) = if would_ignore {
            (
                " Ignore repository ",
                format!("Ignore {name}? dev-prune leaves it alone until you un-ignore it."),
            )
        } else {
            (
                " Stop ignoring ",
                format!(
                    "Stop ignoring {name}? It can be pruned again once it has been idle {} days.",
                    repo.idle_days
                ),
            )
        };
        let text = vec![
            Line::raw(question),
            Line::styled(
                "Saved as `ignore` in .devprune.json, which Git is told not to list.",
                Style::default().fg(Color::DarkGray),
            ),
            Line::raw(""),
            Line::from(vec![
                Span::styled(
                    "[y]",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(if would_ignore {
                    " Ignore  "
                } else {
                    " Stop ignoring  "
                }),
                Span::styled("[n/Esc]", Style::default().fg(Color::Cyan)),
                Span::raw(" Cancel"),
            ]),
        ];
        let area = centered(frame.area(), 74, 9);
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(text).wrap(Wrap { trim: false }).block(
                Block::default()
                    .title(title)
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Yellow)),
            ),
            area,
        );
    }
}

/// The list of repositories, with as many whole columns as `area` holds.
fn render_table(frame: &mut Frame, area: Rect, app: &mut StatusApp) {
    let is_prune_mode = matches!(app.mode, ViewMode::PruneSelect);
    let frame_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));
    let inner = frame_block.inner(area);

    let name_natural = app
        .names
        .iter()
        .map(|n| columns::width_of(n))
        .fold(columns::width_of("Repository"), u16::max);
    let plan = columns::plan(
        inner.width,
        name_natural,
        &columns::natural_widths(app.repos),
        app.column_offset,
    );
    app.max_column_offset = plan.max_offset;
    app.column_offset = plan.hidden_left;

    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut titles = vec![
        Cell::from(if is_prune_mode { "Sel" } else { "#" }).style(bold),
        Cell::from("Repository").style(bold),
    ];
    titles.extend(
        plan.columns
            .iter()
            .map(|(column, _)| Cell::from(column.title()).style(bold)),
    );
    let col_headers = Row::new(titles)
        .height(1)
        .bottom_margin(1)
        // The bar's background is a fixed dark navy, so the foreground must be fixed
        // too: on a light-theme terminal the default foreground is near-black and
        // vanishes into it.
        .style(Style::default().bg(Color::Rgb(20, 25, 40)).fg(Color::White));

    // Rows sitting on one of the fixed dark backgrounds (selection green, highlight
    // blue) need explicitly light text; everywhere else the terminal's own default
    // foreground is the only colour guaranteed readable on both light and dark themes.
    let highlighted_row = app.table_state.selected();

    let rows: Vec<Row> = app
        .view
        .iter()
        .enumerate()
        .map(|(row, &i)| {
            let repo = &app.repos[i];
            let is_selected = app.selected[i];

            let sel_cell = if is_prune_mode {
                if matches!(repo.reason, SkipReason::Candidate) {
                    if is_selected {
                        Cell::from("[x]").style(
                            Style::default()
                                .fg(Color::Green)
                                .add_modifier(Modifier::BOLD),
                        )
                    } else {
                        Cell::from("[ ]").style(Style::default().fg(Color::DarkGray))
                    }
                } else {
                    Cell::from(" - ").style(Style::default().fg(Color::DarkGray))
                }
            } else {
                Cell::from(format!("{}", row + 1)).style(Style::default().fg(Color::DarkGray))
            };

            // `row`, not `i`: the highlight is a position in the view, and comparing it to
            // a repository index lit the wrong row whenever a sort or filter was active.
            let on_dark_bg = is_selected || highlighted_row == Some(row);
            let path_style = if on_dark_bg {
                Style::default().fg(Color::White)
            } else {
                Style::default()
            };
            let date_color = if on_dark_bg {
                Color::Gray
            } else {
                Color::DarkGray
            };

            let mut cells = vec![
                sel_cell,
                Cell::from(columns::fit(&app.names[i], plan.name_width)).style(path_style),
            ];
            cells.extend(plan.columns.iter().map(|&(column, width)| {
                let style = match column {
                    Column::Status => Style::default().fg(reason_color(&repo.reason)),
                    Column::Adapters => Style::default(),
                    // Green means "you can have these bytes back" everywhere in this
                    // tool, so a dash must not borrow the same colour.
                    Column::Bloat if repo.reclaimable_bytes > 0 => {
                        Style::default().fg(Color::Green)
                    }
                    Column::Bloat => Style::default().fg(Color::DarkGray),
                    Column::LastActivity | Column::LastPruned => Style::default().fg(date_color),
                };
                Cell::from(columns::fit(&column.text(repo), width)).style(style)
            }));

            let row_style = if is_selected {
                Style::default().bg(Color::Rgb(20, 50, 30))
            } else {
                Style::default()
            };
            Row::new(cells).style(row_style)
        })
        .collect();

    let mut constraints = vec![
        Constraint::Length(columns::NUMBER_WIDTH),
        Constraint::Length(plan.name_width),
    ];
    constraints.extend(plan.columns.iter().map(|&(_, w)| Constraint::Length(w)));

    let table = Table::new(rows, constraints)
        .header(col_headers)
        .row_highlight_style(
            Style::default()
                .bg(Color::Rgb(30, 40, 70))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ")
        .highlight_spacing(HighlightSpacing::Always);

    // The real state, not a clone: ratatui stores the computed scroll offset back into
    // it, and rendering into a throwaway copy pins the viewport to the top, so the
    // moment the selection moved below the visible rows it simply left the screen.
    frame.render_stateful_widget(table, inner, &mut app.table_state);

    // The border goes on afterwards, because its titles say where the list ended up.
    let sideways = plan.hidden_left > 0 || plan.hidden_right > 0;
    let mut block = frame_block.title(" Registered Repositories ");
    if sideways {
        let mut hidden = Vec::new();
        if plan.hidden_left > 0 {
            hidden.push(format!("← {} more", plan.hidden_left));
        }
        if plan.hidden_right > 0 {
            hidden.push(format!("{} more →", plan.hidden_right));
        }
        block = block.title_top(
            Line::styled(
                format!(" {} columns ", hidden.join("  |  ")),
                Style::default().fg(Color::Cyan),
            )
            .right_aligned(),
        );
    }
    // The column titles and the blank line under them are not rows.
    let visible = usize::from(inner.height.saturating_sub(2));
    let total = app.view.len();
    let first = app.table_state.offset();
    let overflowing = total > visible && visible > 0;
    if overflowing {
        block = block.title_bottom(
            Line::styled(
                row_position(first, visible, total),
                Style::default().fg(Color::Cyan),
            )
            .right_aligned(),
        );
    }
    frame.render_widget(block, area);

    if overflowing {
        vertical_scrollbar(
            frame,
            Rect {
                x: area.x,
                y: inner.y + 2,
                width: area.width,
                height: inner.height - 2,
            },
            first,
            total - visible,
            visible,
        );
    }
    if sideways {
        // Left of the row counter, which shares the bottom border.
        let counter = if overflowing { 28 } else { 0 };
        let bar = Rect {
            x: area.x + 1,
            y: area.y,
            width: area.width.saturating_sub(2 + counter),
            height: area.height,
        };
        let mut state = ScrollbarState::new(plan.max_offset + 1)
            .position(plan.hidden_left)
            .viewport_content_length(plan.columns.len());
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::HorizontalBottom),
            bar,
            &mut state,
        );
    }
}

/// A `width` by `height` rectangle in the middle of `area`, shrunk to fit it.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

/// One `label: value` line of the inspector.
fn field(label: &str, value: String, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label}: "), Style::default().fg(Color::DarkGray)),
        Span::styled(value, Style::default().fg(color)),
    ])
}

/// The highlighted repository in full: what the table's one number per row is made of,
/// and the history that says whether the repository is abandoned or only quiet. Those
/// two questions decide whether to prune, and neither fits in a table column.
fn render_inspector(frame: &mut Frame, area: Rect, app: &mut StatusApp) {
    let highlighted_row = app.table_state.selected();
    let selected_repo = highlighted_row
        .and_then(|row| app.view.get(row))
        .map(|&idx| (idx, &app.repos[idx]));

    let Some((idx, repo)) = selected_repo else {
        app.details_max_scroll = 0;
        let empty = Paragraph::new("  No repository selected.").block(
            Block::default()
                .title(" Repository Inspector [Tab] ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray)),
        );
        frame.render_widget(empty, area);
        return;
    };
    // `None` until the worker reports back; a repository that cannot be read never gets
    // a worker at all.
    let detail = app.details.get(&idx);
    let pending = detail.is_none() && inspect::is_readable(repo);

    let mut lines = Vec::new();

    // ── Repository Header ──────────────────────────────────────────────
    lines.push(Line::from(vec![
        Span::styled(" Path: ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            crate::output::clean_path(&repo.path),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    if let Some(ref id) = repo.entry.identity {
        let short = if id.len() > 10 {
            &id[..10]
        } else {
            id.as_str()
        };
        lines.push(Line::from(vec![
            Span::styled(" Git Identity: ", Style::default().fg(Color::DarkGray)),
            Span::styled(short, Style::default().fg(Color::Cyan)),
        ]));
    }

    lines.push(Line::raw(""));

    // ── Status & Reason ────────────────────────────────────────────────
    let color = reason_color(&repo.reason);
    lines.push(Line::from(vec![
        Span::styled(" Status: ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            repo.reason.to_string(),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
    ]));
    if let Some(why) = inspect::why_not_a_candidate(repo) {
        lines.push(field("Why", why, Color::White));
    }

    lines.push(Line::from(vec![
        Span::styled(" Idle Threshold: ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            format!("{} days", repo.idle_days),
            Style::default().fg(Color::White),
        ),
    ]));

    let activity_str = repo
        .last_activity
        .map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "Never".to_string());
    lines.push(Line::from(vec![
        Span::styled(" Last Activity: ", Style::default().fg(Color::DarkGray)),
        Span::styled(activity_str, Style::default().fg(Color::White)),
    ]));

    let pruned_str = repo
        .entry
        .last_pruned_at
        .map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "Never".to_string());
    lines.push(Line::from(vec![
        Span::styled(" Last Pruned: ", Style::default().fg(Color::DarkGray)),
        Span::styled(pruned_str, Style::default().fg(Color::White)),
    ]));

    if repo.entry.total_freed_bytes > 0 {
        lines.push(Line::from(vec![
            Span::styled(" Lifetime Saved: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                format_bytes(repo.entry.total_freed_bytes),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
        ]));
    }

    lines.push(field(
        "Added",
        repo.entry.added_at.format("%Y-%m-%d").to_string(),
        Color::White,
    ));
    if let Some(drive) = inspect::volume_name(repo) {
        lines.push(field("Drive", drive, Color::White));
    }
    if let Some(since) = repo.entry.missing_since {
        lines.push(field(
            "Missing Since",
            since.format("%Y-%m-%d").to_string(),
            Color::Yellow,
        ));
    }
    if let Some(command) = inspect::restore_command(repo) {
        lines.push(field("Restore With", command, Color::Cyan));
    }

    // Last Activity is one date; this shows whether that date was the tail of steady work
    // or a single commit in an otherwise dead repository.
    let commits: Vec<Span> = match detail.map(|d| &d.weekly_commits) {
        Some(Some(weeks)) => vec![
            Span::styled(sparkline(weeks), Style::default().fg(Color::Cyan)),
            Span::styled(
                format!("  {} commits", weeks.iter().sum::<u32>()),
                Style::default().fg(Color::DarkGray),
            ),
        ],
        Some(None) => vec![Span::styled(
            "git would not read this history",
            Style::default().fg(Color::DarkGray),
        )],
        None if pending => vec![Span::styled(
            "reading git log…",
            Style::default().fg(Color::DarkGray),
        )],
        None => vec![Span::styled("—", Style::default().fg(Color::DarkGray))],
    };
    lines.push(Line::styled(
        format!(" Commits, last {HISTOGRAM_WEEKS} weeks:"),
        Style::default().fg(Color::DarkGray),
    ));
    let mut commit_line = vec![Span::raw("   ")];
    commit_line.extend(commits);
    lines.push(Line::from(commit_line));

    lines.push(Line::raw(""));

    // ── Detected Adapters ──────────────────────────────────────────────
    let adapters_str = if repo.adapters.is_empty() {
        "—".to_string()
    } else {
        repo.adapters.join(", ")
    };
    lines.push(Line::from(vec![
        Span::styled(" Adapters: ", Style::default().fg(Color::DarkGray)),
        Span::styled(adapters_str, Style::default().fg(Color::Yellow)),
    ]));
    for (adapter, files) in detail.map(|d| d.lockfiles.as_slice()).unwrap_or_default() {
        if !files.is_empty() {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("   {adapter} rebuilds from "),
                    Style::default().fg(Color::DarkGray),
                ),
                Span::styled(files.join(", "), Style::default().fg(Color::White)),
            ]));
        }
    }

    lines.push(Line::raw(""));

    // ── Bloat Breakdown ────────────────────────────────────────────────
    lines.push(Line::from(vec![Span::styled(
        " Bloat Breakdown: ",
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::UNDERLINED),
    )]));

    if repo.bloat_dirs.is_empty() {
        lines.push(Line::styled(
            "   (no bloat directories found)",
            Style::default().fg(Color::DarkGray),
        ));
    } else {
        for b in &repo.bloat_dirs {
            let shared_note = if b.shared_bytes > 0 {
                format!(" ({} store-shared)", format_bytes(b.shared_bytes))
            } else {
                String::new()
            };
            lines.push(Line::from(vec![
                Span::styled(
                    format!("   • {:<16} ", b.name),
                    Style::default().fg(Color::White),
                ),
                Span::styled(
                    format_bytes(b.size_bytes),
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(shared_note, Style::default().fg(Color::DarkGray)),
            ]));
        }

        // One directory's total says how much; this says which package is to blame,
        // which is what decides between pruning and fixing a dependency.
        lines.push(Line::styled(
            " Largest inside:",
            Style::default().fg(Color::DarkGray),
        ));
        match detail {
            Some(d) if !d.largest.is_empty() => {
                for (name, size) in &d.largest {
                    lines.push(Line::from(vec![
                        Span::raw(format!("   {name}  ")),
                        Span::styled(format_bytes(*size), Style::default().fg(Color::Green)),
                    ]));
                }
            }
            Some(_) => lines.push(Line::styled(
                "   (empty)",
                Style::default().fg(Color::DarkGray),
            )),
            None => lines.push(Line::styled(
                "   measuring…",
                Style::default().fg(Color::DarkGray),
            )),
        }
    }

    if !repo.tools.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![Span::styled(
            " Tool Footprints: ",
            Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::UNDERLINED),
        )]));
        for t in &repo.tools {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("   • {:<16} ", t.name),
                    Style::default().fg(Color::White),
                ),
                Span::styled(
                    format_bytes(t.size_bytes),
                    Style::default().fg(Color::Magenta),
                ),
            ]));
        }
    }

    // Wrapped, because below the table the inspector gets the terminal's full width but
    // beside it only 40%, and a long path or package name was simply cut off.
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });

    if app.details_repo != Some(idx) {
        app.details_repo = Some(idx);
        app.details_scroll = 0;
    }
    let bordered = Block::default().borders(Borders::ALL);
    let inner = bordered.inner(area);
    let total = wrapped_height(&paragraph, inner.width);
    app.details_page = inner.height;
    app.details_max_scroll = total.saturating_sub(inner.height);
    app.details_scroll = app.details_scroll.min(app.details_max_scroll);

    let more = app.details_max_scroll > 0;
    let title = if app.details_focused {
        " Details: ↑↓ scroll, Esc back "
    } else if more {
        " Repository Inspector: Tab to scroll "
    } else {
        " Repository Inspector [Tab] "
    };
    let mut block =
        bordered
            .title(title)
            .border_style(Style::default().fg(if app.details_focused {
                Color::Yellow
            } else {
                Color::Cyan
            }));
    if more {
        let place = if app.details_scroll == app.details_max_scroll {
            " (end) "
        } else {
            " more below ↓ "
        };
        block = block.title_bottom(Line::raw(place).right_aligned());
    }
    frame.render_widget(paragraph.scroll((app.details_scroll, 0)).block(block), area);
    if more {
        vertical_scrollbar(
            frame,
            area.inner(Margin {
                horizontal: 0,
                vertical: 1,
            }),
            usize::from(app.details_scroll),
            usize::from(app.details_max_scroll),
            usize::from(inner.height),
        );
    }
}

/// How many rows `paragraph` wraps to at `width`, found by drawing it off screen: ratatui
/// only offers the count behind an unstable feature.
fn wrapped_height(paragraph: &Paragraph, width: u16) -> u16 {
    // Far more than any one repository's details come to.
    const TALLEST: u16 = 400;
    let area = Rect::new(0, 0, width, TALLEST);
    let mut off_screen = ratatui::buffer::Buffer::empty(area);
    paragraph.render(area, &mut off_screen);
    (0..TALLEST)
        .rev()
        .find(|&y| (0..width).any(|x| off_screen[(x, y)].symbol() != " "))
        .map_or(0, |y| y + 1)
}

// ── Plain-text fallback ──────────────────────────────────────────────────────

/// Plain text fallback rendering for non-TUI environments.
pub fn render_status_plain(repos: &[RepoStatusEntry]) {
    use crate::output;
    use colored::Colorize;

    output::print_header("dev-prune status");
    // The repository column is padded in terminal columns, not `char`s: it is the only
    // column whose contents a user names, so it is the only one that can hold wide
    // characters. The rule spans the whole row — 3+35+22+12+12+13+13 plus six 2-space
    // gaps — which is 122, not the 118 it used to draw.
    println!(
        "\n  {:>3}  {}  {:<22}  {:<12}  {:<12}  {:<13}  {:<13}",
        "#",
        output::pad_display("Repository", 35),
        "Status / Reason",
        "Adapters",
        "Bloat",
        "Last Activity",
        "Last Pruned"
    );
    println!("  {}", "─".repeat(122));

    let all_paths: Vec<_> = repos.iter().map(|r| r.path.clone()).collect();
    for (i, repo) in repos.iter().enumerate() {
        let path_str = crate::engine::compute_display_name(&repo.path, &all_paths);
        let reason = repo.reason.to_string();
        let adapters = if repo.adapters.is_empty() {
            "—".to_string()
        } else {
            repo.adapters.join("+")
        };
        let bloat = if repo.reclaimable_bytes > 0 {
            format_bytes(repo.reclaimable_bytes)
        } else {
            "—".to_string()
        };
        let activity = repo
            .last_activity
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "—".to_string());
        let pruned = repo
            .entry
            .last_pruned_at
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "Never".to_string());

        // Padded *before* colouring: ANSI escapes count toward `{:<22}`-style format
        // widths, so colouring inside the format string would shear every column that
        // follows. `colored` emits nothing when stdout is a pipe, so the plain widths
        // survive redirection untouched.
        //
        // `Colorize::` spelled out, not `cell.green()`: this module imports
        // `ratatui::prelude::*`, which brings `ratatui::style::Stylize` into scope with a
        // `green()` of its own that takes `self` by value. It wins the method probe over
        // `colored`'s, which needs an autoref, so `cell.green()` silently built a ratatui
        // `Span` and `.to_string()` handed back the text with no escapes at all. This
        // table printed in plain white for every release up to 1.3.0 and nothing failed.
        // Three tiers, not six colours. Green marks the rows you can act on, red and
        // yellow the two that are actually broken, and everything that is merely normal
        // — in use, nothing to reclaim, deliberately ignored — is default or dim. A
        // colour per enum variant reads as decoration and leaves nothing louder to say
        // when a repository really is misconfigured.
        let reason_cell = format!("{reason:<22}");
        let reason_cell = match &repo.reason {
            SkipReason::Candidate => Colorize::green(reason_cell.as_str()).to_string(),
            SkipReason::Active => reason_cell,
            SkipReason::Ignored | SkipReason::NoBloat => {
                Colorize::dimmed(reason_cell.as_str()).to_string()
            }
            SkipReason::PathMissing => Colorize::red(reason_cell.as_str()).to_string(),
            SkipReason::ConfigError(_) | SkipReason::UntrustedOwner => {
                Colorize::yellow(reason_cell.as_str()).to_string()
            }
        };
        // Green, not bold green: this figure repeats on every row, and bolding all of
        // them means none of them stands out. The bold copy is the grand total below.
        let bloat_cell = if repo.reclaimable_bytes > 0 {
            Colorize::green(format!("{bloat:<12}").as_str()).to_string()
        } else {
            format!("{bloat:<12}")
        };
        println!(
            "  {:>3}  {}  {}  {:<12}  {}  {:<13}  {:<13}",
            i + 1,
            output::pad_display(&path_str, 35),
            reason_cell,
            adapters,
            bloat_cell,
            activity,
            pruned
        );
    }
    println!("  {}", "─".repeat(122));

    let (ready, total) = reclaimable_split(repos);
    let candidates = repos
        .iter()
        .filter(|r| matches!(r.reason, SkipReason::Candidate))
        .count();
    // The one bold figure on the screen — and it is the *actionable* one, not the grand
    // total. Each row's own bloat is plain green; bolding what a prune would free right
    // now is what makes it the line the eye lands on.
    output::print_info(&format!(
        "Total: {} repos  |  {} candidates  |  {} ready now  |  {} reclaimable in all",
        repos.len(),
        candidates,
        output::format_bytes_styled(ready),
        output::format_bytes(total)
    ));

    // Reclaimable is what a prune actually frees, which for pnpm and bun is less than
    // the folder's apparent size — the rest is hardlinked into the manager's store.
    // Said once here rather than per row so the table stays scannable.
    let shared: u64 = repos
        .iter()
        .flat_map(|r| &r.bloat_dirs)
        .map(|b| b.shared_bytes)
        .sum();
    if shared > 0 {
        output::print_info(&format!(
            "Excluded: {} hardlinked into package-manager stores (pnpm/bun) — deleting \
             node_modules does not free those bytes, the store keeps them.",
            format_bytes(shared)
        ));
    }

    // AI-assistant tool output (graphify, understand-anything) is never a prune
    // candidate: nothing here has a lockfile proving it can be rebuilt, so `devp run`
    // does not touch it. Reported once, in its own block, so its size is not a mystery.
    let all_paths: Vec<_> = repos.iter().map(|r| r.path.clone()).collect();
    let with_tools: Vec<_> = repos.iter().filter(|r| !r.tools.is_empty()).collect();
    if !with_tools.is_empty() {
        println!();
        output::print_info("Tools (report-only, never pruned):");
        for repo in with_tools {
            let path_str = crate::engine::compute_display_name(&repo.path, &all_paths);
            for tool in &repo.tools {
                println!(
                    "  {}  {:<20}  {}",
                    output::pad_display(&path_str, 35),
                    tool.name,
                    format_bytes(tool.size_bytes)
                );
            }
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use crate::engine::SkipReason;

    use super::*;
    use crate::engine::RepoStatusEntry;

    #[test]
    fn test_row_style_logic() {
        assert_eq!(reason_color(&SkipReason::Candidate), Color::Green);
        assert_eq!(reason_color(&SkipReason::Active), Color::Reset);
        assert_eq!(reason_color(&SkipReason::Ignored), Color::DarkGray); // merged Disabled+Ignored
        assert_eq!(reason_color(&SkipReason::NoBloat), Color::DarkGray);
        assert_eq!(reason_color(&SkipReason::PathMissing), Color::Red);
        assert_eq!(
            reason_color(&SkipReason::ConfigError(String::new())),
            Color::Yellow
        );
    }

    /// One entry, with only the fields the view actually orders and filters on.
    fn entry(path: &str, reason: SkipReason, bytes: u64, days_idle: i64) -> RepoStatusEntry {
        RepoStatusEntry {
            path: std::path::PathBuf::from(path),
            entry: crate::config::RepoEntry::new(),
            reason,
            adapters: vec!["uv".to_string()],
            bloat_dirs: Vec::new(),
            reclaimable_bytes: bytes,
            reclaimable_by_adapter: Vec::new(),
            last_activity: Some(chrono::Utc::now() - chrono::Duration::days(days_idle)),
            idle_days: 30,
            tools: Vec::new(),
        }
    }

    fn sample() -> Vec<RepoStatusEntry> {
        vec![
            entry("/code/alpha", SkipReason::Candidate, 500, 90),
            entry("/code/beta", SkipReason::Active, 9_000, 1),
            entry("/code/gamma", SkipReason::PathMissing, 0, 400),
            entry("/code/delta", SkipReason::Candidate, 2_000, 40),
        ]
    }

    #[test]
    fn the_default_view_is_every_row_in_the_order_it_arrived() {
        let repos = sample();
        let app = StatusApp::new(&repos);
        assert_eq!(app.view, vec![0, 1, 2, 3]);
    }

    #[test]
    fn sorting_by_size_puts_the_biggest_reclaim_first() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.sort = SortKey::Size;
        app.rebuild_view();
        assert_eq!(app.view, vec![1, 3, 0, 2]);
    }

    #[test]
    fn sorting_by_activity_puts_the_longest_untouched_first() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.sort = SortKey::Activity;
        app.rebuild_view();
        assert_eq!(app.view, vec![2, 0, 3, 1]);
    }

    #[test]
    fn filters_narrow_the_view_without_disturbing_the_selection() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.mode = ViewMode::PruneSelect;
        app.selected[3] = true;

        app.filter = Filter::Candidates;
        app.rebuild_view();
        assert_eq!(app.view, vec![0, 3]);

        app.filter = Filter::Problems;
        app.rebuild_view();
        assert_eq!(app.view, vec![2]);

        // The checked repository is filtered off screen, and stays checked: a filter is
        // a way to look, not a way to silently un-arm a prune.
        assert!(app.selected[3]);
        assert_eq!(app.selected_count(), 1);
    }

    #[test]
    fn a_search_matches_the_path_and_the_adapters() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);

        app.search = "ELT".to_string();
        app.rebuild_view();
        assert_eq!(app.view, vec![3], "the match is case-insensitive");

        app.search = "uv".to_string();
        app.rebuild_view();
        assert_eq!(app.view, vec![0, 1, 2, 3], "every sample repo reports uv");

        app.search = "nothing-matches-this".to_string();
        app.rebuild_view();
        assert!(app.view.is_empty());
        // Nothing on screen means nothing highlighted — the `i` and prune keys read the
        // cursor, and a cursor pointing into an empty view would index out of bounds.
        assert_eq!(app.cursor_repo(), None);
    }

    #[test]
    fn the_cursor_follows_its_repository_through_a_filter() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.table_state.select(Some(3)); // `/code/delta`
        assert_eq!(app.cursor_repo(), Some(3));

        app.filter = Filter::Candidates;
        app.rebuild_view();
        // Row 1 of the two-row view — a different row number, the same repository.
        assert_eq!(app.cursor_repo(), Some(3));
    }

    #[test]
    fn toggle_all_is_scoped_to_what_is_on_screen() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.search = "alpha".to_string();
        app.rebuild_view();
        app.toggle_all_candidates();

        assert!(app.selected[0]);
        assert!(
            !app.selected[3],
            "delta was filtered out and must not be armed"
        );
    }

    #[test]
    fn the_header_separates_what_is_prunable_now_from_everything() {
        // The whole point of the split: `beta` is 9 KB of dependencies in a repository
        // somebody worked in yesterday. It counts towards the machine's footprint and
        // towards nothing a prune would do today.
        let repos = sample();
        let (ready, total) = reclaimable_split(&repos);
        assert_eq!(ready, 2_500, "alpha + delta, the two candidates");
        assert_eq!(total, 11_500, "every registered repository");
    }

    #[test]
    fn a_filter_never_changes_the_header_totals() {
        // A dashboard that shrank its own totals when a filter was applied would make
        // the machine look tidier than it is.
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        let before = reclaimable_split(app.repos);

        app.filter = Filter::Problems;
        app.rebuild_view();
        assert_eq!(app.view.len(), 1);
        assert_eq!(reclaimable_split(app.repos), before);
    }

    #[test]
    fn space_checks_a_repository_that_is_only_too_recently_worked_in() {
        // The bug this covers: every repository on a machine used daily is `Active`,
        // so a candidate-only rule left prune-select with nothing it would accept and
        // no way to tell that apart from a mode that had failed to open.
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.mode = ViewMode::PruneSelect;
        app.table_state.select(Some(1)); // `/code/beta` — active, 9 KB to reclaim

        app.toggle_current();
        assert!(
            app.selected[1],
            "an active repository is the user's to pick"
        );
        assert!(app.notice.is_none());

        app.toggle_current();
        assert!(!app.selected[1], "and the same key unchecks it");
    }

    #[test]
    fn space_refuses_what_a_prune_could_not_deliver_and_says_why() {
        let repos = vec![
            entry("/code/ignored", SkipReason::Ignored, 500, 90),
            entry("/code/empty", SkipReason::NoBloat, 0, 90),
            entry("/code/gone", SkipReason::PathMissing, 0, 90),
            entry(
                "/code/broken",
                SkipReason::ConfigError("bad key".into()),
                0,
                90,
            ),
        ];
        let mut app = StatusApp::new(&repos);
        app.mode = ViewMode::PruneSelect;

        for i in 0..repos.len() {
            app.table_state.select(Some(i));
            app.toggle_current();
            assert!(!app.selected[i], "row {i} must stay unchecked");
            assert!(
                app.notice.is_some(),
                "row {i} refused a keypress without explaining itself"
            );
        }

        // The un-ignore affordance is on this screen; the refusal points at it.
        app.table_state.select(Some(0));
        app.toggle_current();
        assert!(app.notice.as_deref().unwrap().contains("[i]"));
    }

    #[test]
    fn an_active_repository_with_nothing_to_reclaim_is_still_refused() {
        // Selectable is "the idle threshold is the only thing in the way", not "active".
        let repos = vec![entry("/code/bare", SkipReason::Active, 0, 1)];
        let mut app = StatusApp::new(&repos);
        app.mode = ViewMode::PruneSelect;
        app.table_state.select(Some(0));

        app.toggle_current();
        assert!(!app.selected[0]);
    }

    #[test]
    fn the_footer_counts_every_row_space_would_accept() {
        // Not `candidate_count`: it read "0 of 0" on a machine where rows were plainly
        // selectable, which is the number that made the mode look broken.
        let repos = sample();
        let app = StatusApp::new(&repos);
        assert_eq!(app.candidate_count(), 2, "alpha + delta");
        assert_eq!(
            app.selectable_count(),
            3,
            "alpha + delta + beta, the active one with bloat"
        );
    }

    #[test]
    fn toggle_all_leaves_active_repositories_alone() {
        // Enter prunes with no second confirmation, so `a` must never arm a repository
        // somebody is working in today.
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.toggle_all_candidates();

        assert!(app.selected[0], "alpha is a candidate");
        assert!(app.selected[3], "delta is a candidate");
        assert!(!app.selected[1], "beta is active and must be opted into");
    }

    #[test]
    fn an_empty_week_is_a_dot_and_the_busiest_is_a_full_bar() {
        let line = sparkline(&[0, 1, 8, 4]);
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(chars.len(), 4);
        assert_eq!(chars[0], '·');
        assert_ne!(chars[1], '·', "one commit must not look like none");
        assert_eq!(chars[2], '█');
        assert_eq!(sparkline(&[0, 0]), "··");
    }

    #[test]
    fn i_offers_to_stop_ignoring_a_repository_held_by_the_legacy_marker() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = entry("/unused", SkipReason::Ignored, 0, 90);
        repo.path = dir.path().to_path_buf();

        assert_eq!(ignore_toggle_for(&repo).unwrap(), Some(true));

        std::fs::write(
            dir.path().join(crate::constants::DEVPRUNE_IGNORE_FILE),
            "{}",
        )
        .unwrap();
        assert_eq!(
            ignore_toggle_for(&repo).unwrap(),
            Some(false),
            "the marker means it is already ignored, so `i` must un-ignore"
        );

        apply_ignore_toggle(&repo, false).unwrap();
        assert!(
            !dir.path()
                .join(crate::constants::DEVPRUNE_IGNORE_FILE)
                .exists()
        );
        assert_eq!(ignore_toggle_for(&repo).unwrap(), Some(true));
    }

    #[test]
    fn i_has_nothing_to_offer_on_a_missing_path() {
        let repo = entry("/code/gone", SkipReason::PathMissing, 0, 90);
        assert_eq!(ignore_toggle_for(&repo).unwrap(), None);
    }

    /// What a `width` by `height` terminal shows, one string per row.
    fn screen(app: &mut StatusApp, width: u16, height: u16) -> String {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render_ui(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// A long name, three adapters and every column filled: the shape that used to cut
    /// the adapter list off beside a very wide repository column.
    fn crowded() -> Vec<RepoStatusEntry> {
        let mut first = entry(
            "/code/a-repository-with-a-remarkably-long-folder-name-indeed",
            SkipReason::Candidate,
            5_000_000,
            90,
        );
        first.adapters = vec!["cargo".into(), "npm".into(), "uv".into()];
        first.entry.last_pruned_at = Some(chrono::Utc::now());
        let mut all = vec![first];
        for n in 0..40 {
            all.push(entry(&format!("/code/r{n}"), SkipReason::Active, 10, 1));
        }
        all
    }

    #[test]
    fn adapters_are_whole_or_one_arrow_away_at_common_widths() {
        let repos = crowded();
        for width in [100, 140, 220] {
            for inspector in [true, false] {
                let mut app = StatusApp::new(&repos);
                app.show_inspector = inspector;
                let mut seen = vec![screen(&mut app, width, 40)];
                while app.column_offset < app.max_column_offset {
                    assert!(
                        seen.last().unwrap().contains("more →"),
                        "columns are hidden at {width} and nothing says so"
                    );
                    app.column_offset += 1;
                    seen.push(screen(&mut app, width, 40));
                }
                let table: String = seen.concat();
                for wanted in ["cargo, npm, uv", "Status / Reason", "Bloat", "Last Pruned"] {
                    assert!(
                        table.contains(wanted),
                        "{wanted} unreachable at {width}, inspector {inspector}:\n{}",
                        seen[0]
                    );
                }
                assert!(!seen.last().unwrap().contains("more →"));
            }
        }
    }

    #[test]
    fn the_list_says_where_it_is_and_when_it_ends() {
        let repos = crowded();
        let mut app = StatusApp::new(&repos);
        app.show_inspector = false;
        let top = screen(&mut app, 140, 30);
        assert!(top.contains("rows 1-"), "{top}");
        assert!(!top.contains("(end)"), "{top}");

        app.table_state.select(Some(repos.len() - 1));
        let bottom = screen(&mut app, 140, 30);
        assert!(bottom.contains("of 41 (end)"), "{bottom}");
    }

    #[test]
    fn a_short_list_that_fits_has_no_scroll_marks() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.show_inspector = false;
        let shown = screen(&mut app, 220, 30);
        assert!(!shown.contains("rows 1-"), "{shown}");
        assert!(!shown.contains("more →"), "{shown}");
    }

    #[test]
    fn the_footer_names_the_keys_in_full_at_100_columns() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        let browse = screen(&mut app, 100, 40);
        for wanted in [
            "More columns",
            "Top/bottom",
            "Choose to prune",
            "[q Esc Ctrl-C] Quit",
        ] {
            assert!(browse.contains(wanted), "{wanted} cut off:\n{browse}");
        }
        app.mode = ViewMode::PruneSelect;
        let pruning = screen(&mut app, 100, 40);
        for wanted in ["[Space] Select", "[Enter] Prune", "[q Ctrl-C] Quit"] {
            assert!(pruning.contains(wanted), "{wanted} cut off:\n{pruning}");
        }
    }

    #[test]
    fn tab_scrolls_details_that_do_not_fit_and_then_hides_them() {
        let repos = crowded();
        let mut app = StatusApp::new(&repos);
        let shown = screen(&mut app, 140, 24);
        assert!(shown.contains("Tab to scroll"), "{shown}");

        app.press_tab();
        assert!(app.details_focused);
        app.scroll_details(KeyCode::End);
        let end = screen(&mut app, 140, 24);
        assert!(end.contains("(end)"), "{end}");
        assert!(end.contains("Back to the list"), "{end}");
        assert!(!end.contains("Sort:"), "{end}");

        app.press_tab();
        assert!(!app.details_focused && !app.show_inspector);
        app.press_tab();
        assert!(app.show_inspector);
    }

    #[test]
    fn the_inspector_says_why_how_to_get_it_back_and_from_what() {
        let mut repo = entry("/code/beta", SkipReason::Active, 9_000, 1);
        repo.entry.last_pruned_at = Some(chrono::Utc::now());
        repo.entry.volume_id = Some("win:AB12".to_string());
        repo.entry.volume_label = Some("Work".to_string());
        let repos = vec![repo];
        let mut app = StatusApp::new(&repos);
        app.details.insert(
            0,
            RepoDetail {
                lockfiles: vec![("uv".to_string(), vec!["api/uv.lock".to_string()])],
                ..RepoDetail::default()
            },
        );
        let shown = screen(&mut app, 220, 60);
        for expected in [
            "Why: Last activity was",
            "Added: ",
            "Drive: Work (win:AB12)",
            "Restore With: devp restore",
            "uv rebuilds from api/uv.lock",
        ] {
            assert!(shown.contains(expected), "missing {expected:?}:\n{shown}");
        }
    }

    #[test]
    fn a_terminal_with_no_room_for_both_shows_details_on_tab() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        assert!(!screen(&mut app, 90, 24).contains("Idle Threshold"));
        app.press_tab();
        assert!(screen(&mut app, 90, 24).contains("Idle Threshold"));
        app.press_tab();
        assert!(!screen(&mut app, 90, 24).contains("Idle Threshold"));
    }

    // ── Mouse ────────────────────────────────────────────────────────────────

    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use std::time::Instant;

    fn mouse_at(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn left(column: u16, row: u16) -> MouseEvent {
        mouse_at(MouseEventKind::Down(MouseButton::Left), column, row)
    }

    /// Draw one frame through the real `render_ui`, so the rectangles the handler
    /// tests against come from the layout rather than from numbers the test invented.
    fn draw(app: &mut StatusApp, width: u16, height: u16) {
        let _ = screen(app, width, height);
    }

    /// Screen cell of the middle of data row `n` (a position in the view).
    fn row_cell(app: &StatusApp, n: u16) -> (u16, u16) {
        let area = app.table_area.expect("the table was drawn");
        (area.x + 6, area.y + 3 + n)
    }

    #[test]
    fn a_click_selects_the_row_under_the_pointer() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 40);
        let (x, y) = row_cell(&app, 2);
        app.handle_mouse(left(x, y), Instant::now());
        assert_eq!(app.table_state.selected(), Some(2));
    }

    #[test]
    fn the_header_the_borders_and_empty_space_do_nothing() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.table_state.select(Some(1));
        draw(&mut app, 140, 40);
        let a = app.table_area.expect("the table was drawn");
        let now = Instant::now();
        // Top border, column header, header margin, past the last of four rows, the
        // left border and the bottom border.
        for (x, y) in [
            (a.x + 6, a.y),
            (a.x + 6, a.y + 1),
            (a.x + 6, a.y + 2),
            (a.x + 6, a.y + 3 + 4),
            (a.x, a.y + 3),
            (a.x + 6, a.bottom() - 1),
        ] {
            app.handle_mouse(left(x, y), now);
            assert_eq!(app.table_state.selected(), Some(1), "click at {x},{y}");
        }
    }

    #[test]
    fn a_double_click_toggles_the_mark_in_prune_select_mode() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.mode = ViewMode::PruneSelect;
        draw(&mut app, 140, 40);
        let (x, y) = row_cell(&app, 3); // /code/delta, a candidate
        let t0 = Instant::now();
        app.handle_mouse(left(x, y), t0);
        assert!(!app.selected[3], "the first click only selects");
        app.handle_mouse(left(x, y), t0 + std::time::Duration::from_millis(150));
        assert!(app.selected[3]);
    }

    #[test]
    fn a_double_click_in_browse_mode_selects_and_never_arms_a_prune() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 40);
        let (x, y) = row_cell(&app, 3);
        let t0 = Instant::now();
        app.handle_mouse(left(x, y), t0);
        app.handle_mouse(left(x, y), t0 + std::time::Duration::from_millis(150));
        assert_eq!(app.table_state.selected(), Some(3));
        assert!(matches!(app.mode, ViewMode::Browse));
        assert!(app.selected.iter().all(|s| !s));
    }

    #[test]
    fn a_double_click_on_a_refused_row_says_why_instead_of_marking_it() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.mode = ViewMode::PruneSelect;
        draw(&mut app, 140, 40);
        let (x, y) = row_cell(&app, 2); // /code/gamma, path missing
        let t0 = Instant::now();
        app.handle_mouse(left(x, y), t0);
        app.handle_mouse(left(x, y), t0 + std::time::Duration::from_millis(150));
        assert!(!app.selected[2]);
        assert!(app.notice.is_some());
    }

    #[test]
    fn two_slow_clicks_are_not_a_double_click() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        app.mode = ViewMode::PruneSelect;
        draw(&mut app, 140, 40);
        let (x, y) = row_cell(&app, 3);
        let t0 = Instant::now();
        app.handle_mouse(left(x, y), t0);
        app.handle_mouse(left(x, y), t0 + std::time::Duration::from_millis(900));
        assert!(!app.selected[3]);
    }

    #[test]
    fn the_wheel_over_the_table_moves_the_selection_three_rows_and_stops_at_the_ends() {
        let repos: Vec<RepoStatusEntry> = (0..12)
            .map(|i| entry(&format!("/code/r{i:02}"), SkipReason::Candidate, 100, 90))
            .collect();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 40);
        let (x, y) = row_cell(&app, 0);
        let now = Instant::now();
        app.handle_mouse(mouse_at(MouseEventKind::ScrollDown, x, y), now);
        assert_eq!(app.table_state.selected(), Some(3));
        for _ in 0..6 {
            app.handle_mouse(mouse_at(MouseEventKind::ScrollDown, x, y), now);
        }
        assert_eq!(app.table_state.selected(), Some(11), "clamped, not wrapped");
        app.handle_mouse(mouse_at(MouseEventKind::ScrollUp, x, y), now);
        assert_eq!(app.table_state.selected(), Some(8));
    }

    #[test]
    fn a_click_after_the_table_has_scrolled_hits_the_row_it_shows() {
        let repos: Vec<RepoStatusEntry> = (0..40)
            .map(|i| entry(&format!("/code/r{i:02}"), SkipReason::Candidate, 100, 90))
            .collect();
        let mut app = StatusApp::new(&repos);
        app.table_state.select(Some(39));
        draw(&mut app, 140, 30);
        let offset = app.table_state.offset();
        assert!(offset > 0, "the table should have scrolled to show row 39");
        let (x, y) = row_cell(&app, 0);
        app.handle_mouse(left(x, y), Instant::now());
        assert_eq!(app.table_state.selected(), Some(offset));
    }

    #[test]
    fn the_wheel_over_the_inspector_scrolls_it_and_leaves_the_selection_alone() {
        let mut repos = sample();
        // Enough bloat directories that the pane overflows a short terminal.
        repos[0].bloat_dirs = (0..30)
            .map(|i| crate::adapters::BloatDir {
                name: format!("dir{i}"),
                path: std::path::PathBuf::from(format!("/code/alpha/dir{i}")),
                size_bytes: 1000,
                shared_bytes: 0,
            })
            .collect();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 24);
        let insp = app
            .inspector_area
            .expect("wide terminal draws the inspector");
        assert!(app.details_max_scroll > 0, "the content must overflow");
        let (x, y) = (insp.x + 4, insp.y + 3);
        let now = Instant::now();

        app.handle_mouse(mouse_at(MouseEventKind::ScrollDown, x, y), now);
        assert_eq!(app.details_scroll, 3);
        assert_eq!(app.table_state.selected(), Some(0));
        for _ in 0..50 {
            app.handle_mouse(mouse_at(MouseEventKind::ScrollDown, x, y), now);
        }
        assert_eq!(app.details_scroll, app.details_max_scroll);
        app.handle_mouse(mouse_at(MouseEventKind::ScrollUp, x, y), now);
        assert_eq!(app.details_scroll, app.details_max_scroll - 3);

        // Moving to another repository starts it at the top.
        app.table_state.select(Some(1));
        draw(&mut app, 140, 24);
        assert_eq!(app.details_scroll, 0);
    }

    #[test]
    fn nothing_is_scrolled_when_the_pointer_is_over_neither_pane() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 40);
        let now = Instant::now();
        app.handle_mouse(mouse_at(MouseEventKind::ScrollDown, 5, 0), now);
        app.handle_mouse(mouse_at(MouseEventKind::ScrollDown, 5, 39), now);
        assert_eq!(app.table_state.selected(), Some(0));
        assert_eq!(app.details_scroll, 0);
    }

    #[test]
    fn mouse_input_is_ignored_while_an_ignore_is_waiting_for_its_answer() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 40);
        app.pending_ignore = Some((0, true));
        let (x, y) = row_cell(&app, 2);
        app.handle_mouse(left(x, y), Instant::now());
        assert_eq!(app.table_state.selected(), Some(0));
    }

    /// A repository whose inspector overflows a short terminal.
    fn overflowing() -> Vec<RepoStatusEntry> {
        let mut repos = sample();
        repos[0].bloat_dirs = (0..30)
            .map(|i| crate::adapters::BloatDir {
                name: format!("dir{i}"),
                path: std::path::PathBuf::from(format!("/code/alpha/dir{i}")),
                size_bytes: 1000,
                shared_bytes: 0,
            })
            .collect();
        repos
    }

    #[test]
    fn a_click_in_the_inspector_focuses_it_and_a_click_in_the_table_gives_it_back() {
        let repos = overflowing();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 24);
        let insp = app.inspector_area.expect("the inspector was drawn");
        let now = Instant::now();

        app.handle_mouse(left(insp.x + 4, insp.y + 3), now);
        assert!(app.details_focused, "same as Tab");

        let (x, y) = row_cell(&app, 1);
        app.handle_mouse(left(x, y), now);
        assert!(!app.details_focused);
        assert_eq!(app.table_state.selected(), Some(1));
    }

    #[test]
    fn a_click_in_the_inspector_does_not_focus_text_that_already_fits() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 60);
        assert_eq!(app.details_max_scroll, 0);
        let insp = app.inspector_area.expect("the inspector was drawn");
        app.handle_mouse(left(insp.x + 4, insp.y + 3), Instant::now());
        assert!(!app.details_focused, "Tab would not move in here either");
    }

    #[test]
    fn a_click_on_the_table_header_still_gives_the_arrow_keys_back_to_the_list() {
        let repos = overflowing();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 140, 24);
        app.details_focused = true;
        let a = app.table_area.expect("the table was drawn");
        app.handle_mouse(left(a.x + 6, a.y + 1), Instant::now());
        assert!(!app.details_focused);
        assert_eq!(app.table_state.selected(), Some(0));
    }

    #[test]
    fn a_horizontal_wheel_or_shift_wheel_scrolls_the_columns_over_the_table() {
        let repos = sample();
        let mut app = StatusApp::new(&repos);
        draw(&mut app, 50, 20);
        assert!(
            app.max_column_offset >= 2,
            "the terminal must be too narrow"
        );
        let (x, y) = row_cell(&app, 0);
        let now = Instant::now();

        app.handle_mouse(mouse_at(MouseEventKind::ScrollRight, x, y), now);
        assert_eq!(app.column_offset, 1);
        let shift_down = MouseEvent {
            modifiers: KeyModifiers::SHIFT,
            ..mouse_at(MouseEventKind::ScrollDown, x, y)
        };
        app.handle_mouse(shift_down, now);
        assert_eq!(app.column_offset, 2);
        let shift_up = MouseEvent {
            modifiers: KeyModifiers::SHIFT,
            ..mouse_at(MouseEventKind::ScrollUp, x, y)
        };
        app.handle_mouse(shift_up, now);
        app.handle_mouse(mouse_at(MouseEventKind::ScrollLeft, x, y), now);
        assert_eq!(app.column_offset, 0);
        app.handle_mouse(mouse_at(MouseEventKind::ScrollLeft, x, y), now);
        assert_eq!(app.column_offset, 0, "stops at the first column");
        assert_eq!(
            app.table_state.selected(),
            Some(0),
            "the selection did not move"
        );

        for _ in 0..20 {
            app.handle_mouse(mouse_at(MouseEventKind::ScrollRight, x, y), now);
        }
        assert_eq!(app.column_offset, app.max_column_offset);
    }
}
