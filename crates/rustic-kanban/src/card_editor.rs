//! The card dialog: one form (title, description, labels, due date) for adding a
//! card and for editing one, so both ask for the same things in the same order.

use std::rc::Rc;

use gpui_kit::component::{
    IconName, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    calendar::Date as PickerDate,
    date_picker::{DatePicker, DatePickerState},
    dialog::DialogButtonProps,
    form::{field, v_form},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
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

/// Opens the card dialog, offering the board's labels. Changes go through
/// `board`, which reloads itself; a failure is shown as a notification.
///
/// Not for use while `board` is being updated: it reads the board. From inside an
/// update, use [`open_with_labels`].
pub(crate) fn open(
    board: WeakEntity<BoardView>,
    purpose: CardDialog,
    window: &mut Window,
    cx: &mut App,
) {
    let labels = board
        .upgrade()
        .map(|board| board.read(cx).labels())
        .unwrap_or_default();
    open_with_labels(board, purpose, labels, window, cx);
}

/// Opens the card dialog offering `available` labels.
pub(crate) fn open_with_labels(
    board: WeakEntity<BoardView>,
    purpose: CardDialog,
    available: Vec<String>,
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
    let chosen = existing
        .as_ref()
        .map(|card| card.labels.clone())
        .unwrap_or_default();
    let labels = cx.new(|cx| LabelPicker::new(available, chosen, window, cx));
    // Start typing straight away.
    title.update(cx, |title, cx| title.focus(window, cx));

    window.open_dialog(cx, move |dialog, _, _| {
        let (title, description, due, labels, board) = (
            title.clone(),
            description.clone(),
            due.clone(),
            labels.clone(),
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
                    .child(field().label("Labels").child(labels.clone()))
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
                        // A label typed but not yet added still counts.
                        let new_labels = labels.read(cx).chosen_with_typed(cx);
                        let result = board
                            .update(cx, |board, cx| match commit {
                                Commit::Add(column) => board.add_card(
                                    column,
                                    &new_title,
                                    &new_description,
                                    new_due,
                                    &new_labels,
                                    cx,
                                ),
                                Commit::Save(card) => board.save_card(
                                    card,
                                    &new_title,
                                    &new_description,
                                    new_due,
                                    &new_labels,
                                    cx,
                                ),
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

/// Chooses a card's labels: the board's labels as toggle chips, and a field that
/// adds a new one (Enter or Add). A chosen chip is selected and shows a tick, so
/// its state reads without colour.
pub(crate) struct LabelPicker {
    /// Every label the dialog offers: the board's, plus any added here.
    available: Vec<String>,
    /// The chosen labels, in the order offered.
    chosen: Vec<String>,
    input: Entity<InputState>,
    _enter: Subscription,
}

impl LabelPicker {
    fn new(
        mut available: Vec<String>,
        chosen: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        for label in &chosen {
            if !contains(&available, label) {
                available.push(label.clone());
            }
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("New label"));
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add_typed(window, cx);
            }
        });
        Self {
            available,
            chosen,
            input,
            _enter: enter,
        }
    }

    fn toggle(&mut self, label: &str, cx: &mut Context<Self>) {
        match self
            .chosen
            .iter()
            .position(|chosen| chosen.eq_ignore_ascii_case(label))
        {
            Some(ix) => {
                self.chosen.remove(ix);
            }
            None => self.chosen.push(label.to_owned()),
        }
        cx.notify();
    }

    /// Adds the typed label (or chooses it, if the board already has it).
    fn add_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        let label = self
            .available
            .iter()
            .find(|known| known.eq_ignore_ascii_case(&typed))
            .cloned()
            .unwrap_or_else(|| {
                self.available.push(typed.clone());
                typed
            });
        if !contains(&self.chosen, &label) {
            self.chosen.push(label);
        }
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// The chosen labels, plus whatever is typed in the field.
    fn chosen_with_typed(&self, cx: &App) -> Vec<String> {
        let mut labels = self.chosen.clone();
        let typed = self.input.read(cx).value().trim().to_owned();
        if !typed.is_empty() && !contains(&labels, &typed) {
            labels.push(typed);
        }
        labels
    }
}

fn contains(labels: &[String], label: &str) -> bool {
    labels.iter().any(|known| known.eq_ignore_ascii_case(label))
}

impl Render for LabelPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chips: Vec<AnyElement> = self
            .available
            .iter()
            .map(|label| {
                let chosen = contains(&self.chosen, label);
                let name = label.clone();
                Button::new(SharedString::from(format!(
                    "label-{}",
                    label.to_lowercase()
                )))
                .small()
                .outline()
                .cursor_pointer()
                .selected(chosen)
                .when(chosen, |chip| chip.icon(IconName::Check))
                .label(label.clone())
                .accessibility_label(if chosen {
                    format!("{label}, chosen")
                } else {
                    label.clone()
                })
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(&name, cx)))
                .into_any_element()
            })
            .collect();

        v_flex()
            .w_full()
            .gap_2()
            .when(!chips.is_empty(), |picker| {
                picker.child(h_flex().flex_wrap().gap_1p5().children(chips))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.input).small()))
                    .child(
                        Button::new("add-label")
                            .small()
                            .cursor_pointer()
                            .label("Add")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_typed(window, cx)),
                            ),
                    ),
            )
    }
}
