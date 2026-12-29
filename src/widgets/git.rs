//! The repository at a glance: which branch, whether the tree is dirty, and
//! how far it is from its upstream.
//!
//! A *mirador* is a lookout, and one of the quietest questions a lookout asks
//! is "is anything left unattended?" — here, answered of a repository. The
//! panel runs `git status` on a thread of its own and shows the answer as
//! plainly as it can: the branch, whether there are uncommitted changes, and
//! the commits ahead of or behind the upstream, in the rows [`crate::signal`]
//! draws for `horizon` too. Nothing here ticks every second: the panel changes
//! when the repository does, when a reading fails, or as the reading ages.
//!
//! The repository is named by `[git].path`, and with none set the panel says
//! what is missing rather than guessing one — the same answer sky gives for a
//! place it was not told, and for the same reason. mirador runs `git` and reads
//! what it prints; it never writes to the repository, never pushes, and never
//! fetches. A reading is `git status`, which touches no network.
//!
//! The panel is not in the default layout: it watches a repository the reader
//! has to name, so a first run would show nothing until one is typed. `w`
//! places it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::config::GitConfig;
use crate::panel::{Panel, RenderContext};
use crate::signal::{self, Mark, Row};
use crate::theme::Theme;

/// The shortest time between two readings, whatever the config says. A reading
/// is a `git status`, which is cheap, but a dashboard left open all day has no
/// business starting one every second; thirty is the floor as well as the
/// default, the same arrangement the news panel makes.
const MIN_REFRESH_SECS: u64 = 30;

/// What one reading of the repository said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct GitState {
    /// The branch, or `None` for a detached HEAD.
    branch: Option<String>,
    /// Whether the tree has uncommitted changes.
    dirty: bool,
    upstream: Upstream,
}

/// Where the branch stands against its upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Upstream {
    /// The branch has none.
    #[default]
    None,
    /// One is configured, and its remote-tracking ref does not exist: the
    /// branch was deleted on the remote, or never pushed to it.
    Gone,
    /// It has one, and is this many commits from it.
    Tracked { ahead: u32, behind: u32 },
}

/// Why a reading gave no state.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    /// `git` is not installed, or not on the `PATH`.
    Missing,
    /// `git` ran but would not answer, with what it said.
    Said(String),
}

/// The latest reading, and why the most recent attempt gave none. A failed
/// reading keeps the last state, so a transient error does not blank the panel
/// — the same rule the weather and quote panels keep.
#[derive(Debug, Clone, Default)]
struct Reading {
    /// The last state read, and when.
    state: Option<(GitState, Timestamp)>,
    failure: Option<Failure>,
}

/// Parse the output of `git status --porcelain --branch`.
///
/// The first line is the branch line — `## <branch>...<upstream> [ahead N,
/// behind M]`, or `[gone]` — and every line after it is a changed file, so the tree is dirty
/// when any follow. The branch line has forms for a detached HEAD and a repo
/// with no commits yet; each is read as what it is rather than guessed at.
///
/// **Git prints no bracket when both counts are zero**, so a branch level with
/// its upstream is told from one with none by the `...`, which no branch name
/// can contain. Reading only the bracket called the usual state after a push
/// `no upstream` (#369).
fn parse_status(text: &str) -> GitState {
    let mut state = GitState::default();
    let mut lines = text.lines();
    let Some(head) = lines.next().and_then(|line| line.strip_prefix("## ")) else {
        // Not the shape we asked for; say nothing rather than guess.
        return state;
    };
    let (track, bracket) = match head.split_once(" [") {
        Some((track, rest)) => (track, Some(rest.trim_end_matches(']'))),
        None => (head, None),
    };
    let track = track.strip_prefix("No commits yet on ").unwrap_or(track);
    if track.starts_with("HEAD (") {
        // Detached: no branch, and so no upstream.
    } else if let Some((local, _)) = track.split_once("...") {
        state.branch = Some(local.to_string());
        state.upstream = read_tracking(bracket.unwrap_or_default());
    } else {
        state.branch = Some(track.to_string());
    }
    state.dirty = lines.any(|line| !line.trim().is_empty());
    state
}

/// Read what the branch line's bracket holds, for a branch with an upstream.
fn read_tracking(bracket: &str) -> Upstream {
    let (mut ahead, mut behind) = (0, 0);
    for part in bracket.split(',').map(str::trim) {
        if part == "gone" {
            return Upstream::Gone;
        }
        if let Some(count) = part.strip_prefix("ahead ") {
            ahead = count.parse().unwrap_or(0);
        } else if let Some(count) = part.strip_prefix("behind ") {
            behind = count.parse().unwrap_or(0);
        }
    }
    Upstream::Tracked { ahead, behind }
}

/// Ask `git` for the state of the repository at `path`. Blocks for the length
/// of one `git status`; a thread's job.
fn read(path: &Path) -> Result<GitState, Failure> {
    if !path.is_dir() {
        return Err(Failure::Said(format!(
            "{} is not a directory",
            path.display()
        )));
    }
    let output = Command::new("git")
        .args(["status", "--porcelain", "--branch"])
        .current_dir(path)
        // Nothing reads it, and it must not reach the terminal mirador is
        // drawing on.
        .stdin(Stdio::null())
        .output()
        .map_err(|_| Failure::Missing)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Failure::Said(crate::limits::tidy(&stderr)));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_status(&stdout))
}

/// The state as rows: the branch, the files and the remote, each with its own
/// mark and in a person's words. The branch's row carries the reading's age.
fn rows(state: &GitState, age: String) -> Vec<Row> {
    let row = |name: &str, (mark, state): (Mark, String), age| Row {
        mark,
        name: name.to_string(),
        state,
        age,
    };
    let branch = match &state.branch {
        Some(branch) => (Mark::Subject, branch.clone()),
        None => (Mark::Attention, "detached HEAD".to_string()),
    };
    let files = if state.dirty {
        (Mark::Attention, "uncommitted changes".to_string())
    } else {
        (Mark::Good, "clean".to_string())
    };
    let remote = match state.upstream {
        Upstream::None => (Mark::Unknown, "no upstream".to_string()),
        Upstream::Gone => (Mark::Attention, "upstream gone".to_string()),
        Upstream::Tracked { ahead, behind } => match (ahead, behind) {
            (0, 0) => (Mark::Good, "up to date".to_string()),
            (ahead, 0) => (Mark::Attention, format!("{ahead} ahead")),
            (0, behind) => (Mark::Attention, format!("{behind} behind")),
            _ => (Mark::Attention, format!("{ahead} ahead, {behind} behind")),
        },
    };
    vec![
        row("branch", branch, age),
        row("files", files, String::new()),
        row("remote", remote, String::new()),
    ]
}

/// The git panel.
#[derive(Debug)]
pub struct GitPanel {
    config: GitConfig,
    /// The repository to watch, with `~` expanded, or `None` when the config
    /// names none.
    repo: Option<PathBuf>,
    /// The latest reading, shared with the thread that takes it.
    shared: Arc<Mutex<Reading>>,
    /// Set when the reader asks for a reading now.
    refresh: Arc<AtomicBool>,
    /// Bumped by the thread each time it has an answer.
    generation: Arc<AtomicU64>,
    seen: u64,
    stop: Arc<AtomicBool>,
    /// The reading as of the last tick, which is what is drawn.
    shown: Reading,
    /// How old that reading is, in words, as of the last tick.
    age: String,
}

impl GitPanel {
    /// Start the reading thread and return immediately, unless the config names
    /// no repository — with none there is nothing to ask, and no thread is
    /// started for it.
    pub fn new(config: GitConfig) -> Self {
        let panel = Self::idle(config);
        if let Some(repo) = panel.repo.clone() {
            let shared = Arc::clone(&panel.shared);
            let refresh = Arc::clone(&panel.refresh);
            let generation = Arc::clone(&panel.generation);
            let stop = Arc::clone(&panel.stop);
            let interval = panel.interval();
            std::thread::Builder::new()
                .name("mirador-git".into())
                .spawn(move || {
                    loop {
                        let reading = read(&repo);
                        {
                            let mut slot = shared.lock().unwrap_or_else(PoisonError::into_inner);
                            match reading {
                                Ok(state) => {
                                    slot.state = Some((state, Timestamp::now()));
                                    slot.failure = None;
                                }
                                // The last state stays: old and marked old is
                                // more use than nothing.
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
                .expect("spawning a git thread");
        }
        panel
    }

    /// The panel with its repository and nothing asking it.
    fn idle(config: GitConfig) -> Self {
        let repo = config
            .path
            .as_ref()
            .map(|path| crate::prompt::expand_tilde(&path.to_string_lossy()));
        Self {
            config,
            repo,
            shared: Arc::default(),
            refresh: Arc::default(),
            generation: Arc::default(),
            seen: 0,
            stop: Arc::default(),
            shown: Reading::default(),
            age: String::new(),
        }
    }

    /// A repository in a worked-on state, with no thread or program behind it,
    /// for the sweep and the dump.
    #[cfg(test)]
    pub(crate) fn canned(config: GitConfig) -> Self {
        let mut panel = Self::idle(config);
        panel.shown = Reading {
            state: Some((
                GitState {
                    branch: Some("main".into()),
                    dirty: true,
                    upstream: Upstream::Tracked {
                        ahead: 2,
                        behind: 1,
                    },
                },
                Timestamp::now() - Duration::from_secs(20),
            )),
            failure: None,
        };
        panel.age = panel.age_at(Timestamp::now());
        panel
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(self.config.refresh_secs.max(MIN_REFRESH_SECS))
    }

    /// Take the newest reading.
    fn collect(&mut self) {
        let fresh = self
            .shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.shown = fresh;
    }

    /// How old the reading on screen is at `now`, or nothing without one.
    fn age_at(&self, now: Timestamp) -> String {
        self.shown
            .state
            .as_ref()
            .map_or_else(String::new, |(_, at)| {
                signal::ago(signal::elapsed(*at, now))
            })
    }

    /// The lines the panel draws, at `width`. A failed reading says why; a good
    /// one says the branch, the tree and the distance to the upstream.
    fn lines(&self, width: u16, theme: &Theme) -> Vec<Line<'static>> {
        let text = |body: String, style: Style| {
            Line::from(Span::styled(
                crate::grid::truncate(&body, usize::from(width)),
                style,
            ))
        };
        let muted = Style::default().fg(theme.muted);
        match (&self.shown.failure, &self.shown.state) {
            (Some(failure), _) => {
                vec![text(
                    format!("{} {}", Mark::Attention.symbol(), failure_text(failure)),
                    Style::default().fg(theme.warning),
                )]
            }
            (None, Some((state, _))) => signal::lines(&rows(state, self.age.clone()), width, theme),
            (None, None) if self.repo.is_none() => vec![
                text("No repository set.".to_string(), muted),
                text(
                    "Name one with [git] path in your config.".to_string(),
                    muted,
                ),
            ],
            (None, None) => vec![text("Reading…".to_string(), muted)],
        }
    }
}

/// What a [`Failure`] says to the reader.
fn failure_text(failure: &Failure) -> String {
    match failure {
        Failure::Missing => "git not found on your PATH".to_string(),
        Failure::Said(why) => why.clone(),
    }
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

    fn refresh_interval(&self) -> Duration {
        // The thread reads on its own interval; the panel only needs to notice
        // an answer, and a second is generous for that.
        Duration::from_secs(1)
    }

    fn tick(&mut self) -> bool {
        let generation = self.generation.load(Ordering::Acquire);
        let moved = generation != self.seen;
        if moved {
            self.seen = generation;
            self.collect();
        }
        let age = self.age_at(Timestamp::now());
        let aged = age != self.age;
        self.age = age;
        moved || aged
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let lines = self.lines(area.width, ctx.theme);
        frame.render_widget(Paragraph::new(lines), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::screen;

    /// What the panel says of a `git status`, from the bytes git prints to the
    /// marks and words on screen. Tested end to end because #369 was two halves
    /// that were each tested and did not meet.
    fn said(status: &str) -> [(Mark, String); 3] {
        let rows = rows(&parse_status(status), String::new());
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["branch", "files", "remote"]);
        let said: Vec<_> = rows.into_iter().map(|r| (r.mark, r.state)).collect();
        said.try_into().unwrap()
    }

    #[test]
    fn every_branch_line_git_prints_is_said_as_what_it_is() {
        use Mark::{Attention, Good, Subject, Unknown};
        for (line, branch, remote) in [
            // Level with its upstream: git prints no bracket at all.
            ("main...origin/main", "main", (Good, "up to date")),
            (
                "main...origin/main [ahead 4]",
                "main",
                (Attention, "4 ahead"),
            ),
            (
                "main...origin/main [behind 3]",
                "main",
                (Attention, "3 behind"),
            ),
            (
                "main...origin/main [ahead 2, behind 1]",
                "main",
                (Attention, "2 ahead, 1 behind"),
            ),
            (
                "main...origin/main [gone]",
                "main",
                (Attention, "upstream gone"),
            ),
            ("feature/x", "feature/x", (Unknown, "no upstream")),
            ("No commits yet on main", "main", (Unknown, "no upstream")),
            // A fresh clone of an empty repository.
            (
                "No commits yet on main...origin/main [gone]",
                "main",
                (Attention, "upstream gone"),
            ),
        ] {
            let [b, f, r] = said(&format!("## {line}\n"));
            assert_eq!(b, (Subject, branch.to_string()), "{line}");
            assert_eq!(f, (Good, "clean".to_string()), "{line}");
            assert_eq!(r, (remote.0, remote.1.to_string()), "{line}");
        }
    }

    #[test]
    fn a_detached_head_and_a_changed_file_are_said() {
        let [branch, files, remote] = said("## HEAD (no branch)\n M src/main.rs\n");
        assert_eq!(branch, (Mark::Attention, "detached HEAD".into()));
        assert_eq!(files, (Mark::Attention, "uncommitted changes".into()));
        assert_eq!(remote, (Mark::Unknown, "no upstream".into()));
    }

    /// With no repository named, the panel says what is missing rather than
    /// guessing one.
    #[test]
    fn a_panel_with_no_repository_says_what_is_missing() {
        let mut panel = GitPanel::idle(GitConfig::default());
        let rows = screen(&mut panel, 50, 6);
        assert_eq!(rows[0], "No repository set.");
        assert_eq!(rows[1], "Name one with [git] path in your config.");
    }

    /// The canned panel draws its state.
    #[test]
    fn the_canned_panel_draws_its_state() {
        let mut panel = GitPanel::canned(GitConfig::default());
        let rows = screen(&mut panel, 50, 6);
        assert_eq!(
            rows[..3],
            [
                "◆ branch  main                             20s ago",
                "▲ files   uncommitted changes",
                "▲ remote  2 ahead, 1 behind",
            ]
        );
    }

    /// A reading that failed says why, and keeps the last state for when the
    /// next one lands.
    #[test]
    fn a_failed_reading_says_why() {
        let mut panel = GitPanel::canned(GitConfig::default());
        panel.shown = Reading {
            state: None,
            failure: Some(Failure::Missing),
        };
        let rows = screen(&mut panel, 50, 6);
        assert_eq!(rows[0], "▲ git not found on your PATH");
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
