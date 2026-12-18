//! One project's board: a header bar, then its columns side by side, each with
//! its cards.
//!
//! Every change has a mouse path and a keyboard path:
//! - cards move by dragging, or from their menu (right-click, or Shift+F10 when focused);
//! - columns are edited from the "⋯" button in their header;
//! - the project itself is renamed or deleted from the "⋯" button in the board header.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement as _,
    tab::TabBar,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::civil::Date;
use kanban_store::{Board, Card, CardId, Column, ColumnId, NoteId, ProjectId};

use crate::card_editor::{self, CardDialog};
use crate::dates::relative_day;
use crate::dialogs::{self, NameDialog};
use crate::notes::NotesView;
use crate::surfaces::surfaces;
use crate::{Database, today};

/// What the board tells its owner.
pub enum BoardEvent {
    /// Cards or columns changed, so project summaries are out of date.
    Changed,
    /// The user asked to rename this project.
    Rename,
    /// The user asked to delete this project.
    Delete,
}

/// Owns one project's loaded board and the commands that change it.
pub struct BoardView {
    project: ProjectId,
    name: SharedString,
    board: Board,
    /// The day due dates are compared against.
    today: Date,
    load_error: Option<SharedString>,
    /// Scroll position of the row of columns. The board owns it so the row can show a
    /// scrollbar while keeping GPUI's wheel-to-sideways scrolling.
    columns_scroll: ScrollHandle,
    /// Each column's card list scroll position.
    card_scrolls: HashMap<ColumnId, ScrollHandle>,
    /// Which tab shows below the header.
    tab: BoardTab,
    /// The project's notes, shown on the Notes tab.
    notes: Entity<NotesView>,
    /// Which cards the Board tab shows.
    filter: CardFilter,
    /// A card found by search: outlined and focused until the next press.
    located: Option<CardId>,
    /// Focus for the located card, so the keyboard lands on it (Enter opens it).
    located_focus: FocusHandle,
}

/// The board header's tabs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BoardTab {
    Board,
    Notes,
}

impl EventEmitter<BoardEvent> for BoardView {}

/// A board command's result: a failure is a message for the user.
type Outcome = Result<(), SharedString>;

/// What a menu item does when chosen.
type MenuCommand = Rc<dyn Fn(&mut Window, &mut App)>;

impl BoardView {
    pub fn new(project: ProjectId, name: SharedString, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            project,
            name,
            board: Board::default(),
            today: today(),
            load_error: None,
            columns_scroll: ScrollHandle::new(),
            card_scrolls: HashMap::new(),
            tab: BoardTab::Board,
            notes: cx.new(|cx| NotesView::new(Some(project), cx)),
            filter: CardFilter::default(),
            located: None,
            located_focus: cx.focus_handle(),
        };
        view.reload(cx);
        view
    }

    /// The project this board belongs to.
    pub fn project(&self) -> ProjectId {
        self.project
    }

    /// Shows the project's new name after a rename.
    pub(crate) fn set_name(&mut self, name: SharedString, cx: &mut Context<Self>) {
        self.name = name;
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.today = today();
        match cx.global::<Database>().board(self.project) {
            Ok(board) => {
                self.board = board;
                let ids: Vec<ColumnId> = self.board.columns.iter().map(|(c, _)| c.id).collect();
                self.card_scrolls.retain(|id, _| ids.contains(id));
                for id in ids {
                    self.card_scrolls.entry(id).or_default();
                }
                self.load_error = None;
            }
            Err(error) => {
                self.load_error = Some(format!("Couldn’t load the board: {error}").into())
            }
        }
        cx.notify();
    }

    /// Runs a store command, then reloads and tells the owner; failures come back
    /// as a message to show.
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        what: &str,
        command: impl FnOnce(&mut Database) -> kanban_store::StoreResult<()>,
    ) -> Outcome {
        let result = command(cx.global_mut::<Database>());
        self.located = None;
        self.reload(cx);
        cx.emit(BoardEvent::Changed);
        result.map_err(|error| format!("Couldn’t {what}: {error}").into())
    }

    pub(crate) fn add_card(
        &mut self,
        column: ColumnId,
        title: &str,
        description: &str,
        due: Option<Date>,
        labels: &[String],
        cx: &mut Context<Self>,
    ) -> Outcome {
        self.change(cx, "add the card", |store| {
            let card = store.add_card_with_details(column, title, description, due)?;
            store.set_card_labels(card, labels)
        })
    }

    pub(crate) fn save_card(
        &mut self,
        card: CardId,
        title: &str,
        description: &str,
        due: Option<Date>,
        labels: &[String],
        cx: &mut Context<Self>,
    ) -> Outcome {
        self.change(cx, "save the card", |store| {
            store.update_card(card, title, description, due)?;
            store.set_card_labels(card, labels)
        })
    }

    /// Every label on this board, sorted and without repeats (ignoring case), for
    /// the card dialog and the filter.
    pub(crate) fn labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = Vec::new();
        for card in self.board.columns.iter().flat_map(|(_, cards)| cards) {
            for label in &card.labels {
                if !labels.iter().any(|known| known.eq_ignore_ascii_case(label)) {
                    labels.push(label.clone());
                }
            }
        }
        labels.sort_by_key(|label| label.to_lowercase());
        labels
    }

    /// Shows a card found by search: switches to the Board tab, clears a filter
    /// that would hide it, scrolls it into view across and down, then outlines it
    /// and moves keyboard focus onto it, so Enter opens it.
    pub fn locate_card(&mut self, card: CardId, window: &mut Window, cx: &mut Context<Self>) {
        let Some((column, ix)) = self.locate(card) else {
            return;
        };
        self.tab = BoardTab::Board;
        let today = self.today;
        let Some(column_ix) = self.board.columns.iter().position(|(c, _)| c.id == column) else {
            return;
        };
        let stage = Stage::of(column_ix, self.board.columns.len());
        let cards = &self.board.columns[column_ix].1;
        if !self.filter.matches(&cards[ix], stage, today) {
            self.filter = CardFilter::default();
        }
        // The card's place among the cards the column shows.
        let shown_ix = cards[..ix]
            .iter()
            .filter(|card| self.filter.matches(card, stage, today))
            .count();
        self.columns_scroll.scroll_to_item(column_ix);
        if let Some(cards_scroll) = self.card_scrolls.get(&column) {
            cards_scroll.scroll_to_item(shown_ix);
        }
        self.located = Some(card);
        window.focus(&self.located_focus, cx);
        cx.notify();
    }
    /// Shows the Notes tab with `note` selected, e.g. from a search result.
    pub(crate) fn show_note(&mut self, note: NoteId, cx: &mut Context<Self>) {
        self.tab = BoardTab::Notes;
        self.notes.update(cx, |notes, cx| notes.reveal(note, cx));
        cx.notify();
    }

    pub(crate) fn delete_card(&mut self, card: CardId, cx: &mut Context<Self>) -> Outcome {
        self.change(cx, "delete the card", |store| store.delete_card(card))
    }

    /// Puts `card` where the card at `before` in `column` is now (`usize::MAX`
    /// appends). The store's index counts without the moved card, so a card moving
    /// down its own column lands one place earlier than `before`.
    fn move_card(
        &mut self,
        card: CardId,
        column: ColumnId,
        before: usize,
        cx: &mut Context<Self>,
    ) -> Outcome {
        let ix = store_index(self.locate(card), column, before);
        self.change(cx, "move the card", |store| {
            store.move_card(card, column, ix)
        })
    }

    /// The card's column and its index there.
    fn locate(&self, card: CardId) -> Option<(ColumnId, usize)> {
        self.board.columns.iter().find_map(|(column, cards)| {
            cards
                .iter()
                .position(|candidate| candidate.id == card)
                .map(|ix| (column.id, ix))
        })
    }

    fn add_column(&mut self, name: &str, cx: &mut Context<Self>) -> Outcome {
        let project = self.project;
        self.change(cx, "add the column", |store| {
            store.add_column(project, name).map(|_| ())
        })
    }

    fn rename_column(&mut self, column: ColumnId, name: &str, cx: &mut Context<Self>) -> Outcome {
        self.change(cx, "rename the column", |store| {
            store.rename_column(column, name)
        })
    }

    fn move_column(&mut self, column: ColumnId, ix: usize, cx: &mut Context<Self>) -> Outcome {
        self.change(cx, "move the column", |store| store.move_column(column, ix))
    }

    fn delete_column(&mut self, column: ColumnId, cx: &mut Context<Self>) -> Outcome {
        self.change(cx, "delete the column", |store| store.delete_column(column))
    }

    /// "8 cards · 38% done": the board's size and progress, beside its name.
    fn progress_line(&self) -> String {
        let total: usize = self
            .board
            .columns
            .iter()
            .map(|(_, cards)| cards.len())
            .sum();
        if total == 0 {
            return "No cards yet".to_owned();
        }
        let done = match self.board.columns.as_slice() {
            [_, .., (_, last)] => last.len(),
            _ => 0,
        };
        let cards = if total == 1 { "card" } else { "cards" };
        format!(
            "{total} {cards} · {:.0}% done",
            done as f32 * 100. / total as f32
        )
    }

    /// The board's toolbar: which project this is and how far along it is, then
    /// the board-wide commands at the trailing edge.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filter_button = self.render_filter_button(cx);
        let clear_filters = self.filter.is_active().then(|| {
            Button::new("clear-filters")
                .ghost()
                .small()
                .cursor_pointer()
                .label("Clear filters")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.filter = CardFilter::default();
                    cx.notify();
                }))
        });
        let theme = cx.theme();
        let board = cx.entity().downgrade();
        let emit = move |event: fn() -> BoardEvent| {
            let board = board.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                board.update(cx, |_, cx| cx.emit(event())).ok();
            }
        };

        h_flex()
            .flex_shrink_0()
            .gap_3()
            .px_6()
            .pt_3()
            .pb_2()
            .child(Icon::new(LucideIcon::FolderKanban).text_color(theme.muted_foreground))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(self.progress_line()),
            )
            .when(self.tab == BoardTab::Board, |header| {
                header.children(clear_filters).child(filter_button).child(
                    Button::new("add-column")
                        .small()
                        .cursor_pointer()
                        .icon(IconName::Plus)
                        .label("Add column…")
                        .on_click(cx.listener(|_, _, window, cx| {
                            let board = cx.entity().downgrade();
                            dialogs::ask_for_name(
                                NameDialog {
                                    heading: "New column".into(),
                                    ok_text: "Add",
                                    placeholder: "Column name",
                                    initial: None,
                                },
                                Rc::new(move |name, window, cx| {
                                    run(&board, window, cx, |board, cx| board.add_column(name, cx));
                                }),
                                window,
                                cx,
                            );
                        })),
                )
            })
            .child(
                Button::new("project-menu")
                    .ghost()
                    .small()
                    .cursor_pointer()
                    .icon(IconName::Ellipsis)
                    .accessibility_label(format!("{} project actions", self.name))
                    .tooltip("Project actions")
                    .dropdown_menu(move |menu, _, _| {
                        menu.item(
                            PopupMenuItem::new("Rename project…")
                                .on_click(emit(|| BoardEvent::Rename)),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new("Delete project…")
                                .danger()
                                .on_click(emit(|| BoardEvent::Delete)),
                        )
                    }),
            )
    }

    fn render_column(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let (column, cards) = &self.board.columns[ix];
        let stage = Stage::of(ix, self.board.columns.len());
        let board = cx.entity().downgrade();
        let places = self.places();
        let today = self.today;
        let card_scroll = self
            .card_scrolls
            .get(&column.id)
            .cloned()
            .unwrap_or_default();
        // GPUI gives a wheel event to every scroll area under the pointer. A column
        // whose cards overflow keeps the wheel for itself; one that fits lets it
        // through, so the board scrolls sideways instead.
        let stop_when_scrollable = {
            let card_scroll = card_scroll.clone();
            move |_: &ScrollEvent, _: &mut Window, cx: &mut App| {
                if card_scroll.max_offset().y > px(0.) {
                    cx.stop_propagation();
                }
            }
        };
        let theme = cx.theme();
        let quiet_text = theme.muted_foreground;

        let add_card = {
            let (board, column) = (board.clone(), column.clone());
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                card_editor::open(board.clone(), CardDialog::Add(column.clone()), window, cx);
            }
        };
        let drop_at_end = {
            let (board, column) = (board.clone(), column.id);
            move |dragged: &DraggedCard, window: &mut Window, cx: &mut App| {
                run(&board, window, cx, |board, cx| {
                    board.move_card(dragged.id, column, usize::MAX, cx)
                });
            }
        };

        // Hidden cards keep their place: each tile's index is its position in the
        // whole column, so moves still land where the user expects.
        let tiles: Vec<AnyElement> = cards
            .iter()
            .enumerate()
            .filter(|(_, card)| self.filter.matches(card, stage, today))
            .map(|(card_ix, card)| {
                let place = CardPlace {
                    column: column.id,
                    ix: card_ix,
                    count: cards.len(),
                };
                let tile = Tile {
                    stage,
                    today,
                    located: (self.located == Some(card.id)).then_some(&self.located_focus),
                    places: &places,
                    board: &board,
                };
                card_tile(card, place, &tile, cx)
            })
            .collect();

        // The whole column accepts a dropped card (appending it); dropping on a card
        // inserts above that card instead.
        v_flex()
            .id(SharedString::from(format!("column-{}", column.id.0)))
            // Registered for UI tests, which measure the column; adds no layout.
            .test_support()
            .w_72()
            .flex_shrink_0()
            .min_h_0()
            .max_h_full()
            .bg(surfaces(cx).panel)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .drag_over::<DraggedCard>(|style, _, _, cx| style.bg(cx.theme().tokens.drop_target))
            .on_drop(drop_at_end)
            .child(self.render_column_header(column, cards.len(), tiles.len(), ix, stage, cx))
            .child(
                v_flex()
                    .id(SharedString::from(format!("column-cards-{}", column.id.0)))
                    // Its own height until the column reaches the board's, then it
                    // shrinks and scrolls.
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&card_scroll)
                    .on_scroll(stop_when_scrollable)
                    .px_2()
                    .gap_2()
                    .when(tiles.is_empty(), |list| {
                        list.child(
                            div()
                                .px_1()
                                .py_2()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(if cards.is_empty() {
                                    "No cards"
                                } else {
                                    "No matching cards"
                                }),
                        )
                    })
                    .children(tiles)
                    // Directly under the last card, where the new card will appear.
                    // Button centres its own label and icon, so the content is one
                    // full-width row that sets its own leading alignment, matching
                    // the cards' leading edge.
                    .child(
                        Button::new(SharedString::from(format!("add-card-{}", column.id.0)))
                            .ghost()
                            .small()
                            .cursor_pointer()
                            .w_full()
                            .flex_shrink_0()
                            .mb_2()
                            .accessibility_label(format!("Add card to {}…", column.name))
                            .on_click(add_card)
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .text_color(quiet_text)
                                    .child(Icon::new(IconName::Plus).small())
                                    .child("Add card…"),
                            ),
                    )
                    // Last, after the cards: `scroll_to_item` counts children, so the
                    // scrollbar must not come first.
                    .vertical_scrollbar(&card_scroll),
            )
            .into_any_element()
    }

    /// The Filter button: its menu chooses a due date and labels to show. While a
    /// filter is on, the button stays selected and counts the choices, so the
    /// board never hides cards without saying so.
    fn render_filter_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let board = cx.entity().downgrade();
        let labels = self.labels();
        let filter = self.filter.clone();
        let text = match filter.count() {
            0 => "Filter".to_owned(),
            n => format!("Filter · {n}"),
        };

        Button::new("board-filter")
            .small()
            .cursor_pointer()
            .icon(Icon::new(LucideIcon::ListFilter))
            .label(text)
            .selected(filter.is_active())
            .accessibility_label(match filter.count() {
                0 => "Filter cards".to_owned(),
                n => format!("Filter cards, {n} on"),
            })
            .dropdown_menu(move |menu, _, _| {
                let change = |edit: Rc<dyn Fn(&mut CardFilter)>| {
                    let board = board.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        board
                            .update(cx, |board, cx| {
                                edit(&mut board.filter);
                                cx.notify();
                            })
                            .ok();
                    }
                };
                let mut menu = menu
                    .label("Due")
                    .item(
                        PopupMenuItem::new("Overdue")
                            .checked(filter.due == Some(DueFilter::Overdue))
                            .on_click(change(Rc::new(|f| f.toggle_due(DueFilter::Overdue)))),
                    )
                    .item(
                        PopupMenuItem::new("Due this week")
                            .checked(filter.due == Some(DueFilter::ThisWeek))
                            .on_click(change(Rc::new(|f| f.toggle_due(DueFilter::ThisWeek)))),
                    )
                    .separator()
                    .label("Labels");
                if labels.is_empty() {
                    menu = menu.item(PopupMenuItem::new("No labels yet").disabled(true));
                }
                for label in &labels {
                    let name = label.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(filter.has_label(label))
                            .on_click(change(Rc::new(move |f| f.toggle_label(&name)))),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// The column's stage icon, name and card count, with its "⋯" menu: rename,
    /// reorder, delete.
    fn render_column_header(
        &self,
        column: &Column,
        card_count: usize,
        shown: usize,
        ix: usize,
        stage: Stage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // While a filter hides cards, the pill says how many of how many show.
        let count = if shown == card_count {
            card_count.to_string()
        } else {
            format!("{shown}/{card_count}")
        };
        let board = cx.entity().downgrade();
        let column_count = self.board.columns.len();
        let column = column.clone();
        let menu_column = column.clone();
        let theme = cx.theme();

        h_flex()
            .gap_2()
            .pl_3()
            .pr_1()
            .py_2()
            .text_sm()
            .child(Icon::new(stage.icon()).small().text_color(stage.color(cx)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(column.name.clone()),
            )
            .child(
                // The count is a quiet pill, so it reads as a figure about the column
                // rather than part of its name.
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .rounded_full()
                    .bg(theme.muted)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(count),
            )
            .child(div().flex_1())
            .child(
                Button::new(SharedString::from(format!("column-menu-{}", column.id.0)))
                    .ghost()
                    .xsmall()
                    .cursor_pointer()
                    .icon(IconName::Ellipsis)
                    .accessibility_label(format!("{} column actions", column.name))
                    .tooltip("Column actions")
                    .dropdown_menu(move |menu, _, _| {
                        column_menu(menu, &board, &menu_column, card_count, ix, column_count)
                    }),
            )
    }

    fn render_columns(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut columns = Vec::with_capacity(self.board.columns.len());
        for ix in 0..self.board.columns.len() {
            columns.push(self.render_column(ix, cx));
        }
        // Each column is as tall as its cards, up to the board's height, then scrolls
        // its own cards; the row scrolls sideways when the columns are wider than the
        // window.
        h_flex()
            .id("board-columns")
            .flex_1()
            .min_h_0()
            .items_start()
            .overflow_x_scroll()
            .track_scroll(&self.columns_scroll)
            .gap_3()
            .px_6()
            .py_4()
            .children(columns)
            // Last, after the columns, so column `ix` is child `ix` for
            // `scroll_to_item`.
            .horizontal_scrollbar(&self.columns_scroll)
    }

    /// Every column's id and name, for "Move to …" menu items.
    fn places(&self) -> Rc<[(ColumnId, SharedString)]> {
        self.board
            .columns
            .iter()
            .map(|(column, _)| (column.id, SharedString::from(column.name.clone())))
            .collect()
    }
}

impl Render for BoardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.tab;
        v_flex()
            .size_full()
            // The next press anywhere on the board ends a search's outline.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.located.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(self.render_header(cx))
            .child(
                // The tabs sit on the header's lower edge, aligned with its text.
                div()
                    .flex_shrink_0()
                    .px_6()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        TabBar::new("board-tabs")
                            .underline()
                            .selected_index(match tab {
                                BoardTab::Board => 0,
                                BoardTab::Notes => 1,
                            })
                            .child("Board")
                            .child("Notes")
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.tab = if *ix == 1 {
                                    BoardTab::Notes
                                } else {
                                    BoardTab::Board
                                };
                                cx.notify();
                            })),
                    ),
            )
            .when(tab == BoardTab::Notes, |view| {
                view.child(div().flex_1().min_h_0().child(self.notes.clone()))
            })
            .when(tab == BoardTab::Board, |view| {
                view.map(|view| match self.load_error.clone() {
                    Some(error) => view.child(
                        div()
                            .px_6()
                            .pt_4()
                            .text_color(cx.theme().danger)
                            .child(error),
                    ),
                    None => view.child(self.render_columns(cx)),
                })
            })
    }
}

/// Runs a board command from a callback, showing a failure as a notification.
fn run(
    board: &WeakEntity<BoardView>,
    window: &mut Window,
    cx: &mut App,
    command: impl FnOnce(&mut BoardView, &mut Context<BoardView>) -> Outcome,
) {
    if let Ok(Err(message)) = board.update(cx, command) {
        window.push_notification(message, cx);
    }
}

/// Where a column sits in the flow of work, from its position: the first column
/// is to do, the last is done, anything between is in progress. The same rule the
/// store uses for project summaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    ToDo,
    InProgress,
    Done,
}

impl Stage {
    fn of(ix: usize, column_count: usize) -> Self {
        if ix == 0 {
            Self::ToDo
        } else if ix + 1 == column_count {
            Self::Done
        } else {
            Self::InProgress
        }
    }

    /// Each stage has its own shape, so the stage reads without colour.
    fn icon(self) -> LucideIcon {
        match self {
            Self::ToDo => LucideIcon::Circle,
            Self::InProgress => LucideIcon::CircleDot,
            Self::Done => LucideIcon::CircleCheck,
        }
    }

    fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Done => cx.theme().success,
            Self::ToDo | Self::InProgress => cx.theme().muted_foreground,
        }
    }
}

/// How pressing a card's due date is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    /// Past due on an unfinished card.
    Overdue,
    /// Due today or tomorrow on an unfinished card.
    Soon,
    /// Due later, or the card is done.
    Later,
}

impl Due {
    fn of(due: Date, today: Date, stage: Stage) -> Self {
        if stage == Stage::Done {
            return Self::Later;
        }
        match today.until(due).map(|span| span.get_days()) {
            Ok(days) if days < 0 => Self::Overdue,
            Ok(0 | 1) => Self::Soon,
            _ => Self::Later,
        }
    }
}

/// Which cards the Board tab shows: those with any of the chosen labels (all
/// cards when none is chosen), narrowed by due date when one is chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CardFilter {
    /// Chosen labels, lowercased.
    labels: Vec<String>,
    due: Option<DueFilter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DueFilter {
    Overdue,
    /// Due today or within the next six days, like the Overview's figure.
    ThisWeek,
}

impl CardFilter {
    fn is_active(&self) -> bool {
        !self.labels.is_empty() || self.due.is_some()
    }

    /// How many choices are made, for the Filter button.
    fn count(&self) -> usize {
        self.labels.len() + usize::from(self.due.is_some())
    }

    fn has_label(&self, label: &str) -> bool {
        self.labels.contains(&label.to_lowercase())
    }

    fn toggle_label(&mut self, label: &str) {
        let label = label.to_lowercase();
        match self.labels.iter().position(|chosen| *chosen == label) {
            Some(ix) => {
                self.labels.remove(ix);
            }
            None => self.labels.push(label),
        }
    }

    /// Choosing the due filter already chosen turns it off.
    fn toggle_due(&mut self, due: DueFilter) {
        self.due = if self.due == Some(due) {
            None
        } else {
            Some(due)
        };
    }

    fn matches(&self, card: &Card, stage: Stage, today: Date) -> bool {
        let labels_match = self.labels.is_empty()
            || card
                .labels
                .iter()
                .any(|label| self.labels.contains(&label.to_lowercase()));
        let due_matches = match self.due {
            None => true,
            Some(DueFilter::Overdue) => card
                .due
                .is_some_and(|due| Due::of(due, today, stage) == Due::Overdue),
            Some(DueFilter::ThisWeek) => {
                stage != Stage::Done
                    && card.due.is_some_and(|due| {
                        matches!(today.until(due).map(|span| span.get_days()), Ok(0..=6))
                    })
            }
        };
        labels_match && due_matches
    }
}

/// The value carried while a card is dragged; it also draws the drag preview, a
/// copy of the card as it looks on the board.
#[derive(Clone)]
struct DraggedCard {
    id: CardId,
    card: Card,
    stage: Stage,
    today: Date,
}

impl Render for DraggedCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // The preview is drawn above the whole window, outside the shell, so it
        // inherits no text colour and must set its own. It is the one card with a
        // shadow: it sits above the board while it moves.
        div()
            .w_64()
            .p_3()
            .bg(surfaces(cx).raised)
            .text_color(theme.foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .shadow_lg()
            .child(card_content(&self.card, self.stage, self.today, cx))
    }
}

/// What a card shows: its title, then a row of details: the due date, and a
/// marker when it has a description. The row is left out when there is neither.
fn card_content(card: &Card, stage: Stage, today: Date, cx: &App) -> Div {
    let theme = cx.theme();
    let has_description = !card.description.trim().is_empty();

    v_flex()
        .w_full()
        .gap_2()
        .items_start()
        .when(!card.labels.is_empty(), |content| {
            content.child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .children(card.labels.iter().map(|label| label_chip(label, cx))),
            )
        })
        .child(
            div()
                .w_full()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(card.title.clone()),
        )
        .when(card.due.is_some() || has_description, |content| {
            content.child(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .when_some(card.due, |row, due| {
                        let when = relative_day(due, today);
                        let (icon, text, color) = match Due::of(due, today, stage) {
                            Due::Overdue => (
                                LucideIcon::TriangleAlert,
                                format!("Overdue · {when}"),
                                theme.danger,
                            ),
                            Due::Soon => (
                                LucideIcon::CalendarClock,
                                format!("Due {when}"),
                                theme.warning,
                            ),
                            Due::Later => (
                                LucideIcon::Calendar,
                                format!("Due {when}"),
                                theme.muted_foreground,
                            ),
                        };
                        row.child(
                            h_flex()
                                .gap_1()
                                .text_color(color)
                                .child(Icon::new(icon).xsmall())
                                .child(text),
                        )
                    })
                    .when(has_description, |row| {
                        row.child(Icon::new(LucideIcon::TextAlignStart).xsmall())
                    }),
            )
        })
}

/// A label on a card: neutral, so the words carry it, never a colour.
fn label_chip(label: &str, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .px_1p5()
        .rounded(theme.radius)
        .bg(theme.muted)
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(label.to_owned())
}

/// The card as a screen reader announces it: the title, then its labels and what
/// the details row shows.
fn card_label(card: &Card, stage: Stage, today: Date) -> String {
    let mut label = card.title.clone();
    if !card.labels.is_empty() {
        label.push_str(&format!(", labels {}", card.labels.join(", ")));
    }
    if let Some(due) = card.due {
        let when = relative_day(due, today);
        match Due::of(due, today, stage) {
            Due::Overdue => label.push_str(&format!(", overdue, was due {when}")),
            Due::Soon | Due::Later => label.push_str(&format!(", due {when}")),
        }
    }
    if !card.description.trim().is_empty() {
        label.push_str(", has a description");
    }
    label
}

/// What every card in a column shares when it is drawn.
#[derive(Clone, Copy)]
struct Tile<'a> {
    stage: Stage,
    today: Date,
    /// Set on the card a search located: its outline and focus.
    located: Option<&'a FocusHandle>,
    /// Every column, for "Move to …" menu items.
    places: &'a Rc<[(ColumnId, SharedString)]>,
    board: &'a WeakEntity<BoardView>,
}

/// Where a card sits, for its menu's move commands.
#[derive(Clone, Copy)]
struct CardPlace {
    column: ColumnId,
    ix: usize,
    count: usize,
}

/// A card on the board. Clicking it opens the editor; dragging it moves it; its
/// menu offers the same by keyboard.
fn card_tile(card: &Card, place: CardPlace, tile: &Tile<'_>, cx: &App) -> AnyElement {
    let Tile {
        stage,
        today,
        located,
        places,
        board,
    } = *tile;
    let theme = cx.theme();
    let dragged = DraggedCard {
        id: card.id,
        card: card.clone(),
        stage,
        today,
    };

    let open = {
        let (board, card) = (board.clone(), card.clone());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            card_editor::open(board.clone(), CardDialog::Edit(card.clone()), window, cx);
        }
    };
    let drop_above = {
        let board = board.clone();
        move |dragged: &DraggedCard, window: &mut Window, cx: &mut App| {
            // Handled here, so the column underneath doesn't also append it.
            cx.stop_propagation();
            run(&board, window, cx, |board, cx| {
                board.move_card(dragged.id, place.column, place.ix, cx)
            });
        }
    };
    let menu = {
        let (board, card, places) = (board.clone(), card.clone(), places.clone());
        move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            card_menu(menu, &board, &card, place, &places)
        }
    };

    // Cards share the column's corner centre: the column is `radius_lg` and the
    // cards sit one spacing step inside it, so they take the next tier down.
    let button = Button::new(SharedString::from(format!("card-{}", card.id.0)))
        .outline()
        .accessibility_label(card_label(card, stage, today))
        .w_full()
        .h_auto()
        .p_3()
        .bg(surfaces(cx).raised)
        .rounded(theme.radius)
        .cursor_pointer()
        // A card found by search wears a strong outline and holds keyboard focus.
        .when_some(located, |button, focus| {
            button
                .track_focus(focus)
                .border_2()
                .border_color(theme.primary)
        })
        .on_click(open)
        .child(card_content(card, stage, today, cx));

    // The wrapper carries the drag, the drop and the menu. While a card hovers over
    // this one, a line along the top shows where it will land.
    div()
        .id(SharedString::from(format!("card-slot-{}", card.id.0)))
        .w_full()
        .border_t_2()
        .border_color(transparent_black())
        .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
        .drag_over::<DraggedCard>(|style, _, _, cx| style.border_color(cx.theme().primary))
        .on_drop(drop_above)
        .child(button)
        .context_menu(menu)
        .into_any_element()
}

/// The card's menu: edit, move to another column, move up or down, delete.
fn card_menu(
    menu: PopupMenu,
    board: &WeakEntity<BoardView>,
    card: &Card,
    place: CardPlace,
    places: &[(ColumnId, SharedString)],
) -> PopupMenu {
    let action = |label: SharedString, command: MenuCommand| {
        PopupMenuItem::new(label).on_click(move |_, window, cx| command(window, cx))
    };
    let mover = |column: ColumnId, before: usize| -> MenuCommand {
        let (board, id) = (board.clone(), card.id);
        Rc::new(move |window, cx| {
            run(&board, window, cx, |board, cx| {
                board.move_card(id, column, before, cx)
            })
        })
    };

    let edit = {
        let (board, card) = (board.clone(), card.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            card_editor::open(board.clone(), CardDialog::Edit(card.clone()), window, cx);
        })
    };
    let delete = {
        let (board, id, title) = (board.clone(), card.id, card.title.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            card_editor::confirm_delete(board.clone(), id, title.clone(), window, cx);
        })
    };

    let mut menu = menu.item(action("Edit card…".into(), edit)).separator();
    for (column, name) in places.iter().filter(|(column, _)| *column != place.column) {
        menu = menu.item(action(
            format!("Move to {name}").into(),
            mover(*column, usize::MAX),
        ));
    }
    menu.separator()
        .item(
            action(
                "Move up".into(),
                mover(place.column, place.ix.saturating_sub(1)),
            )
            .disabled(place.ix == 0),
        )
        .item(
            action("Move down".into(), mover(place.column, place.ix + 2))
                .disabled(place.ix + 1 >= place.count),
        )
        .separator()
        .item(action("Delete card…".into(), delete).danger())
}

/// A column's "⋯" menu: rename, move left or right, delete. The last column can't
/// be deleted, so a board always has somewhere to put a card.
fn column_menu(
    menu: PopupMenu,
    board: &WeakEntity<BoardView>,
    column: &Column,
    card_count: usize,
    ix: usize,
    column_count: usize,
) -> PopupMenu {
    let id = column.id;
    let mover = |to: usize| {
        let board = board.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            run(&board, window, cx, |board, cx| {
                board.move_column(id, to, cx)
            });
        }
    };
    let rename = {
        let (board, name) = (board.clone(), column.name.clone());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let board = board.clone();
            dialogs::ask_for_name(
                NameDialog {
                    heading: "Rename column".into(),
                    ok_text: "Rename",
                    placeholder: "Column name",
                    initial: Some(name.clone()),
                },
                Rc::new(move |name, window, cx| {
                    run(&board, window, cx, |board, cx| {
                        board.rename_column(id, name, cx)
                    });
                }),
                window,
                cx,
            );
        }
    };
    let delete = {
        let (board, name) = (board.clone(), column.name.clone());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let board = board.clone();
            dialogs::confirm_delete(
                format!("Delete the “{name}” column?").into(),
                dialogs::deletion_consequence(card_count),
                Rc::new(move |window, cx| {
                    run(&board, window, cx, |board, cx| board.delete_column(id, cx));
                }),
                window,
                cx,
            );
        }
    };

    menu.item(PopupMenuItem::new("Rename column…").on_click(rename))
        .separator()
        .item(
            PopupMenuItem::new("Move left")
                .disabled(ix == 0)
                .on_click(mover(ix.saturating_sub(1))),
        )
        .item(
            PopupMenuItem::new("Move right")
                .disabled(ix + 1 >= column_count)
                .on_click(mover(ix + 1)),
        )
        .separator()
        .item(
            PopupMenuItem::new("Delete column…")
                .danger()
                .disabled(column_count <= 1)
                .on_click(delete),
        )
}

/// The store's target index for a card dropped above position `before` of
/// `column`, given where the card is now. The store counts without the moved
/// card, so moving down its own column lands one place earlier.
fn store_index(from: Option<(ColumnId, usize)>, column: ColumnId, before: usize) -> usize {
    match from {
        Some((from, from_ix)) if from == column && from_ix < before => before - 1,
        _ => before,
    }
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: the glob would bring in `gpui_kit::test`, which shadows `#[test]`.
    use super::{CardFilter, Due, DueFilter, Stage, store_index};
    use jiff::civil::{Date, date};
    use kanban_store::ColumnId;
    use kanban_store::{Card, Store};

    const TODO: ColumnId = ColumnId(1);
    const DOING: ColumnId = ColumnId(2);
    const TODAY: Date = date(2026, 12, 15);

    #[test]
    fn moving_up_its_own_column_keeps_the_target() {
        assert_eq!(store_index(Some((TODO, 3)), TODO, 1), 1);
    }

    #[test]
    fn moving_down_its_own_column_allows_for_its_old_place() {
        // Card at 0 dropped above the card at 2 ends up at 1.
        assert_eq!(store_index(Some((TODO, 0)), TODO, 2), 1);
    }

    #[test]
    fn moving_to_another_column_uses_the_target_as_is() {
        assert_eq!(store_index(Some((TODO, 0)), DOING, 2), 2);
        assert_eq!(store_index(Some((TODO, 0)), DOING, usize::MAX), usize::MAX);
    }

    #[test]
    fn stages_follow_column_position() {
        assert_eq!(Stage::of(0, 3), Stage::ToDo);
        assert_eq!(Stage::of(1, 3), Stage::InProgress);
        assert_eq!(Stage::of(2, 3), Stage::Done);
        // A single column is where work starts, not where it finishes.
        assert_eq!(Stage::of(0, 1), Stage::ToDo);
    }

    #[test]
    fn due_dates_are_overdue_soon_or_later() {
        assert_eq!(
            Due::of(date(2026, 12, 14), TODAY, Stage::ToDo),
            Due::Overdue
        );
        assert_eq!(Due::of(TODAY, TODAY, Stage::InProgress), Due::Soon);
        assert_eq!(Due::of(date(2026, 12, 16), TODAY, Stage::ToDo), Due::Soon);
        assert_eq!(Due::of(date(2026, 12, 20), TODAY, Stage::ToDo), Due::Later);
    }

    #[test]
    fn finished_cards_are_never_pressing() {
        assert_eq!(Due::of(date(2026, 12, 1), TODAY, Stage::Done), Due::Later);
        assert_eq!(Due::of(TODAY, TODAY, Stage::Done), Due::Later);
    }

    /// A board's only card, given its labels and due date, read back from a store.
    fn card(labels: &[&str], due: Option<Date>) -> Card {
        let mut store = Store::open_in_memory().expect("store");
        let project = store.create_project("Test").expect("project").id;
        let column = store.board(project).expect("board").columns[0].0.id;
        let card = store
            .add_card_with_details(column, "Card", "", due)
            .expect("card");
        let names: Vec<String> = labels.iter().map(|label| (*label).to_owned()).collect();
        store.set_card_labels(card, &names).expect("labels");
        store.board(project).expect("board").columns[0].1[0].clone()
    }

    #[test]
    fn no_filter_shows_every_card() {
        let filter = CardFilter::default();
        assert!(!filter.is_active());
        assert!(filter.matches(&card(&[], None), Stage::ToDo, TODAY));
    }

    #[test]
    fn a_label_filter_shows_cards_with_any_chosen_label_ignoring_case() {
        let mut filter = CardFilter::default();
        filter.toggle_label("Bug");
        filter.toggle_label("design");
        assert!(filter.matches(&card(&["bug"], None), Stage::ToDo, TODAY));
        assert!(filter.matches(&card(&["Design", "Copy"], None), Stage::ToDo, TODAY));
        assert!(!filter.matches(&card(&["Copy"], None), Stage::ToDo, TODAY));
        assert!(!filter.matches(&card(&[], None), Stage::ToDo, TODAY));

        // Choosing a label again turns it off.
        filter.toggle_label("BUG");
        filter.toggle_label("Design");
        assert!(!filter.is_active());
    }

    #[test]
    fn the_overdue_filter_skips_finished_cards() {
        let mut filter = CardFilter::default();
        filter.toggle_due(DueFilter::Overdue);
        let late = card(&[], Some(date(2026, 12, 10)));
        assert!(filter.matches(&late, Stage::InProgress, TODAY));
        assert!(!filter.matches(&late, Stage::Done, TODAY));
        assert!(!filter.matches(&card(&[], Some(TODAY)), Stage::ToDo, TODAY));
        assert!(!filter.matches(&card(&[], None), Stage::ToDo, TODAY));
    }

    #[test]
    fn the_this_week_filter_covers_today_and_the_next_six_days() {
        let mut filter = CardFilter::default();
        filter.toggle_due(DueFilter::ThisWeek);
        assert!(filter.matches(&card(&[], Some(TODAY)), Stage::ToDo, TODAY));
        assert!(filter.matches(&card(&[], Some(date(2026, 12, 21))), Stage::ToDo, TODAY));
        assert!(!filter.matches(&card(&[], Some(date(2026, 12, 22))), Stage::ToDo, TODAY));
        assert!(!filter.matches(&card(&[], Some(date(2026, 12, 14))), Stage::ToDo, TODAY));
    }

    #[test]
    fn label_and_due_filters_both_apply() {
        let mut filter = CardFilter::default();
        filter.toggle_label("Bug");
        filter.toggle_due(DueFilter::Overdue);
        assert_eq!(filter.count(), 2);
        let late_bug = card(&["Bug"], Some(date(2026, 12, 10)));
        let late_other = card(&["Copy"], Some(date(2026, 12, 10)));
        assert!(filter.matches(&late_bug, Stage::ToDo, TODAY));
        assert!(!filter.matches(&late_other, Stage::ToDo, TODAY));
    }
}
