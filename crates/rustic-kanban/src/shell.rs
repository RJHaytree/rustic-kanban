//! The window shell: an app-drawn title bar, then a persistent project sidebar
//! beside whichever screen is showing (the Overview or one project's board).

use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kanban_store::{ProjectId, ProjectSummary};

use crate::Database;
use crate::board::{BoardEvent, BoardView};
use crate::dialogs::{self, NameDialog};
use crate::notes::NotesView;
use crate::projects::{ProjectList, ProjectListEvent};
use crate::search::{FocusSearch, SearchBar, SearchEvent, SearchTarget};

/// The screen beside the sidebar.
enum Screen {
    Overview,
    Notes,
    Board {
        view: Entity<BoardView>,
        _events: Subscription,
    },
}

/// Owns the window's chrome and navigation: which screen shows, and the project
/// commands that change it (rename, delete). Screens own their own state and
/// ask to navigate through events.
pub struct AppShell {
    projects: Entity<ProjectList>,
    /// The general notes, kept for the session so the open note is remembered.
    notes: Entity<NotesView>,
    search: Entity<SearchBar>,
    /// The window's fallback focus. A shortcut travels from whatever has focus up
    /// to the root, so with nothing focused Ctrl+K would reach no one; the shell
    /// holds focus whenever nothing else does.
    focus: FocusHandle,
    screen: Screen,
    _open: Subscription,
    _search: Subscription,
}

impl AppShell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let projects = cx.new(ProjectList::new);
        let search = cx.new(|cx| SearchBar::new(window, cx));
        let search_events = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &SearchEvent, window, cx| {
                window.focus(&this.focus, cx);
                if let SearchEvent::Open(target) = event {
                    this.open_search_result(target.clone(), window, cx);
                }
            },
        );
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let open = cx.subscribe(&projects, |this, _, event: &ProjectListEvent, cx| {
            let ProjectListEvent::Open { project, name } = event;
            this.open_board(*project, name.clone(), cx);
        });
        Self {
            projects,
            notes: cx.new(|cx| NotesView::new(None, cx)),
            search,
            focus,
            screen: Screen::Overview,
            _open: open,
            _search: search_events,
        }
    }

    /// The project whose board is showing, if any.
    fn current_project(&self, cx: &App) -> Option<ProjectId> {
        match &self.screen {
            Screen::Overview | Screen::Notes => None,
            Screen::Board { view, .. } => Some(view.read(cx).project()),
        }
    }

    fn open_board(&mut self, project: ProjectId, name: SharedString, cx: &mut Context<Self>) {
        if self.current_project(cx) == Some(project) {
            return;
        }
        let view = cx.new(|cx| BoardView::new(project, name, cx));
        let events = cx.subscribe(&view, move |this, _, event: &BoardEvent, cx| match event {
            BoardEvent::Changed => this.refresh_projects(cx),
            BoardEvent::Rename => this.rename_project(project, cx),
            BoardEvent::Delete => this.delete_project(project, cx),
        });
        self.screen = Screen::Board {
            view,
            _events: events,
        };
        cx.notify();
    }

    /// Opens what a search found: a project's board, a card located on its board,
    /// or a note in its list.
    fn open_search_result(
        &mut self,
        target: SearchTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            SearchTarget::Project { project, name } => self.open_board(project, name, cx),
            SearchTarget::Card {
                project,
                name,
                card,
            } => {
                self.open_board(project, name, cx);
                if let Screen::Board { view, .. } = &self.screen {
                    view.update(cx, |board, cx| board.locate_card(card, window, cx));
                }
            }
            SearchTarget::Note {
                project: Some((project, name)),
                note,
            } => {
                self.open_board(project, name, cx);
                if let Screen::Board { view, .. } = &self.screen {
                    view.update(cx, |board, cx| board.show_note(note, cx));
                }
            }
            SearchTarget::Note {
                project: None,
                note,
            } => {
                self.show_notes(cx);
                self.notes.update(cx, |notes, cx| notes.reveal(note, cx));
            }
        }
    }

    fn show_notes(&mut self, cx: &mut Context<Self>) {
        self.screen = Screen::Notes;
        cx.notify();
    }

    fn show_overview(&mut self, cx: &mut Context<Self>) {
        self.screen = Screen::Overview;
        self.refresh_projects(cx);
    }

    /// Recounts every project's summary, for the sidebar and the Overview.
    fn refresh_projects(&mut self, cx: &mut Context<Self>) {
        self.projects.update(cx, |projects, cx| projects.reload(cx));
        cx.notify();
    }

    fn summary(&self, project: ProjectId, cx: &App) -> Option<ProjectSummary> {
        self.projects
            .read(cx)
            .summaries()
            .iter()
            .find(|summary| summary.project.id == project)
            .cloned()
    }

    /// Asks for a new name for the project.
    fn rename_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        let Some(summary) = self.summary(project, cx) else {
            return;
        };
        let shell = cx.entity().downgrade();
        let Some(window) = cx.active_window() else {
            return;
        };
        window
            .update(cx, |_, window, cx| {
                dialogs::ask_for_name(
                    NameDialog {
                        heading: "Rename project".into(),
                        ok_text: "Rename",
                        placeholder: "Project name",
                        initial: Some(summary.project.name.clone()),
                    },
                    Rc::new(move |name, window, cx| {
                        let renamed = shell
                            .update(cx, |shell, cx| shell.apply_rename(project, name, cx))
                            .unwrap_or(Ok(()));
                        if let Err(message) = renamed {
                            window.push_notification(message, cx);
                        }
                    }),
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn apply_rename(
        &mut self,
        project: ProjectId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        cx.global::<Database>()
            .rename_project(project, name)
            .map_err(|error| SharedString::from(format!("Couldn’t rename the project: {error}")))?;
        if let Screen::Board { view, .. } = &self.screen
            && view.read(cx).project() == project
        {
            let name = SharedString::from(name.to_owned());
            view.update(cx, |view, cx| view.set_name(name, cx));
        }
        self.refresh_projects(cx);
        Ok(())
    }

    /// Confirms, then deletes the project with its board.
    fn delete_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        let Some(summary) = self.summary(project, cx) else {
            return;
        };
        let shell = cx.entity().downgrade();
        let Some(window) = cx.active_window() else {
            return;
        };
        window
            .update(cx, |_, window, cx| {
                dialogs::confirm_delete(
                    format!("Delete “{}”?", summary.project.name).into(),
                    dialogs::deletion_consequence(summary.total() as usize),
                    Rc::new(move |window, cx| {
                        let deleted = shell
                            .update(cx, |shell, cx| shell.apply_delete(project, cx))
                            .unwrap_or(Ok(()));
                        if let Err(message) = deleted {
                            window.push_notification(message, cx);
                        }
                    }),
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn apply_delete(
        &mut self,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        cx.global::<Database>()
            .delete_project(project)
            .map_err(|error| SharedString::from(format!("Couldn’t delete the project: {error}")))?;
        if self.current_project(cx) == Some(project) {
            self.show_overview(cx);
        } else {
            self.refresh_projects(cx);
        }
        Ok(())
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // `TitleBar` keeps the drag region, double-click-to-maximize and the native
        // minimize / maximize / close buttons (with Windows Snap Layouts); the app
        // only supplies what sits in it.
        // Name, search, then an equal spacer, so the search sits centred between the
        // name and the window controls.
        TitleBar::new()
            .child(
                h_flex()
                    .flex_1()
                    .gap_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(LucideIcon::SquareKanban).small())
                    .child("Rustic Kanban"),
            )
            .child(self.search.clone())
            .child(div().flex_1())
    }

    /// Overview, then every project. The selected row shows which screen is open;
    /// a project with overdue cards says how many, in words as well as colour.
    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.current_project(cx);
        let shell = cx.entity().downgrade();

        let overview = SidebarMenuItem::new("Overview")
            .id("nav-overview")
            .icon(Icon::new(LucideIcon::LayoutDashboard))
            .active(matches!(self.screen, Screen::Overview))
            .on_click(cx.listener(|this, _, _, cx| this.show_overview(cx)));
        let notes = SidebarMenuItem::new("Notes")
            .id("nav-notes")
            .icon(Icon::new(LucideIcon::NotebookText))
            .active(matches!(self.screen, Screen::Notes))
            .on_click(cx.listener(|this, _, _, cx| this.show_notes(cx)));

        let projects: Vec<SidebarMenuItem> = self
            .projects
            .read(cx)
            .summaries()
            .iter()
            .map(|summary| {
                let project = summary.project.id;
                let name = SharedString::from(summary.project.name.clone());
                let overdue = summary.overdue;
                let label = if overdue > 0 {
                    format!("{name}, {overdue} overdue")
                } else {
                    name.to_string()
                };
                let open = cx.listener({
                    let name = name.clone();
                    move |this, _: &ClickEvent, _, cx| this.open_board(project, name.clone(), cx)
                });
                let menu_shell = shell.clone();
                SidebarMenuItem::new(name)
                    .id(SharedString::from(format!("nav-project-{}", project.0)))
                    .icon(Icon::new(LucideIcon::FolderKanban))
                    .accessibility_label(label)
                    .active(current == Some(project))
                    .on_click(open)
                    .when(overdue > 0, |item| {
                        item.suffix(move |_, cx| {
                            h_flex()
                                .gap_1()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(Icon::new(LucideIcon::TriangleAlert).xsmall())
                                .child(overdue.to_string())
                        })
                    })
                    .context_menu(move |menu, _, _| {
                        let (rename, delete) = (menu_shell.clone(), menu_shell.clone());
                        menu.item(PopupMenuItem::new("Rename project…").on_click(
                            move |_, _, cx| {
                                rename
                                    .update(cx, |shell, cx| shell.rename_project(project, cx))
                                    .ok();
                            },
                        ))
                        .separator()
                        .item(
                            PopupMenuItem::new("Delete project…").danger().on_click(
                                move |_, _, cx| {
                                    delete
                                        .update(cx, |shell, cx| shell.delete_project(project, cx))
                                        .ok();
                                },
                            ),
                        )
                    })
            })
            .collect();

        let new_project = {
            let projects = self.projects.downgrade();
            move |_: &mut Window, _: &mut App| {
                let projects = projects.clone();
                Button::new("sidebar-new-project")
                    .ghost()
                    .xsmall()
                    .cursor_pointer()
                    .icon(IconName::Plus)
                    .accessibility_label("New project…")
                    .tooltip("New project…")
                    .on_click(move |_, window, cx| {
                        projects
                            .update(cx, |projects, cx| {
                                projects.open_new_project_dialog(window, cx)
                            })
                            .ok();
                    })
            }
        };

        Sidebar::new("sidebar")
            .child(
                SidebarGroup::new("Workspace")
                    .child(SidebarMenu::new().child(overview).child(notes)),
            )
            .child(
                SidebarGroup::new("Projects")
                    .suffix(new_project)
                    .child(SidebarMenu::new().children(projects)),
            )
    }
}

impl Render for AppShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen: AnyView = match &self.screen {
            Screen::Overview => self.projects.clone().into(),
            Screen::Notes => self.notes.clone().into(),
            Screen::Board { view, .. } => view.clone().into(),
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            // A press that leaves nothing focused (empty space, a label) hands focus
            // back to the shell; it never takes focus from a control that took it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if window.focused(cx).is_none() {
                        window.focus(&this.focus, cx);
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.search
                    .update(cx, |search, cx| search.focus(window, cx));
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.render_sidebar(cx))
                    .child(div().flex_1().min_w_0().min_h_0().child(screen)),
            )
    }
}
