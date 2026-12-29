//! The horizon: whether the endpoints you watch are answering.
//!
//! A lookout's first question is whether the lights are on. This panel asks one
//! of each URL you name — does it answer — and shows the answer as quietly as it
//! can: an endpoint that is up recedes into the muted colour, because an
//! all-clear is a light you have to read to learn nothing. Only an endpoint
//! that is down earns the red.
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
//! not polite. Nothing here is a countdown or a ticker; the panel changes when
//! an endpoint changes state, or when a minute passes under an outage.
//!
//! # What counts as up
//!
//! Any answer is an answer, unless the endpoint says otherwise. A `200` and a
//! `503` both mean the server is alive; only the absence of an answer — a timeout, a refused connect, a name that
//! does not resolve — is down. So a malformed URL, which `ureq` refuses before
//! it ever leaves, reads as down rather than as an error the panel would have
//! to invent a word for. That is a known limitation: the panel cannot tell a
//! bad URL from a dead host, and says nothing either way.
//!
//! `errors_are_down = true` on an endpoint makes a status of 400 or above down
//! too. A service behind a reverse proxy needs it: when the service dies the
//! proxy still answers, with a `502`, and the row would stay up through exactly
//! the outage it was put there to show. It is set per endpoint because another
//! may answer `401` to everyone without a password and be perfectly well.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use serde::{Deserialize, Serialize};

use crate::config::{HorizonConfig, HorizonEndpoint};
use crate::frame::FRAME_HEIGHT;
use crate::grid;
use crate::panel::{Panel, RenderContext};
use crate::theme::Theme;

/// How long one endpoint may take before the round calls it down. The same
/// figure the quote panel gives Yahoo, and for the same reason: long enough for
/// a slow but alive server, short enough that a dead one does not stall the
/// round.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// The least time between two rounds, however the config asks. Endpoints are
/// the reader's, but a burst of checks is not polite to any of them.
const MIN_REFRESH_SECS: u64 = 30;

/// Whether an endpoint answered.
///
/// Two states and no third: a server that answers with an error is still
/// answering, so it is up unless its endpoint sets `errors_are_down`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// The server answered, and the answer counts.
    Up,
    /// It did not: no answer, a timeout, a refused connect, or an error status
    /// from an endpoint that counts those.
    Down,
}

/// One endpoint's last observation.
#[derive(Debug, Default, Clone)]
struct Cell {
    /// The last observation and when the current run of that state began.
    ///
    /// The `Instant` is the streak's start, not the last check: an endpoint
    /// that has been down for a quarter of an hour is re-checked every round,
    /// and each check would otherwise reset the clock to zero, so the panel
    /// could never say how long it has been down. Kept across a round that
    /// finds the same state, reset when the state turns.
    observed: Option<(State, Instant)>,
}

/// The shared snapshot: one cell per endpoint, in file order.
type Board = Vec<Cell>;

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
    /// Bumped every time the board is written, so `tick` can tell whether it
    /// moved without comparing the whole board.
    generation: Arc<AtomicU64>,
    /// The generation the last frame drew.
    seen: u64,
    /// Set to ask the fetch thread to finish. Without it the thread outlives
    /// the panel: the picker rebuilds every panel when a widget is toggled, so
    /// each toggle used to leave another poller running.
    stop: Arc<AtomicBool>,
    /// The minute-bucket signature the last `tick` saw, so a round that changed
    /// nothing but the clock does not repaint until a minute turns over.
    last_signature: String,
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
        let board: Board = endpoints.iter().map(|_| Cell::default()).collect();
        let interval = Duration::from_secs(refresh_secs.max(MIN_REFRESH_SECS));

        let stop = Arc::new(AtomicBool::new(false));
        let generation = Arc::new(AtomicU64::new(0));
        let board = Arc::new(Mutex::new(board));
        let shared = (
            Arc::clone(&board),
            Arc::clone(&stop),
            Arc::clone(&generation),
        );
        std::thread::Builder::new()
            .name("mirador-horizon".into())
            .spawn(move || {
                let (board, stop, generation) = shared;
                fetch_loop(&endpoints, &board, &stop, &generation, interval);
            })
            .expect("spawning the horizon thread");

        Ok(Self {
            list,
            board,
            generation,
            seen: 0,
            stop,
            last_signature: String::new(),
        })
    }

    /// A panel that reads its file and asks nothing, for the tests in other
    /// modules. `new` starts a thread whose first act is a request; this takes
    /// the same path up to the board and then stops, so nothing leaves the
    /// process. The board stays empty — every row reads `–` until a real round
    /// fills it, which is the honest first frame.
    #[cfg(test)]
    pub(crate) fn offline(config: HorizonConfig, path: PathBuf) -> anyhow::Result<Self> {
        let HorizonConfig {
            endpoints: seed, ..
        } = config;
        let mut list = HorizonList::load(path, &seed)?;
        list.save_reporting();
        let board: Board = list.endpoints().iter().map(|_| Cell::default()).collect();
        Ok(Self {
            list,
            board: Arc::new(Mutex::new(board)),
            generation: Arc::new(AtomicU64::new(0)),
            seen: 0,
            stop: Arc::new(AtomicBool::new(false)),
            last_signature: String::new(),
        })
    }

    /// The minute-bucket signature of what is on screen: one number a minute
    /// for each endpoint that is down. Two frames a second apart differ in
    /// nothing a reader could see unless one of those numbers has turned over,
    /// so `tick` repaints on the turn and not on the second.
    fn signature(&self) -> String {
        let board = self.board.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = String::new();
        for cell in board.iter() {
            if let Some((State::Down, at)) = cell.observed {
                out.push_str(&(at.elapsed().as_secs() / 60).to_string());
                out.push(',');
            }
        }
        out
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

/// One row: the mark, the label, and — for an endpoint that is down — how
/// long it has been. Built as parts so a narrow panel drops the suffix
/// whole rather than having the terminal cut it.
fn row(endpoint: &FileEndpoint, cell: &Cell, width: u16, theme: &Theme) -> Line<'static> {
    let (mark, mark_style) = match cell.observed {
        Some((State::Up, _)) => ("●", Style::default().fg(theme.muted)),
        Some((State::Down, _)) => ("✗", Style::default().fg(theme.error)),
        None => ("–", Style::default().fg(theme.muted)),
    };
    let mut parts = vec![
        vec![Span::styled(format!("{mark}  "), mark_style)],
        vec![Span::raw(endpoint.label.clone())],
    ];
    if let Some((State::Down, at)) = cell.observed {
        parts.push(vec![Span::styled(
            format!("  {}", format_duration(at.elapsed())),
            Style::default().fg(theme.muted),
        )]);
    }
    grid::assemble(parts, width)
}

/// Whether a completed check is up or down. Any answer is an answer — a `200`
/// and a `503` both mean the server is alive — so only the absence of one is
/// down, unless `errors_are_down` asks for an error status to count. `ureq`
/// reports a status of 400 or above as `StatusCode`. A malformed URL, which `ureq` refuses before it leaves, lands here as
/// down; see the module note.
fn classify(result: &Result<(), ureq::Error>, errors_are_down: bool) -> State {
    match result {
        Ok(()) => State::Up,
        Err(ureq::Error::StatusCode(_)) if !errors_are_down => State::Up,
        Err(_) => State::Down,
    }
}

/// Record one observation, keeping the streak's start when the state is
/// unchanged and resetting it when the state turns.
fn observe(cell: &mut Cell, state: State) {
    let at = match &cell.observed {
        Some((old, at)) if *old == state => *at,
        _ => Instant::now(),
    };
    cell.observed = Some((state, at));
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
    generation: &Arc<AtomicU64>,
    interval: Duration,
) {
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        for (index, endpoint) in endpoints.iter().enumerate() {
            let result = check(&endpoint.url);
            let state = classify(&result, endpoint.errors_are_down);
            update(board, generation, index, state);
            if stop.load(Ordering::Relaxed) {
                return;
            }
        }
        if crate::poll::wait(interval, stop, || false) == crate::poll::Wake::Stop {
            return;
        }
    }
}

/// Merge one endpoint's state into the shared board, ignoring an index that
/// is no longer there.
fn update(board: &Arc<Mutex<Board>>, generation: &Arc<AtomicU64>, index: usize, state: State) {
    {
        let mut guard = board.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cell) = guard.get_mut(index) {
            observe(cell, state);
        }
    }
    // After the write and after the lock, with `Release`, so a panel that sees
    // the new state is guaranteed to see the board behind it. Bumped even for a
    // round that changed nothing a reader could see: one extra repaint every
    // thirty seconds is not worth a second branch.
    generation.fetch_add(1, Ordering::Release);
}

/// How long something has been so, said the way a person says it: `45s`, `14m`,
/// `2h 5m`, `3d`. A streak under a minute is worth the seconds, because a
/// endpoint that just went down is the one the reader most wants to catch.
fn format_duration(age: Duration) -> String {
    let secs = age.as_secs();
    if secs < 60 {
        return format!("{secs}s");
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
        let board = self.board.lock().unwrap_or_else(PoisonError::into_inner);
        let down = board
            .iter()
            .filter(|cell| matches!(cell.observed, Some((State::Down, _))))
            .count();
        (down > 0).then(|| format!("{down} down"))
    }

    fn tick(&mut self) -> bool {
        let now = self.generation.load(Ordering::Acquire);
        let moved = now != self.seen;
        self.seen = now;
        if moved {
            // A round landed; keep the signature in step so the next tick does
            // not mistake the minute under it for a change of its own.
            self.last_signature = self.signature();
            return true;
        }
        // Nothing landed, but a minute may have turned under an outage.
        let signature = self.signature();
        if signature != self.last_signature {
            self.last_signature = signature;
            return true;
        }
        false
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
        let endpoints = self.list.endpoints();
        if endpoints.is_empty() {
            // Prose in a panel of several rows, so wrapped into them, and the
            // last row says so if they run out (invariant 19).
            let text = grid::fitted_rows(&self.empty_hint(), area, false);
            frame.render_widget(
                Paragraph::new(text).style(Style::default().fg(theme.muted)),
                area,
            );
            return;
        }
        let board = self.board.lock().unwrap_or_else(PoisonError::into_inner);
        let lines: Vec<Line> = endpoints
            .iter()
            .zip(board.iter())
            .map(|(endpoint, cell)| row(endpoint, cell, area.width, theme))
            .collect();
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

    /// Every mark must measure the width it actually draws, the same guard the
    /// weather and moon marks carry: a glyph that measures one and draws two
    /// shunts every column after it sideways.
    #[test]
    fn every_mark_measures_the_width_it_draws() {
        use unicode_width::UnicodeWidthStr;
        for mark in ["●", "✗", "–"] {
            let width = UnicodeWidthStr::width(mark);
            assert_eq!(
                width, 1,
                "the mark {mark:?} must measure one cell, it measures {width}"
            );
        }
    }

    /// Any answer is up — a `200` and a `503` both mean the server is alive —
    /// and only the absence of an answer is down, for an endpoint that has not
    /// asked for anything stricter.
    #[test]
    fn any_answer_is_up_and_only_silence_is_down() {
        let answered: Result<(), ureq::Error> = Ok(());
        assert_eq!(classify(&answered, false), State::Up, "a 200 is an answer");
        let errored: Result<(), ureq::Error> = Err(ureq::Error::StatusCode(503));
        assert_eq!(
            classify(&errored, false),
            State::Up,
            "a 503 is still an answer"
        );
        let unresolvable: Result<(), ureq::Error> = Err(ureq::Error::HostNotFound);
        assert_eq!(
            classify(&unresolvable, false),
            State::Down,
            "a name that does not resolve is down"
        );
        let timed_out: Result<(), ureq::Error> =
            Err(ureq::Error::Io(std::io::Error::other("timed out")));
        assert_eq!(
            classify(&timed_out, false),
            State::Down,
            "a timeout is down"
        );
    }

    /// An endpoint that asks for it counts an error status as down: a proxy in
    /// front of a dead service still answers, with a `502`.
    #[test]
    fn an_error_status_is_down_when_the_endpoint_says_so() {
        assert_eq!(classify(&Ok(()), true), State::Up, "a 200 is still up");
        for status in [401, 404, 502, 503] {
            let errored = Err(ureq::Error::StatusCode(status));
            assert_eq!(classify(&errored, true), State::Down, "a {status} is down");
        }
        assert_eq!(
            classify(&Err(ureq::Error::HostNotFound), true),
            State::Down,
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
    /// reset when the state turns, so an outage can be said to have lasted.
    #[test]
    fn the_streak_start_survives_a_round_of_the_same_state() {
        let mut cell = Cell::default();
        observe(&mut cell, State::Up);
        let up_at = cell.observed.expect("observed").1;
        // A moment, so a reset would land on a visibly later instant.
        std::thread::sleep(Duration::from_millis(2));
        observe(&mut cell, State::Up);
        assert_eq!(
            cell.observed.expect("observed").1,
            up_at,
            "the same state keeps its streak"
        );
        observe(&mut cell, State::Down);
        let down_at = cell.observed.expect("observed").1;
        assert_ne!(down_at, up_at, "a turned state starts a new streak");
        std::thread::sleep(Duration::from_millis(2));
        observe(&mut cell, State::Down);
        assert_eq!(
            cell.observed.expect("observed").1,
            down_at,
            "the same state keeps its streak"
        );
    }

    /// How long something has been so, said the way a person says it.
    #[test]
    fn the_duration_is_said_the_way_someone_says_it() {
        assert_eq!(format_duration(Duration::from_secs(45)), "45s");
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
            observe(&mut board[0], State::Down);
            observe(&mut board[1], State::Up);
        }
        assert_eq!(panel.counter().as_deref(), Some("1 down"));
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

    /// A row carries its label and its mark, and a down row its duration. Built
    /// offline with a board already filled, so nothing is asked of the network.
    #[test]
    fn a_row_shows_its_label_and_its_mark() {
        let dir = TempDir::new("horizon");
        let mut panel =
            HorizonPanel::offline(config_with_endpoints(), dir.join("horizon.toml")).unwrap();
        {
            let mut board = panel.board.lock().unwrap();
            observe(&mut board[0], State::Down);
            observe(&mut board[1], State::Up);
        }
        let rows = crate::widgets::testing::screen(&mut panel, 40, 6);
        let drawn = rows.join("\n");
        assert!(drawn.contains("api"), "the first row is drawn: {drawn:?}");
        assert!(drawn.contains("web"), "the second row is drawn: {drawn:?}");
        assert!(drawn.contains('✗'), "the down row is marked: {drawn:?}");
        assert!(drawn.contains('●'), "the up row is marked: {drawn:?}");
    }
}
