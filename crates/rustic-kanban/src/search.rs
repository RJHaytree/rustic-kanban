//! The universal search in the title bar: type to find projects, cards and notes,
//! then open one.
//!
//! Keyboard: Ctrl+K focuses the field; ↑ and ↓ move through the results; Enter
//! opens the highlighted one; Esc closes the results, then clears the field.

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kanban_store::{CardId, NoteId, ProjectId, SearchResults};

use crate::Database;

actions!(rustic_kanban, [FocusSearch]);

/// The shortcut that focuses the search field. GPUI's key bindings need the real
/// modifier: the "secondary-" spelling only works in test helpers.
#[cfg(target_os = "macos")]
pub const FOCUS_SEARCH_KEY: &str = "cmd-k";
#[cfg(not(target_os = "macos"))]
pub const FOCUS_SEARCH_KEY: &str = "ctrl-k";

/// The app's key bindings for search.
pub fn key_bindings() -> [KeyBinding; 1] {
    [KeyBinding::new(FOCUS_SEARCH_KEY, FocusSearch, None)]
}

/// The most results of each kind (projects, cards, notes) to list.
const PER_KIND: usize = 6;

/// What a chosen result opens: a card is shown on its board, not opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchTarget {
    Project {
        project: ProjectId,
        name: SharedString,
    },
    Card {
        project: ProjectId,
        name: SharedString,
        card: CardId,
    },
    /// A general note has no project.
    Note {
        project: Option<(ProjectId, SharedString)>,
        note: NoteId,
    },
}

/// What the search tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchEvent {
    /// Open what a result points at.
    Open(SearchTarget),
    /// The search was closed with Esc; the owner takes focus back.
    Dismiss,
}

/// The kinds of result, each listed under its own heading.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Projects,
    Cards,
    Notes,
}

impl Section {
    fn heading(self) -> &'static str {
        match self {
            Self::Projects => "Projects",
            Self::Cards => "Cards",
            Self::Notes => "Notes",
        }
    }
}

/// One row of results.
struct Hit {
    id: SharedString,
    section: Section,
    icon: LucideIcon,
    title: String,
    /// Where it lives: "Project", "Website relaunch · To do", "General note".
    detail: String,
    target: SearchTarget,
}

/// Owns the search field, the current results and which one is highlighted.
pub struct SearchBar {
    input: Entity<InputState>,
    query: String,
    hits: Vec<Hit>,
    highlighted: usize,
    open: bool,
    _input_events: Subscription,
}

impl EventEmitter<SearchEvent> for SearchBar {}

impl SearchBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search projects, cards and notes (Ctrl+K)")
        });
        let input_events = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.refresh(cx),
                InputEvent::PressEnter { .. } => this.choose(this.highlighted, window, cx),
                InputEvent::Focus => {
                    this.open = !this.query.is_empty();
                    cx.notify();
                }
                InputEvent::Blur => {}
            },
        );
        Self {
            input,
            query: String::new(),
            hits: Vec::new(),
            highlighted: 0,
            open: false,
            _input_events: input_events,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Searches for the field's text and shows what it finds.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.query = self.input.read(cx).value().trim().to_owned();
        let results = cx
            .global::<Database>()
            .search(&self.query, PER_KIND)
            .unwrap_or_default();
        self.hits = hits(results);
        self.highlighted = 0;
        self.open = !self.query.is_empty();
        cx.notify();
    }

    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.hits.is_empty() {
            return;
        }
        let last = self.hits.len() - 1;
        self.highlighted = self.highlighted.saturating_add_signed(step).min(last);
        cx.notify();
    }

    /// Opens a result: tells the owner, then clears the field and closes.
    fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.hits.get(ix) else {
            return;
        };
        let target = hit.target.clone();
        self.close(window, cx);
        cx.emit(SearchEvent::Open(target));
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.query.clear();
        self.hits.clear();
        self.open = false;
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "down" => self.move_highlight(1, cx),
            "up" => self.move_highlight(-1, cx),
            "escape" if self.open => {
                self.open = false;
                cx.notify();
            }
            "escape" => {
                self.close(window, cx);
                cx.emit(SearchEvent::Dismiss);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut section = None;
        for (ix, hit) in self.hits.iter().enumerate() {
            if section != Some(hit.section) {
                section = Some(hit.section);
                rows.push(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(hit.section.heading())
                        .into_any_element(),
                );
            }
            rows.push(
                Button::new(hit.id.clone())
                    .ghost()
                    .w_full()
                    .h_auto()
                    .px_2()
                    .py_1p5()
                    .cursor_pointer()
                    .selected(ix == self.highlighted)
                    .accessibility_label(format!("{}, {}", hit.title, hit.detail))
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(ix, window, cx)))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(
                                Icon::new(hit.icon)
                                    .small()
                                    .text_color(theme.muted_foreground),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(hit.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .max_w_40()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(hit.detail.clone()),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .px_2()
                    .py_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("No matches for “{}”", self.query))
                    .into_any_element(),
            );
        }

        // The panel shares the popover surface of menus and pickers, and closes on a
        // press anywhere else.
        v_flex()
            .id("search-results")
            .occlude()
            .mt_1()
            .w_96()
            .max_h_96()
            .p_1()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .shadow_lg()
            .overflow_y_scrollbar()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.open = false;
                cx.notify();
            }))
            .children(rows)
    }
}

impl Render for SearchBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .id("search")
            .w_96()
            .capture_key_down(cx.listener(Self::on_key))
            .child(
                Input::new(&self.input)
                    .id("search-field")
                    .small()
                    .prefix(Icon::new(LucideIcon::Search).small().text_color(muted))
                    .cleanable(true),
            )
            .when(self.open, |bar| {
                bar.child(
                    // Drawn above the screens below the title bar. The margin is a
                    // physical gap from the window edge, not product spacing.
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.))
                            .child(self.render_results(cx)),
                    )
                    .with_priority(1),
                )
            })
    }
}

/// The results as rows, grouped projects, then cards, then notes.
fn hits(results: SearchResults) -> Vec<Hit> {
    let projects = results.projects.into_iter().map(|project| Hit {
        id: format!("search-project-{}", project.id.0).into(),
        section: Section::Projects,
        icon: LucideIcon::FolderKanban,
        title: project.name.clone(),
        detail: "Project".to_owned(),
        target: SearchTarget::Project {
            project: project.id,
            name: project.name.into(),
        },
    });
    let cards = results.cards.into_iter().map(|hit| Hit {
        id: format!("search-card-{}", hit.card.0).into(),
        section: Section::Cards,
        icon: LucideIcon::SquareCheck,
        title: hit.title,
        detail: format!("{} · {}", hit.project.name, hit.column),
        target: SearchTarget::Card {
            project: hit.project.id,
            name: hit.project.name.into(),
            card: hit.card,
        },
    });
    let notes = results.notes.into_iter().map(|hit| Hit {
        id: format!("search-note-{}", hit.note.0).into(),
        section: Section::Notes,
        icon: LucideIcon::NotebookText,
        title: hit.title,
        detail: hit
            .project
            .as_ref()
            .map_or_else(|| "General note".to_owned(), |project| project.name.clone()),
        target: SearchTarget::Note {
            project: hit.project.map(|project| (project.id, project.name.into())),
            note: hit.note,
        },
    });
    projects.chain(cards).chain(notes).collect()
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: the glob would bring in `gpui_kit::test`, which shadows `#[test]`.
    use super::key_bindings;

    #[test]
    fn the_search_shortcut_parses() {
        // `KeyBinding::new` panics on a keystroke GPUI can't parse.
        assert_eq!(key_bindings().len(), 1);
    }
}
