//! AI limits: how much of each plan's allowance is used, how much of its time
//! has gone, and when it comes back.
//!
//! "What compute is available", asked of the compute that is rented by the
//! week. The figure that answers it is not the percentage alone: 81% used is
//! trouble on a Monday and nothing on the last day, so every row puts the
//! share of the window that has passed beside the share that is spent.
//!
//! [`crate::limits`] does the asking. This file draws the answers, and holds
//! to three rules about them:
//!
//! - **An old figure does not pass for a current one.** A source that stops
//!   answering keeps its last figures, muted, with their age; and once a
//!   window's reset has passed, its figure is dropped, because it describes a
//!   window that is over.
//! - **A figure a source does not give is `–`, never 0%.**
//! - **It does not raise the status-bar alert.** That line is for what gets
//!   worse in the next few minutes, and a weekly limit at 96% would light it
//!   for days. A limit running out, and coming back, go in the watch log.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::chart::{draw_notice, meter_line};
use crate::config::LimitsConfig;
use crate::frame::{Binding, FRAME_HEIGHT};
use crate::grid::{Column, Grid, assemble, truncate};
use crate::keymap::{KeysConfig, Meta, PanelKeymap};
use crate::limits::{Failure, Limit, Source};
use crate::panel::{KeyOutcome, Panel, RenderContext};
use crate::theme::Theme;

/// The shortest time between two readings, whatever the config says. Each one
/// starts a program, and Anthropic's documentation says the endpoint behind
/// `/usage` is itself rate limited.
const MIN_REFRESH_MINUTES: u64 = 5;

/// The longest: a day. A figure older than that is no guide to a limit.
const MAX_REFRESH_MINUTES: u64 = 24 * 60;

/// The meter goes first as the panel narrows, since the figure beside it says
/// the same thing; then the time gone, then the reset.
pub(crate) const COLUMNS: &[Column] = &[
    Column::flex("limit", 1),
    Column::fixed("used", 4).right(),
    Column::fixed("", METER_WIDTH).drops_below(46),
    Column::fixed("time gone", 9).right().drops_below(35),
    Column::fixed("resets", 7).right().drops_below(25),
];

const METER_WIDTH: u16 = 10;

/// What one source has said so far.
#[derive(Debug, Clone, Default)]
struct Answer {
    /// The last limits it gave, and when.
    reading: Option<(Timestamp, Vec<Limit>)>,
    /// Why the latest attempt gave none.
    failure: Option<Failure>,
}

impl Answer {
    /// Whether the figures are too old, or too doubtful, to pass for current.
    fn is_stale(&self, now: Timestamp, interval: Duration) -> bool {
        self.failure.is_some()
            || self.reading.as_ref().is_some_and(|(at, _)| {
                now.as_second() - at.as_second() > 2 * interval.as_secs().cast_signed()
            })
    }
}

/// A source with the thread that asks it.
#[derive(Debug)]
struct Feed {
    source: Source,
    /// Whether to leave the source out when its program is not installed:
    /// true for a built-in one nobody configured, which is a tool the reader
    /// does not use rather than a fault to report.
    optional: bool,
    shared: Arc<Mutex<Answer>>,
    refresh: Arc<AtomicBool>,
    /// The answer as of the last tick, which is what is drawn.
    shown: Answer,
}

impl Feed {
    fn new(source: Source, optional: bool) -> Self {
        Self {
            source,
            optional,
            shared: Arc::default(),
            refresh: Arc::default(),
            shown: Answer::default(),
        }
    }

    fn is_absent(&self) -> bool {
        self.optional && self.shown.failure == Some(Failure::Missing)
    }

    /// The rows this source takes under its name: a failure, then its limits,
    /// or one line saying why there are none.
    fn body_rows(&self) -> usize {
        let limits = self.shown.reading.as_ref().map_or(0, |(_, l)| l.len());
        (limits + usize::from(self.shown.failure.is_some())).max(1)
    }
}

/// The AI limits panel.
#[derive(Debug)]
pub struct LimitsPanel {
    config: LimitsConfig,
    keys: PanelKeymap<LimitsAction>,
    feeds: Vec<Feed>,
    /// Bumped by every thread each time it has an answer.
    generation: Arc<AtomicU64>,
    seen: u64,
    stop: Arc<AtomicBool>,
    /// The time the panel is drawn for. Moved by `tick`, a minute at a time,
    /// because nothing here is shown finer than that.
    now: Timestamp,
    events: Vec<crate::watch::Event>,
}

/// The sources a config asks for, each with whether it is optional.
fn sources(config: &LimitsConfig) -> Vec<(Source, bool)> {
    let defaults = LimitsConfig::default();
    let built_in = config.sources.iter().filter_map(|id| match id.as_str() {
        "claude" => Some((
            Source::Claude {
                program: config.claude_program.clone(),
            },
            config.claude_program == defaults.claude_program,
        )),
        "codex" => Some((
            Source::Codex {
                program: config.codex_program.clone(),
            },
            config.codex_program == defaults.codex_program,
        )),
        _ => None,
    });
    let commands = config.commands.iter().map(|command| {
        (
            Source::Command {
                name: command.name.clone(),
                command: command.command.clone(),
            },
            false,
        )
    });
    built_in.chain(commands).collect()
}

impl LimitsPanel {
    /// Start a thread for each source and return immediately. One each, so a
    /// program that hangs holds up nobody else's figures.
    pub fn new(config: LimitsConfig) -> Self {
        let panel = Self::idle(config);
        let interval = panel.interval();
        for feed in &panel.feeds {
            let source = feed.source.clone();
            let shared = Arc::clone(&feed.shared);
            let refresh = Arc::clone(&feed.refresh);
            let generation = Arc::clone(&panel.generation);
            let stop = Arc::clone(&panel.stop);
            std::thread::Builder::new()
                .name("mirador-limits".into())
                .spawn(move || {
                    loop {
                        let answer = source.read(&stop);
                        if answer == Err(Failure::Stopped) {
                            break;
                        }
                        {
                            let mut slot = shared.lock().unwrap_or_else(PoisonError::into_inner);
                            match answer {
                                Ok(limits) => {
                                    slot.reading = Some((Timestamp::now(), limits));
                                    slot.failure = None;
                                }
                                // The last figures stay: old and marked old
                                // is more use than nothing.
                                Err(failure) => slot.failure = Some(failure),
                            }
                        }
                        generation.fetch_add(1, Ordering::Release);
                        let wake = || refresh.swap(false, Ordering::AcqRel);
                        if crate::poll::wait(interval, &stop, wake) == crate::poll::Wake::Stop {
                            break;
                        }
                    }
                })
                .expect("spawning a limits thread");
        }
        panel
    }

    /// The panel with its sources and nothing asking them.
    fn idle(config: LimitsConfig) -> Self {
        Self {
            keys: PanelKeymap::or_defaults("limits", ACTIONS, &config.keys),
            feeds: sources(&config)
                .into_iter()
                .map(|(source, optional)| Feed::new(source, optional))
                .collect(),
            config,
            generation: Arc::default(),
            seen: 0,
            stop: Arc::default(),
            now: Timestamp::now(),
            events: Vec::new(),
        }
    }

    /// Both built-in sources answered, one of them close to a limit, with no
    /// thread or program behind them, for the sweep and the dump.
    #[cfg(test)]
    pub(crate) fn canned(config: LimitsConfig) -> Self {
        let mut panel = Self::idle(config);
        let now = panel.now;
        let limit = |name: &str, used, minutes_left: i64, window| Limit {
            name: name.into(),
            used: Some(used),
            resets_at: Some(
                Timestamp::from_second(now.as_second() + minutes_left * 60 + 30).unwrap(),
            ),
            window_minutes: Some(window),
        };
        let answers = [
            vec![
                limit("5 hours", 4, 193, 300),
                limit("Week", 52, 1_093, 10_080),
                limit("Week, Fable", 81, 1_093, 10_080),
            ],
            vec![
                limit("5 hours", 35, 120, 300),
                limit("Week", 97, 6_048, 10_080),
            ],
        ];
        for (feed, limits) in panel.feeds.iter_mut().zip(answers) {
            feed.shown.reading = Some((now, limits));
        }
        panel
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(
            self.config
                .refresh_minutes
                .clamp(MIN_REFRESH_MINUTES, MAX_REFRESH_MINUTES)
                * 60,
        )
    }

    /// The sources there is something to say about.
    fn present(&self) -> impl Iterator<Item = &Feed> {
        self.feeds.iter().filter(|feed| !feed.is_absent())
    }

    /// Thresholds rather than a ramp, as the disk panel has it: most of a
    /// limit used is what it is for.
    fn colour(&self, used: u16, theme: &Theme) -> Color {
        let past = |line: u16| line > 0 && used >= line;
        if past(self.config.critical_above_pct) {
            theme.error
        } else if past(self.config.warn_above_pct) {
            theme.warning
        } else {
            theme.accent
        }
    }

    /// One limit as a row of the grid.
    fn limit_line(&self, limit: &Limit, stale: bool, grid: &Grid, theme: &Theme) -> Line<'static> {
        let muted = Style::default().fg(theme.muted);
        let used = limit.used.filter(|_| !limit.has_reset(self.now));
        let fill = match used {
            Some(used) if !stale => self.colour(used, theme),
            _ => theme.muted,
        };
        let percent = |figure: Option<u16>| figure.map_or_else(|| "–".into(), |f| format!("{f}%"));
        let resets = limit
            .resets_at
            .map_or_else(|| "–".into(), |at| until(self.now, at));
        let name = if stale {
            muted
        } else {
            Style::default().fg(theme.text)
        };
        let mut line = grid.row(&[
            Span::styled(limit.name.clone(), name),
            Span::styled(
                percent(used),
                Style::default().fg(fill).add_modifier(Modifier::BOLD),
            ),
            Span::raw(METER),
            Span::styled(percent(limit.time_gone(self.now)), muted),
            Span::styled(resets, muted),
        ]);
        // A grid cell has one style and a meter has two, so the grid places
        // the meter and it is coloured here. Searched from the right, where
        // no name a source gave can be mistaken for it.
        if let Some(cell) = line.spans.iter().rposition(|span| span.content == METER) {
            let meter = meter_line(used.unwrap_or(0), METER_WIDTH, fill, theme.track);
            line.spans.splice(cell..=cell, meter);
        }
        line
    }

    /// A source: its name, anything wrong, and its limits.
    fn feed_lines(
        &self,
        feed: &Feed,
        width: u16,
        grid: &Grid,
        theme: &Theme,
    ) -> Vec<Line<'static>> {
        let muted = Style::default().fg(theme.muted);
        let answer = &feed.shown;
        let stale = answer.is_stale(self.now, self.interval());

        let mut heading = vec![vec![Span::styled(
            crate::glyphs::utility(feed.source.name()),
            Style::default()
                .fg(theme.label)
                .add_modifier(Modifier::BOLD),
        )]];
        if let Some((at, _)) = answer.reading.as_ref().filter(|_| stale) {
            heading.push(vec![Span::styled(
                format!(" · {} old", span_of(self.now.as_second() - at.as_second())),
                muted,
            )]);
        }
        let mut lines = vec![assemble(heading, width)];

        let mut note = |text: &str, colour: Color| {
            lines.push(Line::from(Span::styled(
                truncate(text, usize::from(width)),
                Style::default().fg(colour),
            )));
        };
        match &answer.failure {
            Some(Failure::Said(why)) => note(why, theme.warning),
            Some(Failure::Missing) => note("Program not found", theme.warning),
            Some(Failure::Stopped) | None => match &answer.reading {
                None => note("Reading…", theme.muted),
                Some((_, limits)) if limits.is_empty() => {
                    note("No limits reported", theme.muted);
                }
                Some(_) => {}
            },
        }
        if let Some((_, limits)) = &answer.reading {
            lines.extend(
                limits
                    .iter()
                    .map(|limit| self.limit_line(limit, stale, grid, theme)),
            );
        }
        lines
    }

    /// Take the newest answers, and note any limit that ran out or came back.
    fn collect(&mut self) {
        for feed in &mut self.feeds {
            let fresh = feed
                .shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            self.events
                .extend(turns(feed.source.name(), &feed.shown, &fresh));
            feed.shown = fresh;
        }
    }
}

/// What the grid is given to place the meter by.
const METER: &str = "■■■■■■■■■■";

/// What happened between two answers that is worth a line in the watch log: a
/// limit reached, and one reached before that has come back. The first
/// answer is never news, or every start would announce the state of things.
fn turns(source: &str, before: &Answer, after: &Answer) -> Vec<crate::watch::Event> {
    let (Some((_, before)), Some((_, after))) = (&before.reading, &after.reading) else {
        return Vec::new();
    };
    let spent = |limit: &Limit| limit.used.map(|used| used >= 100);
    after
        .iter()
        .filter_map(|limit| {
            let earlier = before.iter().find(|old| old.name == limit.name)?;
            let text = match (spent(earlier)?, spent(limit)?) {
                (false, true) => format!("{source} limit reached: {}", limit.name),
                (true, false) => format!("{source} limit available again: {}", limit.name),
                _ => return None,
            };
            Some(crate::watch::Event::new("limits", text))
        })
        .collect()
}

/// How long until `at`, in at most seven cells.
fn until(now: Timestamp, at: Timestamp) -> String {
    let seconds = at.as_second() - now.as_second();
    if seconds <= 0 {
        "reset".into()
    } else {
        span_of(seconds)
    }
}

/// A length of time in its two largest units: `6d 23h`, `3h 13m`, `45m`.
fn span_of(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    let (days, hours, rest) = (minutes / 1_440, minutes / 60 % 24, minutes % 60);
    if days >= 100 {
        format!("{days}d")
    } else if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {rest}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        "<1m".into()
    }
}

impl Drop for LimitsPanel {
    /// See `Drop for StocksPanel`: a panel can be dropped without `shutdown`,
    /// and the picker rebuilding the dashboard does exactly that.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What this panel's keys do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitsAction {
    Refresh,
}

/// This panel's keys, under `[limits.keys]`.
pub const ACTIONS: &[Meta<LimitsAction>] = &[Meta {
    action: LimitsAction::Refresh,
    name: "refresh",
    defaults: &[(KeyCode::Char('r'), KeyModifiers::NONE)],
    label: "refresh",
    primary: true,
    joins: false,
    about: "ask for the limits now",
}];

/// `[limits.keys]` laid over [`ACTIONS`], or why it cannot be.
pub fn keymap(keys: &KeysConfig) -> Result<PanelKeymap<LimitsAction>, String> {
    PanelKeymap::new("limits", ACTIONS, keys)
}

impl Panel for LimitsPanel {
    fn title(&self) -> String {
        "AI limits".to_string()
    }

    fn bindings(&self) -> &[Binding] {
        self.keys.bindings()
    }

    fn set_keys(&mut self, config: &crate::config::Config) {
        self.keys = PanelKeymap::or_defaults("limits", ACTIONS, &config.limits.keys);
    }

    fn max_height(&self) -> Option<u16> {
        // A header, then each source's name and rows with a blank between.
        let rows: usize = self.present().map(|feed| feed.body_rows() + 2).sum();
        (rows > 0).then(|| FRAME_HEIGHT + u16::try_from(rows).unwrap_or(u16::MAX - FRAME_HEIGHT))
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_secs(1)
    }

    fn tick(&mut self) -> bool {
        let generation = self.generation.load(Ordering::Acquire);
        let now = Timestamp::now();
        let answered = generation != self.seen;
        if !answered && now.as_second() / 60 == self.now.as_second() / 60 {
            return false;
        }
        self.now = now;
        if answered {
            self.seen = generation;
            self.collect();
        }
        true
    }

    fn events(&mut self) -> Vec<crate::watch::Event> {
        std::mem::take(&mut self.events)
    }

    fn handle_key(&mut self, key: ratatui::crossterm::event::KeyEvent) -> KeyOutcome {
        if self.keys.action(key) == Some(LimitsAction::Refresh) {
            for feed in &self.feeds {
                feed.refresh.store(true, Ordering::Release);
            }
            return KeyOutcome::Consumed;
        }
        KeyOutcome::Ignored
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        let theme = ctx.theme;
        if area.width == 0 || area.height == 0 {
            return;
        }
        if self.present().next().is_none() {
            let lines = if self.feeds.is_empty() {
                ["No sources set", "See [limits] in the config"]
            } else {
                [
                    "Claude Code and Codex not found",
                    "[limits] can name another command",
                ]
            };
            draw_notice(frame, area, theme, &lines);
            return;
        }

        let grid = Grid::new(COLUMNS, area.width);
        let blocks: Vec<Vec<Line<'static>>> = self
            .present()
            .map(|feed| self.feed_lines(feed, area.width, &grid, theme))
            .collect();

        // The blank between sources is the first thing a short panel gives up.
        let height = usize::from(area.height);
        let rows: usize = 1 + blocks.iter().map(Vec::len).sum::<usize>();
        let spaced = rows + blocks.len() - 1 <= height;
        let mut lines = vec![grid.header(theme)];
        for (index, block) in blocks.into_iter().enumerate() {
            if spaced && index > 0 {
                lines.push(Line::default());
            }
            lines.extend(block);
        }
        // Nothing here scrolls, so rows that do not fit are counted instead
        // of vanishing: the one left out could be the one that matters.
        if lines.len() > height {
            let hidden = lines.len() - (height - 1);
            lines.truncate(height - 1);
            lines.push(Line::from(Span::styled(
                truncate(&format!("… {hidden} more rows"), usize::from(area.width)),
                Style::default().fg(theme.muted),
            )));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{render_in, screen};

    fn canned() -> LimitsPanel {
        LimitsPanel::canned(LimitsConfig::default())
    }

    fn after(panel: &LimitsPanel, minutes: i64) -> Timestamp {
        Timestamp::from_second(panel.now.as_second() + minutes * 60).unwrap()
    }

    #[test]
    fn a_row_says_how_much_is_used_and_how_much_time_has_gone() {
        assert_eq!(
            screen(&mut canned(), 50, 9),
            [
                "LIMIT            USED            TIME GONE  RESETS",
                "CLAUDE",
                "5 hours            4% ■■■■■■■■■■       35%  3h 13m",
                "Week              52% ■■■■■■■■■■       89% 18h 13m",
                "Week, Fable       81% ■■■■■■■■■■       89% 18h 13m",
                "",
                "CODEX",
                "5 hours           35% ■■■■■■■■■■       59%   2h 0m",
                "Week              97% ■■■■■■■■■■       39%   4d 4h",
            ]
        );
    }

    /// The meter's shape never changes, so its colours are what is read: how
    /// many cells are filled, and past which line.
    #[test]
    fn the_meter_fills_with_use_and_turns_at_the_thresholds() {
        let theme = Theme::default();
        let buffer = render_in(&mut canned(), 50, 9, &theme, true);
        let filled = |row: u16| {
            let cells: Vec<Color> = (22..32).map(|x| buffer[(x, row)].fg).collect();
            let count = cells.iter().filter(|fg| **fg != theme.track).count();
            (count, cells[0])
        };
        assert_eq!(filled(3), (5, theme.accent), "52%");
        assert_eq!(filled(4), (8, theme.warning), "81%");
        assert_eq!(filled(8), (9, theme.error), "97%");
    }

    /// Narrowing gives up the meter, then the time gone, then the reset, and
    /// never the figure.
    #[test]
    fn a_narrow_panel_keeps_the_figure_longest() {
        let row = |width| screen(&mut canned(), width, 9)[4].clone();
        assert!(row(46).contains('■'));
        assert!(!row(45).contains('■') && row(45).contains("89%"));
        assert!(!row(34).contains("89%") && row(34).contains("18h 13m"));
        assert_eq!(row(20), "Week, Fable      81%");
    }

    /// Rows past the bottom are counted, and the blank between sources goes
    /// before any of them does.
    #[test]
    fn rows_that_do_not_fit_are_counted() {
        assert!(!screen(&mut canned(), 50, 8).contains(&String::new()));
        assert_eq!(screen(&mut canned(), 50, 8)[7][..4], *"Week");
        assert_eq!(screen(&mut canned(), 50, 5)[4], "… 4 more rows");
    }

    /// A figure from a window that has ended is not today's figure.
    #[test]
    fn a_limit_past_its_reset_stops_claiming_a_figure() {
        let mut panel = canned();
        panel.now = after(&panel, 200);
        let row = &screen(&mut panel, 50, 9)[2];
        assert!(row.starts_with("5 hours             –"), "{row}");
        assert!(row.ends_with("reset"), "{row}");
        assert!(!row.contains('%'), "{row}");
    }

    /// Both ways a reading goes stale: nothing has arrived for two rounds, as
    /// after a night's sleep, and the last attempt failed. Either mutes the
    /// figures and dates them, and the failure says why.
    #[test]
    fn an_old_reading_is_dated_and_muted() {
        let theme = Theme::default();
        let figure =
            |panel: &mut LimitsPanel, row| render_in(panel, 50, 10, &theme, true)[(20, row)].fg;

        let mut panel = canned();
        assert_eq!(figure(&mut panel, 4), theme.warning);
        panel.now = after(&panel, 10);
        assert_eq!(screen(&mut panel, 50, 9)[1], "CLAUDE");
        panel.now = after(&panel, 1);
        assert_eq!(screen(&mut panel, 50, 9)[1], "CLAUDE · 11m old");
        assert_eq!(figure(&mut panel, 4), theme.muted);
        let name = render_in(&mut panel, 50, 10, &theme, true)[(0, 4)].fg;
        assert_eq!(name, theme.muted, "the whole row, not only its figure");

        let mut panel = canned();
        panel.feeds[0].shown.failure = Some(Failure::Said("offline".into()));
        let rows = screen(&mut panel, 50, 10);
        assert_eq!(rows[1], "CLAUDE · <1m old");
        assert_eq!(rows[2], "offline");
        assert!(rows[5].contains("81%"), "the last figures stay: {rows:?}");
        assert_eq!(figure(&mut panel, 5), theme.muted);
        assert_eq!(rows[7], "CODEX", "and the other source is untouched");
    }

    /// A tool nobody has is left out; a program the config names is not,
    /// because then it is a mistake to report.
    #[test]
    fn only_a_built_in_source_can_be_absent_in_silence() {
        let missing = |config: LimitsConfig| {
            let mut panel = LimitsPanel::canned(config);
            panel.feeds[1].shown = Answer {
                reading: None,
                failure: Some(Failure::Missing),
            };
            screen(&mut panel, 50, 10).join("\n")
        };
        assert!(!missing(LimitsConfig::default()).contains("CODEX"));
        let named = missing(LimitsConfig {
            codex_program: "codex.cmd".into(),
            ..LimitsConfig::default()
        });
        assert!(named.contains("CODEX\nProgram not found"), "{named}");
    }

    #[test]
    fn a_panel_with_nothing_to_show_says_why() {
        let mut panel = LimitsPanel::idle(LimitsConfig::default());
        assert!(screen(&mut panel, 50, 6).contains(&"Reading…".to_string()));
        for feed in &mut panel.feeds {
            feed.shown.failure = Some(Failure::Missing);
        }
        assert!(
            screen(&mut panel, 50, 6)
                .concat()
                .contains("Claude Code and Codex not found")
        );
        for feed in &mut panel.feeds {
            feed.shown = Answer {
                reading: Some((panel.now, Vec::new())),
                failure: None,
            };
        }
        assert!(screen(&mut panel, 50, 6).contains(&"No limits reported".to_string()));
        let mut none = LimitsPanel::idle(LimitsConfig {
            sources: Vec::new(),
            ..LimitsConfig::default()
        });
        assert!(screen(&mut none, 50, 6).concat().contains("No sources set"));
    }

    /// Running out is news and so is getting it back; a figure moving is not,
    /// nor is the first reading, nor a limit whose figure is not known.
    #[test]
    fn only_a_limit_running_out_or_coming_back_is_news() {
        let answer = |used| Answer {
            reading: Some((
                Timestamp::UNIX_EPOCH,
                vec![Limit {
                    name: "Week".into(),
                    used,
                    resets_at: None,
                    window_minutes: None,
                }],
            )),
            failure: None,
        };
        let news = |before: &Answer, used| {
            turns("Claude", before, &answer(used))
                .into_iter()
                .map(|event| event.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            news(&answer(Some(98)), Some(100)),
            ["Claude limit reached: Week"]
        );
        assert_eq!(
            news(&answer(Some(100)), Some(2)),
            ["Claude limit available again: Week"]
        );
        for (before, used) in [
            (answer(Some(40)), Some(99)),
            (answer(Some(100)), Some(101)),
            (answer(None), Some(100)),
            (answer(Some(100)), None),
            (Answer::default(), Some(100)),
        ] {
            let told = news(&before, used);
            assert!(told.is_empty(), "{told:?}");
        }
    }

    /// An answer reaches the screen through `tick`, and an idle tick inside
    /// the same minute asks for no repaint.
    #[test]
    fn a_tick_repaints_only_for_an_answer_or_a_new_minute() {
        let mut panel = LimitsPanel::idle(LimitsConfig::default());
        *panel.feeds[0].shared.lock().unwrap() = Answer {
            reading: Some((panel.now, Vec::new())),
            failure: None,
        };
        panel.generation.fetch_add(1, Ordering::Release);
        assert!(panel.tick());
        assert!(panel.feeds[0].shown.reading.is_some());

        panel.now = after(&panel, -1);
        assert!(panel.tick(), "the countdown has moved");
        // A minute can turn between two calls, so one of three must be quiet.
        assert!((0..3).any(|_| !panel.tick()));
    }

    #[test]
    fn the_panel_asks_for_the_height_its_rows_need() {
        let panel = canned();
        let height = panel.max_height().unwrap() - FRAME_HEIGHT;
        let rows = screen(&mut canned(), 50, height);
        assert_eq!(rows.len(), 9);
        assert!(rows[8].starts_with("Week"), "{rows:?}");
    }

    #[test]
    fn the_time_between_readings_is_bounded_both_ways() {
        let every = |refresh_minutes| {
            LimitsPanel::idle(LimitsConfig {
                refresh_minutes,
                ..LimitsConfig::default()
            })
            .interval()
        };
        assert_eq!(every(0), Duration::from_mins(5));
        assert_eq!(every(30), Duration::from_mins(30));
        assert_eq!(every(u64::MAX), Duration::from_hours(24));
    }

    #[test]
    fn every_key_the_panel_advertises_works() {
        let mut panel = canned();
        crate::keymap::assert_every_key_works(&panel.keys.clone(), |event| panel.handle_key(event));
        assert!(
            panel
                .feeds
                .iter()
                .all(|f| f.refresh.load(Ordering::Acquire))
        );
    }

    #[test]
    fn a_length_of_time_fits_its_column() {
        for (seconds, text) in [
            (30, "<1m"),
            (45 * 60, "45m"),
            (193 * 60, "3h 13m"),
            (1_439 * 60, "23h 59m"),
            (6 * 86_400 + 23 * 3_600, "6d 23h"),
            (400 * 86_400, "400d"),
        ] {
            assert_eq!(span_of(seconds), text);
            assert!(text.len() <= 7);
        }
    }
}
