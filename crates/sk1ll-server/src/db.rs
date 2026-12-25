//! SQLite storage: machines (token hash, last report, assignment as JSON),
//! join codes (hashed, single use, each with the scope it grants), the
//! append-only assignment log.

use std::path::Path;

use anyhow::{Context, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use sk1ll_proto::{
    Assignment, AssignmentSnapshot, ItemId, LogCause, LogEntry, LogFacets, LogQuery, MachineReport, Scope, ToggleKind,
};

use crate::error::Result;

/// The schema's `user_version`. A release that changes [`SCHEMA`] raises it
/// and teaches [`prepare`] to migrate the version before it.
const SCHEMA_VERSION: i64 = 7;

const SCHEMA: &str = "
    CREATE TABLE machines (
        id            TEXT PRIMARY KEY,
        token_hash    TEXT NOT NULL UNIQUE,
        joined_at     INTEGER NOT NULL,
        last_seen     INTEGER,
        report        TEXT,
        assignment    TEXT NOT NULL,
        revision      INTEGER NOT NULL,
        scope         TEXT NOT NULL,
        registration  TEXT NOT NULL
    );
    CREATE TABLE join_codes (
        code_hash   TEXT PRIMARY KEY,
        created_by  TEXT NOT NULL,
        created_at  INTEGER NOT NULL,
        scope       TEXT NOT NULL,
        used_by     TEXT,
        used_at     INTEGER
    );
    CREATE TABLE log (
        id                 INTEGER PRIMARY KEY AUTOINCREMENT,
        at                 INTEGER NOT NULL,
        author             TEXT NOT NULL,
        machine            TEXT NOT NULL,
        harness            TEXT NOT NULL,
        kind               TEXT NOT NULL,
        item_id            TEXT,
        name               TEXT,
        before             INTEGER,
        after              INTEGER,
        cause              TEXT NOT NULL,
        copy_registration  TEXT
    );
    CREATE INDEX log_machine ON log (machine, id);
    CREATE INDEX log_harness ON log (harness);
    CREATE INDEX log_author ON log (author);
    CREATE INDEX log_item ON log (item_id, id);
    CREATE TABLE harness_renames (
        registration TEXT NOT NULL,
        operation_id TEXT NOT NULL,
        request TEXT NOT NULL,
        PRIMARY KEY (registration, operation_id)
    );
    CREATE TABLE counters (
        name   TEXT PRIMARY KEY,
        value  INTEGER NOT NULL
    );
    INSERT INTO counters (name, value) VALUES ('revision', 0);
";

pub fn open(path: &Path) -> anyhow::Result<Connection> {
    let mut conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    prepare(&mut conn).with_context(|| format!("preparing {}", path.display()))?;
    Ok(conn)
}

/// Creates the schema in a new database. One at a version this release
/// doesn't know (a newer release's after a rollback, or 0.1.0's) is refused
/// and left as it is: it holds every machine's token and assignment.
fn prepare(conn: &mut Connection) -> anyhow::Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    match version {
        SCHEMA_VERSION => Ok(()),
        0 => {
            let tx = conn.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            Ok(tx.commit()?)
        }
        _ => bail!(
            "the database has schema version {version}, but this release needs {SCHEMA_VERSION}; nothing was changed. \
             Run the release that wrote it, or move server.db (with any server.db-wal and server.db-shm) away to \
             start with an empty fleet, which every machine has to join again"
        ),
    }
}

pub struct MachineRecord {
    pub id: String,
    pub joined_at: i64,
    pub last_seen: Option<i64>,
    pub report: Option<MachineReport>,
    pub assignment: Assignment,
    pub scope: Scope,
    /// Random, new for every join (see `MachineRow::registration`).
    pub registration: String,
}

fn json<T: serde::de::DeserializeOwned>(text: &str, what: &str) -> Result<T> {
    Ok(serde_json::from_str(text).with_context(|| format!("corrupt {what} in server.db"))?)
}

fn to_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("serializing plain data")
}

const MACHINE_COLS: &str = "id, joined_at, last_seen, report, assignment, scope, registration";

type MachineRow = (String, i64, Option<i64>, Option<String>, String, String, String);

fn machine_row(row: &Row) -> rusqlite::Result<MachineRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?))
}

fn parse_scope(s: &str) -> Result<Scope> {
    Ok(s.parse::<Scope>().map_err(anyhow::Error::msg).context("corrupt scope in server.db")?)
}

fn machine_record(
    (id, joined_at, last_seen, report, assignment, scope, registration): MachineRow,
) -> Result<MachineRecord> {
    Ok(MachineRecord {
        report: report.map(|r| json(&r, "report")).transpose()?,
        assignment: json(&assignment, "assignment")?,
        scope: parse_scope(&scope)?,
        id,
        joined_at,
        last_seen,
        registration,
    })
}

pub fn machines(conn: &Connection) -> Result<Vec<MachineRecord>> {
    let mut stmt = conn.prepare(&format!("SELECT {MACHINE_COLS} FROM machines ORDER BY id"))?;
    let rows = stmt.query_map([], machine_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(machine_record).collect()
}

pub fn machine(conn: &Connection, id: &str) -> Result<Option<MachineRecord>> {
    let row =
        conn.query_row(&format!("SELECT {MACHINE_COLS} FROM machines WHERE id = ?1"), [id], machine_row).optional()?;
    row.map(machine_record).transpose()
}

/// The machine a token belongs to, and its scope.
pub fn machine_for_token(conn: &Connection, token_hash: &str) -> Result<Option<(String, Scope)>> {
    let row: Option<(String, String)> = conn
        .query_row("SELECT id, scope FROM machines WHERE token_hash = ?1", [token_hash], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    row.map(|(id, scope)| Ok((id, parse_scope(&scope)?))).transpose()
}

/// Inserts a machine under a new registration; returns its assignment's revision.
pub fn insert_machine(
    conn: &Connection,
    id: &str,
    token_hash: &str,
    now: i64,
    a: &Assignment,
    scope: Scope,
) -> Result<u64> {
    let revision = next_revision(conn)?;
    let registration = crate::hex(&crate::random_bytes::<16>());
    conn.execute(
        "INSERT INTO machines (id, token_hash, joined_at, assignment, revision, scope, registration)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, token_hash, now, to_json(a), revision as i64, scope.as_str(), registration],
    )?;
    Ok(revision)
}

/// The next value of the server-wide assignment revision sequence. Server-wide
/// rather than per machine so that a re-joined machine never goes back.
fn next_revision(conn: &Connection) -> Result<u64> {
    let v: i64 =
        conn.query_row("UPDATE counters SET value = value + 1 WHERE name = 'revision' RETURNING value", [], |r| {
            r.get(0)
        })?;
    Ok(v as u64)
}

pub fn assignment(conn: &Connection, id: &str) -> Result<Option<Assignment>> {
    Ok(snapshot(conn, id)?.map(|s| s.assignment))
}

pub fn snapshot(conn: &Connection, id: &str) -> Result<Option<AssignmentSnapshot>> {
    let row: Option<(String, i64)> = conn
        .query_row("SELECT assignment, revision FROM machines WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    row.map(|(t, revision)| {
        Ok(AssignmentSnapshot {
            revision: revision.max(0) as u64,
            assignment: json(&t, "assignment")?,
            registration: None,
        })
    })
    .transpose()
}

/// Stores `a` under a new revision and returns it.
pub fn save_assignment(conn: &Connection, id: &str, a: &Assignment) -> Result<u64> {
    let revision = next_revision(conn)?;
    conn.execute(
        "UPDATE machines SET assignment = ?2, revision = ?3 WHERE id = ?1",
        params![id, to_json(a), revision as i64],
    )?;
    Ok(revision)
}

pub fn harness_rename(conn: &Connection, registration: &str, operation_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT request FROM harness_renames WHERE registration = ?1 AND operation_id = ?2",
            params![registration, operation_id],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn save_harness_rename(conn: &Connection, registration: &str, operation_id: &str, request: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO harness_renames (registration, operation_id, request) VALUES (?1, ?2, ?3)",
        params![registration, operation_id, request],
    )?;
    Ok(())
}

pub fn save_report(conn: &Connection, id: &str, report: &MachineReport, now: i64) -> Result<()> {
    conn.execute("UPDATE machines SET report = ?2, last_seen = ?3 WHERE id = ?1", params![id, to_json(report), now])?;
    Ok(())
}

/// Sets `last_seen`, but only while `token_hash` is still the machine's
/// token, so a revoked connection can't touch a re-joined machine.
pub fn touch(conn: &Connection, id: &str, token_hash: &str, now: i64) -> Result<()> {
    conn.execute("UPDATE machines SET last_seen = ?3 WHERE id = ?1 AND token_hash = ?2", params![id, token_hash, now])?;
    Ok(())
}

/// The hash of `id`'s token, `None` if there is no such machine.
pub fn token_hash(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT token_hash FROM machines WHERE id = ?1", [id], |r| r.get(0)).optional()?)
}

pub fn delete_machine(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM machines WHERE id = ?1", [id])?;
    Ok(())
}

/// Forgets the codes that can't be used any more: used or expired.
pub fn prune_join_codes(conn: &Connection, now: i64, ttl: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM join_codes WHERE used_at IS NOT NULL OR created_at <= ?1",
        params![now.saturating_sub(ttl)],
    )?;
    Ok(())
}

/// Revokes the codes `author` created.
pub fn delete_join_codes_of(conn: &Connection, author: &str) -> Result<()> {
    conn.execute("DELETE FROM join_codes WHERE created_by = ?1", [author])?;
    Ok(())
}

pub fn insert_join_code(conn: &Connection, code_hash: &str, created_by: &str, now: i64, scope: Scope) -> Result<()> {
    conn.execute(
        "INSERT INTO join_codes (code_hash, created_by, created_at, scope) VALUES (?1, ?2, ?3, ?4)",
        params![code_hash, created_by, now, scope.as_str()],
    )?;
    Ok(())
}

/// Marks an unused, unexpired code as used by `machine` and returns the scope
/// it grants; `None` if it doesn't exist, was used or expired. A code expires
/// at `created_at + ttl`: from that second on it is invalid.
pub fn consume_join_code(
    conn: &Connection,
    code_hash: &str,
    machine: &str,
    now: i64,
    ttl: i64,
) -> Result<Option<Scope>> {
    let scope: Option<String> = conn
        .query_row(
            "UPDATE join_codes SET used_by = ?2, used_at = ?3
             WHERE code_hash = ?1 AND used_at IS NULL AND created_at > ?4 RETURNING scope",
            params![code_hash, machine, now, now.saturating_sub(ttl)],
            |r| r.get(0),
        )
        .optional()?;
    scope.map(|s| parse_scope(&s)).transpose()
}

fn kind_str(kind: ToggleKind) -> &'static str {
    match kind {
        ToggleKind::Skill => "skill",
        ToggleKind::Rule => "rule",
        ToggleKind::NewSkillsDefault => "new_skills_default",
        ToggleKind::NewRulesDefault => "new_rules_default",
    }
}

fn parse_kind(s: &str) -> Result<ToggleKind> {
    Ok(serde_json::from_value(serde_json::Value::String(s.into())).context("corrupt log kind in server.db")?)
}

/// Appends `entry` (its `id` is ignored) and sets its new id.
pub fn append_log(conn: &Connection, entry: &mut LogEntry) -> Result<()> {
    conn.execute(
        "INSERT INTO log (at, author, machine, harness, kind, item_id, name, before, after, cause)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            entry.at,
            entry.author,
            entry.machine,
            entry.harness,
            kind_str(entry.kind),
            entry.item_id.as_ref().map(ToString::to_string),
            entry.name,
            entry.before,
            entry.after,
            to_json(&entry.cause),
        ],
    )?;
    entry.id = conn.last_insert_rowid();
    Ok(())
}

/// Marks entry `id` as copied from another machine to this registration of
/// its machine, so undoing it can tell a rejoin apart.
pub fn mark_machine_copy(conn: &Connection, id: i64, registration: &str) -> Result<()> {
    conn.execute("UPDATE log SET copy_registration = ?2 WHERE id = ?1", params![id, registration])?;
    Ok(())
}

pub fn copy_registration(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT copy_registration FROM log WHERE id = ?1", [id], |row| row.get(0))?)
}

/// The name the log last recorded for `item_id`, if any.
pub fn last_name(conn: &Connection, item_id: &ItemId) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT name FROM log WHERE item_id = ?1 AND name IS NOT NULL ORDER BY id DESC LIMIT 1",
            [item_id.to_string()],
            |row| row.get(0),
        )
        .optional()?)
}

const LOG_COLS: &str = "id, at, author, machine, harness, kind, item_id, name, before, after, cause";

type LogRow =
    (i64, i64, String, String, String, String, Option<String>, Option<String>, Option<bool>, Option<bool>, String);

fn log_row(r: &Row) -> rusqlite::Result<LogRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
        r.get(10)?,
    ))
}

fn log_entry_from(
    (id, at, author, machine, harness, kind, item_id, name, before, after, cause): LogRow,
) -> Result<LogEntry> {
    let item_id = item_id
        .map(|i| i.parse::<ItemId>().map_err(anyhow::Error::msg).context("corrupt item id in server.db"))
        .transpose()?;
    Ok(LogEntry {
        id,
        at,
        author,
        machine,
        harness,
        kind: parse_kind(&kind)?,
        item_id,
        name,
        before,
        after,
        cause: json::<LogCause>(&cause, "log cause")?,
    })
}

/// Newest first. Empty filters match everything; `item` is a substring of
/// `<kind>:<name>` or of the item id, ignoring ASCII case (`instr`, so `%`
/// and `_` are literal).
pub fn log_entries(conn: &Connection, q: &LogQuery) -> Result<Vec<LogEntry>> {
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let mut stmt = conn.prepare(&format!(
        "SELECT {LOG_COLS} FROM log
         WHERE (NULLIF(?1, '') IS NULL OR machine = ?1) AND (?2 IS NULL OR id < ?2)
           AND (NULLIF(?4, '') IS NULL OR harness = ?4) AND (NULLIF(?5, '') IS NULL OR author = ?5)
           AND (NULLIF(?6, '') IS NULL OR instr(lower(kind || ':' || coalesce(name, '')), lower(?6)) > 0
                OR instr(lower(coalesce(item_id, '')), lower(?6)) > 0)
         ORDER BY id DESC LIMIT ?3"
    ))?;
    let rows = stmt
        .query_map(params![q.machine, q.before, limit, q.harness, q.author, q.item], log_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(log_entry_from).collect()
}

/// Distinct machines, harnesses and authors over the whole log, sorted.
pub fn log_facets(conn: &Connection) -> Result<LogFacets> {
    let distinct = |column: &str| -> Result<Vec<String>> {
        let mut stmt = conn.prepare(&format!("SELECT DISTINCT {column} FROM log ORDER BY {column}"))?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?)
    };
    Ok(LogFacets { machines: distinct("machine")?, harnesses: distinct("harness")?, authors: distinct("author")? })
}

pub fn log_entry(conn: &Connection, id: i64) -> Result<Option<LogEntry>> {
    let row = conn.query_row(&format!("SELECT {LOG_COLS} FROM log WHERE id = ?1"), [id], log_row).optional()?;
    row.map(log_entry_from).transpose()
}
