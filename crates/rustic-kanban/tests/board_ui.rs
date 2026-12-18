//! UI integration tests for the board, driving the real `BoardView` in a headless
//! window.

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, ScrollDelta, SharedString, TestAppContext,
    WindowBounds, WindowOptions, point, px, size,
};
use kanban_store::{CardId, ProjectId, Store};
use rustic_kanban::Database;
use rustic_kanban::board::BoardView;

/// A board wider than the window: six columns of one card each, plus a first
/// column with enough cards to overflow its height. Returns each column's first card.
fn seed(cx: &mut TestAppContext) -> (ProjectId, Vec<CardId>) {
    let mut store = Store::open_in_memory().expect("store");
    let project = store.create_project("Wide").expect("project").id;
    for name in ["Review", "Blocked", "Testing"] {
        store.add_column(project, name).expect("column");
    }
    let columns: Vec<_> = store
        .board(project)
        .expect("board")
        .columns
        .iter()
        .map(|(column, _)| column.id)
        .collect();
    let mut first_cards = Vec::new();
    for (ix, column) in columns.iter().enumerate() {
        first_cards.push(
            store
                .add_card(*column, &format!("Card {ix}"))
                .expect("card"),
        );
    }
    for n in 0..30 {
        store
            .add_card(columns[0], &format!("Extra {n}"))
            .expect("card");
    }
    cx.update(|cx| cx.set_global(Database::new(store)));
    (project, first_cards)
}

async fn open_board(
    cx: &mut TestAppContext,
    project: ProjectId,
) -> (AnyWindowHandle, Entity<BoardView>) {
    cx.update(gpui_kit::init);
    cx.update(move |cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(800.), px(600.)),
                ))),
                ..Default::default()
            },
            cx,
            move |_, cx| cx.new(|cx| BoardView::new(project, "Wide".into(), cx)),
        )
    })
    .await
    .expect("open test window")
}

fn card(id: CardId) -> SharedString {
    format!("card-{}", id.0).into()
}

/// A wheel turned "down" by `pixels`.
fn wheel_down(pixels: f32) -> ScrollDelta {
    ScrollDelta::Pixels(point(px(0.), px(-pixels)))
}

#[gpui_kit::test]
async fn the_wheel_scrolls_the_board_sideways_to_reach_the_last_column(cx: &mut TestAppContext) {
    let (project, first_cards) = seed(cx);
    let (window, _) = open_board(cx, project).await;
    let last = card(*first_cards.last().expect("cards"));
    let short_column_card = card(first_cards[1]);

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let before = window.find(last.clone()).bounds();
        assert!(
            before.left() > px(800.),
            "the last column starts off-screen"
        );

        // Over a column whose cards fit, the wheel moves the whole board.
        window.scroll(short_column_card.clone(), wheel_down(2000.), cx);
        let after = window.find(last.clone()).bounds();
        assert!(after.left() < before.left(), "the board scrolled sideways");
        assert!(after.right() <= px(800.), "the last column is now in view");
    })
    .unwrap();
}

#[gpui_kit::test]
async fn the_wheel_over_a_long_column_scrolls_only_that_column(cx: &mut TestAppContext) {
    let (project, first_cards) = seed(cx);
    let (window, _) = open_board(cx, project).await;
    let long_column_card = card(first_cards[0]);
    let last = card(*first_cards.last().expect("cards"));

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let card_before = window.find(long_column_card.clone()).bounds();
        let board_before = window.find(last.clone()).bounds();

        window.scroll(long_column_card.clone(), wheel_down(200.), cx);

        let card_after = window.find(long_column_card.clone()).bounds();
        assert!(card_after.top() < card_before.top(), "the column scrolled");
        assert_eq!(
            window.find(last.clone()).bounds().left(),
            board_before.left(),
            "the board stayed put"
        );
    })
    .unwrap();
}

/// The last card of the long first column, read back from the store.
fn last_card_of_first_column(cx: &mut TestAppContext, project: ProjectId) -> CardId {
    cx.update(|cx| {
        let board = cx.global::<Database>().board(project).expect("board");
        board.columns[0].1.last().expect("cards").id
    })
}

#[gpui_kit::test]
async fn a_located_card_is_scrolled_into_view_and_focused(cx: &mut TestAppContext) {
    let (project, first_cards) = seed(cx);
    let (window, view) = open_board(cx, project).await;
    let deep = last_card_of_first_column(cx, project);
    let far = *first_cards.last().expect("cards");

    for target in [deep, far] {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |board, cx| board.locate_card(target, window, cx));
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(window, |_, window, cx| {
            // One frame applies the scroll, the next shows where it landed.
            window.render_frame(cx);
            window.render_frame(cx);
            let long_column = cx
                .global::<Database>()
                .board(project)
                .expect("board")
                .columns[0]
                .0
                .id;
            let column = window.find(format!("column-{}", long_column.0)).bounds();
            assert!(
                column.bottom() <= px(600.),
                "the long column fits the window: {column:?}"
            );
            let found = window.find(card(target));
            let bounds = found.bounds();
            assert!(
                bounds.top() >= px(0.) && bounds.bottom() <= px(600.),
                "card {} is in view vertically: {bounds:?}",
                target.0
            );
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= px(800.),
                "card {} is in view horizontally: {bounds:?}",
                target.0
            );
            assert_eq!(found.focused(), Some(true), "card {} has focus", target.0);
        })
        .unwrap();
    }
}
