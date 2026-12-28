//! The repository at a glance: which branch, whether the tree is dirty, and
//! how far it is from its upstream.
//!
//! A *mirador* is a lookout, and one of the quietest questions a lookout asks
//! is "is anything left unattended?" — here, answered of a repository. The
//! panel runs `git status` on a thread of its own and shows the answer as
//! plainly as it can: the branch, whether there are uncommitted changes, and
//! the commits ahead of or behind the upstream. Nothing here is a countdown or
//! a ticker; the panel changes when the repository changes, or when a reading
//! fails.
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

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::config::GitConfig;
use crate::panel::{Panel, RenderContext};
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
    /// Commits ahead of the upstream, when it has one and git counted them.
    ahead: Option<u32>,
    /// Commits behind the upstream, when it has one and git counted them.
    behind: Option<u32>,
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
    state: Option<GitState>,
    failure: Option<Failure>,
}

/// Parse the output of `git status --porcelain --branch`.
///
/// The first line is the branch line — `## <branch>...<upstream> [ahead N,
/// behind M]` — and every line after it is a changed file, so the tree is dirty
/// when any follow. The branch line has forms for a detached HEAD and a repo
/// with no commits yet; each is read as what it is rather than guessed at.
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
    state.branch = if let Some(local) = track.strip_prefix("No commits yet on ") {
        Some(local.to_string())
    } else if track.starts_with("HEAD (") {
        None
    } else {
        Some(track.split("...").next().unwrap_or(track).to_string())
    };
    if let Some(bracket) = bracket {
        for part in bracket.split(',') {
            let part = part.trim();
            if let Some(count) = part.strip_prefix("ahead") {
                state.ahead = count.trim().parse().ok();
            } else if let Some(count) = part.strip_prefix("behind") {
                state.behind = count.trim().parse().ok();
            }
        }
    }
    state.dirty = lines.any(|line| !line.trim().is_empty());
    state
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

/// The branch as a label: its name, or that the HEAD is detached.
fn branch_label(state: &GitState) -> String {
    state
        .branch
        .clone()
        .unwrap_or_else(|| "detached HEAD".to_string())
}

/// Whether the tree is clean or has work in it, in a person's words.
fn worktree_label(state: &GitState) -> &'static str {
    if state.dirty {
        "uncommitted changes"
    } else {
        "clean"
    }
}

/// The distance to the upstream, or that there is none. `0 ahead, 0 behind`
/// is said as "up to date", which is what it is.
fn tracking_label(state: &GitState) -> String {
    match (state.ahead, state.behind) {
        (None, None) => "no upstream".to_string(),
        (ahead, behind) => {
            let mut parts = Vec::new();
            if let Some(count) = ahead.filter(|&count| count > 0) {
                parts.push(format!("{count} ahead"));
            }
            if let Some(count) = behind.filter(|&count| count > 0) {
                parts.push(format!("{count} behind"));
            }
            if parts.is_empty() {
                "up to date".to_string()
            } else {
                parts.join(", ")
            }
        }
    }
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
                                    slot.state = Some(state);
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
        }
    }

    /// A repository in a worked-on state, with no thread or program behind it,
    /// for the sweep and the dump.
    #[cfg(test)]
    pub(crate) fn canned(config: GitConfig) -> Self {
        let mut panel = Self::idle(config);
        panel.shown = Reading {
            state: Some(GitState {
                branch: Some("main".into()),
                dirty: true,
                ahead: Some(2),
                behind: Some(1),
            }),
            failure: None,
        };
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
                    failure_text(failure),
                    Style::default().fg(theme.warning),
                )]
            }
            (None, Some(state)) => vec![
                text(branch_label(state), Style::default().fg(theme.text)),
                text(worktree_label(state).to_string(), muted),
                text(tracking_label(state), muted),
            ],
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
        if generation == self.seen {
            return false;
        }
        self.seen = generation;
        self.collect();
        true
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

    /// The parser reads the shapes `git status --porcelain --branch` prints.
    #[test]
    fn the_branch_line_is_read_into_a_state() {
        let state = parse_status("## main...origin/main [ahead 2, behind 1]\n");
        assert_eq!(state.branch.as_deref(), Some("main"));
        assert_eq!(state.ahead, Some(2));
        assert_eq!(state.behind, Some(1));
        assert!(!state.dirty, "no files followed, so the tree is clean");

        let state = parse_status("## feature/x\n M src/main.rs\n");
        assert_eq!(state.branch.as_deref(), Some("feature/x"));
        assert!(state.dirty, "a file followed, so the tree is dirty");
        assert_eq!(state.ahead, None, "no upstream was named");

        let state = parse_status("## HEAD (no branch)\n");
        assert_eq!(state.branch, None, "a detached HEAD has no branch");

        let state = parse_status("## No commits yet on main\n");
        assert_eq!(state.branch.as_deref(), Some("main"));

        let state = parse_status("## main...origin/main\n");
        assert_eq!(state.branch.as_deref(), Some("main"));
        assert_eq!(state.ahead, None);
        assert_eq!(state.behind, None);
    }

    /// The labels say the state the way a person does.
    #[test]
    fn the_labels_say_the_state_the_way_someone_says_them() {
        let state =
            |branch: Option<&str>, dirty: bool, ahead: Option<u32>, behind: Option<u32>| GitState {
                branch: branch.map(str::to_string),
                dirty,
                ahead,
                behind,
            };
        assert_eq!(
            branch_label(&state(Some("main"), false, None, None)),
            "main"
        );
        assert_eq!(
            branch_label(&state(None, false, None, None)),
            "detached HEAD"
        );
        assert_eq!(
            worktree_label(&state(Some("main"), true, None, None)),
            "uncommitted changes"
        );
        assert_eq!(
            worktree_label(&state(Some("main"), false, None, None)),
            "clean"
        );
        assert_eq!(
            tracking_label(&state(Some("main"), false, Some(2), Some(1))),
            "2 ahead, 1 behind"
        );
        assert_eq!(
            tracking_label(&state(Some("main"), false, Some(0), Some(3))),
            "3 behind"
        );
        assert_eq!(
            tracking_label(&state(Some("main"), false, Some(4), Some(0))),
            "4 ahead"
        );
        assert_eq!(
            tracking_label(&state(Some("main"), false, Some(0), Some(0))),
            "up to date"
        );
        assert_eq!(
            tracking_label(&state(Some("main"), false, None, None)),
            "no upstream"
        );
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
        assert_eq!(rows[0], "main");
        assert_eq!(rows[1], "uncommitted changes");
        assert_eq!(rows[2], "2 ahead, 1 behind");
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
        assert_eq!(rows[0], "git not found on your PATH");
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
