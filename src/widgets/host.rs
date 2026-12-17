//! The machine mirador is running on: its name, its system, its hardware and
//! how long it has been up, with the system's mark drawn beside them.
//!
//! Asked for by name, as the battery and the temperature were: what neofetch
//! and its descendants print, as a panel. It answers none of the four
//! questions the dashboard exists for, and the one it does answer, "which
//! machine is this?", matters to anyone with mirador open on several over
//! `ssh`. So it is the fourth widget left out of the default layout.
//!
//! **What it leaves out is most of the design.** Nothing live that another
//! panel already shows: no load, no memory in use, no free disk. No package
//! count, desktop or GPU, each of which is a code path per platform or a
//! process to spawn. No shell or terminal, which under tmux is a guess. And
//! no address, because these are the panels people post screenshots of.
//!
//! Everything here comes from `sysinfo`, which the cpu and memory panels
//! already bring. Anything a platform does not report takes its row with it
//! rather than leaving a label over nothing.
//!
//! The marks are drawn here, in half blocks and one theme colour, rather than
//! copied from any of those programs. A mark gives way before a fact does:
//! it is drawn only where every fact fits beside it.

use std::time::Duration;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::Paragraph;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, Product, RefreshKind, System};

use crate::config::HostConfig;
use crate::frame::{Binding, FRAME_HEIGHT, FRAME_WIDTH};
use crate::grid::{assemble, cell_width};
use crate::keymap::{KeysConfig, Meta, PanelKeymap};
use crate::panel::{KeyOutcome, Panel, RenderContext};

/// Cells a row's label takes, the gap after it included: `KERNEL` and
/// `MEMORY` are the longest, and two cells part them from the value.
const LABEL_WIDTH: usize = 8;

/// What stands between two values on one row.
const SEPARATOR: &str = " · ";

/// Cells between the mark and the facts.
const MARK_GAP: u16 = 3;

/// Cells a mark is wide.
const MARK_WIDTH: u16 = 13;

/// Rows a mark takes on screen, at two pixels to a row.
const MARK_ROWS: u16 = 7;

/// A mark, one string per row of pixels and `#` where one is lit. Half
/// blocks make two pixels of a cell, which leaves them very nearly square.
type Mark = [&'static str; MARK_ROWS as usize * 2];

const APPLE: Mark = [
    "........##...",
    ".......##....",
    ".......#.....",
    "..####..####.",
    ".###########.",
    "###########..",
    "##########...",
    "##########...",
    "###########..",
    "############.",
    ".###########.",
    ".###########.",
    "..#########..",
    "...###.###...",
];

const PENGUIN: Mark = [
    ".....###.....",
    "....#####....",
    "....#.#.#....",
    "....#####....",
    "....##.##....",
    "...#######...",
    "..###...###..",
    ".###.....###.",
    ".###.....###.",
    "####.....####",
    "#.##.....##.#",
    "...##...##...",
    "..####.####..",
    ".#####.#####.",
];

const WINDOW: Mark = [
    "######.######",
    "######.######",
    "######.######",
    "######.######",
    "######.######",
    "######.######",
    ".............",
    "######.######",
    "######.######",
    "######.######",
    "######.######",
    "######.######",
    "######.######",
    ".............",
];

/// `NetBSD` flies a flag, and has since it retired the daemon.
const FLAG: Mark = [
    "##...........",
    "##.####......",
    ".##########..",
    ".############",
    "..###########",
    "..###########",
    "..###########",
    "...##....###.",
    "...##........",
    "....##.......",
    "....##.......",
    ".....##......",
    ".....##......",
    "......##.....",
];

/// `FreeBSD`'s horned sphere, which stands for the other BSDs too.
const ORB: Mark = [
    "##.........##",
    "###.#####.###",
    ".###########.",
    "..#########..",
    ".###########.",
    "#############",
    "#############",
    "#############",
    "#############",
    ".###########.",
    ".###########.",
    "..#########..",
    "....#####....",
    ".............",
];

/// A terminal, for a system with no mark of its own here.
const TERMINAL: Mark = [
    "#############",
    "#...........#",
    "#.##........#",
    "#..##.......#",
    "#...##......#",
    "#..##.......#",
    "#.##..####..#",
    "#...........#",
    "#...........#",
    "#############",
    ".....###.....",
    ".....###.....",
    "...#######...",
    ".............",
];

/// The mark for a system, by the name `std::env::consts::OS` gives it.
fn mark(os: &str) -> &'static Mark {
    match os {
        "macos" => &APPLE,
        "linux" => &PENGUIN,
        "windows" => &WINDOW,
        "netbsd" => &FLAG,
        "freebsd" | "openbsd" | "dragonfly" => &ORB,
        _ => &TERMINAL,
    }
}

/// A mark as rows of text, two of its pixels to a cell.
fn half_blocks(mark: &Mark) -> Vec<String> {
    mark.chunks(2)
        .map(|pair| {
            pair[0]
                .bytes()
                .zip(pair[1].bytes())
                .map(|(top, bottom)| match (top == b'#', bottom == b'#') {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                })
                .collect()
        })
        .collect()
}

/// One row: a label, and the values it has room for, the most telling first.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fact {
    label: &'static str,
    values: Vec<String>,
}

impl Fact {
    /// `None` when nothing was reported, so the row goes with its value.
    fn new(label: &'static str, values: impl IntoIterator<Item = Option<String>>) -> Option<Self> {
        let values: Vec<String> = values.into_iter().flatten().collect();
        (!values.is_empty()).then_some(Self { label, values })
    }

    /// Cells the whole row takes, every value included.
    fn width(&self) -> u16 {
        cell_width(&self.values.join(SEPARATOR))
            .saturating_add(u16::try_from(LABEL_WIDTH).unwrap_or(u16::MAX))
    }
}

/// What the platform said about itself, before it is made into rows.
#[derive(Debug, Clone, Default)]
struct Report {
    /// The system and its version: `macOS 27.2.1`, `Debian GNU/Linux 13`.
    os: Option<String>,
    kernel: Option<String>,
    arch: Option<String>,
    model: Option<String>,
    cpu: Option<String>,
    cores: Option<usize>,
    memory: u64,
}

impl Report {
    fn read() -> Self {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        )
        .ok();
        let cpus = system.as_ref().map_or(&[][..], System::cpus);
        // The long form is the friendly one on these two — `macOS 27.2.1`,
        // `Windows 11 Pro` — where `name` is `Darwin` and `os_version` has a
        // build number in it. On Linux it is `Linux (Debian 13)`, and on the
        // BSDs the kernel's whole build line, newline and all.
        let long = if cfg!(any(target_os = "macos", windows)) {
            System::long_os_version().ok()
        } else {
            None
        };
        Self {
            os: long.or_else(|| {
                let name = System::name().ok()?;
                // A rolling distribution has a name and no version.
                Some(match System::os_version() {
                    Ok(version) => format!("{name} {version}"),
                    Err(_) => name,
                })
            }),
            kernel: System::kernel_long_version().ok(),
            arch: Some(System::cpu_arch()),
            model: Product::name().ok(),
            cpu: cpus.first().map(|cpu| cpu.brand().to_string()),
            cores: System::physical_core_count().ok(),
            memory: system.as_ref().map_or(0, System::total_memory),
        }
    }

    /// The rows, in the order a person would say them.
    fn facts(self) -> Vec<Fact> {
        let os = self.os.as_deref().and_then(clean);
        // Windows spells its own name out again: `Windows OS Build 26200`.
        let kernel = self
            .kernel
            .as_deref()
            .and_then(clean)
            .map(|kernel| match kernel.strip_prefix("Windows OS ") {
                Some(build) => build.to_string(),
                None => kernel,
            })
            // The BSDs' kernel *is* the system, and saying it twice is the
            // duplication the tasks and notes borders were cured of.
            .filter(|kernel| Some(kernel) != os.as_ref());
        let arch = self.arch.as_deref().and_then(clean);
        // The architecture goes beside the kernel, or beside the system when
        // the kernel has no row for it to go on.
        let (os_arch, kernel_arch) = if kernel.is_some() {
            (None, arch)
        } else {
            (arch, None)
        };
        let cores = self.cores.filter(|&cores| cores > 0).map(|cores| {
            let noun = if cores == 1 { "core" } else { "cores" };
            format!("{cores} {noun}")
        });
        [
            Fact::new("os", [os, os_arch]),
            Fact::new("kernel", [kernel, kernel_arch]),
            Fact::new("model", [self.model.as_deref().and_then(model)]),
            Fact::new("cpu", [self.cpu.as_deref().and_then(processor), cores]),
            Fact::new("memory", [memory(self.memory)]),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Text from the platform, safe to put in a cell: no control characters, no
/// runs of spaces, and `None` rather than nothing. Firmware strings arrive
/// padded, and a device tree's end in a NUL.
fn clean(text: &str) -> Option<String> {
    let printable: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = printable.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The machine's model, or `None` for the text a board maker ships when
/// nobody filled it in, which is what most self-built PCs report.
fn model(text: &str) -> Option<String> {
    const UNFILLED: &[&str] = &[
        "to be filled by o.e.m.",
        "system product name",
        "default string",
        "not specified",
        "not applicable",
        "none",
        "unknown",
        "o.e.m.",
        "product name",
    ];
    clean(text).filter(|model| !UNFILLED.contains(&model.to_lowercase().as_str()))
}

/// A processor's name without the parts that name nothing: the trademark
/// signs, the clock it is sold at, and the word for what it is.
/// `Intel(R) Xeon(R) Gold 6330 CPU @ 2.00GHz` is `Intel Xeon Gold 6330`, and
/// `AMD Ryzen 7 5800X 8-Core Processor` is `AMD Ryzen 7 5800X`, whose cores
/// are counted beside it.
fn processor(brand: &str) -> Option<String> {
    let mut name = brand.to_string();
    for sign in ["(R)", "(r)", "(TM)", "(tm)", "®", "™"] {
        name = name.replace(sign, " ");
    }
    if let Some(at) = name.find(" @ ") {
        name.truncate(at);
    }
    let name = clean(&name)?;
    let words: Vec<&str> = name
        .split(' ')
        .filter(|word| !matches!(*word, "CPU" | "Processor") && !word.ends_with("-Core"))
        .collect();
    // A name made of nothing but those words is better than none.
    if words.is_empty() {
        Some(name)
    } else {
        Some(words.join(" "))
    }
}

/// Memory fitted, in the binary gigabytes the memory panel counts in. Whole
/// ones, since the kernel keeps some back and `62.7` is not what was bought;
/// a machine with less than ten keeps a decimal, where rounding would hide
/// half a gigabyte.
fn memory(bytes: u64) -> Option<String> {
    const GIB: f64 = 1_073_741_824.0;
    if bytes == 0 {
        return None;
    }
    let gib = bytes as f64 / GIB;
    let whole = gib.round();
    Some(if gib >= 10.0 || (gib - whole).abs() < 0.05 {
        format!("{whole:.0} GB")
    } else {
        format!("{gib:.1} GB")
    })
}

/// How long the machine has been up, in its two largest units.
fn uptime(secs: u64) -> String {
    let minutes = secs / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    match (days, hours) {
        (0, 0) => format!("up {minutes}m"),
        (0, _) => format!("up {hours}h {minutes}m"),
        _ => format!("up {days}d {hours}h"),
    }
}

/// The machine's name, without the `.local` Bonjour puts on a Mac's.
fn host_name(name: &str) -> Option<String> {
    let name = clean(name)?;
    Some(match name.strip_suffix(".local") {
        Some(bare) if !bare.is_empty() => bare.to_string(),
        _ => name,
    })
}

/// The host panel.
#[derive(Debug)]
pub struct HostPanel {
    show_logo: bool,
    /// `[host.keys]` over the defaults.
    keys: PanelKeymap<HostAction>,
    name: Option<String>,
    /// Read once: nothing in it changes without a restart, which takes
    /// mirador with it.
    facts: Vec<Fact>,
    uptime: Option<String>,
    mark: &'static Mark,
}

impl HostPanel {
    /// Build the panel and read the machine.
    pub fn new(config: &HostConfig) -> Self {
        Self {
            show_logo: config.show_logo,
            keys: PanelKeymap::or_defaults("host", ACTIONS, &config.keys),
            name: Self::read_name(),
            facts: Report::read().facts(),
            uptime: Self::read_uptime(),
            mark: mark(std::env::consts::OS),
        }
    }

    /// A panel holding a machine that is not this one, so a test asserts the
    /// same thing wherever it runs.
    #[cfg(test)]
    pub(crate) fn canned(config: &HostConfig) -> Self {
        Self {
            show_logo: config.show_logo,
            keys: PanelKeymap::or_defaults("host", ACTIONS, &config.keys),
            name: Some("build-01".into()),
            facts: Report {
                os: Some("Debian GNU/Linux 13".into()),
                kernel: Some("Linux 6.12.43".into()),
                arch: Some("x86_64".into()),
                model: Some("PowerEdge R650".into()),
                cpu: Some("Intel(R) Xeon(R) Gold 6330 CPU @ 2.00GHz".into()),
                cores: Some(56),
                memory: 270_000_000_000,
            }
            .facts(),
            uptime: Some(uptime(3_549_600)),
            mark: mark("linux"),
        }
    }

    fn read_name() -> Option<String> {
        System::host_name().ok().as_deref().and_then(host_name)
    }

    fn read_uptime() -> Option<String> {
        System::uptime().ok().map(uptime)
    }

    /// Cells the facts take with nothing dropped.
    fn facts_width(&self) -> u16 {
        self.facts
            .iter()
            .map(Fact::width)
            .chain(self.name.as_deref().map(cell_width))
            .max()
            .unwrap_or(0)
    }

    /// Rows the facts take: the name, a blank, and a row each.
    fn facts_height(&self) -> u16 {
        let rows = u16::try_from(self.facts.len()).unwrap_or(u16::MAX);
        rows.saturating_add(if self.name.is_some() { 2 } else { 0 })
    }

    /// Whether the mark fits beside every fact, in full.
    fn mark_fits(&self, area: Rect) -> bool {
        area.height >= MARK_ROWS && area.width >= MARK_WIDTH + MARK_GAP + self.facts_width()
    }
}

/// What this panel's keys do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostAction {
    Logo,
}

/// This panel's keys, under `[host.keys]`.
pub const ACTIONS: &[Meta<HostAction>] = &[Meta {
    action: HostAction::Logo,
    name: "logo",
    defaults: &[(KeyCode::Char('l'), KeyModifiers::NONE)],
    label: "logo",
    primary: true,
    joins: false,
    about: "show or hide the system's logo",
}];

/// `[host.keys]` laid over [`ACTIONS`], or why it cannot be.
pub fn keymap(keys: &KeysConfig) -> Result<PanelKeymap<HostAction>, String> {
    PanelKeymap::new("host", ACTIONS, keys)
}

impl Panel for HostPanel {
    fn title(&self) -> String {
        "Host".to_string()
    }

    fn counter(&self) -> Option<String> {
        self.uptime.clone()
    }

    fn bindings(&self) -> &[Binding] {
        self.keys.bindings()
    }

    fn set_keys(&mut self, config: &crate::config::Config) {
        self.keys = PanelKeymap::or_defaults("host", ACTIONS, &config.host.keys);
    }

    fn max_width(&self) -> Option<u16> {
        let mark = if self.show_logo {
            MARK_WIDTH + MARK_GAP
        } else {
            0
        };
        Some(
            self.facts_width()
                .saturating_add(mark)
                .saturating_add(FRAME_WIDTH),
        )
    }

    fn max_height(&self) -> Option<u16> {
        let mark = if self.show_logo { MARK_ROWS } else { 0 };
        Some(
            self.facts_height()
                .max(mark)
                .max(1)
                .saturating_add(FRAME_HEIGHT),
        )
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_secs(10)
    }

    /// The uptime counts, and a name can change under a running machine: a
    /// Mac takes one from the network it joins.
    fn tick(&mut self) -> bool {
        let (name, uptime) = (Self::read_name(), Self::read_uptime());
        let changed = name != self.name || uptime != self.uptime;
        self.name = name;
        self.uptime = uptime;
        changed
    }

    fn handle_key(&mut self, key: KeyEvent) -> KeyOutcome {
        if self.keys.action(key) == Some(HostAction::Logo) {
            self.show_logo = !self.show_logo;
            return KeyOutcome::Consumed;
        }
        KeyOutcome::Ignored
    }

    fn remember(&self, state: &mut crate::state::UiState) {
        state.host_show_logo = Some(self.show_logo);
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        let theme = ctx.theme;
        if area.width == 0 || area.height == 0 {
            return;
        }
        if self.name.is_none() && self.facts.is_empty() {
            crate::chart::draw_notice(
                frame,
                area,
                theme,
                &["Nothing to show", "this system says nothing about itself"],
            );
            return;
        }

        let label = Style::default().fg(theme.label);
        let mut facts = area;
        if self.show_logo && self.mark_fits(area) {
            for (y, row) in (area.y..).zip(half_blocks(self.mark)) {
                frame.render_widget(
                    Paragraph::new(Span::styled(row, label)),
                    Rect::new(area.x, y, MARK_WIDTH, 1),
                );
            }
            facts.x += MARK_WIDTH + MARK_GAP;
            facts.width -= MARK_WIDTH + MARK_GAP;
        }

        let mut lines = Vec::new();
        if let Some(name) = &self.name {
            lines.push(assemble(
                vec![vec![Span::styled(
                    name.clone(),
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                )]],
                facts.width,
            ));
            // The blank is the first thing a short panel gives up.
            if facts.height >= self.facts_height() {
                lines.push(ratatui::text::Line::default());
            }
        }
        for fact in &self.facts {
            let parts = fact
                .values
                .iter()
                .enumerate()
                .map(|(i, value)| {
                    let before = if i == 0 {
                        Span::styled(
                            format!("{:<LABEL_WIDTH$}", crate::glyphs::utility(fact.label)),
                            label.add_modifier(Modifier::BOLD),
                        )
                    } else {
                        Span::styled(SEPARATOR, Style::default().fg(theme.muted))
                    };
                    vec![
                        before,
                        Span::styled(value.clone(), Style::default().fg(theme.text)),
                    ]
                })
                .collect();
            lines.push(assemble(parts, facts.width));
        }
        frame.render_widget(Paragraph::new(lines), facts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{rendered, screen};

    fn panel() -> HostPanel {
        HostPanel::canned(&HostConfig::default())
    }

    const MARKS: [&Mark; 6] = [&APPLE, &PENGUIN, &WINDOW, &FLAG, &ORB, &TERMINAL];

    #[test]
    fn every_mark_is_a_rectangle_of_pixels() {
        for mark in MARKS {
            for row in mark {
                assert_eq!(row.len(), usize::from(MARK_WIDTH), "{row:?}");
                assert!(row.bytes().all(|b| b == b'#' || b == b'.'), "{row:?}");
            }
            let drawn = half_blocks(mark);
            assert_eq!(drawn.len(), usize::from(MARK_ROWS));
            for row in drawn {
                assert_eq!(cell_width(&row), MARK_WIDTH, "{row:?}");
            }
        }
    }

    #[test]
    fn each_system_gets_its_own_mark_and_a_stranger_gets_the_terminal() {
        let named = ["macos", "linux", "windows", "netbsd", "freebsd", "plan9"];
        assert_eq!(named.map(mark), MARKS);
    }

    #[test]
    fn half_blocks_put_the_first_pixel_on_top() {
        let mut mark = TERMINAL;
        mark[0] = "##...........";
        mark[1] = "#.#..........";
        assert_eq!(half_blocks(&mark)[0], "█▀▄          ");
    }

    /// The rule the panel was approved on: the mark goes before a fact does.
    #[test]
    fn the_mark_is_drawn_only_where_every_fact_fits_beside_it() {
        let mut panel = panel();
        let all = [
            "build-01",
            "OS      Debian GNU/Linux 13",
            "KERNEL  Linux 6.12.43 · x86_64",
            "MODEL   PowerEdge R650",
            "CPU     Intel Xeon Gold 6330 · 56 cores",
            "MEMORY  251 GB",
        ];
        let needs = MARK_WIDTH + MARK_GAP + 39;
        for width in 1..=90 {
            let rows = screen(&mut panel, width, 7);
            let drawn = rows.iter().any(|row| row.contains(['█', '▀', '▄']));
            assert_eq!(drawn, width >= needs, "at {width}: {rows:#?}");
            if drawn {
                for fact in all {
                    assert!(
                        rows.iter().any(|row| row.ends_with(fact)),
                        "{fact:?} lost at {width}: {rows:#?}"
                    );
                }
            }
        }
        let short = screen(&mut panel, 90, 6);
        assert!(
            !short.iter().any(|row| row.contains(['█', '▀', '▄'])),
            "half a mark is not a mark: {short:#?}"
        );
    }

    /// Values drop whole, and a value that cannot fit at all says so.
    #[test]
    fn a_narrow_row_drops_whole_values_and_never_a_fragment() {
        let mut panel = panel();
        for width in 1..=50 {
            let row = screen(&mut panel, width, 7).swap_remove(5);
            assert!(
                row.ends_with('\u{2026}')
                    || row == "CPU     Intel Xeon Gold 6330"
                    || row == "CPU     Intel Xeon Gold 6330 · 56 cores",
                "at {width}: {row:?}"
            );
        }
    }

    #[test]
    fn a_short_panel_gives_up_the_blank_row_first() {
        let mut panel = panel();
        let tall = screen(&mut panel, 45, 7);
        assert_eq!(tall[1], "");
        assert!(tall[6].starts_with("MEMORY"), "{tall:#?}");
        let short = screen(&mut panel, 45, 6);
        assert!(short[1].starts_with("OS"), "{short:#?}");
        assert!(short[5].starts_with("MEMORY"), "{short:#?}");
    }

    /// `max_width` and `max_height` promise that more space buys nothing, and
    /// that this much is enough: one cell less and something goes.
    #[test]
    fn the_size_it_asks_for_is_exactly_the_size_it_uses() {
        for show_logo in [true, false] {
            let mut panel = panel();
            panel.show_logo = show_logo;
            let width = panel.max_width().expect("bounded") - FRAME_WIDTH;
            let height = panel.max_height().expect("bounded") - FRAME_HEIGHT;
            let text = |rows: Vec<String>| {
                rows.into_iter()
                    .filter(|row| !row.is_empty())
                    .collect::<Vec<_>>()
            };
            let full = text(screen(&mut panel, width, height));
            assert_eq!(full, text(screen(&mut panel, width + 40, height + 10)));
            assert_ne!(full, text(screen(&mut panel, width - 1, height)));
            assert_ne!(
                screen(&mut panel, width, height)[..usize::from(height) - 1],
                screen(&mut panel, width, height - 1)[..],
            );
        }
    }

    #[test]
    fn l_hides_the_logo_and_the_choice_is_remembered() {
        let mut panel = panel();
        crate::keymap::assert_every_key_works(&panel.keys.clone(), |event| panel.handle_key(event));
        let before = panel.show_logo;
        let key = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE);
        assert_eq!(panel.handle_key(key), KeyOutcome::Consumed);
        assert_ne!(panel.show_logo, before);
        let mut state = crate::state::UiState::default();
        panel.remember(&mut state);
        assert_eq!(state.host_show_logo, Some(panel.show_logo));
    }

    /// The mark is the same colour focused or not: brass flooded the panel.
    #[test]
    fn the_mark_is_the_label_colour() {
        let buffer = rendered(&mut panel(), 80, 7);
        let theme = crate::theme::Theme::default();
        let lit = (0..MARK_WIDTH).find(|&x| buffer[(x, 3)].symbol() != " ");
        let cell = &buffer[(lit.expect("a lit cell"), 3)];
        assert_eq!(cell.fg, theme.label);
    }

    #[test]
    fn a_fact_nobody_reported_takes_its_row_with_it() {
        let facts = Report {
            os: Some("NetBSD 10.1".into()),
            kernel: Some("NetBSD 10.1".into()),
            arch: Some("evbarm".into()),
            model: Some("To Be Filled By O.E.M.".into()),
            cpu: Some("  ".into()),
            cores: Some(1),
            memory: 0,
        }
        .facts();
        let rows: Vec<(&str, String)> = facts
            .iter()
            .map(|fact| (fact.label, fact.values.join(SEPARATOR)))
            .collect();
        assert_eq!(
            rows,
            [
                ("os", "NetBSD 10.1 · evbarm".to_string()),
                ("cpu", "1 core".to_string()),
            ],
            "the kernel repeats the system, so the architecture moves up"
        );
        let none = Report::default().facts();
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn windows_does_not_say_its_name_twice() {
        let facts = Report {
            os: Some("Windows 11 Pro".into()),
            kernel: Some("Windows OS Build 26200".into()),
            arch: Some("x86_64".into()),
            ..Report::default()
        }
        .facts();
        assert_eq!(facts[1].values, ["Build 26200", "x86_64"]);
    }

    #[test]
    fn a_machine_that_reports_nothing_says_so() {
        let mut panel = panel();
        panel.name = None;
        panel.facts.clear();
        let rows = screen(&mut panel, 60, 7).join("\n");
        assert!(rows.contains("Nothing to show"), "{rows}");
    }

    #[test]
    fn processors_are_named_without_the_boilerplate() {
        for (brand, name) in [
            ("Apple M5 Max", "Apple M5 Max"),
            (
                "Intel(R) Xeon(R) Gold 6330 CPU @ 2.00GHz",
                "Intel Xeon Gold 6330",
            ),
            (
                "13th Gen Intel(R) Core(TM) i7-13700K",
                "13th Gen Intel Core i7-13700K",
            ),
            ("AMD Ryzen 7 5800X 8-Core Processor", "AMD Ryzen 7 5800X"),
            ("Processor", "Processor"),
        ] {
            assert_eq!(processor(brand).as_deref(), Some(name));
        }
        assert_eq!(processor(""), None);
    }

    /// A control byte in a cell would reach the terminal.
    #[test]
    fn platform_text_is_cleaned_before_it_is_drawn() {
        assert_eq!(clean("Raspberry Pi 5\0").as_deref(), Some("Raspberry Pi 5"));
        assert_eq!(clean(" a\u{1b}[31m  b\n").as_deref(), Some("a [31m b"));
        assert_eq!(clean("\0 \n"), None);
    }

    #[test]
    fn a_mac_loses_its_bonjour_suffix_and_a_full_name_is_kept() {
        assert_eq!(host_name("mini.local").as_deref(), Some("mini"));
        assert_eq!(host_name(".local").as_deref(), Some(".local"));
        assert_eq!(
            host_name("db1.example.com").as_deref(),
            Some("db1.example.com")
        );
    }

    #[test]
    fn memory_reads_as_what_was_fitted() {
        const GIB: u64 = 1_073_741_824;
        assert_eq!(memory(64 * GIB).as_deref(), Some("64 GB"));
        assert_eq!(memory(8 * GIB).as_deref(), Some("8 GB"));
        assert_eq!(memory(GIB / 2).as_deref(), Some("0.5 GB"));
        assert_eq!(memory(8_267_366_400).as_deref(), Some("7.7 GB"));
        assert_eq!(memory(67_300_000_000).as_deref(), Some("63 GB"));
        assert_eq!(memory(0), None);
    }

    #[test]
    fn uptime_is_its_two_largest_units() {
        assert_eq!(uptime(59), "up 0m");
        assert_eq!(uptime(3_599), "up 59m");
        assert_eq!(uptime(3_600), "up 1h 0m");
        assert_eq!(uptime(86_399), "up 23h 59m");
        assert_eq!(uptime(86_400), "up 1d 0h");
        assert_eq!(uptime(1_676_967), "up 19d 9h");
    }

    /// The real reading, for whatever machine the tests are on: it must not
    /// panic, and every platform knows its own architecture.
    #[test]
    fn this_machine_reports_something() {
        let panel = HostPanel::new(&HostConfig::default());
        assert!(!panel.facts.is_empty(), "{panel:?}");
        for value in panel.facts.iter().flat_map(|fact| &fact.values) {
            assert_eq!(clean(value).as_deref(), Some(value.as_str()));
        }
    }
}
