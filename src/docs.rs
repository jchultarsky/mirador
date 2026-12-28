//! Checks that the working notes still describe the program.
//!
//! `CLAUDE.md` is the file the next session reads cold, and it has no compiler.
//! Six claims in it went stale in a single day — a released version six
//! releases behind, an issue described as open for a day after it closed
//! (twice), a soak result denied after it had happened, a terminal capability
//! called untestable after it had been tested. Every one was corrected by hand,
//! and correcting them by hand is what let the next one through.
//!
//! **This module does not check prose, and cannot.** "No soak has crossed a
//! real midnight" is a sentence about the world; nothing here can know. What it
//! checks is the part of the notes that *names things in the repository*, where
//! staleness is a mechanical fact:
//!
//! - a test cited by name that no longer exists,
//! - the released version disagreeing with the manifest,
//! - a source path that has been moved or deleted.
//!
//! That is a minority of what can rot, and saying so matters more than the
//! coverage: a guard that looks total and is not would make the untested
//! sentences feel checked. Treat a green run as "the names are real", nothing
//! further.

use std::path::{Path, PathBuf};

/// A file in the repository, named from its root, read at test time with its
/// line endings normalised.
///
/// The one door every test that reads a repository file *at run time* goes
/// through — the notes, the README, the CHANGELOG, the plugin protocol
/// document, and every source file [`source_files`] walks. There were four
/// hand-written copies of this until 2026-10-08, one of them in another
/// module, and one statement of why they normalise.
///
/// Files taken in at *compile time* do not come through here. `main.rs`
/// reads its own source with `include_str!`, and `prompt.rs` the sources of
/// the three panels that open prompts; `layout_edit` reads the shipped config
/// that way, and other tests read that config as `config::DEFAULT_CONFIG`
/// and the bundled themes as `themes::BUNDLED`, the copies the binary
/// carries. `include_str!` keeps whatever line endings are on disk too, so a
/// test of that kind that splits or compares by line normalises for itself,
/// as `layout_edit`'s sweep and `keymap`'s shipped-config test do.
///
/// Why: `read_to_string` hands back whatever line endings are on disk. A
/// checkout made through git is LF everywhere since `.gitattributes` asked for
/// it, but that binds git and nothing else: a packager's tarball, or a
/// checkout with its own settings, can still be CRLF, and a naive comparison
/// would then fail there and nowhere else. The same trap, met through
/// `include_str!`, has already cost this repository one confusing CI failure;
/// see the `layout_edit` sweep.
///
/// A file that cannot be read panics with its path. A test reading nothing
/// would pass for the wrong reason.
pub(crate) fn repo_text(name: &str) -> String {
    read(&Path::new(env!("CARGO_MANIFEST_DIR")).join(name))
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// Every `.rs` file under `dir`, a directory named from the repository root,
/// as its path relative to `dir` and its text, in path order.
///
/// The one walker every test that sweeps the source goes through. There were
/// five, and they disagreed about the one thing that matters in a guard: three
/// returned quietly on a directory they could not read and two panicked. The
/// quiet ones found nothing, and a sweep that finds nothing passes any check
/// that asks only that what it found was allowed — which is the test that
/// cannot fail, arrived at through a typo in a path. This one panics instead.
pub(crate) fn source_files(dir: &str) -> Vec<(PathBuf, String)> {
    fn walk(root: &Path, dir: &Path, into: &mut Vec<(PathBuf, String)>) {
        let entries =
            std::fs::read_dir(dir).unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()));
        for entry in entries {
            let path = entry
                .unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()))
                .path();
            if path.is_dir() {
                walk(root, &path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let relative = path
                    .strip_prefix(root)
                    .expect("a walked file stays below where the walk began")
                    .to_path_buf();
                into.push((relative, read(&path)));
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    files.sort();
    files
}

/// The notes.
fn notes() -> String {
    repo_text("CLAUDE.md")
}

/// The README.
fn readme() -> String {
    repo_text("README.md")
}

/// The number a word in the README spells, `one` to `twenty` or in digits.
///
/// Twenty is as far as a count of widgets is going to need: the dashboard has
/// twenty, and a sentence that has to spell out twenty-one can grow this.
fn spelled_number(word: &str) -> Option<usize> {
    const WORDS: [&str; 20] = [
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    // A hyphenated compound like "twenty-one" is the sum of its parts, so a
    // count past twenty can be spelled the way the prose spells it.
    if let Some((tens, ones)) = word.split_once('-') {
        let tens = WORDS.iter().position(|s| s.eq_ignore_ascii_case(tens))? + 1;
        let ones = WORDS.iter().position(|s| s.eq_ignore_ascii_case(ones))? + 1;
        return Some(tens + ones);
    }
    WORDS
        .iter()
        .position(|spelled| spelled.eq_ignore_ascii_case(word))
        .map(|index| index + 1)
        .or_else(|| word.parse().ok())
}

/// The individual keys a `Binding::key` label or a README key cell names.
///
/// Both sides spell a list of keys in prose — `j / k`, `+/-`, `0-9 . + - * /`,
/// `` `1` – `9` ``, `` `Enter` or `=` `` — and the comparison has to be between
/// the keys, not the prose. `/` is both a separator and a key, which is why
/// ` / ` with spaces is split first and a lone `/` afterwards is kept.
fn key_tokens(label: &str) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for group in label.split(" / ") {
        for piece in group.split_whitespace() {
            let pieces: Vec<&str> = if piece.len() > 1 && piece.contains('/') {
                piece.split('/').collect()
            } else {
                vec![piece]
            };
            for raw in pieces {
                if raw.is_empty() || raw == "or" {
                    continue;
                }
                let token = match raw.replace('–', "-").as_str() {
                    "Enter" | "↵" => "↵".to_string(),
                    "Space" | "space" => "space".to_string(),
                    "PageUp" => "PgUp".to_string(),
                    "PageDown" => "PgDn".to_string(),
                    other => other.to_string(),
                };
                out.insert(token);
            }
        }
    }
    out
}

/// The keys named in one README table cell: every backtick span, with
/// `` `X`–`Y` `` ranges joined back into `X-Y` before splitting.
fn readme_cell_keys(cell: &str) -> std::collections::BTreeSet<String> {
    // Only an en dash joins a range: `` `0`–`9` `` is one key, `` `+` `-` ``
    // is two, and the minus key is spelled with the same character as the
    // ASCII range dash — so the ASCII form is never treated as a range here.
    let mut joined = cell.to_string();
    for dash in ["`–`", "` – `"] {
        joined = joined.replace(dash, "-");
    }
    let spans: Vec<&str> = joined.split('`').skip(1).step_by(2).collect();
    key_tokens(&spans.join(" "))
}

/// The README's key tables, keyed by the panel (or `global`) each describes.
///
/// Three panels and the global keys have tables; every other panel documents
/// its keys in prose, which this cannot check. The tasks table sits under the
/// arranging heading, introduced by a sentence rather than a heading of its
/// own, so it is found by that sentence.
fn readme_key_tables() -> std::collections::BTreeMap<&'static str, Vec<String>> {
    let text = readme();
    let mut tables: std::collections::BTreeMap<&'static str, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut heading = String::new();
    let mut intro = String::new();
    for line in text.lines() {
        if line.starts_with('#') {
            heading = line.trim_start_matches('#').trim().to_string();
            intro.clear();
            continue;
        }
        if line.starts_with("| `") {
            let cell = line
                .trim_start_matches('|')
                .split('|')
                .next()
                .unwrap_or("")
                .trim();
            let which = match (heading.as_str(), intro.as_str()) {
                ("Pomodoro", _) => "pomodoro",
                ("Calculator", _) => "calculator",
                ("Keys", _) => "global",
                (_, "In the task panel:") => "todo",
                _ => continue,
            };
            tables.entry(which).or_default().push(cell.to_string());
        } else if !line.trim().is_empty() && !line.starts_with('|') {
            intro = line.trim().to_string();
        }
    }
    tables
}

/// Every `.rs` file under `src/`, concatenated.
fn sources() -> String {
    let mut all = String::new();
    for (_, text) in source_files("src") {
        all.push_str(&text);
        all.push('\n');
    }
    all
}

/// Backticked `snake_case` names in the notes long enough to be test names.
///
/// Four underscores is the discriminator, and it is empirical rather than
/// principled: test names in this repository are sentences
/// (`a_layout_missing_widgets_is_not_advertised_anywhere`) while config keys
/// and ordinary functions are not (`refresh_secs`, `write_atomic`,
/// `free_backup_path`). Measured over the whole file when this was written, it
/// selected twenty-one names, twenty of which were tests and one of which was
/// a test that had been renamed — which is the case this exists to catch.
fn cited_test_names(notes: &str) -> Vec<String> {
    let mut found = Vec::new();
    for chunk in notes.split('`').skip(1).step_by(2) {
        let looks_like_a_name = !chunk.is_empty()
            && chunk.starts_with(|c: char| c.is_ascii_lowercase())
            && chunk
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if looks_like_a_name && chunk.matches('_').count() >= 4 {
            found.push(chunk.to_string());
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Repository paths the notes cite in backticks.
fn cited_paths(notes: &str) -> Vec<PathBuf> {
    let roots = ["src/", "assets/", "docs/", ".github/"];
    let mut found = Vec::new();
    for chunk in notes.split('`').skip(1).step_by(2) {
        if roots.iter().any(|r| chunk.starts_with(r))
            && chunk
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
        {
            found.push(PathBuf::from(chunk));
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test named in the notes has to exist.
    ///
    /// This is the failure with the longest history here. The news panel
    /// section claimed four commitments were tested when two were not, and said
    /// "there is a test whose failure message says so" about a test nobody had
    /// written. A citation is a claim, and this is the one kind of claim in
    /// that file which can be checked.
    #[test]
    fn every_test_the_notes_name_still_exists() {
        let sources = sources();
        let missing: Vec<String> = cited_test_names(&notes())
            .into_iter()
            .filter(|name| !sources.contains(&format!("fn {name}")))
            .collect();

        assert!(
            missing.is_empty(),
            "CLAUDE.md names {} test(s) that do not exist: {missing:?}\n\n\
             Either the test was renamed and the notes still cite the old name, \
             or the claim around it was never true. Fix whichever it is — do not \
             delete the citation to make this pass, because the sentence around \
             it is asserting that something is pinned.\n\n\
             If one of these is not a test at all but a long snake_case name \
             this check mistook for one, rename it in the notes or widen the \
             filter deliberately.",
            missing.len()
        );
    }

    /// The released version in the notes has to match the manifest.
    ///
    /// That line carries a comment warning that it goes stale every release,
    /// and it went stale anyway — by six releases, on the very line that says
    /// so. A warning to a reader is not a check.
    #[test]
    fn the_released_version_in_the_notes_matches_the_manifest() {
        let notes = notes();
        let claimed = notes
            .lines()
            .find_map(|line| {
                let rest = line.strip_prefix("- **`")?;
                let (version, tail) = rest.split_once('`')?;
                tail.starts_with(" is released**")
                    .then(|| version.to_string())
            })
            .expect(
                "CLAUDE.md must carry a line of the form \"- **`X.Y.Z` is released**\"; \
                 if that housekeeping note was reworded, reword this check with it",
            );

        assert_eq!(
            claimed,
            env!("CARGO_PKG_VERSION"),
            "CLAUDE.md says {claimed} is released; Cargo.toml says {}. \
             The version bump and the note belong in the same commit.",
            env!("CARGO_PKG_VERSION")
        );
    }

    /// A source path the notes cite has to exist.
    ///
    /// **Much narrower than the other two, and worth knowing how narrow.** As
    /// written it sees only the paths the notes happen to put in backticks,
    /// which today are under `.github/`, `assets/` and `docs/` — the source
    /// files are almost always named in prose without them, so *no* `src/`
    /// path is covered. Verifying this test the first time appeared to show it
    /// working when the mutation had simply landed on a path it never reads.
    ///
    /// Kept anyway: a moved workflow or a deleted asset is exactly the change
    /// that leaves prose pointing at nothing, and it costs nothing to run.
    /// Widening it means backticking the paths in the notes, not loosening the
    /// filter here — a looser filter would start matching prose.
    #[test]
    fn every_repository_path_the_notes_cite_exists() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let missing: Vec<PathBuf> = cited_paths(&notes())
            .into_iter()
            .filter(|path| !root.join(path).exists())
            .collect();

        assert!(
            missing.is_empty(),
            "CLAUDE.md cites {} path(s) that are not there: {missing:?}\n\n\
             Something was moved or renamed and the notes were not brought along.",
            missing.len()
        );
    }

    /// Every released version has a changelog link definition.
    ///
    /// `CHANGELOG.md` uses reference-style headings — `## [1.5.0]` — which
    /// render as plain text unless a matching `[1.5.0]: <url>` sits at the foot
    /// of the file. Seven consecutive releases shipped without one, so seven
    /// version headings on GitHub read as literal brackets rather than as
    /// compare links.
    ///
    /// Nothing noticed, because the file still parsed, the release still went
    /// out, and the defect is only visible rendered. That is the shape of every
    /// entry in this module: true-looking prose that no build step reads.
    #[test]
    fn every_released_version_has_a_changelog_link() {
        let text = repo_text("CHANGELOG.md");

        let versions: Vec<String> = text
            .lines()
            .filter_map(|line| line.strip_prefix("## ["))
            .filter_map(|rest| rest.split(']').next())
            .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
            .map(str::to_string)
            .collect();
        assert!(
            versions.len() > 10,
            "only {} version headings found — the format probably changed and \
             this check has stopped looking at anything",
            versions.len()
        );

        let missing: Vec<&String> = versions
            .iter()
            .filter(|v| !text.contains(&format!("\n[{v}]: http")))
            .collect();
        assert!(
            missing.is_empty(),
            "{} released version(s) have no link definition: {missing:?}\n\n\
             Add `[X.Y.Z]: <compare url>` at the foot of CHANGELOG.md beside \
             the others. Without it the heading renders as literal brackets.",
            missing.len()
        );

        // The moving one, which is wrong rather than merely absent when stale.
        let newest = versions.first().expect("at least one version");
        assert!(
            text.contains(&format!(
                "[Unreleased]: https://github.com/jchultarsky/mirador/compare/v{newest}...HEAD"
            )),
            "[Unreleased] should compare against v{newest}, the newest release. \
             A stale one presents shipped work as unreleased, which is worse \
             than a missing link."
        );
    }

    /// Every module in `src/` appears in the architecture map.
    ///
    /// The map is the first thing a reader consults and the easiest thing to
    /// forget: it was missing `docs.rs`, `upgrade.rs` and `clipboard.rs` at
    /// once — one added by a maintainer, one by an outside contributor, one
    /// mentioned in the prose below but never in the list. None of the other
    /// checks here could see it, because a module that is absent cites no test
    /// and no path.
    ///
    /// Absence is the failure mode this file exists to catch, and it is the
    /// one that a citation-based check is structurally blind to. So this
    /// compares the map against the tree instead.
    #[test]
    fn every_module_is_named_in_the_architecture_map() {
        fn directory_entry(map: &str, directory: &str) -> String {
            let heading = format!("{directory}/");
            let mut entry = String::new();
            let mut found = false;
            for line in map.lines() {
                if line.starts_with(&heading) {
                    found = true;
                    entry.push_str(line);
                } else if found && line.starts_with(' ') {
                    entry.push(' ');
                    entry.push_str(line.trim());
                } else if found {
                    break;
                }
            }
            entry
        }

        fn names_module(entry: &str, file: &str) -> bool {
            let stem = file.strip_suffix(".rs").unwrap_or(file);
            entry
                .split(|character: char| {
                    !(character.is_ascii_alphanumeric() || matches!(character, '_' | '.'))
                })
                .any(|word| word == file || word == stem)
        }

        let notes = notes();
        let map = notes
            .split("## Architecture")
            .nth(1)
            .and_then(|rest| rest.split("```").nth(1))
            .expect("CLAUDE.md must carry an ```-fenced map under `## Architecture`");

        let mut missing = Vec::new();
        let mut inspected = 0usize;
        for (path, _) in source_files("src") {
            let relative = path.to_string_lossy().replace('\\', "/");
            if relative == "main.rs" {
                continue;
            }
            inspected += 1;

            let Some((directory, file)) = relative.split_once('/') else {
                if !map.contains(&relative) {
                    missing.push(relative);
                }
                continue;
            };
            let entry = directory_entry(map, directory);
            if entry.is_empty() || (file != "mod.rs" && !names_module(&entry, file)) {
                missing.push(relative);
            }
        }
        missing.sort();

        assert!(
            inspected > 40,
            "the architecture sweep saw only {inspected} modules; it must recurse into \
             config/, plugin/ and widgets/ rather than pass on top-level files alone"
        );

        assert!(
            missing.is_empty(),
            "the architecture map does not mention {}: {missing:?}\n\n\
             Add a line for each. The map is what a reader consults first, and \
             a module missing from it is a module they will not know exists — \
             which is exactly how three of them went unlisted at once.",
            missing.len()
        );
    }

    /// The README draws eight panels in fenced code blocks, and a box whose
    /// sides do not line up reads as a rendering fault in the program rather
    /// than a typo in the documentation — it is the first thing a reader sees
    /// of what mirador looks like.
    ///
    /// One had been wrong since #138: the news panel's footer gained
    /// `o show link` and its trailing rule was padded one cell too far, so the
    /// bottom-right corner sat a column outside the box on the project's front
    /// page for weeks. Nobody re-reads a drawing they have already approved,
    /// which is exactly the kind of claim worth pinning mechanically.
    ///
    /// Measured in display cells rather than `chars()`, the same rule the
    /// program itself draws by — see invariant 9.
    #[test]
    fn every_panel_drawing_in_the_readme_is_a_rectangle() {
        let text = readme();
        let mut inside = false;
        let mut block: Vec<&str> = Vec::new();
        let mut start = 0usize;
        let mut checked = 0usize;
        let mut faults: Vec<String> = Vec::new();

        for (number, line) in text.lines().enumerate() {
            if line.starts_with("```") {
                if inside {
                    let art: Vec<&str> = block
                        .iter()
                        .copied()
                        .filter(|l| !l.trim().is_empty() && l.chars().any(|c| "╭╰│┤├".contains(c)))
                        .collect();
                    // Two lines cannot disagree about a rectangle in any way
                    // worth reporting; a real panel drawing has a top, a
                    // bottom and something between them.
                    if art.len() > 2 {
                        checked += 1;
                        let mut widths: Vec<usize> =
                            art.iter().map(|l| crate::grid::display_width(l)).collect();
                        widths.sort_unstable();
                        widths.dedup();
                        if widths.len() > 1 {
                            faults.push(format!(
                                "the block at README.md:{start} has lines of {widths:?} cells:\n{}",
                                art.iter()
                                    .map(|l| format!("  {:>3}  {l}", crate::grid::display_width(l)))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            ));
                        }
                    }
                    inside = false;
                    block.clear();
                } else {
                    inside = true;
                    start = number + 2;
                }
            } else if inside {
                block.push(line);
            }
        }

        assert!(faults.is_empty(), "{}", faults.join("\n\n"));
        // A filter that stops selecting anything passes for the wrong reason,
        // which is the failure this whole module exists to prevent.
        assert!(
            checked >= 6,
            "only {checked} panel drawing(s) found in README.md — the filter \
             has probably stopped matching, and a check that inspects nothing \
             passes every time"
        );
    }

    /// The README's table of panel key tables names every table the code
    /// reads and every action in each, in order — the names a reader copies
    /// into their config, so a renamed action with a stale README is a
    /// config line that fails to start mirador.
    #[test]
    fn the_readme_lists_every_panel_key_table_and_action() {
        let text = readme();
        let rows: Vec<(String, Vec<String>)> = text
            .lines()
            .filter_map(|line| line.strip_prefix("| `["))
            .filter_map(|rest| rest.split_once(".keys]` | "))
            .map(|(widget, actions)| {
                let names = actions
                    .trim_end_matches(" |")
                    .split_whitespace()
                    .map(|name| name.trim_matches('`').to_string())
                    .collect();
                (widget.to_string(), names)
            })
            .collect();
        let expected: Vec<(String, Vec<String>)> = crate::widgets::KEY_SCOPES
            .iter()
            .map(|scope| {
                let listing = (scope.listing)(&crate::keymap::KeysConfig::default())
                    .expect("the defaults are valid");
                (
                    scope.widget.to_string(),
                    listing
                        .iter()
                        .map(|listed| listed.name.to_string())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(rows, expected);
    }

    /// Each widget checks its documented keys against its own `BINDINGS`, and
    /// the README's key tables were checked against nothing — the last
    /// docs-versus-code seam with no guard, after two drawings went stale in
    /// an hour. Both directions: a key the README names must be one the panel
    /// declares, and every *primary* key — the ones shown without pressing
    /// `?` — must be in the README. Extras may be left out of the README;
    /// they are aliases and expert keys, and a table that lists `Esc clear
    /// filter` beside `/ filter` is longer without being more useful.
    ///
    /// The day it was written it found the calculator accepting `.` and `=`,
    /// documented in the README, with neither in the labels `?` shows.
    #[test]
    fn every_key_table_in_the_readme_matches_the_bindings_it_describes() {
        let tables = readme_key_tables();
        let global = crate::keymap::Keymap::default();
        let todo = crate::widgets::todo::keymap(&crate::keymap::KeysConfig::default())
            .expect("the default task keys are valid");
        let pomodoro = crate::widgets::pomodoro::keymap(&crate::keymap::KeysConfig::default())
            .expect("the default pomodoro keys are valid");
        let declared: [(&str, &[crate::frame::Binding]); 4] = [
            ("global", global.bindings()),
            ("todo", todo.bindings()),
            ("pomodoro", pomodoro.bindings()),
            ("calculator", crate::widgets::calculator::TAPE_BINDINGS),
        ];
        let mut faults = Vec::new();
        for (name, bindings) in declared {
            let rows = tables
                .get(name)
                .unwrap_or_else(|| panic!("no README key table found for `{name}`"));
            assert!(
                rows.len() >= 3,
                "the `{name}` table has {} rows — the parser has stopped matching",
                rows.len()
            );

            let documented: std::collections::BTreeSet<String> = rows
                .iter()
                .flat_map(|cell| readme_cell_keys(cell))
                .collect();
            let all: std::collections::BTreeSet<String> =
                bindings.iter().flat_map(|b| key_tokens(&b.key)).collect();
            let primary: std::collections::BTreeSet<String> = bindings
                .iter()
                .filter(|b| b.primary)
                .flat_map(|b| key_tokens(&b.key))
                .collect();

            for key in documented.difference(&all) {
                faults.push(format!(
                    "README documents `{key}` for `{name}`, which declares no such key"
                ));
            }
            for key in primary.difference(&documented) {
                faults.push(format!(
                    "`{name}` advertises `{key}` in its border and the README's table omits it"
                ));
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    /// The README opens its reference to the panels by saying how many
    /// widgets there are, and nothing held that number to the code. It said
    /// "Fourteen" from the day `memory` made fourteen until well after `disk`
    /// made seventeen — through the same pass that corrected the shipped
    /// config's list of widgets, which is a count of the same thing.
    ///
    /// Only that one opening paragraph is read. A count of *some* widgets
    /// elsewhere is ordinary prose, and holding every such phrase to the total
    /// would fail on a correct sentence.
    #[test]
    fn the_readme_counts_the_widgets_there_are() {
        let text = readme();
        let intro = text
            .split_once("\n## The panels\n")
            .map(|(_, rest)| rest.trim_start())
            .and_then(|rest| rest.split("\n\n").next())
            .expect("the README has a `## The panels` section");
        let words: Vec<&str> = intro.split_whitespace().collect();
        let counts: Vec<usize> = words
            .windows(2)
            .filter(|pair| {
                pair[1]
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .eq_ignore_ascii_case("widgets")
            })
            .filter_map(|pair| spelled_number(pair[0]))
            .collect();
        assert!(
            !counts.is_empty(),
            "the paragraph opening `## The panels` no longer says how many \
             widgets there are, so this check is holding nothing: {intro:?}"
        );
        let total = crate::widgets::WIDGET_NAMES.len();
        assert!(
            counts.iter().all(|&count| count == total),
            "the README's `## The panels` says {counts:?} widgets and \
             `WIDGET_NAMES` has {total}"
        );
    }

    /// The README's widget table must list every widget the code knows, and
    /// no widget the code does not know.
    ///
    /// It drifted: `sky` reached the code, the shipped config, the architecture
    /// map and the panel count, but never got a row here, and nothing checked.
    /// The count above is held to the code, so the two could disagree without
    /// anything noticing — and did. A reference that quietly omits a widget is
    /// a reference a reader cannot trust to be complete.
    #[test]
    fn the_readme_widgets_table_lists_exactly_the_widgets() {
        let text = readme();
        let table = text
            .split_once("\n### Widgets\n")
            .and_then(|(_, rest)| rest.split_once("\n### ").map(|(t, _)| t))
            .expect("the README has a `### Widgets` section");
        let listed: Vec<&str> = table
            .lines()
            .filter_map(|line| line.strip_prefix("| `"))
            .filter_map(|rest| rest.split('`').next())
            .collect();
        let mut expected = crate::widgets::WIDGET_NAMES.to_vec();
        let mut actual = listed;
        expected.sort_unstable();
        actual.sort_unstable();
        assert_eq!(
            actual, expected,
            "the README widgets table and `WIDGET_NAMES` disagree: every \
             widget needs a row, and the table should list no other"
        );
    }

    #[test]
    fn key_tokens_split_the_way_both_sides_write_them() {
        let set = |s: &str| key_tokens(s).into_iter().collect::<Vec<_>>();
        assert_eq!(set("j / k"), ["j", "k"]);
        assert_eq!(set("+/-"), ["+", "-"]);
        assert_eq!(set("0-9 . + - * /"), ["*", "+", "-", ".", "/", "0-9"]);
        assert_eq!(set("Enter / ="), ["=", "↵"]);
        assert_eq!(set("Ctrl+←→↑↓"), ["Ctrl+←→↑↓"]);
        assert_eq!(set("PgUp / PgDn"), ["PgDn", "PgUp"]);
        let cell = |c: &str| readme_cell_keys(c).into_iter().collect::<Vec<_>>();
        assert_eq!(cell("`1` – `9`"), ["1-9"]);
        assert_eq!(cell("`0`–`9` `.`"), [".", "0-9"]);
        assert_eq!(cell("`+` `-` `*` `/`"), ["*", "+", "-", "/"]);
        assert_eq!(cell("`+` / `-`"), ["+", "-"]);
        assert_eq!(cell("`Enter` or `=`"), ["=", "↵"]);
        assert_eq!(cell("`j` / `k`, `↑` / `↓`"), ["j", "k", "↑", "↓"]);
        assert_eq!(cell("`PageUp` / `PageDown`"), ["PgDn", "PgUp"]);
        assert_eq!(cell("`Space`"), ["space"]);
    }

    /// A sweep pointed at a directory that is not there must say so, not
    /// sweep nothing. Three of the five walkers this replaced returned quietly
    /// on an unreadable directory, and one of them guarded an assertion that a
    /// sweep finding nothing satisfies.
    #[test]
    #[should_panic(expected = "reading")]
    fn a_source_sweep_of_a_missing_directory_fails_loudly() {
        source_files("src/no_such_directory");
    }

    /// The discriminator is empirical, so it is worth knowing when it stops
    /// selecting anything — a filter that matches nothing passes every time
    /// and checks nothing, which is the shape of failure this whole module
    /// exists to prevent.
    #[test]
    fn the_check_is_actually_looking_at_something() {
        let names = cited_test_names(&notes());
        assert!(
            names.len() >= 10,
            "only {} test name(s) recognised in CLAUDE.md — the filter has \
             probably stopped matching, and a check that inspects nothing \
             passes for the wrong reason: {names:?}",
            names.len()
        );
        assert!(
            !cited_paths(&notes()).is_empty(),
            "no repository paths recognised in CLAUDE.md; same concern"
        );
    }
}
