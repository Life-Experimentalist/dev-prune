// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

//! Terminal hyperlinks (OSC 8).
//!
//! A terminal that does not know the sequence is meant to swallow it, and not all of them
//! do, so a link is only written to a terminal known to draw one. Everything else gets the
//! same visible text, which for an address is the whole address: nothing is ever hidden
//! behind a label that a reader cannot check.

use crate::constants;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::Rect;
use std::io::IsTerminal;
use std::num::NonZeroU16;

/// Ends a link.
const CLOSE: &str = "\x1b]8;;\x1b\\";

/// Starts a link to `url`. The shared `id` is what makes a terminal treat text written one
/// cell at a time as a single link, so hovering underlines all of it rather than a letter.
fn open(url: &str) -> String {
    format!("\x1b]8;id={};{url}\x1b\\", constants::APP_NAME)
}

/// `text`, clickable through to `url` when `linked`, and untouched otherwise.
pub fn link(linked: bool, url: &str, text: &str) -> String {
    if linked {
        format!("{}{text}{CLOSE}", open(url))
    } else {
        text.to_string()
    }
}

/// Whether `text` is a web address and nothing else.
pub fn is_address(text: &str) -> bool {
    text.starts_with("https://") && !text.contains(char::is_whitespace)
}

/// `text` as it is printed on a line: an address becomes a link to itself, anything else
/// is left as it is.
pub fn address(linked: bool, text: &str) -> String {
    if is_address(text) {
        link(linked, text, text)
    } else {
        text.to_string()
    }
}

/// Whether stdout is a terminal that draws links. False for every pipe, redirect, CI log
/// and `--json` consumer.
pub fn stdout_draws_links() -> bool {
    std::io::stdout().is_terminal() && environment_draws_links(|name| std::env::var(name).ok())
}

/// The environment's half of [`stdout_draws_links`], apart so it can be tested without a
/// terminal. An allowlist: guessing wrong the other way prints control characters.
fn environment_draws_links(var: impl Fn(&str) -> Option<String>) -> bool {
    if let Some(forced) = var(constants::ENV_FORCE_HYPERLINK) {
        return forced != "0";
    }
    if var("TERM").as_deref() == Some("dumb") {
        return false;
    }
    constants::HYPERLINK_TERMINAL_MARKERS
        .iter()
        .any(|name| var(name).is_some())
        || var("TERM_PROGRAM")
            .is_some_and(|p| constants::HYPERLINK_TERM_PROGRAMS.contains(&p.as_str()))
        // GNOME Terminal and the other VTE terminals draw links from 0.50.
        || var("VTE_VERSION")
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|v| v >= 5000)
}

/// The parts of the one-line credit that lead somewhere, longest first.
fn credit_links() -> [(&'static str, &'static str); 3] {
    [
        (constants::ATTRIBUTION_REPO, constants::REPO_URL),
        (constants::AUTHOR, constants::PORTFOLIO_URL),
        (constants::APP_NAME, constants::HOMEPAGE_URL),
    ]
}

/// [`constants::ATTRIBUTION_LINE`] with its name, author and address made clickable.
///
/// Worked from the line rather than rebuilt beside it, so a fork that rewrites the credit
/// gets its own words back: a part that is no longer there is simply not linked.
pub fn credit(linked: bool) -> String {
    let line = constants::ATTRIBUTION_LINE;
    if !linked {
        return line.to_string();
    }
    let mut spans: Vec<(usize, usize, &str)> = Vec::new();
    for (text, url) in credit_links() {
        let free = |at: usize| {
            spans
                .iter()
                .all(|(start, end, _)| at + text.len() <= *start || at >= *end)
        };
        if let Some((at, _)) = line.match_indices(text).find(|(at, _)| free(*at)) {
            spans.push((at, at + text.len(), url));
        }
    }
    spans.sort_unstable_by_key(|(start, _, _)| *start);

    let mut out = String::new();
    let mut done = 0;
    for (start, end, url) in spans {
        out.push_str(&line[done..start]);
        out.push_str(&link(true, url, &line[start..end]));
        done = end;
    }
    out.push_str(&line[done..]);
    out
}

/// Make every drawn copy of `text` inside `area` a link to `url`.
///
/// Done to the finished frame rather than put into a `Span`, because ratatui measures an
/// escape sequence as visible characters and lays the whole line out wrong. Only whole
/// addresses match, so one that is the start of a longer one, or one cut off by the edge
/// of the screen, is left alone instead of being linked somewhere it does not say.
pub fn link_cells(buf: &mut Buffer, area: Rect, text: &str, url: &str) {
    let wanted: Vec<char> = text.chars().collect();
    let Ok(len) = u16::try_from(wanted.len()) else {
        return;
    };
    let area = area.intersection(buf.area);
    if len == 0 || len > area.width {
        return;
    }
    let continues = |buf: &Buffer, x: u16, y: u16| {
        let mut chars = buf[(x, y)].symbol().chars();
        matches!(
            (chars.next(), chars.next()),
            (Some(c), None) if c.is_ascii_alphanumeric() || "/-_?=&%#".contains(c)
        )
    };
    for y in area.top()..area.bottom() {
        for x in area.left()..=area.right() - len {
            let drawn = (x..).zip(&wanted).all(|(at, c)| {
                let mut chars = buf[(at, y)].symbol().chars();
                chars.next() == Some(*c) && chars.next().is_none()
            });
            if !drawn
                || (x > area.left() && continues(buf, x - 1, y))
                || (x + len < area.right() && continues(buf, x + len, y))
            {
                continue;
            }
            for at in x..x + len {
                let cell = &mut buf[(at, y)];
                let symbol = link(true, url, cell.symbol());
                cell.set_symbol(&symbol);
                // The width ratatui would measure counts the sequence as text, and it
                // would then skip redrawing the cells that follow.
                cell.set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
            }
        }
    }
}

/// Link the credit line wherever a finished frame shows it.
pub fn link_credit_cells(buf: &mut Buffer) {
    let line: Vec<char> = constants::ATTRIBUTION_LINE.chars().collect();
    let area = buf.area;
    for y in area.top()..area.bottom() {
        let shown: String = (area.left()..area.right())
            .map(|x| buf[(x, y)].symbol())
            .collect();
        // The first few words are enough to know the row: a narrow screen cuts the end.
        let lead: String = line.iter().take(24).collect();
        if !shown.contains(&lead) {
            continue;
        }
        let row = Rect::new(area.x, y, area.width, 1);
        for (text, url) in credit_links() {
            link_cells(buf, row, text, url);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;

    fn environment(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    /// What the reader sees: the drawn symbols with every link sequence taken out.
    fn visible(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find("\x1b]8;") {
            out.push_str(&rest[..at]);
            let after = &rest[at..];
            let end = after.find("\x1b\\").expect("an unterminated link");
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        out
    }

    #[test]
    fn only_a_terminal_known_to_draw_links_is_sent_them() {
        assert!(!environment_draws_links(environment(&[])));
        assert!(!environment_draws_links(environment(&[(
            "TERM",
            "xterm-256color"
        )])));
        assert!(environment_draws_links(environment(&[(
            "WT_SESSION",
            "abc"
        )])));
        assert!(environment_draws_links(environment(&[(
            "TERM_PROGRAM",
            "vscode"
        )])));
        assert!(!environment_draws_links(environment(&[(
            "TERM_PROGRAM",
            "Apple_Terminal"
        )])));
        assert!(environment_draws_links(environment(&[(
            "VTE_VERSION",
            "7600"
        )])));
        assert!(!environment_draws_links(environment(&[(
            "VTE_VERSION",
            "4400"
        )])));
        assert!(!environment_draws_links(environment(&[
            ("TERM", "dumb"),
            ("WT_SESSION", "abc")
        ])));
    }

    #[test]
    fn the_override_beats_what_the_terminal_says_either_way() {
        assert!(environment_draws_links(environment(&[(
            "FORCE_HYPERLINK",
            "1"
        )])));
        assert!(!environment_draws_links(environment(&[
            ("FORCE_HYPERLINK", "0"),
            ("WT_SESSION", "abc")
        ])));
    }

    #[test]
    fn nothing_is_added_where_links_are_not_drawn() {
        assert_eq!(link(false, "https://example.test", "here"), "here");
        assert_eq!(credit(false), constants::ATTRIBUTION_LINE);
    }

    #[test]
    fn the_credit_keeps_its_words_and_links_three_of_them() {
        let linked = credit(true);
        assert_eq!(visible(&linked), constants::ATTRIBUTION_LINE);
        for (text, url) in credit_links() {
            assert!(
                linked.contains(&link(true, url, text)),
                "{text} does not lead to {url}: {linked:?}"
            );
        }
    }

    #[test]
    fn a_drawn_address_is_linked_and_a_longer_one_that_starts_with_it_is_not() {
        let area = Rect::new(0, 0, 40, 2);
        let mut buf = Buffer::empty(area);
        buf.set_string(2, 0, "https://a.test/x", Style::default());
        buf.set_string(2, 1, "https://a.test/x/releases", Style::default());

        link_cells(&mut buf, area, "https://a.test/x", "https://a.test/x");

        assert_eq!(
            buf[(2, 0)].symbol(),
            link(true, "https://a.test/x", "h").as_str()
        );
        assert_eq!(buf[(2, 1)].symbol(), "h");
    }

    #[test]
    fn the_credit_is_linked_where_a_frame_draws_it() {
        let area = Rect::new(0, 0, 100, 2);
        let mut buf = Buffer::empty(area);
        buf.set_string(0, 0, "dev-prune status", Style::default());
        buf.set_string(1, 1, constants::ATTRIBUTION_LINE, Style::default());

        link_credit_cells(&mut buf);

        assert_eq!(buf[(0, 0)].symbol(), "d", "a title is not the credit");
        assert_eq!(
            buf[(1, 1)].symbol(),
            link(true, constants::HOMEPAGE_URL, "d").as_str()
        );
        let row: String = (0..100).map(|x| buf[(x, 1)].symbol()).collect();
        assert!(row.contains(constants::PORTFOLIO_URL));
        assert!(row.contains(constants::REPO_URL));
        assert_eq!(visible(&row).trim(), constants::ATTRIBUTION_LINE);
    }
}
