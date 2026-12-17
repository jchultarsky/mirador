//! Preferences changed from the UI, remembered across restarts.
//!
//! mirador never *reserialises* its config — a round trip through `toml` would
//! discard every comment in it — so a setting changed with a keystroke has
//! nowhere obvious to go unless it is worth the surgery [`crate::layout_edit`]
//! does for `[layout]`. The watchlist answered this first by
//! keeping symbols in a data file of their own; this is the same answer
//! generalised, and the config's role is unchanged — it *seeds*, and this file
//! records where you have moved since.
//!
//! Every field is optional and absent means "no opinion, use the config". So a
//! state file listing one preference overrides exactly one, an empty one
//! overrides nothing, and deleting it puts everything back to what the config
//! says. That last property is the point: there must be an obvious way to undo
//! a preference you cannot remember setting.
//!
//! Deliberately *not* here: anything that belongs to `[layout]` — which panels
//! exist and how wide they are. Those are written back to the config itself by
//! [`crate::layout_edit`], because `[layout]` is the part of the config people
//! actually read and curate, and a state file shadowing it would leave the
//! config describing a dashboard nobody is looking at. Preferences have no such
//! problem: nobody keeps their preferred sort order under version control.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The persisted preferences, all optional.
///
/// **Unknown keys are ignored rather than refused**, which is a departure from
/// every other file mirador parses and is deliberate. Elsewhere
/// `deny_unknown_fields` earns its place by catching a typo in something a
/// person wrote; nobody writes this file by hand, so there is no typo to catch
/// and the strictness bought nothing.
///
/// What it cost was real. This struct gained fields at 0.9.0 and again at
/// 0.15.0, and `deny_unknown_fields` meant a file written by the newer version
/// made the older one discard **all** of it — theme, sort order, units and
/// pomodoro lengths — rather than just the key it did not recognise. Two
/// mirador versions on one synced config directory is enough to hit it.
///
/// Ignoring the key is strictly less loss: an older binary would drop the
/// unknown value on its next save either way, and now it stops dropping the
/// other nine with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    /// `u` in the weather panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weather_units: Option<String>,
    /// `u` in the temperature panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature_units: Option<String>,
    /// `s` in the task panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo_sort: Option<String>,
    /// `c` in the task panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo_show_completed: Option<bool>,
    /// `s` in the clock panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clocks_show_seconds: Option<bool>,
    /// `h` in the clock panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clocks_twelve_hour: Option<bool>,
    /// `l` in the host panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_show_logo: Option<bool>,
    /// `f` in the agenda panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agenda_file: Option<String>,
    /// `L` in the weather panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weather_location: Option<String>,
    /// `+` and `-` in the pomodoro panel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pomodoro_focus_minutes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pomodoro_short_break_minutes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pomodoro_long_break_minutes: Option<u64>,
    /// `t` in the dashboard.
    ///
    /// A theme name and not a set of colours: the picker offers names, and
    /// storing the resolved palette would freeze a copy of a theme file the
    /// user can still edit.
    ///
    /// This is the one preference with an obvious case for living in the config
    /// instead — people do curate their theme. It is here anyway, because the
    /// config's `[theme]` may be an inline table rather than a name, and
    /// swapping a whole table for a scalar is a textual edit far more likely to
    /// mangle a config than the single-line `[layout]` rewrites are. The user
    /// who wants it in the config can still write it there; this only records
    /// that they pressed `t`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

impl UiState {
    /// The preferences a config expresses, used as the baseline to compare
    /// against.
    ///
    /// Must be taken from the config **as loaded from disk**, before
    /// [`crate::config::Config::apply_state`] has folded any remembered values
    /// into it —
    /// otherwise the baseline already contains last session's changes and
    /// nothing can ever be seen to differ from it.
    ///
    /// Values are normalised the way the panels normalise them, so a config
    /// holding a sort mode in some other spelling does not read as a change the
    /// user made.
    pub fn from_config(config: &crate::config::Config) -> Self {
        let sort = config
            .todo
            .sort
            .parse::<crate::task::SortMode>()
            .unwrap_or_default();
        Self {
            weather_units: Some(if config.weather.units == "metric" {
                "metric".into()
            } else {
                "imperial".into()
            }),
            temperature_units: Some(if config.temperature.units == "fahrenheit" {
                "fahrenheit".into()
            } else {
                "celsius".into()
            }),
            todo_sort: Some(sort.label().to_string()),
            todo_show_completed: Some(config.todo.show_completed),
            clocks_show_seconds: Some(config.clocks.show_seconds),
            clocks_twelve_hour: Some(config.clocks.twelve_hour),
            host_show_logo: Some(config.host.show_logo),
            // Resolved the same way the panel resolves it, not read raw from
            // the config. The panel reports the *resolved* path, and a baseline
            // in different terms is not a baseline: with `[agenda].file`
            // commented out — which is the shipped default — the raw value is
            // `None`, the panel reports a real path, they differ, and the
            // resolved default was written to the state file on the first
            // keystroke anywhere in the dashboard. After which setting
            // `[agenda].file` in the config did nothing, because the state file
            // outranks it.
            //
            // That is invariant 17's first wrong version, arrived at again by a
            // different route: the rule is not only "compare against the
            // config", it is "compare against the config *as the panel sees
            // it*".
            agenda_file: config
                .agenda_path()
                .ok()
                .map(|path| path.display().to_string()),
            weather_location: Some(config.weather.location.clone()),
            pomodoro_focus_minutes: Some(config.pomodoro.focus_minutes),
            pomodoro_short_break_minutes: Some(config.pomodoro.short_break_minutes),
            pomodoro_long_break_minutes: Some(config.pomodoro.long_break_minutes),
            // `None` when the config carries an inline `[theme]` table, which
            // is right: such a config names no theme, so *any* name the picker
            // returns is a change from it.
            theme: config.theme.name.clone(),
        }
    }

    /// Drop every field that matches `baseline`, keeping only real changes.
    ///
    /// This is what makes a preference retractable. Panels report their current
    /// values unconditionally and the comparison happens here, in one place, so
    /// setting a value back to what the config says *removes* it from the file
    /// rather than leaving the old change asserted forever.
    ///
    /// Panels used to do the comparison themselves against the value they were
    /// constructed with. That is subtly different and wrong: after
    /// `apply_state`, a panel is built from the *remembered* value, so once a
    /// preference had been changed the panel could never again see it as equal
    /// to the config's — and writing nothing left the previous entry standing.
    #[must_use]
    pub fn only_changes_from(mut self, baseline: &Self) -> Self {
        macro_rules! keep_if_changed {
            ($($field:ident),+ $(,)?) => {
                $(if self.$field == baseline.$field {
                    self.$field = None;
                })+
            };
        }
        keep_if_changed!(
            weather_units,
            temperature_units,
            weather_location,
            agenda_file,
            todo_sort,
            todo_show_completed,
            clocks_show_seconds,
            clocks_twelve_hour,
            host_show_logo,
            pomodoro_focus_minutes,
            pomodoro_short_break_minutes,
            pomodoro_long_break_minutes,
            theme,
        );
        self
    }
    /// Read the state file, treating a missing one as no preferences.
    ///
    /// A *corrupt* one is also treated as no preferences rather than as a
    /// startup failure. This file is written by the program, not by a person,
    /// so a parse error here is mirador's fault or a half-written file — and
    /// refusing to start a dashboard over a remembered sort order would be a
    /// wildly disproportionate response. The config, which a person does edit,
    /// keeps its strict parsing precisely because that error *is* actionable.
    ///
    /// So is one in a newer [`format`](crate::store::check_format), for the
    /// same reason; [`UiState::save`] then declines to write over it, so
    /// going back to the newer mirador finds its preferences where it left
    /// them.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        if crate::store::check_format(&raw, path, FORMAT).is_err() {
            return Self::default();
        }
        toml::from_str(&raw).unwrap_or_default()
    }

    /// Write atomically; see [`crate::store::write_versioned`].
    pub fn save(&self, path: &Path) -> Result<()> {
        let body = toml::to_string_pretty(self).context("serialising ui state")?;
        crate::store::write_versioned(
            path,
            "# mirador remembers preferences you changed from the keyboard here.\n\
             # Config seeds these; this file records where you moved since.\n\
             # Safe to delete: everything falls back to your config.",
            FORMAT,
            &body,
        )
    }
}

/// The [`format`](crate::store::check_format) of the state file.
const FORMAT: u32 = 1;

/// Where the state file lives, beside the tasks and notes.
pub fn default_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state.toml")
}

/// Put the remembered preferences aside, so the config gets its say back.
///
/// Returns where the old file went, or `None` if there was nothing to move.
///
/// This exists because resetting the config alone does not reset the
/// dashboard (#153). Remembered preferences are *deltas against the config*
/// and they outrank it, so restoring the file and leaving them in place means
/// the deltas are still measured against a config that is no longer there —
/// the baseline moves and the overrides do not. Someone who had only ever
/// changed their theme reset their config and saw an identical dashboard,
/// which reads as the command having done nothing.
///
/// Moved rather than deleted, even though this file's own header says it is
/// safe to delete. That is advice to a person who knows what they are doing,
/// not a licence for the program to throw away a setting somebody spent time
/// choosing.
pub fn clear(path: &Path) -> Result<Option<PathBuf>> {
    crate::store::move_aside(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;

    /// #344: a newer mirador's preferences are not applied by an older one,
    /// which might misread them, and are not written over either, so going
    /// back to the newer version finds them where it left them.
    #[test]
    fn a_newer_state_file_is_neither_read_nor_written_over() {
        let dir = TempDir::new("state-newer");
        let path = default_path(&dir);
        let newer = "format = 2\ntodo_sort = \"due\"\n";
        std::fs::write(&path, newer).unwrap();

        assert_eq!(UiState::load(&path), UiState::default());
        let ours = UiState {
            todo_sort: Some("priority".into()),
            ..UiState::default()
        };
        assert!(ours.save(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }

    /// The format is written, and the file it is written in is read back.
    #[test]
    fn a_state_file_says_its_format_and_reads_back() {
        let dir = TempDir::new("state-format");
        let path = default_path(&dir);
        let state = UiState {
            todo_sort: Some("due".into()),
            ..UiState::default()
        };
        state.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\n\nformat = 1\n\n"), "{text}");
        assert_eq!(UiState::load(&path), state);
    }

    /// #153: resetting the config alone left this file in place, and it
    /// outranks the config — so the preferences were applied straight back
    /// over the freshly restored file and the dashboard looked untouched.
    #[test]
    fn clearing_moves_the_file_aside_rather_than_destroying_it() {
        let dir = TempDir::new("clear");

        let path = default_path(&dir);
        let state = UiState {
            theme: Some("nord".into()),
            ..UiState::default()
        };
        state.save(&path).expect("saves");

        let moved = clear(&path).expect("clears").expect("there was a file");
        assert!(!path.exists(), "the state file must be gone after a clear");
        assert!(
            moved.exists(),
            "and its contents kept at {}",
            moved.display()
        );
        assert!(
            std::fs::read_to_string(&moved)
                .expect("readable")
                .contains("nord"),
            "the preference itself has to survive in the copy"
        );

        // And what mirador would load next time is the config's say, nothing
        // else — which is the whole point of the reset.
        assert_eq!(
            UiState::load(&path),
            UiState::default(),
            "a cleared state must express no opinion at all"
        );
    }

    /// Clearing when there is nothing to clear is a normal outcome, not an
    /// error: plenty of people reset a config having never pressed a key that
    /// records anything.
    #[test]
    fn clearing_nothing_is_not_a_failure() {
        let dir = TempDir::new("clear-none");

        assert!(
            clear(&default_path(&dir)).expect("no error").is_none(),
            "an absent state file reports nothing moved"
        );
    }

    /// Two resets must not lose the first set of preferences, the same way two
    /// config resets do not clobber the first backup.
    #[test]
    fn a_second_clear_does_not_overwrite_the_first_copy() {
        let dir = TempDir::new("clear-two");

        let path = default_path(&dir);
        UiState {
            theme: Some("nord".into()),
            ..UiState::default()
        }
        .save(&path)
        .expect("saves");
        let first = clear(&path).expect("clears").expect("a file");

        UiState {
            theme: Some("dracula".into()),
            ..UiState::default()
        }
        .save(&path)
        .expect("saves again");
        let second = clear(&path).expect("clears").expect("a file");

        assert_ne!(first, second, "the second copy needs its own name");
        assert!(
            std::fs::read_to_string(&first)
                .expect("readable")
                .contains("nord"),
            "the first copy must still hold the first preferences"
        );
    }

    fn dir(name: &str) -> (PathBuf, TempDir) {
        let dir = TempDir::new(&format!("state-{name}"));
        (dir.join("state.toml"), dir)
    }

    #[test]
    fn a_missing_file_means_no_preferences() {
        let (path, _g) = dir("missing");
        assert_eq!(UiState::load(&path), UiState::default());
    }

    #[test]
    fn preferences_survive_a_save_and_reload() {
        let (path, _g) = dir("roundtrip");
        let state = UiState {
            weather_units: Some("metric".into()),
            temperature_units: Some("fahrenheit".into()),
            weather_location: Some("Lisbon, Portugal".into()),
            agenda_file: Some("/tmp/work.ics".into()),
            todo_sort: Some("due".into()),
            todo_show_completed: Some(true),
            clocks_show_seconds: Some(false),
            clocks_twelve_hour: Some(true),
            host_show_logo: Some(false),
            pomodoro_focus_minutes: Some(30),
            pomodoro_short_break_minutes: Some(7),
            pomodoro_long_break_minutes: Some(20),
            theme: Some("nord".into()),
        };
        state.save(&path).unwrap();
        assert_eq!(UiState::load(&path), state);
    }

    #[test]
    fn only_what_was_set_is_written() {
        let (path, _g) = dir("sparse");
        let state = UiState {
            weather_units: Some("metric".into()),
            ..UiState::default()
        };
        state.save(&path).unwrap();

        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("weather_units"));
        assert!(
            !raw.contains("todo_sort"),
            "an untouched preference must not be written, or deleting the file \
             would be the only way to go back to the config:\n{raw}"
        );
    }

    #[test]
    fn a_corrupt_file_is_ignored_rather_than_refusing_to_start() {
        let (path, _g) = dir("corrupt");
        std::fs::write(&path, "this is not toml =").unwrap();
        assert_eq!(
            UiState::load(&path),
            UiState::default(),
            "mirador writes this file; a parse error is its own fault and no \
             reason to refuse to open a dashboard"
        );
    }

    /// A key from a newer mirador costs that key and nothing else.
    ///
    /// This used to assert the opposite: `deny_unknown_fields` rejected the
    /// whole file, so one unrecognised key discarded every preference in it.
    /// That was recorded as deliberate, and it was the wrong call for a file
    /// mirador writes itself — the struct gained fields at 0.9.0 and 0.15.0, so
    /// anyone running two versions against one config directory lost the lot,
    /// twice. Settled under Phase 4, where the promise being made is that a
    /// data file keeps working.
    #[test]
    fn a_key_from_a_newer_version_costs_only_that_key() {
        let (path, _g) = dir("unknown-key");
        std::fs::write(
            &path,
            "weather_units = \"metric\"\ntodo_sort = \"due\"\nfuture_thing = 3\n",
        )
        .unwrap();

        let loaded = UiState::load(&path);
        assert_eq!(
            loaded.weather_units.as_deref(),
            Some("metric"),
            "a preference the older binary understands must survive"
        );
        assert_eq!(loaded.todo_sort.as_deref(), Some("due"));
        assert_ne!(
            loaded,
            UiState::default(),
            "one unknown key must not empty the file"
        );
    }

    /// The real shape of the problem, rather than an invented key: a file
    /// carrying every field 0.15.0 added, read by something that predates them.
    #[test]
    fn the_fields_added_after_0_9_0_do_not_cost_the_ones_before_them() {
        let (path, _g) = dir("version-skew");
        std::fs::write(
            &path,
            "weather_units = \"imperial\"\n\
             theme = \"nord\"\n\
             agenda_file = \"/tmp/x.ics\"\n\
             weather_location = \"Boston\"\n\
             something_from_1_2_0 = true\n",
        )
        .unwrap();

        let loaded = UiState::load(&path);
        assert_eq!(loaded.weather_units.as_deref(), Some("imperial"));
        assert_eq!(loaded.theme.as_deref(), Some("nord"));
    }

    #[test]
    fn saving_creates_the_directory_if_it_is_not_there_yet() {
        let (path, _g) = dir("mkdir");
        let nested = path.parent().unwrap().join("deeper").join("state.toml");
        UiState {
            todo_show_completed: Some(true),
            ..UiState::default()
        }
        .save(&nested)
        .unwrap();
        assert!(nested.exists());
    }

    /// It checked for `state.toml.tmp`, a name `write_atomic` stopped using
    /// when its temporaries became unique per write — so it passed whatever
    /// was left behind. It reads the folder now.
    #[test]
    fn a_save_leaves_no_temp_file_behind() {
        let (path, _g) = dir("tmp");
        UiState {
            todo_sort: Some("title".into()),
            ..UiState::default()
        }
        .save(&path)
        .unwrap();
        let left = crate::store::testing::leftovers(path.parent().expect("a folder"));
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    /// A config with known preference values to diff against.
    fn baseline_config() -> crate::config::Config {
        let mut config = crate::config::Config::default();
        config.weather.units = "imperial".into();
        config.todo.sort = "smart".into();
        config.todo.show_completed = false;
        config.clocks.show_seconds = true;
        config.pomodoro.focus_minutes = 25;
        config
    }

    /// The baseline has to be the config *as the panel sees it*, not as it is
    /// written. `[agenda].file` ships commented out, so the raw value is `None`
    /// while the panel reports a resolved path — they differ, and the resolved
    /// default was written to the state file on the first keystroke anywhere.
    /// After that, setting `[agenda].file` in the config did nothing at all,
    /// because the state file outranks it.
    ///
    /// That is invariant 17's first wrong version reached by a new route, in a
    /// field added long after the invariant was written. The rule is not only
    /// "compare against the config" — it is "compare against the config in the
    /// same terms the panel will report".
    #[test]
    fn an_untouched_default_config_records_nothing() {
        let config = crate::config::Config::default();
        let baseline = UiState::from_config(&config);

        // Exactly what the panels report when nobody has changed anything: the
        // config's own values, resolved the way the panels resolve them.
        let reported = UiState {
            agenda_file: config
                .agenda_path()
                .ok()
                .map(|path| path.display().to_string()),
            ..baseline.clone()
        };

        assert_eq!(
            reported.only_changes_from(&baseline),
            UiState::default(),
            "a dashboard nobody has touched wrote something to its state file"
        );
    }

    /// `an_untouched_default_config_records_nothing` cannot see this field.
    /// A default config carries an inline `[theme]` table and so names no
    /// theme, which leaves baseline and reported both `None` — equal whether
    /// or not `theme` is in `only_changes_from`'s list. So the case is made
    /// here explicitly, with a name on both sides.
    ///
    /// Worth the separate test: that list is hand-written, and a field left out
    /// of it is a preference that can be set once and never retracted.
    #[test]
    fn a_theme_matching_the_config_is_not_recorded() {
        let baseline = UiState {
            theme: Some("nord".into()),
            ..UiState::default()
        };
        let reported = UiState {
            theme: Some("nord".into()),
            ..UiState::default()
        };
        assert_eq!(
            reported.only_changes_from(&baseline).theme,
            None,
            "picking the theme the config already names must retract the entry"
        );

        let moved = UiState {
            theme: Some("gruvbox".into()),
            ..UiState::default()
        };
        assert_eq!(
            moved.only_changes_from(&baseline).theme,
            Some("gruvbox".into()),
            "a theme that differs from the config must be remembered"
        );
    }

    #[test]
    fn a_preference_toggled_back_is_forgotten() {
        // The bug this whole mechanism was rebuilt around. Panels used to
        // compare against the value they were *built* with — but after
        // `apply_state` that is the remembered value, so once a preference had
        // been changed the panel could never see it as equal to the config's
        // again. Writing nothing then left the old entry standing, and the
        // state file went on asserting a change the user had undone.
        let baseline = UiState::from_config(&baseline_config());

        // Changed: recorded.
        let changed = UiState {
            weather_units: Some("metric".into()),
            ..baseline.clone()
        }
        .only_changes_from(&baseline);
        assert_eq!(changed.weather_units.as_deref(), Some("metric"));

        // Changed back: not recorded, which is what lets the file shrink again.
        let reverted = baseline.clone().only_changes_from(&baseline);
        assert_eq!(reverted, UiState::default());
        assert_eq!(
            reverted.weather_units, None,
            "pressing `u` twice must leave nothing behind"
        );
    }

    #[test]
    fn the_baseline_ignores_how_the_config_spelled_a_sort_mode() {
        // A config holding an unparsable sort falls back to the default, and the
        // panel reports the default's label — so the baseline has to normalise
        // the same way or an untouched panel reads as a change on every start.
        let mut config = baseline_config();
        config.todo.sort = "nonsense".into();
        let baseline = UiState::from_config(&config);

        let reported = UiState {
            todo_sort: Some(crate::task::SortMode::default().label().to_string()),
            ..baseline.clone()
        };
        assert_eq!(
            reported.only_changes_from(&baseline).todo_sort,
            None,
            "the default sort must not look like a user choice"
        );
    }

    #[test]
    fn only_the_field_that_moved_is_kept() {
        let baseline = UiState::from_config(&baseline_config());
        let current = UiState {
            pomodoro_focus_minutes: Some(40),
            ..baseline.clone()
        };
        let kept = current.only_changes_from(&baseline);

        assert_eq!(kept.pomodoro_focus_minutes, Some(40));
        assert_eq!(
            kept.pomodoro_short_break_minutes, None,
            "an untouched field must not be pinned by a neighbour changing"
        );
        assert_eq!(kept.weather_units, None);
        assert_eq!(kept.todo_sort, None);
    }

    #[test]
    fn a_remembered_preference_reaches_the_config_a_panel_is_built_from() {
        // The whole point, end to end: what a panel wrote must come back as the
        // value the next run's panels are constructed with.
        let mut config = crate::config::Config::default();
        config.weather.units = "imperial".into();
        config.todo.sort = "smart".into();
        config.pomodoro.focus_minutes = 25;

        config.apply_state(&UiState {
            weather_units: Some("metric".into()),
            todo_sort: Some("due".into()),
            pomodoro_focus_minutes: Some(40),
            ..UiState::default()
        });

        assert_eq!(config.weather.units, "metric");
        assert_eq!(config.todo.sort, "due");
        assert_eq!(config.pomodoro.focus_minutes, 40);
    }

    #[test]
    fn an_absent_preference_leaves_the_config_alone() {
        let mut config = crate::config::Config::default();
        config.weather.units = "imperial".into();
        config.apply_state(&UiState::default());
        assert_eq!(
            config.weather.units, "imperial",
            "an empty state file must change nothing, or deleting it would not \
             be a way back to the config"
        );
    }

    #[test]
    fn a_preference_that_no_longer_parses_is_dropped_rather_than_applied() {
        let mut config = crate::config::Config::default();
        config.weather.units = "imperial".into();
        config.todo.sort = "smart".into();

        // Both plausible in a file written by a future or a broken build.
        config.apply_state(&UiState {
            weather_units: Some("kelvin".into()),
            todo_sort: Some("by-vibes".into()),
            ..UiState::default()
        });

        assert_eq!(config.weather.units, "imperial");
        assert_eq!(config.todo.sort, "smart");
        config
            .validate()
            .expect("a junk state file must not produce a config that fails validation");
    }

    #[test]
    fn a_hand_edited_duration_is_clamped_into_range() {
        let mut config = crate::config::Config::default();
        config.apply_state(&UiState {
            pomodoro_focus_minutes: Some(0),
            pomodoro_long_break_minutes: Some(99_999),
            ..UiState::default()
        });

        assert_eq!(
            config.pomodoro.focus_minutes, 1,
            "zero would spin the timer"
        );
        assert_eq!(
            config.pomodoro.long_break_minutes,
            crate::widgets::pomodoro::MAX_MINUTES
        );
        config
            .validate()
            .expect("clamped durations must still satisfy validation");
    }

    #[test]
    fn the_written_file_says_how_to_get_rid_of_it() {
        let (path, _g) = dir("comment");
        UiState {
            todo_sort: Some("due".into()),
            ..UiState::default()
        }
        .save(&path)
        .unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(
            raw.contains("Safe to delete"),
            "someone finding this file must be told how to undo it:\n{raw}"
        );
    }
}
