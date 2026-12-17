# CLAUDE.md — working notes for mirador

Context for anyone (human or agent) picking this repo up cold. Design rationale
that belongs to users lives in `README.md` and `CONTRIBUTING.md`; this file is
the stuff you would otherwise have to reverse-engineer from the diff.

There was a `HANDOFF.md` alongside this carrying the perishable half — where
work stopped, what was waiting on a decision. Its open items are all either
done or folded in below, so it has been deleted as it asked to be. Write
another the same way if you hand off mid-flight, and delete it the same way.

## What this is

A personal information dashboard for the terminal, in Rust + ratatui. Clock,
weather, tasks, and live system metrics in a config-driven grid. MIT licensed.
Repo: `github.com/jchultarsky/mirador`. Owner: Julian Chultarsky.

A *mirador* is a lookout — the tower you climb to see everything at once.

**Known name collision, accepted knowingly:** Project Mirador, the IIIF image
viewer. Raised before the name was chosen; not a reason to revisit it.

## The one-line pitch that shapes every decision

A tab you leave open all day and come back to. That constrains more than it
sounds like it does: no ambient blinking, no shimmering graphs, no doomscroll
hooks, calm by default so that *not* calm is legible at a glance.

## Commands

```sh
cargo test                                    # all fast, no network, no fixtures
cargo clippy --all-targets -- -D warnings     # must be silent
cargo fmt --all -- --check                    # must be silent
RUSTDOCFLAGS="-D warnings" \
  cargo doc --no-deps --document-private-items  # CI runs this; it caught a
                                                # broken intra-doc link that
                                                # the other three did not
cargo run -- --print-config > /tmp/m.toml     # scratch config to experiment on
cargo run -- --config /tmp/m.toml
```

**The bar is zero warnings and zero errors across all four.** Running only the
first three is how a red build reached `main`: rustdoc rejects a link to a
`cfg(test)` item, and nothing else notices.

`rust-version` is driven by dependencies, and `cargo` reports only the *first*
blocker — chasing them one at a time costs a CI round trip each. Get the real
floor in one go:

```sh
cargo metadata --format-version 1 | \
  jq -r '[.packages[].rust_version | select(.)] | max'
```

It currently comes from `sysinfo`, not from anything this crate does. **Seven
places have to agree, across four files**: `Cargo.toml`;
`.github/workflows/ci.yml` twice, the step name and the toolchain; `README.md`
twice, the badge URL and the prose; and `CONTRIBUTING.md` twice, the prose and
the `cargo +1.95.0` invocation. This note said "five" and counted the README
and CONTRIBUTING once each — and the two it missed, a badge and a pinned
toolchain, are exactly the two that fail loudly and late.

Note that `rust-version` also changes what clippy suggests — raising
the MSRV to 1.88 turned every nested `if let` into a `collapsible_if` error,
because let-chains only became available there, and 1.88 → 1.95 turned every
`Duration::from_secs(3600)` into one, because `from_hours` had stabilised.
Expect a round of mechanical fixes with any bump, and do not take the
suggestion on faith: clippy will offer `from_days`, which is *still unstable*
at the 1.95 floor and would break the very job the bump was fixing.

This cuts the other way too, and it is worth knowing before you go hunting.
**Clippy gating means a local run and CI can legitimately disagree**: bump
`rust-version` locally, run clippy, and you will see lints a CI still on the
old floor does not. That is the gate working, not CI failing. Compare the
`rust-version` each side is using before concluding anything is broken.

**The lint and docs jobs run a pinned toolchain, 1.99.0, not floating
`stable`.** Both deny warnings, so on a floating toolchain the first pull
request after each Rust release goes red for code it did not touch: 1.99,
released on 2026-10-01, four days after 1.19.1 was cut, added
`clippy::assert_is_empty`, and 21 test assertions that had passed for months
failed it. A local clippy on a newer compiler can therefore report lints CI
does not, which is the disagreement above arriving from the other side.
Moving the pin is a deliberate commit, and the version is written in five
places in `.github/workflows/ci.yml` — each job's `toolchain` and step name,
and the lint job's comment — plus `.github/dependabot.yml` and this
paragraph. Run clippy and rustdoc on the new version and fix what they
report in the same commit. That lint is silenced by any assertion message,
so give it one that prints the value, `assert!(v.is_empty(), "{v:?}")`,
which is what the lint wants; its own suggestion,
`assert_eq!(v, [] as [T; 0])`, reads worse.

The crate enables `clippy::pedantic`. When a lint is genuinely wrong, add a
targeted `#[allow]` *with a comment saying why* — do not widen the allow list
in `Cargo.toml`.

**To find out whether an `#[allow]` is still earning its place, delete the
line and run clippy — do not blank it.** A blank line left between a doc
comment and its item trips clippy's empty-line-after-doc-comment lint, so a
sweep that
blanks reports every such allow as "needed" for the wrong reason; the first
pass of the 2026-09-10 housekeeping called twelve allows necessary that way,
and seven of them were allowing nothing. Two further things the sweep cannot
see: an allow that exists for the *Windows* build (`carry_permissions_across`
keeps its parameters unused there) looks unneeded on macOS, so scope it with
`cfg_attr(not(unix), …)` rather than removing it; and a `dead_code` allow on
something only tests call is the wrong tool — `#[cfg(test)]` says what is
actually true.

**`assets/default_config.toml` is `include_str!`-baked into the binary.**
Editing it does nothing until you rebuild. This has twice looked like a change
that did not land when it simply had not been compiled.

To eyeball the rendering without a terminal:

```sh
cargo test dump_dashboard -- --ignored --nocapture   # renders to stdout
```

To drive it in a real terminal headlessly, run it under `tmux` and
`tmux capture-pane -p`. Several layout bugs only showed up this way — the
`TestBackend` dump will not catch a panel whose content is pushed off the
bottom, because nothing errors. `-e` keeps the escape sequences, which is the
only way to prove a colour bug; a capture of black-on-black shows nothing
either way.

**Showing the owner a state this machine cannot be in** — a battery at 7%
on a MacBook that is plugged in, a die at 97°C on an idle one — is done with a
*temporary* environment hook patched into the panel's constructor on the
working branch (`MIRADOR_FAKE_BATTERY`, `MIRADOR_FAKE_TEMP`), a release
build, `-e` captures, and the patch removed before the commit; `grep -c` the
hook's name and expect zero, the same discipline as the allocation counter's
relaxed `unsafe_code` lint. Convert the captures to HTML with the escape
sequences turned into spans so the colours survive the trip, because the
owner judges on sight and a plain-text capture shows a full meter and an
empty one as the same row of `■`. The battery's first capture is why: it read
fine as text and, coloured, said `PLUGGED IN` twice.

**A test that cannot fail is documentation with a `#[test]` on it.** The id
reuse bug shipped with `ids_are_unique_and_survive_deletion` sitting directly
on top of it: the test compared the new id against the *surviving* task rather
than the *removed* one, so it passed throughout. When you fix a bug that had a
test nearby, check that the test would have caught it — break the fix on
purpose and watch it go red. Twice now that check was the difference between a
real test and a reassuring one. A third instance arrived with the battery
panel: an assertion that *some* row ended in `%` was meant to check the small
percent beside the numerals, and was satisfied by the detail row's
`health 100%` — it passed with the `%` blanked. The fix is always the same:
assert about the thing the change actually moves (the row that also contains
a numeral), and prove it by breaking the code.

## Architecture

```
main.rs      CLI parsing, terminal setup
app.rs       event loop, focus ring, grid geometry, help overlay, status bar
panel.rs     the Panel trait — the seam every widget goes through (in-tree)
frame.rs     panel frames, Binding type, key hints punched into borders
keymap.rs    keys by name: `Key` parsed from and printed as words, one
             `Action` per global key, `[keys]` laid over the defaults, a
             `PanelKeymap` for each panel's `[<widget>.keys]` and for each of
             the shell's modes (`MODE_SCOPES`: arrange, panel_picker,
             theme_picker, help_overlay), and the hints and the arrange
             legend derived from the result
grid.rs      shared column grid with named headers
chart.rs     braille graphs + baked colour gradients
glyphs.rs    block numerals, bold-uppercase labels, weather art
theme.rs     colours and gradient stops
themes.rs    `theme = "name"`: bundled themes, inherits, palettes
config/      mod.rs: paths, loading, validation; widgets.rs: one settings
             struct per panel; layout.rs: the grid; plugins.rs: explicit
             process declarations and plugin-owned opaque config
plugin/      mod.rs: external Panel adapter, bounded input and rendering;
             process.rs: JSON-lines workers, limits and child lifecycle
picker.rs    the `w` dialog — owns its cursor, returns an Action to the shell
theme_picker.rs the `t` dialog — same shape, but previews as the cursor moves
keymap_dialog.rs the key map, `?` pressed twice — every shell key and movable
             panel key, its default and what it does; reloads the key tables
             and resets them to the defaults
arrange.rs   the `m` mode's arithmetic: where a panel goes when you move it
prompt.rs    the one-line question a panel asks for a path, place or zone,
             with an optional list to choose from
link.rs      OSC 8 hyperlinks punched into rendered cells — one self-contained
             sequence per glyph, and the strict allowlist a URL must pass to
             ride inside an escape sequence at all
zones.rs     world clocks as a data file, plus the city→zone table
migrate.rs   textual in-place upgrade of configs written by older versions
layout_edit.rs surgical `[layout]` rewrites, so panel changes reach the config
store.rs     write_atomic — every file mirador owns goes through it — and
             check_format, the `format` key every one of them carries
state.rs     UI-changed preferences, remembered across restarts
update.rs    the opt-in update check — off unless the config turns it on
upgrade.rs   `--update`: hands an installer copy to `mirador-update` and a
             crates.io copy back to Cargo, and refuses anything it does not own
watch.rs     the watch log's events and the rule that decides what is one
feed.rs      enough RSS for a headline; quick-xml, unlike ical.rs — see below
task.rs      task model + TOML store
note.rs      note model + TOML store
quote.rs     Quote + the pluggable QuoteSource trait + the watchlist store
poll.rs      the sliced sleep the background threads share — weather,
             stocks and news fetch; agenda reloads a file; disk re-reads
             its volumes
fetch.rs     the blocking GET those fetches share, and its address-family
             fallback for a v6-first resolver with no v6 route (#205)
samples.rs   the bounded history behind the cpu and network graphs
selection.rs list cursor movement and click-to-row
clipboard.rs OSC 52, with base64 hand-rolled rather than taken as a dependency
textfield.rs single-line text editor used by task entry
textarea.rs  multi-line text editor used by note bodies, with the
             selection the notes clipboard acts on
dateinput.rs due-date entry
ical.rs      enough RFC 5545 to answer "what is next"; no new dependencies
calc.rs      the calculator's parser: precedence, brackets, bounded depth
docs.rs      the guard on *this file* — cited tests, version, paths, and that
             every module below is listed — and on the README's panel
             drawings, key tables and count of widgets, the other
             documentation nothing compiles; and `repo_text` and
             `source_files`, the one reader and one walker every test that
             reads the repository's own files at run time goes through —
             `include_str!` at compile time is the other route, and
             `repo_text` lists who takes it
widgets/     clocks, weather, todo, notes, stocks, calendar, agenda,
             pomodoro, watchlog, news, cpu, memory, disk, network, battery,
             temperature, host, calculator
```

`Panel` has two input hooks. `handle_key` goes to the *focused* panel;
`handle_mouse` goes to the panel under the *pointer*, which is deliberately not
the same thing — a scroll wheel must move the list it is aimed at without
yanking the keyboard away from what the user was typing in.

Adding a widget: implement `Panel`, add a config struct to `config/widgets.rs`,
add the name to `WIDGET_NAMES` and an arm to `build()` in `widgets/mod.rs`,
give its keys a `Meta` table and a `KEY_SCOPES` entry so `[<widget>.keys]`
can move them (CONTRIBUTING has the steps; tests hold the shipped config and
the README's table to the code),
give it a `#[cfg(test)]` constructor that reads nothing and add that to
`offline_panels` beside it (the silent-clip sweep builds every panel from that
list, and the list asserts it matches `WIDGET_NAMES`, so it fails loudly until
it knows the widget), place it in the default layout *or* excuse it by name
with a reason in `the_default_layout_places_every_widget`, document it in
`assets/default_config.toml` and the README, and bump the comment count that
invariant 16 and `layout_edit`'s `CITED` both quote. Nothing else needs
to know. `CONTRIBUTING.md` has the same list with more detail — this one is the
map, that one is the procedure.

## Invariants — do not break these

1. **Panels must never block.** Network and disk I/O go on a background thread
   and are polled in `tick()`; see `widgets/weather.rs`. A blocking panel
   freezes the whole dashboard.
2. **`Panel::captures_input()` is an absolute veto on global keys**, and
   **there is always exactly one way out that no panel can take.** The veto is
   what stops typing `q` into a task title from quitting. The exception is what
   stops that from being a trap.

   Today the exception is Ctrl+C, and it is safe because panels save as they
   go. But **the rule is the guarantee, not the key**: someone who is stuck —
   mid-form, mid-selection, in a state they do not recognise — has to be able
   to leave *without first working out what state they are in*. A panel that
   consumes the escape under some condition has not added a feature; it has
   made the guarantee conditional on the reader diagnosing their own situation,
   which is precisely what they cannot do.

   If a panel genuinely needs Ctrl+C for itself — a text editor wanting it for
   copy is the obvious case — then the second press must be unconditional, so
   that **"Ctrl+C twice always quits"** stays sayable. Consuming it and leaving
   the condition standing is the failure mode: in review of #177 a text
   selection took Ctrl+C and never cleared itself, so the key copied for ever
   and never quit.

   This was written as "Ctrl+C is the sole exception" for a year, which was
   true and useless — it described the mechanism, so the first change to the
   mechanism made the sentence wrong instead of making the change look wrong.
3. **One `Binding` declaration feeds three surfaces** — border hint, status bar,
   help overlay. Never hardcode hint text anywhere else; it will drift.
4. **Hints are shown only for the focused panel.** A flat list of every binding
   teaches people to press panel keys while the wrong panel is focused.
5. **Grid columns are resolved once per draw for the whole list**, not per row.
   Per-row was a real bug: a task with no due date slid every row below it out
   of alignment.
6. **Every column of a header gets the same treatment.** Mixed treatment reads
   as an accident (`DONE PRI T A S K`). This used to need real machinery, since
   a letterspaced label could overflow a narrow column and demote the whole row;
   the bold face costs no extra width, so the question no longer arises.
7. **Task writes are atomic** (temp file + rename) and save failures surface in
   the panel. A silent failed save on a task list is unforgivable.
8. **Body text is `Color::Reset`.** Hard-coding a foreground fights the user's
   own terminal theme.
9. **Measure text in display cells, never in `chars()`.** `grid.rs` uses
   `unicode-width`. This is not pedantry: a glyph like `☀` or an emoji occupies
   two cells, so counting characters silently shifts every column after it and
   values end up under the wrong headers. This was a real, shipped bug.
10. **Sky marks must measure the width they draw.** Several obvious weather
    emoji — U+1F327 rain cloud, U+1F328 snow cloud, U+2601 cloud, U+1F32B fog —
    report width 1 from `unicode-width` but render as two cells. Only glyphs
    that measure 2 *and* draw 2 are used. `every_sky_mark_has_a_predictable_display_width`
    asserts this; if you swap a glyph and that test fails, believe it.
11. **Never render an empty cell in a table.** A blank reads as "this column is
    broken"; `0%` reads as "it is not going to rain", which is the fact the
    reader wanted. Use `–` for genuinely unknown.
12. **A config number that describes content is a floor, not a ceiling.**
    `[cpu].history = 120` capped the graph at 60 cells, so a wider panel drew
    dead space; the buffer now grows to the width. Before adding a count to a
    config, ask what happens when the panel is bigger than the count implies.
13. **Anything time-dependent must re-derive itself on a tick.** The dashboard
    runs for days: a `today` captured at construction silently rots, and
    overdue tasks stop being red. `todo`, `notes` and `calendar` all re-read the
    date in `tick()` and rebuild when it rolls over.
14. **A fetch failure must not discard good data, and old data must never pass
    for current.** Weather keeps its last reading and shows its age, because
    old weather is useful and a blank panel is not. Quotes keep the last good
    price too, with a harder edge: a failed or refused fetch mutes the whole
    row and the status row says how old the price is, and a price older than
    twice the refresh interval is muted with no error at all. A stale price
    read as live is worse than no price, which is the same reasoning that keeps
    quotes out of any file on disk. Only a symbol that has never had a good
    quote shows `–`.

    This read "— except for prices", with quotes falling back to `–`, for more
    than two months after the markets panel stopped doing that the day after
    it was written (#33). The dash had a cost the sentence did not count: one
    timed-out request blanked the price, the change and the sparkline
    together, and with no timestamp anywhere a thread that had quietly stopped
    went on showing confident numbers. What the rule protects was never the
    dash. It is the reader's belief that a number on screen is current.
15. **A panel that cannot use more space must say so**, via `Panel::max_width`
    / `max_height`. Otherwise proportional layout hands it space it cannot use
    while a list next door runs out. Return `None` for anything that scrolls or
    scales; return a figure only when more space genuinely buys the reader
    nothing. Both are whole-panel measurements, frame and padding included.
16. **The config is edited, never reserialised.** This is the real form of the
    "never rewrites the config" rule, which was always about comments: a round
    trip through `toml` discards all 584 of them, including the ones mirador
    wrote to explain its own options. `migrate.rs` established the alternative
    and `layout_edit.rs` follows it — find the line, change that line, leave
    everything else alone. Adding a panel is a one-line diff.

    What makes it safe to do at all is the check at the end of
    `layout_edit::apply`: the edited text is parsed and compared against the
    layout that was requested, and a mismatch throws the edit away. So an
    unusually formatted config fails as "your change did not stick", reported
    in the picker, rather than as a mangled file.

    The split is by *what*, not by convenience: `[layout]` goes to the config
    because people read and curate it, and everything else goes to `state.rs`
    because nobody keeps their preferred sort order under version control.
17. **A remembered preference is the difference between the panels and the
    config.** `Panel::remember` reports current values unconditionally;
    `UiState::only_changes_from` drops whatever matches
    `UiState::from_config(config_as_loaded)`. The baseline has to be taken
    *before* `apply_state`, or it already contains last session's changes and
    nothing can be seen to differ from it.

    Two wrong versions were shipped before this one, and both looked right:

    - Reporting current values with no comparison pinned every panel's config
      values into the state file on the first keystroke anywhere, after which
      editing the config silently stopped working.
    - Having each panel compare against the value it was *built* with fixed
      that, and made a preference impossible to *un*-set: after `apply_state`
      the panel is built from the remembered value, so a setting toggled back
      to what the config says looked unchanged, wrote nothing, and left the
      earlier entry standing for ever.

    Both passed their unit tests. The first was caught by running it; the second
    by an adversarial review reading the data flow. Keep the comparison in one
    place, against the config, and it is symmetric by construction.

18. **First run must not be blank, and the defaults must agree.** The task and
    notes stores seed examples via `load_or_seed`, keyed on the file being
    *absent* — never on it being empty, or deleting the examples would not
    stick. The seeded titles are instructions, so they have to fit the task
    column at an ordinary width; `seeded_titles_fit_the_task_column_at_an_ordinary_width`
    pins that at 25 cells, which is what the default layout leaves at 120
    columns. Separately, `Layout::default()` and the `[layout]` block in
    `assets/default_config.toml` must describe the same dashboard — they are
    reached by different routes, and when they diverged, a config without a
    `[layout]` section silently lost three panels.

    Note for tests: constructing `TodoPanel`/`NotesPanel` against a path with
    no file now seeds it. Panel tests write an empty file first, which is the
    branch every run after the first one takes.

19. **Nothing may be drawn wider than the space it was given.** A line built at
    its natural width and handed to a `Paragraph` is not truncated by mirador —
    it is truncated by the *terminal*, which keeps the cells that fit and
    discards the rest in silence. The terminal cannot tell a value from a
    fragment, so it cuts wherever the edge falls, and a fragment of a value is
    not a smaller truth. `↑ 6.4 KB` is a total where a rate was meant, `+52.0`
    is a price nobody quoted, `humidity` with no figure is a label over nothing,
    and `13 1` under a calendar's THU is Thursday the 1st.

    Two mechanisms, and which one applies is decided by what the text *is*:

    - **Values drop whole.** `grid::assemble` takes a line as a list of parts
      and drops from the end until it fits; `Grid` does the same for table
      columns via `drops_below`. A part is anything that means nothing on its
      own — a figure and its unit, an arrow and what it points at. Put the
      separator at the *front* of the part it introduces, so a dropped part
      takes its separator with it and no line ends in a dangling `·`.
    - **Prose is ellipsised.** `grid::truncate` for one line, `grid::wrap` for
      several. The `…` is the whole point: it is the difference between a
      message the reader knows is abridged and one they do not.

    Where a value would be dropped only because of its own *padding*, drop the
    padding first — the network and cpu readouts pad to a fixed field so the
    figures hold still, and give that up rather than the second reading.

    This was found late, and by looking rather than by any test failing: nine
    modules built composite lines by hand and four were cutting values at
    ordinary terminal sizes, one of them in the shipped 120-column default.
    `no_grid_in_the_program_ever_overflows_its_width` sweeps every declared
    column set at every width, `every_grid_in_the_program_is_on_this_list`
    keeps that sweep complete, and
    `every_hand_built_composite_line_in_a_widget_is_accounted_for` counts what
    is left and makes a new one justify itself.

    **`grid::assemble` itself had the bug it exists to prevent, until
    2026-09-11.** When the *first* part did not fit it truncated span by span
    and stopped when the room ran out — so a span that fitted exactly left the
    spans after it dropped in silence: ` 38` for ` 38%` at three columns, the
    unit gone with no `…`. Every readout built from a figure span and a unit
    span had it latently. It was found by the new memory panel's readout
    sweep, a test that asserts the exact text at every width from 1 to 40 and
    so *can* fail; the whole part is abridged as one string now and handed
    back to its spans, so the ellipsis lands wherever the cut falls.
    `a_first_part_abridged_at_a_span_boundary_still_says_so`.

    **A render-level sweep at one width cannot check this, and it was tried
    first.** A buffer records what the terminal *kept*, so an overflowing line
    and a line that happens to end there are the same bytes. Overflow has to be
    caught where the line is built — or, since 2026-09-10, **by rendering at two
    adjacent widths and differencing them.** If a row at width W is exactly the
    first W cells of the same row at W+1, and W+1 has something in cell W, the
    terminal cut it and nothing marked the cut. That is
    `no_panel_cuts_a_value_silently_at_any_width` in `widgets/mod.rs`: every
    panel built offline, rendered from 6 to 100 columns, with four things
    excused because they look like cuts and are not — a whole value dropped at
    a space (the grid, by design), a word reappearing at the head of the next
    row (a wrap), a rule or track growing by one more of the same glyph (a
    fill), and anything ending in `…`. Pointed at the clock before its date was
    fixed it reports `THURSDAY 10 SEPTEMBE` at width 20; the day it was written
    it found the small seconds cut to one digit at 40 columns, which the review
    that found the date had looked straight past. The sweep runs in under a
    second, and every panel it builds is offline — `WeatherPanel::offline`,
    `StocksPanel::offline` and `NewsPanel::offline` exist for it, because
    those three fetch over the network, which is why `build()` refuses them
    under `cfg(test)` (and a test's data directory is its own temporary one,
    never the reader's), and
    `BatteryPanel::canned` and `TemperaturePanel::canned` exist for it because
    a desktop or a CI runner has no battery and reports no sensors, and a
    sweep over an empty panel checks nothing.

    **That sweep varies width, and a cut can also run along the height.**
    A row the pane has no room for is never drawn at any width, so there
    is nothing to difference. That is how a task's note preview shipped in
    1.12.1 still dropping rows in silence, found on 2026-09-14 in a first-run
    capture: the seeded overdue task's note stopped at "This one is here to
    show that;" and the closing sentence was simply gone. The preview is a
    fixed two rows. The last one now ends in `…`, and so does a note the
    preview's character budget cut exactly at a row boundary, because rows
    that fill the pane look finished either way.
    `a_note_longer_than_its_preview_ends_in_an_ellipsis` sweeps width with
    the height pinned, and asserts both halves: a note that fits carries no
    `…`, so an ellipsis stuck on unconditionally fails it too. **Any fixed-height
    region fed prose is this bug waiting**, and wrapping it first (as `grid::wrapped`
    requires) is not the same as fitting it.

    The notes reader was the second, found on 2026-10-08 the same way, in
    `dump_dashboard` at the default size: the seeded note stopped at "You are
    reading it in the" with nothing to say the body went on. It scrolls, which
    is why nobody had looked — a region that scrolls still has to say there is
    somewhere to scroll to. `a_body_longer_than_the_reader_ends_in_an_ellipsis`.

## Visual system

Design thesis: *the watch station*. The vernacular is a lookout's instrument
panel — chronometer, weather glass, watch log.

- **Palette:** brass `#d7af87` (instruments, focus, clock), verdigris `#5f8787`
  (engraved labels, tags), slate `#3a3a3a` (chrome). Signals: red `#d75f5f`,
  amber `#d7af5f`, moss `#87af5f`.
- **Three manufactured typefaces**, since a terminal has one font: block
  numerals (display), the terminal's own face (body), **bold uppercase**
  (utility/labels, via `glyphs::utility`). Weight and case separate label from
  data without relying on colour and without costing width.

  **Reversed decision:** the utility face was letterspaced — `N E X T  H O U R S`
  — on the theory that tracking reads as an engraved instrument label. The owner
  rejected it on sight: it reads as stretched, not engraved. Do not reintroduce
  it. Tracking also more than doubled every label, which is why the grid header
  needed all-or-nothing demotion logic; that logic is gone with it.
- **Focus by recession** — dim the unfocused, never brighten the focused, so
  exactly one thing is at full brightness.
- **The frame is a widget bus**, not decoration. Titles, jump keys, counters and
  hints are punched into the border with `┤label├`, costing zero interior rows.

### Techniques borrowed, and why

From **bpytop/btop**: braille 5×5 level table (2 samples per cell, 4 levels per
row); gradient runs **vertically by magnitude**, one colour per row — this is
deliberate and worth defending, a static colour profile means the graph does not
shimmer as data scrolls; three-stop gradients baked to a 101-entry table with
`start` dark and desaturated so idle graphs recede; the same ramp colours graph,
meter and number together; always paint a track (`⣀` baseline, `■` meter tail)
so the footprint never changes.

From **clock-tui**: run-length row glyph encoding plus an integer scale
multiplier — 13 glyphs in ~20 lines and free scaling, much better than
hand-drawn string art.

From **gitui/lazygit/ratatui's own tutorial**: focus by dimming; hints in the
bottom border; jump key in the title.

## Product decisions already settled

**The four things the dashboard exists to answer:** what time/day is it, what
tasks are next, what is the portfolio doing, what compute is available.

**Two panels answer none of them and are here anyway.** The pomodoro was asked
for directly by the owner; the calculator was suggested by a reader and
endorsed. Both are recorded rather than left for the next reader to wonder
whether the filter was forgotten, and the calculator has an argument of its own:
it is about *reaching* rather than reading. A tab left open all day is a tab you
reach into for a quick sum, and the alternative is `bc` in a shell you have to
go and find. It is the first panel with no data source behind it at all.

The pomodoro's own case follows. The owner
asked for it directly. Worth recording rather than leaving the next reader to
wonder whether the filter was forgotten. It is arguably a fifth question, "how
is this stretch of work going", and it is the only panel that is *about* the
time you spend at the dashboard rather than about something outside it. That
makes it the one panel where a nagging design would do real damage, which is
why the chime defaults off and a paused timer greys out instead of blinking.
The filter still holds for anything not asked for by name.

**The battery panel was asked for by name on 2026-09-11**, the same route as
the pomodoro, and it is worth three decisions being written down. First, **it
is the first widget not placed in the default layout**: a desktop would open on
`No battery`, and the default is a dashboard for any machine, so
`the_default_layout_places_every_widget` now carries an excused list with the
reason beside each name — the rule that every widget is placed still holds for
everything not on it. Second, **it is the first widget that reads something
`sysinfo` does not**, and it does so through `starship-battery` (ISC, MSRV
1.89, pure-Rust bindings, NetBSD supported) rather than a polled process per
platform: `pmset -g batt`, sysfs and a PowerShell query are three code paths to
keep honest for one fact, and the crate's macOS bindings were already in the
tree under `sysinfo`. Third, **the face is a battery, drawn** — label, a rounded cell with
its terminal filled to the charge and the figure in plain bold beside it,
detail — and it is calm on purpose: brass while there is plenty, amber
and red only when the charge is low *and* the machine is running on it, and
charging told by the label rather than by flooding the panel green.

**The face shipped first as the pomodoro's — numerals over a meter — and the
owner rejected it on sight on 2026-09-18: the big charge figure looked like
the clock.** That is the calculator's tape decision arriving at a third panel,
and the rule it leaves is worth stating once: **block numerals are for one
continuously changing value glanced at across a room, and nothing else.** The
clock and the pomodoro qualify; a charge that moves once an hour and is read
in the same glance as its label does not, and a face that borrows the numerals
borrows the clock's identity with them. The replacement is the one shape a
battery has everywhere else — a rounded cell with a nub, filling from the
left — because it is nothing else on the dashboard, which is the whole point.
The cell keeps a three-to-one shape as it grows (`COLUMNS_PER_ROW`), stops at
three interior rows because a taller one reads as a box, and gives up its
outline before its figure: too short or too narrow and it is the bare meter
with `80%` beside it, which is what it always was underneath. The figure is
bold body text, not a small face of its own; `%` sits muted beside it. The first
capture said `PLUGGED IN` in the border and again inside, and `holding at 80%`
under a five-row `80`; that is the tasks-panel duplication of 1.10.0 arriving
in a new panel, and the rule from that pass holds here — the time lives in the
border and nowhere else, the label has the state, the numerals have the
charge, the detail row has what is left (health, cycles, watts). The alert
fires only for the one battery fact that gets worse if nobody acts: running
down and nearly gone. macOS reports "plugged in, holding at 80%" as `Unknown`
with no energy moving, which the panel names `PLUGGED IN`.

**The temperature panel followed the same day, by the same route**, and it
is the second on the excused list, for a different reason: it reads what the
platform reports, and on Windows that is at most one ACPI thermal zone that
many machines do not expose, on NetBSD nothing until `sysinfo` reads envsys,
in a VM or a container nothing at all. **The first empty-state hint was
wrong**: it told every Windows user to run as administrator, which is the
answer on some machines and false on most, and the owner read it on his own
Windows box and asked whether it was really so. `sysinfo` there runs one WMI
query for `MSAcpi_ThermalZoneTemperature` and swallows the error, so the
panel cannot tell "access denied" from "not supported"; the hint now says
what is true everywhere. On NetBSD `sysinfo`'s component code is the FreeBSD
code reading `dev.cpu.N.temperature`, a sysctl NetBSD does not have (#255).
Two things about it are worth keeping. **The
panel's real work is `group`**, not drawing — `sysinfo::Components` on Apple
silicon returns twenty-five entries for what a person would call three
sensors: fourteen `PMU tdie` readings for one die, a `PMU tcal` calibration
reference that is not a temperature of anything, and eight `PMU tdev` entries
at −9201°C. Trailing digits come off, a short rename table maps the Apple and
Linux hwmon labels it knows, a plausibility range drops the impossible, and
the peak is the panel's memory rather than the platform's, because
`Component::max` is not kept everywhere. Unknown labels keep their own name
minus the digits — `iwlwifi` — which is honest if plain. And **it shares the
cpu ramp on purpose**: degrees Celsius and load percent both run 0–100 and
both mean "how hard is this machine working", so the two graphs change colour
together. The face is the cpu panel's with the table where the per-core strip
would be; the table takes at most half the panel and only when it can show a
header and a row.

**The disk panel was asked for on 2026-09-18** — "no prompts, just works",
and colour when usage passes a threshold, because the panel exists to warn
before a volume runs out. It is the last quarter of "what compute is
available" and the third widget on the excused list, for the arithmetic
reason rather than the empty-panel one: the instrument row has no room for a
sixth panel at 120 columns. Four decisions worth keeping. **Its real work is
`group`**, as the temperature panel's is: `sysinfo` lists volumes and a
person thinks in devices, so `/` and `/System/Volumes/Data` — one APFS
container, one pool of free space, reported twice — fold into one row named
by the shortest mount point, and what folds them is the *shared free space*,
not the capacity. Two volumes of one size are one device when they share a
`sysinfo` name and their free space is within a percent of the size, or,
whatever their names, within a tight line (`fold_tolerance`): a
ten-thousandth, never under 128 MiB, and the floor never over a percent. It
was "within a percent" and nothing else until two 2 TB backup disks fifteen
gigabytes apart came out as one row with the second's free figure. The name
is what keeps the container whole: `sysinfo` reads `kCFURLVolumeNameKey`,
which is `Macintosh HD` for both halves on the owner's Mac (`diskutil` calls
the second `Data`), and their drift is whatever was written between the two
reads, which is not small. **The first measurement of that drift was wrong by
an order of magnitude**, and the first version of this rule, a tight line
alone, was built on it and caught only in review: 48 MB under a `dd` from
`/dev/urandom`, which runs at about 450 MB/s — the source's speed, not the
disk's. A 30 GB write from a cached file at the SSD's own speed, 3 to 11 GB/s,
drifted 260 MB in review and 641 MB on a re-run, 13 of whose 100 reads were
over this Mac's 200 MB tight line; each such read split the row, dropped the
read-only `/`, renamed it `/System/Volumes/Data` and threw away the I/O graph
during the write it exists to show. Measure a write's effect with a load
nothing but the disk limits. The tight line stays as the hedge for a macOS
that names the halves apart, which it holds together idle and under an
ordinary write; its cap is there because 128 MiB is more than a percent of
anything under about 13 GB, and uncapped it folded two 8 GB sticks 100 MB
apart. **Two edges remain**, one each side, and no free-space rule sees past
either: two disks of one size *and one name* — both left `Untitled` — within
a percent are one row, twenty gigabytes on 2 TB; and two of one size
whatever their names are one row until 200 MB is written to one, or 128 MiB
on 256 GB. An empty name, which is what an unlabelled Windows volume
reports, counts as none.
Read-only volumes are dropped while a writable one remains, which is what
keeps every snap's squashfs off a Linux list, and the memory-backed pseudo
file systems are named and skipped. **It reads on a thread**, though the
call is local: a volume read is `statfs`, which sleeps for a minute on a
network mount that has, and even the two volumes on the owner's MacBook cost
a tenth of a second. **Thresholds, not the cpu ramp**: a disk two-thirds full
is fine, not warm, so the colour holds brass to 80%, amber to 95%, red past
it with the status bar carrying the fullest volume — a full disk breaks the
next save, which is the "gets worse if nobody acts" test met. And **decimal
units**, because a disk is sold in them and Finder states them that way;
the memory panel's binary gigabytes are the convention on the other side of
the same line.

**The I/O graphs followed the same evening** ("how about an I/O graph like
the CPU one?"), and they are the network panel's face per device: a `↓ ↑`
readout and two braille histories under the meter, `i` to hide them. Two
things to keep. **The reader keeps its `Disks` handle**, because `sysinfo`'s
counters are deltas since the last refresh of *that* handle — a fresh list
each read would report nothing — and it re-lists volumes only on the
capacity cadence, since the I/O refresh alone is the cheap half. And **the
scale is floored at a megabyte a second** (`SCALE_FLOOR`): every disk
carries a trickle of background writes, hundreds of kilobytes a second on
an idle MacBook, and scaled to its own peak that trickle filled the graph
with noise — the shimmer the visual system forbids. The network panel does
not need the floor because an idle interface is genuinely idle.

**The host panel was asked for by name on 2026-12-16**: neofetch, as a panel.
It is the fourth widget on the excused list, and it answers none of the four
questions, only "which machine is this?" for somebody with mirador open on
several. Four things to keep. **What it leaves out is the design**: nothing
live another panel shows, no package count, GPU or desktop (a code path per
platform, or a process to spawn), no shell or terminal (a guess under tmux),
and no IP address, because these are the panels people post screenshots of.
`libmacchina` was looked at and refused: no release since February 2025, and
SQLite, X11, Wayland and WMI behind facts `sysinfo` already has. **The logo
goes before a fact does**: it is drawn only where every row fits beside it
in full, and it stays the label colour when focused, since brass flooded the
panel in the mock-up the owner chose from. **`long_os_version` is used on
macOS and Windows only**: on Linux it is `Linux (Debian 13)` and on the BSDs
the kernel's whole build line. And **`l` is remembered in `state.toml`**,
unlike the disk and memory toggles, because a logo somebody dislikes is one
they dislike tomorrow. Only macOS's readings have been seen on a real
machine; the rest come from reading `sysinfo`'s source.

**The filter governs what mirador *ships*, which after discussion #191 is
narrower than it used to be.** If external panels happen, "does this answer one
of the four questions" decides what goes in the binary; it does not decide what
a reader may put on their own dashboard. The two cases that forced the
distinction are worth keeping: an audiobook client is welcome as a plugin and
would never be a widget here, and a terminal is refused in **both** places. The
filter and the plugin boundary are different rules and they do not always agree.

**Identified gaps, agreed:** (1) calendar / next event is the biggest hole —
tasks are self-paced, a meeting is externally imposed and time-critical;
(2) nothing shows what *changed* since you last looked; (3) no single "is
anything on fire" signal.

**Rejected:** unread email/message counts. Looks like information, is a
doomscroll hook, turns a calm dashboard into a nagging one.

**Also rejected, after shipping it: the unused-widget notice.** A line in the
status bar and a section in the help overlay naming the widgets your layout
does not place. Removed at the owner's request, and the reason generalises:
*a dashboard cannot tell "has not discovered this yet" from "decided against
it"*, so a hint aimed at the first group reminds the second group for ever.
The status bar half retired on the first keypress; the help overlay half did
not, and that is the one that grated — press `?` and be told about four panels
you deliberately switched off, every time.

This is the unread-badge rejection reached from the direction of helpfulness
rather than of notifications, which is exactly why it got built. `w` remains a
primary binding, so the *capability* is still one keystroke and on the status
bar; what is gone is being told you should use it.
`a_layout_missing_widgets_is_not_advertised_anywhere` renders the dashboard and
the help overlay at 200x40 with twelve widgets unplaced and fails on the word
"unused".

**Calendar must be independent** — no connecting to the user's mail or calendar
server. Read a local `.ics` file or a plain events file.

**Weather deliberately gets less room** than it originally had; it was not among
the four.

**No audio library, ever.** The pomodoro chime is the terminal bell, `\x07`.
Playing a sound file means talking to the platform's audio stack — `rodio`
reaches `cpal` reaches `alsa-sys`, a C library wanting dev headers on every
Linux builder, which would undo the work that got musl and Windows building at
all. The bell costs nothing and defers to settings the user has already made.
Anyone wanting a specific sound names a player in `chime_command`, which is run
directly rather than through a shell. If a future panel wants a notification,
it gets the same answer.

**Sound is off by default and so is anything else that interrupts.** The one
line that decides this: a tab you leave open all day has no business making
noise you did not ask for.

## Stock watchlist — built, in `quote.rs` and `widgets/stocks.rs`

Yahoo Finance `/v8/finance/chart/?range=1d&interval=5m`. Keyless, and one GET
returns the price, previous close, currency *and* the intraday series, so a row
costs exactly one request. **Requires a browser `User-Agent`** or you get HTTP
429 regardless of rate.

- `/v7/finance/quote` is effectively dead (401 without cookie+crumb). Stay on v8.
- Yahoo gates on **IP reputation**, not auth. Datacenter and VPN IPs are blocked
  wholesale. **This is why `QuoteSource` is a trait** — load-bearing, not
  gold-plating: the same build works on a laptop and fails on a VPS, and only a
  different source fixes it. Add one by implementing the trait and adding a name
  to `SOURCE_NAMES` and an arm to `source_for`.
- Unbuilt fallbacks: CNBC quote (batches N tickers in one request, no
  sparkline), Nasdaq chart (sparkline, self-declares delayed). Keyed: Tiingo.
- **Do not use Finnhub** — its ToS restricts *every* tier including paid to
  personal use, so no user can ever become compliant. FMP bans display in
  software products. Alpha Vantage is 25 req/day.
- Never bundle a shared API key; do not persist quotes beyond the session; poll
  ≥60s and stagger requests rather than firing concurrently. All four are
  enforced in code, not just documented.
- **The watchlist is a data file, not config.** That is the only reason the
  panel can add and remove symbols: mirador never rewrites the config, so
  `[stocks].symbols` seeds the first run and nothing after it. Reach for the
  same trick for any other user-editable list.
- `parse_chart` is split from the HTTP call so it is tested against captured
  JSON. **No test in this repo touches the network** — keep it that way.
  `widgets::build` refuses the three fetching panels under `cfg(test)`, and a
  dashboard test lays out `offline_panels` through `App::with_panels`. That
  was verified once, on 2026-10-07, by running the suite with `HOME` empty
  and `ALL_PROXY` pointed at a local listener that logs each request and
  forwards none: six requests before the fix, none after. Nothing repeats
  it, so repeat it by hand after touching any panel that fetches.
- **A row's colour is the size of the day's move, not just its sign.** The
  change, percentage and sparkline draw from `gain_gradient`/`loss_gradient`,
  saturating at 2% (`FULL_RAMP_BP`) — the ramp starts dark and desaturated,
  so a 0.1% drift recedes where the old flat success/error painted it as loud
  as a crash. Flat and stale rows stay muted. The two gradient keys sat in
  every theme unread from the day themes shipped until 2026-08-25; the
  `#[allow(dead_code)]` notes saying they were "wanted by the watchlist
  panel" are gone because the wanting is over.

## Named themes — built

`theme = "name"` resolves through `themes.rs`. Nineteen themes are `include_str!`-
baked and anything in `<config>/mirador/themes/<name>.toml` is found first, so a
bundled theme can be replaced without renaming it.

Four are mirador's own (`default`, `default-light`, `high-contrast`, `ansi`).
Fifteen are **ports** of palettes from elsewhere — `nord`, `gruvbox`,
`gruvbox-light`, `dracula`, `catppuccin-mocha`, `catppuccin-latte`,
`tokyo-night`, `kanagawa`, `solarized-dark`, `solarized-light`,
`everforest`, `everforest-light`, `rose-pine`, `rose-pine-moon`,
`rose-pine-dawn`. The 2026-09-11 batch of three completed two pairs that had
shipped light-first: `everforest-light` and `rose-pine-dawn` were the daylight
halves of palettes whose dark modes are the ones people actually run, and a
port that mirrors its sibling role for role is cheap to add and easy to
check. The 2026-08-25 batch of six was chosen
deliberately light-heavy (five light, one dark) because the first six ports
were all dark and the owner asked for variety. The `t` picker sorts names
alphabetically — verified by opening it, not assumed from `BUNDLED`'s order —
which happens to seat each palette's modes together anyway. Each file
cites the upstream source its hex values came from, and that is the point:
someone who picks `nord` wants Nord. Adjust the *mapping* onto mirador's keys
if a palette reads badly; never adjust the palette. A light port mirrors its
dark sibling's mapping role for role, using the palette's own light-mode
answers (gruvbox's "faded" set, Latte's darker renderings), and its gradients
*start light* so an idle graph recedes into a pale background — the
`default-light` rule. All fifteen keep `text = "reset"`, so body text still
follows the terminal's own foreground — invariant 8 is not suspended because
a theme has a name.

Adding one: write `assets/themes/<name>.toml`, add it to `BUNDLED`. Three things
will bite, and all three are pinned by tests rather than left to memory — the
filename must match `[A-Za-z0-9_-]+`, colour keys must come **before**
`[palette]` and the gradient tables, and a standalone theme must set every one of
`Theme::KEYS`. `inherits` chains with cycle detection; `[palette]`
names colours once, and a child redefining a palette entry recolours the keys
its *parent* set with it — which is why palettes are merged separately from the
colour keys rather than as each document is read.

**The `t` picker previews as the cursor moves**, which is the whole reason it is
usable: a theme you cannot see is a theme you cannot choose. That makes `Esc`
load-bearing — it restores the theme the dialog opened on — and it is why the
dialog holds `(ThemePicker, Theme)` rather than just the picker.

Two things make live preview cheap. Every theme read in the dashboard happens at
*draw* time from `config.theme`, so a swap is one field assignment; and the one
exception, `App::gradients`, is a baked 101-entry ramp that `apply_theme`
re-derives in the same place. Forget the second and the cpu and network graphs
stay in the old palette while everything around them changes, which reads as a
rendering bug rather than a missing line. `a_theme_swap_rebakes_the_gradients_the_graphs_draw_from`
pins it, and `Gradients` derives `PartialEq` purely so it can.

**The choice is remembered in `state.rs`, not written to the config** — and this
is a real departure from the `[layout]` precedent, so it is worth the paragraph.
People *do* curate their theme, which by invariant 16's rule would put it in the
config. What decides it is the shape of the edit: `theme` may be a string *or*
an inline `[theme]` table, and swapping a whole table for a scalar is a textual
rewrite far more dangerous than the single-line `[layout]` edits — which are
safe only because `layout_edit::apply` can re-parse and verify what it wrote.
There is no equivalent check for "did this still mean the same thing". So the
config keeps seeding, `t` records where the user moved, and anyone who wants it
under version control writes `theme = "nord"` themselves.

The consequence to know about: a config `theme` that seems to be ignored means a
state file outranking it. The README and the shipped config both say so, because
the alternative is someone editing a config line that does nothing.

Invariant 17 holds for it by construction — the baseline is `config.theme.name`
taken before `apply_state_theme`, so picking the theme the config already names
*retracts* the entry. Note that `an_untouched_default_config_records_nothing`
cannot see this field: a default config carries an inline table and so names no
theme, leaving both sides `None` whether or not `theme` is in
`only_changes_from`'s hand-written list. `a_theme_matching_the_config_is_not_recorded`
exists because of that, and it was checked by removing the entry and watching it
go red.

**Two items from the original design were deliberately not built**, and the
reasons matter more than the decision:

- **Dotted-scope fallback** (`ui.border.focused` → `ui.border` → `ui`). Helix
  needs it because it has hundreds of syntax scopes and no theme can name them
  all. mirador has thirteen flat semantic keys that a theme can reasonably set
  in full, and `inherits` already covers the rest. The stated benefit — that it
  "makes `border_focused` stop being a special case" — is one field.
- **Full style objects** (fg/bg/modifiers per key). All ~240 theme reads take a
  flat `Color`, nothing wants a themed background (invariant 8), and bold and
  reversed are decided by the widget that knows what it is emphasising.

Both are additions if wanted, not corrections.

**The compat shim is a hand-written visitor, not `#[serde(untagged)]`,** and it
has to stay that way. An untagged enum reports "data did not match any variant"
for every failure, which would destroy both the misspelled-key report and the
`--migrate-config` hint for the pre-0.1.0 `rx`/`tx` keys. The map arm delegates
to the derived impl, so all of that survives; two tests pin it.

**The TOML ordering trap is real and is guarded.** Colour keys written *after*
`[palette]` land inside it and set nothing — nothing is misspelled, nothing
fails to parse, and the theme silently comes out as the defaults. The shipped
`default.toml` was written that way and the test comparing it against
`Theme::default()` **passed**, because a file that sets nothing resolves to
exactly the default. Hence two things: `check_palette_ordering` refuses such a
file by name, and the drift test is paired with one that asserts a standalone
theme *sets every key*, which is the property that can actually fail.

## The "is anything on fire" signal — built

One line in the status bar naming the single most pressing thing, absent
otherwise. `Panel::alert` is the present-tense sibling of `Panel::events`: same
notion of notable, different tense, which is why they are separate hooks.

**The threshold is "will this get worse if nobody acts in the next few
minutes",** and holding that line is the whole feature. An overdue task does not
qualify — notable, already red in its own panel, and identically overdue in an
hour. A signal lit for it is lit permanently, and a permanently lit alarm is
furniture: the unread-badge failure reached from the other direction. Eight of
the thirteen panels already show what is wrong in their own frames, so the gap
this fills was aggregation, never detection.

**No all-clear, ever.** An indicator saying everything is fine is a light you
have to read to learn nothing. Absence is the signal; there is a test.

**It takes the whole bar rather than sharing it.** Squeezing it in beside the
key hints truncated the *reason*, which is the actionable half —
`read-only file syste…`. The keys are behind `?`, and an alert is gone the
moment its cause is.

**`layout_error` was the one genuine silent failure in the program.** It was
reported inside the `w` picker and nowhere else, so a rearrangement that failed
to persist said nothing once the picker closed and was gone at the next launch.
That is now an alert.

## The news panel — built

The one that came closest to the feature this dashboard turned down. Unread
counts were rejected as a doomscroll hook; news *is* the doomscroll surface.
It survives on the same kind of commitment the watch log made, and the same
three words apply: **no count, no unread state, nothing to dismiss**, plus a
fourth — **no scrolling**. It shows what fits. You cannot work through it
because there is nothing to work through. A `3 new` counter in that frame turns
it back into the rejected feature.

**All four are now tested, and two of them were not until 0.17.1.** This
paragraph used to end "there is a test whose failure message says so" — and
there was no such test. Only `watchlog.rs` had one. Worse, the panel *scrolled*:
every story became a `ListItem`, so the selection walked past the bottom and
`List` followed it, which with the shipped feeds left nine of twelve stories
reachable only by scrolling. The rule had been documentation for months
(#118), and the owner chose to keep the rule and change the code rather than
the other way round.

The lesson generalises and is the same one Phase 1 kept finding: **a commitment
nothing checks is a commitment that has already drifted.** `how_many_fit` is now
the one place the rule lives, and `the_panel_builds_only_the_stories_that_fit`,
`the_cursor_cannot_leave_the_visible_stories` and
`the_panel_never_offers_a_counter` are what hold it. Each was verified by
restoring the old behaviour and watching it go red.

**Stories are interleaved across feeds, not sorted by date.** Pure date order
hands the whole visible window to whichever outlet publishes most often — the
first real run showed three consecutive Phys.org stories. Round-robin puts the
newest from each feed at the top, which is what "a window on the world" has to
mean.

**`quick-xml`, where `ical.rs` hand-rolled.** Not an inconsistency: iCalendar is
line-based and yields to `split`, where XML has entities, CDATA and namespaces.
Measured before choosing — `quick-xml` adds two crates, `rss` twenty-three,
`feed-rs` fifty-eight.

**Do not set `trim_text(true)` on the reader.** An entity splits an element's
text into several events, and trimming each piece separately eats the space
beside it: a real headline came out as `'Dead stars'may have`. The assembled
value is trimmed once, at the end. There is a test.

**Headlines only.** Every feed sampled carries 80–384 characters of article
prose in `<description>`. A headline is a fact; a summary is somebody's work.

**A link is now actionable, and the "no browser" rule was narrowed to get
there** (#137). It used to read that no browser is launched at all, "the same
answer this project gave to playing a sound file". That analogy was carrying
more than it could: the sound decision was about a *dependency chain* — `rodio`
reaching `cpal` reaching `alsa-sys`, C headers on every Linux builder — and
spawning a process costs none of that. What actually settled the sound question
was `chime_command`: **mirador does not pick the program, you name it.**
`[news].open_command` is the same answer, empty by default, run directly rather
than through a shell with the link as its own argument.

`y` copies instead, via OSC 52 — a bare escape sequence, the same shape as the
chime being a raw `\x07`. Base64 is hand-rolled in `clipboard.rs` rather than
adding a dependency for twenty lines, which is the `quick-xml` over `rss` trade
again. **It is write-only, so mirador cannot know whether it worked**, and the
footer says it sent the link rather than claiming it copied one. Verified end to
end under tmux with `set-clipboard on`, which does receive it.

**The shipped feeds are science, space and technology.** Choosing outlets for
general or political news is an editorial act this project should not make on
a user's behalf, and it is the kind that arrives in the issue tracker.

## The watch log — built

Fills the third instrument the design thesis named and nothing had ever
occupied. `watch.rs` holds the log and the rule for what belongs in it;
`widgets/watchlog.rs` draws it; panels report through `Panel::events()`,
drained each tick beside `tick()`.

**Three commitments are what keep it on the right side of the unread-count
rejection, and all three are presentational:** no counter in the frame, no
unread state, and no effect on any other panel's appearance. Read the original
objection closely — "looks like information, is a doomscroll hook, turns a calm
dashboard into a nagging one" — and it is about the *badge*, not about
surfacing change. Give this panel a `3 new` counter and it becomes the feature
that was turned down. There is a test whose failure message says so.

**"Since I last looked" is unknowable and the design admits it.** The dashboard
cannot see you looking, and the moments it most needs to be right are the
glances that touch nothing. mirador enables terminal focus reporting, which is
the closest honest signal, and falls back to the last keypress. Where neither
has fired it draws *no* rule line — a line in the wrong place makes a claim,
where a missing one merely says nothing.

**mirador's handling of focus events is verified; their delivery is not.** This
paragraph long said the whole thing was untestable, on the reasoning that a
headless tmux server has no attached client to have focus — true of *observing*
focus, and irrelevant, because focus events are just bytes on stdin.
`tmux send-keys -H 1b 5b 49` is gained and `1b 5b 4f` is lost, and with a rule
line on screen the first left it alone while the second erased it. **Always send
the second as a control:** if the sequences were being swallowed, neither would
do anything, and only one of them proves that.

**Delivery on a bare terminal — verified 2026-07-30, on macOS Terminal.app with
no multiplexer.** This was the last unverified behaviour in the program, and it
passes: an entry that arrived while away drew the rule line, and the line
*survived* coming back, which is #132's fix meeting a real terminal for the first
time.

The method is the part worth keeping, because inferring delivery from mirador's
own screen cannot distinguish "the terminal sent nothing" from "mirador mishandled
it". **Measure the terminal separately.** A dozen lines of Python that put the tty
in raw mode, write `\033[?1004h`, and log stdin to a file answers it outright —
Terminal.app produced exactly `1b5b4f` on leaving and `1b5b49` on returning. Do
that first, then test mirador; two clean signals beat one ambiguous one.

**iTerm2 was checked the same way on 2026-07-31 and behaves identically** — the
same six bytes, the rule line drawn while away and still there on return. Two
independent terminals agreeing is what turns this from an observation into a
reasonable expectation of the next one. Note that iTerm2 asks for confirmation
before running a script handed to it by `open`, which is a dialog to click, not
a failure.

Still untried: any non-Apple terminal. Focus events do not survive zellij and
tmux needs `focus-events on`; the keypress fallback carries the feature wherever
delivery fails.

**One run out of three showed no rule line, and it did not reproduce.** Recorded
because the temptation was to file it. The failing run differed in that the entry
arrived only after the window came forward, so that was made the variable and
tested directly — and the line appeared anyway. The most likely cause is the test
harness rather than mirador: the screenshot tool hides non-allowlisted
applications, which can shuffle focus and deliver transitions nobody asked for.
**An anomaly seen once, in a rig you built that morning, is more likely to be the
rig.** Reproduce before reporting.

**The log does not persist, on purpose.** A file would come back after a restart
with a hole in it — the hours mirador was not running and observed nothing —
and it cannot mark that hole. Same discipline as weather showing a reading's
age rather than implying it is current.

**The day turning is recorded by the shell, not by a panel.** `App` holds the
date for this and no widget owns it. The todo panel notices a rollover too, but
a dashboard whose day-divider vanishes when you switch off the task list would
be strange — and it is the one source that always fires, which is what keeps the
panel from looking broken on a setup with no calendar and nothing falling due.

**The first read of a calendar is not news.** `AgendaPanel::known` is `None`
until the first successful read, so a startup does not announce every event in
your `.ics`. A log that opens with forty entries is a log nobody reads twice.

## A panel dialog is drawn by the shell, not the panel

`Panel::overlay` returns the open prompt and `App::render` draws it after every
panel, beside the help overlay and the picker. This is not tidiness: panels are
drawn in order, so anything a panel paints outside its own rectangle is painted
over by the panels after it. The zone picker was first written to draw itself
and came out interleaved with the task list, because the clock is panel one and
twelve panels are drawn on top of it.

The corollary is that a panel's `render` must stay inside the rectangle it is
given. Nothing enforces it; the failure looks like a corrupt terminal.

## The two reset flags — built, 1.0.4 and 1.1.0

**They are separate commands, not degrees of one.** `--reset-config` is about
configuration; `--factory-reset` is about everything mirador has written. A test
asserts neither flag sets the other, because the day they blur is the day a
config reset quietly takes somebody's task list with it.

**`--reset-config` has to clear `state.toml`, and the reason generalises.**
Remembered preferences are *deltas against the config* and they outrank it — see
invariant 17. Restore the config and leave them, and the deltas are still
measured against a config that no longer exists: the baseline moves and the
overrides do not. So the old preferences were applied straight back over the
file just restored, and the dashboard came back looking untouched. Reported as
"it displayed my previous screen" (#153), and someone who had only ever changed
their theme would have seen the command appear to do nothing at all. **Any
future file that overrides the config has to be cleared here too.**

**Nothing either flag touches is ever deleted.** Every file is renamed to a
numbered `.bak` beside itself through `store::move_aside`. That is not caution
for its own sake — it is what makes a plain `y` an honest confirmation for a
command called factory reset: the prompt lists every affected file by full path,
and the worst outcome is renaming things back rather than lost work. A typed
confirmation word was considered and rejected on those grounds; it would have
diverged from `--reset-config` for no gain, since the file list is what actually
informs the decision.

**What a factory reset may touch is decided by authorship, not location.** If
mirador wrote it, mirador may set it aside. `calendar.ics` is therefore excluded
even though it sits in mirador's own data directory by default — mirador only
ever *reads* a calendar, so that file belongs to the reader, and moving it would
be destroying data the program did not create. Files at paths the reader chose
with `[todo].file` and its siblings are excluded for the same reason; resetting
the config already stops mirador looking there. `the_owned_files_are_the_ones_mirador_writes`
pins both halves — add `calendar.ics` to the list and it fails.

**Why a config reset cannot restore the default tickers, and a factory reset
can.** `[stocks].symbols` seeds `watchlist.toml` only when that file is
*absent*, which is the whole reason the panel can edit the watchlist at all.
Rewriting the config therefore changes nothing; removing the file is what makes
the seed run again. The same is true of the task and notes examples, which
`load_or_seed` keys on absence for the same reason (invariant 18).

`free_backup_path` lives in `store.rs` beside `write_atomic`, not in `config` —
"do not lose the old file" is that module's job, and three callers need it now.

## Contributions from outside — the first two, and what they cost

The project took its first outside changes on 2026-08-01, both from
[@krflol](https://github.com/krflol): notes clipboard editing (#177) and
`mirador --update` (#182). Recorded because the *process* findings outlived
the features.

**Both surfaced a defect of ours rather than only adding one of theirs.** The
first found that two tests spawned `true`, which does not exist on Windows —
green in CI because GitHub's Windows runners ship Git for Windows and it puts a
`true.exe` on `PATH`, red on any ordinary Windows machine. **A green CI is
evidence about the runner as much as about the code.** The second was the reason
anyone looked at the notes reader closely enough to find #178.

**A contributor's PR is measured against a `main` they cannot see the future
of.** Both of theirs passed CI and then failed to merge cleanly, once on a
CHANGELOG collision and once on something sharper: with #177 and #182 both in,
`run()` came to 101 lines against clippy's 100. Neither branch could see it,
because each was measured against a `main` lacking the other. **Test-merge
before merging** — the check that matters is the merged result, not either side.

**`maintainerCanModify` did not work.** The flag was true on both PRs and
pushing to the fork was refused. What actually helps is telling the contributor
exactly what the conflict is — they rebased #177 themselves, unprompted, within
hours of being told the resolution was keep-both.

**The identity question arrives from outside too.**
[Discussion #188](https://github.com/jchultarsky/mirador/discussions/188) asked
for a terminal widget, opened as a discussion rather than a PR *after* the
feature was already built and tested — which is the right way round, and worth
saying so. The answer was that mirador is a pane inside a multiplexer rather
than a replacement for one; that a terminal panel needs `Ctrl+C` for its child,
which is the one key the project guarantees always gets you out; and that what
the case actually wants is a panel that *watches* a process rather than hosts
one. The filter in "Product decisions already settled" now has to hold against
people who do not know it exists.

**And the answer did not stay a no.** krflol took the counter-proposal — a panel
that *watches* a process — and came back with something larger.
[Discussion #191](https://github.com/jchultarsky/mirador/discussions/191)
proposes external panels as separate processes exchanging bounded, versioned
JSON-lines messages: a working prototype against 1.5.0, an optional Python SDK
in a repository of their own, and three examples chosen to span the range — the
conservative process-watch panel, the terminal as a deliberate boundary test,
and an Audiobookshelf client picked *because* it is obviously not core.

**The owner said yes, and the reason had never been written down anywhere.**
External widgets were in the original vision — "Grafana for the terminal,
personal rather than corporate" — and the reason they were never built is that
every design considered either embedded Python or Lua, or a public Rust API, and
both were worse than not having the feature. A process boundary costs neither,
which is why `panel.rs` no longer declares itself not-a-plugin-API.

That was written when nothing was built and what had been posted was a
position rather than a contract. Both halves have since flipped — the contract
was agreed in text on 2026-08-24 and shipped in 1.6.0 as protocol v1, a
compatibility promise — but the parts stated firmly then are the ones that
held, unchanged, all the way through: `Ctrl+C` stays
host-owned with **no** exception, not even the first press; plugins take input
from the start, because a panel you can only watch is not much of a widget;
**the host does the clipping**, since a plugin cannot be trusted with invariant
19 and the terminal cuts silently either way; an external panel must be visibly
external, because mirador promises it does not phone home and a plugin can; the
host never sees, stores, forwards or logs a plugin's credentials; and **no
PTY**.

**The protocol document is the corpus.** Protocol v1 is a compatibility
promise, and until 2026-09-10 the only frozen wire bytes in the tests were
`{"type":"ready","protocol":1}`.
`every_documented_wire_example_is_exactly_what_the_code_speaks` now reads
every JSON example out of `docs/plugin-protocol.md` at test time — the way
`docs.rs` reads this file — and holds the code to it in both directions: each
host-to-plugin example must equal, as a whole value, what `HostMessage`
serialises when built through the real encoders (`canonical_key`,
`mouse_kind`), and each plugin-to-host example must decode under
`deny_unknown_fields`, with every `PluginMessage` variant appearing in the
document at least once. A variant added to `HostMessage` without a sample
does not compile, because the sample list is checked by an exhaustive match.
Checked both ways by editing the document: renaming `columns` in the resize
example fails it, and adding a `code` field to the error example fails it.
Which means **the document is now load-bearing**: change the wire format and
the document in the same commit, or the build says so.

**The boundary is *a view with controls* versus *a host for another program*,**
and the audiobook client is what settled it. Off-axis-ness is not the test —
that plugin is as far from the four questions as anything could be and is
entirely welcome, because it is still a view. A terminal is a different kind of
thing however on-topic its contents happen to be. The line is not crisp and the
reply said so rather than writing a rule that would not survive its third
example.

## Recently settled, so it is not re-litigated

**The calculator is a tape, and the first version was a big number.** It shipped
in 1.3.0 drawing the answer in block numerals, and the owner rejected it on
sight as "too plain … the result is a giant number". The reasoning that produced
it was *the clock and the pomodoro use them*, which is a resemblance and not a
reason. Those two show one continuously changing value you **glance** at, and
the numerals exist so it reads across a room. A calculated answer is read once
and checked against the working that produced it — a different job.

There was an arithmetic tell available the whole time and nobody did the sum:
block numerals cost six cells a digit, so a twelve-digit result wants ninety-four
columns. In the shipped slot the numerals only ever appeared for answers small
enough not to need them.

What replaced it came out of reading what calculators actually are.
[Soulver](https://soulver.app/) was built on the observation that copying a
physical calculator wastes the display, and that the answer belongs *beside* each
line rather than in one register. Printing calculators survive in accounting
because a tape is an **audit trail** — it is what lets you check the entry three
lines back — and they have printed in two ink colours for a century. And
right-alignment of figures is not decoration: it is what puts units under units
so a column can be scanned.

So: the shared grid, a `WORKING` and `RESULT` column, oldest at the top and the
live entry at the foot where a tape feeds from. It is also the design thesis
being followed rather than decorated — the watch station has an adding machine on
it, not a seven-segment display.

Two details are worth keeping. **Results are aligned on the decimal point**, and
the padding that does it counts against the column: a ten-cell answer beside a
two-place fraction was pushed back over the edge and the grid ellipsised it,
which undid the whole reason `fit_result` exists. Alignment gives way before a
digit does. And **the live row is the brightest thing in the panel**, because it
is where the cursor is — the first draft had it dim, which put the faintest
thing on screen exactly where the eye was. Attention runs *down* the panel:
muted tape, body-weight last entry, brass live answer.


**The screen-tightening pass of 2026-09-09, and the one real defect in it.**
A review of what the dashboard spends its cells on, asked for as a cosmetic
question and answered mostly that way — seven changes, of which one was a bug.

**The method is the part to reuse: drive the build at 120, 100, 80, 74 and 68
columns and read the captures.** Every finding below is invisible at the
default width and obvious under pressure — a title collapsed to `┤…├`, a
markets panel spending a third of its rows on a constant string above a symbol
whose price had been dropped, a summary line that kept a duplicate and threw
away the sort mode. The test suite was looking at none of it, because the
suite renders at sizes chosen to make assertions pass rather than to make the
layout hurt.

- **`Ctrl+arrows` is drawn rather than spelled: `Ctrl+←→↑↓`.** It was the only
  spelled-out arrow in a program that draws them everywhere, and it sat *in the
  same legend line* as `←→↑↓ move`, `Shift+↑↓ move row` and `↑↓ at edge new
  row`. The pair now reads as one idea — the same arrows, plain to move and
  with Ctrl to resize. Two cells narrower as a side effect. The four glyphs are
  East Asian Ambiguous, so a terminal set to wide ambiguous draws them as two
  where `unicode-width` says one; the legend has shipped them since #100 with
  nothing reported, and hints drop whole, so the worst that costs is a hint
  dropped one column early. Six literals had to move together — `GLOBAL`, the
  arrange legend, `--help`, the README four times, the plugin protocol doc —
  which is the drift the CHANGELOG already records once.

- **The hint gap is two spaces, not three** (`HINT_GAP` in `app.rs`, named so
  the bar, the legend and the test that rebuilds the bar cannot disagree).
  With the arrows, the whole status bar now fits from **83 columns where it
  needed 92**.

- **The clock's date line was cut silently, and that was the defect.** It was
  handed to a `Paragraph` in a rect narrower than its text, so the *terminal*
  did the cutting: `WEDNESDAY 09 SEPTEMBER` arrived at 80 columns as
  `WEDNESDAY 09 SEPT`, a complete-looking abbreviated month. Every other cut on
  the same screen said `…`. Invariant 19's prose rule and invariant 9 both, in
  one three-line block — the width was measured with `chars().count()`, and
  `date_format` is the reader's, so it can hold any text at all.
  `the_date_line_says_when_it_has_been_cut` sweeps widths against an ASCII and
  a double-width format, and asserts that some width in the sweep actually cut
  something, because the first version of it could not have failed.

- **The tasks panel printed its open count twice** — `┤4 open├` in the border
  and `4 open` in the summary row two lines below. The drop order made it
  worse: at 80 columns the summary kept the duplicate and dropped the sort
  mode, which is written down nowhere else. The count comes back only when a
  failed save takes the border for `unsaved!`.
  `the_open_count_is_shown_once_and_by_the_border`.

- **A title cut down to nothing but its ellipsis is no longer drawn.** The CPU
  panel at 80 columns rendered `╭┤…├─┤18 cores├╮`: three cells saying a title
  was cut and nothing about which panel this is. The jump key keeps its
  segment, because `┤4├` still answers a question.
  `a_title_cut_down_to_its_ellipsis_is_not_drawn`. Note this does *not* reverse
  the counter-before-title budgeting, which is a separate recorded decision.

- **`via yahoo` moved into the frame** (`┤7 · yahoo├`) and the row under the
  board is now reserved only when it has something to say. It was a constant
  string holding a row open for ever in the panel with the fewest — at 80
  columns, one row in three, above a symbol whose price had already been
  dropped for want of width. The default 120-column dashboard gained a fourth
  visible symbol. **The consequence is a footprint that changes**: a failing
  fetch takes its row back from the board, so a panel sitting exactly at
  `max_height` scrolls its last symbol out of view while the failure shows.
  That is a departure from the always-paint-the-track rule the graphs follow,
  taken deliberately — the alternative was a blank row under every healthy
  watchlist, which is what invariant 15 refuses, and the list scrolls so
  nothing becomes unreachable. `max_height` dropped from `rows + 2` to
  `rows + 1` to match. `a_calm_panel_spends_no_row_on_saying_where_its_prices_came_from`.

- **The notes panel had the same duplication and was fixed the day after**,
  which is the part worth keeping: the review that found it in `todo` looked
  at `todo` and stopped. What caught the second one was screenshotting the
  *rendered README* and seeing the two drawings near each other — `┤4 open├`
  over `4 open` in one and `┤1├` over `1 note` in the next. Its row is now
  reserved only for an active search or a failed save taking the counter for
  `unsaved!`, so a calm panel gives the row to the list and the note it points
  at. An empty panel has no counter either, and kept the row for `no notes`
  until its message said `No notes yet` straight beneath it — the count twice
  again, in a row the message needed; the tasks panel's sort order over an
  empty list went the same way. Same footprint trade as the markets row, taken
  for the same reason.
  `the_note_count_is_shown_once_and_by_the_border`.

  The general lesson is about the docs rather than the code: **a static drawing
  in the README cannot be caught by any test that reads the program**, and the
  width guard added with it only checks that a box is a rectangle, not what the
  box says. After changing what a panel draws, grep the README samples for it.
  Two of them were stale within an hour of 1.10.0 — the tasks summary and this.

  The README's *key tables* are a different matter and are now checked:
  `every_key_table_in_the_readme_matches_the_bindings_it_describes` compares
  each table — global, tasks, pomodoro, calculator; the other panels document
  keys in prose — against the `Binding` labels in both directions. A key the
  README names must be one the panel declares, and every *primary* key must be
  in the table; extras may be left out, being aliases. Both sides spell keys as
  prose (`j / k`, `+/-`, `` `1` – `9` ``, `` `Enter` or `=` ``), so the
  comparison is between tokens, and only an en dash joins a range — the minus
  key is spelled with the ASCII one. On its first run it found the calculator
  taking `.` and `=`, documented in the README, with neither in the labels `?`
  shows; the labels were wrong, not the README.

- **The help overlay's key column is sized to the keys on show**, not to a
  hardcoded 12 — which was the width of the longest key in the program, so `q`
  was followed by eleven spaces in every overlay ever drawn. Still capped at
  12, because a plugin names its own keys.
  `the_help_overlay_sizes_its_key_column_to_the_keys_it_shows` measures against
  the widest key actually present rather than against the number 9, which would
  pass just as happily if the column went back to being a constant.
  `render_help` hit clippy's hundred-line limit doing this and was split at
  `App::help_lines` — the same wall `run()` hit when #177 and #182 landed
  together.

**The layout grid stays two levels** — `rows: Vec<Row{height, panels}>` — rather
than becoming recursive splits. Nested splits would make `[layout]` unreadable
and un-hand-editable, and would break the textual-edit approach the whole
persistence story rests on. The known cost is that panels of unlike natural
height in one row waste space; the mitigation is that arrange mode makes it
easy to group like with like.

**The default is four rows of fourteen panels**, re-measured at 120x40 on
2026-09-11 when `memory` joined it: nothing truncates, every panel is legible
and no frame title is clipped. It was thirteen from 2026-08-01, when the
calculator arrived, until then.

**`memory` is the fourteenth, and it went where the calculator could not.**
It is the missing quarter of "what compute is available" — every monitor this
program borrows from pairs CPU with memory before it shows network — and it is
`cpu` with a different sample: the same braille history, the same meter, and
*the same gradient*, deliberately. A `memory_gradient` key would have been a
line in nineteen theme files for a distinction between two gauges of one
instrument that nobody would see; the cpu ramp colours both. The instrument
row now holds five, and the arithmetic that refused the calculator a place
there still holds: `stocks` keeps its 30 and its change column, and memory's
cells come from the three panels that scale — pomodoro 24 → 17, cpu 20 → 17,
network 26 → 20, memory 16. At 120 columns that costs the pomodoro its
`25m focus · 5m break` line (dropped whole) and nothing else; the border
counter says whole gigabytes because `64.0 GB` cost the title its last two
letters. `s` toggles a swap row, drawn only when the machine has swap.

Where the thirteenth went was decided by arithmetic rather than taste, and the
arithmetic is worth keeping. The instrument row was the obvious home — a
calculator belongs beside the pomodoro and the graphs — and it is the one row
that could not take it. A fifth panel there drops `stocks` from 36 cells to 30
at 120 columns, and it needs 35 to keep the change column that 1.1.2 went to
some trouble to save; `network` loses its upload rate a little further down the
same slope. So it sits on the reading row instead, where the two neighbours are
prose that wraps. **Prose gives way more gracefully than a table does**: a
narrower paragraph is still the whole paragraph, where a dropped column is a
fact the reader no longer has.

The knock-on is worth knowing rather than fixing: jump keys only go up to `9`,
and slots are numbered in row-major order, so the last **five** — `pomodoro`,
`stocks`, `cpu`, `memory` and `network` — have none (four, until `memory`
joined the row on 2026-09-11).

This paragraph first said `pomodoro` joined `cpu` and `network`. That undercounts
by one and names the wrong set: adding the calculator pushed `stocks` past the
end as well. Worth having recorded, and it went unrecorded in the very paragraph
that spends four lines protecting `stocks` from losing width. The blank space in the clock is
inherent to a row sharing its height with weather rather than being waste to
reclaim. Arrange mode can open, close and now reorder rows, so the row count is a
gesture rather than a number shipped for everyone.

This paragraph said "three rows … all ten panels" until that re-check. It was
true when written and quietly stopped being true when the agenda and news panels
joined the default layout — nothing in the build notices, because no test asserts
the shipped `[layout]` has any particular size. If you add a panel to
`assets/default_config.toml`, this is the sentence that goes stale. It goes
stale the other way too: the README's caption said "All fourteen panels" until
the battery and temperature panels made sixteen widgets of which fourteen are
placed, and "all" stopped being true without a number changing. It now says
"the fourteen default panels".

**`layout_edit` has two paths and the split matters.** Numbers-only changes are
still one-line edits, because rebuilding a row would reflow a hand-aligned
block on every `Ctrl+arrow` repeat. Structural changes rebuild the row from
captured panel entries — a panel's line *plus the comments above it*, looked up
across the whole block so a moved panel takes its explanation with it. Before
this, reordering within a row failed *silently*: the loop matched by name, saw
both panels still present, emitted nothing, and the round-trip check refused a
change the user had watched happen.

**Esc cancels in arrange mode and commits in the picker.** Inconsistent, and
deliberate: each picker change is one keystroke to undo, an arrangement is not.
The mode's legend names both keys, so there is nothing to guess.

**Ctrl+C in arrange mode keeps the arrangement**, as Keep would; only Esc
discards one. The owner decided it on 2026-10-07, when review of the P1 fixes
noticed nothing said either way: Ctrl+C is the way out that always works
(invariant 2), and leaving should not throw away work that is on screen. A
resize made inside the mode is held back from the settle timer until the mode
ends, so Esc can still undo it.
`ctrl_c_in_arrange_mode_keeps_the_arrangement` pins it.

## The road to 1.0.0

1.0 is not "everything is built" — that was true at 0.14.0. It is a promise, and
the promise has three parts: **your config keeps working, your data files keep
working, and there are no known crashes or hangs.** Everything below exists to
earn one of those three.

Ship 0.x releases freely along the way. A version number is cheap; the 1.0 one
is not, because it is the one people quote back at you.

### Phase 1 — finish the adversarial review

**`themes`: done.** One finding and one non-finding.

A theme name was used as a path component without checking, so
`theme = "../../elsewhere"` read and parsed a file outside the themes
directory. Nothing escalates — the config and anything it reaches belong to the
user — but a name whose meaning depends on where the config happens to live is
not a name, and the failure messages quote whatever it reached. Letters, digits,
dash and underscore now, which admits every bundled name and excludes
separators, `..` and the empty string. `inherits` goes through the same door.

The non-finding is worth as much: `substitute` recurses through nested tables,
and the bound on that recursion is the TOML parser's, not this module's. Fifty
thousand nested inline tables are refused before they ever become a `Table`.
Pinned by a test, because the bound lives in a dependency and would leave with
it.

**`quote`: done.** It found no defects at the time. The 2026-10-06 code review
found two overflows it had missed, and review of their fix found a percentage
that took a negative close's sign; each is recorded below with what now meets
it. What held is worth recording *why*, because the reasons are load-bearing
and easy to remove by accident:

- Numbers too large for an `f64` are refused by the JSON parser before any
  guard sees them. That is stronger than a downstream check and it is why none
  was written for them — so a future move away from `serde_json`'s strictness
  would need one. **Two numbers it accepts can still make one**, which this
  pass missed: `1e308` less `-1e308` is infinite, and so is `1e308` over a
  close of `1e-10`. `parse_chart` now refuses a quote whose change or
  percentage is not finite.
- `change_pct` returns zero rather than infinity for a previous close of zero,
  and the sparkline returns its middle glyph for a series with no span. Both
  divisors are guarded at the point of division. The zero is honest only while
  the price has not moved either, so `parse_chart` refuses a moved price beside
  such a close rather than let `+0.00%` stand beside the whole price as change.
  And `change_pct` divides by the close's size, not the close: a close can be
  negative — oil futures settled at −37.63 in April 2020 — and dividing by it
  signed put `-50.00%` beside a rise of `+5.00`, which this pass missed too.
- Symbols reach the URL through a strict RFC 3986 unreserved allowlist, so
  nothing in a symbol can alter the request — while `.` passes through, which is
  what keeps `BRK.B` working.

All four market-data promises are enforced rather than merely written down, and
were re-checked: no key anywhere, `WatchlistFile` carries symbols and no prices,
`refresh_secs.max(60)`, and `stagger_ms.clamp(100, 10_000)`.

**`store` and `state`: done.** Three findings, all about data rather than
speed.

`write_atomic` used one `.tmp` name per *file*, not per *write*. Two mirador
windows — one per monitor — then raced for it: eight concurrent writers failed
2,100 of 2,400 saves, and a failed save is reported, so the second window filled
with complaints. Behind that sat a narrower hazard: `File::create` truncates, so
a second writer emptied the first's half-written temporary and the first would
have renamed *that* into place. Never reproduced, and it needs no reproducing to
be worth removing. Names are unique per write now.

A rename installs a new file, created per the umask, so `chmod 600` on a task
list was widened to 0644 on the next save. Permissions are carried across.

And invariant 17 was broken again, by a new route. `[agenda].file` ships
commented out, so `from_config` produced `None` while the panel reported a
*resolved* path — they differed, so one keystroke anywhere wrote the resolved
default into the state file, after which editing `[agenda].file` did nothing.
The rule is not only "compare against the config"; it is **compare against the
config in the same terms the panel will report**. A test now asserts that an
untouched default dashboard writes nothing at all.

**Per-frame allocation, swept across twelve of the thirteen panels: no further
offenders.**
Three fixes of the same shape in one day looked systemic, so it was measured
rather than argued about. It was not systemic; the agenda was an outlier.

The property that matters is not the size of the number, it is what the number
scales with. **A panel may allocate in proportion to what is on screen. It must
not allocate in proportion to how much data you have.** The agenda broke that —
a recurring calendar expands, and it cloned the expansion four times a frame —
and nothing else does. Verified by loading 5 items and then 500: `todo` stayed
at 667 allocations a frame both times, `notes` at 783 and 768.

For reference, allocations per frame with each panel alone, all thirteen,
re-swept **2026-08-24** at 120x40 with a fresh `HOME` per run. The shell —
frames, layout, status bar — is bounded by the smallest figure, so it costs at
most ~80 here. Every figure was stable across its 20 sampled frames:

```
weather 831   calendar 568   stocks 425   clocks 325   todo 303
pomodoro 197  notes 180      calculator 122
cpu 107       agenda 102     network 102  watchlog 86   news 80
                                          (whole dashboard: 1143)
```

Two notes on the rig, because the original sweep's figures were roughly
twice these and the difference is not a regression in either direction.
Frames were *forced with an unbound key* (`F6`) rather than waited for —
a panel whose `tick` returns false never redraws an idle single-panel
dashboard, so a purely idle rig cannot measure `calculator`, `todo` or
`notes` at all. And the code has moved since the first sweep: `notes`
falling from 1118 to 180 is #178's caching meeting the measurement — the
old figure had the reader wrapping the whole body every frame.

The calculator was additionally probed against its own data the same day,
and holds the rule: 122 a frame with an empty tape, 256 with five rows on
screen, 981 with the panel full — and **still 981 after a hundred further
entries past the full screen**, with the tape at its 200-entry cap and the
overflow path exercised. About 27 allocations a visible row, and the
arithmetic closes: (981 − 122) / 27 is the ~32 rows a 40-line panel draws.
Flat in the data, linear in the screen.

Nothing here is worth optimising. A thousand small allocations a frame at about
one frame a second is ordinary work for building styled spans, and the
measurement exists to catch *growth*, not to be minimised.

**To repeat the measurement:** put a counting `GlobalAlloc` in `main.rs`, wrap
the `terminal.draw` call in `App::run` to record the delta, and write it to a
file each frame. Drive frames with an unbound key under tmux rather than
waiting for ticks — the delta wraps only the draw, so the keypress itself
costs nothing, and every panel yields frames on demand. `unsafe_code = "forbid"` in Cargo.toml has to be relaxed for
that build, so do it on a scratch branch and check `git status` is clean
afterwards — shipping that lint relaxed would be a worse bug than any it found.
Then generate one config per widget with a single-panel `[layout]` and run each
for a few seconds.

**The fix to copy, if a panel ever does break the rule:** cache the shared state
in the panel when `tick` sees the generation move, and have `render`, `counter`
and `alert` read the cache. `agenda` and `news` both do this.

**`ical` and the agenda panel: done.** The parser itself held up — two
thousand recurring events in 32ms, `COUNT=999999999` clipped by the window,
fifty thousand folded lines and twenty thousand nested components all bounded.
The panel around it did not: `render`, `counter` and two key handlers each
cloned the whole expanded event list, at 210,000 clones per thirty idle seconds
against three hundred daily meetings. `counter` was the worst of them, being
called on every frame with nothing guarding it. All four now read a cache
filled once per tick.

Also bounded the `.ics` read at 10MB, matching what `ureq` already enforces on
the network side. Reading a calendar costs several times its size.

**`theme_picker`: done.** One finding, which is a thin haul and worth saying so
rather than dressing up — the module is mostly declarative drawing, and it was
written with `prompt`'s lessons already in hand.

`render` reserved `self.names.len() + 2` lines and drew at most `ROWS`. With
five thousand themes on disk that is room for 5,012 lines every frame to push
14. Nobody has five thousand themes; the number was never the point. The rule
about allocating in proportion to what is on screen rather than to how much data
sits behind it was written down three days before this module broke it, which is
the useful part of the finding.

**The first test written for it could not fail**, and that is the second useful
part. It counted theme rows reaching the screen — but `take(ROWS)` caps those
whichever way the reservation is written, so it passed with the bug in place.
The fix was to split the line building into `ThemePicker::lines` and weigh the
`Vec`'s own capacity, which is the thing that was wrong. Same trap as the id
reuse test and the `default.toml` drift test; the tell each time is that the
assertion is about a *consequence* that the bug does not actually change.

Non-findings: no panic anywhere from 1x1 to 5x5, with and without a list long
enough to scroll — unlike `prompt`, this module never indexes the buffer itself,
so ratatui's own clipping covers it. And live preview costs about **30µs per
keystroke**, measured across all ten bundled themes, including the filesystem
stat that checks for a user override. That is a fair question to ask of a dialog
that re-resolves a theme on every cursor move, and the answer is that it does not
matter.

**`chart`, `samples` and `glyphs`: done.** Five findings, and the interesting
thing about them is the split: four were *latent* — a hole in a public function
that no current caller can reach — and one was live, in a module these three
led to rather than in any of them.

Latent, all now closed because the guards cost a line each:

- `samples::push_bounded` spun for ever on a capacity of 0. `buffer.len() >= 0`
  is always true for a `usize`, and `pop_front` on an empty deque returns `None`
  without breaking anything. Unreachable through `capacity`, which floors at 1,
  and both callers go through it.
- `chart::BrailleGraph::render` panicked when handed an area larger than the
  buffer, because indexing a `Buffer` out of bounds does. Every ratatui widget
  clamps; this one did not. Panels take their rects from the layout, so nothing
  passes one today.
- `glyphs::width_of` overflows `u16` at about ten thousand characters and panics
  in a debug build. Its two callers pass `"00:00:00"` and a formatted clock.
- `glyphs::utility` can make text *wider*: uppercasing is not one-to-one, so `ß`
  becomes `SS` and `ﬄ` becomes `FFL` — ten characters in, thirty cells out.
  Measuring the argument instead of the result is therefore wrong. Documented on
  the function rather than "fixed", because the behaviour is correct.

Live, and the one that mattered: **`feed` bounded nothing it parsed.** Following
`utility` back to its one caller that takes text mirador did not write —
`news::masthead` — led to the parser, where a story's title, link and source had
no length limit at all. Everything downstream runs per *frame*: the title is
wrapped on every draw and the source uppercased on every draw. Measured before
fixing, a 2 MB headline wrapped to 40,000 lines and cost **72 ms a frame**, and
`ureq`'s body cap allows five times that. A feed is the one input to this program
somebody else writes, and it could decide how much work the dashboard did.
Titles are clipped to 400 characters at parse, links to 1,000, source names to
80 — all far above anything real, and a test pins that an ordinary headline is
untouched.

That is Phase 2's exit criterion for `feed`, reached from Phase 1.

Non-findings, recorded because they were checked rather than assumed: the graph
survives `u64::MAX` data against a `u64::MAX` scale, data far above its scale,
and a scale of zero; `level()` is safe against NaN and infinity because
`f64::max` returns the non-NaN operand and an infinite cast saturates; and
`lerp` cannot leave `0..=255`, because `step` is clamped to `span` first.

**`arrange` and `selection`: done.** Two findings, both in code that had a test
sitting next to it which could not fail.

`promote` broke the one rule its own module header states. Splitting a row's
height in two read `source.height.max(2)`, so a row of height **1** produced two
rows of 1 and grew the total by one — and heights are relative weights, so
`[1, 1]` becoming `[1, 1, 1]` takes an untouched row from half the screen to a
third of it. Reachable without doing anything odd: `LayoutRow::default()` is
height 1, nothing in `validate` bounds heights, and a `[[layout.rows]]` entry
written without a `height` gets the default. It now doubles every row before
splitting, which preserves every proportion exactly, and a height of 0 stays 0
rather than being forced up to 2.

`a_move_never_changes_what_the_weights_add_up_to` could never have caught it —
every height in its fixture is comfortably above two. The replacement asserts
the property the rule is actually about: an untouched row keeps its *share*.

`selection::up` did not clamp its starting index against `len` where `down`
always had. A list that gets shorter can leave the selection past its end —
`news` and `watchlog` both bound movement by what they last managed to *draw*,
so making the panel shorter does exactly that — and the two directions then
disagreed: `down` pulled a stale index back into range, `up` walked it down one
row at a time with nothing highlighted the whole way. This is the same complaint
as the zone picker's missing scroll, one module over.

Non-findings worth recording. `row_at` maps one screen row to one list index,
which would be wrong for a multi-line `ListItem` — `news` builds one — but news
does not use `row_at`; only `todo`, `notes` and `stocks` do, and all three draw
one line per row. And `insertion_point` cannot divide by zero or see a NaN,
because `weight` floors each panel at 1.

Found while driving arrange mode in a real terminal, and left as a known
limitation rather than fixed: **`layout_edit` can only rewrite the
`rows = [ … ]` form**, not a layout spelled with `[[layout.rows]]` sections.
Both load; only one can be edited. That is not silent — it is an alert — but the
message said "no `[layout]` rows found" about a file that visibly has rows,
which reads as a bug. It now names the form it wants, front-loaded so the useful
clause survives the status bar's truncation on a narrow terminal.

**`layout_edit` and `migrate`: done.** Found that both flattened CRLF to LF —
`str::lines()` strips the `\r`, so a Windows config was rewritten entirely
because one panel moved. `store::line_ending` now carries the file's own ending
through both. `migrate` had a third site the first fix missed, in a `writeln!`
that hard-codes `\n`; the test caught it, which is the argument for writing the
test before believing the fix.

Also added: eighty-eight structural mutations of the *real shipped config*,
asserting the only two acceptable outcomes — applied and exactly right, or
refused and untouched. "Wrote something plausible" is the outcome this module
exists to make impossible.

One pass covered the code written on 27 July and found a hang and two per-frame
allocation faults. The rest of the program has not had the same treatment.

**Phase 1 is complete.** Every module has been read adversarially, and every
finding is either fixed or recorded above with the reason it was left.

Two patterns ran through the whole pass and are worth carrying into Phase 2.
**Most findings sat next to a test that could not fail** — counting characters
where cells were the bug, summing weights where proportions were the bug,
counting drawn rows where the allocation was the bug. The tell is always that
the assertion is about a consequence the bug does not change. And **the live
defects clustered at the edges**: unbounded third-party feed text, a terminal
resized to one column, a list that got shorter. The interior arithmetic was
mostly right.

### Phase 2 — harden the untrusted-input boundary

Five things consume input nobody here controls: `ical` (your `.ics`), `feed`
(third-party RSS), `layout_edit` and `themes` (hand-edited TOML), and
`grid::wrap` — which is where the hang was, fed by third-party headlines.

That is not a coincidence and it is the strongest signal from the review: the
one hang found was at exactly this boundary, in the one function that loops over
attacker-influenced text. Property tests over generated input are the cheap
version and want no new tooling; a fuzz target is the thorough one and wants
nightly.

**`ical`: done.** Three findings, two of them crashes, and the pass is worth
reading as a lesson about Phase 1 rather than only about this module.

Phase 1 declared `ical` clean. It had tested the parser at **scale** — two
thousand recurring events, `COUNT=999999999`, fifty thousand folded lines,
twenty thousand nested components — and never varied the *alphabet* or the
*shape*. Both crashes were sitting in plain sight the whole time:

- `vevents` read `line.len() > 6 && line[..6].eq_ignore_ascii_case("BEGIN:")`.
  Slicing a `&str` at a byte offset panics when that offset falls inside a
  character, so any line in a `VEVENT` with a multi-byte character straddling
  byte 4 or 6 brought the dashboard down. `日本語日本語` does it; so does
  `abcé`. A calendar is somebody else's file and international text in one is
  not an edge case. Now `starts_with_ci`, comparing bytes.
- `INTERVAL=999999999` with `FREQ=DAILY` panicked *inside jiff*: `Span::days`
  panics rather than erroring above about seven million. Now the `try_` setters,
  with a refusal treated as a rule that has run out of road. Deliberately not a
  constant of our own — encoding jiff's bounds here would be a second copy of a
  dependency's number, the same trap the TOML nesting bound in `themes` avoids.

The third is memory, and it is the one the byte cap was supposed to prevent.
`read_calendar` refuses a `.ics` over 10MB, but **the cost of reading one is per
line, not per byte**: every line becomes a `String` in a `Vec`, and a `String`
is 24 bytes before it holds anything. Measured at a flat 24x — a 10MB file of
bare newlines produced **240MB of `Vec`** before a single event was parsed.
`MAX_LINES` now caps it at 400,000, which is more lines than a maximally-folded
10MB calendar holds, and hitting it is reported through `Calendar::skipped`
rather than silently losing the rest.

The generator that found the second one lives at the foot of the module. It is
hand-rolled and deterministic — `proptest` and `arbitrary` both do this better
and neither is worth a dependency here, because what matters is the *corpus*.
Every fragment in it is there because of something in the parser, not sampled
from all possible bytes. 40,000 generated calendars run clean at a worst case of
235µs; the committed test runs a subset that fits CI, and `probe_wide_sweep` is
`#[ignore]`d for the full run.

**`grid::wrap`: done.** Three findings. The module's own arithmetic was the
smaller half — the larger one was that mirador was handing the same text to
*ratatui's* wrapper, which crashes on it.

**The live crash: `Paragraph::wrap` indexes past the end of the buffer.** Two
ways in, both reachable without doing anything unusual. A double-width glyph
inside a word too long for a **two-cell** area — `"a🌞b"` is enough — and a
**leading combining mark**, a grapheme with no base character, which throws the
accounting off at *any* width. It is a panic, not a misdraw: the dashboard dies.
Reachable from a note, a task's notes, or a fetch error, and emoji in prose is
ordinary. The height matters as much as the width, which is why nothing had ever
seen it: the fault lands on a *later* row, so a one-row pane never reaches it.

The fix is that **ratatui never wraps anything mirador did not write**.
`grid::wrapped` wraps first and the `Paragraph` is given no `Wrap` at all, which
keeps wrapping in the one module that measures in cells and is tested against a
corpus of wide glyphs. Four sites moved: the note title and body, the task form's
message, and the task notes; plus weather's fetch error, which comes off the
network. Two `Wrap` calls remain on purpose — the help overlay and the delete
confirmation are code-written ASCII, and the confirmation's one variable line is
already `truncate`d to the width, so neither ever wraps untrusted text.

`ratatuis_own_wrapper_is_why_this_module_wraps_first` pins the dependency bug the
way the TOML nesting bound is pinned, and **says in its failure message that a
fix upstream is good news** rather than something to delete the assertion over.
Reported as [ratatui#2679](https://github.com/ratatui/ratatui/issues/2679), with
a standalone repro and two passing controls — the same text without the leading
mark, and plain ASCII at width 2 — since what makes the report useful is the
pair that *does not* crash. The root cause is `render_line` advancing `x` by each
grapheme's width and indexing the buffer unguarded, trusting `WordWrapper` never
to yield a line wider than the area; that invariant is what breaks.

The other two were in this module, and both are the Phase 1 pattern again:

- **`wrap` and `wrapped_height` had drifted**, in both directions. The height
  measured an over-long word by subtracting `width` a row at a time, which is
  only right when every glyph is one cell — `日本語` at width 3 wraps to three
  rows and measured two, and `中文标题` at width 1 wraps to four and measured
  eight. A panel sizes itself with one and draws with the other. They are one
  function with two consumers now, so they agree by construction; the counting
  path still allocates nothing, which is what a scroll clamp over a whole note
  body needs.
- **A blank row after a line consumed exactly.** `wrap("🌞🌞", 1)` came out as
  three rows, the last one empty — a wasted line under every headline that ends
  on a boundary. A blank line the author *wrote* still gets its row.

`wrapping_produces_exactly_as_many_rows_as_it_measures` sat directly on top of
the first of those and passed throughout, because every sample in it was ASCII
and every width was 8 or more. Not a test that could not fail — a test that was
never handed the input that would fail it, which is the same thing in practice.
Both fixes were checked by breaking them on purpose.

**`layout_edit`: done.** Two findings, and the pass is mostly a lesson about
which *axis* a sweep varies.

Phase 1's `no_mutation_of_the_shipped_config_produces_a_wrong_file` runs
eighty-eight mutations — of the **desired layout**, against one fixed piece of
text. The text is the half a person edits by hand, and it was never varied at
all. That is the `ical` shape exactly: tested at scale on one axis, never on the
alphabet or the shape of the other. `no_mutation_of_the_config_text_produces_a_wrong_file`
is the missing half — CRLF, tabs, no spaces around `=`, CJK and emoji and
combining marks and RTL text in the comments, quotes inside comments, numbers at
the edges of their type. Its coverage is asserted *exactly*, because three of
the mutations are invalid TOML on purpose and a sweep that quietly stopped
parsing its own fixtures would pass while testing nothing.

**That exact assertion promptly failed on Windows, and the reason is a trap
worth keeping.** The repository had no `.gitattributes` then, so a Windows
checkout wrote `assets/default_config.toml` with CRLF — and a mutation that
replaces every `\n` then produces `\r\r\n` and stops being the mutation it is
named after. Two of the eighteen quietly became invalid TOML, so 13 parsed where
15 were asserted. The asymmetry that hides this is the part to remember:
**rustc normalises CRLF to LF inside string literals, and `include_str!` does
not.** So a fixture written as a `const` in the source is LF on every platform
while one pulled in from a file is whatever git wrote, and two tests that look
identical are not. Reproduced locally by converting the fixture before use,
which is also how the fix was checked — the sweep now passes under either
checkout.

Since 2026-10-07 `.gitattributes` says `* text=auto eol=lf`, so a checkout made
through git is LF on every platform. **Anything built on `include_str!` should
still normalise first**: the attribute binds git and nothing else, and a
downstream packager unpacking a tarball, or a checkout with its own settings,
need not honour it.

**A widget named twice silently destroyed a comment.** Entries are looked up by
widget name, so a name used twice has no entry that is unambiguously its own:
rebuilding a row wrote one of the two entries for *both* panels, so the
surviving comment captioned a panel it did not describe and the other was gone.
The layout came out correct, which is why the round-trip check passed it — **a
shape comparison cannot see a lost comment**, and comments surviving is the
entire reason this module edits text instead of reserialising. Neither the
picker (a toggle) nor arrange mode can produce a duplicate, so the file is
hand-written; refusing is what this module already does when it cannot edit
confidently.

The refusal is **as narrow as the problem**, and that is the part worth keeping.
Only a rebuild reuses an entry, so the check sits in `panel_lines` rather than at
the top of `apply`: a plain `Ctrl+arrow` resize rewrites digits on the lines they
are already on, touches no entry, and still works in a file like this. Both
directions are pinned — remove the guard and
`a_widget_named_twice_is_refused_rather_than_losing_a_comment` fails; widen it to
the top of `apply` and `a_resize_still_works_even_where_a_rebuild_would_not`
fails. Checked by doing both.

**`after_key` spun for ever on an empty key.** `find("")` matches at the cursor
and consumes nothing. Unreachable — all four callers pass literals — and guarded
anyway, for the same reason as `samples::push_bounded` at capacity zero: one
line, and a hang is the one failure a dashboard cannot recover from.

Non-findings, recorded because they were checked rather than assumed. Edits are
sorted by anchor and applied in reverse, and an insertion anchored where a
deleted row's span begins looked like it could collide; it does not, and the
rows come out in order. And every byte-offset slice in the module — `strip_comment`
(since moved to `store.rs`, so `migrate` reads comments the same way),
`quoted_value`, `after_key`, `set_number` — indexes at a character boundary by
construction, so the multi-byte panic that `ical` had cannot happen here.

**`themes`: done.** Two findings, and both are about the same thing Phase 1
missed here: it read this module for *correctness* and found the path traversal,
but never asked what anything **cost**.

**Nothing bounded the size of a theme file.** `ical` got a 10MB cap for exactly
this and `themes` had none, which matters far more than the size of a theme
suggests — **the `t` picker re-resolves from disk on every cursor move.** That
is what makes live preview work, and it puts the cost of reading a theme on an
arrow key. Measured: an 8MB file took **233ms** to resolve against the ~30µs
the bundled ones cost, which is not a slow picker but one that appears to have
hung. `inherits` then multiplies it by up to `MAX_DEPTH`, and the depth check
runs *after* each file is read — a chain of twenty 2MB files read 34MB before
refusing on depth. `MAX_THEME_BYTES` is 256KB, more than a hundred times the
largest bundled theme at 1,788 bytes, and the read is bounded with `take` rather
than by trusting a length from `metadata` — asking how big a file is and then
reading it are two different facts, and only one of them bounds the allocation.

**The error message quoted the offending value whole.** A two-megabyte colour
string produced a two-megabyte error, built and then *discarded* on every cursor
move in the picker. Same shape as the unbounded headline in `feed`, reached from
the other end. Clipped to 40 characters, which is still twice any real colour.

Non-findings, recorded because they were checked. Three thousand generated theme
documents — palette tables shadowing colour keys, `inherits` pointing at itself,
values of the wrong type, empty and multi-byte colour strings, unclosed
gradients — produced no panic and no hang. Cycle detection is by name and holds.
And `parse_color` cannot panic on any input, because ratatui's `Color: FromStr`
returns a `Result`; the danger there was never the parse, only what the failure
message did with what it was handed.

*Exit criterion met.* No arbitrary input to any of the five produces a panic, a
hang, or unbounded memory.

**Phase 2 is complete.** The pattern across all five is worth carrying into
Phase 4: the interior logic was mostly right, and what was missing was a
*bound* — on a headline, on a calendar's line count, on a wrapped row, on a
theme file, on the text an error message quotes back. Four of the five findings
in the last two modules were reached by asking "what does this cost when the
input is hostile", not "is this correct".

### Phase 3 — soak

**Closed.** All four items are verified, and three of them were closed by the
owner on a real terminal between 28 and 30 July — which this section went on
denying for a day afterwards, so read the dates rather than the prose if the two
ever disagree again.

- **Windows — done, 2026-07-28.** Installed and run through the PowerShell
  installer, twice, including `mirador-update`. Every shipped binary on every
  shipped target has now been executed at least once.
- **A real midnight — done, 2026-07-29.** The owner saw
  `00:00 Wednesday 29 July began` in the watch log at the rollover. Until then it
  had only met a test that winds the date back.
- **A full day idle — done, 2026-07-30.** A 15-hour RSS log at 15-minute
  intervals went **23436 → 22592 KB, net −844 KB** — it *ends lower than it
  starts*, oscillating in a band of roughly 19224–23796 KB. Allocator churn and
  page reclaim, not accumulation. **Do not draw a trend from two RSS samples of
  this program**: an earlier pair read as "+3548 KB in 5–6 h" and looked like a
  leak, when both samples simply landed at different points in the same cycle.

  **Re-run against 1.5.1, 2026-08-24→25** (15 h, 60 samples, default 13-panel
  dashboard, fresh `HOME`, macOS): a different shape and the same verdict.
  Ninety minutes of warm-up (15120 → 16272 KB, and the first sample predates
  the caches filling — a naive "net +1232" reading is the warm-up, not a
  trend), then an asymptote in 16 KB page steps: **dead flat at 16336 KB for
  eight consecutive hours**, ending 16352. Total movement after warm-up, 80 KB
  in 13.5 h. The 2026-07 run oscillated; this one plateaued — allocator
  behaviour differs by machine, and both shapes are healthy. What a leak looks
  like is neither: a *tail that climbs*. The run also crossed a real midnight
  and drew `00:00 Tuesday 25 August began`, and quit cleanly on `q` after
  fifteen hours.
- **Terminal focus reporting — answered, and the answer has two halves.**
  *mirador's handling is verified*: focus events are bytes on stdin, so
  `tmux send-keys -H 1b 5b 49` (gained) and `1b 5b 4f` (lost) inject them, and
  with a rule line on screen the first left it alone while the second erased it.
  Always send the second as a control — if the sequences were being swallowed,
  neither would do anything. *Delivery is a terminal question, not mirador's*:
  *focus events do not survive zellij*, the same shape as the documented tmux
  caveat that needs `focus-events on`. Still untested is a bare terminal with no
  multiplexer, which is a far narrower gap than "never verified".

*Exit:* the list of unverified behaviour is empty.

### Phase 4 — freeze the formats and say so

1.0 means a config written today opens in 1.9. That needs an audit rather than
an assumption: every key in `assets/default_config.toml` reachable and
documented, every data file (`todos.toml`, notes, `watchlist.toml`,
`zones.toml`, `state.toml`, `update-check.toml`) either forward-compatible or
migrated, and `migrate.rs` covering every rename ever shipped.

**Done.** The audit found the formats in better shape than expected and one
real defect, and the useful part is which of the three sub-questions had a
mechanical answer.

**No option that ever shipped has been removed.** Checked by extracting every
key from `assets/default_config.toml` at all thirty-one release tags and
diffing: 78 keys, none lost. So `migrate.rs` covering "every rename ever
shipped" was already true — its four rules are all pre-`0.1.0`, and there has
been nothing to migrate since. **Two keys have since left the template on
purpose**: `[cpu].warn_pct` and `critical_pct` were taken out on 2026-10-07
because nothing ever read them, are still accepted by `CpuConfig`, and will show
as expected losses the next time this audit runs.

Two cautions about that check, because it was wrong twice before it was right.
The first version used `awk` with `[ \t]`, which BSD awk does not read as a tab,
and it produced *zero* keys for every tag — an empty diff that looked exactly
like "nothing was removed". The second correctly found two keys that appeared to
have vanished, `calendar.chime_command` and `agenda.chime_command`; both were
artifacts of counting `#   chime_command = [...]` *examples inside a prose block*
and attributing them to whatever section header came before. A commented default
in this file is written `# key = value` with one space, and an illustration is
indented further; the rule that tells them apart is what makes the audit mean
anything.

**The commented-out defaults were documentation nothing verified.**
`deny_unknown_fields` proves every *live* key is real — a stale one would fail to
parse — but says nothing about the six commented ones, which are precisely the
ones a user uncomments. `every_commented_out_default_is_a_key_that_still_exists`
uncomments each on its own and parses the result, so a key renamed in the code
with its example left behind fails here rather than on somebody's config.

**The one defect: `state.toml` used `deny_unknown_fields`.** One key from a newer
mirador made an older one discard *every* preference in the file rather than the
key it did not know. `UiState` gained fields at `0.9.0` and again at `0.15.0`, so
two versions against one synced config directory hit it twice already. The old
behaviour was recorded as deliberate — "silently keeping half a file is worse" —
and that reasoning does not survive contact with this particular file: nobody
hand-writes it, so there is no typo for strictness to catch, and an older binary
drops the unknown value on its next save regardless. Ignoring it is strictly less
loss. That left `update-check.toml` as the only strict one, a cache whose worst
cost was one extra version check, until 1.23.0 made it tolerant too: the
`format` key that release added would otherwise have emptied every newer
cache for an older reader, which still happens to 1.22.x and earlier.

Everything else was already right. `todos.toml`, the notes file and
`watchlist.toml` have not changed shape since `0.1.0` — verified by diffing the
structs against the `v0.1.0` tree, not by reading them — and none of the data
files refuse an unknown key.

*Exit met:* the README has a **Compatibility** section, and its claims are
pinned by tests rather than asserted — `the_compatibility_promise_about_configs_holds`
for the config half and `a_task_file_survives_a_version_in_either_direction`
for the data half. A promise nothing checks is the same shape as a test that
cannot fail.

**File formats — added in 1.23.0 (#344).** Discussion #343 asked whether
a plugin could read `watchlist.toml`. The answer was yes, read-only, with a
promise that "any breaking change will come with a version bump". There was
no number to bump, so every TOML file mirador writes now has a top-level
`format`, all `1`. A few points that would otherwise be argued again:

- **One number per file, not one for all of them.** A new task-file layout
  says nothing about the watchlist, and a plugin reads one file.
- **A missing key is format 1, and existing configs are not rewritten** to
  add it. Every file since 0.1.0 already has the layout format 1 names,
  which is the Phase 4 audit's finding, and invariant 16 forbids an edit that
  changes nothing.
- **An added key is not a bump.** The compatibility rules above already
  cover that: data files ignore unknown keys, and the config rejects them.
  A bump means an older reader would *misread* the file.
- **A newer format is refused, not read leniently.** This looks like it
  contradicts "a newer file opens in an older mirador", and it does not.
  That promise covers additive changes. A bump marks a change an older
  reader cannot read correctly, and reading it leniently and then saving
  would lose data with no warning. The config and the four lists stop
  startup with a message. `state.toml` and the update cache read as empty,
  as a corrupt one does, because refusing to start over a sort order is out
  of proportion.
- **The check runs before the config is parsed**, in `Config::load`,
  `migrate_file`, `keymap::read_keys` and `keymap::reset_file`. Otherwise a
  newer config is refused for its first new key, which sends the reader to
  fix a "typo", and `--migrate-config` might try to "migrate" it.
- **No mirador saves over a file in a newer format** than it writes, which
  is `refuse_to_overwrite_newer` in every write path. This is the part
  that prevents data loss; the read refusal only makes the reason visible.

When a format 2 arrives, its migration goes in `migrate.rs`, and the read
check then has to accept the older number as well. `check_format` already
does, since it refuses only numbers above `known`.

### Phase 5 — cut 1.0.0

**Done, 2026-07-30.** Phases 1–4 were complete and the owner called it; the
version number was not waiting on a date.

The compatibility audit was re-run against **all thirty-one release tags** before
tagging — 1860 key-comparisons, nothing removed — rather than trusting the
twenty-two-tag figure from the Phase 4 audit. **The first three attempts at that
re-run all reported a clean pass while comparing nothing**, which is worth more
than the result: `"$t:assets/…"` in zsh applies the `:a` *absolute path*
modifier to `$t`, so every `git show` failed and every tag yielded an empty key
set that trivially contained no losses. Write `"${t}:path"`, and have the check
count what it actually compared so a vacuous pass cannot look like a real one.

## Feature freeze — lifted 2026-07-30

**The freeze is over**, and has been since before 1.0.0 — it ended the day it
was lifted, in the releases leading up to that tag. Nothing below is a live
constraint; it is kept for the reasoning.
The owner lifted it on 2026-07-30. What is written below is what it was for and
why it was allowed to end, because the reasoning is the part worth keeping —
the rule itself is now history.

**What it said:** new features frozen ahead of 1.0.0, bug fixes and
documentation and tests only, anything adding a panel or a key or a config value
waits. **What it was for:** to find out what the last round actually broke.
Adversarial review had found one hang and two per-frame allocation faults in
code written the same day, all in paths the tests exercised and the tests did not
catch — the hang needed a two-cell glyph in a one-cell column, and nothing was
going to guess that from reading. Building on top of that would have hidden it.

**Why it ended.** The freeze was a question, not a policy, and the question got
answered. 0.16.3 was driven end to end in a real terminal — every panel, every
key, both exit paths, extreme resizes — and soaked for 9h42m. That turned up two
defects, both stale-state and both small (#119, #120, fixed in #121), plus one
documentation finding (#118). Nothing structural. A freeze whose purpose is to
surface breakage stops earning its keep once a full pass comes back that quiet.

**What did not change:** 1.0.0 was a promise about config compatibility,
data-file compatibility, and no known crashes or hangs — see the road map above,
and it was not cut because a date arrived. **The soak is now a gate rather than a
habit:** run it once, on the build about to be tagged.

That paragraph used to end by saying no soak had yet crossed a real midnight. It
was wrong when it was written — the owner watched the rollover on 2026-07-29 and
Phase 3 records it — and it is the **second** retraction of that same claim, the
first being PR #140. Both times it survived because it sat in a subordinate
clause of a paragraph about something else, so nobody rereading the section it
belonged to ever saw it. When a fact is retired, grep for it.

One consequence to be deliberate about: several issues were parked as post-1.0
*because of* the freeze rather than on their own merits — #100, #109, #111 and
the #117/#118 news design among them. **All four shipped the same day the freeze
lifted**, across 0.17.0, 0.17.1, 0.18.0 and 0.18.1, which is the evidence that
the parking was the freeze talking rather than the merits.

The habit is still worth keeping, though: ask before assuming a parked issue is
in a release. #117 is the case in point — it was filed with a chosen direction,
and by the time it was built #118 had changed the panel underneath it enough to
reverse that choice. **A design decision made before a related change may not
survive it.** Re-measure rather than implementing what the issue says.

## Open work

**Nothing is open: no issues and no pull requests, as of 2026-11-28.** Check
`gh issue list` and `gh pr list` before believing that; the rest of this
section is history, kept for its reasoning, and it describes #255 and
rust-battery#168 in the tense of the days it was written.

[#284](https://github.com/jchultarsky/mirador/issues/284) — configurable
keys — shipped in full across 1.17.0, 1.18.0 and 1.19.0 and was closed by the
owner on 2026-09-27 as done, without waiting further for its reporter to
confirm the Mac resize clash was solved.
[#255](https://github.com/jchultarsky/mirador/issues/255) — NetBSD's battery
panel failing — was a trailing-NUL bug in `starship-battery`'s NetBSD
backend, fixed by
[starship/rust-battery#168](https://github.com/starship/rust-battery/pull/168).
It shipped in 1.19.1 on 2026-09-27 with `starship-battery` 0.12.0 and was
closed the next day, when the reporter also brought the pkgsrc package up to
date.
Nine releases, 1.12.1 through 1.19.0, went out without it, because the wait
was on someone else's release and finished work is not held for it.

**What is deferred rather than open**, each with its reason:

- **`unicode-width` 0.2.3 is held off in `.github/dependabot.yml`** (#321).
  It counts the halfwidth sound marks as one cell, `ratatui-core` 0.1.2
  already adds a cell for them, and the two together count the mark twice
  (#320). The fix, ratatui/ratatui#2887, merged on 2026-11-02 and was still
  unreleased on 2026-11-28. Drop the hold when a `ratatui-core` release
  carries it, and take both together.

**The reporter is also the pkgsrc packager, and his cadence is worth knowing
rather than guessing at.** This file used to imply pkgsrc tracks each release
closely; it does not, and nothing here was checking. `sysutils/mirador` went
from 1.12.0 straight to **1.13.1** on 2026-09-16, about twenty-one hours
after that release — so 1.12.1 and 1.13.0 were never packaged at all. He
skips versions and batches them, which is his call entirely and needs no
chasing. Read `DISTNAME` in NetBSD/pkgsrc's `sysutils/mirador/Makefile` if
you want to know what NetBSD users actually have.

**Where #168 stands, and the decision not to nudge yet.** A starship
maintainer reviewed it on 2026-09-13, asking for `CStr` or `strip_suffix`.
The change was pushed the same day, the reporter confirmed it on NetBSD
hardware the next morning, and a note went on the PR that pkgsrc had already
patched `starship` and `oatbar` with the same fix. By the evening of
2026-09-14 it was green with nothing owed to the reviewer, and not yet
approved. **The owner chose to wait a week before nudging, and a read-only
check is scheduled for 2026-09-21** to report whether it merged, whether
anything is owed, or whether a polite nudge is now reasonable. Do not nudge
before then.

**It was approved on 2026-09-15 at 16:21 UTC**, by the same maintainer who
had asked for the change — spotted by the owner, and confirmed through the
API rather than from these notes. It is still open and unmerged: it merges
cleanly, every check passes on head `80b2a35` (the NetBSD and FreeBSD
build-only jobs included), and GitHub calls it blocked, which on an approved
green PR means it is waiting for a maintainer to press merge. So **the nudge
the paragraph above plans is now very probably pointless** — the person who
would receive it has just approved it — and the 09-21 check should simply
report MERGED or WAIT. The thing actually worth watching is not the merge
but a `starship-battery` release above 0.11.1, which is what mirador can
bump to; the daily triage routine prints that version every run.

When that day comes, **check the PR before spending the nudge**: whether it
still merges cleanly, whether CI has run and is green on the head, and whether
a review comment is waiting on us. ureq#1195 sat for two weeks with a CHANGELOG
conflict and CI never approved to run, and a bare "any update?" there would
have been answered with "please rebase". A nudge is for a maintainer who has
everything they need, and saying so in it is most of what makes it land.

That release will not be the battery fix alone. **`main` already carries two
user-visible fixes past 1.12.1**, both from a first-run capture the same
evening and merged as #260: the task note preview ending in `…` when it is
cut (see invariant 19), and the watch log's empty state, which read "which f
on the agenda panel sets" with a word missing. Both shipped in 1.13.0.

**And it is a feature release, so it is 1.13.0, not the 1.12.2 this paragraph
first said.** [#265](https://github.com/jchultarsky/mirador/issues/265) asked
for a 12-hour clock on 2026-09-15, and #266 merged it the same day: `h` and
`[clocks].twelve_hour`, 24-hour by default because most of the world reads
the clock that way, with the choice remembered in `state.toml` like `s`. A new
key and a new binding are a minor version under semver, whatever else rides
along. The version was written down while the queue held only fixes, and a
queue that gains a feature changes the number without anyone touching the
sentence — the same staleness as the rest of this heading.

**The owner then cut 1.13.0 the same day without waiting for the battery
fix.** The plan had been for everything to ride with the `starship-battery`
bump, but rust-battery#168 was still unmerged, and a finished feature with
its reporter waiting was a better reason to release than an upstream PR was a
reason to hold. The battery fix now goes in whichever release follows the
bump, and #255's reporter is pinged on *that* one — the promise was the
release carrying the fix, not the next release.

[#205](https://github.com/jchultarsky/mirador/issues/205)
was the entry before it and shipped in 1.6.1 the day it was diagnosed — the first
BSD sighting, and a real fetch-layer defect underneath it: a resolver that
answers AAAA-first on a host with no IPv6 route killed every fetch, because
`ureq` walks its address list only on *connection refused* and an unroutable
connect bailed with the IPv4 address untried. `fetch.rs` now retries pinned to
one family at a time, the reporter confirmed it from pkgsrc infrastructure
before the tag, and the same broadening went upstream as
[ureq#1195](https://github.com/algesten/ureq/pull/1195) — **merged 2026-09-10**,
sixteen days after it was opened, with no review and without CI ever running on
the branch.

It **shipped in ureq 3.4.2 on 2026-09-13**, and mirador's floor moved to
3.4.2 the next day, on the owner's standing instruction to bump when it
shipped. Dependabot had not yet noticed: its weekly cargo run had proposed
3.4.1 the evening before the release, so waiting for it would have cost up to
a week. **Keep `fetch.rs`'s address-family fallback regardless** — a distro
can build mirador against whatever `ureq` it likes, so upstream shipping is
not a reason to drop ours.

The external-panel work that was live here is settled:
[#191](https://github.com/jchultarsky/mirador/discussions/191)'s contract was
agreed in text on 2026-08-24 and shipped in 1.6.0 as protocol v1, now the
third compatibility promise. The SDK and plugins side belongs to krflol's
`mirador-plugins` repository, per the division recorded in "Contributions
from outside" — activity there is expected and is not mirador's queue. The
discussion itself was closed as resolved on 2026-09-14, along with #188
below; both threads stay readable.

It grew out of [#188](https://github.com/jchultarsky/mirador/discussions/188),
which asked for a terminal widget and was answered no — mirador is a pane
*inside* tmux or zellij rather than a replacement for one. That answer still
holds and is now part of the plugin contract rather than a one-off refusal: no
PTY, in-tree or out. See "Contributions from outside" for what was committed to
and why.

This heading has now gone stale **seven** times — the seventh being "Two
issues are open" standing for two months after both closed, found on
2026-11-28 the usual way, by the owner asking what was left — and before
that #132, then #153, #153 again
after #178 closed, then #178 for a day after #205 closed alongside a #191
status that had been settled and shipped for a day, then ureq#1195 called
"still in flight" on the day it merged, and then "unreleased upstream" a day
after 3.4.2 shipped it, under a "tracker is empty" with #255 open. The entry
is written when work starts and nothing makes anybody revisit it when the
work lands.

**The fourth, fifth and sixth were all caught the same way**, and it is the only
method that has ever worked here: the owner asked what was left, and the answer
was checked against `gh issue list` and the upstream PR *before* this file was
read. Answering from these notes is how the previous four survived. The count
is kept because it is the only thing that makes the next reader distrust the
paragraph above it.

This heading has twice described an issue as open for a day after it was closed
— #132 before #153. That is the failure it is most prone to, and it is the same
one the freeze section had: an entry is written when work starts and nothing
makes anybody revisit it when the work lands.

Everything from the original product analysis is built — the `.ics` agenda,
the watch log, and the on-fire signal — along with named themes and the `t`
picker over them, arrange mode with row movement, and in-panel editing for
everything the UI can change.

That is a fact about the *list*, not a claim the program is finished. The
last untested condition — a **bare terminal with no multiplexer** — was closed on
2026-07-30 against macOS Terminal.app, which reports focus and drew the rule line
correctly. See the watch log section for the method and for the one anomalous run
that did not reproduce. iTerm2 was checked on 2026-07-31 and matches. What
remains is breadth rather than doubt: no non-Apple terminal has been tried, and
focus events still do not survive zellij.

Nothing is parked any more. **OSC 8 hyperlinks** were the last entry, closed
2026-09-01. They were the third mechanism in the news-link design; `y` and
`[news].open_command` shipped first and this sat parked as "fights ratatui's
renderer" — then the probe overturned that objection, the feature shipped in
1.9.0 (#222), and the owner closed the loop with a real click. The reasoning
is kept because it is what got a parked entry unparked. The prototype it
wanted was `examples/osc8_probe.rs`, verified byte-for-byte under tmux by
capturing the pane's raw stream with `pipe-pane` (method in its docs). It was
removed once the feature had shipped and been clicked, as a probe whose
question was answered; `git show fecb01f:examples/osc8_probe.rs` recovers it.
What it established:

- The "fights ratatui's renderer" objection this paragraph used to make is
  dated: ratatui 0.30 grew the exact hook the feature needs.
  `CellDiffOption::ForcedWidth` lets a cell's symbol carry zero-width escape
  sequences around its glyph while declaring its real width, and the
  crossterm backend prints symbols verbatim. No fork, no upstream work.
- **Every linked cell must be self-contained** — open sequence, glyph, close
  sequence, all sharing an `id=` parameter so the terminal reads the run as
  one link. The obvious alternative, open on the first cell and close on the
  last, is unsound against the diff, and the probe demonstrates it on the
  wire (its case F): OSC 8 is modal, so a partial re-emission either strips
  linkage from the rewritten cells or leaks the open state onto everything
  printed after them. The shared id is also the whole wrapped-link answer —
  one call per row, same id, one logical link across rows.
- The diff stays minimal: over a 30-frame run with a ticker forcing a diff
  every frame, a static link's cells hit the wire exactly once, and a label
  flip re-emitted only its changed cells, each self-contained. Wide glyphs
  cost one emission per glyph rather than per column, and the columns after
  them do not drift.
- tmux 3.4 stores the link per cell and re-emits it (`capture-pane -e` shows
  it back), so links survive the multiplexer mirador expects to live inside.

The product work that remained after the probe is done: `link.rs` carries the
per-glyph `linkify` — walking by each glyph's measured width, which is the
only way to skip the covered cell behind a wide character, since the buffer
resets it to something indistinguishable from a real space — plus the
allowlist a URL must pass to ride inside an escape sequence at all. A feed
link with a control byte smuggled through an `&#27;` entity, or any scheme
but `http(s)`, gets no link rather than an escaped one: there is no encoding
a terminal is guaranteed to undo, and a headline without a link loses nothing
but the shortcut. The news panel punches links in *after* the `List` draws,
so the link wraps whatever actually reached the screen, shifted by the
two-cell highlight gutter once a selection exists. No config key and no data
file changed, so no major version is implied.

The last step was the one thing a headless rig cannot prove: a real click in
a hyperlink-capable terminal. It landed 2026-09-01 — a 1.9.0 release build on
the owner's MacBook, Cmd-click on a headline in iTerm2, story opened in the
browser. macOS Terminal.app does not support OSC 8, which is why the click
had to wait for iTerm2; Enter through `[news].open_command` is the path that
works everywhere. Nothing about this feature remains open.

When something goes back on this list, put the *reason* beside it. Every entry
that was ever useful here said why it mattered; the one that got quietly dropped
and had to be added back was the one that did not.

## Housekeeping

- **`docs/demo.gif` is regenerated by `docs/record-demo.sh`**, which drives a
  real build under tmux, samples the screen, and hands an asciicast to
  [`agg`](https://github.com/asciinema/agg) — a single Rust binary, deliberately
  chosen over `vhs` because `brew install vhs` pulls in ffmpeg, Go and cmake for
  a job that needs none of them.

  ```sh
  cargo install --locked --git https://github.com/asciinema/agg
  ./docs/record-demo.sh
  ```

  Four things in that script are load-bearing and none of them are obvious:

  - **Build before redirecting `HOME`.** The recording uses a throwaway home so
    it shows a genuine first run, but rustup keeps its toolchain config under
    the real one and a cargo that cannot find it refuses to pick a compiler.
  - **Normalise the cast so the first event is at t=0.** Otherwise the first
    capture lands a few milliseconds in, `agg` faithfully renders those
    milliseconds of empty terminal, and the GIF opens on a black frame — the one
    a still preview shows, and a flicker on every loop.
  - **200x50, not smaller** (the script's `COLS`/`ROWS` are the truth if this
    number goes stale again — it sat at "150x42" here long after the script
    moved on). The clock drops its block numerals when its row is short, and
    those numerals are the one thing in mirador that looks like nothing else.
  - **The order of the segments is now taste, not a workaround.** It used to
    matter: toggling any panel rebuilt every panel, so starting the pomodoro
    before the picker segment recorded the timer silently resetting, and the
    weather and stocks panels spent a fetch cycle showing "loading" afterwards.
    `rebuild_panels` carries panels across now, so neither happens.

- **When you re-record the demo, compare the old and new first frames.** The
  capture that ran from 2026-08-01 to 2026-09-09 had quietly stopped
  describing the program in two ways, and *neither was visible without the
  comparison*: its clock row was short enough to have dropped the block
  numerals, under an alt text that opens "a block-numeral clock"; and its
  watchlist showed three symbols where mirador has seeded seven since before
  1.0. A GIF nobody re-examines drifts from its own caption in silence, and a
  caption is the one part of it that ships frozen into each published version.

  Extracting frames to look at is harder than it sounds and the workaround is
  worth knowing: `sips` converts a GIF but gives you **frame 0 only**, and
  `agg` writes *diff* frames — 2 full-size out of 102 in the current file — so
  slicing one out of the middle by hand yields a mostly-transparent image
  rather than a screen. There is no ImageMagick, ffmpeg or PIL on the owner's
  Mac. So: check frame 0, check the file's shape (frame count, duration,
  dimensions, size against the previous), drive the same key sequence
  separately under tmux for the content, and let the owner judge the motion.

- **The README's images float; its prose does not.** `docs/demo.gif` is
  referenced by absolute `raw.githubusercontent.com/.../main/...` URL, because
  `Cargo.toml` excludes `/docs`, `*.gif` and `*.png`, and a relative path would
  render on GitHub and 404 on crates.io. The consequence is easy to miss:
  replacing the capture updates it on *every* published version at once, while
  the caption and alt text around it stay frozen at whatever each release baked
  in. 0.3.0 spent an hour showing the pomodoro panel above a caption explaining
  that the shot predated it. A caption that describes the picture has to ship in
  the same release as the picture.

  **`docs/screenshot.png` is no longer in the README and must not be deleted.**
  0.1.0 through 0.5.1 all shipped a README pointing at that URL, and those
  READMEs are frozen on crates.io. Removing the file would break the image on
  six published pages that nobody can edit. It costs nothing to keep — `/docs`
  never reaches the crate — so it stays as an asset the past still needs. The
  same will be true of `demo.gif` the day something replaces it.

- **Verifying that the README *renders* is a different job from reading it, and
  it has found real defects twice in one day.** Both surfaces matter: GitHub,
  and crates.io, which stores a README **per published version** — the
  authoritative copy there is
  `curl -sL .../api/v1/crates/mirador/<version>/readme`, and **`-L` is
  load-bearing**, because the endpoint 302s and without it you get zero bytes
  and every content check passes against nothing.

  The check is to *measure*, not to look: drive a browser to the page and
  measure every line of each `<pre>` with a canvas in that block's own computed
  font. A correctly drawn box has exactly **one** distinct pixel width. That is
  how the news panel's sample was caught — one cell too wide since #138, its
  bottom-right corner outside the box on the front page for weeks — and it is
  now pinned by `every_panel_drawing_in_the_readme_is_a_rectangle`. Worth
  measuring at the same time: images resolve (`naturalWidth`), in-page anchors
  resolve, and relative links, which crates.io rewrites to `blob/HEAD/...` and
  GitHub leaves alone. Prove any link check with a deliberately misspelled URL
  that must 404, or a green result means nothing.

  Three traps, each of which produced a confident wrong answer first. **GitHub
  prefixes heading ids with `user-content-`**, so a naive anchor check reports
  *every* internal link as dead — resolve against both forms. **A width-based
  "is this glyph missing" test is meaningless in a monospace font**, where
  notdef has the same advance as `M`; rasterise the glyph to a canvas and
  compare its bitmap against notdef and against a space instead. And a page
  saying a version was published "about 4 hours ago" is probably right — check
  `date -u` against `created_at` before calling a timestamp stale.

- **`docs/clock-seconds-before.gif` and `-after.gif` look orphaned and are
  not.** Nothing in the tree references them and no shipped README ever did;
  they were added by #104 and sat unexplained until the 2026-09-10
  housekeeping went looking for things to delete. What they are is the
  rendered before/after evidence for #103, embedded in that issue's comments by
  absolute `raw.githubusercontent.com/.../main/...` URL — so deleting them
  would blank two images in a closed issue's history. Same rule as
  `screenshot.png`: an asset the past still needs, costing nothing, since
  `/docs` never reaches the crate. Before deleting anything under `docs/`,
  search the *issue and PR comments* for its name, not only the tree — a
  `git grep` across every tag came back clean here and was the wrong question.

- Originally built in a Linux container, where `sysinfo`'s macOS CPU and network
  paths went unexercised. Both have since been run on macOS against a real
  terminal under `tmux` and report sensible figures. Windows has since been run
  too — see the platform note below.
- **`1.24.0` is released**, as a GitHub release with binaries for macOS
  arm64, macOS x86-64, Linux x86-64, Linux aarch64 and Windows x86-64,
  and published on crates.io. It is a minor release cut on 2026-12-16
  carrying the host panel (#351), the eighteenth widget and the fourth on
  the excused list. It also carries `ureq` 3.6.0 (#350), `jiff` 1.1.1
  (#347) and `unicode-segmentation` 1.14.0 (#349). Only `ureq` needed code:
  3.6 moved its default TLS provider from `ring` to `aws-lc-rs`, a larger C
  library, so mirador names `ring` itself and installs it in `fetch.rs`.
  `rustls` has deprecated its `ring` provider, so a move to `aws-lc-rs` is
  expected one day, with a NetBSD build tried first.

  Step 0 was the merged `main` (`850ae74`) as a release build under tmux at
  120x40 with a fresh home: every panel drew, weather, markets and news
  loaded, `w` added the host panel and wrote it to the config, and `q`
  quit. The host panel had not been looked at on Linux, Windows or a BSD
  when this shipped.

- **`1.23.0`** was a minor release cut on 2026-12-11
  carrying the file formats (#344, #345): a top-level `format = 1` in the
  config template and in every file mirador writes, a refusal to read or
  save over a file in a newer format, and the plugin protocol document's
  section on reading mirador's files, as promised in discussion #343. Minor
  rather than patch because the config gains a key. It also carries
  `serde_json` 1.0.157 for RUSTSEC-2026-0649, -0650 and -0659, which turned
  `supply chain` red on the PR and would have on `main`, and `serde`
  1.0.230 in place of a yanked 1.0.229.

  Step 0 was the merged `main` (`183c1c2`, byte-identical to the PR head)
  as a release build under tmux at 120x40 with a fresh home: every panel
  drew, all six files a first run writes said `format = 1`, a toggled
  preference saved, and `q` quit. On the PR head before it: a format-2
  watchlist or config stopped startup with the message and was left
  untouched, `--migrate-config` refused a format-2 config, and a format-2
  `state.toml` was ignored and kept byte for byte. A genuine 1.22.5, built
  from its tag, opened the 1.23 data files and rejected the 1.23 config's
  `format` line, as the CHANGELOG says. **`/usr/local/bin/mirador` on the
  owner's Mac is a symlink to this checkout's `target/debug/mirador`**, so
  it reports whatever version the working tree is: build an old release
  from its tag into its own target directory to compare against one.

- **`1.22.5`** was a patch release cut on 2026-12-05
  carrying three Dependabot updates and nothing a reader sees: `jiff`
  1.1.0 (#341), `sysinfo` 0.40.5 (#340), and `cargo-deny-action` 2.1.5
  in CI (#339). None needed code. `jiff` 1.1.0 is worth having for its
  fixes rather than its features: a `TimeZone::following` that looped
  for ever on TZif data with no POSIX footer, and several panics beside
  time-zone gaps, in the code the agenda's recurrences go through.

  Step 0 was the merged `main` (`c6f65ee`) as a release build under tmux
  at 120x40 with a fresh home: every panel drew, the clocks, weather,
  markets and news loaded, a calendar holding a daily event in UTC and
  one in `Europe/Sofia` showed both at the same local times as the
  installed 1.22.4, and `q` quit.

- **`1.22.4`** was a patch release cut on 2026-11-28,
  the second that day, carrying dependency updates and nothing a reader
  sees: `jiff` 1.0.3 (#335), and `sysinfo` 0.40.4, `toml` 1.2.3 and `ureq`
  3.5.2 (#334). Only `jiff` needed code. Its 1.0 renames `Zoned` to
  `ZonedDateTime` and `to_zoned` to `to_zoned_datetime`, which is nearly
  the whole port; the one change by hand is in `ical`'s recurrence
  expansion, where subtracting two timestamps now gives a
  `SignedDuration`, so a timed event's length is taken with
  `Timestamp::since`. It also carries #333, a loop in `textarea.rs`
  rewritten for a clippy lint Rust 1.100 adds, with the first test to
  select more than two lines of a note.

  **It is the first release built on dist 0.34** (#332), so it is the
  first without the hand-named `macos-15` runner, and it went through
  first time: the release run built all five targets and 21 assets, the
  attestations on an archive and a Windows `-update` binary both trace
  to `release.yml@refs/tags/v1.22.4` at `051a4b9` (the wrong-repository
  control returned 404 for both), the shell installer still carries a
  checksum for each archive and a glibc floor of 2.35, and it was live
  on crates.io at 03:56 UTC on the 29th, nine minutes after Cut release
  was dispatched at 03:47. The owner ran the released build on macOS
  the same day and it works, which is the first execution of a binary
  built by dist 0.34.

  **Do the rename with `perl -pi`, not `sed -E`**: BSD sed has no `\b`,
  so the first pass matched nothing and said nothing. And **do not undo
  a deliberate break with `git checkout <file>` while the port is
  uncommitted** — that discards the port with it. Break with one edit
  and restore with another, or commit first.

  Step 0 was the merged `main` as a release build under tmux at 120x40
  with a fresh home: every panel drew, the clock and its three zones
  read right, weather, markets and news fetched, and `q` quit. The port
  commit was driven the same way with a calendar holding a daily
  recurring event in UTC and one in `Europe/Sofia`, and the agenda
  showed both at the right local times.

- **`1.22.3`** was a patch release cut on 2026-11-28
  carrying dependency updates and nothing a reader sees: `sysinfo` 0.40
  (#325, then 0.40.3 in #327), `toml` 1.2.2 (#323), `ureq` 3.5.1 (#324),
  and `anyhow` and `serde_json` patches (#327). Only `sysinfo` needed
  code. 0.40 made every constructor return a `Result`, renamed the cpu
  usage accessors and dropped `list()` from its collections, so the cpu,
  memory, disk, network and temperature panels each hold their handle as
  an `Option` and read zero or empty without one — which no shipped target
  reaches. Interface names became `OsString`; the network panel compares
  them lossily against `[network].interfaces`.

  **Merging Dependabot PRs one after another closes a grouped one.** #326,
  the patch group, was closed by Dependabot seconds after #323 and #324
  moved `main`, and came back as #327 with different contents. Merge the
  group first, or expect a replacement and read it before merging. And
  the app's Auto-fix cannot be turned on for a PR Dependabot opened.

  Step 0 was the merged `main` as a release build under tmux at 120x40
  with a fresh home: every panel drew, weather, markets and news fetched
  over the bumped `ureq`, cpu, memory and network read real figures, and
  `q` quit. The disk and temperature panels, which the default layout
  does not place, were driven the same way on the port commit.

  **The tag was cut twice, and the first cut hosted nothing.** Cut release
  tagged `67d2eb5` at 05:06 UTC and `release.yml` lost its Apple silicon
  job in one second, on the run and on a re-run, to "The configuration
  'macos-14-arm64-us-default' is not supported": GitHub had retired the
  `macos-14` image dist 0.32 assigns to `aarch64-apple-darwin`. The job
  reads as *cancelled*, not failed, and the reason is only in the check
  run's annotations. #329 names `macos-15` through
  `[workspace.metadata.dist.github-custom-runners]` — `Cargo.toml` alone,
  since `release.yml` computes its matrix at run time — and the PR's
  `plan` job log is where the new assignment can be read before any tag
  exists. Because the workflow reads its config from the tagged commit
  and Cut release refuses an existing tag, the owner chose to delete
  `v1.22.3` and cut it again on `703f314` rather than skip to 1.22.4:
  nothing had been hosted or published under it. That is not the 0.8.0
  case, where moving a tag would have re-run a release that existed. The
  second run built all five targets and 21 assets, the attestations on an
  archive and a Windows `-update` binary both trace to
  `release.yml@refs/tags/v1.22.3` at `703f314` (the wrong-repository
  control returned 404 for both), and it was live on crates.io at 17:14
  UTC, eight minutes after the second dispatch at 17:06. **A runner image
  can retire between two releases with nothing in this repository
  changing**; the next one to watch is whatever dist assigns after an
  upgrade, and `ubuntu-22.04` and `windows-2022`, which it still uses.
  The owner ran the released build on macOS the same day and it works,
  which is the first execution of an Apple silicon binary from the
  `macos-15` image.

  **dist was upgraded to 0.34.0 the same day and the override is gone.**
  0.34 assigns `macos-15` to Apple silicon itself, so the plan is the one
  1.22.3 was built with: `macos-15`, `macos-15-intel`, `ubuntu-22.04`,
  `ubuntu-22.04-arm` and `windows-2022`. The installers were generated
  locally with `dist build --artifacts=global --tag=v1.22.3` and diffed
  against the released ones. PowerShell differs only in its receipt line;
  the shell installer gains 0.33's migration of the `env` script for
  *flat* installs, which mirador's `CARGO_HOME` layout does not take. A
  local build has no archives, so its installer carries no checksums and
  a different glibc floor; neither is a change. 1.22.4 was the first
  release cut on 0.34, and the test of it.

- **`1.22.2`** was a patch release cut on 2026-10-22
  for a security advisory reported by @0323pin (#313): RUSTSEC-2026-0381,
  `webpki-roots` 1.0.9 still trusting an emSign root whose distrusted
  intermediates' keys are known. Clearing it in `cargo deny` turned up
  five more published alongside it — four in `rustls`, one in
  `rustls-webpki` — and all three crates were bumped in one lockfile-only
  change (#314). `supply chain` had been red on `main` and on Dependabot's
  #312 since the advisories were published; nothing in either diff was at
  fault. It also carries #310, the manifest dropping `homepage`, which
  duplicated `repository` and drew a warning from Cargo 1.100 (#309, from
  the same reporter's beta-toolchain package build).

  Step 0 was the fix branch as a release build under tmux at 120x40 with a
  fresh home: weather, markets and news all fetched over the bumped TLS
  stack, and `q` quit.

- **`1.22.1`** was a patch release cut on 2026-10-08
  carrying one change (#307): at most one `tick` waits in an external
  panel's input queue. The owner decided it after 1.22.0, which had
  shipped only the shutdown half of the same finding. A plugin that
  stopped reading used to fill its pipe — 4,096 ticks on macOS — and
  then the whole 256-place queue it shares with keys, after which the
  panel said `plugin input queue is full` about input nobody had typed
  and dropped every key that was. The wire format is unchanged; what a
  slow plugin receives is not, and `docs/plugin-protocol.md` says so,
  along with when ticks really come (at most once per `refresh_ms`, and no
  more often than the dashboard's own loop unless the panel is focused and
  capturing input) and that a tick is a cue to redraw, not a clock. A
  patch rather than a minor at the owner's call: no key, setting or file
  changed.

  **The writer clears the pending flag before it writes a tick, not
  after**, and that order is the whole design: cleared after, a tick
  raised during a long blocking write is folded into one already gone,
  and a plugin that keeps up loses ticks. Review tried to lose a tick for
  good — a full queue, a held write, a restart, a crash, shutdown — and
  could not; one review ran a real pipe with a stalled child and fitted
  255 keys behind the waiting tick, against none on 1.22.0. It also found
  that the protocol document's old promise of ticks "at the negotiated
  refresh cadence" held only for a focused panel capturing input.

- **`1.22.0`** was a minor release cut on 2026-10-08
  carrying the P3 backlog from the 2026-10-06 code review and the 28
  findings that review never gave a priority (#305), as eight commits
  rebase-merged: the key map wide enough to explain every key whole, empty
  panels naming the key `[<widget>.keys]` actually gave them, note bodies
  taking the line keys every one-line field has, the notes caret where
  typing lands, wrapping that never starts a row with the whitespace a
  break took, a forecast that opens on the hour in progress, quotes and
  calendar reads bounded against hostile input, `--migrate-config` reading
  past a comment on a header line, a plugin told to stop even when it has
  fallen behind, and a disk fold that keeps one APFS container whole while
  separating two backup disks of one size. Minor rather than patch
  because a note body gains four keys.

  **Triage came first and it paid for itself**: of 47 findings, eleven
  had already been fixed by the three releases since the review, and one
  was not a defect, so the work was 33 rather than 47. **Three review
  rounds, and every one found defects in the fixes**: a shared comment
  stripper that commented out a key in a table it no longer recognised;
  a disk-fold line, measured against a `dd` from `/dev/urandom`, that
  split the owner's own disk when a write ran at the SSD's real speed
  (the drift is up to 641 MB, not 48); and a wrapping rule that starved
  the plugin host's line budget, so a value after a run of padding
  vanished with rows to spare. Two process traps are worth keeping. A
  squash with `commit.cleanup=whitespace` keeps git's own "This is a
  combination of N commits" template, three such commits then share a
  subject, and `--autosquash` places a fixup by subject — so name fixups'
  targets by id in a hand-written todo, and apply messages with an `exec
  git commit --amend --cleanup=verbatim -F`. And `git -C <repo> branch -f
  X HEAD` run from another worktree resolves `HEAD` in `<repo>`: a branch
  created that way was empty, and a per-commit loop over it checked
  nothing and said nothing.

  Step 0 was this code as a release build under tmux with a fresh home:
  the first run at 120x40, the key map with every explanation whole, the
  empty tasks, notes and markets panels naming their keys, the notes
  title's caret after Home, the add-clock prompt at 50 columns dropping
  its identifier column whole, and `q` quit.

- **`1.21.0`** was a minor release cut on 2026-10-08
  carrying the P2 items from the 2026-10-06 code review (#303), as
  seventeen commits rebase-merged: one copy where the same thing had been
  written out several times (the TOML stores, the dialogs' frame and
  cursor, the URL encoder, the layout commit, the lock spelling, the test
  scaffolding), comments made true, nine tests that could not fail made
  able to, the owner's decision that Ctrl+C in arrange mode keeps the
  arrangement, and the defects that work turned up: dialog keys cut
  mid-word on a narrow terminal, an add-clock prompt whose Enter could
  add a city drawn nowhere, emoji cuts drawn wider than their room, a
  notes reader cut with no mark, an agenda that did not redraw when a
  meeting started, a paste that left the update notice standing, and
  `[news].refresh_minutes` multiplied unchecked. Minor rather than patch
  because that setting, and a pomodoro length, above a year now stop
  startup with a message.

  **The fixes were reviewed twice, and the second review found three
  tests that could not fail** — one of them a test whose comment the same
  branch had just sharpened — plus a migration hint that promised an
  in-place update `--migrate-config` then refused. Two process lessons.
  The CHANGELOG merge script used to combine the packages only ever
  *added* entries, so a package that reworded another's entry left both
  wordings standing; it now replaces a rewritten entry in place, and the
  check that caught it is that the Unreleased count must equal what the
  packages net added. And **a refactor of shared test helpers has to
  grep the `cfg(windows)` code**: the new `TempDir` made its field
  private, one Windows-only test in `upgrade.rs` still read `.0`, and
  nothing on a Mac compiles that test — the PR's first CI run went red on
  Windows alone, as #285 did for a different reason.

  Step 0 was the PR head, whose tree `main` matches byte for byte, as a
  release build under tmux at 120x40 with a fresh home: first run drew
  every panel and wrote no `state.toml` after both pickers were opened and
  closed with Esc, the notes reader ended its cut in `…`, the add-clock
  prompt kept the city under the cursor at four rows and Enter added
  nothing at three, the key map's footer read `y reset  Esc keep` during
  its question, and `q` quit.

- **`1.20.0`** was a minor release cut on 2026-10-07
  carrying the P1 items from the 2026-10-06 code review (#301), as twelve
  commits rebase-merged so each package stays its own commit: saves that
  write through symlinks and start private, `[todo].horizon_days` read at
  last, a misspelt closed-set setting stopping startup, seven shell state
  leaks, calendar recurrences that keep their days, ends, zones and week
  starts, tests kept off the network and out of the reader's data
  directory, `zones.toml` written on first run, ten silent cuts marked,
  news and feed fixes, and the owner's two decisions of the day — the
  battery stays brass while charging, and a pomodoro phase counts through
  sleep. Minor rather than patch because a config value that used to be
  ignored now stops startup with a message.

  **Every package was implemented by one agent and reviewed twice by
  others before it was pushed, and both reviews found real defects.** The
  worst were caught in the fixes themselves: a `WKST` guard that would
  have shown every fortnightly Outlook or Google meeting only once, a
  pomodoro length that went back to 180 at the next launch and could not
  be un-set, a reset that wrote defaults through a link into a dotfiles
  repository, and a CHANGELOG merge that dropped 21 entries because it
  read section headings only from added lines. Every commit was built and
  tested on its own before merging, and the tests-offline commit was
  ordered ahead of the first that saves a file at construction, so no
  point in the history lets `cargo test` write into a real data
  directory.

  Step 0 was the PR head, whose tree `main` matches byte for byte, as a
  release build under tmux at 120x40 with a fresh home: first run wrote
  `zones.toml`, the task form kept `Esc cancel`, browsing themes wrote no
  `state.toml`, the `w` footer read `Esc close`, and `q` quit.

- **`1.19.2`** was a patch release cut on 2026-10-07
  carrying the seven P0 items from the 2026-10-06 code review (#299): a
  `.ics` time that panicked the agenda thread, monthly and yearly rules
  drifting off month-end days, rules expanded in the reader's zone rather
  than their own, agenda scrolling that had never reached the screen, a
  due-date offset that panicked the task form, the README's Windows
  `open_command` handing feed links to `cmd`, and a `SECURITY.md` still
  describing 0.7. It also pins CI's lint and docs jobs to Rust 1.99.

  **The fix needed fixing, twice, and review is what caught it.** The
  first version of the month-end skip compared days in the reader's zone,
  so a monthly event on the 1st in UTC would have vanished from New York
  five months a year — a new failure introduced by the fix, invisible to
  every test because they all used floating times. The second version of
  the agenda's sticky day heading could stand over nothing above the next
  day's. Both were found by adversarial review of the branch before it was
  pushed, not by the tests the branch added. **The Windows opener in the
  README, `rundll32 url.dll,FileProtocolHandler`, had not been run on
  Windows when this shipped**; the README says so.

  Step 0 was the PR head as a release build under tmux at 120x40 with a
  fresh home: first run drew every panel; Enter on a headline said how to
  set an opener, refused `cmd` by name, and handed a witness command the
  plain link; a 20-event agenda scrolled with its day headings and quit on
  `q`.

- **`1.19.1`** was a patch release cut on 2026-09-27, and
  it is **the one carrying the NetBSD battery fix** (#255) that 1.12.1
  through 1.19.0 all shipped without: `starship-battery` 0.12.0 landed
  that morning, five minutes after
  [starship/rust-battery#168](https://github.com/starship/rust-battery/pull/168)
  merged, and mirador bumped to it the same day (#297).

  **The bump was breaking, and the break was worth more than the fix that
  prompted it.** `State` gained `Paused` — from 0.12.0's *other* fix, for
  Darwin's paused charging — naming exactly the state mirador had been
  inferring from `Unknown` with no energy moving. The new arm maps to the
  same `Flow::Holding` and the old guard stays for platforms still reporting
  it the old way, so nothing changed on screen; macOS simply stopped being
  guessed at. **The check that mattered could not fail and had to be
  replaced**: this MacBook sits at `80%; AC attached; not charging`, so a
  capture showed `PLUGGED IN` either way — disabling the `Paused` arm on
  purpose flipped the label to `BATTERY`, which is what proved it live. No
  unit test covers it, because `read` takes a `starship_battery::Battery`
  and that has no public constructor.

- **`1.19.0`** was a feature release cut on 2026-09-24,
  finishing #284: arrange mode's keys (#292), the two pickers' (#293) and
  the help overlay's (#294) can be changed, so every key mirador reads comes
  from a table except Ctrl+C, Esc and 1–9. It also fixes the help overlay's
  footer, which read only `? key map ·` when the overlay scrolled, from
  1.17.0 to 1.18.0. It does **not** carry the NetBSD battery fix (#255):
  `starship-battery` was still 0.11.1 on crates.io. The release run built
  all five targets and 21 assets, the attestations on an archive and a
  Windows `-update` binary both trace to `release.yml@refs/tags/v1.19.0`
  at `ecb4cfb` (the wrong-repository control returned 404 for both), and
  it was live on crates.io at 02:27 UTC on the 25th — eight minutes after
  Cut release was dispatched at 02:19. Step 0 was the merged `main` as a
  release build under tmux at 80×24 with a fresh home: the fixed help
  footer read `↓ 20/30 · ? key map · other keys close`, the key map,
  arrange mode and both pickers drew their hints, first run wrote all 19
  key tables, `q` quit. The footer bug it fixes was found by stage 6's own
  test, and confirmed against the installed 1.18.0 in tmux before the fix
  was written. 1.18.0 was released the same day, as a GitHub release with
  binaries for the same five targets and published on crates.io. It is a feature release cut on 2026-09-24,
  the second that day, carrying every panel's keys (#284, #288): a
  `[<widget>.keys]` table for each of the fourteen panels with keys, listed
  in the key map, reloaded into live panels and reset with the shell's; and
  the Mac advice for moving resize off Ctrl, corrected from measurements on
  iTerm2 and Terminal. It does **not** carry the NetBSD battery fix (#255):
  `starship-battery` was still 0.11.1 on crates.io. Step 0 was the merged
  `main` as a release build under tmux with a fresh home: first run, a
  moved `[calendar.keys]` table reloaded with `r` and drawn in the border,
  `q` quit. The release run built all five targets and 21 assets, the
  attestations on an archive and a Windows `-update` binary both trace to
  `release.yml@refs/tags/v1.18.0` at `fccd192` (the wrong-repository
  control returned 404 for both), and it was live on crates.io at 20:55
  UTC — eleven minutes after Cut release was dispatched at 20:44. The Mac
  findings came from a crossterm probe run one combination at a time:
  iTerm2 sends Option+arrows as Alt+arrows; Terminal sends no Option,
  Ctrl+Shift or Ctrl+Option arrow intact, and with "Use Option as Meta
  key" on turns Option+↑/↓ into `Esc` plus two typed characters — a real
  Esc reaching mirador. #284 stays open until its reporter confirms.
  1.17.0 was a feature release cut earlier the same day,
  carrying configurable keys (#284, #285): a `[keys]` section for the
  shell's eleven keys, a key map on `?` pressed twice that reloads and
  resets them, and `mirador --reset-keys`. The reporter's case was resize
  on a Mac, where Ctrl+arrows switch desktops. It does **not** carry the
  NetBSD battery fix (#255): `starship-battery` was still 0.11.1 on
  crates.io. The release run built all five targets and 21 assets, the
  attestations on an archive and a Windows `-update` binary both trace to
  `release.yml@refs/tags/v1.17.0` at `2eaad95` (the wrong-repository
  control returned 404 for both), and it was live on crates.io at 15:54
  UTC — eleven minutes after Cut release was dispatched at 15:43. Step 0
  was the merged `main` as a release build under tmux with a fresh home:
  first run wrote `[keys]`, `??` opened the key map, `r` reloaded, a
  Ctrl+→ resize was saved, `q` quit. PR #285 first went red on Windows
  only: a new test looked for `"\n[keys]\n"` in the `include_str!`
  config, which a Windows checkout writes with CRLF — the trap recorded
  under Phase 2's `layout_edit` pass, met a second time. Option+arrows on
  a real Mac terminal were unverified then, and measured the same day on
  the owner's MacBook — see 1.18.0 above. 1.16.0
  was a feature release cut on 2026-09-18,
  the third that day, carrying the disk panel's I/O graphs (#281): the
  network face per device, `i` to hide them, the scale floored at a
  megabyte a second. It does **not** carry the NetBSD battery fix (#255):
  `starship-battery` was still 0.11.1 on crates.io. The release run built
  all five targets and 21 assets, the attestations on an archive and a
  Windows `-update` binary both trace to `release.yml@refs/tags/v1.16.0`
  at `97e0714` (the wrong-repository control returned 404 for both), and
  it was live on crates.io at 20:23 UTC — seven minutes after Cut release
  was dispatched at 20:15. Step 0 was the merged `main` as a release build
  under tmux with a random-data write running: the readout said
  `↑ 69.8 MB/s`, `i` hid the graphs, `q` quit. Note for the next such
  drive: **writes from `/dev/zero` never reach the I/O counters** — the
  file system elides them — so the first capture showed a 2 GB write as
  `3.9 KB/s` and looked like a broken panel; `dd if=/dev/urandom` is the
  load that shows. 1.15.0, earlier that
  evening, was a feature release carrying the disk panel (#278): the seventeenth
  widget, the last quarter of "what compute is available", and the third
  on the excused list. It does **not** carry the NetBSD battery fix (#255):
  `starship-battery` was still 0.11.1 on crates.io. The release run built
  all five targets and 21 assets, the attestations on an archive and a
  Windows `-update` binary both trace to `release.yml@refs/tags/v1.15.0`
  at `660108d` (the wrong-repository control returned 404 for both), and
  it was live on crates.io at 19:54 UTC — eight minutes after Cut release
  was dispatched at 19:46. Step 0 was a hook-free release build of the
  merged `main` under tmux, drawing this MacBook's real volume and quitting
  on `q`; the colour states were captured the same way from a temporary
  file-backed hook, removed before the commit. 1.14.0, hours earlier,
  was a feature release carrying one change (#275): the battery panel draws a battery — a rounded
  cell filled to the charge with the percentage beside it — in place of the
  block numerals the owner rejected on sight as a second clock. It does
  **not** carry the NetBSD battery fix (#255): `starship-battery` was still
  0.11.1 on crates.io that morning, with rust-battery#168 approved and
  unmerged. The release run built all five targets and 21 assets, the
  attestations on an archive and a Windows `-update` binary both trace to
  `release.yml@refs/tags/v1.14.0` at `5d06fdc` (the wrong-repository control
  returned 404 for both), and it was live on crates.io at 14:18 UTC — ten
  minutes after Cut release was dispatched at 14:09. Step 0 was a
  hook-free release build driven under tmux on the owner's MacBook, whose
  real battery read `PLUGGED IN` at 80%. 1.13.1 was a patch release cut on 2026-09-15, hours
  after 1.13.0, carrying one fix (#271): the clock's border offers
  `h 12/24h`. 1.13.0 had shipped `h` as an `extra`, so it reached only the
  `?` overlay and a clock with room to spare never showed it — the #109
  mistake with the move keys, repeated one release on, and found by the owner
  on sight. At the default width the border is unchanged. It does not carry
  the NetBSD battery fix either (#255). The release run built all five
  targets and 21 assets, and the attestations on an archive and a Windows
  `-update` binary both trace to `release.yml@refs/tags/v1.13.1` at
  `5a35380` (the wrong-repository control returned 404 for both), and it
  was live on crates.io at 15:49 UTC — nine minutes after Cut release was
  dispatched at 15:40, and twenty-five after 1.13.0. 1.13.0 was a feature
  release cut the same day:
  the 12-hour clock asked for in #265 (`h` and `[clocks].twelve_hour`,
  24-hour by default, the choice remembered in `state.toml`), the wider zone
  column that keeps a 12-hour row's `+1d` marker, and #260's two fixes — a
  cut task note preview ending in `…`, and the watch log's empty-state
  sentence. It does **not** carry the NetBSD battery fix: upstream
  starship/rust-battery#168 was still unmerged, and the owner chose not to
  hold a finished feature for it (#255). The release run built all five
  targets and 21 assets, and the attestations on an archive and a Windows
  `-update` binary both trace to `release.yml@refs/tags/v1.13.0` at
  `7e43c04` (the wrong-repository control returned 404 for both), and it
  was live on crates.io at 15:24 UTC — under nine minutes after Cut release
  was dispatched at 15:16. The first attestation pass reported the archive missing, and it was not: the
  download pattern asked for `.tar.xz`, the archives are `.tar.gz`, and
  `gh release download -p` fetches nothing for a pattern that matches
  nothing, without saying so — the `[ -s ]` test is what stopped that
  reading as a failed attestation. 1.12.1 was a maintenance release
  cut on 2026-09-14 for a security advisory: `rustls` 0.23.45 for
  RUSTSEC-2026-0285, found by the supply chain job the day it was
  published. It also carries `ureq` 3.4.2 (the upstream half of #205), the
  temperature panel's corrected empty-state hints for Windows and NetBSD,
  and `dirs` 7. It does **not** carry the NetBSD battery fix, which waits on
  a `starship-battery` release (#255). The release run built all five
  targets and 21 assets, the attestations on an archive and a Windows
  `-update` binary both trace to `release.yml@refs/tags/v1.12.1` at
  `138d752` (the wrong-repository control returned 404 for both), and it
  was live on crates.io at 16:52 UTC — twenty-one minutes after the
  advisory first turned a pull request red, at 16:31. 1.12.0 added the two panels asked
  for by name on
  2026-09-11 — `battery` and `temperature`, the first widgets deliberately
  left out of the default layout, so the shipped dashboard and the demo are
  unchanged — and nothing else user-visible. 1.11.0, earlier the same day,
  was the first feature release since 1.9.0:
  the `memory` panel — the fourteenth widget, and the missing quarter of
  "what compute is available" — three bundled themes completing two pairs
  (`everforest`, `rose-pine`, `rose-pine-moon`; nineteen ship), the
  `grid::assemble` boundary fix the memory panel's tests found, and a demo
  re-recorded to show fourteen panels. 1.10.2 carried what the silent-clip
  sweep found the day it was written — the clock's small seconds cut to one
  digit at 40 columns, and four narrower cuts — and nothing else
  user-visible; the test-quality pass behind it (the sweep, fourteen input
  and form tests, the protocol document as wire corpus) rode along. 1.10.1 carried one
  change — the notes panel stopping repeating the count its border already
  shows, which is the screen-tightening pass finding a panel it had missed. 1.10.0, hours
  earlier, was that pass itself — the silently-cut clock date being the
  one defect in it — and the first release cut through `cut-release.yml`
  rather than from the owner's machine, which is the step those workflows
  had never actually performed. 1.9.0 made news
  headlines OSC 8 hyperlinks (#222), the feature 1.8.0's notes still
  called parked, and could not finish the job from the session that cut
  it: a tag could only be pushed from the owner's machine, so its line
  landed on `main` claiming a release that did not yet exist. The gap was
  under seven minutes, because the owner happened to be at that machine —
  the workflows below remove the happened-to, not the seven minutes.
  1.8.0 brought the bundled themes to sixteen (the
  light-first batch, owner-approved on rendered captures) and put NetBSD
  in the README's badge, 1.7.0 wired the gain/loss ramps and the doc
  catch-up, 1.6.1 fixed the address-family fallback confirmed on NetBSD
  (#205, now pkgsrc `sysutils/mirador`), and 1.6.0 shipped the external
  panel protocol, so v1 of that protocol is a compatibility promise. The
  aarch64 Linux
  archive first shipped in 1.5.1 and was executed the same day by its
  contributor — "it starts and draws" on Fedora 44 Asahi
  ([#197](https://github.com/jchultarsky/mirador/pull/197)) — so every
  shipped binary on every shipped target has been run at least once. Note
  that "starts and draws" is all it verifies: terminal focus reporting on a
  non-Apple terminal remains untried. This line goes
  stale every release and is worth a glance before you trust anything near it;
  `git tag --list 'v*' | sort -V | tail -1` is the truth — it had been four
  releases behind by the time anybody noticed. `0.0.0` is still on
  crates.io below it — the name reservation that went out first, since
  reservation is first-come with no reclamation.

  Cutting a release is a tag push and a `cargo publish`, in that order. Bump
  the manifest, commit, *then* tag: a tag that disagrees with `version` in
  Cargo.toml is refused. The release workflow does **not** publish to
  crates.io — that step stays separate and deliberate, and comes after the
  tag.

  **Both steps are now workflows, so neither needs the owner's machine.**
  They exist because 1.9.0 proved the failure mode: the bump merged, and
  the session that merged it could push neither the tag nor the crate — a
  remote session's git credentials are scoped to its own work branch, and
  it holds no crates.io token. The release stalled half-cut; it was over
  in minutes only because the owner was at a laptop and finished both
  steps by hand, and nothing about the failure caps the stall at that.
  Now:

  - `.github/workflows/cut-release.yml` (dispatch on `main`) tags the head
    of `main` with the version Cargo.toml carries and pushes the tag, which
    starts `release.yml` exactly as a manual push would. It takes an
    optional `summary` input for the tag annotation. The push uses the
    `RELEASE_TAG_TOKEN` secret — a fine-grained PAT with contents
    read/write on this repository — because a tag pushed with the
    workflow's own `GITHUB_TOKEN` triggers nothing: GitHub suppresses
    workflow runs for events that token creates, and the result would be a
    tag with no release behind it.
  - `.github/workflows/publish-crates.yml` (dispatch, takes the tag) checks
    the tag out, re-checks it against `version`, and runs
    `cargo publish --locked` with a token minted by crates.io Trusted
    Publishing — an OIDC exchange scoped to this crate and this run, so no
    long-lived crates.io token exists anywhere. The crate's Settings page
    on crates.io must name this repository and `publish-crates.yml` for
    the exchange to succeed.

  Both remain runnable by hand from a machine with the right credentials —
  the workflows add a path, they do not close one.

  **Both have now cut real releases — eight of them, 1.10.0 through 1.13.1,
  between 2026-09-09 and 2026-09-15.**
  Until then they had only been smoke-tested against an already-released tag,
  where both correctly *refused*; a refusal proves the guard, not the path.
  The tag push and the Trusted Publishing exchange are the two steps only a
  real release can exercise, and they work. Treat the sequence as routine now:
  merge the bump PR, dispatch **Cut release** on `main`, wait for
  `release.yml`, verify the attestation, then dispatch **Publish to crates.io**
  with the new tag.

  **Waiting for CI before a merge needs care: `gh pr checks` prints "no checks
  reported" *before* the workflows exist**, which is not the same as "no checks
  pending". A loop that waits while the output contains `pending` therefore
  falls straight through on a PR opened seconds earlier, and the merge that
  follows is refused by branch protection with a bare `(mergePullRequest)`.
  Waiting on the *count* being above zero is not enough either, and that was
  the second version of this loop to fall through: `release.yml` runs a
  `dist plan` job on every pull request, and it reports in about fifteen
  seconds — before `ci.yml` has created a single job — so a count of one is
  satisfied by the wrong workflow. Wait for a *named* required check to appear
  in `gh pr checks` (`test (windows-latest)` is the slowest and the one that
  vouches for anything `cfg`-gated), and only then for nothing to be pending.
  Both failures are the same shape as every other vacuous check in these
  notes: a set that is empty, or merely not the set you meant, satisfies every
  condition asked of it.

  **A red `supply chain` check is not necessarily the PR's doing.** It runs
  `cargo deny` against the live advisory database, so an advisory published
  today fails a PR that touches nothing near the flagged crate — and fails
  `main` too, silently, until something runs. #257 hit this: a `ureq` bump
  went red on RUSTSEC-2026-0285 in `rustls`, which `main` carried at the
  same version. Check `git show origin/main:Cargo.lock` for the flagged
  version before blaming the diff. The fix is usually a `cargo update -p`
  on the same branch, and the advisory is then a reason to release rather
  than a reason to wait: 1.12.1 was cut for it the same day.

  **A merged PR's branch is already gone from GitHub; `git branch -r` may
  still list it.** The repository deletes head branches on merge, within
  seconds — the PR's event log records it as `head_ref_deleted`. A
  `git fetch` without `--prune` keeps the remote-tracking ref regardless, so
  `origin/<branch>` lingers locally and reads as a remote branch nobody
  cleaned up. The 2026-09-14 housekeeping fell for it: four refs for #260–#263
  looked like leftovers, and a `git push origin --delete` was recommended for
  branches that no longer existed. `git ls-remote --heads origin` asks the
  remote itself; `git fetch --prune` clears the stale refs. This is the same
  finding as the 2026-09-10 pass — eleven stale refs there — missed a second
  time because the first was never written down.

  **A PR stacked on another PR's branch dies with it.** `gh pr merge
  --delete-branch` on the base closes the stacked PR automatically, and a
  closed PR cannot be retargeted — the API refuses with "Cannot change the
  base branch of a closed pull request". Either retarget the stacked PR to
  `main` *before* merging its base, or accept that it comes back as a new
  number: rebase the branch (its base's commits drop as already upstream),
  force-push, open again. The temperature panel is #249 closed and #250
  merged for exactly this reason.

  **`main` is protected, so "commit" there means *merged*, not committed
  locally.** The version bump reaches `main` through a PR like anything else,
  and the tag belongs on the squashed commit that lands. Tagging the local
  commit first appears to work — the tag pushes, the workflow runs, the
  artifacts are correct — and then the squash orphans the commit underneath
  it, so `git describe` on `main` cannot see the release. 0.8.0 is tagged that
  way and was deliberately left alone: the trees are byte-identical, and
  force-moving a tag re-triggers the release workflow against a release that
  already exists, which is a worse problem than the wart it fixes. Merge
  first, then tag.

  **Every artifact carries a GitHub provenance attestation**, via
  `github-attestations = true`. Verified working at 0.5.0 for both an archive
  and a `-update` binary, both tracing to
  `release.yml@refs/tags/v0.5.0`:

  ```sh
  gh attestation verify --repo jchultarsky/mirador mirador-aarch64-apple-darwin.tar.gz
  ```

  Three traps when checking it. `gh attestation verify` prints its success banner
  only to a TTY, so redirecting it gives an empty file that looks like a
  failure; `$?` after a pipe reports the *pipe's* exit status, not `gh`'s; and
  on the owner's Mac a verify that is fed relative paths can be handed files
  that are not there — `ls` is eza with icons and colour, so `ls | grep name`
  found nothing for files that existed, and a `cd` inside a scripted shell
  call was reset before the verify ran. 1.12.0's first check reported both
  real artifacts as failing that way. Download with `--dir`, test each file
  with `[ -s path ]`, and verify by absolute path.
  Confirm the check is real by pointing it at a repo that did not build the
  artifact — that must exit 1 with a 404. Nothing else is manual — targets, checksums,
  installers and release notes are all the workflow's job.

- **`.github/workflows/release.yml` is generated by `dist` and must not be
  hand-edited.** It is build output. Change `[workspace.metadata.dist]` in
  Cargo.toml and run `dist generate`; the workflow also runs `dist plan` on
  every pull request, so drift surfaces there.

  ```sh
  cargo install cargo-dist --locked   # the binary is `dist`
  dist plan                           # what a release would produce
  dist plan --tag=v0.1.0              # what that exact tag would produce
  dist generate                       # rewrite release.yml after a config change
  ```

  `dist init` will try to set `[profile.dist] lto = "thin"`, which quietly
  undoes the `lto = true` in `[profile.release]`. That override is deliberately
  removed — every release so far has been fat-LTO'd and there is no reason for
  the binaries to get slower. If you re-run `init`, check it has not come back.

  `dist` provides its own version-tag guard (`dist plan --tag=v9.9.9` exits
  255) and its own prerelease detection from the semver hyphen, which is why
  the hand-written versions of both were dropped when it took the file over.

  The target list lives only in `[workspace.metadata.dist] targets` — the
  generated workflow is fully generic, and the matrix is computed at runtime by
  the `plan` job. Adding a target means editing Cargo.toml and re-running
  `dist generate`; the workflow file itself may not change at all.

- **Windows runs**, confirmed by the owner on 25 July 2026 and again on
  28 July — so all three shipped targets have been started, not merely built.
  Treat it as the least-travelled of the three rather than as unknown: macOS and
  Linux are used daily and Windows has been checked twice.

  Both runs came through the **PowerShell installer** (`irm … | iex`) in the
  default Windows terminal, which is the only real-world exercise of that path —
  everything else about the installers has only been checked from macOS. The
  second run also exercised **`mirador-update` on Windows**, which until then had
  been installed alongside by the same installer and never run there. Every
  shipped binary on every shipped target has now been executed at least once.

  **Running an installer edits the real shell profile, and `HOME` does not stop
  it.** The shell and PowerShell installers append a `. <prefix>/env` line to
  `~/.zshrc` and `~/.profile` so the new binary lands on `PATH`. Pointing `HOME`
  at a scratch directory contains the *install* and not the *profile edit*, so
  the lines are written to the real files and outlive the test.

  This is not hypothetical. Two such lines sat in `~/.zshrc` and two more in
  `~/.profile` from an installer test that used a temporary directory; the
  directory was later reaped and every new terminal then opened with

  ```
  /Users/julian/.zshrc:.:127: no such file or directory: /private/tmp/.../scratchpad/inst/env
  ```

  Nothing failed at the time, which is what made it survive. The install worked,
  the test passed, and the breakage arrived weeks later when something unrelated
  cleaned up the directory — by which time the cause was nowhere near the
  symptom.

  So: **after testing an installer, grep the shell profiles and take the lines
  back out.**

  ```sh
  grep -n "$TMPDIR\|/private/tmp\|/var/folders" ~/.zshrc ~/.profile ~/.zprofile ~/.zshenv
  ```

  Back the files up before editing them, and start a real login shell
  afterwards — `zsh -l -i -c true` — because a profile that fails to source is
  the one kind of damage you cannot see from inside the session that caused it.

  `aarch64-pc-windows-msvc` is deliberately absent because `ring`, reached
  through `ureq`'s TLS, does not build for it. musl is absent for the same
  C-toolchain reason. `ring` is also why the Windows target cannot be
  cross-checked from macOS — `cargo check --target x86_64-pc-windows-msvc`
  fails locally on `cc`, and that is the host missing MSVC rather than anything
  wrong with the code.

- macOS notarization is unsupported by `dist` and does not matter here:
  Gatekeeper's quarantine flag comes from browsers, not `curl`, so
  shell-installer users never see a prompt. Not worth $99/yr for a TUI.
