//! UI integration tests for notes, driving the real `NotesView` in a headless window.

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size,
};
use kanban_store::Store;
use rustic_kanban::Database;
use rustic_kanban::notes::NotesView;

async fn open_notes(cx: &mut TestAppContext) -> AnyWindowHandle {
    let store = Store::open_in_memory().expect("store");
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_global(Database::new(store)));
    cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1000.), px(700.)),
                ))),
                ..Default::default()
            },
            cx,
            |_, cx| cx.new(|cx| NotesView::new(None, cx)),
        )
    })
    .await
    .expect("open test window")
    .0
}

fn saved_titles(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        cx.global::<Database>()
            .notes(None)
            .expect("notes")
            .into_iter()
            .map(|note| note.title)
            .collect()
    })
}

#[gpui_kit::test]
async fn a_new_note_is_saved_as_its_title_is_typed(cx: &mut TestAppContext) {
    let window = open_notes(cx).await;

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("edit-note").is_none(), "no note yet");
        window.click("new-note", cx);
        // The new note opens for editing with its title field focused.
        assert!(window.try_find("done-editing").is_some());
        window.input("Shopping list", cx);
    })
    .unwrap();
    cx.run_until_parked();

    // Saved while typing, before Done.
    assert_eq!(saved_titles(cx), ["Shopping list"]);

    cx.update_window(window, |_, window, cx| {
        window.click("done-editing", cx);
        assert!(
            window.try_find("edit-note").is_some(),
            "back to the formatted view"
        );
    })
    .unwrap();
    assert_eq!(saved_titles(cx), ["Shopping list"]);
}
