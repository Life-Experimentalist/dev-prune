// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Long output that opens at its first line.
//
// Every report in this program prints with `println!`, and a terminal that is handed more
// lines than it is tall ends up showing the last screenful. For `devp doctor`, `devp
// history` or `devp --help` the last screenful is the least useful one: the heading, the
// totals and the first thing that went wrong are all above it, and scrolling back up is
// left to the person.
//
// So when a report is going to a terminal, stdout is pointed at a scratch file for the
// length of the command, and afterwards the text is either written out unchanged (it fit
// on the screen, so nothing is different) or opened in a small full-screen view that
// starts at the top, shows a scrollbar and a "More below" cue, and moves only when the
// reader asks it to. Capturing the file descriptor rather than changing the commands is
// the point: there are hundreds of print sites, and a new one should not have to know
// about any of this.
//
// Only reports are captured. Anything that asks a question, draws its own full-screen
// view, writes a file or is read by a program (`--json`, `--quiet`, a redirected stdout)
// is left alone; see `wants_paging`.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::Result;
use crossterm::cursor::{Hide, MoveTo};
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
};
use crossterm::queue;
use crossterm::style::{Attribute, Print, SetAttribute};
use crossterm::terminal::{self, Clear, ClearType};
use unicode_width::UnicodeWidthChar;

use crate::constants::{PAGER_SCRATCH_PREFIX, WHEEL_ROWS};

const RESET: &str = "\x1b[0m";

/// The capture in progress, if any. Global because stdout is.
static CAPTURE: Mutex<Option<Capture>> = Mutex::new(None);

struct Capture {
    file: File,
    original: sys::Saved,
    /// False while [`paused`] has put the real stdout back.
    redirected: bool,
}

fn lock() -> MutexGuard<'static, Option<Capture>> {
    // A poisoned lock only means some thread panicked while holding it; the state it
    // guards is a file and two handles, and is still usable.
    CAPTURE.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(unix)]
mod sys {
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::path::Path;

    pub type Saved = i32;

    pub fn scratch_file(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        // Unlinked while open: the name is only needed to create it, and a process that
        // dies mid-page then leaves nothing in the temp directory.
        let _ = fs::remove_file(path);
        Ok(file)
    }

    pub fn save_stdout() -> io::Result<Saved> {
        // SAFETY: `dup` takes no pointers and reports failure with -1.
        let fd = unsafe { libc::dup(libc::STDOUT_FILENO) };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(fd)
        }
    }

    pub fn redirect(file: &File) -> io::Result<()> {
        // SAFETY: both descriptors are open, and `dup2` takes no pointers.
        if unsafe { libc::dup2(file.as_raw_fd(), libc::STDOUT_FILENO) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn restore(saved: Saved) -> io::Result<()> {
        // SAFETY: as in `redirect`.
        if unsafe { libc::dup2(saved, libc::STDOUT_FILENO) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn forget(saved: Saved) {
        // SAFETY: `saved` came from `dup` and is closed exactly once, here.
        unsafe {
            libc::close(saved);
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_DELETE_ON_CLOSE};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE, SetStdHandle};

    /// A handle, kept as a number so the capture can sit in a `static`.
    pub type Saved = usize;

    pub fn scratch_file(path: &Path) -> io::Result<File> {
        // `DELETE` access is what lets the file go away when the last handle closes,
        // which is how a crash leaves nothing behind here.
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(path)
    }

    pub fn save_stdout() -> io::Result<Saved> {
        // SAFETY: `GetStdHandle` takes no pointers.
        let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(handle as usize)
        }
    }

    pub fn redirect(file: &File) -> io::Result<()> {
        // SAFETY: the handle belongs to `file`, which outlives the redirect. The standard
        // library asks for the stdout handle again on every write, so this takes effect
        // for `println!` at once.
        if unsafe { SetStdHandle(STD_OUTPUT_HANDLE, file.as_raw_handle() as _) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn restore(saved: Saved) -> io::Result<()> {
        // SAFETY: `saved` is the handle `save_stdout` read, which this never closes.
        if unsafe { SetStdHandle(STD_OUTPUT_HANDLE, saved as _) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn forget(_saved: Saved) {}
}

/// Ends the capture and shows what it collected, on every way out of `run_cli`
/// that unwinds or returns. `process::exit` skips destructors, so the exits go through
/// [`exit`].
pub struct Guard(());

impl Drop for Guard {
    fn drop(&mut self) {
        finish();
    }
}

/// Start capturing if this invocation is a report on a terminal.
pub fn begin(args: &[String]) -> Guard {
    if wants_paging(args) && crate::tui::full_screen_is_usable() {
        // A failure here (no temp directory, no handle to save) means output goes to the
        // terminal exactly as it always did.
        let _ = start();
    }
    Guard(())
}

/// Whether stdout is being held by the capture. It only ever is for a terminal.
pub fn active() -> bool {
    lock().is_some()
}

/// Run `f` with the real stdout back. For the few steps that can ask a question or open
/// a full-screen view of their own before the report starts.
pub fn paused<T>(f: impl FnOnce() -> T) -> T {
    let suspended = suspend();
    let result = f();
    if suspended {
        resume();
    }
    result
}

/// Finish, then leave. Every `process::exit` that can run while a capture is open uses
/// this, because the text would otherwise be thrown away with the scratch file.
pub fn exit(code: i32) -> ! {
    finish();
    std::process::exit(code)
}

fn start() -> Result<()> {
    // Read before stdout moves: the colour crate decides by asking whether stdout is a
    // terminal, and would answer no from then on.
    let colour = colored::control::SHOULD_COLORIZE.should_colorize();

    let path = std::env::temp_dir().join(format!(
        "{PAGER_SCRATCH_PREFIX}{}-{}.txt",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let file = sys::scratch_file(&path)?;
    let original = sys::save_stdout()?;
    io::stdout().flush()?;
    if let Err(e) = sys::redirect(&file) {
        sys::forget(original);
        return Err(e.into());
    }
    colored::control::set_override(colour);
    *lock() = Some(Capture {
        file,
        original,
        redirected: true,
    });
    Ok(())
}

fn suspend() -> bool {
    let mut guard = lock();
    let Some(capture) = guard.as_mut().filter(|c| c.redirected) else {
        return false;
    };
    let _ = io::stdout().flush();
    capture.redirected = sys::restore(capture.original).is_err();
    !capture.redirected
}

fn resume() {
    let mut guard = lock();
    if let Some(capture) = guard.as_mut().filter(|c| !c.redirected) {
        let _ = io::stdout().flush();
        capture.redirected = sys::redirect(&capture.file).is_ok();
    }
}

/// Stop capturing and show what was collected. Does nothing when no capture is open, so
/// it is safe to call on an error path and again from [`Guard`]'s drop.
pub fn finish() {
    let Some(mut capture) = lock().take() else {
        return;
    };
    let _ = io::stdout().flush();
    if capture.redirected {
        let _ = sys::restore(capture.original);
    }
    sys::forget(capture.original);
    colored::control::unset_override();

    let mut bytes = Vec::new();
    if capture.file.seek(SeekFrom::Start(0)).is_ok() {
        let _ = capture.file.read_to_end(&mut bytes);
    }
    show(&bytes);
}

/// Put the collected text in front of the reader: as it was if it fits, in the pager if
/// it does not.
fn show(bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let text = String::from_utf8_lossy(bytes);
    let (cols, rows) = terminal::size().unwrap_or((80, 24));
    // One row short of the screen, so the prompt that follows does not push the first
    // line out of view: that is the whole thing this exists to prevent.
    let fits = wrap_rows(&text, usize::from(cols)).len() < usize::from(rows);
    if fits || view(&text).is_err() {
        let mut out = io::stdout().lock();
        let _ = out.write_all(bytes);
        let _ = out.flush();
    }
}

/// Which invocations are reports worth capturing. Decided from the arguments alone, so it
/// can be read and tested without a terminal.
///
/// The test for each one is the same: it prints and exits, it never asks anything, and it
/// does not open a view of its own. `status` is absent for that reason (its dashboard is
/// already scrollable and opens at the top), as are `run` without `--dry-run`, `config
/// set`, `doctor --fix`, and everything that deletes or installs.
fn wants_paging(args: &[String]) -> bool {
    let rest: Vec<String> = args
        .iter()
        .skip(1)
        .map(|a| a.to_ascii_lowercase())
        .collect();
    let has = |flag: &str| rest.iter().any(|a| a == flag);

    // A program is reading, or the answer is a single line.
    if ["--json", "--quiet", "--daemon", "--yes", "-y"]
        .iter()
        .any(|f| has(f))
        || ["-v", "-V", "--version"]
            .iter()
            .any(|f| rest.iter().any(|a| a.eq_ignore_ascii_case(f)))
    {
        return false;
    }
    if has("-h") || has("--help") || has("help") {
        return true;
    }

    // `--dry-run` and the other global flags may come before the command.
    let mut words = rest.iter().filter(|a| !a.starts_with('-'));
    let Some(command) = words.next() else {
        return false;
    };
    let second = words.next().map(String::as_str);
    match command.as_str() {
        "history" | "scores" => !has("--export"),
        "stats" | "man" => !has("--dir") && !has("--roff"),
        "doctor" => !has("--fix"),
        "trust" => !has("--fix-ownership"),
        "caches" => !has("clear"),
        "installs" => second.is_none(),
        "setup" => has("--status"),
        "run" => has("--dry-run"),
        "config" => match second {
            None | Some("show") => !has("--update"),
            Some("recommended") => true,
            _ => false,
        },
        _ => false,
    }
}

// Wrapping. The text carries colour escapes, so it is cut on display width and the
// escapes are carried across each cut: a row that starts mid-colour has to say so itself,
// because the view draws rows one at a time and forgets between them.

/// Split `text` into rows no wider than `width` columns, each of which sets its own
/// colour at the start and clears it at the end.
fn wrap_rows(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let text = text.strip_suffix('\n').unwrap_or(text);
    let mut rows = Vec::new();
    for line in text.split('\n') {
        wrap_line(line.trim_end_matches('\r'), width, &mut rows);
    }
    rows
}

fn wrap_line(line: &str, width: usize, rows: &mut Vec<String>) {
    let mut current = String::new();
    // The colour sequences in force, replayed at the start of every continuation row.
    let mut active = String::new();
    let mut col = 0usize;
    let mut chars = line.chars();

    while let Some(c) = chars.next() {
        if c == '\x1b' {
            let sequence = take_escape(&mut chars);
            if let Some(params) = sequence.strip_prefix('[').and_then(|s| s.strip_suffix('m')) {
                if params.is_empty() || params == "0" || params.starts_with("0;") {
                    active.clear();
                }
                if !(params.is_empty() || params == "0") {
                    active.push('\x1b');
                    active.push_str(&sequence);
                }
            }
            current.push('\x1b');
            current.push_str(&sequence);
            continue;
        }

        let cells = if c == '\t' {
            vec![' '; 8 - col % 8]
        } else if c.is_control() {
            continue;
        } else {
            vec![c]
        };
        for cell in cells {
            let w = cell.width().unwrap_or(0);
            if w > 0 && col > 0 && col + w > width {
                if !active.is_empty() {
                    current.push_str(RESET);
                }
                rows.push(std::mem::replace(&mut current, active.clone()));
                col = 0;
            }
            current.push(cell);
            col += w;
        }
    }
    if !active.is_empty() {
        current.push_str(RESET);
    }
    rows.push(current);
}

/// The rest of an escape sequence, after the ESC that started it.
fn take_escape(chars: &mut std::str::Chars<'_>) -> String {
    let mut sequence = String::new();
    let Some(first) = chars.next() else {
        return sequence;
    };
    sequence.push(first);
    match first {
        // Control sequence: parameters, then one final byte in `@` to `~`.
        '[' => {
            for c in chars.by_ref() {
                sequence.push(c);
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
        // Operating system command (hyperlinks): ends at BEL or at ESC followed by `\`.
        ']' => {
            let mut previous = ' ';
            for c in chars.by_ref() {
                sequence.push(c);
                if c == '\x07' || (previous == '\x1b' && c == '\\') {
                    break;
                }
                previous = c;
            }
        }
        _ => {}
    }
    sequence
}

// The view.

struct View {
    text: String,
    rows: Vec<String>,
    top: usize,
    height: usize,
}

impl View {
    fn new(text: &str, cols: u16, screen_rows: u16) -> Self {
        let mut view = View {
            text: text.to_string(),
            rows: Vec::new(),
            top: 0,
            height: 1,
        };
        view.resize(cols, screen_rows);
        view
    }

    /// One column goes to the scrollbar and one row to the status line.
    fn resize(&mut self, cols: u16, screen_rows: u16) {
        self.height = usize::from(screen_rows).saturating_sub(1).max(1);
        self.rows = wrap_rows(&self.text, usize::from(cols).saturating_sub(1));
        self.top = self.top.min(self.max_top());
    }

    fn max_top(&self) -> usize {
        self.rows.len().saturating_sub(self.height)
    }

    fn scroll(&mut self, lines: isize) {
        let top = self.top as isize + lines;
        self.top = top.clamp(0, self.max_top() as isize) as usize;
    }

    /// A page keeps one line of the last one in view, so the eye has something to land on.
    fn page(&mut self, pages: isize) {
        self.scroll(pages * (self.height as isize - 1).max(1));
    }

    fn apply(&mut self, action: Action) -> bool {
        match action {
            Action::Lines(n) => self.scroll(n),
            Action::Pages(n) => self.page(n),
            Action::Top => self.top = 0,
            Action::Bottom => self.top = self.max_top(),
            Action::Quit => return false,
            Action::Ignore => {}
        }
        true
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Action {
    Lines(isize),
    Pages(isize),
    Top,
    Bottom,
    Quit,
    Ignore,
}

/// The wheel scrolls the text wherever the pointer is: the pager has one pane, so there
/// is nothing else for a position to choose between. Clicks do nothing, and the
/// scrollbar column is not a control.
fn wheel(event: MouseEvent) -> Action {
    let lines = WHEEL_ROWS as isize;
    match event.kind {
        MouseEventKind::ScrollUp => Action::Lines(-lines),
        MouseEventKind::ScrollDown => Action::Lines(lines),
        _ => Action::Ignore,
    }
}

/// The keys are the ones `less` and every other pager use, plus the arrows: nothing to
/// learn, and the status line lists them anyway.
fn action(key: KeyEvent) -> Action {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('c') => Action::Quit,
            KeyCode::Char('f') => Action::Pages(1),
            KeyCode::Char('b') => Action::Pages(-1),
            _ => Action::Ignore,
        };
    }
    match key.code {
        KeyCode::Char('q' | 'Q') | KeyCode::Esc => Action::Quit,
        KeyCode::Down | KeyCode::Char('j') | KeyCode::Enter => Action::Lines(1),
        KeyCode::Up | KeyCode::Char('k') => Action::Lines(-1),
        KeyCode::PageDown | KeyCode::Char(' ' | 'f') => Action::Pages(1),
        KeyCode::PageUp | KeyCode::Char('b') => Action::Pages(-1),
        KeyCode::Home | KeyCode::Char('g') => Action::Top,
        KeyCode::End | KeyCode::Char('G') => Action::Bottom,
        _ => Action::Ignore,
    }
}

/// Which of the `height` scrollbar cells are the thumb. `None` when everything fits and a
/// bar would only be decoration.
fn scrollbar(total: usize, height: usize, top: usize) -> Option<Vec<bool>> {
    if height == 0 || total <= height {
        return None;
    }
    let thumb = (height * height / total).max(1);
    let travel = height - thumb;
    let max_top = total - height;
    let mut start = (top * travel + max_top / 2) / max_top;
    // The thumb only touches an end when the text does, so a nearly-top position never
    // looks like the top.
    if travel > 1 {
        start = match top {
            0 => 0,
            t if t >= max_top => travel,
            _ => start.clamp(1, travel - 1),
        };
    }
    Some(
        (0..height)
            .map(|i| i >= start && i < start + thumb)
            .collect(),
    )
}

fn status_line(view: &View, cols: usize) -> String {
    let total = view.rows.len();
    let first = view.top + 1;
    let last = (view.top + view.height).min(total);
    let more = if view.top < view.max_top() {
        "More below"
    } else {
        "End"
    };
    let line = format!(
        " {first}-{last} of {total}   {more}   Up/Down or j/k scroll   Space next page   b back   g top   q quit"
    );
    // Stopped one short of the last column, which some terminals scroll on when written.
    let room = cols.saturating_sub(1);
    format!("{:<room$}", line.chars().take(room).collect::<String>())
}

fn draw<W: Write>(out: &mut W, view: &View, cols: u16, screen_rows: u16) -> io::Result<()> {
    let bar = scrollbar(view.rows.len(), view.height, view.top);
    for line in 0..view.height {
        let y = line as u16;
        queue!(out, MoveTo(0, y))?;
        if let Some(row) = view.rows.get(view.top + line) {
            queue!(out, Print(row), Print(RESET))?;
        }
        queue!(out, Clear(ClearType::UntilNewLine))?;
        if let (Some(cells), Some(x)) = (&bar, cols.checked_sub(1)) {
            queue!(
                out,
                MoveTo(x, y),
                Print(if cells[line] { "█" } else { "│" })
            )?;
        }
    }
    queue!(
        out,
        MoveTo(0, screen_rows.saturating_sub(1)),
        SetAttribute(Attribute::Reverse),
        Print(status_line(view, usize::from(cols))),
        SetAttribute(Attribute::Reset),
    )?;
    out.flush()
}

fn view(text: &str) -> Result<()> {
    // Same capture guard as the dashboard, so every way out of the view releases it.
    let mut tui = crate::tui::Tui::new_with_mouse()?;
    // Enter scrolls a line here, and the one that launched the command can still be
    // queued: without this the view would open one line down.
    tui.drain_stale_input(std::time::Duration::from_millis(100));
    let (mut cols, mut screen_rows) = terminal::size()?;
    let mut view = View::new(text, cols, screen_rows);
    queue!(tui.terminal.backend_mut(), Hide)?;

    loop {
        draw(tui.terminal.backend_mut(), &view, cols, screen_rows)?;
        match event::read()? {
            // Windows reports a release for every press, which would scroll twice.
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if !view.apply(action(key)) {
                    return Ok(());
                }
            }
            Event::Mouse(mouse) => {
                view.apply(wheel(mouse));
            }
            Event::Resize(c, r) => {
                cols = c;
                screen_rows = r;
                view.resize(c, r);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("devp")
            .chain(rest.iter().copied())
            .map(String::from)
            .collect()
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn plain(rows: &[String]) -> Vec<String> {
        // Rows with the colour escapes taken out, to compare what a person would read.
        rows.iter()
            .map(|r| {
                let mut out = String::new();
                let mut chars = r.chars();
                while let Some(c) = chars.next() {
                    if c == '\x1b' {
                        take_escape(&mut chars);
                    } else {
                        out.push(c);
                    }
                }
                out
            })
            .collect()
    }

    #[test]
    fn reports_are_paged_and_everything_else_is_left_alone() {
        for report in [
            &["--help"][..],
            &["run", "--help"],
            &["help"],
            &["history"],
            &["history", "--pass", "3"],
            &["scores"],
            &["doctor"],
            &["caches"],
            &["caches", "--volume", "C:"],
            &["caches", "docker"],
            &["stats"],
            &["trust"],
            &["installs"],
            &["man"],
            &["config"],
            &["config", "show"],
            &["config", "recommended"],
            &["setup", "--status"],
            &["run", "--dry-run"],
            &["--dry-run", "run"],
            &["DOCTOR"],
        ] {
            assert!(wants_paging(&args(report)), "{report:?}");
        }
        for other in [
            &[][..],
            &["status"],
            &["run"],
            &["run", "--yes"],
            &["run", "--daemon"],
            &["run", "--dry-run", "--json"],
            &["history", "--json"],
            &["history", "--export"],
            &["doctor", "--fix"],
            &["doctor", "--json"],
            &["caches", "clear", "npm"],
            &["trust", "--fix-ownership"],
            &["installs", "clean"],
            &["man", "--dir", "out"],
            &["man", "--roff"],
            &["config", "set", "idle_days", "9"],
            &["config", "show", "--update"],
            &["config", "wizard"],
            &["config", "daemon", "status"],
            &["setup"],
            &["update"],
            &["uninstall"],
            &["link", ".", "--quiet"],
            &["completions", "bash"],
            &["--version"],
            &["-V"],
        ] {
            assert!(!wants_paging(&args(other)), "{other:?}");
        }
    }

    #[test]
    fn plain_text_wraps_at_the_width() {
        let rows = wrap_rows("abcdefghij\nxy\n\nlast\n", 4);
        assert_eq!(rows, ["abcd", "efgh", "ij", "xy", "", "last"]);
    }

    #[test]
    fn crlf_and_a_missing_final_newline_read_the_same() {
        assert_eq!(wrap_rows("one\r\ntwo", 10), wrap_rows("one\ntwo\n", 10));
    }

    #[test]
    fn colour_is_carried_across_a_wrap_and_closed_on_every_row() {
        let rows = wrap_rows("\x1b[31mabcdef\x1b[0mgh", 4);
        assert_eq!(
            rows,
            ["\x1b[31mabcd\x1b[0m", "\x1b[31mef\x1b[0mgh"]
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(plain(&rows), ["abcd", "efgh"]);
    }

    #[test]
    fn escapes_take_no_room() {
        // Only the eight visible characters count against a width of eight.
        let rows = wrap_rows("\x1b[1m\x1b[36mabcdefgh\x1b[0m", 8);
        assert_eq!(rows.len(), 1);
        let link = "\x1b]8;;https://example.com\x1b\\abcdefgh\x1b]8;;\x1b\\";
        assert_eq!(wrap_rows(link, 8).len(), 1);
    }

    #[test]
    fn wide_characters_are_never_split() {
        let rows = wrap_rows("ab\u{4e2d}\u{6587}", 3);
        assert_eq!(rows, ["ab", "\u{4e2d}", "\u{6587}"]);
    }

    #[test]
    fn tabs_expand_to_the_next_stop() {
        assert_eq!(wrap_rows("a\tb", 20), ["a       b"]);
    }

    #[test]
    fn the_view_opens_at_the_top_and_stops_at_both_ends() {
        let text = (1..=100).map(|n| format!("line {n}\n")).collect::<String>();
        let mut view = View::new(&text, 80, 11);
        assert_eq!(view.height, 10);
        assert_eq!(view.top, 0);

        view.scroll(-5);
        assert_eq!(view.top, 0);
        view.apply(Action::Lines(1));
        assert_eq!(view.top, 1);
        // A page is the height less one line of overlap.
        view.apply(Action::Pages(1));
        assert_eq!(view.top, 10);
        view.apply(Action::Pages(-1));
        assert_eq!(view.top, 1);
        view.apply(Action::Bottom);
        assert_eq!(view.top, 90);
        view.apply(Action::Pages(1));
        assert_eq!(view.top, 90);
        view.apply(Action::Top);
        assert_eq!(view.top, 0);
        assert!(!view.apply(Action::Quit));
    }

    #[test]
    fn narrowing_the_terminal_keeps_the_position_inside_the_text() {
        let text = (1..=30).map(|n| format!("line {n}\n")).collect::<String>();
        let mut view = View::new(&text, 80, 11);
        view.apply(Action::Bottom);
        assert_eq!(view.top, 20);
        view.resize(80, 31);
        assert_eq!(view.top, 0);
    }

    #[test]
    fn the_simple_keys_do_what_a_pager_user_expects() {
        assert_eq!(action(press(KeyCode::Down)), Action::Lines(1));
        assert_eq!(action(press(KeyCode::Char('j'))), Action::Lines(1));
        assert_eq!(action(press(KeyCode::Up)), Action::Lines(-1));
        assert_eq!(action(press(KeyCode::Char('k'))), Action::Lines(-1));
        assert_eq!(action(press(KeyCode::Char(' '))), Action::Pages(1));
        assert_eq!(action(press(KeyCode::PageDown)), Action::Pages(1));
        assert_eq!(action(press(KeyCode::PageUp)), Action::Pages(-1));
        assert_eq!(action(press(KeyCode::Char('b'))), Action::Pages(-1));
        assert_eq!(action(press(KeyCode::Home)), Action::Top);
        assert_eq!(action(press(KeyCode::Char('g'))), Action::Top);
        assert_eq!(action(press(KeyCode::End)), Action::Bottom);
        assert_eq!(action(press(KeyCode::Char('G'))), Action::Bottom);
        assert_eq!(action(press(KeyCode::Char('q'))), Action::Quit);
        assert_eq!(action(press(KeyCode::Esc)), Action::Quit);
        assert_eq!(
            action(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Action::Quit
        );
        assert_eq!(action(press(KeyCode::Char('x'))), Action::Ignore);
    }

    #[test]
    fn the_wheel_scrolls_three_lines_a_notch_and_stops_at_both_ends() {
        let at = |kind| MouseEvent {
            kind,
            column: 5,
            row: 2,
            modifiers: KeyModifiers::NONE,
        };
        let text = (0..100).map(|n| format!("line {n}\n")).collect::<String>();
        let mut view = View::new(&text, 80, 11);
        assert_eq!(view.top, 0, "opens at the top");

        assert!(view.apply(wheel(at(MouseEventKind::ScrollDown))));
        assert_eq!(view.top, 3);
        view.apply(wheel(at(MouseEventKind::ScrollUp)));
        view.apply(wheel(at(MouseEventKind::ScrollUp)));
        assert_eq!(view.top, 0, "stops at the top");
        for _ in 0..100 {
            view.apply(wheel(at(MouseEventKind::ScrollDown)));
        }
        assert_eq!(view.top, view.max_top(), "stops at the bottom");

        let top = view.top;
        view.apply(wheel(at(MouseEventKind::Down(event::MouseButton::Left))));
        assert_eq!(view.top, top, "a click is not a scroll");
    }

    #[test]
    fn the_scrollbar_only_reaches_an_end_when_the_text_does() {
        assert_eq!(scrollbar(10, 10, 0), None);
        assert_eq!(scrollbar(5, 10, 0), None);

        let at = |top| scrollbar(100, 10, top).unwrap();
        let thumb_start = |cells: &[bool]| cells.iter().position(|c| *c).unwrap();
        assert_eq!(thumb_start(&at(0)), 0);
        assert_eq!(thumb_start(&at(1)), 1);
        assert_eq!(thumb_start(&at(89)), 8);
        assert_eq!(thumb_start(&at(90)), 9);
        assert_eq!(at(0).iter().filter(|c| **c).count(), 1);
    }

    #[test]
    fn the_status_line_says_where_you_are_and_what_is_left() {
        let text = (1..=50).map(|n| format!("l{n}\n")).collect::<String>();
        let mut view = View::new(&text, 100, 11);
        let top = status_line(&view, 100);
        assert!(top.starts_with(" 1-10 of 50   More below"), "{top}");
        assert!(top.contains("q quit"), "{top}");
        assert_eq!(top.chars().count(), 99);

        view.apply(Action::Bottom);
        let end = status_line(&view, 100);
        assert!(end.starts_with(" 41-50 of 50   End"), "{end}");

        // A narrow terminal loses the key list before it loses the position.
        let narrow = status_line(&view, 20);
        assert_eq!(narrow.chars().count(), 19);
        assert!(narrow.starts_with(" 41-50 of 50   End"), "{narrow}");
    }

    #[test]
    fn drawing_writes_the_rows_the_bar_and_the_status() {
        let text = (1..=40).map(|n| format!("row {n}\n")).collect::<String>();
        let view = View::new(&text, 40, 6);
        let mut out = Vec::new();
        draw(&mut out, &view, 40, 6).unwrap();
        let drawn = String::from_utf8_lossy(&out);
        assert!(drawn.contains("row 1"), "{drawn}");
        assert!(drawn.contains("row 5"), "{drawn}");
        assert!(!drawn.contains("row 6\u{1b}"), "{drawn}");
        assert!(drawn.contains('█'), "{drawn}");
        assert!(drawn.contains("More below"), "{drawn}");
    }
}
