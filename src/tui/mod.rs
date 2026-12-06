// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Terminal UI components for dev-prune.

use std::io::{Stdout, stdout};
use std::panic::PanicHookInfo;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use crossterm::ExecutableCommand;
use crossterm::cursor::Show;
use crossterm::event;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState};

pub mod config_view;
pub mod selection_view;
mod status_columns;
pub mod status_view;

/// A scrollbar down the right edge of `area`. Its thumb touches the bottom arrow when
/// `offset` reaches `max_offset`, which is how the end of a list shows.
fn vertical_scrollbar(
    frame: &mut ratatui::Frame,
    area: Rect,
    offset: usize,
    max_offset: usize,
    visible: usize,
) {
    let mut state = ScrollbarState::new(max_offset + 1)
        .position(offset)
        .viewport_content_length(visible);
    frame.render_stateful_widget(
        Scrollbar::new(ScrollbarOrientation::VerticalRight),
        area,
        &mut state,
    );
}

/// Which rows of a list that does not fit are on screen, and whether that is the end.
fn row_position(first: usize, visible: usize, total: usize) -> String {
    let last = (first + visible).min(total);
    let end = if last == total { " (end)" } else { "" };
    format!(" rows {}-{last} of {total}{end} ", first + 1)
}

/// Whether a full-screen view can be opened, and should be.
///
/// Both ends of the terminal test matter: every view here draws on stdout but reads
/// keys from stdin, and with either end redirected it would open on a screen no
/// keypress can ever leave. `DEV_PRUNE_NO_TUI` answers the question that test cannot:
/// whether the thing holding the terminal is a person. An agent driving `devp` through
/// a pty passes every terminal check and will never press a key, so it sets the
/// variable and gets the line-by-line fallbacks instead.
///
/// Every full-screen entry point comes through here. The variable used to be honored
/// only by the config wizard, while `status` and `run` opened their views on the
/// terminal test alone, which is exactly the keypress trap the variable promises to
/// prevent.
pub fn full_screen_is_usable() -> bool {
    use std::io::IsTerminal;
    if std::env::var_os(crate::constants::ENV_NO_TUI).is_some() {
        return false;
    }
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// Put the terminal back the way it was found.
///
/// Every step is best-effort and independent: if leaving the alternate screen fails there
/// is still a raw-mode flag to clear, and a terminal left in raw mode with a hidden cursor
/// is a terminal the user has to close and reopen.
fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = stdout().execute(LeaveAlternateScreen);
    let _ = stdout().execute(Show);
}

/// An entered full-screen terminal session that always exits cleanly.
///
/// The three ways out of a TUI are a normal return, an error, and a panic. Before this
/// guard existed each view handled the first by hand and leaked the terminal on the other
/// two — `?` between "raw mode on" and the restore call would return with the screen still
/// swapped and echo still off, which reads to the user as a hung shell.
pub(crate) struct Tui {
    pub terminal: Terminal<CrosstermBackend<Stdout>>,
    prior_hook: Arc<dyn Fn(&PanicHookInfo<'_>) + Sync + Send + 'static>,
}

impl Tui {
    /// Enter raw mode and the alternate screen, and arm the restore paths.
    pub fn new() -> Result<Self> {
        let prior_hook: Arc<dyn Fn(&PanicHookInfo<'_>) + Sync + Send> =
            Arc::from(std::panic::take_hook());

        // Restore first, then let the previous hook print: a panic message rendered into
        // the alternate screen vanishes the moment the screen is dropped.
        let hook_for_panic = Arc::clone(&prior_hook);
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            hook_for_panic(info);
        }));

        if let Err(e) = enable_raw_mode() {
            // The panic hook above is already armed; put the caller's back before
            // handing the error up, exactly as the late-failure arm below does.
            std::panic::set_hook(Box::new(move |info| prior_hook(info)));
            return Err(e.into());
        }
        if let Err(e) = stdout().execute(EnterAlternateScreen) {
            // Raw mode is on but `Self` will never exist, so `Drop` cannot turn it
            // off — returning through `?` here left the shell in raw mode.
            restore_terminal();
            std::panic::set_hook(Box::new(move |info| prior_hook(info)));
            return Err(e.into());
        }

        match Terminal::new(CrosstermBackend::new(stdout())) {
            Ok(terminal) => Ok(Self {
                terminal,
                prior_hook,
            }),
            Err(e) => {
                // Constructing the backend failed *after* the screen was swapped. `Drop`
                // never runs for a `Self` that was never built, so both the screen and
                // the panic hook have to be put back by hand here. Note this is a
                // `set_hook`, not a `take_hook`: taking would install std's default and
                // silently discard whatever hook the caller had before.
                restore_terminal();
                std::panic::set_hook(Box::new(move |info| prior_hook(info)));
                Err(e.into())
            }
        }
    }

    /// Discard input that arrived before the view was ready for it.
    ///
    /// The Enter keypress that launched the command is still queued when the loop starts,
    /// and on Windows its KeyPress/KeyRelease pair arrives inside the loop and confirms
    /// the selection instantly. The sleep gives the console time to deliver it so that the
    /// drain below has something to drain.
    pub fn drain_stale_input(&self, settle: Duration) {
        std::thread::sleep(settle);
        // Deliberately not `?`: a failure to drain must never abort the view.
        while matches!(event::poll(Duration::from_millis(50)), Ok(true)) {
            let _ = event::read();
        }
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        restore_terminal();
        let _ = self.terminal.show_cursor();
        // Hand the panic hook back to whoever owned it, rather than to std's default.
        let prior = Arc::clone(&self.prior_hook);
        std::panic::set_hook(Box::new(move |info| prior(info)));
    }
}
