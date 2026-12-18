//! Sample projects and cards for judging screens with realistic content.
//!
//! Debug builds only: `cargo run -p rustic-kanban -- --demo` opens a separate demo
//! database, recreated on every launch, so real data is never touched.

use jiff::ToSpan as _;
use jiff::civil::Date;
use kanban_store::{Store, StoreResult};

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

/// Fills an empty store with [`PROJECTS`], dating cards relative to `today`.
pub fn seed(store: &mut Store, today: Date) -> StoreResult<()> {
    for (name, cards) in PROJECTS {
        let project = store.create_project(name)?;
        let board = store.board(project.id)?;
        for &(title, column_ix, due_in_days) in cards {
            let column = board.columns[column_ix].0.id;
            let card = store.add_card(column, title)?;
            if let Some(days) = due_in_days {
                store.set_card_due(card, Some(today.checked_add(days.days())?))?;
            }
        }
    }
    Ok(())
}
