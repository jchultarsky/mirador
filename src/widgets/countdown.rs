//! The countdown: a list of named future dates and how far off each is.
//!
//! A lookout also keeps an eye on what is coming. This panel answers one
//! question for each date the reader names — how many days are left — and
//! says it plainly: the label, the days, and the date itself. Nothing here is
//! fetched, computed from anywhere but the reader's own file and today's
//! date, or notified about. It is the quietest panel in the dashboard.
//!
//! The list lives in a data file, `countdown.toml`, seeded from
//! `[countdown].entries` on the first run and the truth after that — the same
//! arrangement as the horizon and the world clocks, and for the same reason:
//! mirador never rewrites the config, so a list kept there could only ever be
//! changed in an editor. Hand-edits to `countdown.toml` stick; a restart picks
//! them up, because the file is read once when the panel is built.
//!
//! The days are whole calendar days between today and the date, in the
//! system's own zone, so a date rolls over at the reader's midnight and not
//! at anyone else's. A date that has passed says so rather than counting
//! backwards into a negative that means nothing.

use std::path::PathBuf;
use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use serde::{Deserialize, Serialize};

use crate::config::{CountdownConfig, CountdownEntry};
use crate::frame::FRAME_HEIGHT;
use crate::grid;
use crate::panel::{Panel, RenderContext};
use crate::theme::Theme;

/// An entry as the data file holds it.
///
/// Lenient on purpose, unlike [`CountdownEntry`]: the config refuses unknown
/// keys so a typo there is caught, but a data file the reader may have
/// hand-edited ignores what it does not know rather than refusing to start.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
struct FileEntry {
    /// What to call it on the panel's row.
    label: String,
    /// The date it counts down to, written `YYYY-MM-DD`.
    date: String,
}

/// The countdown file's shape. Owned when read and borrowed when written, so
/// a save does not copy the list to serialise it — the same trick the horizon
/// and the clock zones use.
#[derive(Debug, Default, Serialize, Deserialize)]
struct CountdownFile<L = Vec<FileEntry>> {
    #[serde(default)]
    entries: L,
}

/// The countdown file's header, and what its errors call it.
const COUNTDOWN_FILE: crate::store::TomlFile = crate::store::TomlFile {
    what: "the countdown",
    header: "# mirador countdown. Safe to edit by hand.\n\
             # Each entry is a label and a date. `[countdown].entries` in\n\
             # your config seeds this on a first run and is not read again.",
    format: 1,
};

/// The countdowns on the panel's rows, in order, from the countdown file.
#[derive(Debug)]
struct CountdownList {
    path: PathBuf,
    entries: Vec<FileEntry>,
    /// Set when the list was seeded from the config and not yet written, so
    /// the seed goes out once and the reader has a file to edit.
    dirty: bool,
    /// Why the last save failed, if it did — the counter's `unsaved!`.
    last_error: Option<String>,
}

impl CountdownList {
    /// Load from `path`, falling back to `seed` when the file does not exist.
    fn load(path: impl Into<PathBuf>, seed: &[CountdownEntry]) -> anyhow::Result<Self> {
        let path = path.into();
        let (entries, dirty) = match COUNTDOWN_FILE.read::<CountdownFile>(&path)? {
            Some(file) => (file.entries, false),
            // Seeded, and marked dirty so the seed is written out once.
            None => (
                seed.iter()
                    .map(|e| FileEntry {
                        label: e.label.clone(),
                        date: e.date.clone(),
                    })
                    .collect(),
                !seed.is_empty(),
            ),
        };
        Ok(Self {
            path,
            entries,
            dirty,
            last_error: None,
        })
    }

    fn entries(&self) -> &[FileEntry] {
        &self.entries
    }

    /// Write atomically if there are pending changes.
    fn save(&mut self) -> anyhow::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        COUNTDOWN_FILE.write(
            &self.path,
            &CountdownFile {
                entries: self.entries.as_slice(),
            },
        )?;
        self.dirty = false;
        Ok(())
    }

    fn save_reporting(&mut self) {
        crate::store::report(self.save(), &mut self.last_error);
    }
}

/// The countdown panel.
#[derive(Debug)]
pub struct CountdownPanel {
    /// The entries and the file they came from.
    list: CountdownList,
    /// The date the rows were last drawn against. The days only move when the
    /// day turns, so `tick` repaints on the turn and not on the second.
    last_date: jiff::civil::Date,
}

impl CountdownPanel {
    pub fn new(config: CountdownConfig, path: PathBuf) -> anyhow::Result<Self> {
        let CountdownConfig { entries: seed, .. } = config;
        let mut list = CountdownList::load(path, &seed)?;
        // Persist the seed on the first run so there is a file to hand-edit.
        list.save_reporting();
        let today = today();
        Ok(Self {
            list,
            last_date: today,
        })
    }

    /// What the panel says when there is nothing to count, and where the file
    /// it would read is.
    fn empty_hint(&self) -> String {
        format!(
            "No dates to count down to. Name some in {}.",
            self.list.path.display()
        )
    }
}

/// Today's date in the system's own zone. The days are whole calendar days,
/// so the zone decides whose midnight rolls a date over, and it is the
/// reader's.
fn today() -> jiff::civil::Date {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .date()
}

/// How many days from `from` to `to`, negative when `to` has passed. Every
/// day jiff counts between two civil dates is a whole 24 hours, so the
/// duration is always a whole number of days and the division is exact.
fn days_between(from: jiff::civil::Date, to: jiff::civil::Date) -> i64 {
    let seconds = from.duration_until(to).as_secs_f64();
    (seconds / 86_400.0).round() as i64
}

/// The days left, said the way a person says it: `3 days`, `today`, `2 days
/// ago`. A date that is today is `today`, not `0 days`, because a countdown
/// that has arrived is the one thing worth saying plainly.
fn days_text(days: i64) -> String {
    match days {
        0 => "today".to_string(),
        1 => "1 day".to_string(),
        -1 => "1 day ago".to_string(),
        n if n > 0 => format!("{n} days"),
        n => format!("{} days ago", n.unsigned_abs()),
    }
}

/// One row: the label, the days left, and the date. Built as parts so a
/// narrow panel drops the date whole rather than having the terminal cut it,
/// and the days before that (invariant 19). A date that does not parse keeps
/// its row and says `–` for the days, which is the unknown, not a zero.
fn row(entry: &FileEntry, today: jiff::civil::Date, width: u16, theme: &Theme) -> Line<'static> {
    let (days, days_style) = match jiff::civil::Date::strptime("%Y-%m-%d", &entry.date) {
        Ok(target) => (
            days_text(days_between(today, target)),
            Style::default().fg(theme.accent),
        ),
        Err(_) => ("–".to_string(), Style::default().fg(theme.muted)),
    };
    let parts = vec![
        vec![Span::raw(entry.label.clone())],
        vec![Span::styled(format!("  {days}"), days_style)],
        vec![Span::styled(
            format!("  {}", entry.date),
            Style::default().fg(theme.muted),
        )],
    ];
    grid::assemble(parts, width)
}

impl Panel for CountdownPanel {
    fn title(&self) -> String {
        "Countdown".to_string()
    }

    fn counter(&self) -> Option<String> {
        // A failed save first: work the reader did by naming dates is lost if
        // it is not said. See the note on `TodoPanel::counter`.
        self.list
            .last_error
            .is_some()
            .then(|| "unsaved!".to_string())
    }

    fn tick(&mut self) -> bool {
        // The days move only when the day turns. Repaint on the turn, and not
        // on every tick, or the dashboard repaints for a panel that has nothing
        // new to say.
        let today = today();
        if today != self.last_date {
            self.last_date = today;
            return true;
        }
        false
    }

    fn max_height(&self) -> Option<u16> {
        // One row per date, and the frame. An empty list is not a list of no
        // rows: it says how to fill it, and that hint wraps, so the cap is
        // measured against the hint rather than pinned to the frame alone.
        if self.list.entries().is_empty() {
            let hint = self.empty_hint();
            let widest = hint.split(' ').map(grid::display_width).max().unwrap_or(1);
            let rows = grid::wrapped_height(&hint, u16::try_from(widest).unwrap_or(u16::MAX));
            return Some(rows.saturating_add(FRAME_HEIGHT));
        }
        let rows = u16::try_from(self.list.entries().len()).unwrap_or(u16::MAX);
        Some(rows.saturating_add(FRAME_HEIGHT))
    }

    fn refresh_interval(&self) -> Duration {
        // The days change once a day, at the reader's midnight. Looking once a
        // minute is sooner than the change can be missed by, and costs nothing
        // a second would not.
        Duration::from_secs(60)
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = ctx.theme;
        let entries = self.list.entries();
        if entries.is_empty() {
            // Prose in a panel of several rows, so wrapped into them, and the
            // last row says so if they run out (invariant 19).
            let text = grid::fitted_rows(&self.empty_hint(), area, false);
            frame.render_widget(
                Paragraph::new(text).style(Style::default().fg(theme.muted)),
                area,
            );
            return;
        }
        let today = today();
        self.last_date = today;
        let lines: Vec<Line> = entries
            .iter()
            .map(|entry| row(entry, today, area.width, theme))
            .collect();
        frame.render_widget(Paragraph::new(lines), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;

    fn drawn(panel: &mut CountdownPanel, width: u16, height: u16) -> Vec<String> {
        crate::widgets::testing::rows(&crate::widgets::testing::rendered(panel, width, height))
    }

    /// The days are said the way a person says them: `today` for the day that
    /// has arrived, `1 day` and `3 days` for the future, `N days ago` for the
    /// past. A countdown that has arrived is the one thing worth saying plainly.
    #[test]
    fn the_days_are_said_the_way_a_person_says_them() {
        assert_eq!(days_text(0), "today");
        assert_eq!(days_text(1), "1 day");
        assert_eq!(days_text(3), "3 days");
        assert_eq!(days_text(-1), "1 day ago");
        assert_eq!(days_text(-5), "5 days ago");
    }

    /// The days between two dates are whole calendar days, counted in the
    /// direction asked, and nothing on the same day.
    #[test]
    fn the_days_between_are_whole_calendar_days() {
        let from = jiff::civil::date(2026, 12, 28);
        let to = jiff::civil::date(2027, 1, 1);
        assert_eq!(days_between(from, to), 4);
        assert_eq!(days_between(to, from), -4);
        assert_eq!(days_between(from, from), 0);
    }

    /// A row carries the label and the date, and a date that does not parse
    /// keeps its row and says `–` for the days, which is the unknown rather
    /// than a zero.
    #[test]
    fn a_row_says_the_label_the_days_and_the_date() {
        let dir = TempDir::new("countdown-rows");
        let config = CountdownConfig {
            entries: vec![
                CountdownEntry {
                    label: "New Year".into(),
                    date: "2027-01-01".into(),
                },
                CountdownEntry {
                    label: "Bad".into(),
                    date: "not-a-date".into(),
                },
            ],
            file: None,
        };
        let mut panel = CountdownPanel::new(config, dir.join("countdown.toml")).unwrap();
        let rows = drawn(&mut panel, 60, 10);
        let row = rows
            .iter()
            .find(|r| r.contains("New Year"))
            .expect("the row is drawn");
        assert!(
            row.contains("2027-01-01"),
            "the date is on the row: {row:?}"
        );
        let bad = rows
            .iter()
            .find(|r| r.contains("Bad"))
            .expect("the bad row is drawn");
        assert!(
            bad.contains('\u{2013}'),
            "an unparseable date says the unknown: {bad:?}"
        );
    }

    /// The first run seeds the file from the config, so there is something to
    /// hand-edit; the file is the truth after that.
    #[test]
    fn the_first_run_seeds_the_file_from_the_config() {
        let dir = TempDir::new("countdown-seed");
        let path = dir.join("countdown.toml");
        let config = CountdownConfig {
            entries: vec![CountdownEntry {
                label: "New Year".into(),
                date: "2027-01-01".into(),
            }],
            file: None,
        };
        let _panel = CountdownPanel::new(config, path.clone()).unwrap();
        let file = std::fs::read_to_string(&path).expect("the seed was written");
        assert!(
            file.contains("New Year"),
            "the seed is in the file: {file:?}"
        );
    }
}
