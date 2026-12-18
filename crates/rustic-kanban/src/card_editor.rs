//! The card dialog: one form (title, description, due date) for adding a card
//! and for editing one, so both ask for the same things in the same order.

use std::rc::Rc;

use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    calendar::Date as PickerDate,
    date_picker::{DatePicker, DatePickerState},
    dialog::DialogButtonProps,
    form::{field, v_form},
    input::{Input, InputState, Textarea, TextareaState},
};
use gpui_kit::*;
use kanban_store::{Card, CardId, Column, ColumnId};

use crate::board::BoardView;
use crate::dialogs;

/// What the dialog is for.
pub(crate) enum CardDialog {
    /// A new card, appended to the column.
    Add(Column),
    /// An existing card, which can also be deleted from here.
    Edit(Card),
}

/// What Save or Add does with the form's values.
#[derive(Clone, Copy)]
enum Commit {
    Add(ColumnId),
    Save(CardId),
}

/// Opens the card dialog. Changes go through `board`, which reloads itself; a
/// failure is shown as a notification.
pub(crate) fn open(
    board: WeakEntity<BoardView>,
    purpose: CardDialog,
    window: &mut Window,
    cx: &mut App,
) {
    let (heading, ok_text, commit, existing): (SharedString, &str, Commit, Option<Card>) =
        match purpose {
            CardDialog::Add(column) => (
                format!("New card in {}", column.name).into(),
                "Add",
                Commit::Add(column.id),
                None,
            ),
            CardDialog::Edit(card) => (
                "Edit card".into(),
                "Save",
                Commit::Save(card.id),
                Some(card),
            ),
        };

    let title = cx.new(|cx| {
        let state = InputState::new(window, cx).placeholder("Card title");
        match &existing {
            Some(card) => state.default_value(card.title.clone()),
            None => state,
        }
    });
    let description = cx.new(|cx| {
        let state = TextareaState::new(window, cx)
            .placeholder("Add a description…")
            .auto_grow(3, 10);
        match &existing {
            Some(card) => state.default_value(card.description.clone()),
            None => state,
        }
    });
    let due = cx.new(|cx| {
        let mut state = DatePickerState::new(window, cx);
        if let Some(date) = existing.as_ref().and_then(|card| card.due) {
            state.set_date(date, window, cx);
        }
        state
    });
    // Start typing straight away.
    title.update(cx, |title, cx| title.focus(window, cx));

    window.open_dialog(cx, move |dialog, _, _| {
        let (title, description, due, board) = (
            title.clone(),
            description.clone(),
            due.clone(),
            board.clone(),
        );
        let delete = existing.as_ref().map(|card| {
            let (board, card_id, card_title) = (board.clone(), card.id, card.title.clone());
            div().pt_2().child(
                Button::new("delete-card")
                    .ghost()
                    .cursor_pointer()
                    .danger()
                    .small()
                    .label("Delete card…")
                    .on_click(move |_, window, cx| {
                        // Replace the editor with the confirmation rather than
                        // stacking one dialog on another.
                        window.close_dialog(cx);
                        confirm_delete(board.clone(), card_id, card_title.clone(), window, cx);
                    }),
            )
        });

        dialog
            .title(heading.clone())
            .child(
                v_form()
                    .child(field().label("Title").child(Input::new(&title)))
                    .child(
                        field()
                            .label("Description")
                            .child(Textarea::new(&description)),
                    )
                    .child(
                        field().label("Due date").child(
                            DatePicker::new(&due)
                                .placeholder("No due date")
                                .cleanable(true),
                        ),
                    ),
            )
            .children(delete)
            .button_props(
                DialogButtonProps::default()
                    .ok_text(ok_text)
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| {
                        let new_title = title.read(cx).value().trim().to_owned();
                        if new_title.is_empty() {
                            return false;
                        }
                        let new_description = description.read(cx).value().trim().to_owned();
                        let new_due = match due.read(cx).date() {
                            PickerDate::Single(date) => date,
                            PickerDate::Range(..) => None,
                        };
                        let result = board
                            .update(cx, |board, cx| match commit {
                                Commit::Add(column) => board.add_card(
                                    column,
                                    &new_title,
                                    &new_description,
                                    new_due,
                                    cx,
                                ),
                                Commit::Save(card) => {
                                    board.save_card(card, &new_title, &new_description, new_due, cx)
                                }
                            })
                            .unwrap_or(Ok(()));
                        if let Err(message) = result {
                            window.push_notification(message, cx);
                        }
                        true
                    }),
            )
    });
}

/// Deleting is permanent, so it is confirmed, naming the card.
pub(crate) fn confirm_delete(
    board: WeakEntity<BoardView>,
    card: CardId,
    title: String,
    window: &mut Window,
    cx: &mut App,
) {
    dialogs::confirm_delete(
        format!("Delete “{title}”?").into(),
        dialogs::deletion_consequence(0),
        Rc::new(move |window, cx| {
            let deleted = board
                .update(cx, |board, cx| board.delete_card(card, cx))
                .unwrap_or(Ok(()));
            if let Err(message) = deleted {
                window.push_notification(message, cx);
            }
        }),
        window,
        cx,
    );
}
