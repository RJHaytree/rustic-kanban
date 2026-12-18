# Rustic Kanban

A desktop Kanban app in Rust on [GPUI Kit](https://gpui-kit.com) 1.0 (the `gpui-kit` crate, built on
Zed's GPUI), storing data in SQLite. Each project has one board; a board has ordered columns, and
columns have ordered cards (title and description).

## Layout

A Cargo workspace, split along the boundary popular GPUI apps use: a UI-free core and a thin app.

- `crates/kanban-store` — SQLite persistence and domain types (`Project`, `Column`, `Card`,
  `Board`, `ProjectSummary`, ID newtypes). **No GPUI dependency.** It owns ordering: positions stay
  contiguous, and moves are "put item X at index `ix` of parent Y". New projects get the default
  columns. Schema changes are numbered `MIGRATIONS` tracked by `PRAGMA user_version`: append one,
  never edit a released one. Dates are `jiff::civil::Date`, stored as ISO `YYYY-MM-DD` text. A
  card's stage comes from its column: first = to do, last = done, between = in progress.
- `crates/rustic-kanban` — the GPUI Kit app.
  - `src/main.rs` — entry point only; calls `rustic_kanban::run()`. Release builds have no console
    window (`windows_subsystem`); debug builds keep it for logs and panics.
  - `src/lib.rs` — `run()` (opens the database, theme, window) and `Database`, the GPUI global
    wrapping the store (a wrapper because of the orphan rule).
  - `src/shell.rs` — `AppShell`, the window's root: an app-drawn `TitleBar` (window controls
    inside it, Discord-style; the window uses `TitleBar::window_options()`) above the current
    screen. Window chrome lives here, never in a screen.
  - `src/<feature>.rs` or `src/<feature>/` — views grouped by feature, not by type:
    `shell.rs` (title bar + project sidebar + current screen; owns navigation and project
    rename/delete), `projects.rs` (project summaries and the Overview page), `board.rs` (one
    project's header, columns and cards), `card_editor.rs` (the card dialog), `dialogs.rs`
    (shared name and delete-confirmation dialogs), `surfaces.rs` (the app's panel/raised
    surface layers, derived from theme tokens because the dark theme draws background and
    group boxes in one colour), `dates.rs` (how dates are worded). Screens never switch
    themselves: they emit events (`ProjectListEvent::Open`, `BoardEvent::{Changed, Rename,
    Delete}`) and `AppShell` acts on them.
  - `tests/` — UI integration tests (`#[gpui_kit::test]`) driving the real views.

Do not add global `views/`, `models/` or `dialogs/` folders. Split a feature into its own crate only
when it has its own state and lifecycle and a real second owner.

## Commands

Run from the repository root.

- Run (debug): `cargo run -p rustic-kanban`
- Run without a console: `cargo run --release -p rustic-kanban`
- Run with sample data (debug only): `cargo run -p rustic-kanban -- --demo` — uses a separate
  `kanban-demo.sqlite3`, recreated and seeded (`src/demo.rs`) on every launch; real data is untouched.
- Store tests (fast, no GPUI): `cargo test -p kanban-store`
- All tests: `cargo test --workspace`
- Lint: `cargo clippy --workspace --all-targets -- -D warnings`
- Format: `cargo fmt`

The database lives at `%APPDATA%\Rustic Kanban\kanban.sqlite3` (the platform data directory).

## Conventions

Load these skills before working on the code they cover:

- `gpui-kit` — read its **Coding Guides** before any architecture, state, API or testing decision.
- `gpui-kit-design-guides` — read before changing any screen, layout, colour, copy or interaction.
- `rust-best-practices` — general Rust style, errors and tests.

Rules that matter most here:

- **Never invent an API.** Check the real signature in the installed source
  (`~/.cargo/registry/src/*/gpui-component-1.0.0`, `gpui-0.3.0`, `gpui-base-1.0.0`) or the
  component docs (`https://gpui-kit.com/component/{name}.md`). GPUI differs from React/CSS habits,
  e.g. `.font_weight(FontWeight::SEMIBOLD)`, `.when(..)` needs
  `gpui_kit::prelude::FluentBuilder`, and `.small()` needs `Sizable`. Icons: `component::IconName`
  is a small built-in set; the full Lucide set (1,830) is `gpui_kit::assets::IconName`. The app
  registers `assets::AllAssets` (not `Assets`, which embeds only the components' default icons —
  any other icon silently renders as blank space and shifts the text beside it). In test
  modules never `use super::*` from a file that globs `gpui_kit::*`: it imports `gpui_kit::test`,
  which shadows `#[test]` (fails as "recursion limit reached").
- **Theme tokens only:** colours from `cx.theme()`, spacing and type from rem helpers (`p_4()`,
  `gap_2()`, `text_sm()`). No raw hex/rgb or `px(..)` in UI code, except documented physical sizes
  (the window size in `lib.rs`).
- **Stable identity:** element IDs derive from domain IDs (`project-{id}`), never list indexes.
- **State ownership:** domain data lives in the store; each view owns what it renders and calls
  `cx.notify()` after a change. Keep `render` free of side effects.
- **Every action reachable by keyboard.** Drag and drop always has a menu or keyboard equivalent.
- **Copy:** sentence case, `…` on commands that open a dialog (`New project…`), specific button
  labels (`Create`, `Delete`) rather than `OK`/`Yes`.
- **Pointer:** every `Button` the app builds gets `.cursor_pointer()` (Ryan's decision, overriding
  the Design Guides' arrow-on-buttons rule). Library-built buttons (dialog OK/Cancel, date picker)
  keep GPUI Kit's arrow; that can't be changed from the app.
- Errors the user can act on are shown in the UI (notification or inline), not only logged.
- Dark theme by default; never convey meaning by colour alone.

## Status

Built in stages, each reviewed before the next:

1. Done — store (full data model, due dates, per-project summaries, migrations; 17 tests) and the
   home page (summary strip: Overdue / Due this week / In progress; project cards with progress,
   stage counts and the most pressing date; New project…).
2a. Done — opening a project from its card, the board (columns side by side, each scrolling its
    cards), Add card, and the card dialog (title, description, due date, Delete card…).
2b. Done — moving cards (drag onto a card to insert above it, onto a column to append; or the
    card's menu: right-click / Shift+F10, with Move to…, Move up/down, Edit, Delete) and editing
    columns (the header's "⋯" menu: rename, move left/right, delete with a confirmation naming
    the card count; Add column… in the board header). The last column can't be deleted.
- Gotchas: a drag preview renders above the window, outside `AppShell`, so it inherits no text
  colour — set `text_color(theme.foreground)` on it. Every scroll area shows a scrollbar.
  Vertical areas use `overflow_y_scrollbar()`. **Horizontal areas must not use
  `overflow_x_scrollbar()`**: its wrapper calls `lock_scroll_axis()`, so a mouse wheel can't
  scroll it. Use `overflow_x_scroll().track_scroll(&handle).horizontal_scrollbar(&handle)`
  with a view-owned `ScrollHandle`. GPUI passes a wheel event to every scroll area under the
  pointer, so a nested scroller must `stop_propagation()` in `on_scroll` when it can scroll
  (see `board.rs`). `tests/board_ui.rs` covers both behaviours.
3. Done — professional dark UI pass (Ryan's choices: sidebar + board shell; cards show title +
   key details). Sidebar: Overview, then projects (overdue count, right-click Rename/Delete,
   "+" New project…). Board header: name, progress, Add column…, project "⋯" menu. Columns:
   stage icon (circle / dot / check, so stage reads without colour) and count pill. Cards:
   title plus a details row (due: Overdue = danger + ⚠, due today/tomorrow = warning, else
   muted; description marker), and a full screen-reader label.
4. Ryan's agreed order: notes → labels with search and filters → checklists, each reviewed.
   Notes built (`notes.rs`, store migration 3): general notes (sidebar → Notes) and project
   notes (board tab Board | Notes); Markdown shown with `TextView::markdown`, edited as
   source; saved as typed (no Save button, no lost drafts), Done returns to the formatted
   view. Note edit times are passed into the store (`Timestamp`), never read from a clock
   there, so ordering tests are deterministic.
   Labels, filters and search built (store migration 4, `card_labels`): labels are free-text
   tags on cards, picked or added in the card dialog (`LabelPicker`), shown as neutral chips;
   a label exists while a card uses it. Board Filter menu: Overdue / Due this week and labels
   (any chosen label); the button stays selected and counts choices, column pills show
   "shown/total", Clear filters resets. `search.rs`: title-bar search (Ctrl+K, ↑↓, Enter,
   Esc) over projects, cards (title, description, labels) and notes; `AppShell` opens the
   chosen result. A card result is located, not opened (Ryan's call): Board tab, a hiding
   filter cleared, scrolled into view both ways, outlined and focused (Enter opens it),
   until the next press on the board.
- Gotcha: shortcuts travel from the focused element up to the root, so with nothing
  focused they reach no one. `AppShell` holds a fallback `FocusHandle` (focused at launch,
  after search, and when a press leaves nothing focused).
- Gotcha: `ScrollHandle::scroll_to_item(ix)` counts the scroll area's children, and
  `.vertical_scrollbar()` / `.horizontal_scrollbar()` add a child where they're called.
  Call them after the content, or item `ix` is off by one.
- Gotcha: key bindings need real modifiers (`ctrl-k` / `cmd-k`). `secondary-` works only
  in test helpers; `KeyBinding::new` panics on it at startup. `search::key_bindings` is
  covered by a test for that reason.
- Gotcha: never `read` an entity from code that runs inside that entity's `update` (GPUI
  panics: "already being updated"). E.g. `BoardView::open_card` passes its labels to
  `card_editor::open_with_labels` instead of letting the editor read the board.
- UI tests: sidebar rows scope their IDs, so tests find them by accessible name
  (`TestQueryExt::find_by_label`) and click the centre (`tests/shell_ui.rs`).
- Gotcha: `Button` always centres its `.label()`/`.icon()` (the inner row's style is
  crate-private), so `.justify_start()` on the button does nothing. For a leading-aligned
  button, skip label/icon and add one `h_flex().w_full()` child, plus an
  `accessibility_label`.
- Gotcha: a `render_*` helper taking `cx: &mut Context<Self>` and returning `impl IntoElement`
  keeps `cx` borrowed (Rust 2024 captures it); return `AnyElement` if it is called in a loop.
