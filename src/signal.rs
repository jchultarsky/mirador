//! Status rows: a mark, a name, what is true of it, and how old that is.
//!
//! The look `horizon` and `git` share, kept here so they cannot drift apart:
//!
//! ```text
//! ● printer  up                20s ago
//! ▲ trove    error 502         20s ago
//! ✗ nas      down 14m          10s ago
//! ```
//!
//! **Colour is never the only signal.** Each mark has a shape of its own and
//! the state is said in words beside it, so a row reads the same in one colour,
//! to a colour-blind reader, or in a screenshot printed grey. The marks are
//! plain symbols rather than emoji: they take the theme's colours, and they
//! measure the one cell they draw (invariant 10).

use std::time::Duration;

use jiff::Timestamp;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::grid::{Align, Column, GUTTER, Grid, Width, cell_width};
use crate::theme::Theme;

/// What a row's mark says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// As it should be.
    Good,
    /// Worth a look, and not broken.
    Attention,
    /// Broken.
    Bad,
    /// Not known, or there is nothing to say.
    Unknown,
    /// What the panel is about, rather than a judgement of it.
    Subject,
}

impl Mark {
    /// The symbol, a different shape for each.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Good => "●",
            Self::Attention => "▲",
            Self::Bad => "✗",
            Self::Unknown => "–",
            Self::Subject => "◆",
        }
    }

    /// The colour of the symbol.
    pub fn color(self, theme: &Theme) -> Color {
        match self {
            Self::Good => theme.success,
            Self::Attention => theme.warning,
            Self::Bad => theme.error,
            Self::Unknown => theme.muted,
            Self::Subject => theme.accent,
        }
    }

    /// The colour of the words beside it: the symbol's, except that a subject
    /// is body text.
    pub fn text_color(self, theme: &Theme) -> Color {
        match self {
            Self::Subject => theme.text,
            _ => self.color(theme),
        }
    }
}

/// One row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub mark: Mark,
    /// What the row is about.
    pub name: String,
    /// What is true of it, in words.
    pub state: String,
    /// How long ago that was found out, or empty.
    pub age: String,
}

/// The rows as lines no wider than `width`, in columns sized once for all of
/// them (invariant 5).
///
/// The name takes its own width and the state follows it, so the two read
/// together however wide the panel is; the age sits at the right edge. As the
/// panel narrows the ages go first, all at once, then the name gives way to
/// the state, which is the part the reader came for.
pub fn lines(rows: &[Row], width: u16, theme: &Theme) -> Vec<Line<'static>> {
    let widest =
        |text: fn(&Row) -> &str| rows.iter().map(|r| cell_width(text(r))).max().unwrap_or(0);
    let name = widest(|r| &r.name);
    let state = widest(|r| &r.state);
    let age = widest(|r| &r.age);

    let mark = 1 + GUTTER;
    let room = width.saturating_sub(mark);
    let both = name.saturating_add(GUTTER).saturating_add(state);
    // A second blank after the name, where there is one to spare: one alone
    // runs `ember trove error 502` together.
    let spaced = both.saturating_add(1);
    let aged = age > 0 && spaced.saturating_add(GUTTER).saturating_add(age) <= room;
    let name = if spaced <= room {
        name.saturating_add(1)
    } else if both <= room {
        name
    } else {
        // A third is the least a name keeps, so the rows can still be told
        // apart when a state is long.
        let left = room.saturating_sub(GUTTER).saturating_sub(state);
        name.min(left.max(room / 3))
    };

    let column = |width, align| Column {
        label: "",
        width,
        align,
        min_total: 0,
    };
    let mut columns = vec![
        column(Width::Fixed(1), Align::Left),
        column(Width::Fixed(name), Align::Left),
        column(Width::Flex(1), Align::Left),
    ];
    if aged {
        columns.push(column(Width::Fixed(age), Align::Right));
    }
    let grid = Grid::new(&columns, width);
    rows.iter()
        .map(|row| {
            grid.row(&[
                Span::styled(
                    row.mark.symbol(),
                    Style::default().fg(row.mark.color(theme)),
                ),
                Span::styled(row.name.as_str(), Style::default().fg(theme.text)),
                Span::styled(
                    row.state.as_str(),
                    Style::default().fg(row.mark.text_color(theme)),
                ),
                Span::styled(row.age.as_str(), Style::default().fg(theme.muted)),
            ])
        })
        .collect()
}

/// The time from `at` to `now`, or none if the clock was set back between them.
///
/// Wall-clock times rather than `Instant`, which on macOS stops while the
/// machine sleeps: a check from before the lid closed would read `20s ago`.
pub fn elapsed(at: Timestamp, now: Timestamp) -> Duration {
    Duration::try_from(now.duration_since(at)).unwrap_or_default()
}

/// How long ago something was, in steps of ten seconds under a minute, so a
/// row says it is being kept up without ticking every second.
pub fn ago(age: Duration) -> String {
    match age.as_secs() {
        0..10 => "just now".to_string(),
        secs @ 10..60 => format!("{}s ago", secs / 10 * 10),
        secs @ 60..3_600 => format!("{}m ago", secs / 60),
        secs @ 3_600..86_400 => format!("{}h ago", secs / 3_600),
        secs => format!("{}d ago", secs / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKS: [Mark; 5] = [
        Mark::Good,
        Mark::Attention,
        Mark::Bad,
        Mark::Unknown,
        Mark::Subject,
    ];

    fn row(mark: Mark, name: &str, state: &str, age: &str) -> Row {
        Row {
            mark,
            name: name.into(),
            state: state.into(),
            age: age.into(),
        }
    }

    fn sample() -> Vec<Row> {
        vec![
            row(Mark::Good, "printer", "up", "20s ago"),
            row(Mark::Attention, "日本語", "error 502", "just now"),
            row(Mark::Bad, "nas", "down 2h 5m", "10s ago"),
        ]
    }

    fn drawn(rows: &[Row], width: u16) -> Vec<String> {
        lines(rows, width, &Theme::default())
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// A glyph that measures one and draws two shunts every column after it,
    /// and two marks of one shape would leave colour to tell them apart.
    #[test]
    fn every_mark_is_one_cell_and_a_shape_of_its_own() {
        let mut symbols: Vec<&str> = MARKS.iter().map(|m| m.symbol()).collect();
        for symbol in &symbols {
            assert_eq!(cell_width(symbol), 1, "{symbol:?} must measure one cell");
        }
        symbols.sort_unstable();
        symbols.dedup();
        assert_eq!(symbols.len(), MARKS.len(), "two marks share a symbol");
    }

    #[test]
    fn the_columns_line_up_and_the_age_sits_at_the_edge() {
        assert_eq!(
            drawn(&sample(), 34),
            [
                "● printer  up              20s ago",
                "▲ 日本語   error 502      just now",
                "✗ nas      down 2h 5m      10s ago",
            ]
        );
    }

    /// The ages go first and together, then the name gives way, and what is
    /// cut says so.
    #[test]
    fn a_narrow_panel_keeps_the_state_longest() {
        let rows = [
            row(Mark::Good, "printer", "up", "20s ago"),
            row(Mark::Bad, "nas", "down 14m", "just now"),
        ];
        assert_eq!(
            drawn(&rows, 20),
            ["● printer  up       ", "✗ nas      down 14m "]
        );
        assert_eq!(drawn(&rows, 15), ["● pri… up      ", "✗ nas  down 14m"]);
    }

    #[test]
    fn no_row_is_wider_than_the_width_it_was_given() {
        for width in 0..=120 {
            for line in lines(&sample(), width, &Theme::default()) {
                assert!(
                    line.width() <= usize::from(width),
                    "{line} is wider than {width}"
                );
            }
        }
    }

    #[test]
    fn an_age_moves_in_steps_and_not_every_second() {
        let ago = |secs| ago(Duration::from_secs(secs));
        assert_eq!(ago(0), "just now");
        assert_eq!(ago(9), "just now");
        assert_eq!(ago(10), "10s ago");
        assert_eq!(ago(59), "50s ago");
        assert_eq!(ago(60), "1m ago");
        assert_eq!(ago(3_599), "59m ago");
        assert_eq!(ago(3_600), "1h ago");
        assert_eq!(ago(86_400), "1d ago");
    }

    #[test]
    fn a_clock_set_back_is_no_time_at_all() {
        let now = Timestamp::from_second(1_000).unwrap();
        let later = Timestamp::from_second(1_030).unwrap();
        assert_eq!(elapsed(now, later), Duration::from_secs(30));
        assert_eq!(elapsed(later, now), Duration::ZERO);
    }
}
