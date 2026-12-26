//! GPU load, as a live readout plus a scrolling history chart, and the memory
//! the GPU holds.
//!
//! Work on the GPU barely shows in the cpu panel: a local language model can
//! hold the GPU at 99% while the processor looks idle. The two halves answer
//! two questions, and a model needs both: the load says whether it is working,
//! and the memory says whether it is still loaded.
//!
//! The face is the memory panel's, in the cpu panel's colours, for the reason
//! given there. [`crate::gpu`] does the reading, on a thread, because it waits
//! for another program.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::chart::{BrailleGraph, meter_spans, percent};
use crate::config::GpuConfig;
use crate::gpu::Gpu;
use crate::limits::Failure;
use crate::panel::{Panel, RenderContext};
use crate::widgets::memory::gib;

/// One round of asking: the GPUs there are, or why nothing answered.
type Answer = Result<Vec<Gpu>, String>;

/// The GPU panel.
#[derive(Debug)]
pub struct GpuPanel {
    config: GpuConfig,
    /// An answer `tick` has not taken yet.
    shared: Arc<Mutex<Option<Answer>>>,
    stop: Arc<AtomicBool>,
    /// The answer being shown; `None` until the first arrives. A failure
    /// replaces the last good one, since an old load read as current is wrong
    /// about the only thing this panel says.
    answer: Option<Answer>,
    /// The busiest GPU's load at each reading, oldest first.
    history: VecDeque<u64>,
    /// Cells the graph was last drawn into, so the history can grow to fill it.
    graph_cells: usize,
}

impl GpuPanel {
    /// Start the reader thread and return immediately.
    pub fn new(config: GpuConfig) -> Self {
        let panel = Self::idle(config);
        let (shared, stop) = (Arc::clone(&panel.shared), Arc::clone(&panel.stop));
        let interval = Duration::from_secs(panel.config.sample_secs.max(1));
        std::thread::Builder::new()
            .name("mirador-gpu".into())
            .spawn(move || {
                let memory = system_memory();
                loop {
                    let answer = match crate::gpu::read(memory, &stop) {
                        Ok(gpus) => Ok(gpus),
                        Err(Failure::Stopped) => break,
                        Err(Failure::Missing) => Ok(Vec::new()),
                        Err(Failure::Said(why)) => Err(why),
                    };
                    if let Ok(mut slot) = shared.lock() {
                        *slot = Some(answer);
                    }
                    if crate::poll::wait(interval, &stop, || false) == crate::poll::Wake::Stop {
                        break;
                    }
                }
            })
            .expect("spawning the gpu thread");
        panel
    }

    /// A panel with no thread behind it and nothing read yet.
    fn idle(config: GpuConfig) -> Self {
        Self {
            history: VecDeque::with_capacity(config.history.max(1)),
            config,
            shared: Arc::new(Mutex::new(None)),
            stop: Arc::new(AtomicBool::new(false)),
            answer: None,
            graph_cells: 0,
        }
    }

    /// An Apple silicon laptop answering a prompt, for the sweep and the dump.
    #[cfg(test)]
    pub(crate) fn canned(config: GpuConfig) -> Self {
        let mut panel = Self::idle(config);
        for load in [0, 0, 0, 96, 97, 99, 99] {
            panel.take(Ok(vec![Gpu {
                name: "Apple M5 Max".into(),
                load,
                memory_used: Some(22_476_013_568),
                memory_total: Some(68_719_476_736),
            }]));
        }
        panel
    }

    /// Adopt an answer, and add its load to the history if it has one.
    fn take(&mut self, answer: Answer) {
        self.answer = Some(answer);
        if let Some(load) = self.load() {
            let capacity = crate::samples::capacity(self.config.history, self.graph_cells);
            crate::samples::push_bounded(&mut self.history, load, capacity);
        }
    }

    fn gpus(&self) -> &[Gpu] {
        match &self.answer {
            Some(Ok(gpus)) => gpus,
            _ => &[],
        }
    }

    /// The busiest GPU's load. An average would halve the figure on a machine
    /// whose second GPU is never used.
    fn load(&self) -> Option<u64> {
        self.gpus().iter().map(|gpu| u64::from(gpu.load)).max()
    }

    /// Memory in use over every GPU, and in all where each of them says: a
    /// model too big for one card is spread across several.
    fn memory(&self) -> Option<(u64, Option<u64>)> {
        let used = self
            .gpus()
            .iter()
            .filter_map(|gpu| gpu.memory_used)
            .reduce(u64::saturating_add)?;
        let total = self
            .gpus()
            .iter()
            .map(|gpu| gpu.memory_total)
            .try_fold(0, |sum: u64, total| Some(sum.saturating_add(total?)))
            .filter(|total| *total > 0);
        Some((used, total))
    }

    /// Why there is nothing, on this platform.
    const fn empty_hint() -> &'static str {
        if cfg!(target_os = "macos") {
            "This Mac's graphics driver does not report one"
        } else if cfg!(target_os = "linux") {
            "AMD cards are read from the amdgpu driver and NVIDIA ones through \
             nvidia-smi, and neither is here"
        } else {
            "Only NVIDIA cards can be read here, through nvidia-smi, and it did \
             not list one"
        }
    }

    /// What to say with no load to draw.
    fn notice(&self, width: u16) -> Vec<String> {
        let (heading, reason) = match &self.answer {
            None => return vec!["Reading the GPU\u{2026}".to_string()],
            Some(Err(why)) => ("Could not read the GPU", why.as_str()),
            Some(Ok(_)) => ("No GPU load to show", Self::empty_hint()),
        };
        let mut lines = vec![heading.to_string()];
        lines.extend(crate::grid::wrap(reason, usize::from(width)));
        lines
    }
}

/// A GPU's name without its maker's. The border drops the panel's title to
/// make room for a long counter, and `Apple M5 Max` cost it `GPU` at a hundred
/// columns.
fn short_name(name: &str) -> &str {
    [
        "NVIDIA GeForce ",
        "NVIDIA ",
        "AMD Radeon ",
        "AMD ",
        "Apple ",
    ]
    .iter()
    .find_map(|maker| name.strip_prefix(maker))
    // `AMD GPU`, where the driver gives no name, would leave the title
    // twice.
    .filter(|rest| *rest != "GPU")
    .unwrap_or(name)
}

/// The machine's memory in bytes, which on Apple silicon is the GPU's too.
fn system_memory() -> Option<u64> {
    use sysinfo::{MemoryRefreshKind, RefreshKind, System};
    let system = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()),
    )
    .ok()?;
    Some(system.total_memory()).filter(|total| *total > 0)
}

impl Drop for GpuPanel {
    /// See `Drop for StocksPanel`: a panel can be dropped without `shutdown`,
    /// and the picker rebuilding the dashboard does exactly that.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Panel for GpuPanel {
    fn title(&self) -> String {
        "GPU".to_string()
    }

    fn counter(&self) -> Option<String> {
        match self.gpus() {
            [] => None,
            [gpu] => Some(short_name(&gpu.name).to_string()),
            gpus => Some(format!("{} GPUs", gpus.len())),
        }
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_millis(500)
    }

    fn tick(&mut self) -> bool {
        let answer = self.shared.lock().ok().and_then(|mut slot| slot.take());
        let Some(answer) = answer else {
            return false;
        };
        self.take(answer);
        true
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        let theme = ctx.theme;
        if area.height == 0 || area.width == 0 {
            return;
        }
        let Some(load) = self.load() else {
            crate::chart::draw_notice(frame, area, theme, &self.notice(area.width));
            return;
        };

        let gradient = &ctx.gradients.cpu;
        let track = Style::default().fg(theme.track);
        let muted = Style::default().fg(theme.muted);
        let label = Style::default()
            .fg(theme.label)
            .add_modifier(Modifier::BOLD);
        let memory = self
            .memory()
            .filter(|_| self.config.show_memory && area.height >= 5);
        // The figures, and a meter under them where there is a total to fill.
        let memory_rows = memory.map_or(0, |(_, total)| 1 + u16::from(total.is_some()));

        let rows = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(memory_rows),
        ])
        .split(area);

        let colour = gradient.at(i64::try_from(load).unwrap_or(100));
        frame.render_widget(
            Paragraph::new(crate::grid::assemble(
                vec![
                    vec![
                        Span::styled(
                            format!("{load:>3}"),
                            Style::default().fg(colour).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled("%", muted),
                    ],
                    vec![Span::styled(
                        format!(" {}", crate::glyphs::utility("load")),
                        label,
                    )],
                    vec![Span::styled(
                        format!(
                            "   {}s",
                            self.history.len() as u64 * self.config.sample_secs.max(1)
                        ),
                        muted,
                    )],
                ],
                rows[0].width,
            )),
            rows[0],
        );

        // Recorded so the next reading can size the buffer to the panel.
        self.graph_cells = usize::from(rows[1].width);
        if rows[1].height > 0 {
            BrailleGraph::of_history(&self.history, 100, gradient)
                .track_style(track)
                .render(rows[1], frame.buffer_mut());
        }

        let Some((used, total)) = memory else { return };
        // The figure in use outlasts the total: it is the one that says
        // whether a model is loaded, and the meter shows the share.
        let mut parts = vec![
            vec![Span::styled(crate::glyphs::utility("memory"), label)],
            vec![Span::styled(format!(" {} GB", gib(used)), muted)],
        ];
        if let Some(total) = total {
            parts.push(vec![Span::styled(format!(" / {} GB", gib(total)), muted)]);
        }
        let mut lines = vec![crate::grid::assemble(parts, rows[2].width)];
        if let Some(total) = total {
            lines.push(Line::from(meter_spans(
                u64::from(percent(used, total)),
                100,
                rows[2].width,
                gradient,
                track,
            )));
        }
        frame.render_widget(Paragraph::new(lines), rows[2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::screen;

    fn gpu(load: u8, used: Option<u64>, total: Option<u64>) -> Gpu {
        Gpu {
            name: "Card".into(),
            load,
            memory_used: used,
            memory_total: total,
        }
    }

    #[test]
    fn a_working_gpu_shows_its_load_and_the_memory_it_holds() {
        let mut panel = GpuPanel::canned(GpuConfig::default());
        let rows = screen(&mut panel, 40, 8);
        assert_eq!(rows[0], " 99% LOAD   14s");
        assert_eq!(rows[6], "MEMORY 20.9 GB / 64.0 GB");
        assert_eq!(
            screen(&mut panel, 20, 8)[6],
            "MEMORY 20.9 GB",
            "the total goes first"
        );
        assert!(rows[7].starts_with('■'), "{rows:?}");
        assert_eq!(panel.counter().as_deref(), Some("M5 Max"));
        assert_eq!(short_name("NVIDIA GeForce RTX 4090"), "RTX 4090");
        assert_eq!(short_name("AMD GPU"), "AMD GPU");
    }

    /// An idle GPU and one that cannot be read must not look alike: telling
    /// them apart is what the panel is for.
    #[test]
    fn idle_and_unreadable_are_told_apart() {
        let mut panel = GpuPanel::idle(GpuConfig::default());
        assert!(screen(&mut panel, 40, 8).concat().contains("Reading"));

        panel.take(Ok(vec![gpu(0, None, None)]));
        assert_eq!(screen(&mut panel, 40, 8)[0], "  0% LOAD   2s");

        for (answer, says) in [
            (Ok(Vec::new()), "No GPU load to show"),
            (Err("it broke".to_string()), "Could not read the GPU"),
        ] {
            panel.take(answer);
            let text = screen(&mut panel, 40, 8).concat();
            assert!(text.contains(says) && !text.contains('%'), "{text}");
            assert_eq!(panel.counter(), None);
            assert_eq!(panel.history.len(), 1, "no reading adds no sample");
        }
    }

    #[test]
    fn several_gpus_show_the_busiest_load_and_all_their_memory() {
        let mut panel = GpuPanel::idle(GpuConfig::default());
        panel.take(Ok(vec![
            gpu(3, Some(1), Some(10)),
            gpu(80, Some(2), Some(20)),
        ]));
        assert_eq!(panel.load(), Some(80));
        assert_eq!(panel.memory(), Some((3, Some(30))));
        assert_eq!(panel.counter().as_deref(), Some("2 GPUs"));

        // A total that leaves a card out would be a fraction of nothing real.
        panel.take(Ok(vec![gpu(3, Some(1), None), gpu(80, Some(2), Some(20))]));
        assert_eq!(panel.memory(), Some((3, None)));
    }

    #[test]
    fn the_memory_rows_can_be_switched_off() {
        let mut panel = GpuPanel::canned(GpuConfig {
            show_memory: false,
            ..GpuConfig::default()
        });
        assert!(!screen(&mut panel, 40, 8).concat().contains("MEMORY"));
    }

    /// The answer reaches the panel through `tick`, once.
    #[test]
    fn a_tick_takes_each_answer_once() {
        let mut panel = GpuPanel::idle(GpuConfig::default());
        assert!(!panel.tick(), "nothing has arrived");
        *panel.shared.lock().unwrap() = Some(Ok(vec![gpu(50, None, None)]));
        assert!(panel.tick());
        assert!(!panel.tick(), "the same answer is not a second sample");
        assert_eq!(panel.history, [50]);
    }
}
