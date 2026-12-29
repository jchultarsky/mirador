//! The horizon: whether the endpoints you watch are answering.
//!
//! A lookout's first question is whether the lights are on. This panel asks one
//! of each URL you name — does it answer — and gives each a row: green and `up`,
//! amber and `error 502` when the server answers with an error of its own or has
//! nothing at that address, red and `down 14m` when it does not answer, and how
//! long ago it was asked. The row itself is [`crate::signal`]'s, which `git`
//! draws with too.
//!
//! An endpoint that was up used to recede into the muted colour. The owner asked
//! for green, so that a glance finds a healthy row rather than an empty one.
//!
//! The list lives in a data file, `horizon.toml`, seeded from
//! `[horizon].endpoints` on the first run and the truth after that — the same
//! arrangement as the watchlist and the world clocks, and for the same reason:
//! mirador never rewrites the config, so a list kept there could only ever be
//! changed in an editor. Hand-edits to `horizon.toml` stick; a restart picks
//! them up, because the file is read once when the panel is built.
//!
//! Each endpoint is one request per round, checked one at a time — sequential
//! is already bounded, so there is no stagger to tune. The interval has a floor
//! of thirty seconds: the endpoints are yours, but polling them in a burst is
//! not polite. The ages move in steps of ten seconds and an outage in minutes, so
//! nothing here ticks every second.
//!
//! # What counts as up
//!
//! Any answer is an answer, unless the endpoint says otherwise. A `200` and a
//! `503` both mean something is there, though a `503` is a server saying it is
//! in trouble, so a status of 500 or above is its own state between the two. So
//! is a `404`, which nearly always means the address is wrong or the thing it
//! named has gone. Any other 4xx, a `401` say, is up, with the status beside it:
//! a server that turns away everyone without a password is perfectly well. Only
//! the absence of an answer
//! — a timeout, a refused connect, a name that does not resolve — is down. So a
//! malformed URL, which `ureq` refuses before it ever leaves, reads as down
//! rather than as an error the panel would have to invent a word for. That is a
//! known limitation: the panel cannot tell a bad URL from a dead host, and says
//! nothing either way.
//!
//! `errors_are_down = true` on an endpoint makes a status of 400 or above down
//! too. A service behind a reverse proxy needs it: when the service dies the
//! proxy still answers, with a `502`, and the row would stay amber and uncounted
//! through exactly the outage it was put there to show. It is set per endpoint
//! because another may answer `401` to everyone without a password and be
//! perfectly well.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::Paragraph;
use serde::{Deserialize, Serialize};

use crate::config::{HorizonConfig, HorizonEndpoint};
use crate::frame::FRAME_HEIGHT;
use crate::grid;
use crate::panel::{Panel, RenderContext};
use crate::signal::{self, Mark, Row};

/// How long one endpoint may take before the round calls it down. The same
/// figure the quote panel gives Yahoo, and for the same reason: long enough for
/// a slow but alive server, short enough that a dead one does not stall the
/// round.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// The least time between two rounds, however the config asks. Endpoints are
/// the reader's, but a burst of checks is not polite to any of them.
const MIN_REFRESH_SECS: u64 = 30;

/// Whether an endpoint answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// The server answered, and the answer counts.
    Up,
    /// The server answered that it is in trouble, or that it has nothing at this
    /// address: a status of 500 or above, or a `404`.
    Error,
    /// It did not: no answer, a timeout, a refused connect, or an error status
    /// from an endpoint that counts those.
    Down,
}

/// What one check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Finding {
    state: State,
    /// The error status the server answered with, if it did.
    status: Option<u16>,
}

/// One endpoint's last observation.
#[derive(Debug, Clone, Copy)]
struct Observation {
    finding: Finding,
    /// When the current run of this state began, which is not the last check:
    /// an endpoint down for a quarter of an hour is re-checked every round, and
    /// each check would otherwise reset the clock to zero.
    since: Timestamp,
    /// When the last check finished.
    checked: Timestamp,
}

/// The shared snapshot: one slot per endpoint, in file order, empty
/// until its first check.
type Board = Vec<Option<Observation>>;

/// An endpoint as the data file holds it.
///
/// Lenient on purpose, unlike [`HorizonEndpoint`]: the config refuses unknown
/// keys so a typo there is caught, but a data file the reader may have
/// hand-edited ignores what it does not know rather than refusing to start.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
struct FileEndpoint {
    /// What to call it on the panel's row.
    label: String,
    /// The URL checked for liveness.
    url: String,
    /// Count an error status as down; see the module note.
    errors_are_down: bool,
}

/// The horizon file's shape. Owned when read and borrowed when written, so a
/// save does not copy the list to serialise it — the same trick the watchlist
/// and the clock zones use.
#[derive(Debug, Default, Serialize, Deserialize)]
struct HorizonFile<L = Vec<FileEndpoint>> {
    #[serde(default)]
    endpoints: L,
}

/// The horizon file's header, and what its errors call it.
const HORIZON_FILE: crate::store::TomlFile = crate::store::TomlFile {
    what: "the horizon",
    header: "# mirador horizon. Safe to edit by hand.\n\
             # Each endpoint is checked for liveness. `[horizon].endpoints` in\n\
             # your config seeds this on a first run and is not read again.",
    format: 1,
};

/// The endpoints on the panel's rows, in order, from the horizon file.
#[derive(Debug)]
struct HorizonList {
    path: PathBuf,
    endpoints: Vec<FileEndpoint>,
    /// Set when the list was seeded from the config and not yet written, so
    /// the seed goes out once and the reader has a file to edit.
    dirty: bool,
    /// Why the last save failed, if it did — the counter's `unsaved!`.
    last_error: Option<String>,
}

impl HorizonList {
    /// Load from `path`, falling back to `seed` when the file does not exist.
    fn load(path: impl Into<PathBuf>, seed: &[HorizonEndpoint]) -> anyhow::Result<Self> {
        let path = path.into();
        let (endpoints, dirty) = match HORIZON_FILE.read::<HorizonFile>(&path)? {
            Some(file) => (file.endpoints, false),
            // Seeded, and marked dirty so the seed is written out once.
            None => (
                seed.iter()
                    .map(|e| FileEndpoint {
                        label: e.label.clone(),
                        url: e.url.clone(),
                        errors_are_down: e.errors_are_down,
                    })
                    .collect(),
                !seed.is_empty(),
            ),
        };
        Ok(Self {
            path,
            endpoints,
            dirty,
            last_error: None,
        })
    }

    fn endpoints(&self) -> &[FileEndpoint] {
        &self.endpoints
    }

    /// Write atomically if there are pending changes.
    fn save(&mut self) -> anyhow::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        HORIZON_FILE.write(
            &self.path,
            &HorizonFile {
                endpoints: self.endpoints.as_slice(),
            },
        )?;
        self.dirty = false;
        Ok(())
    }

    fn save_reporting(&mut self) {
        crate::store::report(self.save(), &mut self.last_error);
    }
}

/// The horizon panel.
#[derive(Debug)]
pub struct HorizonPanel {
    /// The endpoints and the file they came from.
    list: HorizonList,
    /// The shared board, written by the fetch thread.
    board: Arc<Mutex<Board>>,
    /// Set to ask the fetch thread to finish. Without it the thread outlives
    /// the panel: the picker rebuilds every panel when a widget is toggled, so
    /// each toggle used to leave another poller running.
    stop: Arc<AtomicBool>,
    /// The rows as of the last tick, which is what is drawn.
    rows: Vec<Row>,
}

impl HorizonPanel {
    pub fn new(config: HorizonConfig, path: PathBuf) -> anyhow::Result<Self> {
        let HorizonConfig {
            endpoints: seed,
            refresh_secs,
            ..
        } = config;
        let mut list = HorizonList::load(path, &seed)?;
        // Persist the seed on the first run so there is a file to hand-edit.
        list.save_reporting();

        let endpoints = list.endpoints().to_vec();
        let interval = Duration::from_secs(refresh_secs.max(MIN_REFRESH_SECS));

        let panel = Self::idle(list);
        let shared = (Arc::clone(&panel.board), Arc::clone(&panel.stop));
        std::thread::Builder::new()
            .name("mirador-horizon".into())
            .spawn(move || {
                let (board, stop) = shared;
                fetch_loop(&endpoints, &board, &stop, interval);
            })
            .expect("spawning the horizon thread");

        Ok(panel)
    }

    /// The panel with its list and nothing asking after it.
    fn idle(list: HorizonList) -> Self {
        let board: Board = vec![None; list.endpoints().len()];
        let mut panel = Self {
            list,
            board: Arc::new(Mutex::new(board)),
            stop: Arc::new(AtomicBool::new(false)),
            rows: Vec::new(),
        };
        panel.rows = panel.rows_at(Timestamp::now());
        panel
    }

    /// A panel that reads its file and asks nothing, for the tests in other
    /// modules. `new` starts a thread whose first act is a request; this takes
    /// the same path up to the board and then stops, so nothing leaves the
    /// process. The board stays empty — every row reads `checking…` until a real
    /// round fills it, which is the honest first frame.
    #[cfg(test)]
    pub(crate) fn offline(config: HorizonConfig, path: PathBuf) -> anyhow::Result<Self> {
        let HorizonConfig {
            endpoints: seed, ..
        } = config;
        let mut list = HorizonList::load(path, &seed)?;
        list.save_reporting();
        Ok(Self::idle(list))
    }

    /// An offline panel with a row in each state, for the sweep and the dump.
    #[cfg(test)]
    pub(crate) fn canned(path: PathBuf) -> anyhow::Result<Self> {
        let found = [
            ("printer", State::Up, None),
            ("ember trove", State::Error, Some(502)),
            ("nas", State::Down, None),
            ("camera hub", State::Down, Some(503)),
            ("router", State::Up, Some(401)),
        ];
        let config = HorizonConfig {
            endpoints: found
                .iter()
                .map(|(label, ..)| HorizonEndpoint {
                    label: (*label).into(),
                    ..HorizonEndpoint::default()
                })
                .collect(),
            ..HorizonConfig::default()
        };
        let mut panel = Self::offline(config, path)?;
        let now = Timestamp::now();
        *panel.board.lock().unwrap() = found
            .iter()
            .map(|&(_, state, status)| {
                Some(Observation {
                    finding: Finding { state, status },
                    since: now - Duration::from_mins(14),
                    checked: now - Duration::from_secs(20),
                })
            })
            .collect();
        panel.rows = panel.rows_at(now);
        Ok(panel)
    }

    /// Every endpoint's row, as it reads at `now`.
    fn rows_at(&self, now: Timestamp) -> Vec<Row> {
        let board = self.board.lock().unwrap_or_else(PoisonError::into_inner);
        self.list
            .endpoints()
            .iter()
            .zip(board.iter())
            .map(|(endpoint, seen)| row(endpoint, *seen, now))
            .collect()
    }

    /// What the panel says when there is nothing to watch, and where the file
    /// it would read is.
    fn empty_hint(&self) -> String {
        format!(
            "No endpoints to watch. Name some in {}.",
            self.list.path.display()
        )
    }
}

/// One endpoint's row: its mark, its label, what was found and how long ago.
fn row(endpoint: &FileEndpoint, seen: Option<Observation>, now: Timestamp) -> Row {
    let name = endpoint.label.clone();
    let Some(seen) = seen else {
        return Row {
            mark: Mark::Unknown,
            name,
            state: "checking…".to_string(),
            age: String::new(),
        };
    };
    let Finding { state, status } = seen.finding;
    let (mark, words) = match state {
        State::Up => (Mark::Good, "up".to_string()),
        State::Error => (Mark::Attention, "error".to_string()),
        State::Down => (
            Mark::Bad,
            format!("down {}", format_duration(signal::elapsed(seen.since, now))),
        ),
    };
    let state = match (state, status) {
        (_, None) => words,
        (State::Error, Some(code)) => format!("{words} {code}"),
        (_, Some(code)) => format!("{words} ({code})"),
    };
    Row {
        mark,
        name,
        state,
        age: signal::ago(signal::elapsed(seen.checked, now)),
    }
}

/// What a completed check found; see the module note for what counts as what.
/// `ureq` reports a status of 400 or above as `StatusCode`.
fn classify(result: &Result<(), ureq::Error>, errors_are_down: bool) -> Finding {
    let (state, status) = match result {
        Ok(()) => (State::Up, None),
        Err(ureq::Error::StatusCode(code)) => {
            let state = match code {
                _ if errors_are_down => State::Down,
                404 | 500.. => State::Error,
                _ => State::Up,
            };
            (state, Some(*code))
        }
        Err(_) => (State::Down, None),
    };
    Finding { state, status }
}

/// Record one observation, keeping the streak's start when the state is
/// unchanged and resetting it when the state turns.
fn observe(slot: &mut Option<Observation>, finding: Finding, now: Timestamp) {
    let since = match slot {
        Some(old) if old.finding.state == finding.state => old.since,
        _ => now,
    };
    *slot = Some(Observation {
        finding,
        since,
        checked: now,
    });
}

/// One endpoint, one request. The body is dropped: liveness is whether it
/// answered, not what it said.
fn check(url: &str) -> Result<(), ureq::Error> {
    crate::fetch::get(url, CHECK_TIMEOUT, None).map(|_| ())
}

/// Check every endpoint, one at a time, wait, repeat. The first round is
/// immediate; there is no stagger, because sequential is already bounded.
fn fetch_loop(
    endpoints: &[FileEndpoint],
    board: &Arc<Mutex<Board>>,
    stop: &AtomicBool,
    interval: Duration,
) {
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        for (index, endpoint) in endpoints.iter().enumerate() {
            let result = check(&endpoint.url);
            let finding = classify(&result, endpoint.errors_are_down);
            {
                let mut board = board.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(slot) = board.get_mut(index) {
                    observe(slot, finding, Timestamp::now());
                }
            }
            if stop.load(Ordering::Relaxed) {
                return;
            }
        }
        if crate::poll::wait(interval, stop, || false) == crate::poll::Wake::Stop {
            return;
        }
    }
}

/// How long something has been so, said the way a person says it: `14m`,
/// `2h 5m`, `3d`. Under a minute is `<1m`, so the figure does not tick.
fn format_duration(age: Duration) -> String {
    let secs = age.as_secs();
    if secs < 60 {
        return "<1m".to_string();
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}m");
    }
    let hours = mins / 60;
    if hours < 24 {
        let rest = mins % 60;
        if rest == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {rest}m")
        }
    } else {
        format!("{}d", hours / 24)
    }
}

impl Panel for HorizonPanel {
    fn title(&self) -> String {
        "Horizon".to_string()
    }

    fn counter(&self) -> Option<String> {
        // A failed save first: work the reader did by naming endpoints is lost
        // if it is not said. See the note on `TodoPanel::counter`.
        if self.list.last_error.is_some() {
            return Some("unsaved!".into());
        }
        // Absence is the signal: a board where nothing is down says nothing,
        // because an all-clear is a light you have to read to learn nothing.
        let down = self.rows.iter().filter(|r| r.mark == Mark::Bad).count();
        (down > 0).then(|| format!("{down} down"))
    }

    fn tick(&mut self) -> bool {
        // Compared as text, so a round that found nothing new and a second that
        // moved no figure both leave the screen alone.
        let rows = self.rows_at(Timestamp::now());
        let changed = rows != self.rows;
        self.rows = rows;
        changed
    }

    fn max_height(&self) -> Option<u16> {
        // One row per endpoint, and the frame. An empty board is not a board of
        // no rows: it says how to fill it, and that hint wraps, so the cap is
        // measured against the hint rather than pinned to the frame alone.
        if self.list.endpoints().is_empty() {
            let hint = self.empty_hint();
            let widest = hint.split(' ').map(grid::display_width).max().unwrap_or(1);
            let rows = grid::wrapped_height(&hint, u16::try_from(widest).unwrap_or(u16::MAX));
            return Some(rows.saturating_add(FRAME_HEIGHT));
        }
        let rows = u16::try_from(self.list.endpoints().len()).unwrap_or(u16::MAX);
        Some(rows.saturating_add(FRAME_HEIGHT))
    }

    fn refresh_interval(&self) -> Duration {
        // The background thread owns the real cadence; this only decides how
        // often the panel notices that a state has turned.
        Duration::from_secs(1)
    }

    fn alert(&self) -> Option<crate::panel::Alert> {
        // The panel shows what is wrong in its own frame — a red row says which
        // endpoint and for how long — so there is nothing to aggregate here.
        None
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = ctx.theme;
        if self.rows.is_empty() {
            // Prose in a panel of several rows, so wrapped into them, and the
            // last row says so if they run out (invariant 19).
            let text = grid::fitted_rows(&self.empty_hint(), area, false);
            frame.render_widget(
                Paragraph::new(text).style(Style::default().fg(theme.muted)),
                area,
            );
            return;
        }
        let lines = signal::lines(&self.rows, area.width, theme);
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for HorizonPanel {
    /// Belt and braces. `shutdown` is the documented hook, but a panel can also
    /// be dropped without it — the picker rebuilding the dashboard is exactly
    /// that — and a poller nobody can reach keeps making requests.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;

    /// Two endpoints, one named `api` and one `web`, for the tests that need a
    /// board with something on it.
    fn config_with_endpoints() -> HorizonConfig {
        HorizonConfig {
            endpoints: vec![
                HorizonEndpoint {
                    label: "api".into(),
                    url: "https://example.test/api".into(),
                    errors_are_down: true,
                },
                HorizonEndpoint {
                    label: "web".into(),
                    url: "https://example.test/web".into(),
                    errors_are_down: false,
                },
            ],
            file: None,
            refresh_secs: 30,
        }
    }

    fn finding(state: State, status: Option<u16>) -> Finding {
        Finding { state, status }
    }

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    /// Any answer is up but a server error or a missing page, which are their own
    /// state, and only the absence of an answer is down, for an endpoint that has
    /// not asked for anything stricter.
    #[test]
    fn an_error_is_neither_up_nor_down_and_only_silence_is_down() {
        assert_eq!(classify(&Ok(()), false), finding(State::Up, None));
        for (status, state) in [
            (401, State::Up),
            (403, State::Up),
            (404, State::Error),
            (499, State::Up),
            (500, State::Error),
            (502, State::Error),
        ] {
            assert_eq!(
                classify(&Err(ureq::Error::StatusCode(status)), false),
                finding(state, Some(status))
            );
        }
        let timed_out = ureq::Error::Io(std::io::Error::other("timed out"));
        for silence in [ureq::Error::HostNotFound, timed_out] {
            assert_eq!(
                classify(&Err(silence), false),
                finding(State::Down, None),
                "silence is down"
            );
        }
    }

    /// An endpoint that asks for it counts an error status as down: a proxy in
    /// front of a dead service still answers, with a `502`.
    #[test]
    fn an_error_status_is_down_when_the_endpoint_says_so() {
        assert_eq!(classify(&Ok(()), true), finding(State::Up, None));
        for status in [401, 404, 502, 503] {
            assert_eq!(
                classify(&Err(ureq::Error::StatusCode(status)), true),
                finding(State::Down, Some(status))
            );
        }
        assert_eq!(
            classify(&Err(ureq::Error::HostNotFound), true),
            finding(State::Down, None),
            "silence is still down"
        );
    }

    /// The setting reaches the list from the config's seed and from the file it
    /// was saved to, and a file written before it existed reads as off.
    #[test]
    fn errors_are_down_survives_the_seed_and_the_file() {
        let dir = TempDir::new("horizon");
        let path = dir.join("horizon.toml");
        let flags = |list: &HorizonList| -> Vec<bool> {
            list.endpoints().iter().map(|e| e.errors_are_down).collect()
        };
        let mut seeded = HorizonList::load(&path, &config_with_endpoints().endpoints).unwrap();
        assert_eq!(flags(&seeded), [true, false], "seeded from the config");
        seeded.save().unwrap();
        let read = HorizonList::load(&path, &[]).unwrap();
        assert_eq!(flags(&read), [true, false], "read back from the file");

        let old = "format = 1\n[[endpoints]]\nlabel = \"a\"\nurl = \"https://a.test\"\n";
        std::fs::write(&path, old).unwrap();
        let read = HorizonList::load(&path, &[]).unwrap();
        assert_eq!(flags(&read), [false], "an older file keeps its meaning");
    }

    /// The streak's start is kept across a round that finds the same state and
    /// reset when the state turns, while the check's own time always moves.
    #[test]
    fn the_streak_start_survives_a_round_of_the_same_state() {
        let mut slot = None;
        let mut round = |state, status, second| {
            observe(&mut slot, finding(state, status), at(second));
            let seen = slot.expect("observed");
            (seen.since, seen.checked)
        };
        assert_eq!(round(State::Up, None, 0), (at(0), at(0)));
        assert_eq!(round(State::Up, None, 30), (at(0), at(30)));
        assert_eq!(round(State::Down, None, 60), (at(60), at(60)));
        assert_eq!(
            round(State::Down, Some(502), 90),
            (at(60), at(90)),
            "a proxy that starts answering for a dead service is the same outage"
        );
    }

    /// Each state in the words the reader sees, with its own mark.
    #[test]
    fn each_state_has_its_own_mark_and_words() {
        let endpoint = FileEndpoint {
            label: "api".into(),
            ..FileEndpoint::default()
        };
        let said = |state, status| {
            let seen = Observation {
                finding: finding(state, status),
                since: at(0),
                checked: at(14 * 60 - 25),
            };
            let row = row(&endpoint, Some(seen), at(14 * 60));
            assert_eq!(row.age, "20s ago");
            (row.mark, row.state)
        };
        assert_eq!(said(State::Up, None), (Mark::Good, "up".into()));
        assert_eq!(said(State::Up, Some(401)), (Mark::Good, "up (401)".into()));
        assert_eq!(
            said(State::Error, Some(404)),
            (Mark::Attention, "error 404".into())
        );
        assert_eq!(
            said(State::Error, Some(502)),
            (Mark::Attention, "error 502".into())
        );
        assert_eq!(said(State::Down, None), (Mark::Bad, "down 14m".into()));
        assert_eq!(
            said(State::Down, Some(502)),
            (Mark::Bad, "down 14m (502)".into())
        );
        let unchecked = row(&endpoint, None, at(0));
        assert_eq!(unchecked.mark, Mark::Unknown);
        assert_eq!(unchecked.state, "checking…");
    }

    /// How long something has been so, said the way a person says it.
    #[test]
    fn the_duration_is_said_the_way_someone_says_it() {
        assert_eq!(format_duration(Duration::from_secs(45)), "<1m");
        assert_eq!(format_duration(Duration::from_secs(60)), "1m");
        assert_eq!(format_duration(Duration::from_mins(14)), "14m");
        assert_eq!(format_duration(Duration::from_hours(2)), "2h");
        assert_eq!(
            format_duration(Duration::from_hours(2) + Duration::from_mins(5)),
            "2h 5m"
        );
        assert_eq!(format_duration(Duration::from_hours(72)), "3d");
    }

    /// The counter is absent while nothing is down — an all-clear is a light you
    /// have to read to learn nothing — says how many when something is, and
    /// says so above all when the file it should have been written to was not.
    #[test]
    fn the_counter_counts_what_is_down_or_says_nothing() {
        let dir = TempDir::new("horizon");
        let mut panel =
            HorizonPanel::offline(config_with_endpoints(), dir.join("horizon.toml")).unwrap();
        assert_eq!(panel.counter(), None, "an unobserved board says nothing");
        {
            let mut board = panel.board.lock().unwrap();
            observe(&mut board[0], finding(State::Down, None), Timestamp::now());
            observe(
                &mut board[1],
                finding(State::Error, Some(502)),
                Timestamp::now(),
            );
        }
        assert!(panel.tick(), "a round landed");
        assert_eq!(
            panel.counter().as_deref(),
            Some("1 down"),
            "an error is not down"
        );
        panel.list.last_error = Some("disk full".into());
        assert_eq!(
            panel.counter().as_deref(),
            Some("unsaved!"),
            "a failed save outranks the count"
        );
    }

    /// The empty panel says there is nothing to watch and names the file it
    /// would read, rather than sitting blank.
    #[test]
    fn the_empty_panel_names_the_file_it_would_read() {
        let dir = TempDir::new("horizon");
        let panel = HorizonPanel::offline(HorizonConfig::default(), dir.join("horizon.toml"))
            .expect("builds");
        let hint = panel.empty_hint();
        assert!(
            hint.contains("horizon.toml"),
            "the hint names the file: {hint}"
        );
        assert!(
            hint.contains("No endpoints"),
            "the hint says there are none: {hint}"
        );
    }

    /// The panel draws its rows, and a tick that moved nothing a reader could
    /// see does not ask for a repaint.
    #[test]
    fn the_panel_draws_a_row_for_each_endpoint() {
        let dir = TempDir::new("horizon");
        let mut panel = HorizonPanel::canned(dir.join("horizon.toml")).unwrap();
        assert!(!panel.tick(), "nothing moved");
        let rows = crate::widgets::testing::screen(&mut panel, 40, 6);
        assert_eq!(
            rows[..5],
            [
                "● printer      up                20s ago",
                "▲ ember trove  error 502         20s ago",
                "✗ nas          down 14m          20s ago",
                "✗ camera hub   down 14m (503)    20s ago",
                "● router       up (401)          20s ago",
            ]
        );
    }
}
