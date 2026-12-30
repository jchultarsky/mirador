# CLAUDE.md — working notes for mirador

Context for anyone (human or agent) picking this repo up cold. Design rationale
that belongs to users lives in `README.md` and `CONTRIBUTING.md`; this file is
the stuff you would otherwise have to reverse-engineer from the diff.

This is what is true now and why, not a log. Releases are in `CHANGELOG.md`, and
the long history this file used to carry is at `git show v1.24.0:CLAUDE.md`.
When something here stops being true, change the sentence rather than adding a
paragraph after it.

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
the `cargo +1.95.0` invocation.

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
request after a Rust release goes red for code it did not touch. A newer local
clippy can therefore report lints CI does not. Moving the pin is a deliberate
commit, and the version is written in five places in
`.github/workflows/ci.yml` — each job's `toolchain` and step name, and the lint
job's comment — plus `.github/dependabot.yml` and this paragraph. Run clippy
and rustdoc on the new version and fix what they report in the same commit. For
`clippy::assert_is_empty`, give the assertion a message that prints the value,
`assert!(v.is_empty(), "{v:?}")`.

The crate enables `clippy::pedantic`. When a lint is genuinely wrong, add a
targeted `#[allow]` *with a comment saying why* — do not widen the allow list
in `Cargo.toml`.

**To find out whether an `#[allow]` is still earning its place, delete the
line and run clippy — do not blank it.** A blank line left between a doc
comment and its item trips another lint, so a sweep that blanks reports every
allow as needed. Two things the sweep cannot see: an allow that exists for the
*Windows* build looks unneeded on macOS, so scope it with
`cfg_attr(not(unix), …)`; and a `dead_code` allow on something only tests call
should be `#[cfg(test)]`.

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

**Showing the owner a state this machine cannot be in**, such as a battery at
7%, takes a *temporary* environment hook in the panel's constructor, a release
build and `-e` captures. Remove the patch before the commit: `grep -c` the
hook's name and expect zero. Send the captures as coloured images, because the
owner judges on sight and plain text shows a full meter and an empty one as the
same row of `■`.

**A test that cannot fail is documentation with a `#[test]` on it.** When you
fix a bug that had a test nearby, check that the test would have caught it:
break the fix on purpose and watch it go red. Assert about the thing the change
moves, not about something that happens to accompany it.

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
limits.rs    AI plan limits: asks Claude Code, Codex or a named command, each
             already signed in, bounded in time and output
gpu.rs       GPU load and memory: `ioreg` on macOS, amdgpu's files, nvidia-smi
feed.rs      enough RSS for a headline; quick-xml, unlike ical.rs — see below
task.rs      task model + TOML store
note.rs      note model + TOML store
quote.rs     Quote + the pluggable QuoteSource trait + the watchlist store
poll.rs      the sliced sleep the background threads share — weather,
             stocks and news fetch; agenda reloads a file; disk re-reads
             its volumes
fetch.rs     the blocking GET those fetches share, and its address-family
             fallback for a v6-first resolver with no v6 route (#205)
signal.rs    status rows: a mark, a name, a state in words and its age — the
             look `horizon` and `git` share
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
widgets/     clocks, weather, sky, todo, notes, stocks, calendar, agenda,
             pomodoro, watchlog, news, cpu, memory, gpu, disk, network,
             battery, temperature, host, limits, calculator, horizon, git,
             countdown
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

    What the rule protects is the reader's belief that a number on screen is
    current.
15. **A panel that cannot use more space must say so**, via `Panel::max_width`
    / `max_height`. Otherwise proportional layout hands it space it cannot use
    while a list next door runs out. Return `None` for anything that scrolls or
    scales; return a figure only when more space genuinely buys the reader
    nothing. Both are whole-panel measurements, frame and padding included.
16. **The config is edited, never reserialised.** This is the real form of the
    "never rewrites the config" rule, which was always about comments: a round
    trip through `toml` discards all 696 of them, including the ones mirador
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

    `no_grid_in_the_program_ever_overflows_its_width` sweeps every declared
    column set at every width, `every_grid_in_the_program_is_on_this_list`
    keeps that sweep complete, and
    `every_hand_built_composite_line_in_a_widget_is_accounted_for` counts what
    is left and makes a new one justify itself.
    `a_first_part_abridged_at_a_span_boundary_still_says_so` holds
    `grid::assemble` itself to the rule.

    **A render-level sweep at one width cannot check this.** A buffer records
    what the terminal *kept*, so an overflowing line and one that happens to
    end there are the same bytes. Catch it where the line is built, or render at
    two adjacent widths and difference them: if a row at width W is exactly the
    first W cells of the row at W+1, and W+1 has something in cell W, the
    terminal cut it. That is `no_panel_cuts_a_value_silently_at_any_width` in
    `widgets/mod.rs`, from 6 to 100 columns, with four things excused: a whole
    value dropped at a space, a wrapped word, a rule or track growing, and
    anything ending in `…`. Every panel in it is built offline;
    `WeatherPanel::offline`, `BatteryPanel::canned` and their siblings exist for
    it, because a panel that fetches or finds no sensor checks nothing.

    **A cut can also run along the height**, where there is nothing to
    difference. **Any fixed-height region fed prose is this bug waiting**, and
    wrapping it first is not the same as fitting it. A region that scrolls still
    has to say there is somewhere to scroll to.
    `a_note_longer_than_its_preview_ends_in_an_ellipsis` and
    `a_body_longer_than_the_reader_ends_in_an_ellipsis`.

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
tasks are next, what is the portfolio doing, what compute is available. The
filter governs what mirador *ships*, not what a reader may add as an external
panel. The two rules do not always agree: an audiobook client is welcome as a
plugin and would never be a widget here; a terminal is refused in both places.

**Six panels are here for a stated reason rather than by the filter.**

- **Pomodoro:** the owner asked for it. It is the one panel where a nagging
  design would do real damage, so the chime defaults off and a paused timer
  greys out instead of blinking.
- **Calculator:** suggested by a reader, endorsed by the owner. It is about
  *reaching* rather than reading; the alternative is `bc` in another shell.
- **Battery, temperature, host and AI limits:** asked for by name; see below.

**Nine widgets are not in the default layout**, each excused by name with a
reason in `the_default_layout_places_every_widget`: `battery` (a desktop would
open on `No battery`), `temperature` (many platforms report nothing), `disk`
(no room for a sixth panel in the instrument row at 120 columns), `gpu`
(the same, and many machines have none that can be read), `host`
(useful only with mirador open on several machines), `limits` (it runs the
reader's own AI tools, and placing it is the permission), `sky` (the sun's rise
and set need a latitude and longitude the reader types), `horizon` (it polls
the endpoints you name, and placing it is the permission) and `git` (it watches
a repository the reader has to name by path).

**Block numerals are for one continuously changing value glanced at across a
room, and nothing else.** The clock and the pomodoro qualify. The calculator
and the battery both shipped with them first, and the owner rejected each on
sight: a big charge figure looked like a second clock.

**Battery.** Reads through `starship-battery` rather than a process per
platform. The face is a drawn cell, three-to-one (`COLUMNS_PER_ROW`), at most
three interior rows, and it gives up its outline before its figure. Nothing is
said twice: time in the border, state in the label, charge in the figure, the
rest in the detail row. Brass unless the charge is low *and* running down;
charging is told by the label, not by colour. A Mac holding at 80% is `Paused`
(or `Unknown` with no energy moving) and reads `PLUGGED IN`.

**Temperature.** The real work is `group`: `sysinfo` on Apple silicon returns
twenty-five entries for about three sensors, including eight at −9201°C. The
peak is the panel's own memory, because `Component::max` is not kept
everywhere. It shares the cpu ramp on purpose. `sysinfo` on Windows swallows
the WMI error, so the empty-state hint cannot tell "access denied" from "not
supported" and must not claim to; on NetBSD it reads a sysctl that does not
exist there (#255).

**Disk.**

- `group` folds volumes into devices. `/` and `/System/Volumes/Data` are one
  APFS container, recognised by *shared free space*, not capacity: same size,
  and either the same `sysinfo` name with free space within a percent, or a
  tight line whatever the names (`fold_tolerance`). Two disks of one size and
  one name within a percent still merge; no free-space rule sees past that.
- **Measure a write's effect with a load only the disk limits.** The first
  drift figure, 48 MB, was the speed of `/dev/urandom`; a cached file at SSD
  speed drifted 641 MB and split the row. Writes from `/dev/zero` never reach
  the I/O counters at all.
- It reads on a thread, since `statfs` can sleep for a minute on a network
  mount, and it keeps one `Disks` handle, since the I/O counters are deltas
  since that handle's last refresh.
- Colour follows thresholds, not the cpu ramp: two-thirds full is fine, not
  warm. Units are decimal, as disks are sold. The I/O scale is floored
  (`SCALE_FLOOR`), or background writes fill the graph with noise.

**Host.** What it leaves out is the design: nothing live another panel shows,
no package count, GPU, desktop, shell or terminal, and no IP address, because
these are the panels people screenshot. `libmacchina` was refused as
unmaintained and heavy. The logo goes before a fact does, and stays the label
colour when focused. `long_os_version` is used on macOS and Windows only; on
Linux and the BSDs it is noise. `l` is remembered in `state.toml`. The owner
has checked it on macOS and Windows; Linux and the BSDs are unseen.

**AI limits** (`limits`).

- **mirador asks a program that is already signed in, and never touches a
  token.** Anthropic's terms bar other developers from collecting Claude.ai
  credentials, and the panel needs no credential store this way. Nothing found
  says whether reading `/usage` like this is approved, so do not claim it is.
- Claude's status line was refused as the source although it is better
  documented: it has no weekly limit for a single model, which was the owner's
  tightest one the day this was designed.
- `usage_report` is documented as experimental. Every field is optional and a
  report that no longer reads says so in the panel.
- **Time gone is the point.** 81% used means nothing until you know how much of
  the week is left.
- No status-bar alert: a weekly limit at 96% would light it for days. Running
  out and coming back go in the watch log.
- Codex was run on macOS against 0.180.0-alpha.5.1, the copy inside the ChatGPT
  app, on a Plus plan. That copy is not on `PATH`, so `CODEX_IN_CHATGPT` is tried
  after it, and never when `codex_program` names another. An npm or Homebrew
  Codex has not been tried.
- Cursor had nothing for individuals to ask, and polling Antigravity's command
  was reported as unsupported on personal plans, so both are left to `commands`.

**Memory** is `cpu` with a different sample and *the same gradient*, on
purpose: a `memory_gradient` key would be a line in every theme for a
distinction nobody would see.

**GPU.** The owner asked, because the cpu panel looked idle while a local model
ran. Measured on an M5 Max on 2026-12-25 with a 19 GB model under Ollama: load
96 to 99% while it answered and 0% after, memory 20 GB until it was unloaded and
under 1 GB then. So load means *working* and memory means *loaded*, and the panel
shows both.

- `In use system memory` is the figure to show. `Alloc system memory` read 11 GB
  with no model loaded.
- **A missing load is never zero.** The driver's keys vary, and "idle" and
  "cannot tell" are the two answers the panel exists to separate. A failed
  reading replaces the last good one for the same reason.
- `ioreg` is a process, about 15 ms a reading, because `IOKit` needs `unsafe`.
- AMD, NVIDIA and Intel Macs are written from documentation and have not been
  run.

**Git.** The owner asked for the repository's name and for several at once
(2026-12-30), with something livelier than words, hence the sparkline. Rows keep
the config's order, unless the list is too long for the panel: then the
unfinished come first, so none is out of sight unnoticed. There is no counter in the frame and no alert: a repository
being worked on is nearly always unfinished, and a light that is always lit is
furniture. mirador does not fetch, so the remote's row carries the age of the
last fetch and the list says `clean`, never `up to date`. Always pass
`--no-optional-locks`: a plain `git status` rewrites the index.

**Horizon and git share one look**, `signal.rs`, at the owner's request
(2026-12-28). Green is drawn for a healthy row, which reverses horizon's first
design of letting it recede. Colour is never the only signal: each mark has its
own shape and the state is in words. Symbols in the theme's colours, never emoji.
Ages move in ten-second steps so neither panel ticks. Amber on horizon is a
server error (500 and above) or a `404`, which usually means the address is
wrong. Nothing else: a `401` is a healthy server, and amber that
never goes out is furniture.

**Rejected:**

- **Unread email or message counts.** Looks like information, is a doomscroll
  hook, turns a calm dashboard into a nagging one.
- **A notice naming the widgets your layout leaves out.** Shipped, then
  removed. A dashboard cannot tell "has not discovered this yet" from "decided
  against it", so it reminds the second group for ever. `w` is on the status
  bar and that is enough.
  `a_layout_missing_widgets_is_not_advertised_anywhere` holds it.
- **A delete key inside the note editor.** The owner declined it; `d` in the
  notes list is the way to delete.

**Calendar must be independent**: no connecting to a mail or calendar server.
It reads a local `.ics`.

**No audio library, ever.** `rodio` reaches `alsa-sys`, a C library wanting dev
headers on every Linux builder. The pomodoro chime is the terminal bell, and
`chime_command` names a player for anyone who wants a sound, run directly
rather than through a shell. Sound, and anything else that interrupts, is off
by default.

**24-hour clock by default**, because most of the world reads it that way;
`h` and `[clocks].twelve_hour` switch.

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

`theme = "name"` resolves through `themes.rs`. Nineteen are `include_str!`-baked:
four of mirador's own and fifteen **ports**. A file in
`<config>/mirador/themes/<name>.toml` is found first, so a bundled theme can be
replaced without renaming it.

**Someone who picks `nord` wants Nord.** Each port cites its upstream source.
Adjust the *mapping* onto mirador's keys if a palette reads badly; never the
palette. A light port mirrors its dark sibling role for role, and its gradients
*start light* so an idle graph recedes. Ports keep `text = "reset"`
(invariant 8).

Adding one: write `assets/themes/<name>.toml`, add it to `BUNDLED`, and follow
the counts CONTRIBUTING lists. Tests pin three traps: the filename must match
`[A-Za-z0-9_-]+`; colour keys come **before** `[palette]` and the gradient
tables; a standalone theme sets every one of `Theme::KEYS`. Palettes merge
separately from colour keys, so a child redefining a palette entry recolours
the keys its *parent* set with it.

**The TOML ordering trap is guarded twice.** Keys written after `[palette]`
land inside it and set nothing, silently. The shipped `default.toml` was once
written that way and the drift test *passed*, because a file that sets nothing
resolves to the default. So `check_palette_ordering` refuses such a file, and a
second test asserts a standalone theme sets every key.

**The `t` picker previews as the cursor moves**, so `Esc` is load-bearing: it
restores the theme the dialog opened on. Every theme read happens at draw time
from `config.theme`, with one exception, `App::gradients`, which `apply_theme`
re-bakes; `a_theme_swap_rebakes_the_gradients_the_graphs_draw_from` pins it.

**The choice is remembered in `state.rs`, not written to the config.** `theme`
may be a string *or* a table, and swapping one for the other is a rewrite with
no check that it still means the same thing, unlike a `[layout]` edit. The
consequence: a config `theme` that seems to be ignored has a state file
outranking it. Picking the theme the config names retracts the entry
(invariant 17); `a_theme_matching_the_config_is_not_recorded` exists because
the default config names no theme and so cannot test it.

**Not built, on purpose:** dotted-scope fallback (`inherits` covers it) and
full style objects (every read takes a flat `Color`).

**The compat shim is a hand-written visitor, not `#[serde(untagged)]`,** which
reports "data did not match any variant" for every failure and would destroy
the misspelled-key report and the `--migrate-config` hint.

## The "is anything on fire" signal — built

One line in the status bar naming the single most pressing thing, absent
otherwise. `Panel::alert` is the present-tense sibling of `Panel::events`: same
notion of notable, different tense, which is why they are separate hooks.

**The threshold is "will this get worse if nobody acts in the next few
minutes",** and holding that line is the whole feature. An overdue task does not
qualify — notable, already red in its own panel, and identically overdue in an
hour. A signal lit for it is lit permanently, and a permanently lit alarm is
furniture: the unread-badge failure reached from the other direction. Most
panels already show what is wrong in their own frames, so the gap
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

The lesson generalises and is the same one the reviews kept finding: **a commitment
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

`watch.rs` holds the log and the rule for what belongs in it;
`widgets/watchlog.rs` draws it; panels report through `Panel::events()`,
drained each tick beside `tick()`.

**Three commitments keep it on the right side of the unread-count rejection:**
no counter in the frame, no unread state, no effect on any other panel. Give it
a `3 new` counter and it becomes the feature that was turned down. Tested.

**"Since I last looked" is unknowable and the design admits it.** mirador uses
terminal focus reporting, falls back to the last keypress, and draws *no* rule
line where neither has fired: a line in the wrong place makes a claim.

**Testing focus:** the events are bytes on stdin, so
`tmux send-keys -H 1b 5b 49` is gained and `1b 5b 4f` is lost. Always send the
second as a control; if sequences were swallowed, neither would do anything.
Delivery is the terminal's business: macOS Terminal.app and iTerm2 were
measured and work, tmux needs `focus-events on`, zellij drops them, and no
non-Apple terminal has been tried. Measure the terminal separately, by logging
raw stdin after `\033[?1004h`, before blaming mirador.

**The log does not persist, on purpose.** A file would come back with a hole it
cannot mark. **The day turning is recorded by the shell**, not by a panel, so it
survives switching off the task list. **The first read of a calendar is not
news**: `AgendaPanel::known` is `None` until it succeeds, or a startup would
announce every event in your `.ics`.

## A panel dialog is drawn by the shell, not the panel

`Panel::overlay` returns the open prompt and `App::render` draws it after every
panel, beside the help overlay and the picker. This is not tidiness: panels are
drawn in order, so anything a panel paints outside its own rectangle is painted
over by the panels after it. The zone picker was first written to draw itself
and came out interleaved with the task list, because the clock is panel one and
twelve panels are drawn on top of it.

The corollary is that a panel's `render` must stay inside the rectangle it is
given. Nothing enforces it; the failure looks like a corrupt terminal.

## The two reset flags — built

**They are separate commands, not degrees of one.** `--reset-config` is about
configuration; `--factory-reset` is about everything mirador has written. A test
asserts neither sets the other.

**`--reset-config` has to clear `state.toml`.** Remembered preferences are
deltas against the config and outrank it, so leaving them applied the old
choices straight back over the restored file (#153). **Any future file that
overrides the config has to be cleared here too.**

**Nothing either flag touches is ever deleted.** Every file is renamed to a
numbered `.bak` through `store::move_aside`, which is what makes a plain `y` an
honest confirmation.

**What a factory reset may touch is decided by authorship, not location.**
`calendar.ics` is excluded even in mirador's own data directory, because
mirador only reads it; so are files at paths the reader chose.
`the_owned_files_are_the_ones_mirador_writes` pins both.

**A config reset cannot restore the default tickers; a factory reset can.**
`[stocks].symbols` seeds `watchlist.toml` only when that file is absent, as
`load_or_seed` does for tasks and notes (invariant 18).

## External panels and outside contributions

External panels are separate processes speaking bounded, versioned JSON lines.
The contract was agreed in
[discussion #191](https://github.com/jchultarsky/mirador/discussions/191) and
shipped in 1.6.0 as protocol v1, a compatibility promise. The reasoning: every
earlier design embedded a language or exposed a public Rust API, and both were
worse than not having the feature. What was promised:

- `Ctrl+C` stays host-owned with **no** exception, not even the first press.
- The host does the clipping; a plugin cannot be trusted with invariant 19.
- An external panel is visibly external, because mirador promises it does not
  phone home and a plugin can.
- The host never sees, stores, forwards or logs a plugin's credentials.
- **No PTY**, in-tree or out (#188). mirador is a pane inside a multiplexer, not
  a replacement for one. The boundary is *a view with controls* versus *a host
  for another program*.

The SDK and plugins belong to krflol's `mirador-plugins` repository; activity
there is not mirador's queue.

**`docs/plugin-protocol.md` is load-bearing.**
`every_documented_wire_example_is_exactly_what_the_code_speaks` holds the code
to every JSON example in it, in both directions. Change the wire format and the
document in one commit.

**At most one `tick` waits in a plugin's input queue**, and the writer clears
the pending flag *before* writing it. Cleared after, a tick raised during a
long blocking write is lost.

Lessons from outside pull requests:

- **A green CI is evidence about the runner as much as the code.** Two tests
  spawned `true`, which GitHub's Windows image happens to ship and ordinary
  Windows does not.
- **Test-merge before merging.** Two branches that each pass can fail together.
- **`maintainerCanModify` did not work**; pushing to a fork was refused. Tell
  the contributor exactly what the conflict is instead.

## Recently settled, so it is not re-litigated

**The calculator is a tape, not a big number.** A calculated answer is read once
and checked against its working, so the answer sits beside each line, oldest at
the top. Results align on the decimal point, and alignment gives way before a
digit does. The live row is the brightest thing in the panel.

**The layout grid stays two levels**, `rows: Vec<Row{height, panels}>`. Nested
splits would make `[layout]` un-hand-editable and break the textual-edit
approach persistence rests on.

**The default is four rows of fourteen panels**, measured at 120x40. Adding one
is decided by arithmetic: the instrument row is full, since `stocks` needs its
width to keep the change column. The calculator sits on the reading row because
**prose gives way more gracefully than a table does**. Jump keys stop at `9`, so
the last five panels have none. If you add a panel, this paragraph and the
README's "fourteen default panels" go stale; nothing checks them.

**`layout_edit` has two paths and the split matters.** Number changes are
one-line edits. Structural changes rebuild the row from captured entries, a
panel's line *plus the comments above it*, so a moved panel keeps its
explanation. A widget named twice is refused, but only on a rebuild. Only the
`rows = [ … ]` form can be edited, not `[[layout.rows]]`, and the alert says so.

**Esc cancels in arrange mode and commits in the picker**, deliberately: a
picker change is one keystroke to undo, an arrangement is not. **Ctrl+C in
arrange mode keeps the arrangement**, since leaving should not discard work on
screen; `ctrl_c_in_arrange_mode_keeps_the_arrangement` pins it.

**Do not say the same thing in the border and the body.** The task and note
counts live in the border only; a status row is reserved only when it has
something to say, so a calm panel gives the row to its list.
`the_open_count_is_shown_once_and_by_the_border` and
`the_note_count_is_shown_once_and_by_the_border` hold it. When you fix a
pattern like this, look at every panel: the review that found it in tasks
stopped there and missed notes.

**Review layout by driving the build at 120, 100, 80, 74 and 68 columns and
reading the captures.** Most layout faults are invisible at the default width.

**News links are OSC 8 hyperlinks, one self-contained sequence per glyph**, all
sharing an `id=`. Opening on the first cell and closing on the last is unsound
against ratatui's diff: OSC 8 is modal, so a partial redraw strips the link or
leaks it onto everything after. `CellDiffOption::ForcedWidth` is the hook. Links
are punched in *after* the `List` draws. Terminal.app does not support OSC 8;
iTerm2 does.

**`fetch.rs` keeps its address-family fallback** (#205) though `ureq` 3.4.2
fixed the same thing upstream, because a distro can build against any `ureq`.
It also installs `ring` as the TLS provider: `ureq` 3.6 moved its default to
`aws-lc-rs`, a larger C library. `rustls` has deprecated its `ring` provider, so
a move is expected one day; try a NetBSD build first.

**The resize keys are read before the focused panel**, so each needs Ctrl or
Alt. On a Mac, iTerm2 sends Option+arrows as Alt+arrows; Terminal.app sends no
Option, Ctrl+Shift or Ctrl+Option arrow intact, and with "Use Option as Meta
key" on it turns Option+↑/↓ into a real `Esc` plus two typed characters.

**There are two sets of resize keys, and plain ones in arrange mode, because no
chord is free everywhere.** Measured inside Zellij 0.46 on a Mac: macOS takes
Ctrl+arrows, Zellij takes Alt+arrows and Alt+`h`/`j`/`k`/`l`, and both pass
Alt+Shift+arrows. Windows Terminal and kitty take Alt+Shift+arrows and
Ctrl+Shift+arrows, GNOME Ctrl+Alt+←/→. Only a plain key always arrives, and a
plain key needs a mode.

**A default key added to a table people already write must give way**, or a
config that worked is refused for binding it twice. `LATE_DEFAULTS` in
`keymap.rs` lists them; add to it with any new default.

## Compatibility is a promise

1.0 promised three things: **your config keeps working, your data files keep
working, and there are no known crashes or hangs.** Plugin protocol v1 was added
in 1.6.0. The README's Compatibility section states it, and
`the_compatibility_promise_about_configs_holds` and
`a_task_file_survives_a_version_in_either_direction` pin it.

- **No option that ever shipped may be refused.** `[cpu].warn_pct` and
  `critical_pct` left the template because nothing read them, and are still
  accepted. To re-audit, diff the keys of `assets/default_config.toml` across
  every tag, and make the check count what it compared: in zsh, `"$t:path"`
  applies the `:a` modifier, and three runs "passed" while comparing nothing.
  Write `"${t}:path"`.
- `every_commented_out_default_is_a_key_that_still_exists` covers the commented
  defaults, which `deny_unknown_fields` cannot see.
- **The config refuses unknown keys; data files ignore them.** `state.toml` was
  once strict, and one key from a newer version discarded every preference.

**File formats.** Every TOML file mirador writes has a top-level `format`, all
`1` (#344):

- **One number per file**, and a missing key is format 1. Existing configs are
  not edited to add it (invariant 16).
- **An added key is not a bump.** A bump means an older reader would *misread*
  the file.
- **A newer format is refused, not read leniently**, and never saved over
  (`refuse_to_overwrite_newer`). `state.toml` and the update cache read as empty
  instead, because refusing to start over a sort order is out of proportion.
- **The check runs before the config is parsed**, or a newer config is refused
  for its first new key and the reader goes hunting a typo.

When a format 2 arrives its migration goes in `migrate.rs`; `check_format`
already accepts older numbers.

## Hardening: what the reviews taught

Every module has been reviewed adversarially, twice. The findings are fixed and
in the CHANGELOG; these rules are what is worth keeping. "Phase 1", "Phase 2"
and "Phase 4" in source comments mean the review, untrusted-input and
format-audit steps on the way to 1.0.

- **Most findings sat next to a test that could not fail**: it asserted a
  consequence the bug does not change, or was never handed the input that would
  fail it. Break the fix on purpose and watch the test go red.
- **Vary every axis.** `ical` passed at scale while `日本語` in an event crashed
  it, because nobody had varied the alphabet. Slicing a `&str` at a fixed byte
  offset panics inside a character.
- **Bound anything somebody else wrote**: feed titles, calendar bytes *and
  lines* (a `String` costs 24 bytes empty), theme files, and text an error
  message quotes back.
- **A panel may allocate in proportion to what is on screen, never to how much
  data you have.** The fix to copy is `agenda`: cache in `tick`, read the cache
  in `render`, `counter` and `alert`. To measure, put a counting
  `GlobalAlloc` around the draw on a scratch branch, drive frames with an
  unbound key, and check that `unsafe_code = "forbid"` is back afterwards.
- **ratatui never wraps text mirador did not write.** `Paragraph::wrap` panics
  on a wide glyph in a two-cell area and on a leading combining mark
  ([ratatui#2679](https://github.com/ratatui/ratatui/issues/2679)). Use
  `grid::wrapped`; `ratatuis_own_wrapper_is_why_this_module_wraps_first` pins it.
- **`jiff` panics rather than erring on huge spans**, so recurrences use the
  `try_` setters. A bound that lives in a dependency gets a test, not a copy.
- **`include_str!` text may be CRLF on Windows.** `.gitattributes` forces LF for
  git checkouts only, so normalise before comparing. rustc normalises string
  literals and not `include_str!`, so two tests that look identical are not.
- **Grep the `cfg(windows)` code when you refactor test helpers.** Nothing on a
  Mac compiles it.
- **Soak before a release that changes threading or caching.** A healthy RSS
  curve oscillates or plateaus after about ninety minutes of warm-up; a leak is
  a tail that climbs. Never draw a trend from two samples.

## Open work

Ask `gh issue list` and `gh pr list`, not this file: this section has gone stale
every time it listed live issues, so it no longer does. What is **deferred**,
with the reason:

- **`unicode-width` 0.2.3 is held off in `.github/dependabot.yml`** (#321). It
  and `ratatui-core` 0.1.2 each count the halfwidth sound marks, so together
  they count them twice (#320). Drop the hold when a `ratatui-core` release
  carries ratatui/ratatui#2887, and take both together.
- **`ring` to `aws-lc-rs`**, whenever `rustls` removes the former.

**The pkgsrc package is maintained by its own packager**, who skips versions and
batches them. That is theirs to decide and needs no chasing.

**A parked design may not survive a related change.** Re-measure rather than
implementing what an old issue says.

## Releasing

- **`1.28.0` is released**, on GitHub with binaries for macOS arm64 and x86-64,
  Linux x86-64 and aarch64, and Windows x86-64, and on crates.io. A test holds
  this line to `Cargo.toml`. What each release carried is in `CHANGELOG.md`.

0. **Drive the merged build in a real terminal**: a release build under tmux with
   a fresh `HOME`. A release must not be the first time its code meets one.
1. Open a PR bumping `version` in `Cargo.toml` (and `Cargo.lock`), the CHANGELOG
   heading and its link definitions, and the line above. Merge it.
2. Dispatch **Cut release** (`.github/workflows/cut-release.yml`) on `main`. It
   tags the head of `main`, which starts `release.yml`. It pushes with a PAT,
   `RELEASE_TAG_TOKEN`, because a tag pushed with `GITHUB_TOKEN` triggers
   nothing.
3. Verify the attestations before publishing (below).
4. Dispatch **Publish to crates.io** (`.github/workflows/publish-crates.yml`)
   with the tag. It uses Trusted Publishing, so no long-lived token exists.

**Tag the squashed commit on `main`, never a local one**; the squash orphans it.
**Never move a tag whose release exists.** 1.22.3 was re-cut only because nothing
had been hosted.

**Verifying attestations.** `gh attestation verify` prints its banner only to a
TTY, and `$?` after a pipe is the pipe's. `gh release download -p` fetches
nothing, silently, for a pattern that matches nothing; the archives are
`.tar.gz`. Test each file with `[ -s path ]`, verify by absolute path, and run
the same check against a repository that did not build it, which must exit 1 with
a 404.

**A runner image can retire between releases with nothing here changing.**
GitHub dropped `macos-14` and the job read as *cancelled* after one second; the
reason was only in the check run's annotations. A
`[workspace.metadata.dist.github-custom-runners]` entry overrides dist's choice.

**`.github/workflows/release.yml` is generated by `dist`; do not hand-edit it.**
Change `[workspace.metadata.dist]` in `Cargo.toml` and run `dist generate`.
`dist init` will try to set `[profile.dist] lto = "thin"`, which undoes the fat
LTO; check it has not come back. SECURITY.md names the dist version whose
installers it describes, so re-read that section after an upgrade.

Targets left out: `aarch64-pc-windows-msvc` and musl, because `ring` needs a C
toolchain for them. The same reason stops a Windows or NetBSD cross-check from a
Mac. macOS notarization is unsupported by dist and does not matter here.

## Working with GitHub

- **`main` is protected**; everything arrives by PR.
- **`gh pr checks` says "no checks reported" before the workflows exist.** Wait
  for a *named* check, `test (windows-latest)`, to appear and then for nothing
  to be pending. `dist plan` reports first and satisfies a naive count.
- **A red `supply chain` check may not be the PR's doing.** `cargo deny` reads
  the live advisory database; compare `git show origin/main:Cargo.lock`. The fix
  is usually `cargo update -p`, and the advisory a reason to release.
- **A PR stacked on another dies with its base**, and a closed PR cannot be
  retargeted. Retarget it before merging the base.
- **Merge Dependabot's grouped PR first.** Merging others closes it and opens a
  replacement with different contents.
- **Head branches are deleted on merge**; a lingering `origin/<branch>` is a
  stale local ref. `git fetch --prune`.
- **Do not undo a deliberate break with `git checkout <file>`** while the work is
  uncommitted; it discards the work too. BSD `sed` has no `\b`; use `perl -pi`.

## Housekeeping

- **`docs/demo.gif` is regenerated by `docs/record-demo.sh`**, which needs
  [`agg`](https://github.com/asciinema/agg)
  (`cargo install --locked --git https://github.com/asciinema/agg`). The script's
  comments say which steps are load-bearing. Compare the old and new first
  frames and re-read the caption and alt text: a GIF drifts from its caption in
  silence. `sips` gives frame 0 only, and agg's later frames are diffs.

- **The README's images float; its prose does not.** They are absolute
  `raw.githubusercontent.com/.../main/...` URLs, because `Cargo.toml` excludes
  `/docs`. Replacing one changes every published version at once, while each
  version's caption is frozen on crates.io. A new capture and its caption ship in
  the same release.

- **Three files under `docs/` look orphaned and must stay.** `docs/screenshot.png`
  is in the READMEs of 0.1.0 to 0.5.1, frozen on crates.io.
  `docs/clock-seconds-before.gif` and `docs/clock-seconds-after.gif` are embedded
  in #103's comments. Before deleting anything there, search issue and PR
  comments for its name, not only the tree.

- **Checking that the README renders means measuring, not reading.** A drawn box
  has one pixel width; `every_panel_drawing_in_the_readme_is_a_rectangle` covers
  that, but not what the box *says*, so grep the samples after changing what a
  panel draws. GitHub prefixes heading ids with `user-content-`. crates.io's copy
  is at `.../api/v1/crates/mirador/<version>/readme` and needs `curl -L`.

- **Testing an installer edits the real shell profile**, and a scratch `HOME`
  does not stop it. Afterwards, grep `~/.zshrc`, `~/.profile`, `~/.zprofile` and
  `~/.zshenv` for the temporary path, take the lines out, and start a login
  shell to check.

- **`/usr/local/bin/mirador` on the owner's Mac is a symlink to this checkout's
  `target/debug/mirador`.** `cargo clean` breaks it until the next `cargo build`.
  To compare against a release, build its tag in its own target directory.

- Windows has been run by the owner through the PowerShell installer, including
  `mirador-update`. It is the least-travelled prebuilt platform, not an unknown.
