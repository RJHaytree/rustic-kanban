//! UI integration tests for the window shell: sidebar navigation between the
//! Overview and project boards.

use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, MouseButton, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};
use kanban_store::{ProjectId, Store};
use rustic_kanban::Database;
use rustic_kanban::shell::AppShell;

async fn open_shell(cx: &mut TestAppContext) -> (AnyWindowHandle, ProjectId) {
    let mut store = Store::open_in_memory().expect("store");
    let project = store.create_project("Launch").expect("project").id;
    store.create_project("Garden").expect("project");
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_global(Database::new(store)));
    let window = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1200.), px(780.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(AppShell::new),
            )
        })
        .await
        .expect("open test window")
        .0;
    (window, project)
}

/// Clicks a sidebar row, found by its accessible name: the sidebar scopes its
/// rows' IDs, so the name is the stable handle.
fn click_sidebar(window: &mut Window, label: &str, cx: &mut gpui_kit::App) {
    let center = window.find_by_label(label).bounds().center();
    window.pointer_down(center, MouseButton::Left, cx);
    window.pointer_up(center, MouseButton::Left, cx);
}

#[gpui_kit::test]
async fn the_sidebar_switches_between_the_overview_and_a_board(cx: &mut TestAppContext) {
    let (window, _) = open_shell(cx).await;

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // The app opens on the Overview.
        assert!(window.try_find("new-project").is_some());
        assert!(window.try_find("project-menu").is_none());

        click_sidebar(window, "Launch", cx);
        assert!(
            window.try_find("project-menu").is_some(),
            "the board is open"
        );
        assert!(window.try_find("new-project").is_none());

        click_sidebar(window, "Overview", cx);
        assert!(
            window.try_find("new-project").is_some(),
            "back on the Overview"
        );
    })
    .unwrap();
}
