//! SQLite persistence for projects, their board columns, and cards.
//!
//! The store owns ordering: every column and card has a zero-based `position`
//! kept contiguous within its parent, so moves are expressed as "put this item
//! at index `ix` of that parent" and the store re-numbers the siblings.

use std::path::Path;

use jiff::Timestamp;
use jiff::ToSpan as _;
use jiff::civil::Date;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

/// Columns every new project's board starts with.
pub const DEFAULT_COLUMNS: [&str; 3] = ["To do", "In progress", "Done"];

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("couldn't create the data directory: {0}")]
    DataDir(#[from] std::io::Error),
    #[error("the {0} no longer exists")]
    Missing(&'static str),
    #[error(transparent)]
    Date(#[from] jiff::Error),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColumnId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CardId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Column {
    pub id: ColumnId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Card {
    pub id: CardId,
    pub column_id: ColumnId,
    pub title: String,
    pub description: String,
    /// The day the card is due, if it has a deadline.
    pub due: Option<Date>,
    /// Its labels, such as "Bug" or "Design", sorted by name.
    pub labels: Vec<String>,
}

/// A project with its cards counted by stage, for overviews such as the home page.
///
/// A card's stage comes from its column's place on the board: the first column is
/// to do, the last column is done (on a board with at least two columns), and every
/// column between is in progress. Done cards are never overdue or due.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProjectSummary {
    pub project: Project,
    pub to_do: u32,
    pub in_progress: u32,
    pub done: u32,
    /// Unfinished cards due before today.
    pub overdue: u32,
    /// Unfinished cards due today or within the next six days.
    pub due_this_week: u32,
    /// The earliest due date, today or later, among unfinished cards.
    pub next_due: Option<Date>,
}

impl ProjectSummary {
    pub fn total(&self) -> u32 {
        self.to_do + self.in_progress + self.done
    }

    /// Share of cards that are done, from 0.0 to 100.0 (0.0 for an empty board).
    pub fn percent_done(&self) -> f32 {
        let total = self.total();
        if total == 0 {
            return 0.0;
        }
        // Card counts are far below f32's exact-integer limit.
        self.done as f32 * 100.0 / total as f32
    }
}

/// One project's board: its columns in order, each with its cards in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Board {
    pub columns: Vec<(Column, Vec<Card>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoteId(pub i64);

/// A Markdown note: either general (`project` is `None`) or one project's.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Note {
    pub id: NoteId,
    pub project: Option<ProjectId>,
    pub title: String,
    /// Markdown source.
    pub body: String,
    /// When the note was created or last saved.
    pub updated: Timestamp,
}

/// What a search found, each kind in its own list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SearchResults {
    pub projects: Vec<Project>,
    pub cards: Vec<CardMatch>,
    pub notes: Vec<NoteMatch>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.projects.is_empty() && self.cards.is_empty() && self.notes.is_empty()
    }
}

/// A card found by a search, with where it lives.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CardMatch {
    pub card: CardId,
    pub title: String,
    pub project: Project,
    /// The name of the column the card is in.
    pub column: String,
}

/// A note found by a search: a general note has no project.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NoteMatch {
    pub note: NoteId,
    pub title: String,
    pub project: Option<Project>,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens (creating if needed) the database at `path` and applies the schema.
    pub fn open(path: &Path) -> StoreResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::from_connection(Connection::open(path)?)
    }

    /// Opens a private, empty database that lives only as long as the store (for tests).
    pub fn open_in_memory() -> StoreResult<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(mut conn: Connection) -> StoreResult<Self> {
        migrate(&mut conn)?;
        Ok(Self { conn })
    }

    /// Every project with its cards counted by stage, as of `today`, sorted by name.
    pub fn project_summaries(&self, today: Date) -> StoreResult<Vec<ProjectSummary>> {
        let week_end = today.checked_add(7.days())?;
        let mut statement = self.conn.prepare(SUMMARY_QUERY)?;
        let rows =
            statement.query_map(params![today.to_string(), week_end.to_string()], |row| {
                Ok(ProjectSummary {
                    project: Project {
                        id: ProjectId(row.get(0)?),
                        name: row.get(1)?,
                    },
                    to_do: row.get(2)?,
                    in_progress: row.get(3)?,
                    done: row.get(4)?,
                    overdue: row.get(5)?,
                    due_this_week: row.get(6)?,
                    next_due: date_column(row, 7)?,
                })
            })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn projects(&self) -> StoreResult<Vec<Project>> {
        let mut statement = self
            .conn
            .prepare("SELECT id, name FROM projects ORDER BY name COLLATE NOCASE, id")?;
        let rows = statement.query_map([], |row| {
            Ok(Project {
                id: ProjectId(row.get(0)?),
                name: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Creates a project whose board starts with [`DEFAULT_COLUMNS`].
    pub fn create_project(&mut self, name: &str) -> StoreResult<Project> {
        let tx = self.conn.transaction()?;
        tx.execute("INSERT INTO projects (name) VALUES (?1)", params![name])?;
        let id = ProjectId(tx.last_insert_rowid());
        for (position, column) in (0_i64..).zip(DEFAULT_COLUMNS) {
            tx.execute(
                "INSERT INTO columns (project_id, name, position) VALUES (?1, ?2, ?3)",
                params![id.0, column, position],
            )?;
        }
        tx.commit()?;
        Ok(Project {
            id,
            name: name.to_owned(),
        })
    }

    pub fn rename_project(&self, id: ProjectId, name: &str) -> StoreResult<()> {
        let changed = self.conn.execute(
            "UPDATE projects SET name = ?1 WHERE id = ?2",
            params![name, id.0],
        )?;
        expect_one(changed, "project")
    }

    /// Deletes the project with its columns and cards.
    pub fn delete_project(&self, id: ProjectId) -> StoreResult<()> {
        let changed = self
            .conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id.0])?;
        expect_one(changed, "project")
    }

    pub fn board(&self, project: ProjectId) -> StoreResult<Board> {
        let mut columns_query = self
            .conn
            .prepare("SELECT id, name FROM columns WHERE project_id = ?1 ORDER BY position")?;
        let mut cards_query = self.conn.prepare(
            "SELECT id, column_id, title, description, due_date FROM cards WHERE column_id = ?1 ORDER BY position",
        )?;

        let columns = columns_query
            .query_map(params![project.0], |row| {
                Ok(Column {
                    id: ColumnId(row.get(0)?),
                    name: row.get(1)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut board = Board::default();
        for column in columns {
            let cards = cards_query
                .query_map(params![column.id.0], |row| {
                    Ok(Card {
                        id: CardId(row.get(0)?),
                        column_id: ColumnId(row.get(1)?),
                        title: row.get(2)?,
                        description: row.get(3)?,
                        due: date_column(row, 4)?,
                        labels: Vec::new(),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            board.columns.push((column, cards));
        }

        // Every label on the board in one query, then handed to its card.
        let mut labels_query = self.conn.prepare(
            "SELECT card_labels.card_id, card_labels.name FROM card_labels
             JOIN cards ON cards.id = card_labels.card_id
             JOIN columns ON columns.id = cards.column_id
             WHERE columns.project_id = ?1
             ORDER BY card_labels.name COLLATE NOCASE",
        )?;
        let labels = labels_query
            .query_map(params![project.0], |row| {
                Ok((CardId(row.get(0)?), row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (card_id, name) in labels {
            if let Some(card) = board
                .columns
                .iter_mut()
                .flat_map(|(_, cards)| cards.iter_mut())
                .find(|card| card.id == card_id)
            {
                card.labels.push(name);
            }
        }
        Ok(board)
    }

    /// Appends a column to the end of the project's board.
    pub fn add_column(&mut self, project: ProjectId, name: &str) -> StoreResult<ColumnId> {
        let tx = self.conn.transaction()?;
        let position: i64 = tx.query_row(
            "SELECT COUNT(*) FROM columns WHERE project_id = ?1",
            params![project.0],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO columns (project_id, name, position) VALUES (?1, ?2, ?3)",
            params![project.0, name, position],
        )?;
        let id = ColumnId(tx.last_insert_rowid());
        tx.commit()?;
        Ok(id)
    }

    pub fn rename_column(&self, id: ColumnId, name: &str) -> StoreResult<()> {
        let changed = self.conn.execute(
            "UPDATE columns SET name = ?1 WHERE id = ?2",
            params![name, id.0],
        )?;
        expect_one(changed, "column")
    }

    /// Deletes the column and its cards, closing the gap in column order.
    pub fn delete_column(&mut self, id: ColumnId) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        let project = column_project(&tx, id)?;
        tx.execute("DELETE FROM columns WHERE id = ?1", params![id.0])?;
        renumber_columns(&tx, project, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Moves a column to index `ix` of its board.
    pub fn move_column(&mut self, id: ColumnId, ix: usize) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        let project = column_project(&tx, id)?;
        renumber_columns(&tx, project, Some((id, ix)))?;
        tx.commit()?;
        Ok(())
    }

    /// Appends a card with only a title to the end of `column`.
    pub fn add_card(&mut self, column: ColumnId, title: &str) -> StoreResult<CardId> {
        self.add_card_with_details(column, title, "", None)
    }

    /// Appends a card to the end of `column` with all its editable fields.
    pub fn add_card_with_details(
        &mut self,
        column: ColumnId,
        title: &str,
        description: &str,
        due: Option<Date>,
    ) -> StoreResult<CardId> {
        let tx = self.conn.transaction()?;
        let position: i64 = tx.query_row(
            "SELECT COUNT(*) FROM cards WHERE column_id = ?1",
            params![column.0],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO cards (column_id, title, description, due_date, position)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                column.0,
                title,
                description,
                due.map(|date| date.to_string()),
                position
            ],
        )?;
        let id = CardId(tx.last_insert_rowid());
        tx.commit()?;
        Ok(id)
    }

    /// Saves a card's editable fields: title, description and due date.
    pub fn update_card(
        &self,
        id: CardId,
        title: &str,
        description: &str,
        due: Option<Date>,
    ) -> StoreResult<()> {
        let changed = self.conn.execute(
            "UPDATE cards SET title = ?1, description = ?2, due_date = ?3 WHERE id = ?4",
            params![title, description, due.map(|date| date.to_string()), id.0],
        )?;
        expect_one(changed, "card")
    }

    /// Sets or clears the card's due date.
    pub fn set_card_due(&self, id: CardId, due: Option<Date>) -> StoreResult<()> {
        let changed = self.conn.execute(
            "UPDATE cards SET due_date = ?1 WHERE id = ?2",
            params![due.map(|date| date.to_string()), id.0],
        )?;
        expect_one(changed, "card")
    }

    /// Deletes the card, closing the gap in its column.
    pub fn delete_card(&mut self, id: CardId) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        let column = card_column(&tx, id)?;
        tx.execute("DELETE FROM cards WHERE id = ?1", params![id.0])?;
        renumber_cards(&tx, column, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Moves a card to index `ix` of `column` (its own or another on the same board).
    /// An `ix` past the end appends.
    pub fn move_card(&mut self, id: CardId, column: ColumnId, ix: usize) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        let from = card_column(&tx, id)?;
        tx.execute(
            "UPDATE cards SET column_id = ?1 WHERE id = ?2",
            params![column.0, id.0],
        )?;
        if from != column {
            renumber_cards(&tx, from, None)?;
        }
        renumber_cards(&tx, column, Some((id, ix)))?;
        tx.commit()?;
        Ok(())
    }

    /// The general notes (`None`) or one project's notes, most recently edited first.
    pub fn notes(&self, project: Option<ProjectId>) -> StoreResult<Vec<Note>> {
        let mut statement = self.conn.prepare(
            "SELECT id, project_id, title, body, updated_at FROM notes
             WHERE project_id IS ?1
             ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = statement.query_map(params![project.map(|p| p.0)], note_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Creates an empty note titled `title`, edited `now`.
    pub fn create_note(
        &self,
        project: Option<ProjectId>,
        title: &str,
        now: Timestamp,
    ) -> StoreResult<Note> {
        self.conn.execute(
            "INSERT INTO notes (project_id, title, body, updated_at) VALUES (?1, ?2, '', ?3)",
            params![project.map(|p| p.0), title, now.to_string()],
        )?;
        Ok(Note {
            id: NoteId(self.conn.last_insert_rowid()),
            project,
            title: title.to_owned(),
            body: String::new(),
            updated: now,
        })
    }

    /// Saves a note's title and body, marking it edited `now`.
    pub fn update_note(
        &self,
        id: NoteId,
        title: &str,
        body: &str,
        now: Timestamp,
    ) -> StoreResult<()> {
        let changed = self.conn.execute(
            "UPDATE notes SET title = ?1, body = ?2, updated_at = ?3 WHERE id = ?4",
            params![title, body, now.to_string(), id.0],
        )?;
        expect_one(changed, "note")
    }

    pub fn delete_note(&self, id: NoteId) -> StoreResult<()> {
        let changed = self
            .conn
            .execute("DELETE FROM notes WHERE id = ?1", params![id.0])?;
        expect_one(changed, "note")
    }

    /// Replaces the card's labels. Names are trimmed; empty names and repeats
    /// (ignoring case) are dropped, keeping the first spelling.
    pub fn set_card_labels(&mut self, card: CardId, labels: &[String]) -> StoreResult<()> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM cards WHERE id = ?1)",
            params![card.0],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(StoreError::Missing("card"));
        }
        tx.execute(
            "DELETE FROM card_labels WHERE card_id = ?1",
            params![card.0],
        )?;
        for name in labels
            .iter()
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
        {
            // The name column ignores case, so a repeat is skipped rather than failing.
            tx.execute(
                "INSERT OR IGNORE INTO card_labels (card_id, name) VALUES (?1, ?2)",
                params![card.0, name],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every label used on the project's board, sorted by name. A label exists
    /// only while some card carries it.
    pub fn project_labels(&self, project: ProjectId) -> StoreResult<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT DISTINCT card_labels.name FROM card_labels
             JOIN cards ON cards.id = card_labels.card_id
             JOIN columns ON columns.id = cards.column_id
             WHERE columns.project_id = ?1
             ORDER BY card_labels.name COLLATE NOCASE",
        )?;
        let rows = statement.query_map(params![project.0], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Projects, cards and notes containing `query` (ignoring case), at most
    /// `limit` of each. A card matches on its title, description or a label; a
    /// note on its title or body. An empty query finds nothing.
    pub fn search(&self, query: &str, limit: usize) -> StoreResult<SearchResults> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(SearchResults::default());
        }
        let pattern = format!("%{}%", escape_like(query));
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);

        let mut projects = self.conn.prepare(
            r"SELECT id, name FROM projects WHERE name LIKE ?1 ESCAPE '\'
              ORDER BY name COLLATE NOCASE, id LIMIT ?2",
        )?;
        let projects = projects
            .query_map(params![pattern, limit], |row| {
                Ok(Project {
                    id: ProjectId(row.get(0)?),
                    name: row.get(1)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut cards = self.conn.prepare(
            r"SELECT cards.id, cards.title, projects.id, projects.name, columns.name
              FROM cards
              JOIN columns ON columns.id = cards.column_id
              JOIN projects ON projects.id = columns.project_id
              WHERE cards.title LIKE ?1 ESCAPE '\'
                 OR cards.description LIKE ?1 ESCAPE '\'
                 OR EXISTS (SELECT 1 FROM card_labels
                            WHERE card_labels.card_id = cards.id
                              AND card_labels.name LIKE ?1 ESCAPE '\')
              ORDER BY cards.title COLLATE NOCASE, cards.id LIMIT ?2",
        )?;
        let cards = cards
            .query_map(params![pattern, limit], |row| {
                Ok(CardMatch {
                    card: CardId(row.get(0)?),
                    title: row.get(1)?,
                    project: Project {
                        id: ProjectId(row.get(2)?),
                        name: row.get(3)?,
                    },
                    column: row.get(4)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut notes = self.conn.prepare(
            r"SELECT notes.id, notes.title, projects.id, projects.name
              FROM notes LEFT JOIN projects ON projects.id = notes.project_id
              WHERE notes.title LIKE ?1 ESCAPE '\' OR notes.body LIKE ?1 ESCAPE '\'
              ORDER BY notes.updated_at DESC, notes.id DESC LIMIT ?2",
        )?;
        let notes = notes
            .query_map(params![pattern, limit], |row| {
                let project = match row.get::<_, Option<i64>>(2)? {
                    Some(id) => Some(Project {
                        id: ProjectId(id),
                        name: row.get(3)?,
                    }),
                    None => None,
                };
                Ok(NoteMatch {
                    note: NoteId(row.get(0)?),
                    title: row.get(1)?,
                    project,
                })
            })?
            .collect::<Result<_, _>>()?;

        Ok(SearchResults {
            projects,
            cards,
            notes,
        })
    }
}

/// Escapes `LIKE`'s wildcards (`%`, `_`) and its escape character, so the query
/// is matched literally.
fn escape_like(query: &str) -> String {
    let mut escaped = String::with_capacity(query.len());
    for ch in query.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn note_from_row(row: &Row<'_>) -> rusqlite::Result<Note> {
    let updated: String = row.get(4)?;
    Ok(Note {
        id: NoteId(row.get(0)?),
        project: row.get::<_, Option<i64>>(1)?.map(ProjectId),
        title: row.get(2)?,
        body: row.get(3)?,
        updated: updated.parse().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(4, Type::Text, Box::new(error))
        })?,
    })
}

/// Schema changes, applied in order. `PRAGMA user_version` records how many have
/// run, so an existing database only receives the ones it is missing. Never edit a
/// released entry; append a new one.
const MIGRATIONS: [&str; 4] = [
    BASE_SCHEMA,
    // Dates are ISO `YYYY-MM-DD` text, which SQLite compares in date order.
    "ALTER TABLE cards ADD COLUMN due_date TEXT;",
    // A note with no project is a general note. `updated_at` is an RFC 3339 UTC
    // timestamp, which sorts as text in time order.
    "CREATE TABLE notes (
         id         INTEGER PRIMARY KEY,
         project_id INTEGER REFERENCES projects(id) ON DELETE CASCADE,
         title      TEXT NOT NULL,
         body       TEXT NOT NULL DEFAULT '',
         updated_at TEXT NOT NULL
     );
     CREATE INDEX notes_by_project ON notes (project_id, updated_at);",
    // A card's labels. Names ignore case, so "bug" and "Bug" are one label.
    "CREATE TABLE card_labels (
         card_id INTEGER NOT NULL REFERENCES cards(id) ON DELETE CASCADE,
         name    TEXT NOT NULL COLLATE NOCASE,
         PRIMARY KEY (card_id, name)
     );
     CREATE INDEX card_labels_by_name ON card_labels (name);",
];

fn migrate(conn: &mut Connection) -> StoreResult<()> {
    // Not allowed inside a transaction, and per-connection rather than stored.
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let applied: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;

    let tx = conn.transaction()?;
    for (version, sql) in (1_i64..).zip(MIGRATIONS) {
        if version > applied {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", version)?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Reads an ISO `YYYY-MM-DD` text column as an optional date.
fn date_column(row: &Row<'_>, ix: usize) -> rusqlite::Result<Option<Date>> {
    let Some(text) = row.get::<_, Option<String>>(ix)? else {
        return Ok(None);
    };
    text.parse::<Date>()
        .map(Some)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(ix, Type::Text, Box::new(error)))
}

/// Counts each project's cards by stage (see [`ProjectSummary`]). `?1` is today and
/// `?2` the day after the six-day window, both as ISO dates.
const SUMMARY_QUERY: &str = "
WITH bounds AS (
    SELECT project_id, MIN(position) AS first_position, MAX(position) AS last_position
    FROM columns
    GROUP BY project_id
),
staged AS (
    SELECT columns.project_id,
           cards.due_date,
           CASE
               WHEN bounds.last_position > bounds.first_position
                    AND columns.position = bounds.last_position THEN 'done'
               WHEN columns.position = bounds.first_position THEN 'to_do'
               ELSE 'in_progress'
           END AS stage
    FROM cards
    JOIN columns ON columns.id = cards.column_id
    JOIN bounds ON bounds.project_id = columns.project_id
)
SELECT projects.id,
       projects.name,
       COALESCE(SUM(staged.stage = 'to_do'), 0),
       COALESCE(SUM(staged.stage = 'in_progress'), 0),
       COALESCE(SUM(staged.stage = 'done'), 0),
       COALESCE(SUM(staged.stage <> 'done' AND staged.due_date < ?1), 0),
       COALESCE(SUM(staged.stage <> 'done' AND staged.due_date >= ?1 AND staged.due_date < ?2), 0),
       MIN(CASE WHEN staged.stage <> 'done' AND staged.due_date >= ?1 THEN staged.due_date END)
FROM projects
LEFT JOIN staged ON staged.project_id = projects.id
GROUP BY projects.id
ORDER BY projects.name COLLATE NOCASE, projects.id
";

const BASE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS projects (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS columns (
    id         INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    position   INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS cards (
    id          INTEGER PRIMARY KEY,
    column_id   INTEGER NOT NULL REFERENCES columns(id) ON DELETE CASCADE,
    title       TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    position    INTEGER NOT NULL
);
";

fn expect_one(changed: usize, what: &'static str) -> StoreResult<()> {
    if changed == 0 {
        return Err(StoreError::Missing(what));
    }
    Ok(())
}

fn column_project(tx: &Transaction<'_>, id: ColumnId) -> StoreResult<ProjectId> {
    tx.query_row(
        "SELECT project_id FROM columns WHERE id = ?1",
        params![id.0],
        |row| row.get(0),
    )
    .optional()?
    .map(ProjectId)
    .ok_or(StoreError::Missing("column"))
}

fn card_column(tx: &Transaction<'_>, id: CardId) -> StoreResult<ColumnId> {
    tx.query_row(
        "SELECT column_id FROM cards WHERE id = ?1",
        params![id.0],
        |row| row.get(0),
    )
    .optional()?
    .map(ColumnId)
    .ok_or(StoreError::Missing("card"))
}

/// Re-numbers a board's columns 0..n, optionally placing `moved` at its target index.
fn renumber_columns(
    tx: &Transaction<'_>,
    project: ProjectId,
    moved: Option<(ColumnId, usize)>,
) -> StoreResult<()> {
    let ids = ordered_ids(
        tx,
        "SELECT id FROM columns WHERE project_id = ?1 ORDER BY position, id",
        project.0,
        moved.map(|(id, ix)| (id.0, ix)),
    )?;
    for (position, id) in (0_i64..).zip(&ids) {
        tx.execute(
            "UPDATE columns SET position = ?1 WHERE id = ?2",
            params![position, id],
        )?;
    }
    Ok(())
}

/// Re-numbers a column's cards 0..n, optionally placing `moved` at its target index.
fn renumber_cards(
    tx: &Transaction<'_>,
    column: ColumnId,
    moved: Option<(CardId, usize)>,
) -> StoreResult<()> {
    let ids = ordered_ids(
        tx,
        "SELECT id FROM cards WHERE column_id = ?1 ORDER BY position, id",
        column.0,
        moved.map(|(id, ix)| (id.0, ix)),
    )?;
    for (position, id) in (0_i64..).zip(&ids) {
        tx.execute(
            "UPDATE cards SET position = ?1 WHERE id = ?2",
            params![position, id],
        )?;
    }
    Ok(())
}

/// The ids under `parent` in their stored order, with `moved` (if any) taken out
/// and re-inserted at its target index (clamped to the end).
fn ordered_ids(
    tx: &Transaction<'_>,
    query: &str,
    parent: i64,
    moved: Option<(i64, usize)>,
) -> StoreResult<Vec<i64>> {
    let mut statement = tx.prepare(query)?;
    let mut ids = statement
        .query_map(params![parent], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if let Some((moved, ix)) = moved {
        ids.retain(|id| *id != moved);
        ids.insert(ix.min(ids.len()), moved);
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(board: &Board, column_ix: usize) -> Vec<&str> {
        board.columns[column_ix]
            .1
            .iter()
            .map(|card| card.title.as_str())
            .collect()
    }

    fn store_with_project() -> (Store, ProjectId) {
        let mut store = Store::open_in_memory().expect("in-memory store opens");
        let project = store.create_project("Launch").expect("project is created");
        (store, project.id)
    }

    #[test]
    fn a_new_project_starts_with_the_default_columns() {
        let (store, project) = store_with_project();

        let board = store.board(project).expect("board loads");

        let names: Vec<&str> = board.columns.iter().map(|(c, _)| c.name.as_str()).collect();
        assert_eq!(names, DEFAULT_COLUMNS);
    }

    #[test]
    fn projects_are_listed_by_name() {
        let mut store = Store::open_in_memory().expect("in-memory store opens");
        store.create_project("beta").expect("created");
        store.create_project("Alpha").expect("created");

        let names: Vec<String> = store
            .projects()
            .expect("projects load")
            .into_iter()
            .map(|p| p.name)
            .collect();

        assert_eq!(names, ["Alpha", "beta"]);
    }

    #[test]
    fn cards_are_appended_in_order() {
        let (mut store, project) = store_with_project();
        let todo = store.board(project).expect("board").columns[0].0.id;

        store.add_card(todo, "First").expect("added");
        store.add_card(todo, "Second").expect("added");

        assert_eq!(
            titles(&store.board(project).expect("board"), 0),
            ["First", "Second"]
        );
    }

    #[test]
    fn moving_a_card_to_another_column_places_it_at_the_index() {
        let (mut store, project) = store_with_project();
        let board = store.board(project).expect("board");
        let (todo, doing) = (board.columns[0].0.id, board.columns[1].0.id);
        let card = store.add_card(todo, "Write tests").expect("added");
        store.add_card(doing, "Existing").expect("added");

        store.move_card(card, doing, 0).expect("moved");

        let board = store.board(project).expect("board");
        assert_eq!(titles(&board, 0), Vec::<&str>::new());
        assert_eq!(titles(&board, 1), ["Write tests", "Existing"]);
    }

    #[test]
    fn moving_a_card_within_its_column_reorders_it() {
        let (mut store, project) = store_with_project();
        let todo = store.board(project).expect("board").columns[0].0.id;
        let first = store.add_card(todo, "A").expect("added");
        store.add_card(todo, "B").expect("added");
        store.add_card(todo, "C").expect("added");

        store.move_card(first, todo, 2).expect("moved");

        assert_eq!(
            titles(&store.board(project).expect("board"), 0),
            ["B", "C", "A"]
        );
    }

    #[test]
    fn a_move_past_the_end_appends() {
        let (mut store, project) = store_with_project();
        let todo = store.board(project).expect("board").columns[0].0.id;
        let first = store.add_card(todo, "A").expect("added");
        store.add_card(todo, "B").expect("added");

        store.move_card(first, todo, 99).expect("moved");

        assert_eq!(titles(&store.board(project).expect("board"), 0), ["B", "A"]);
    }

    #[test]
    fn deleting_a_card_closes_the_gap() {
        let (mut store, project) = store_with_project();
        let todo = store.board(project).expect("board").columns[0].0.id;
        store.add_card(todo, "A").expect("added");
        let middle = store.add_card(todo, "B").expect("added");
        let last = store.add_card(todo, "C").expect("added");

        store.delete_card(middle).expect("deleted");
        store.move_card(last, todo, 0).expect("moved");

        assert_eq!(titles(&store.board(project).expect("board"), 0), ["C", "A"]);
    }

    #[test]
    fn columns_can_be_added_moved_and_deleted() {
        let (mut store, project) = store_with_project();
        let review = store.add_column(project, "Review").expect("added");

        store.move_column(review, 1).expect("moved");
        let names = |store: &Store| -> Vec<String> {
            store
                .board(project)
                .expect("board")
                .columns
                .into_iter()
                .map(|(c, _)| c.name)
                .collect()
        };
        assert_eq!(names(&store), ["To do", "Review", "In progress", "Done"]);

        store.delete_column(review).expect("deleted");
        assert_eq!(names(&store), DEFAULT_COLUMNS);
    }

    #[test]
    fn deleting_a_project_removes_its_board() {
        let (store, project) = store_with_project();

        store.delete_project(project).expect("deleted");

        assert!(store.projects().expect("projects").is_empty());
        assert!(store.board(project).expect("board").columns.is_empty());
    }

    #[test]
    fn updating_a_missing_card_reports_it() {
        let (store, _) = store_with_project();

        let error = store.update_card(CardId(404), "x", "", None).unwrap_err();

        assert!(matches!(error, StoreError::Missing("card")));
    }

    #[test]
    fn updating_a_card_saves_and_clears_its_due_date() {
        let (mut store, project) = store_with_project();
        let column = store.board(project).unwrap().columns[0].0.id;
        let card = store.add_card(column, "Draft").unwrap();

        store
            .update_card(card, "Final", "Notes", Some(TODAY))
            .unwrap();
        let saved = store.board(project).unwrap().columns[0].1[0].clone();
        assert_eq!(
            (saved.title.as_str(), saved.description.as_str(), saved.due),
            ("Final", "Notes", Some(TODAY))
        );

        store.update_card(card, "Final", "Notes", None).unwrap();
        assert_eq!(store.board(project).unwrap().columns[0].1[0].due, None);
    }

    #[test]
    fn a_card_can_be_added_with_its_details() {
        let (mut store, project) = store_with_project();
        let column = store.board(project).unwrap().columns[0].0.id;
        store.add_card(column, "First").unwrap();

        store
            .add_card_with_details(column, "Second", "Notes", Some(TODAY))
            .unwrap();

        let cards = &store.board(project).unwrap().columns[0].1;
        let added = &cards[1];
        assert_eq!(
            (added.title.as_str(), added.description.as_str(), added.due),
            ("Second", "Notes", Some(TODAY))
        );
    }

    const TODAY: Date = jiff::civil::date(2026, 12, 15);

    /// A card in column `column_ix`, due `days` from [`TODAY`] (or with no due date).
    fn card_due(store: &mut Store, project: ProjectId, column_ix: usize, days: Option<i64>) {
        let column = store.board(project).expect("board").columns[column_ix].0.id;
        let card = store.add_card(column, "Card").expect("added");
        let due = days.map(|days| TODAY.checked_add(days.days()).expect("in range"));
        store.set_card_due(card, due).expect("due set");
    }

    fn summary(store: &Store) -> ProjectSummary {
        store
            .project_summaries(TODAY)
            .expect("summaries load")
            .remove(0)
    }

    #[test]
    fn a_due_date_round_trips() {
        let (mut store, project) = store_with_project();
        card_due(&mut store, project, 0, Some(3));

        let card = &store.board(project).expect("board").columns[0].1[0];

        assert_eq!(card.due, Some(jiff::civil::date(2026, 12, 18)));
    }

    #[test]
    fn cards_are_counted_by_the_stage_of_their_column() {
        let (mut store, project) = store_with_project();
        card_due(&mut store, project, 0, None);
        card_due(&mut store, project, 0, None);
        card_due(&mut store, project, 1, None);
        card_due(&mut store, project, 2, None);

        let summary = summary(&store);

        assert_eq!(
            (summary.to_do, summary.in_progress, summary.done),
            (2, 1, 1)
        );
        assert_eq!(summary.percent_done(), 25.0);
    }

    #[test]
    fn unfinished_cards_past_their_due_date_are_overdue() {
        let (mut store, project) = store_with_project();
        card_due(&mut store, project, 0, Some(-1));
        card_due(&mut store, project, 1, Some(-30));
        card_due(&mut store, project, 2, Some(-5));

        assert_eq!(summary(&store).overdue, 2);
    }

    #[test]
    fn due_this_week_covers_today_and_the_next_six_days() {
        let (mut store, project) = store_with_project();
        card_due(&mut store, project, 0, Some(0));
        card_due(&mut store, project, 0, Some(6));
        card_due(&mut store, project, 0, Some(7));
        card_due(&mut store, project, 2, Some(1));

        assert_eq!(summary(&store).due_this_week, 2);
    }

    #[test]
    fn next_due_is_the_earliest_unfinished_date_from_today() {
        let (mut store, project) = store_with_project();
        card_due(&mut store, project, 0, Some(-2));
        card_due(&mut store, project, 2, Some(1));
        card_due(&mut store, project, 1, Some(9));
        card_due(&mut store, project, 0, Some(4));

        assert_eq!(
            summary(&store).next_due,
            Some(jiff::civil::date(2026, 12, 19))
        );
    }

    #[test]
    fn an_empty_project_has_an_all_zero_summary() {
        let (store, _) = store_with_project();

        let summary = summary(&store);

        assert_eq!(summary.total(), 0);
        assert_eq!(summary.percent_done(), 0.0);
        assert_eq!(summary.next_due, None);
    }

    #[test]
    fn a_database_from_before_due_dates_is_upgraded_in_place() {
        let conn = Connection::open_in_memory().expect("opens");
        conn.execute_batch(BASE_SCHEMA).expect("old schema");
        conn.execute_batch(
            "INSERT INTO projects (name) VALUES ('Old');
             INSERT INTO columns (project_id, name, position) VALUES (1, 'To do', 0);
             INSERT INTO cards (column_id, title, position) VALUES (1, 'Kept', 0);",
        )
        .expect("old rows");

        let store = Store::from_connection(conn).expect("migrates");

        let card = &store.board(ProjectId(1)).expect("board").columns[0].1[0];
        assert_eq!((card.title.as_str(), card.due), ("Kept", None));
        assert!(store.notes(None).expect("notes").is_empty());
    }

    /// `seconds` after a fixed instant, so note ordering doesn't depend on the clock.
    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).expect("valid")
    }

    fn note_titles(store: &Store, project: Option<ProjectId>) -> Vec<String> {
        store
            .notes(project)
            .expect("notes")
            .into_iter()
            .map(|note| note.title)
            .collect()
    }

    #[test]
    fn general_and_project_notes_are_kept_apart() {
        let (store, project) = store_with_project();
        store.create_note(None, "Ideas", at(0)).expect("note");
        store
            .create_note(Some(project), "Launch plan", at(1))
            .expect("note");

        assert_eq!(note_titles(&store, None), ["Ideas"]);
        assert_eq!(note_titles(&store, Some(project)), ["Launch plan"]);
    }

    #[test]
    fn the_most_recently_edited_note_comes_first() {
        let store = Store::open_in_memory().expect("store");
        let first = store.create_note(None, "First", at(0)).expect("note");
        store.create_note(None, "Second", at(1)).expect("note");
        assert_eq!(note_titles(&store, None), ["Second", "First"]);

        store
            .update_note(first.id, "First, edited", "# Heading", at(2))
            .expect("saved");

        let notes = store.notes(None).expect("notes");
        assert_eq!(notes[0].title, "First, edited");
        assert_eq!(notes[0].body, "# Heading");
        assert_eq!(notes[0].updated, at(2));
    }

    #[test]
    fn deleting_a_project_deletes_its_notes_but_not_general_ones() {
        let (store, project) = store_with_project();
        store.create_note(None, "Ideas", at(0)).expect("note");
        store
            .create_note(Some(project), "Launch plan", at(1))
            .expect("note");

        store.delete_project(project).expect("deleted");

        assert_eq!(note_titles(&store, None), ["Ideas"]);
        assert!(note_titles(&store, Some(project)).is_empty());
    }

    #[test]
    fn a_deleted_note_is_gone_and_a_missing_one_is_reported() {
        let store = Store::open_in_memory().expect("store");
        let note = store.create_note(None, "Scratch", at(0)).expect("note");

        store.delete_note(note.id).expect("deleted");

        assert!(note_titles(&store, None).is_empty());
        assert!(matches!(
            store.delete_note(note.id),
            Err(StoreError::Missing("note"))
        ));
        assert!(matches!(
            store.update_note(note.id, "x", "", at(1)),
            Err(StoreError::Missing("note"))
        ));
    }

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_card_keeps_its_labels_sorted_and_without_repeats() {
        let (mut store, project) = store_with_project();
        let column = store.board(project).unwrap().columns[0].0.id;
        let card = store.add_card(column, "Fix login").unwrap();

        store
            .set_card_labels(card, &labels(&["urgent", " Bug ", "bug", "", "Backend"]))
            .unwrap();

        let saved = &store.board(project).unwrap().columns[0].1[0];
        assert_eq!(saved.labels, ["Backend", "Bug", "urgent"]);
    }

    #[test]
    fn a_project_lists_the_labels_its_cards_use() {
        let (mut store, project) = store_with_project();
        let column = store.board(project).unwrap().columns[0].0.id;
        let first = store.add_card(column, "A").unwrap();
        let second = store.add_card(column, "B").unwrap();
        store
            .set_card_labels(first, &labels(&["Design", "Bug"]))
            .unwrap();
        store.set_card_labels(second, &labels(&["bug"])).unwrap();
        assert_eq!(store.project_labels(project).unwrap(), ["Bug", "Design"]);

        // A label no card carries any more is gone.
        store.set_card_labels(first, &[]).unwrap();
        assert_eq!(store.project_labels(project).unwrap(), ["bug"]);
    }

    #[test]
    fn labelling_a_missing_card_reports_it() {
        let (mut store, _) = store_with_project();
        assert!(matches!(
            store.set_card_labels(CardId(404), &labels(&["x"])),
            Err(StoreError::Missing("card"))
        ));
    }

    #[test]
    fn search_finds_projects_cards_and_notes_ignoring_case() {
        let (mut store, project) = store_with_project();
        let column = store.board(project).unwrap().columns[0].0.id;
        let by_title = store.add_card(column, "Write launch email").unwrap();
        let by_description = store
            .add_card_with_details(column, "Press kit", "For the LAUNCH day", None)
            .unwrap();
        let by_label = store.add_card(column, "Pricing page").unwrap();
        store
            .set_card_labels(by_label, &labels(&["launch"]))
            .unwrap();
        store.add_card(column, "Unrelated").unwrap();
        store.create_note(None, "Launch ideas", at(0)).unwrap();
        let note = store.create_note(Some(project), "Plan", at(1)).unwrap();
        store
            .update_note(note.id, "Plan", "launch on Monday", at(2))
            .unwrap();

        let results = store.search("launch", 10).unwrap();

        let projects: Vec<&str> = results.projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(projects, ["Launch"]);
        let cards: Vec<CardId> = results.cards.iter().map(|hit| hit.card).collect();
        assert_eq!(cards, [by_description, by_label, by_title]);
        assert_eq!(results.cards[0].column, "To do");
        let notes: Vec<(&str, bool)> = results
            .notes
            .iter()
            .map(|hit| (hit.title.as_str(), hit.project.is_some()))
            .collect();
        assert_eq!(notes, [("Plan", true), ("Launch ideas", false)]);
    }

    #[test]
    fn search_treats_wildcards_literally_and_ignores_an_empty_query() {
        let (mut store, project) = store_with_project();
        let column = store.board(project).unwrap().columns[0].0.id;
        store.add_card(column, "100% done").unwrap();
        store.add_card(column, "1000 users").unwrap();

        let results = store.search("0%", 10).unwrap();
        let titles: Vec<&str> = results.cards.iter().map(|hit| hit.title.as_str()).collect();
        assert_eq!(titles, ["100% done"]);

        assert!(store.search("   ", 10).unwrap().is_empty());
    }

    #[test]
    fn search_returns_at_most_the_limit_of_each_kind() {
        let (mut store, project) = store_with_project();
        let column = store.board(project).unwrap().columns[0].0.id;
        for n in 0..5 {
            store.add_card(column, &format!("Task {n}")).unwrap();
        }
        assert_eq!(store.search("task", 3).unwrap().cards.len(), 3);
    }
}
