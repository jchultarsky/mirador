//! How close you are to the limits of the AI tools you pay for: who is asked,
//! how, and what their answers mean.
//!
//! **mirador signs in to nothing here either.** Each source is a program that
//! is already signed in — Claude Code, Codex, or one the config names — and it
//! is asked for the figures it would show you itself. mirador reads no token,
//! no cookie and no keychain, which is what lets the panel exist without a
//! credential store, and what keeps it clear of vendors' rules about other
//! programs handling their logins.
//!
//! What the two built-in sources rest on:
//!
//! - **Claude Code** answers `/usage` in print mode without a model turn, so
//!   it costs no tokens, and attaches the report as data. The type is
//!   documented as experimental
//!   (<https://code.claude.com/docs/en/agent-sdk/typescript>), so every field
//!   is optional here and a report that no longer reads says so. The status
//!   line's `rate_limits` is the steadier interface and was not used: it has
//!   no weekly limit for a single model, which can be the one you run out of,
//!   and it says nothing while no session is open.
//! - **Codex** answers `account/rateLimits/read` over `codex app-server`,
//!   which `OpenAI` documents (<https://developers.openai.com/codex/app-server>).
//!
//! Everything else is a command that prints one small JSON object; see
//! [`parse_command`]. The other vendors are left to it on purpose: when this
//! was written Cursor offered individuals nothing to ask, and apps polling
//! Antigravity's command were reported as unsupported on personal plans.
//!
//! Only limits are read. Claude's report also names local projects and
//! skills, and none of that is kept.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

/// How long a source may take to answer before it is stopped. Claude Code
/// answers in about a second; this allows for a cold start on a slow network.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The most a source may print. Claude's whole answer is about 15 kB.
const MAX_OUTPUT: u64 = 1024 * 1024;

/// How long a source that has answered gets to leave by itself.
const GRACE: Duration = Duration::from_secs(1);

/// The most limits kept from one source, and characters kept of any text.
const MAX_LIMITS: usize = 32;
const MAX_TEXT: usize = 120;

const HOUR: u32 = 60;
const DAY: u32 = 24 * HOUR;
const WEEK: u32 = 7 * DAY;

/// One limit, as its source reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limit {
    pub name: String,
    /// Whole percent used; `None` when the source did not say. Can pass 100.
    pub used: Option<u16>,
    pub resets_at: Option<Timestamp>,
    /// How long the window is, which is what "time gone" is measured against.
    pub window_minutes: Option<u32>,
}

impl Limit {
    /// Whether the window this figure belongs to has ended since it was read,
    /// so the figure describes nothing any more.
    pub fn has_reset(&self, now: Timestamp) -> bool {
        self.resets_at.is_some_and(|at| at <= now)
    }

    /// How much of the window has passed, in whole percent. Set beside the
    /// percent used, it answers "will this last": 81% used with 89% gone is
    /// under pace.
    ///
    /// `None` when the source gave too little to work it out, and when the
    /// reset is further off than the window is long, since the two then
    /// cannot both be right.
    pub fn time_gone(&self, now: Timestamp) -> Option<u16> {
        let window = i64::from(self.window_minutes?) * 60;
        let left = self.resets_at?.as_second() - now.as_second();
        if window == 0 || left <= 0 || left > window {
            return None;
        }
        u16::try_from((window - left) * 100 / window).ok()
    }
}

/// Why a source gave no limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The program is not installed, or not on the `PATH`.
    Missing,
    /// The panel is going away, and nobody is waiting for the answer.
    Stopped,
    /// Something to tell the reader, saying what to do where that is known.
    Said(String),
}

impl Failure {
    fn said(text: impl AsRef<str>) -> Self {
        Self::Said(tidy(text.as_ref()))
    }
}

/// Somewhere limits come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Claude { program: String },
    Codex { program: String },
    Command { name: String, command: Vec<String> },
}

impl Source {
    /// The built-in sources' ids, as `[limits].sources` names them.
    pub const NAMES: [&'static str; 2] = ["claude", "codex"];

    pub fn name(&self) -> &str {
        match self {
            Self::Claude { .. } => "Claude",
            Self::Codex { .. } => "Codex",
            Self::Command { name, .. } => name,
        }
    }

    /// Ask for the limits. Blocks for up to [`TIMEOUT`]; a thread's job.
    pub fn read(&self, stop: &AtomicBool) -> Result<Vec<Limit>, Failure> {
        match self {
            Self::Claude { program } => read_claude(program, stop),
            Self::Codex { program } => read_codex(program, stop),
            Self::Command { command, .. } => read_command(command, stop),
        }
    }
}

// ---------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------

/// `--safe-mode` keeps hooks, plugins and MCP servers from starting for a
/// question that needs none of them, and `--no-session-persistence` keeps the
/// question out of the list of sessions to resume.
const CLAUDE_ARGS: &[&str] = &[
    "-p",
    "/usage",
    "--output-format",
    "stream-json",
    "--verbose",
    "--safe-mode",
    "--no-session-persistence",
];

fn read_claude(program: &str, stop: &AtomicBool) -> Result<Vec<Limit>, Failure> {
    let mut process = Process::start(program, CLAUDE_ARGS, true, stop)?;
    drop(process.stdin.take());
    while let Some(line) = process.line()? {
        if let Some(answer) = parse_claude(&line) {
            return answer;
        }
    }
    Err(Failure::said(
        "No plan limits. This needs a Claude subscription and an up-to-date Claude Code",
    ))
}

#[derive(Deserialize)]
struct ClaudeReport {
    rate_limits: Option<ClaudeLimits>,
}

#[derive(Deserialize)]
struct ClaudeLimits {
    limits: Option<Vec<ClaudeRow>>,
}

#[derive(Deserialize)]
struct ClaudeRow {
    kind: String,
    #[serde(default)]
    group: String,
    percent: Option<f64>,
    resets_at: Option<String>,
    scope: Option<ClaudeScope>,
}

#[derive(Deserialize)]
struct ClaudeScope {
    model: Option<ClaudeName>,
    surface: Option<ClaudeName>,
}

#[derive(Deserialize)]
struct ClaudeName {
    display_name: String,
}

/// The limits in one line of Claude Code's output, or `None` for a line that
/// is not the report.
fn parse_claude(line: &str) -> Option<Result<Vec<Limit>, Failure>> {
    let mut message: Value = serde_json::from_str(line).ok()?;
    let report = message.get_mut("usage_report")?.take();
    let Ok(report) = serde_json::from_value::<ClaudeReport>(report) else {
        return Some(Err(Failure::said(
            "Claude Code's report has changed; look for a newer mirador",
        )));
    };
    let Some(rows) = report.rate_limits.and_then(|limits| limits.limits) else {
        return Some(Err(Failure::said(
            "Claude Code could not get your limits just now",
        )));
    };
    Some(Ok(rows
        .into_iter()
        .take(MAX_LIMITS)
        .map(|row| {
            let window_minutes = match (row.kind.as_str(), row.group.as_str()) {
                ("session", _) => Some(5 * HOUR),
                (_, "weekly") => Some(WEEK),
                _ => None,
            };
            let base =
                window_minutes.map_or_else(|| tidy(&row.kind.replace('_', " ")), window_name);
            let scope = row.scope.and_then(|scope| scope.model.or(scope.surface));
            Limit {
                name: scope.map_or_else(
                    || base.clone(),
                    |scope| tidy(&format!("{base}, {}", scope.display_name)),
                ),
                used: row.percent.and_then(whole_percent),
                resets_at: row.resets_at.and_then(|at| at.parse().ok()),
                window_minutes,
            }
        })
        .collect()))
}

// ---------------------------------------------------------------------------
// Codex
// ---------------------------------------------------------------------------

/// The Codex that the `ChatGPT` app for macOS carries, which it does not put
/// on the `PATH`. `OpenAI` does not document the location; if it moves, Codex
/// is missing again and nothing worse.
const CODEX_IN_CHATGPT: &str = "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex";

/// The programs to try for Codex, in order. A program the config names is the
/// only one tried.
fn codex_programs(program: &str) -> Vec<&str> {
    if program == "codex" && cfg!(target_os = "macos") {
        vec![program, CODEX_IN_CHATGPT]
    } else {
        vec![program]
    }
}

/// Start the first of these that is installed.
fn start_codex<'a>(programs: &[&str], stop: &'a AtomicBool) -> Result<Process<'a>, Failure> {
    for program in programs {
        match Process::start(program, &["app-server"], true, stop) {
            Err(Failure::Missing) => {}
            started => return started,
        }
    }
    Err(Failure::Missing)
}

fn read_codex(program: &str, stop: &AtomicBool) -> Result<Vec<Limit>, Failure> {
    let mut process = start_codex(&codex_programs(program), stop)?;
    process.send(&serde_json::json!({
        "method": "initialize",
        "id": 0,
        "params": {"clientInfo": {
            "name": "mirador",
            "title": "mirador",
            "version": env!("CARGO_PKG_VERSION"),
        }},
    }))?;
    codex_answer(&mut process, 0)?;
    process.send(&serde_json::json!({"method": "initialized", "params": {}}))?;
    process.send(&serde_json::json!({"method": "account/rateLimits/read", "id": 1}))?;
    let answer = codex_answer(&mut process, 1)?;
    parse_codex(&answer)
}

/// The result of request `id`, past any notifications sent before it.
fn codex_answer(process: &mut Process<'_>, id: i64) -> Result<Value, Failure> {
    while let Some(line) = process.line()? {
        let Ok(mut message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // A request from the server has an id of its own, and a method.
        if message.get("id").and_then(Value::as_i64) != Some(id) || message.get("method").is_some()
        {
            continue;
        }
        if let Some(error) = message.get("error") {
            let said = error.get("message").and_then(Value::as_str);
            return Err(Failure::said(said.unwrap_or("Codex refused the question")));
        }
        return Ok(message["result"].take());
    }
    Err(Failure::said(
        "Codex did not answer. This needs an up-to-date Codex",
    ))
}

/// The limits in Codex's answer: every bucket it lists, or the single one an
/// older server sends.
fn parse_codex(answer: &Value) -> Result<Vec<Limit>, Failure> {
    let mut buckets: Vec<(&str, &Value)> =
        match answer.get("rateLimitsByLimitId").and_then(Value::as_object) {
            Some(by_id) if !by_id.is_empty() => by_id
                .iter()
                .map(|(id, bucket)| (id.as_str(), bucket))
                .collect(),
            _ => match answer.get("rateLimits") {
                Some(bucket) if bucket.is_object() => vec![("codex", bucket)],
                _ => {
                    return Err(Failure::said(
                        "No limits. This needs Codex signed in with a ChatGPT plan",
                    ));
                }
            },
        };
    // The plan's own limits before any for a single model or feature.
    buckets.sort_by_key(|(id, _)| (*id != "codex", *id));

    let mut limits = Vec::new();
    for (id, bucket) in buckets {
        for window in ["primary", "secondary"] {
            let window = &bucket[window];
            if !window.is_object() {
                continue;
            }
            let window_minutes = window["windowDurationMins"]
                .as_u64()
                .and_then(|minutes| u32::try_from(minutes).ok())
                .filter(|minutes| *minutes > 0);
            let base = window_minutes.map_or_else(|| "Limit".to_string(), window_name);
            limits.push(Limit {
                name: if id == "codex" {
                    base
                } else {
                    let label = bucket["limitName"].as_str().unwrap_or(id);
                    tidy(&format!("{base}, {label}"))
                },
                used: window["usedPercent"].as_f64().and_then(whole_percent),
                resets_at: window["resetsAt"]
                    .as_i64()
                    .and_then(|at| Timestamp::from_second(at).ok()),
                window_minutes,
            });
        }
    }
    limits.truncate(MAX_LIMITS);
    Ok(limits)
}

// ---------------------------------------------------------------------------
// A command the config names
// ---------------------------------------------------------------------------

fn read_command(command: &[String], stop: &AtomicBool) -> Result<Vec<Limit>, Failure> {
    let Some((program, args)) = command.split_first() else {
        return Err(Failure::said("No command set"));
    };
    let mut process = Process::start(program, args, false, stop)?;
    drop(process.stdin.take());
    let mut output = String::new();
    while let Some(line) = process.line()? {
        output.push_str(&line);
        output.push('\n');
    }
    match parse_command(&output) {
        // What the command says about itself beats its exit status.
        Err(CommandFault::Said(said)) => Err(Failure::said(said)),
        _ if process.failed() => Err(Failure::said(format!("`{program}` failed"))),
        Err(CommandFault::Unreadable(why)) => Err(Failure::said(why)),
        Ok(limits) => Ok(limits),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CommandFault {
    /// The command reported an error of its own.
    Said(String),
    /// Its output is not the format.
    Unreadable(String),
}

#[derive(Deserialize)]
struct CommandReport {
    #[serde(default)]
    limits: Vec<CommandLimit>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct CommandLimit {
    name: String,
    used_percent: Option<f64>,
    resets_at: Option<Value>,
    window_minutes: Option<u32>,
}

/// The limits in what a command printed: one JSON object.
///
/// ```json
/// {"limits": [
///   {"name": "Week", "used_percent": 42.5,
///    "resets_at": "2026-12-24T16:00:00Z", "window_minutes": 10080}
/// ]}
/// ```
///
/// Only `name` is required. `resets_at` is an RFC 3339 time or Unix seconds.
/// `{"error": "…"}` shows a message instead. Keys mirador does not know are
/// ignored, so a script can be written for a newer version than the reader's.
fn parse_command(output: &str) -> Result<Vec<Limit>, CommandFault> {
    if output.trim().is_empty() {
        return Err(CommandFault::Unreadable(
            "The command printed nothing".into(),
        ));
    }
    let report: CommandReport = serde_json::from_str(output)
        .map_err(|e| CommandFault::Unreadable(format!("Output not understood: {e}")))?;
    if let Some(error) = report.error {
        return Err(CommandFault::Said(error));
    }
    report
        .limits
        .into_iter()
        .take(MAX_LIMITS)
        .map(|limit| {
            let resets_at = match limit.resets_at {
                None | Some(Value::Null) => None,
                Some(at) => Some(command_time(&at).ok_or_else(|| {
                    CommandFault::Unreadable(format!("resets_at is not a time: {at}"))
                })?),
            };
            Ok(Limit {
                name: tidy(&limit.name),
                used: limit.used_percent.and_then(whole_percent),
                resets_at,
                window_minutes: limit.window_minutes.filter(|minutes| *minutes > 0),
            })
        })
        .collect()
}

fn command_time(at: &Value) -> Option<Timestamp> {
    match at {
        Value::Number(seconds) => Timestamp::from_second(seconds.as_i64()?).ok(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

/// A percentage in whole figures. 99.6 is 99, because 100 says you have run
/// out and you have not.
fn whole_percent(percent: f64) -> Option<u16> {
    if !percent.is_finite() || percent < 0.0 {
        return None;
    }
    let whole = percent.round().min(999.0) as u16;
    Some(if percent < 100.0 {
        whole.min(99)
    } else {
        whole
    })
}

/// What to call a window of this length.
fn window_name(minutes: u32) -> String {
    let count = |n: u32, unit: &str| {
        if n == 1 {
            format!("1 {unit}")
        } else {
            format!("{n} {unit}s")
        }
    };
    if minutes == WEEK {
        "Week".to_string()
    } else if minutes.is_multiple_of(DAY) {
        count(minutes / DAY, "day")
    } else if minutes.is_multiple_of(HOUR) {
        count(minutes / HOUR, "hour")
    } else {
        count(minutes, "minute")
    }
}

/// Text somebody else wrote, made safe to hold and draw: one line, no control
/// characters, and no longer than anything here has a use for.
pub(crate) fn tidy(text: &str) -> String {
    let words: Vec<&str> = crate::feed::clip(text, MAX_TEXT * 4)
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    crate::feed::clip(&words.join(" "), MAX_TEXT).to_string()
}

/// A child process being asked a question: bounded in time and in output, and
/// gone when this is dropped.
pub(crate) struct Process<'a> {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Vec<u8>>,
    deadline: Instant,
    stop: &'a AtomicBool,
}

impl<'a> Process<'a> {
    /// Start `program`, directly rather than through a shell. `elsewhere` runs
    /// it in the temporary directory, so a built-in source does not pick up
    /// the project settings of wherever mirador was started; a command from
    /// the config stays put, since it may be a relative path.
    pub(crate) fn start<S: AsRef<std::ffi::OsStr>>(
        program: &str,
        args: &[S],
        elsewhere: bool,
        stop: &'a AtomicBool,
    ) -> Result<Self, Failure> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Discarded: it is drawn nowhere, and must not reach the terminal
            // mirador is drawing on.
            .stderr(Stdio::null());
        if elsewhere {
            command.current_dir(std::env::temp_dir());
        }
        let mut child = command.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Failure::Missing
            } else {
                Failure::said(format!("`{program}` did not start: {e}"))
            }
        })?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        // Bounded, so a child that floods waits rather than filling memory.
        let (sender, lines) = sync_channel(64);
        std::thread::spawn(move || {
            let Some(stdout) = stdout else { return };
            let mut reader = BufReader::new(stdout.take(MAX_OUTPUT));
            loop {
                let mut line = Vec::new();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {
                        if sender.send(line).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            deadline: Instant::now() + TIMEOUT,
            stop,
        })
    }

    /// Write one JSON message and a newline.
    fn send(&mut self, message: &Value) -> Result<(), Failure> {
        let gone = || Failure::said("It stopped before it could be asked");
        let stdin = self.stdin.as_mut().ok_or_else(gone)?;
        writeln!(stdin, "{message}").map_err(|_| gone())
    }

    /// The next line of output, or `None` once there is no more.
    pub(crate) fn line(&mut self) -> Result<Option<String>, Failure> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(Failure::Stopped);
            }
            if Instant::now() >= self.deadline {
                return Err(Failure::said("No answer in 30 seconds"));
            }
            match self.lines.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => return Ok(Some(String::from_utf8_lossy(&line).into_owned())),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }

    /// Wait out the grace period for the child to leave, and say whether it
    /// left unhappily.
    fn failed(&mut self) -> bool {
        let until = Instant::now() + GRACE;
        while Instant::now() < until {
            match self.child.try_wait() {
                Ok(Some(status)) => return !status.success(),
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return false,
            }
        }
        false
    }
}

impl Drop for Process<'_> {
    /// Closing its input is how `codex app-server` is told to leave, and it
    /// reaches a child behind a wrapper script, which a kill does not. The
    /// kill is for anything still here after that.
    fn drop(&mut self) {
        drop(self.stdin.take());
        self.failed();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// The report as Claude Code 2.1.353 sent it on 2026-12-23, cut to the
    /// fields around the limits.
    const CLAUDE: &str = r#"{"type":"assistant","usage_report":{"session":{"total_cost_usd":0},
        "rate_limits":{"limits":[
        {"kind":"session","group":"session","percent":4,"resets_at":"2026-12-24T01:00:00+00:00","scope":null,"severity":"normal","is_active":false},
        {"kind":"weekly_all","group":"weekly","percent":52,"resets_at":"2026-12-24T16:00:00+00:00","scope":null,"severity":"normal","is_active":false},
        {"kind":"weekly_scoped","group":"weekly","percent":81,"resets_at":"2026-12-24T16:00:00+00:00","scope":{"model":{"display_name":"Fable"},"surface":null},"severity":"warning","is_active":true}],
        "extra_usage":{"is_enabled":false}}}}"#;

    #[test]
    fn claudes_report_reads_as_the_limits_it_shows() {
        let limits = parse_claude(CLAUDE).expect("the report").expect("limits");
        let seen: Vec<_> = limits
            .iter()
            .map(|l| (l.name.as_str(), l.used, l.window_minutes))
            .collect();
        assert_eq!(
            seen,
            [
                ("5 hours", Some(4), Some(300)),
                ("Week", Some(52), Some(10_080)),
                ("Week, Fable", Some(81), Some(10_080)),
            ]
        );
        assert_eq!(limits[0].resets_at, Some(at("2026-12-24T01:00:00Z")));
    }

    /// The type is marked experimental, so a kind nobody has seen is shown
    /// under its own name rather than dropped, and a missing figure is
    /// unknown rather than zero.
    #[test]
    fn a_claude_limit_of_an_unknown_kind_is_still_shown() {
        let line = r#"{"usage_report":{"rate_limits":{"limits":[{"kind":"monthly_team"}]}}}"#;
        let limits = parse_claude(line).unwrap().unwrap();
        assert_eq!(limits[0].name, "monthly team");
        assert_eq!(limits[0].used, None);
        assert_eq!(limits[0].window_minutes, None);
    }

    #[test]
    fn claude_without_limits_says_so_rather_than_showing_none() {
        assert!(parse_claude(r#"{"type":"system"}"#).is_none());
        assert!(parse_claude("not json").is_none());
        for line in [
            r#"{"usage_report":{"rate_limits":null}}"#,
            r#"{"usage_report":{"rate_limits":{"limits":null}}}"#,
            r#"{"usage_report":{"rate_limits":{"limits":"later"}}}"#,
        ] {
            assert!(
                matches!(parse_claude(line), Some(Err(Failure::Said(_)))),
                "{line}"
            );
        }
        // An empty list is an answer: the account has no meters.
        let none = r#"{"usage_report":{"rate_limits":{"limits":[]}}}"#;
        assert_eq!(parse_claude(none), Some(Ok(Vec::new())));
    }

    /// Somebody who named a program did not ask for another one.
    #[test]
    fn a_codex_the_config_names_is_the_only_one_tried() {
        assert_eq!(codex_programs("/opt/codex"), ["/opt/codex"]);
        let default = codex_programs("codex");
        assert_eq!(default[0], "codex", "the PATH comes first");
        assert_eq!(default.len() == 2, cfg!(target_os = "macos"));
    }

    /// The example in `OpenAI`'s own documentation, with the plan's bucket
    /// listed after another to prove it is put first.
    #[test]
    fn codexs_documented_answer_reads_as_its_limits() {
        let answer = serde_json::json!({
            "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 1}},
            "rateLimitsByLimitId": {
                "a_model": {
                    "limitName": null,
                    "primary": {"usedPercent": 42, "windowDurationMins": 60, "resetsAt": 1_730_950_800},
                    "secondary": null
                },
                "codex": {
                    "primary": {"usedPercent": 25, "windowDurationMins": 300, "resetsAt": 1_730_947_200},
                    "secondary": {"usedPercent": 99.7, "windowDurationMins": 10080, "resetsAt": null}
                }
            }
        });
        let limits = parse_codex(&answer).unwrap();
        let seen: Vec<_> = limits.iter().map(|l| (l.name.as_str(), l.used)).collect();
        assert_eq!(
            seen,
            [
                ("5 hours", Some(25)),
                ("Week", Some(99)),
                ("1 hour, a_model", Some(42)),
            ]
        );
        assert_eq!(limits[0].resets_at.unwrap().as_second(), 1_730_947_200);
        assert_eq!(limits[1].resets_at, None);
    }

    #[test]
    fn codex_reads_the_single_bucket_an_older_server_sends() {
        let answer = serde_json::json!({
            "rateLimits": {"primary": {"usedPercent": 25, "windowDurationMins": 15}}
        });
        assert_eq!(parse_codex(&answer).unwrap()[0].name, "15 minutes");
        assert!(parse_codex(&serde_json::json!({})).is_err());
        assert!(parse_codex(&Value::Null).is_err());
    }

    #[test]
    fn a_command_can_give_as_little_as_a_name() {
        let limits = parse_command(
            r#"{"limits": [
                {"name": "Month", "used_percent": 12.4, "resets_at": 1730947200, "window_minutes": 43200},
                {"name": "Week", "resets_at": "2026-12-24T16:00:00Z", "from_the_future": true},
                {"name": "Bare"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(limits[0].used, Some(12));
        assert_eq!(limits[0].resets_at.unwrap().as_second(), 1_730_947_200);
        assert_eq!(limits[1].resets_at, Some(at("2026-12-24T16:00:00Z")));
        assert_eq!(limits[2].used, None);
    }

    #[test]
    fn a_command_that_gets_the_format_wrong_is_told_what_is_wrong() {
        let unreadable = |output: &str| match parse_command(output) {
            Err(CommandFault::Unreadable(why)) => why,
            other => panic!("{output}: {other:?}"),
        };
        assert!(unreadable("").contains("nothing"));
        assert!(unreadable("[1").contains("not understood"));
        assert!(unreadable(r#"{"limits":[{"used_percent":1}]}"#).contains("name"));
        assert!(
            unreadable(r#"{"limits":[{"name":"a","resets_at":"soon"}]}"#).contains("soon"),
            "the value that is wrong is quoted"
        );
        assert_eq!(
            parse_command(r#"{"error":"signed out"}"#),
            Err(CommandFault::Said("signed out".into()))
        );
    }

    /// 100% means you have run out, so nothing short of it may round up to it.
    #[test]
    fn only_a_spent_limit_reads_as_a_hundred_percent() {
        assert_eq!(whole_percent(99.9), Some(99));
        assert_eq!(whole_percent(100.0), Some(100));
        assert_eq!(whole_percent(104.6), Some(105));
        assert_eq!(whole_percent(0.4), Some(0));
        assert_eq!(whole_percent(-1.0), None);
        assert_eq!(whole_percent(f64::NAN), None);
        assert_eq!(whole_percent(1e300), Some(999));
    }

    #[test]
    fn time_gone_is_measured_from_the_start_of_the_window() {
        let limit = |resets: &str, window| Limit {
            name: "x".into(),
            used: None,
            resets_at: Some(at(resets)),
            window_minutes: window,
        };
        let now = at("2026-12-24T00:00:00Z");
        assert_eq!(
            limit("2026-12-24T01:00:00Z", Some(300)).time_gone(now),
            Some(80)
        );
        assert_eq!(
            limit("2026-12-31T00:00:00Z", Some(WEEK)).time_gone(now),
            Some(0)
        );
        // A reset further off than the window is long, one that has passed,
        // and a window nobody gave: none of them can be worked out.
        assert_eq!(
            limit("2026-12-24T06:00:00Z", Some(300)).time_gone(now),
            None
        );
        assert_eq!(
            limit("2026-12-23T23:00:00Z", Some(300)).time_gone(now),
            None
        );
        assert_eq!(limit("2026-12-24T01:00:00Z", None).time_gone(now), None);
    }

    #[test]
    fn text_from_a_source_is_one_bounded_line() {
        assert_eq!(tidy(" a\n\tb\u{1b}[31mc "), "a b [31mc");
        assert_eq!(tidy(&"日".repeat(5_000)).chars().count(), MAX_TEXT);
    }

    #[test]
    fn a_program_that_is_not_there_is_missing_rather_than_broken() {
        let stop = AtomicBool::new(false);
        let source = Source::Claude {
            program: "mirador-no-such-program".into(),
        };
        assert_eq!(source.read(&stop), Err(Failure::Missing));
    }

    /// The process half, against scripts standing in for the real programs.
    /// Unix only, for want of a shell script Windows would run.
    #[cfg(unix)]
    mod processes {
        use super::*;
        use crate::store::testing::TempDir;

        fn sh(script: &str) -> Source {
            Source::Command {
                name: "test".into(),
                command: vec!["/bin/sh".into(), "-c".into(), script.into()],
            }
        }

        /// An executable script, for a source that is given only a program.
        fn script(dir: &TempDir, body: &str) -> String {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join("program");
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path.to_string_lossy().into_owned()
        }

        #[test]
        fn a_command_is_run_and_read() {
            let stop = AtomicBool::new(false);
            let good = sh(r#"echo '{"limits":[{"name":"Week",'; echo '"used_percent":7}]}'"#);
            assert_eq!(good.read(&stop).unwrap()[0].used, Some(7));

            let said = sh(r#"echo '{"error":"signed out"}'; exit 3"#);
            assert_eq!(
                said.read(&stop),
                Err(Failure::Said("signed out".into())),
                "its own words beat its exit status"
            );
            let failed = sh("exit 3");
            assert_eq!(
                failed.read(&stop),
                Err(Failure::Said("`/bin/sh` failed".into()))
            );
        }

        /// The handshake, held to its order: the script answers each message
        /// only after reading the one before it, and refuses a wrong one.
        #[test]
        fn codex_is_asked_in_the_order_its_protocol_wants() {
            let dir = TempDir::new("codex");
            let program = script(
                &dir,
                r#"[ "$1" = app-server ] || exit 1
read -r a; case "$a" in *'"initialize"'*) ;; *) exit 1;; esac
echo '{"id":0,"result":{}}'
read -r b; case "$b" in *'"initialized"'*) ;; *) exit 1;; esac
read -r c; case "$c" in *'account/rateLimits/read'*) ;; *) exit 1;; esac
echo '{"method":"account/updated","params":{}}'
echo '{"id":1,"result":{"rateLimits":{"primary":{"usedPercent":25,"windowDurationMins":300}}}}'
read -r rest"#,
            );
            let stop = AtomicBool::new(false);
            let limits = Source::Codex { program }.read(&stop).unwrap();
            assert_eq!(limits[0].used, Some(25));
        }

        #[test]
        fn codex_is_looked_for_in_each_place_until_one_has_it() {
            let dir = TempDir::new("codex-second");
            let second = script(&dir, "echo second");
            let stop = AtomicBool::new(false);
            let missing = "/nonexistent/mirador/codex";
            let mut process = start_codex(&[missing, &second], &stop).ok().unwrap();
            assert_eq!(process.line().unwrap().as_deref(), Some("second\n"));
            assert_eq!(
                start_codex(&[missing, missing], &stop).err(),
                Some(Failure::Missing)
            );
        }

        #[test]
        fn codex_saying_no_is_passed_on() {
            let dir = TempDir::new("codex-no");
            let program = script(
                &dir,
                "read -r a\necho '{\"id\":0,\"error\":{\"code\":1,\"message\":\"please sign in\"}}'",
            );
            let stop = AtomicBool::new(false);
            assert_eq!(
                Source::Codex { program }.read(&stop),
                Err(Failure::Said("please sign in".into()))
            );
        }

        /// Quitting must not wait for a program that is not answering, nor
        /// leave it running.
        #[test]
        fn a_stopped_source_is_abandoned_at_once() {
            let stop = AtomicBool::new(true);
            let started = Instant::now();
            assert_eq!(sh("exec sleep 60").read(&stop), Err(Failure::Stopped));
            assert!(started.elapsed() < Duration::from_secs(10));
        }

        /// A program that never stops printing is cut off, not collected.
        #[test]
        fn a_flood_is_bounded() {
            let stop = AtomicBool::new(false);
            assert!(matches!(
                sh("exec yes '{\"limits\":'").read(&stop),
                Err(Failure::Said(_))
            ));
        }
    }
}
