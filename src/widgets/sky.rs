//! The sky: the moon's phase, and the sun's rise, set and the length of the day.
//!
//! A *mirador* is a lookout, and the sky is the lookout's original instrument —
//! yet the dashboard showed weather (conditions) but not the sun or the moon.
//! This is the most literal expression of the project's name, and it is the one
//! widget on the dashboard that needs nothing from the outside world: the moon
//! phase is arithmetic on the date, and the sun's rise and set are arithmetic
//! on the date and a position. No fetch, no token, no I/O, nothing to go stale
//! — which is why it is also the calmest panel here, changing only when the day
//! rolls over or the phase turns.
//!
//! The position is a coordinate the reader typed, never a geocoded place:
//! mirador does not phone home to find out where you are. With neither
//! coordinate the panel shows the moon and says what is missing, rather than
//! guessing a place and drawing a sunrise for it.
//!
//! The sun's rise and set are computed to the minute or two the standard
//! almanac approximation allows, in the reader's own local time. They are not
//! a countdown: a fixed `07:12` is the almanac's answer and a ticking
//! "sunrise in 3h 12m" would be the restlessness this dashboard refuses.

use std::time::Duration;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::config::SkyConfig;
use crate::glyphs;
use crate::panel::{Panel, RenderContext};

/// The length of the synodic month — new moon to new moon — in days.
const SYNODIC_MONTH: f64 = 29.530_588_853;

/// The Julian date of a known new moon, 6 January 2000 18:14 UTC, the epoch
/// the phase arithmetic counts from. Day-level accuracy is all a phase name
/// needs; this is comfortably inside a minute of the true moment.
const REFERENCE_NEW_MOON: f64 = 2_451_550.26;

/// The eight phases of the moon, in order from new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoonPhase {
    New,
    WaxingCrescent,
    FirstQuarter,
    WaxingGibbous,
    Full,
    WaningGibbous,
    LastQuarter,
    WaningCrescent,
}

impl MoonPhase {
    /// The eight phases in order from new. [`moon_phase`] names one by index,
    /// and the sweeps that check each glyph's width and name walk this list,
    /// so a phase missing from it is one neither the arithmetic nor the sweep
    /// ever looks at.
    pub const ALL: [Self; 8] = [
        Self::New,
        Self::WaxingCrescent,
        Self::FirstQuarter,
        Self::WaxingGibbous,
        Self::Full,
        Self::WaningGibbous,
        Self::LastQuarter,
        Self::WaningCrescent,
    ];

    /// The phase's name, as a lookout would say it.
    pub fn name(self) -> &'static str {
        match self {
            Self::New => "new moon",
            Self::WaxingCrescent => "waxing crescent",
            Self::FirstQuarter => "first quarter",
            Self::WaxingGibbous => "waxing gibbous",
            Self::Full => "full moon",
            Self::WaningGibbous => "waning gibbous",
            Self::LastQuarter => "last quarter",
            Self::WaningCrescent => "waning crescent",
        }
    }

    /// The phase's glyph. Every one is an emoji that measures two cells and
    /// draws two, the same discipline as the weather marks: a glyph that
    /// measures one and draws two shunts every column after it sideways.
    /// `every_moon_phase_has_a_predictable_display_width` asserts this.
    pub fn mark(self) -> &'static str {
        match self {
            Self::New => "🌑",
            Self::WaxingCrescent => "🌒",
            Self::FirstQuarter => "🌓",
            Self::WaxingGibbous => "🌔",
            Self::Full => "🌕",
            Self::WaningGibbous => "🌖",
            Self::LastQuarter => "🌗",
            Self::WaningCrescent => "🌘",
        }
    }
}

/// The Julian day number at `hour` hours on a Gregorian calendar date. The
/// standard integer algorithm, shifted to the hour; noon is the day's number.
fn julian_date(year: i32, month: i32, day: i32, hour: f64) -> f64 {
    let a = (14 - month) / 12;
    let y = year + 4800 - a;
    let m = month + 12 * a - 3;
    let day_number = day + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32_045;
    f64::from(day_number) + (hour - 12.0) / 24.0
}

/// Whether a Gregorian year is a leap year.
fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// The day of the year, 1-based — what the sunrise equation counts, and what
/// `jiff::civil::Date` 1.1 does not hand over, so it is computed here.
fn day_of_year(year: i32, month: i32, day: i32) -> i32 {
    const DAYS_BEFORE_MONTH: [i32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let index = usize::try_from(month - 1).unwrap_or(0).min(11);
    let mut doy = DAYS_BEFORE_MONTH[index] + day;
    if month > 2 && is_leap_year(year) {
        doy += 1;
    }
    doy
}

/// The moon's phase at a Julian date. The age since the reference new moon,
/// folded into one synodic month, names one of eight phases.
fn moon_phase(julian: f64) -> MoonPhase {
    let age = (julian - REFERENCE_NEW_MOON).rem_euclid(SYNODIC_MONTH);
    let fraction = age / SYNODIC_MONTH;
    // Each of the eight phases is centred on an eighth of the month, so the
    // nearest of them is `round(fraction * 8)`, folded back into range.
    let index = (fraction * 8.0 + 0.5) as usize % 8;
    MoonPhase::ALL[index]
}

/// The solar declination in degrees, by Cooper's equation.
fn solar_declination(day_of_year: f64) -> f64 {
    23.44 * ((360.0 / 365.0) * (284.0 + day_of_year)).to_radians().sin()
}

/// The equation of time in minutes: the difference between apparent and mean
/// solar time, which is why a sundler and a clock disagree by up to a quarter
/// of an hour through the year.
fn equation_of_time(day_of_year: f64) -> f64 {
    let b = 2.0 * std::f64::consts::PI * (day_of_year - 81.0) / 364.0;
    9.87 * (2.0 * b).sin() - 7.53 * b.cos() - 1.5 * b.sin()
}

/// The sun's rise and set as hours from local midnight, or `None` where the
/// sun does not cross the horizon at all — a polar day or night, where a
/// sunrise would be a lie.
///
/// `latitude` and `longitude` are decimal degrees, north and east positive;
/// `day_of_year` is 1-based; `zone_offset_hours` is the local UTC offset, which
/// is what turns solar time into the clock time on the wall.
fn sunrise_sunset(
    latitude: f64,
    longitude: f64,
    day_of_year: f64,
    zone_offset_hours: f64,
) -> Option<(f64, f64)> {
    let declination = solar_declination(day_of_year).to_radians();
    let latitude = latitude.to_radians();
    // The hour angle where the sun's centre crosses the horizon. Outside
    // [-1, 1] the sun stays above or below it all day.
    let crossing = -latitude.tan() * declination.tan();
    if !(-1.0..=1.0).contains(&crossing) {
        return None;
    }
    let hour_angle = crossing.acos().to_degrees();
    // Solar noon on the clock: mean solar time at the reader's longitude,
    // corrected by the equation of time and the zone's offset from Greenwich.
    let solar_noon =
        12.0 - equation_of_time(day_of_year) / 60.0 - longitude / 15.0 + zone_offset_hours;
    Some((
        solar_noon - hour_angle / 15.0,
        solar_noon + hour_angle / 15.0,
    ))
}

/// `07:12` from hours past midnight, folded into the day so a set after
/// midnight reads as the small hour it is.
fn format_clock(hours: f64) -> String {
    let minutes = (hours * 60.0).round() as i64;
    let minutes = minutes.rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// `9h 36m` from a length in hours, the way the battery says its remaining.
fn format_span(hours: f64) -> String {
    let minutes = (hours * 60.0).round() as i64;
    format!("{}h {:02}m", minutes / 60, minutes % 60)
}

/// What the panel is showing, recomputed on the tick and compared so a redraw
/// happens only when a cell would actually differ.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    moon: MoonPhase,
    /// `Some` only with a position; the rise, the set, and the day between.
    sun: Option<(String, String, String)>,
}

/// The sky panel.
pub struct SkyPanel {
    config: SkyConfig,
    shown: Shown,
}

impl std::fmt::Debug for SkyPanel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkyPanel")
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

impl SkyPanel {
    /// Build the panel and compute what it shows now.
    pub fn new(config: SkyConfig) -> Self {
        let mut panel = Self {
            config,
            shown: Shown {
                moon: MoonPhase::New,
                sun: None,
            },
        };
        panel.shown = panel.compute();
        panel
    }

    /// A panel for a fixed instant, for the tests that pin a phase or a
    /// sunrise to a known date.
    #[cfg(test)]
    pub(crate) fn at(config: SkyConfig, when: &jiff::ZonedDateTime) -> Self {
        let mut panel = Self {
            config,
            shown: Shown {
                moon: MoonPhase::New,
                sun: None,
            },
        };
        panel.shown = panel.compute_at(when);
        panel
    }

    /// Recompute what the panel shows, from the clock now.
    fn compute(&self) -> Shown {
        self.compute_at(&jiff::ZonedDateTime::now())
    }

    /// The same, at a given instant.
    fn compute_at(&self, now: &jiff::ZonedDateTime) -> Shown {
        let year = i32::from(now.year());
        let month = i32::from(now.month());
        let day = i32::from(now.day());
        let hour = f64::from(now.hour()) + f64::from(now.minute()) / 60.0;
        // The Julian day counts the day *of the month*; the sunrise equation
        // counts the day *of the year*. Two different numbers from the same
        // date, and confusing them is exactly the kind of silent wrongness a
        // test can only catch by pinning a known moon.
        let moon = moon_phase(julian_date(year, month, day, hour));
        let sun = match (self.config.latitude, self.config.longitude) {
            (Some(latitude), Some(longitude)) => {
                let offset = f64::from(now.offset().seconds()) / 3600.0;
                sunrise_sunset(
                    latitude,
                    longitude,
                    f64::from(day_of_year(year, month, day)),
                    offset,
                )
                .map(|(rise, set)| {
                    (
                        format_clock(rise),
                        format_clock(set),
                        format_span(set - rise),
                    )
                })
            }
            _ => None,
        };
        Shown { moon, sun }
    }
}

impl Panel for SkyPanel {
    fn title(&self) -> String {
        "Sky".to_string()
    }

    fn counter(&self) -> Option<String> {
        // The one fact worth a glance at the frame: the phase's name. The
        // glyph is the face and the name is said once, here, the way the
        // battery puts its time in the border and nowhere inside.
        Some(self.shown.moon.name().to_string())
    }

    fn refresh_interval(&self) -> Duration {
        // Nothing here moves faster than the minute, and most of it not even
        // that; a minute is generous and costs no repaints, because `tick`
        // compares what it is about to draw against what it drew.
        Duration::from_secs(60)
    }

    fn tick(&mut self) -> bool {
        let next = self.compute();
        if next == self.shown {
            return false;
        }
        self.shown = next;
        true
    }

    fn max_width(&self) -> Option<u16> {
        // The widest line is the phase's name beside the glyph, or the
        // "set a position" hint; neither wants more than this.
        Some(34)
    }

    fn max_height(&self) -> Option<u16> {
        // Glyph, name, and at most three lines of sun (or the hint). Taller
        // and it centres the same face in more empty rows.
        Some(7)
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, ctx: RenderContext<'_>) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = ctx.theme;
        let muted = Style::default().fg(theme.muted);
        let accent = Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD);

        // Every line is one part, so `assemble` either places it whole or
        // ellipsises it — never a value cut at the edge with nothing saying
        // so. The moon's name is a part of its own after the glyph, so a
        // narrow panel keeps the moon and drops the word rather than cutting
        // either.
        let mut lines: Vec<Line> = vec![crate::grid::assemble(
            vec![
                vec![Span::raw(format!("{}  ", self.shown.moon.mark()))],
                vec![Span::styled(
                    glyphs::utility(self.shown.moon.name()),
                    accent,
                )],
            ],
            area.width,
        )];
        match &self.shown.sun {
            Some((rise, set, day)) => {
                for (label, value) in [("sunrise", rise), ("sunset", set), ("day", day)] {
                    lines.push(crate::grid::assemble(
                        vec![vec![
                            Span::styled(format!("{label} "), muted),
                            Span::raw(value.clone()),
                        ]],
                        area.width,
                    ));
                }
            }
            None => {
                for hint in ["set latitude and", "longitude for the sun"] {
                    lines.push(crate::grid::assemble(
                        vec![vec![Span::styled(hint, muted)]],
                        area.width,
                    ));
                }
            }
        }

        // Centre the face as a block, the way the battery does, so a tall
        // panel does not pin it to the top edge.
        let height = u16::try_from(lines.len())
            .unwrap_or(u16::MAX)
            .min(area.height);
        let top = area.y + area.height.saturating_sub(height) / 2;
        for (offset, line) in lines.into_iter().take(usize::from(height)).enumerate() {
            let y = top + offset as u16;
            if y >= area.y + area.height {
                break;
            }
            frame.render_widget(
                Paragraph::new(line).centered(),
                Rect::new(area.x, y, area.width, 1),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phase arithmetic, pinned to known moons. 6 January 2000 was a new
    /// moon (the epoch), a week in the moon is at first quarter, and a
    /// fortnight in it is full.
    #[test]
    fn the_moon_phase_matches_the_known_moons() {
        let phase_on =
            |year: i32, month: i32, day: i32| moon_phase(julian_date(year, month, day, 12.0));
        assert_eq!(phase_on(2000, 1, 6), MoonPhase::New, "the epoch");
        assert_eq!(
            phase_on(2000, 1, 13),
            MoonPhase::FirstQuarter,
            "a week in, at the quarter"
        );
        assert_eq!(phase_on(2000, 1, 21), MoonPhase::Full, "a fortnight later");
        // Every phase is reachable: sweep a whole synodic month and see all
        // eight, in order, without skipping one.
        let epoch = julian_date(2000, 1, 6, 12.0);
        let mut seen = Vec::new();
        for (step, expected) in MoonPhase::ALL.iter().enumerate() {
            let fraction = f64::from(u32::try_from(step).unwrap_or(0));
            let phase = moon_phase(epoch + SYNODIC_MONTH * fraction / 8.0);
            assert_eq!(phase, *expected, "eighth {step}");
            seen.push(phase);
        }
        assert_eq!(seen.len(), 8);
    }

    /// The Julian day number, checked against the J2000.0 epoch: noon on
    /// 1 January 2000 is `2_451_545`.
    #[test]
    fn the_julian_date_is_right() {
        assert_eq!(julian_date(2000, 1, 1, 12.0), 2_451_545.0);
        // And the new-moon epoch is five days and a few hours after it.
        assert!(julian_date(2000, 1, 6, 18.0) > 2_451_550.0);
    }

    /// The sun's rise and set, checked against a published almanac: London,
    /// the summer solstice, rise near 04:45 and set near 21:20 BST. The
    /// standard approximation lands within a few minutes, which is what a
    /// dashboard needs and what a test can hold to without being brittle.
    #[test]
    fn the_sun_rises_and_sets_near_the_almanac() {
        // 21 June is day 173 of a non-leap year; London 51.5N 0.1W, +1 BST.
        let (rise, set) = sunrise_sunset(51.5, -0.1, 173.0, 1.0).expect("a solstice sunrise");
        let rise_minutes = (rise * 60.0).round() as i32;
        let set_minutes = (set * 60.0).round() as i32;
        assert!(
            (rise_minutes - (4 * 60 + 45)).abs() <= 10,
            "rise {rise_minutes} is not near 04:45"
        );
        assert!(
            (set_minutes - (21 * 60 + 20)).abs() <= 10,
            "set {set_minutes} is not near 21:20"
        );
        assert!(set > rise, "the set follows the rise");
    }

    /// At the poles in midsummer the sun does not set, and a sunrise would be
    /// a lie: the panel says nothing rather than inventing one.
    #[test]
    fn the_polar_day_has_no_sunrise_to_report() {
        // 78N, 21 June: the sun stays up.
        assert!(sunrise_sunset(78.0, 0.0, 173.0, 0.0).is_none());
        // And the equator at the equinoxes still has one.
        assert!(sunrise_sunset(0.0, 0.0, 80.0, 0.0).is_some());
    }

    /// The clock and span say it the way a person does.
    #[test]
    fn the_times_are_said_the_way_someone_says_them() {
        assert_eq!(format_clock(7.2), "07:12");
        assert_eq!(format_clock(21.333), "21:20");
        // Past midnight folds into the small hour it is.
        assert_eq!(format_clock(24.5), "00:30");
        assert_eq!(format_span(9.6), "9h 36m");
        assert_eq!(format_span(0.5), "0h 30m");
    }

    /// Every phase glyph must measure the width it actually draws, the same
    /// guard the weather marks carry: an emoji that measures one and draws two
    /// shunts every column after it sideways.
    #[test]
    fn every_moon_phase_has_a_predictable_display_width() {
        use unicode_width::UnicodeWidthStr;
        for phase in MoonPhase::ALL {
            let mark = phase.mark();
            let width = UnicodeWidthStr::width(mark);
            assert_eq!(
                width, 2,
                "{phase:?} mark `{mark}` measures {width}; a glyph that measures \
                 one and draws two breaks every column after it"
            );
            assert!(!phase.name().is_empty(), "{phase:?} needs a name");
        }
    }

    /// A panel with a position shows the sun; one without shows the moon and
    /// says what is missing.
    #[test]
    fn the_sun_appears_only_with_a_position() {
        let with = SkyPanel::at(
            SkyConfig {
                latitude: Some(51.5),
                longitude: Some(-0.1),
            },
            &jiff::ZonedDateTime::now(),
        );
        assert!(with.shown.sun.is_some(), "a position brings the sun");

        let without = SkyPanel::at(
            SkyConfig {
                latitude: None,
                longitude: None,
            },
            &jiff::ZonedDateTime::now(),
        );
        assert!(without.shown.sun.is_none(), "no position, no sun");
        // The moon is computed either way — it needs no position — so the
        // only thing the position changes is whether the sun is there.
        assert!(
            with.shown.moon == without.shown.moon,
            "the moon is the same"
        );
    }
}
