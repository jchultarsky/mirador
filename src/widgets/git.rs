//! The repositories you name, at a glance: what is unfinished in each, and how
//! long it has been left.
//!
//! A *mirador* is a lookout, and one of the quietest questions a lookout asks
//! is "is anything left unattended?" — here, answered of a repository. One
//! repository gets three rows in the look [`crate::signal`] shares with
//! `horizon`, its name and branch, its files and its remote, and a chart of its
//! commits when there is room. Several get a row each, in the reader's own
//! order, because rows that moved about could not be found at a glance. A list
//! too long for the panel is the exception: it puts what is unfinished first,
//! since a repository scrolled out of sight is one left unattended.
//!
//! They are named by `[git].repos`, or `[git].path` for one, and with none the
//! panel says what is missing rather than guessing. mirador runs `git` and reads
//! what it prints; it never writes to the repository, never pushes, and never
//! fetches, so nothing here touches the network.
//!
//! **What the remote's row says is only as fresh as the last fetch.** The row
//! used to say `up to date` beside `just now`, which was when mirador had looked
//! at the local copy and read as when it had asked the remote. It now carries
//! the age of the last fetch, and the list says `clean`, which is a claim about
//! this machine alone.
//!
//! Each repository has a thread of its own, so one on a disk that has gone away
//! does not hold up the rest.
//!
//! The panel is not in the default layout: it watches repositories the reader
//! has to name, so a first run would show nothing until one is typed. `w`
//! places it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::config::GitConfig;
use crate::frame::{Binding, FRAME_HEIGHT};
use crate::grid::{self, Align, Column, GUTTER, Grid, Width, cell_width};
use crate::keymap::{KeysConfig, Meta, PanelKeymap};
use crate::panel::{KeyOutcome, Panel, RenderContext};
use crate::signal::{self, Mark, Row};
use crate::theme::Theme;

/// What the git panel's keys do. It only scrolls: mirador does nothing to a
/// repository but look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitAction {
    Up,
    Down,
    First,
    Last,
}

/// Every key the panel responds to, under `[git.keys]`. The border hint, the
/// status bar and the help overlay are derived from it, so a key the panel
/// reads is a key it advertises.
pub const ACTIONS: &[Meta<GitAction>] = &[
    Meta {
        action: GitAction::Up,
        name: "up",
        defaults: &[
            (KeyCode::Up, KeyModifiers::NONE),
            (KeyCode::Char('k'), KeyModifiers::NONE),
        ],
        label: "scroll",
        primary: false,
        joins: false,
        about: "scroll up",
    },
    Meta {
        action: GitAction::Down,
        name: "down",
        defaults: &[
            (KeyCode::Down, KeyModifiers::NONE),
            (KeyCode::Char('j'), KeyModifiers::NONE),
        ],
        label: "scroll",
        primary: false,
        joins: true,
        about: "scroll down",
    },
    Meta {
        action: GitAction::First,
        name: "first",
        defaults: &[
            (KeyCode::Char('g'), KeyModifiers::NONE),
            (KeyCode::Home, KeyModifiers::NONE),
        ],
        label: "first",
        primary: false,
        joins: false,
        about: "scroll to the first repository",
    },
    Meta {
        action: GitAction::Last,
        name: "last",
        defaults: &[
            (KeyCode::Char('G'), KeyModifiers::NONE),
            (KeyCode::End, KeyModifiers::NONE),
        ],
        label: "last",
        primary: false,
        joins: true,
        about: "scroll to the last repository",
    },
];

/// `[git.keys]` laid over [`ACTIONS`], or why it cannot be.
pub fn keymap(keys: &KeysConfig) -> Result<PanelKeymap<GitAction>, String> {
    PanelKeymap::new("git", ACTIONS, keys)
}

/// The shortest time between two readings, whatever the config says. A reading
/// is a few local `git` commands, which are cheap, but a dashboard left open all
/// day has no business starting them every second; thirty is the floor as well
/// as the default, the same arrangement the news panel makes.
const MIN_REFRESH_SECS: u64 = 30;

/// The days of commits kept, which the chart of one repository draws.
const DAYS: usize = 30;

/// The days a row in the list has room for.
const LIST_DAYS: usize = 14;

/// The most rows the chart's bars take.
const CHART_ROWS: u16 = 4;

/// The most changed files asked when they were last written. A tree with more
/// than this is mostly generated, and the first few hundred say enough.
const MAX_STATS: usize = 500;

/// The heights a bar can have in one cell, lowest first.
const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// What one reading of a repository said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct GitState {
    /// The top of the working tree, which is what names the repository.
    root: PathBuf,
    /// The branch, or `None` for a detached HEAD.
    branch: Option<String>,
    /// How many files have uncommitted changes.
    changed: usize,
    /// How many of those are in conflict.
    conflicts: usize,
    remote: Remote,
    /// The later of the last commit and the last write to a changed file.
    touched: Option<Timestamp>,
    /// When the repository last fetched, or `None` if it has not since it was
    /// cloned.
    fetched: Option<Timestamp>,
    /// Commits on this branch in each of the last [`DAYS`] days, oldest first.
    history: [u32; DAYS],
}

/// Where the branch stands against its upstream, as of the last fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Remote {
    /// The repository has no remote at all.
    #[default]
    Absent,
    /// There is a remote, and this branch has no upstream on it. `unpushed`
    /// commits are on no remote branch.
    NoUpstream { unpushed: u32 },
    /// An upstream is configured and its remote-tracking ref does not exist:
    /// the branch was deleted on the remote, or never pushed to it.
    Gone { unpushed: u32 },
    /// It has one, and is this many commits from it.
    Tracked { ahead: u32, behind: u32 },
}

/// Why a reading gave no state.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    /// `git` is not installed, or not on the `PATH`.
    Missing,
    NoFolder,
    NotARepository,
    /// `git` ran but would not answer, with what it said.
    Said(String),
}

/// The latest reading and when it was taken, or `None` before the first.
type Reading = Option<(Result<GitState, Failure>, Timestamp)>;

/// What one `git status` printed.
#[derive(Debug, Default, PartialEq, Eq)]
struct Status {
    /// The commit checked out, which is `(initial)` before the first.
    head: String,
    branch: Option<String>,
    /// `None` when the branch has no upstream; whether that is for want of a
    /// remote, `git status` does not say.
    upstream: Option<Remote>,
    conflicts: usize,
    /// The changed files, relative to the top of the tree.
    files: Vec<PathBuf>,
}

/// Parse the output of `git status --porcelain=v2 --branch -z`.
///
/// The entries that begin `# ` describe the branch, and every other one is a
/// changed file, with its path after a number of fields that depends on its
/// kind; a rename is followed by the name it had.
///
/// **An upstream is told from the lack of one by its own line**, not by the
/// counts, which git leaves out when the upstream's branch no longer exists.
/// Reading only the counts once called the usual state after a push
/// `no upstream` (#369).
fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    let mut entries = text.split('\0');
    while let Some(entry) = entries.next() {
        let Some((kind, rest)) = entry.split_once(' ') else {
            continue;
        };
        let fields_before_path = match kind {
            "#" => {
                match rest.split_once(' ') {
                    Some(("branch.oid", head)) => status.head = head.to_string(),
                    Some(("branch.head", branch)) if branch != "(detached)" => {
                        status.branch = Some(branch.to_string());
                    }
                    Some(("branch.upstream", _)) => {
                        status.upstream = Some(Remote::Gone { unpushed: 0 });
                    }
                    Some(("branch.ab", counts)) => status.upstream = read_counts(counts),
                    _ => {}
                }
                continue;
            }
            "?" => 0,
            "1" => 7,
            "2" => {
                entries.next();
                8
            }
            "u" => {
                status.conflicts += 1;
                9
            }
            _ => continue,
        };
        if let Some(file) = rest.splitn(fields_before_path + 1, ' ').last() {
            status.files.push(PathBuf::from(file));
        }
    }
    status
}

/// Read `+2 -1`: two commits ahead of the upstream and one behind.
fn read_counts(counts: &str) -> Option<Remote> {
    let (ahead, behind) = counts.split_once(' ')?;
    Some(Remote::Tracked {
        ahead: ahead.strip_prefix('+')?.parse().ok()?,
        behind: behind.strip_prefix('-')?.parse().ok()?,
    })
}

/// Run one `git` command in `path` and give back what it printed.
///
/// `--no-optional-locks` is what makes the panel's promise not to write to the
/// repository true: a plain `git status` rewrites the index with the file times
/// it found, and holds a lock while it does, which can fail a commit the reader
/// is making at that moment.
fn git(path: &Path, args: &[&str]) -> Result<String, Failure> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .args(args)
        .current_dir(path)
        // So that what it says of a failure can be recognised.
        .env("LC_ALL", "C")
        // Nothing reads it, and it must not reach the terminal mirador is
        // drawing on.
        .stdin(Stdio::null())
        .output()
        .map_err(|_| Failure::Missing)?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(if said.contains("not a git repository") {
            Failure::NotARepository
        } else {
            Failure::Said(crate::limits::tidy(&said))
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// What a thread remembers of its repository between readings, all of which
/// holds for as long as the same commit is checked out. With it, a repository
/// nobody has committed to costs one command a reading rather than four, which
/// is what makes a list of thirty reasonable to leave open all day.
#[derive(Debug)]
struct Known {
    head: String,
    root: PathBuf,
    /// The repository's own folder, and the one it shares with its worktrees.
    dirs: Vec<PathBuf>,
    commits: Vec<Timestamp>,
}

impl Known {
    fn ask(path: &Path, head: String) -> Result<Self, Failure> {
        let places = git(
            path,
            &[
                "rev-parse",
                "--show-toplevel",
                "--git-dir",
                "--git-common-dir",
            ],
        )?;
        let mut places = places.lines().map(|place| path.join(place));
        Ok(Self {
            head,
            root: places.next().unwrap_or_else(|| path.to_path_buf()),
            dirs: places.collect(),
            commits: commit_times(path),
        })
    }
}

/// Ask `git` for the state of the repository at `path`. Blocks for the length
/// of a few local commands; a thread's job.
fn read(path: &Path, known: &mut Option<Known>) -> Result<GitState, Failure> {
    if !path.is_dir() {
        *known = None;
        return Err(Failure::NoFolder);
    }
    let status = parse_status(&git(path, &["status", "--porcelain=v2", "--branch", "-z"])?);
    let known = match known.take() {
        Some(same) if same.head == status.head => known.insert(same),
        _ => known.insert(Known::ask(path, status.head.clone())?),
    };
    // A linked worktree has a FETCH_HEAD of its own, and shares what was
    // fetched with the others. A fetch that failed leaves the file empty.
    let fetched = known
        .dirs
        .iter()
        .filter_map(|dir| std::fs::metadata(dir.join("FETCH_HEAD")).ok())
        .filter(|file| file.len() > 0)
        .filter_map(|file| modified(&file))
        .max();
    let written = status
        .files
        .iter()
        .take(MAX_STATS)
        .filter_map(|file| std::fs::symlink_metadata(known.root.join(file)).ok())
        .filter_map(|file| modified(&file))
        .max();

    Ok(GitState {
        remote: remote(path, &status),
        branch: status.branch,
        changed: status.files.len(),
        conflicts: status.conflicts,
        touched: known.commits.first().copied().max(written),
        fetched,
        history: by_day(&known.commits, Timestamp::now(), &TimeZone::system()),
        root: known.root.clone(),
    })
}

fn modified(file: &std::fs::Metadata) -> Option<Timestamp> {
    Timestamp::try_from(file.modified().ok()?).ok()
}

/// Where the branch stands, asking further where `git status` leaves it open:
/// with no upstream there may still be commits that are nowhere but here.
fn remote(path: &Path, status: &Status) -> Remote {
    if let Some(tracked @ Remote::Tracked { .. }) = status.upstream {
        return tracked;
    }
    if git(path, &["remote"]).is_ok_and(|names| names.trim().is_empty()) {
        return Remote::Absent;
    }
    // It fails before the first commit, when there is nothing to push.
    let unpushed = git(path, &["rev-list", "--count", "HEAD", "--not", "--remotes"])
        .ok()
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0);
    match status.upstream {
        Some(_) => Remote::Gone { unpushed },
        None => Remote::NoUpstream { unpushed },
    }
}

/// When the branch's commits were made: the newest, whenever it was, and then
/// the others of the last [`DAYS`] days. Empty before the first commit.
fn commit_times(path: &Path) -> Vec<Timestamp> {
    let log = |which: &str| {
        let printed = git(path, &["log", "--no-show-signature", "--format=%ct", which]);
        let times = |text: String| -> Vec<Timestamp> {
            text.lines()
                .filter_map(|line| Timestamp::from_second(line.trim().parse().ok()?).ok())
                .collect()
        };
        printed.map(times).unwrap_or_default()
    };
    let mut commits = log("-1");
    // A day more than is drawn: git counts back from now, and the chart's first
    // day begins at midnight.
    let recent = log(&format!("--since={}.days", DAYS + 1));
    if !recent.is_empty() {
        commits = recent;
    }
    commits
}

/// How many of `commits` were made on each of the last [`DAYS`] days, by the
/// reader's own calendar, with today last.
fn by_day(commits: &[Timestamp], now: Timestamp, zone: &TimeZone) -> [u32; DAYS] {
    let mut days = [0; DAYS];
    let today = now.to_zoned_datetime(zone.clone()).date();
    for commit in commits {
        let date = commit.to_zoned_datetime(zone.clone()).date();
        let ago = today.duration_since(date).as_hours() / 24;
        if let Some(day) = usize::try_from(ago)
            .ok()
            .and_then(|ago| (DAYS - 1).checked_sub(ago))
        {
            days[day] += 1;
        }
    }
    days
}

/// What the repository's remote is said to be, for the panel of one.
fn remote_words(remote: Remote) -> (Mark, String) {
    let (mark, words) = match remote {
        Remote::Absent => (Mark::Unknown, "no remote".to_string()),
        Remote::NoUpstream { unpushed: 0 } => (Mark::Unknown, "no upstream".to_string()),
        Remote::Gone { unpushed: 0 } => (Mark::Attention, "upstream gone".to_string()),
        Remote::Tracked {
            ahead: 0,
            behind: 0,
        } => (Mark::Good, "up to date".to_string()),
        _ => (Mark::Attention, unfinished_remote(remote).join(", ")),
    };
    (mark, words)
}

/// What is unfinished between the branch and its remote, a phrase for each.
fn unfinished_remote(remote: Remote) -> Vec<String> {
    let mut parts = Vec::new();
    let (push, pull) = match remote {
        Remote::Absent => (0, 0),
        Remote::NoUpstream { unpushed } => (unpushed, 0),
        Remote::Gone { unpushed } => {
            parts.push("upstream gone".to_string());
            (unpushed, 0)
        }
        Remote::Tracked { ahead, behind } => (ahead, behind),
    };
    if push > 0 {
        parts.push(format!("↑{push} to push"));
    }
    if pull > 0 {
        parts.push(format!("↓{pull} to pull"));
    }
    parts
}

/// What the files are said to be.
fn files_words(state: &GitState) -> (Mark, String) {
    match (state.changed, state.conflicts) {
        (0, _) => (Mark::Good, "clean".to_string()),
        (changed, 0) => (Mark::Attention, format!("{changed} changed")),
        (changed, conflicts) => (
            Mark::Attention,
            format!("{changed} changed, {conflicts} in conflict"),
        ),
    }
}

/// Everything unfinished in a repository, in the words of one row.
fn summary(state: &GitState) -> (Mark, String) {
    let mut parts = Vec::new();
    if state.changed > 0 {
        parts.push(files_words(state).1);
    }
    parts.extend(unfinished_remote(state.remote));
    if state.branch.is_none() {
        parts.push("detached HEAD".to_string());
    }
    if parts.is_empty() {
        (Mark::Good, "clean".to_string())
    } else {
        (Mark::Attention, parts.join(", "))
    }
}

/// What a [`Failure`] says to the reader.
fn failure_text(failure: &Failure) -> String {
    match failure {
        Failure::Missing => "git not found on your PATH".to_string(),
        Failure::NoFolder => "folder not found".to_string(),
        Failure::NotARepository => "not a git repository".to_string(),
        Failure::Said(why) => why.clone(),
    }
}

/// What to call each repository: its folder's name, with the folder above it
/// where two would otherwise be called the same.
fn names(roots: &[&Path]) -> Vec<String> {
    let name = |path: &Path| {
        path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    roots
        .iter()
        .map(|root| {
            let own = name(root);
            let shared = roots.iter().filter(|other| name(other) == own).count() > 1;
            match root.parent().and_then(Path::file_name) {
                Some(above) if shared => format!("{}/{own}", above.to_string_lossy()),
                _ => own,
            }
        })
        .collect()
}

/// `path` as the reader would write it, with `~` for the home folder.
fn tilde(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// A bar `level` eighths of a cell high, in the cell `row` rows above the
/// bottom, or a space where it does not reach.
fn bar(level: usize, row: usize) -> char {
    match level.saturating_sub(row * 8) {
        0 => ' ',
        eighths => BARS[eighths.min(8) - 1],
    }
}

/// How many eighths high the bar for `count` is, in `rows` rows, when `most`
/// fills them. Any commit at all shows.
fn level(count: u32, most: u32, rows: usize) -> usize {
    (count as usize * rows * 8).div_ceil(most.max(1) as usize)
}

/// One row of a chart of days, each `wide` cells: bars, a dot at the foot of a
/// day with none, and today in the accent colour.
fn chart_row(
    days: &[u32],
    most: u32,
    (row, rows): (usize, usize),
    wide: usize,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let last = days.len().saturating_sub(1);
    days.iter()
        .enumerate()
        .map(|(day, &count)| {
            if count == 0 {
                let foot = if row == 0 { "·" } else { " " };
                return Span::styled(format!("{foot:<wide$}"), Style::default().fg(theme.muted));
            }
            let color = if day == last {
                theme.accent
            } else {
                theme.label
            };
            Span::styled(
                String::from(bar(level(count, most, rows), row)).repeat(wide),
                Style::default().fg(color),
            )
        })
        .collect()
}

/// One repository as of the last tick: everything the panel draws of it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    name: String,
    /// The path, as the reader would write it.
    path: String,
    /// `None` until the first reading.
    reading: Option<Result<GitState, Failure>>,
    /// How long ago the reading was taken, when that is long enough ago that it
    /// can no longer pass for the present.
    stale: Option<String>,
    touched: String,
    fetched: String,
}

impl Shown {
    fn state(&self) -> Option<&GitState> {
        self.reading.as_ref()?.as_ref().ok()
    }

    /// What stands in for a state that is missing or out of date.
    fn excuse(&self) -> Option<(Mark, String)> {
        if let Some(age) = &self.stale {
            return Some((Mark::Unknown, format!("last read {age}")));
        }
        match &self.reading {
            None => Some((Mark::Unknown, "reading…".to_string())),
            Some(Err(failure)) => Some((Mark::Bad, failure_text(failure))),
            Some(Ok(_)) => None,
        }
    }

    /// Its mark and its state, in one row's words.
    fn said(&self) -> (Mark, String) {
        self.excuse()
            .or_else(|| self.state().map(summary))
            .unwrap_or((Mark::Unknown, "–".to_string()))
    }

    fn branch(&self) -> &str {
        self.state()
            .and_then(|state| state.branch.as_deref())
            .unwrap_or("–")
    }
}

/// The git panel.
#[derive(Debug)]
pub struct GitPanel {
    config: GitConfig,
    /// `[git.keys]` over the defaults.
    keys: PanelKeymap<GitAction>,
    /// The first row on screen, of a list too long for the panel.
    offset: usize,
    /// The repositories to watch, with `~` expanded, in the reader's order.
    repos: Vec<PathBuf>,
    /// The latest reading of each, shared with the threads that take them.
    shared: Arc<Mutex<Vec<Reading>>>,
    stop: Arc<AtomicBool>,
    /// The repositories as of the last tick, which is what is drawn.
    shown: Vec<Shown>,
}

impl GitPanel {
    /// Start a reading thread for each repository and return immediately. With
    /// none named there is nothing to ask, and no thread is started.
    pub fn new(config: GitConfig) -> Self {
        let panel = Self::idle(config);
        let interval = panel.interval();
        for (index, repo) in panel.repos.iter().cloned().enumerate() {
            let shared = Arc::clone(&panel.shared);
            let stop = Arc::clone(&panel.stop);
            std::thread::Builder::new()
                .name("mirador-git".into())
                .spawn(move || {
                    let mut known = None;
                    loop {
                        let reading = (read(&repo, &mut known), Timestamp::now());
                        shared.lock().unwrap_or_else(PoisonError::into_inner)[index] =
                            Some(reading);
                        if crate::poll::wait(interval, &stop, || false) == crate::poll::Wake::Stop {
                            break;
                        }
                    }
                })
                .expect("spawning a git thread");
        }
        panel
    }

    /// The panel with its repositories and nothing asking them.
    fn idle(config: GitConfig) -> Self {
        let mut repos = Vec::new();
        for path in config.path.iter().chain(&config.repos) {
            let path = crate::prompt::expand_tilde(&path.to_string_lossy());
            if !repos.contains(&path) {
                repos.push(path);
            }
        }
        let mut panel = Self {
            config,
            keys: PanelKeymap::defaults("git", ACTIONS),
            offset: 0,
            shared: Arc::new(Mutex::new(vec![None; repos.len()])),
            repos,
            stop: Arc::default(),
            shown: Vec::new(),
        };
        panel.shown = panel.shown_at(Timestamp::now());
        panel
    }

    /// Repositories in every state worth drawing, with no thread or program
    /// behind them, for the sweep and the dump.
    #[cfg(test)]
    pub(crate) fn canned(config: GitConfig) -> Self {
        let now = Timestamp::now();
        let day = Duration::from_hours(24);
        let state = |branch: &str, changed, remote, touched: Duration, recent: &[u32]| {
            let mut history = [0; DAYS];
            history[DAYS - recent.len()..].copy_from_slice(recent);
            Ok(GitState {
                root: PathBuf::new(),
                branch: Some(branch.into()),
                changed,
                conflicts: 0,
                remote,
                touched: Some(now - touched),
                fetched: Some(now - 6 * day),
                history,
            })
        };
        let level = |ahead, behind| Remote::Tracked { ahead, behind };
        let found = [
            (
                "mirador",
                state(
                    "main",
                    3,
                    level(0, 0),
                    Duration::from_secs(20),
                    &[2, 5, 1, 0, 0, 7, 4, 9, 6, 3, 0, 2, 4],
                ),
            ),
            (
                "ember-trove",
                state(
                    "fix/health",
                    0,
                    level(2, 0),
                    5 * day,
                    &[1, 3, 0, 0, 2, 6, 4, 1, 3, 0, 0, 0, 0, 0],
                ),
            ),
            (
                "prusalink",
                state(
                    "main",
                    0,
                    level(0, 0),
                    3 * day,
                    &[4, 2, 0, 0, 1, 0, 0, 2, 0, 0, 0],
                ),
            ),
            ("dotfiles", state("main", 1, level(0, 4), 16 * day, &[])),
            ("old-notes", Err(Failure::NoFolder)),
        ];
        let mut panel = Self::idle(GitConfig {
            path: None,
            repos: found
                .iter()
                .map(|(name, _)| PathBuf::from(format!("/code/{name}")))
                .collect(),
            ..config
        });
        *panel.shared.lock().unwrap() = found
            .into_iter()
            .zip(&panel.repos)
            .map(|((_, reading), root)| {
                let reading = reading.map(|state| GitState {
                    root: root.clone(),
                    ..state
                });
                Some((reading, now))
            })
            .collect();
        panel.shown = panel.shown_at(now);
        panel
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(self.config.refresh_secs.max(MIN_REFRESH_SECS))
    }

    /// Every repository as it reads at `now`.
    fn shown_at(&self, now: Timestamp) -> Vec<Shown> {
        let readings = self
            .shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let roots: Vec<&Path> = readings
            .iter()
            .zip(&self.repos)
            .map(|(reading, repo)| match reading {
                Some((Ok(state), _)) => state.root.as_path(),
                _ => repo.as_path(),
            })
            .collect();
        let ago = |at: Timestamp| signal::ago(signal::elapsed(at, now));
        names(&roots)
            .into_iter()
            .zip(&roots)
            .zip(&readings)
            .map(|((name, root), reading)| {
                let state = reading
                    .as_ref()
                    .and_then(|(reading, _)| reading.as_ref().ok());
                Shown {
                    name,
                    path: tilde(root),
                    reading: reading.as_ref().map(|(reading, _)| reading.clone()),
                    stale: reading
                        .as_ref()
                        .filter(|(_, at)| signal::elapsed(*at, now) > 3 * self.interval())
                        .map(|(_, at)| ago(*at)),
                    touched: state
                        .and_then(|state| state.touched)
                        .map_or_else(|| "–".to_string(), ago),
                    fetched: match state.map(|state| (state.remote, state.fetched)) {
                        None | Some((Remote::Absent, _)) => String::new(),
                        Some((_, Some(at))) => format!("fetched {}", ago(at)),
                        Some((_, None)) => "not fetched yet".to_string(),
                    },
                }
            })
            .collect()
    }

    /// The lines the panel draws in `area`.
    fn lines(&self, area: Rect, theme: &Theme) -> Vec<Line<'static>> {
        let muted = Style::default().fg(theme.muted);
        let missing = |shown: &Shown| shown.reading == Some(Err(Failure::Missing));
        if self.shown.iter().any(missing) {
            return vec![text(
                &format!(
                    "{} {}",
                    Mark::Attention.symbol(),
                    failure_text(&Failure::Missing)
                ),
                area.width,
                Style::default().fg(theme.warning),
            )];
        }
        match self.shown.as_slice() {
            [] => vec![
                text("No repository set.", area.width, muted),
                text(
                    "Name some with [git] repos in your config.",
                    area.width,
                    muted,
                ),
            ],
            [one] => one_repo(one, area, theme),
            several => repo_list(several, self.offset, area, theme),
        }
    }
}

/// One line of prose, cut to `width` with an ellipsis.
fn text(body: &str, width: u16, style: Style) -> Line<'static> {
    Line::from(Span::styled(
        grid::truncate(body, usize::from(width)),
        style,
    ))
}

/// A repository on its own: its branch, its files and its remote, and a chart
/// of its commits where there is room under them.
fn one_repo(shown: &Shown, area: Rect, theme: &Theme) -> Vec<Line<'static>> {
    let row = |name: &str, (mark, state): (Mark, String), age: &str| Row {
        mark,
        name: name.to_string(),
        state,
        age: age.to_string(),
    };
    let (Some(state), None) = (shown.state(), shown.excuse()) else {
        let mut rows = vec![row(&shown.name, shown.said(), &shown.path)];
        give_up_the_path(&mut rows, area.width);
        return signal::lines(&rows, area.width, theme);
    };
    let branch = match &state.branch {
        Some(branch) => (Mark::Subject, branch.clone()),
        None => (Mark::Attention, "detached HEAD".to_string()),
    };
    let mut rows = vec![
        row(&shown.name, branch, &shown.path),
        row(
            "files",
            files_words(state),
            &format!("touched {}", shown.touched),
        ),
        row("remote", remote_words(state.remote), &shown.fetched),
    ];
    give_up_the_path(&mut rows, area.width);
    let mut lines = signal::lines(&rows, area.width, theme);
    lines.extend(chart(
        &state.history,
        area.width,
        area.height.saturating_sub(3),
        theme,
    ));
    lines
}

/// Drop the path, which is in the first row's age, where it does not fit. The
/// rows give up their ages together, so a deep folder would otherwise take the
/// two real ages with it.
fn give_up_the_path(rows: &mut [Row], width: u16) {
    let widest = |text: fn(&Row) -> &str| rows.iter().map(|r| cell_width(text(r))).max();
    let used = [
        widest(|r| &r.name),
        widest(|r| &r.state),
        widest(|r| &r.age),
    ]
    .into_iter()
    .flatten()
    .fold(1 + 3 * GUTTER + 1, u16::saturating_add);
    if used > width {
        rows[0].age = String::new();
    }
}

/// The commits of the last [`DAYS`] days, under a blank line, in at most
/// `height` rows; nothing where they do not fit.
fn chart(history: &[u32; DAYS], width: u16, height: u16, theme: &Theme) -> Vec<Line<'static>> {
    let muted = Style::default().fg(theme.muted);
    let indent = usize::from(1 + GUTTER);
    let wide = (usize::from(width).saturating_sub(indent) / DAYS).min(3);
    // The blank line, the scale and the count, around at least one row of bars.
    if wide == 0 || height < 4 {
        return Vec::new();
    }
    let total: u32 = history.iter().sum();
    if total == 0 {
        return vec![
            Line::default(),
            text(
                &format!("  no commits in the last {DAYS} days"),
                width,
                muted,
            ),
        ];
    }
    let rows = usize::from((height - 3).min(CHART_ROWS));
    let most = history.iter().copied().max().unwrap_or(0);
    let mut lines = vec![Line::default()];
    lines.extend((0..rows).rev().map(|row| {
        let mut spans = vec![Span::raw(" ".repeat(indent))];
        spans.extend(chart_row(history, most, (row, rows), wide, theme));
        Line::from(spans)
    }));
    let first = format!("{DAYS} days ago");
    let today = DAYS * wide - first.len();
    lines.push(text(
        &format!("{:indent$}{first}{:>today$}", "", "today"),
        width,
        muted,
    ));
    let commits = if total == 1 { "commit" } else { "commits" };
    lines.push(grid::assemble(
        vec![
            vec![Span::styled(
                format!("  {total} {commits}"),
                Style::default().fg(theme.text),
            )],
            vec![Span::styled(format!(" in the last {DAYS} days"), muted)],
        ],
        width,
    ));
    lines
}

/// Several repositories, a row each, under column headers where there is a row
/// to spare. Where there are more than fit, the unfinished come first, the list
/// scrolls to `offset`, and the last row says how many are out of sight each way
/// and whether any of them is unfinished.
fn repo_list(shown: &[Shown], offset: usize, area: Rect, theme: &Theme) -> Vec<Line<'static>> {
    let height = usize::from(area.height);
    let unfinished = |mark: Mark| matches!(mark, Mark::Attention | Mark::Bad);
    let said: Vec<(Mark, String)> = shown.iter().map(Shown::said).collect();
    let columns = list_columns(shown, &said, area.width);
    let sparked = columns[4].min_total == 0;
    let table = Grid::new(&columns, area.width);
    let most = shown
        .iter()
        .filter_map(Shown::state)
        .flat_map(|state| &state.history[DAYS - LIST_DAYS..])
        .copied()
        .max()
        .unwrap_or(0);

    let mut order: Vec<usize> = (0..shown.len()).collect();
    let mut window = 0..shown.len();
    if shown.len() > height {
        // Stable, so each half keeps the reader's own order.
        order.sort_by_key(|&at| !unfinished(said[at].0));
        let first = offset.min(furthest(shown.len(), height));
        window = first..first + height.saturating_sub(1);
    }
    let mut lines = Vec::new();
    if height > shown.len() {
        lines.push(table.header(theme));
    }
    let muted = Style::default().fg(theme.muted);
    for &at in &order[window.clone()] {
        let (repo, (mark, words)) = (&shown[at], &said[at]);
        let state = repo.state().filter(|_| repo.excuse().is_none());
        let mut line = table.row(&[
            Span::styled(mark.symbol(), Style::default().fg(mark.color(theme))),
            Span::styled(repo.name.as_str(), Style::default().fg(theme.text)),
            Span::styled(repo.branch(), muted),
            Span::styled(words.as_str(), Style::default().fg(mark.text_color(theme))),
            Span::styled("–", muted),
            Span::styled(repo.touched.as_str(), muted),
        ]);
        if let Some(state) = state.filter(|_| sparked) {
            // The grid lays a cell in one style, and a sparkline has three, so
            // the cell it left is exchanged for bars of the same width. The
            // sparkline and the age are always the last two columns, with a
            // gutter between them.
            let cell = line.spans.len() - 3;
            let days = &state.history[DAYS - LIST_DAYS..];
            line.spans
                .splice(cell..=cell, chart_row(days, most, (0, 1), 1, theme));
        }
        lines.push(line);
    }
    let (above, below) = (window.start, order.len() - window.end);
    if above + below > 0 {
        let mut hidden = Vec::new();
        for (arrow, count) in [('↑', above), ('↓', below)] {
            if count > 0 {
                hidden.push(format!("{arrow}{count}"));
            }
        }
        let mut parts = vec![vec![Span::styled(
            format!("  {} more", hidden.join(" ")),
            muted,
        )]];
        let left = order[..window.start]
            .iter()
            .chain(&order[window.end..])
            .filter(|&&at| unfinished(said[at].0))
            .count();
        if left > 0 {
            parts.push(vec![Span::styled(
                format!(", {left} unfinished"),
                Style::default().fg(theme.warning),
            )]);
        }
        lines.push(grid::assemble(parts, area.width));
    }
    lines
}

/// The furthest a list of `len` repositories scrolls in `height` rows, the last
/// of which says what is out of sight; none when they all fit.
fn furthest(len: usize, height: usize) -> usize {
    if len > height {
        len - height.saturating_sub(1)
    } else {
        0
    }
}

/// The list's columns at `width`, sized once for every row (invariant 5): the
/// mark, the name, the branch, the state, the sparkline and the age.
///
/// As the panel narrows the sparkline goes first, then the age, then the branch
/// shortens and goes. The name and the state are what the reader came for, and
/// the name gives way to the state. A column that goes is given a threshold no
/// width meets.
fn list_columns(shown: &[Shown], said: &[(Mark, String)], width: u16) -> [Column; 6] {
    /// The least of a branch's name worth showing.
    const LEAST_BRANCH: u16 = 8;
    /// The most a branch is given; some are whole sentences.
    const MOST_BRANCH: u16 = 24;
    let widest =
        |label: &str, cells: &mut dyn Iterator<Item = u16>| cells.fold(cell_width(label), u16::max);
    let name = widest("repo", &mut shown.iter().map(|r| cell_width(&r.name)));
    let branch =
        widest("branch", &mut shown.iter().map(|r| cell_width(r.branch()))).min(MOST_BRANCH);
    let state = widest(
        "state",
        &mut said.iter().map(|(_, words)| cell_width(words)),
    );
    let touched = widest("touched", &mut shown.iter().map(|r| cell_width(&r.touched)));
    let days = u16::try_from(LIST_DAYS).unwrap_or(u16::MAX);

    // Each of these with the blank before it, and one more after a name or a
    // branch, which run into the next word otherwise.
    let core = [1, GUTTER, name, 1, GUTTER, state]
        .into_iter()
        .fold(0, u16::saturating_add);
    let mut spare = width.saturating_sub(core);
    let mut take = |cells: u16| {
        let fits = cells <= spare;
        if fits {
            spare -= cells;
        }
        fits
    };
    let full = take(GUTTER + branch + 1);
    let aged = full && take(GUTTER + touched);
    let sparked = aged && take(GUTTER + days + 1);
    let branch = if full {
        branch + 1
    } else {
        let left = spare.saturating_sub(GUTTER);
        if left >= LEAST_BRANCH { left } else { 0 }
    };
    let name = if core <= width {
        name + 1
    } else {
        // A third is the least a name keeps, so the rows can still be told
        // apart when a state is long.
        let room = width.saturating_sub(1 + GUTTER);
        let left = room.saturating_sub(GUTTER).saturating_sub(state);
        (name + 1).min(left.max(room / 3))
    };
    let shown_if = |shown| if shown { 0 } else { u16::MAX };
    let column = |label, width, align, shown| Column {
        label,
        width,
        align,
        min_total: shown_if(shown),
    };
    [
        column("", Width::Fixed(1), Align::Left, true),
        column("repo", Width::Fixed(name), Align::Left, true),
        column("branch", Width::Fixed(branch), Align::Left, branch > 0),
        column("state", Width::Flex(1), Align::Left, true),
        column("last 14 days", Width::Fixed(days), Align::Left, sparked),
        column("touched", Width::Fixed(touched + 1), Align::Right, aged),
    ]
}

impl Drop for GitPanel {
    /// See `Drop for StocksPanel`: a panel can be dropped without `shutdown`,
    /// and the picker rebuilding the dashboard does exactly that.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Panel for GitPanel {
    fn title(&self) -> String {
        "Git".to_string()
    }

    fn bindings(&self) -> &[Binding] {
        self.keys.bindings()
    }

    fn set_keys(&mut self, config: &crate::config::Config) {
        self.keys = PanelKeymap::or_defaults("git", ACTIONS, &config.git.keys);
    }

    fn handle_key(&mut self, key: KeyEvent) -> KeyOutcome {
        // The offset is bounded by the next draw, which knows the height.
        self.offset = match self.keys.action(key) {
            Some(GitAction::Down) => self.offset.saturating_add(1),
            Some(GitAction::Up) => self.offset.saturating_sub(1),
            Some(GitAction::Last) => usize::MAX,
            Some(GitAction::First) => 0,
            None => return KeyOutcome::Ignored,
        };
        KeyOutcome::Consumed
    }

    fn handle_mouse(&mut self, event: MouseEvent, _area: Rect) -> KeyOutcome {
        self.offset = match event.kind {
            MouseEventKind::ScrollDown => self.offset.saturating_add(1),
            MouseEventKind::ScrollUp => self.offset.saturating_sub(1),
            _ => return KeyOutcome::Ignored,
        };
        KeyOutcome::Consumed
    }

    fn refresh_interval(&self) -> Duration {
        // The threads read on their own interval; the panel only needs to notice
        // an answer, and a second is generous for that.
        Duration::from_secs(1)
    }

    fn max_height(&self) -> Option<u16> {
        let rows = match self.repos.len() {
            0 => 2,
            // The rows, a blank, the bars, their scale and the count.
            1 => 3 + 1 + CHART_ROWS + 2,
            // The header, and a row each.
            several => u16::try_from(several).unwrap_or(u16::MAX).saturating_add(1),
        };
        Some(rows.saturating_add(FRAME_HEIGHT))
    }

    fn tick(&mut self) -> bool {
        let shown = self.shown_at(Timestamp::now());
        let changed = shown != self.shown;
        self.shown = shown;
        changed
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        self.offset = self
            .offset
            .min(furthest(self.shown.len(), usize::from(area.height)));
        let lines = self.lines(area, ctx.theme);
        frame.render_widget(Paragraph::new(lines), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;
    use crate::widgets::testing::screen;

    /// What the panel says of a branch, from the bytes git prints to the marks
    /// and words on screen. Tested end to end because #369 was two halves that
    /// were each tested and did not meet.
    #[test]
    fn every_state_of_a_branch_is_said_as_what_it_is() {
        use Mark::{Attention, Good};
        for (counts, one, list) in [
            ("# branch.ab +0 -0\0", (Good, "up to date"), "clean"),
            (
                "# branch.ab +4 -0\0",
                (Attention, "↑4 to push"),
                "↑4 to push",
            ),
            (
                "# branch.ab +0 -3\0",
                (Attention, "↓3 to pull"),
                "↓3 to pull",
            ),
            (
                "# branch.ab +2 -1\0",
                (Attention, "↑2 to push, ↓1 to pull"),
                "↑2 to push, ↓1 to pull",
            ),
            // Git gives no counts against a branch that does not exist.
            ("", (Attention, "upstream gone"), "upstream gone"),
        ] {
            let status = parse_status(&format!(
                "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0{counts}"
            ));
            assert_eq!(status.head, "abc");
            assert_eq!(status.branch.as_deref(), Some("main"));
            let state = GitState {
                branch: status.branch,
                remote: status.upstream.unwrap(),
                ..GitState::default()
            };
            assert_eq!(
                remote_words(state.remote),
                (one.0, one.1.into()),
                "{counts}"
            );
            assert_eq!(summary(&state).1, list, "{counts}");
        }
        let none = parse_status("# branch.oid (initial)\0# branch.head feature/x\0");
        assert_eq!(none.branch.as_deref(), Some("feature/x"));
        assert_eq!(none.upstream, None);
        assert_eq!(parse_status("# branch.head (detached)\0").branch, None);
    }

    #[test]
    fn changed_files_are_counted_and_a_rename_is_one() {
        let status = parse_status(
            "# branch.head main\0\
             1 .M N... 100644 100644 100644 aa aa a b.rs\0\
             2 R. N... 100644 100644 100644 aa aa R100 new.rs\0old.rs\0\
             u UU N... 100644 100644 100644 100644 aa bb cc both.rs\0\
             ? x y.rs\0",
        );
        assert_eq!(
            status.files,
            ["a b.rs", "new.rs", "both.rs", "x y.rs"].map(PathBuf::from)
        );
        assert_eq!(status.conflicts, 1);
    }

    /// A commit that is on no remote is unfinished whether or not the branch has
    /// an upstream to say so, and a repository with no remote is not.
    #[test]
    fn a_branch_with_no_upstream_says_what_is_nowhere_but_here() {
        for (remote, one, list) in [
            (Remote::Absent, "no remote", "clean"),
            (Remote::NoUpstream { unpushed: 0 }, "no upstream", "clean"),
            (
                Remote::NoUpstream { unpushed: 2 },
                "↑2 to push",
                "↑2 to push",
            ),
            (
                Remote::Gone { unpushed: 2 },
                "upstream gone, ↑2 to push",
                "upstream gone, ↑2 to push",
            ),
        ] {
            let state = GitState {
                branch: Some("x".into()),
                remote,
                ..GitState::default()
            };
            assert_eq!(remote_words(remote).1, one);
            assert_eq!(summary(&state).1, list);
        }
    }

    /// Real repositories, because what is being checked is what git does. The
    /// readings of `copy` share a memory, as a thread's do, so a commit made
    /// between two of them has to be noticed.
    #[test]
    fn a_real_repository_is_read_without_being_written_to() {
        let dir = TempDir::new("git-panel");
        let run = |at: &Path, args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=x", "-c", "user.email=x@example.test"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .current_dir(at)
                .stdin(Stdio::null())
                .output()
                .expect("git is needed to test the git panel");
            assert!(out.status.success(), "git {args:?}: {out:?}");
        };
        let top = dir.join("x");
        let top = top.parent().unwrap();
        run(top, &["init", "-q", "work"]);
        let work = top.join("work");

        let empty = read(&work, &mut None).unwrap();
        assert_eq!(empty.branch.as_deref(), Some("main"));
        assert_eq!((empty.remote, empty.touched), (Remote::Absent, None));

        std::fs::write(work.join("a.txt"), "a").unwrap();
        run(&work, &["add", "."]);
        run(&work, &["commit", "-q", "-m", "one"]);
        run(top, &["clone", "-q", "work", "copy"]);
        let copy = top.join("copy");
        let mut known = None;
        let level = read(&copy, &mut known).unwrap();
        assert_eq!(
            level.remote,
            Remote::Tracked {
                ahead: 0,
                behind: 0
            }
        );
        assert_eq!(level.fetched, None, "a clone is not a fetch");
        assert_eq!(level.history[DAYS - 1], 1);
        assert_eq!(level.root.file_name().unwrap(), "copy");

        run(&copy, &["fetch", "-q"]);
        assert!(read(&copy, &mut known).unwrap().fetched.is_some());

        run(&copy, &["switch", "-q", "-c", "feature"]);
        assert_eq!(
            read(&copy, &mut known).unwrap().remote,
            Remote::NoUpstream { unpushed: 0 }
        );
        run(&copy, &["commit", "-q", "--allow-empty", "-m", "two"]);
        std::fs::create_dir(copy.join("sub")).unwrap();
        std::fs::write(copy.join("sub/new file.txt"), "b").unwrap();
        // A rewritten file with the same bytes is what tempts git to refresh
        // the index.
        std::fs::File::options()
            .write(true)
            .open(copy.join("a.txt"))
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_hours(24))
            .unwrap();
        let index = std::fs::read(copy.join(".git/index")).unwrap();
        let state = read(&copy.join("sub"), &mut known).unwrap();
        assert_eq!(state.remote, Remote::NoUpstream { unpushed: 1 });
        assert_eq!(state.changed, 1);
        assert_eq!(state.history[DAYS - 1], 2, "the new commit is counted");
        assert_eq!(state.root.file_name().unwrap(), "copy");
        assert_eq!(
            std::fs::read(copy.join(".git/index")).unwrap(),
            index,
            "a reading must not write to the repository"
        );

        assert_eq!(read(&top.join("gone"), &mut None), Err(Failure::NoFolder));
    }

    #[test]
    fn commits_are_counted_by_the_readers_own_days() {
        let zone = TimeZone::get("America/New_York").unwrap();
        let at = |text: &str| text.parse::<Timestamp>().unwrap();
        let days = by_day(
            &[
                at("2026-12-30T05:30:00Z"),
                // 23:30 the evening before, in New York.
                at("2026-12-30T04:30:00Z"),
                at("2026-12-01T17:00:00Z"),
                at("2026-11-30T17:00:00Z"),
            ],
            at("2026-12-30T16:00:00Z"),
            &zone,
        );
        assert_eq!((days[DAYS - 1], days[DAYS - 2], days[0]), (1, 1, 1));
        assert_eq!(days.iter().sum::<u32>(), 3, "a day too old is not drawn");
    }

    #[test]
    fn two_repositories_of_one_name_are_told_apart() {
        assert_eq!(
            names(&["/work/api", "/home/api", "/home/web"].map(Path::new)),
            ["work/api", "home/api", "web"]
        );
    }

    /// `path` was the only setting before `repos`, and goes on working.
    #[test]
    fn path_and_repos_are_one_list_without_repeats() {
        let panel = GitPanel::idle(GitConfig {
            path: Some("/code/a".into()),
            repos: vec!["/code/b".into(), "/code/a".into()],
            ..GitConfig::default()
        });
        assert_eq!(panel.repos, ["/code/a", "/code/b"].map(PathBuf::from));
    }

    /// With no repository named, the panel says what is missing rather than
    /// guessing one.
    #[test]
    fn a_panel_with_no_repository_says_what_is_missing() {
        let mut panel = GitPanel::idle(GitConfig::default());
        let rows = screen(&mut panel, 50, 6);
        assert_eq!(rows[0], "No repository set.");
        assert_eq!(rows[1], "Name some with [git] repos in your config.");
    }

    /// The first of the canned repositories, on its own.
    fn canned_one() -> GitPanel {
        let mut panel = GitPanel::canned(GitConfig::default());
        panel.shown.truncate(1);
        panel
    }

    #[test]
    fn several_repositories_have_a_row_each_and_shed_columns_as_they_narrow() {
        let mut panel = GitPanel::canned(GitConfig::default());
        assert_eq!(
            screen(&mut panel, 76, 6),
            [
                "  REPO         BRANCH      STATE                     LAST 14 DAYS    TOUCHED",
                "▲ mirador      main        3 changed                 ·▂▅▁··▇▄█▆▃·▂▄  20s ago",
                "▲ ember-trove  fix/health  ↑2 to push                ▁▃··▂▆▄▁▃·····   5d ago",
                "● prusalink    main        clean                     ···▄▂··▁··▂···   3d ago",
                "▲ dotfiles     main        1 changed, ↓4 to pull     ··············  16d ago",
                "✗ old-notes    –           folder not found          –                     –",
            ]
        );
        assert_eq!(
            screen(&mut panel, 42, 5)[..2],
            ["▲ mirador      3 changed", "▲ ember-trove  ↑2 to push",]
        );
    }

    /// A list too long for the panel puts the unfinished first, says what is out
    /// of sight, and scrolls to it.
    #[test]
    fn a_list_that_does_not_fit_leads_with_the_unfinished_and_scrolls() {
        let mut panel = GitPanel::canned(GitConfig::default());
        let names = |rows: &[String]| -> Vec<String> {
            rows.iter()
                .filter_map(|row| row.split_whitespace().nth(1).map(String::from))
                .collect()
        };
        let rows = screen(&mut panel, 60, 4);
        assert_eq!(names(&rows[..3]), ["mirador", "ember-trove", "dotfiles"]);
        assert_eq!(rows[3], "  ↓2 more, 1 unfinished");

        let press = |panel: &mut GitPanel, code| {
            assert!(matches!(
                panel.handle_key(KeyEvent::new(code, KeyModifiers::NONE)),
                KeyOutcome::Consumed
            ));
        };
        press(&mut panel, KeyCode::Down);
        let rows = screen(&mut panel, 60, 4);
        assert_eq!(names(&rows[..3]), ["ember-trove", "dotfiles", "old-notes"]);
        assert_eq!(rows[3], "  ↑1 ↓1 more, 1 unfinished");

        press(&mut panel, KeyCode::End);
        let rows = screen(&mut panel, 60, 4);
        assert_eq!(names(&rows[..3]), ["dotfiles", "old-notes", "prusalink"]);
        press(&mut panel, KeyCode::Up);
        assert_eq!(panel.offset, 1, "the end is where the list ends");
    }

    #[test]
    fn one_repository_has_three_rows_and_a_chart_where_there_is_room() {
        let mut panel = canned_one();
        let rows = screen(&mut panel, 64, 10);
        assert_eq!(
            rows[..3],
            [
                "◆ mirador  main                                    /code/mirador",
                "▲ files    3 changed                             touched 20s ago",
                "● remote   up to date                             fetched 6d ago",
            ]
        );
        assert_eq!(rows[9], "  43 commits in the last 30 days");
        assert!(rows[8].ends_with("today"), "{rows:?}");
        assert_eq!(screen(&mut panel, 64, 4)[3], "", "no room for a chart");
    }

    /// Neither view builds a line wider than it was given, at any size.
    #[test]
    fn no_line_is_wider_than_the_panel() {
        for panel in [canned_one(), GitPanel::canned(GitConfig::default())] {
            for width in 1..=120 {
                for height in 1..=12 {
                    let area = Rect::new(0, 0, width, height);
                    let lines = panel.lines(area, &Theme::default());
                    assert!(lines.len() <= usize::from(height).max(3), "{area:?}");
                    for line in lines {
                        assert!(line.width() <= usize::from(width), "{area:?}: {line}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_failed_reading_says_why() {
        let mut panel = canned_one();
        panel.shown[0].reading = Some(Err(Failure::NotARepository));
        assert_eq!(
            screen(&mut panel, 60, 4)[0],
            "✗ mirador  not a git repository                /code/mirador"
        );
        panel.shown[0].reading = Some(Err(Failure::Missing));
        assert_eq!(screen(&mut panel, 50, 6)[0], "▲ git not found on your PATH");
    }

    /// A repository whose thread has stopped answering must not go on showing
    /// its last state as the present one.
    #[test]
    fn a_reading_too_old_to_trust_says_so() {
        let panel = GitPanel::canned(GitConfig::default());
        let later = panel.shown_at(Timestamp::now() + Duration::from_mins(8));
        assert_eq!(later[0].said(), (Mark::Unknown, "last read 8m ago".into()));
    }

    /// The interval is floored, so a config that asks for more often than the
    /// floor is read at the floor, and a reasonable one is left alone.
    #[test]
    fn the_interval_is_floored() {
        let interval = |refresh_secs| {
            GitPanel::idle(GitConfig {
                refresh_secs,
                ..GitConfig::default()
            })
            .interval()
        };
        assert_eq!(interval(0), Duration::from_secs(30));
        assert_eq!(interval(10), Duration::from_secs(30));
        assert_eq!(interval(60), Duration::from_secs(60));
    }
}
