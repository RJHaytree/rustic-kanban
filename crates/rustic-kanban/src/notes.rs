//! Notes: a list of notes beside the selected one, which reads as formatted
//! Markdown or, after Edit, as its Markdown source.
//!
//! One view serves both kinds of note: the general notes (sidebar → Notes) and a
//! project's notes (the board's Notes tab). While a note is being edited every
//! change is saved as it is typed, so leaving the screen or closing the app can't
//! lose a draft; Done only returns to the formatted view.

use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;
use jiff::civil::Date;
use kanban_store::{Note, NoteId, ProjectId};

use crate::dates::{edited, local_day};
use crate::dialogs;
use crate::{Database, today};

/// The title a note gets when it is created, or when its title is cleared.
const UNTITLED: &str = "Untitled note";

/// Owns one set of notes (general, or one project's), which note is selected,
/// and the draft while it is being edited.
pub struct NotesView {
    project: Option<ProjectId>,
    notes: Vec<Note>,
    selected: Option<NoteId>,
    draft: Option<Draft>,
    /// The day edit times are worded against.
    today: Date,
    error: Option<SharedString>,
}

/// The note being edited: its fields, and the subscriptions that save them.
struct Draft {
    note: NoteId,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    _saves: [Subscription; 2],
}

impl NotesView {
    pub fn new(project: Option<ProjectId>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            project,
            notes: Vec::new(),
            selected: None,
            draft: None,
            today: today(),
            error: None,
        };
        view.reload(cx);
        view
    }

    /// Re-reads the notes, keeping the selection when that note still exists and
    /// otherwise selecting the most recently edited one.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.today = today();
        match cx.global::<Database>().notes(self.project) {
            Ok(notes) => {
                self.notes = notes;
                let still_there = self
                    .selected
                    .is_some_and(|id| self.notes.iter().any(|note| note.id == id));
                if !still_there {
                    self.selected = self.notes.first().map(|note| note.id);
                }
            }
            Err(error) => self.error = Some(format!("Couldn’t load notes: {error}").into()),
        }
        cx.notify();
    }

    fn selected_note(&self) -> Option<&Note> {
        let id = self.selected?;
        self.notes.iter().find(|note| note.id == id)
    }

    /// Shows `id`, e.g. from a search result. The list is re-read first, since the
    /// note may be newer than this view's copy.
    pub(crate) fn reveal(&mut self, id: NoteId, cx: &mut Context<Self>) {
        self.reload(cx);
        self.select(id, cx);
    }

    fn select(&mut self, id: NoteId, cx: &mut Context<Self>) {
        if self.selected != Some(id) {
            self.finish_editing(cx);
            self.selected = Some(id);
            cx.notify();
        }
    }

    /// Creates an untitled note and opens it for editing with its title selected.
    fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(cx);
        match cx
            .global::<Database>()
            .create_note(self.project, UNTITLED, Timestamp::now())
        {
            Ok(note) => {
                self.selected = Some(note.id);
                self.reload(cx);
                self.start_editing(window, cx);
                if let Some(draft) = &self.draft {
                    draft.title.update(cx, |title, cx| title.focus(window, cx));
                }
            }
            Err(error) => self.error = Some(format!("Couldn’t create the note: {error}").into()),
        }
    }

    fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.selected_note().cloned() else {
            return;
        };
        // An untitled note's field starts empty, showing "Untitled note" as its
        // placeholder, so a new note's title can be typed straight away.
        let title = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder(UNTITLED);
            if note.title == UNTITLED {
                state
            } else {
                state.default_value(note.title.clone())
            }
        });
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Write in Markdown…")
                .default_value(note.body.clone())
        });
        let save = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| {
            if matches!(event, InputEvent::Change) {
                this.save_draft(cx);
            }
        };
        let saves = [
            cx.subscribe(&title, move |this, _, event, cx| save(this, event, cx)),
            cx.subscribe(&body, move |this, _, event, cx| save(this, event, cx)),
        ];
        body.update(cx, |body, cx| body.focus(window, cx));
        self.draft = Some(Draft {
            note: note.id,
            title,
            body,
            _saves: saves,
        });
        cx.notify();
    }

    /// Saves the draft as it stands. An empty title saves as "Untitled note".
    fn save_draft(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let title = draft.title.read(cx).value().trim().to_owned();
        let title = if title.is_empty() {
            UNTITLED.to_owned()
        } else {
            title
        };
        let body = draft.body.read(cx).value().to_string();
        let note = draft.note;
        match cx
            .global::<Database>()
            .update_note(note, &title, &body, Timestamp::now())
        {
            Ok(()) => {
                self.error = None;
                self.reload(cx);
            }
            Err(error) => self.error = Some(format!("Couldn’t save the note: {error}").into()),
        }
    }

    /// Saves and leaves editing, back to the formatted view.
    fn finish_editing(&mut self, cx: &mut Context<Self>) {
        if self.draft.is_some() {
            self.save_draft(cx);
            self.draft = None;
            cx.notify();
        }
    }

    /// Confirms, then deletes the note.
    fn confirm_delete(&mut self, note: &Note, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let id = note.id;
        dialogs::confirm_delete(
            format!("Delete “{}”?", note.title).into(),
            dialogs::deletion_consequence(0),
            Rc::new(move |window, cx| {
                let deleted = view
                    .update(cx, |view, cx| view.delete_note(id, cx))
                    .unwrap_or(Ok(()));
                if let Err(message) = deleted {
                    window.push_notification(message, cx);
                }
            }),
            window,
            cx,
        );
    }

    fn delete_note(&mut self, id: NoteId, cx: &mut Context<Self>) -> Result<(), SharedString> {
        if self.draft.as_ref().is_some_and(|draft| draft.note == id) {
            self.draft = None;
        }
        let result = cx.global::<Database>().delete_note(id);
        self.reload(cx);
        result.map_err(|error| format!("Couldn’t delete the note: {error}").into())
    }

    /// The list pane: a count and New note, then one row per note.
    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = self
            .notes
            .iter()
            .map(|note| self.render_row(note, cx))
            .collect();
        let theme = cx.theme();
        let count = match self.notes.len() {
            1 => "1 note".to_owned(),
            n => format!("{n} notes"),
        };

        v_flex()
            .w_72()
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(count),
                    )
                    .child(
                        Button::new("new-note")
                            .small()
                            .cursor_pointer()
                            .icon(IconName::Plus)
                            .label("New note")
                            .on_click(cx.listener(|this, _, window, cx| this.new_note(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .id("note-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_2()
                    .pb_2()
                    .gap_1()
                    .children(rows),
            )
    }

    /// A note in the list: its title, then when it was edited and its first line.
    /// The selected row keeps a filled background.
    fn render_row(&self, note: &Note, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = note.id;
        let edited = edited(local_day(note.updated), self.today);
        let detail = match preview(&note.body) {
            Some(first_line) => format!("{edited} · {first_line}"),
            None => edited.clone(),
        };

        Button::new(SharedString::from(format!("note-{}", id.0)))
            .ghost()
            .selected(self.selected == Some(id))
            .w_full()
            .h_auto()
            .px_2()
            .py_2()
            .cursor_pointer()
            .accessibility_label(format!("{}, {edited}", note.title))
            .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(note.title.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(detail),
                    ),
            )
            .into_any_element()
    }

    /// The selected note: formatted, or its fields while editing.
    fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(note) = self.selected_note().cloned() else {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No notes yet"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Choose New note to start one."),
                )
                .into_any_element();
        };

        if let Some(draft) = self.draft.as_ref().filter(|draft| draft.note == note.id) {
            return v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_3()
                        .px_6()
                        .py_3()
                        .child(div().flex_1().min_w_0().child(Input::new(&draft.title)))
                        .child(
                            Button::new("done-editing")
                                .primary()
                                .small()
                                .cursor_pointer()
                                .label("Done")
                                .on_click(cx.listener(|this, _, _, cx| this.finish_editing(cx))),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .px_6()
                        .child(Textarea::new(&draft.body).h(relative(1.))),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px_6()
                        .py_2()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(
                            "Saved as you type. Markdown: # heading, - list, - [ ] task, **bold**, [link](https://…)",
                        ),
                )
                .into_any_element();
        }

        let delete_target = note.clone();
        let view = cx.entity().downgrade();
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_3()
                    .px_6()
                    .py_3()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(note.title.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(edited(local_day(note.updated), self.today)),
                    )
                    .child(
                        Button::new("edit-note")
                            .small()
                            .cursor_pointer()
                            .icon(Icon::new(LucideIcon::Pencil))
                            .label("Edit")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.start_editing(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("note-menu")
                            .ghost()
                            .small()
                            .cursor_pointer()
                            .icon(IconName::Ellipsis)
                            .accessibility_label(format!("{} note actions", note.title))
                            .tooltip("Note actions")
                            .dropdown_menu(move |menu, _, _| {
                                let (view, note) = (view.clone(), delete_target.clone());
                                menu.item(PopupMenuItem::new("Delete note…").danger().on_click(
                                    move |_, window, cx| {
                                        view.update(cx, |view, cx| {
                                            view.confirm_delete(&note, window, cx)
                                        })
                                        .ok();
                                    },
                                ))
                            }),
                    ),
            )
            .child(if note.body.trim().is_empty() {
                div()
                    .px_6()
                    .py_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("This note is empty. Choose Edit to write it.")
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .px_6()
                    .pb_4()
                    .child(
                        TextView::markdown(
                            SharedString::from(format!("note-body-{}", note.id.0)),
                            note.body.clone(),
                        )
                        .selectable(true)
                        .scrollable(true)
                        .size_full(),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }
}

impl Render for NotesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.error.clone();
        h_flex()
            .size_full()
            .items_stretch()
            .child(self.render_list(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when_some(error, |pane, error| {
                        pane.child(
                            div()
                                .px_6()
                                .pt_3()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(error),
                        )
                    })
                    .child(self.render_detail(cx)),
            )
    }
}

/// The first line of a note's Markdown as plain words, for the list: heading,
/// list and quote markers are dropped, and long lines are cut short.
fn preview(body: &str) -> Option<String> {
    const LIMIT: usize = 80;
    let line = body
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['#', '>', '-', '*', '+'])
                .trim_start()
                .trim_start_matches("[ ]")
                .trim_start_matches("[x]")
                .trim()
        })
        .find(|line| !line.is_empty())?;
    let mut text: String = line.chars().take(LIMIT).collect();
    if line.chars().count() > LIMIT {
        text.push('…');
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: the glob would bring in `gpui_kit::test`, which shadows `#[test]`.
    use super::preview;

    #[test]
    fn the_preview_is_the_first_line_without_markdown_markers() {
        assert_eq!(
            preview("# Launch plan\nDetails"),
            Some("Launch plan".into())
        );
        assert_eq!(preview("\n\n- [ ] Book venue"), Some("Book venue".into()));
        assert_eq!(preview("> quoted"), Some("quoted".into()));
    }

    #[test]
    fn an_empty_note_has_no_preview() {
        assert_eq!(preview(""), None);
        assert_eq!(preview("  \n#\n"), None);
    }

    #[test]
    fn long_lines_are_cut_short() {
        let long = "word ".repeat(40);
        let text = preview(&long).expect("preview");
        assert!(text.ends_with('…'));
        assert_eq!(text.chars().count(), 81);
    }
}
