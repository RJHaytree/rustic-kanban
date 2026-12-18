//! Rustic Kanban: projects, each with its own Kanban board, stored in SQLite.
//!
//! `main.rs` only calls [`run`]; views live in feature modules so UI integration
//! tests under `tests/` can drive them.

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;

use gpui_kit::component::{Theme, ThemeMode, TitleBar};
use gpui_kit::*;
use kanban_store::Store;

pub mod board;
mod card_editor;
mod dates;
#[cfg(debug_assertions)]
mod demo;
mod dialogs;
pub mod notes;
pub mod projects;
pub mod search;
pub mod shell;
mod surfaces;

use shell::AppShell;

/// The application's database, shared by every view as a GPUI global.
///
/// A wrapper because the store crate has no GPUI dependency, and Rust's orphan
/// rule forbids implementing GPUI's `Global` for it here directly.
pub struct Database(Store);

impl Database {
    pub fn new(store: Store) -> Self {
        Self(store)
    }
}

impl Global for Database {}

impl Deref for Database {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.0
    }
}

impl DerefMut for Database {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.0
    }
}

/// Where the database lives: the user's app-data directory.
fn database_path(file_name: &str) -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Rustic Kanban")
        .join(file_name)
}

/// Today's date in the user's time zone; due dates are compared against it.
pub fn today() -> jiff::civil::Date {
    jiff::ZonedDateTime::now().date()
}

/// Opens the real database, or in debug builds with `--demo` a freshly seeded
/// demo database.
fn open_store() -> Result<Store, String> {
    #[cfg(debug_assertions)]
    if std::env::args().any(|arg| arg == "--demo") {
        let path = database_path("kanban-demo.sqlite3");
        // Recreated each launch so the sample dates stay relative to today.
        if path.exists() {
            std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        }
        let mut store =
            Store::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        demo::seed(&mut store, today()).map_err(|error| format!("demo data: {error}"))?;
        return Ok(store);
    }

    let path = database_path("kanban.sqlite3");
    Store::open(&path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Opens the database and the main window, then runs until the app quits.
pub fn run() {
    let store = match open_store() {
        Ok(store) => store,
        Err(error) => {
            eprintln!("Couldn’t open the database: {error}");
            std::process::exit(1);
        }
    };

    // `AllAssets`, not `Assets`: the default bundle embeds only the components' own
    // icons, so any other `assets::IconName` would silently draw as empty space.
    application().with_assets(assets::AllAssets).run(move |cx| {
        init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        cx.set_global(Database::new(store));
        cx.bind_keys(search::key_bindings());

        // Physical window sizes: the one place pixels are the right unit. The default
        // fits the sidebar and three columns; the minimum keeps the sidebar and one
        // full column usable.
        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        // The app draws its own title bar (`AppShell`), so start from the options
        // `TitleBar` expects; the title still names the window in the taskbar.
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.), px(480.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Rustic Kanban".into()),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        };

        open_window(options, cx, |window, cx| {
            cx.new(|cx| AppShell::new(window, cx))
        })
        .detach_and_log_err(cx);
    });
}
