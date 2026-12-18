//! UI integration tests for the window shell: sidebar navigation between the
//! Overview and project boards, and the universal search.

use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, MouseButton, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};
use kanban_store::{CardId, Store};
use rustic_kanban::Database;
use rustic_kanban::shell::AppShell;

/// A window on two projects; "Launch" has one card, "Write the launch email".
async fn open_shell(cx: &mut TestAppContext) -> (AnyWindowHandle, CardId) {
    let mut store = Store::open_in_memory().expect("store");
    let project = store.create_project("Launch").expect("project").id;
    store.create_project("Garden").expect("project");
    let column = store.board(project).expect("board").columns[0].0.id;
    let card = store
        .add_card(column, "Write the launch email")
        .expect("card");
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
                |window, cx| cx.new(|cx| AppShell::new(window, cx)),
            )
        })
        .await
        .expect("open test window")
        .0;
    (window, card)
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

#[gpui_kit::test]
async fn searching_for_a_card_shows_it_on_its_board(cx: &mut TestAppContext) {
    let (window, card) = open_shell(cx).await;

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("search-field", cx);
        window.input("EMAIL", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let result = format!("search-card-{}", card.0);
        assert!(window.try_find(result).is_some(), "the card is listed");
        assert!(
            window.try_find("search-project-1").is_none(),
            "the Launch project doesn't match \"email\""
        );

        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("project-menu").is_some(),
            "its board is open"
        );
        // Located, not opened: the card holds keyboard focus and no editor opens.
        assert_eq!(
            window.find(format!("card-{}", card.0)).focused(),
            Some(true),
            "the card has focus"
        );
        assert!(
            window.try_find("delete-card").is_none(),
            "no editor is open"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
async fn ctrl_k_focuses_the_search_field_from_anywhere(cx: &mut TestAppContext) {
    let (window, _) = open_shell(cx).await;
    cx.update(|cx| cx.bind_keys(rustic_kanban::search::key_bindings()));

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(window.find("search-field").focused(), Some(true));
        window.press(rustic_kanban::search::FOCUS_SEARCH_KEY, cx);
        assert_eq!(
            window.find("search-field").focused(),
            Some(true),
            "focused on launch"
        );

        // After a search is dismissed, the shortcut still works.
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_ne!(
            window.find("search-field").focused(),
            Some(true),
            "Esc leaves the field"
        );
        window.press(rustic_kanban::search::FOCUS_SEARCH_KEY, cx);
        assert_eq!(
            window.find("search-field").focused(),
            Some(true),
            "focused after Esc"
        );
    })
    .unwrap();
}
