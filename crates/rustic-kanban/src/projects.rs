//! The project list: it owns every project's summary, which feeds both the
//! sidebar and the Overview page (what needs attention, then each project's
//! progress).

use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, button::Button, h_flex,
    progress::Progress, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::civil::Date;
use kanban_store::{ProjectId, ProjectSummary};

use crate::dates::relative_day;
use crate::dialogs::{self, NameDialog};
use crate::surfaces::surfaces;
use crate::{Database, today};

/// Asks the owner to show another screen.
pub enum ProjectListEvent {
    Open {
        project: ProjectId,
        name: SharedString,
    },
}

/// Owns the loaded project summaries and the commands that change the project list.
pub struct ProjectList {
    summaries: Vec<ProjectSummary>,
    /// The day the summaries were counted for; relative due dates are worded from it.
    today: Date,
    load_error: Option<SharedString>,
}

/// Totals across every project, for the summary strip.
#[derive(Default)]
struct Totals {
    overdue: u32,
    due_this_week: u32,
    in_progress: u32,
}

impl EventEmitter<ProjectListEvent> for ProjectList {}

impl ProjectList {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut list = Self {
            summaries: Vec::new(),
            today: today(),
            load_error: None,
        };
        list.reload(cx);
        list
    }

    /// Re-reads the summaries after anything that changes a project or its cards.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.today = today();
        match cx.global::<Database>().project_summaries(self.today) {
            Ok(summaries) => {
                self.summaries = summaries;
                self.load_error = None;
            }
            Err(error) => self.load_error = Some(format!("Couldn’t load projects: {error}").into()),
        }
        cx.notify();
    }

    /// Every project, ordered by name.
    pub(crate) fn summaries(&self) -> &[ProjectSummary] {
        &self.summaries
    }

    fn totals(&self) -> Totals {
        self.summaries
            .iter()
            .fold(Totals::default(), |totals, summary| Totals {
                overdue: totals.overdue + summary.overdue,
                due_this_week: totals.due_this_week + summary.due_this_week,
                in_progress: totals.in_progress + summary.in_progress,
            })
    }

    /// Asks for a name, creates the project, then opens its board.
    pub(crate) fn open_new_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = cx.entity().downgrade();
        dialogs::ask_for_name(
            NameDialog {
                heading: "New project".into(),
                ok_text: "Create",
                placeholder: "Project name",
                initial: None,
            },
            Rc::new(move |name, window, cx| {
                let created = list
                    .update(cx, |list, cx| list.create_project(name, cx))
                    .unwrap_or(Ok(()));
                if let Err(message) = created {
                    window.push_notification(message, cx);
                }
            }),
            window,
            cx,
        );
    }

    fn create_project(&mut self, name: &str, cx: &mut Context<Self>) -> Result<(), SharedString> {
        let project = cx
            .global_mut::<Database>()
            .create_project(name)
            .map_err(|error| SharedString::from(format!("Couldn’t create “{name}”: {error}")))?;
        self.reload(cx);
        cx.emit(ProjectListEvent::Open {
            project: project.id,
            name: project.name.into(),
        });
        Ok(())
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Overview"),
            )
            .child(
                Button::new("new-project")
                    .cursor_pointer()
                    .icon(IconName::Plus)
                    .label("New project…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_new_project_dialog(window, cx);
                    })),
            )
    }

    /// What needs attention across every project. Overdue is the only figure that
    /// takes a status colour, and only when it is non-zero; its icon and label carry
    /// the meaning too, so colour is never the only cue.
    fn render_summary_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let totals = self.totals();
        h_flex()
            .items_stretch()
            .gap_4()
            .child(stat_tile(
                LucideIcon::TriangleAlert,
                "Overdue",
                totals.overdue,
                (totals.overdue > 0).then_some(cx.theme().danger),
                cx,
            ))
            .child(stat_tile(
                LucideIcon::CalendarClock,
                "Due this week",
                totals.due_this_week,
                None,
                cx,
            ))
            .child(stat_tile(
                LucideIcon::CircleDot,
                "In progress",
                totals.in_progress,
                None,
                cx,
            ))
    }

    fn render_projects(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.summaries.is_empty() {
            return v_flex()
                .py_16()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No projects yet"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Create a project to start its board."),
                )
                .into_any_element();
        }

        // Cards keep a comfortable width: one column when narrow, up to three when
        // wide. The sidebar takes part of the window, so measure the page itself.
        let width = window.viewport_size().width;
        let rem = window.rem_size();
        let columns = if width >= rem * 76. {
            3
        } else if width >= rem * 52. {
            2
        } else {
            1
        };

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Projects"))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.summaries.len().to_string()),
                    ),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(columns)
                    .gap_4()
                    .children(self.summaries.iter().map(|summary| {
                        let project = summary.project.id;
                        let name = SharedString::from(summary.project.name.clone());
                        let open = cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(ProjectListEvent::Open {
                                project,
                                name: name.clone(),
                            });
                        });
                        project_card(summary, self.today, open, cx)
                    })),
            )
            .into_any_element()
    }
}

impl Render for ProjectList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The page scrolls as one region; its padding sits inside the scroll owner so
        // the scrollbar stays against the window edge.
        v_flex()
            .id("overview")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .px_8()
                    .py_6()
                    .gap_6()
                    .child(self.render_header(cx))
                    .when_some(self.load_error.clone(), |page, error| {
                        page.child(div().text_color(cx.theme().danger).child(error))
                    })
                    .when(self.load_error.is_none(), |page| {
                        page.child(self.render_summary_strip(cx))
                            .child(self.render_projects(window, cx))
                    }),
            )
    }
}

/// One figure in the summary strip. `tone` colours the icon and number when the
/// figure needs attention.
fn stat_tile(
    icon: LucideIcon,
    label: &'static str,
    value: u32,
    tone: Option<Hsla>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .min_w_0()
        .px_4()
        .py_3()
        .gap_1()
        .bg(surfaces(cx).panel)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .child(
            h_flex()
                .gap_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(
                    Icon::new(icon)
                        .small()
                        .text_color(tone.unwrap_or(theme.muted_foreground)),
                )
                .child(label),
        )
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone.unwrap_or(theme.foreground))
                .child(value.to_string()),
        )
}

/// A project's progress at a glance: how much is done, where the rest sits, and the
/// most pressing date. The whole card is one button that opens the board, so it is
/// reachable with Tab and activated with Enter or Space as well as the mouse.
fn project_card(
    summary: &ProjectSummary,
    today: Date,
    on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let id = summary.project.id.0;
    let percent = summary.percent_done();
    let is_empty = summary.total() == 0;

    // Three bands: identity (name, with the headline figure at the trailing edge),
    // the progress bar, then supporting detail. Every band shares the card's inset,
    // so the icon, the bar and the counts start on one leading edge.
    let content = v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .child(
            h_flex()
                .gap_2()
                .min_w_0()
                .child(Icon::new(LucideIcon::FolderKanban).text_color(theme.muted_foreground))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(summary.project.name.clone()),
                )
                .when(!is_empty, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(format!("{percent:.0}% done")),
                    )
                }),
        )
        // An empty board has no progress to report, so a 0% bar would mislead. A dashed
        // line holds the bar's place instead, keeping every card the same height.
        .map(|content| {
            if is_empty {
                content.child(
                    div().h_2().flex().items_center().child(
                        div()
                            .w_full()
                            .border_t_1()
                            .border_dashed()
                            .border_color(theme.border),
                    ),
                )
            } else {
                content.child(
                    Progress::new(SharedString::from(format!("progress-{id}")))
                        .value(percent)
                        .accessibility_label(format!("{percent:.0}% done")),
                )
            }
        })
        .child(
            h_flex()
                .flex_wrap()
                .justify_between()
                .gap_x_4()
                .gap_y_1()
                .text_sm()
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(stage_counts(summary)),
                )
                .child(due_status(summary, today, cx)),
        );

    Button::new(SharedString::from(format!("project-{id}")))
        .outline()
        .accessibility_label(format!("Open {}", summary.project.name))
        .w_full()
        .min_w_0()
        .h_auto()
        .p_4()
        .bg(surfaces(cx).panel)
        .rounded(theme.radius_lg)
        .cursor_pointer()
        .on_click(on_open)
        .child(content)
}

/// "4 to do · 2 in progress · 6 done", or a prompt for an empty board.
fn stage_counts(summary: &ProjectSummary) -> String {
    if summary.total() == 0 {
        return "No cards yet".to_owned();
    }
    format!(
        "{} to do · {} in progress · {} done",
        summary.to_do, summary.in_progress, summary.done
    )
}

/// The project's most pressing date: overdue cards first, otherwise the next due date.
fn due_status(summary: &ProjectSummary, today: Date, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (icon, text, color) = if summary.overdue > 0 {
        (
            LucideIcon::TriangleAlert,
            format!("{} overdue", summary.overdue),
            theme.danger,
        )
    } else if let Some(next) = summary.next_due {
        (
            LucideIcon::CalendarClock,
            format!("Next due {}", relative_day(next, today)),
            theme.muted_foreground,
        )
    } else {
        (
            LucideIcon::CalendarCheck,
            "Nothing due".to_owned(),
            theme.muted_foreground,
        )
    };

    h_flex()
        .gap_2()
        .text_sm()
        .text_color(color)
        .child(Icon::new(icon).small())
        .child(text)
}
