//! Sample projects and cards for judging screens with realistic content.
//!
//! Debug builds only: `cargo run -p rustic-kanban -- --demo` opens a separate demo
//! database, recreated on every launch, so real data is never touched.

use jiff::Timestamp;
use jiff::ToSpan as _;
use jiff::civil::Date;
use kanban_store::{ProjectId, Store, StoreResult};

/// A card to create: its title, its column (0 = To do, 1 = In progress, 2 = Done),
/// and when it's due relative to today.
type DemoCard = (&'static str, usize, Option<i64>);

const PROJECTS: [(&str, &[DemoCard]); 4] = [
    (
        "Website relaunch",
        &[
            ("Finalise homepage copy", 0, Some(2)),
            ("Accessibility audit", 0, Some(-3)),
            ("Set up redirects", 0, None),
            ("Build pricing page", 1, Some(1)),
            ("Migrate blog posts", 1, Some(-1)),
            ("Choose typeface", 2, None),
            ("Wireframes", 2, Some(-12)),
            ("Brand colours", 2, None),
        ],
    ),
    (
        "Mobile app v2",
        &[
            ("Offline mode", 0, Some(14)),
            ("Push notification settings", 0, Some(5)),
            ("Dark mode polish", 0, None),
            ("Login with passkeys", 1, Some(3)),
            ("Crash on rotate (Android)", 1, Some(0)),
            ("Release notes", 0, None),
        ],
    ),
    (
        "Q1 planning",
        &[
            ("Draft OKRs", 1, Some(6)),
            ("Budget review", 0, Some(9)),
            ("Team survey", 2, None),
            ("Hiring plan", 2, None),
            ("Retro on Q4", 2, None),
        ],
    ),
    ("Home renovation", &[]),
];

/// Labels for demo cards, by card title.
const LABELS: [(&str, &[&str]); 7] = [
    ("Accessibility audit", &["Design", "Urgent"]),
    ("Finalise homepage copy", &["Copy"]),
    ("Build pricing page", &["Frontend"]),
    ("Migrate blog posts", &["Backend", "Urgent"]),
    ("Crash on rotate (Android)", &["Bug", "Urgent"]),
    ("Login with passkeys", &["Backend"]),
    ("Dark mode polish", &["Design"]),
];

/// A note to create: the project it belongs to (by name, or None for a general
/// note), its title and its Markdown body.
type DemoNote = (Option<&'static str>, &'static str, &'static str);

const NOTES: [DemoNote; 3] = [
    (
        None,
        "Ideas",
        "# Ideas\n\nThings worth trying next quarter.\n\n- Weekly **review** of every board\n- A shared reading list\n- [ ] Try time-boxing Fridays\n- [x] Move notes out of email\n",
    ),
    (
        Some("Website relaunch"),
        "Launch checklist",
        "## Before launch\n\n- [x] Freeze content\n- [ ] Final accessibility pass\n- [ ] Set up redirects\n\n> Launch is blocked until the audit passes.\n\nSee the [style guide](https://example.com/style) for copy rules.\n",
    ),
    (
        Some("Website relaunch"),
        "Meeting notes: kickoff",
        "Agreed scope: homepage, pricing and blog. Analytics moves to phase two.\n",
    ),
];

/// Fills an empty store with [`PROJECTS`], dating cards relative to `today`.
pub fn seed(store: &mut Store, today: Date) -> StoreResult<()> {
    let mut created: Vec<(&str, ProjectId)> = Vec::new();
    for (name, cards) in PROJECTS {
        let project = store.create_project(name)?;
        created.push((name, project.id));
        let board = store.board(project.id)?;
        for &(title, column_ix, due_in_days) in cards {
            let column = board.columns[column_ix].0.id;
            let card = store.add_card(column, title)?;
            if let Some((_, labels)) = LABELS.iter().find(|(name, _)| *name == title) {
                let labels: Vec<String> = labels.iter().map(|label| (*label).to_owned()).collect();
                store.set_card_labels(card, &labels)?;
            }
            if let Some(days) = due_in_days {
                store.set_card_due(card, Some(today.checked_add(days.days())?))?;
            }
        }
    }
    for (project, title, body) in NOTES {
        let project = project.and_then(|name| {
            created
                .iter()
                .find(|(created, _)| *created == name)
                .map(|(_, id)| *id)
        });
        let note = store.create_note(project, title, Timestamp::now())?;
        store.update_note(note.id, title, body, Timestamp::now())?;
    }
    Ok(())
}
