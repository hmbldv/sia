use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use tracing::{debug, info};
use uuid::Uuid;

/// A single experiment iteration record.
#[derive(Debug, Clone)]
pub struct ExperimentRecord {
    pub id: String,
    pub session_id: String,
    pub iteration: u32,
    pub hypothesis: String,
    pub change_diff: String,
    pub metric_before: f64,
    pub metric_after: f64,
    pub improved: bool,
    pub kept: bool,
    pub duration_ms: u64,
    pub tokens_used: u32,
    pub error: Option<String>,
    pub timestamp: DateTime<Utc>,
}

/// Session metadata.
#[derive(Debug, Clone)]
pub struct SessionRecord {
    pub id: String,
    pub target: String,
    pub goal: Option<String>,
    pub baseline_metric: Option<f64>,
    pub best_metric: Option<f64>,
    pub current_iteration: u32,
    pub status: SessionStatus,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionStatus {
    Running,
    Paused,
    Completed,
    Failed,
}

impl std::fmt::Display for SessionStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionStatus::Running => write!(f, "running"),
            SessionStatus::Paused => write!(f, "paused"),
            SessionStatus::Completed => write!(f, "completed"),
            SessionStatus::Failed => write!(f, "failed"),
        }
    }
}

impl SessionStatus {
    fn from_str(s: &str) -> Self {
        match s {
            "running" => SessionStatus::Running,
            "paused" => SessionStatus::Paused,
            "completed" => SessionStatus::Completed,
            "failed" => SessionStatus::Failed,
            _ => SessionStatus::Failed,
        }
    }
}

/// SQLite-backed experiment history (ADR-SIA-5).
pub struct HistoryStore {
    conn: Connection,
}

impl HistoryStore {
    /// Open or create the history database.
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .context("Failed to create history database directory")?;
        }

        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open history database: {}", db_path.display()))?;

        let store = Self { conn };
        store.init_schema()?;

        info!("History database opened: {}", db_path.display());
        Ok(store)
    }

    /// Open an in-memory database (for testing).
    #[cfg(test)]
    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                target TEXT NOT NULL,
                goal TEXT,
                baseline_metric REAL,
                best_metric REAL,
                current_iteration INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'running',
                config_json TEXT,
                started_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS iterations (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL REFERENCES sessions(id),
                iteration INTEGER NOT NULL,
                hypothesis TEXT NOT NULL,
                change_diff TEXT NOT NULL,
                metric_before REAL NOT NULL,
                metric_after REAL NOT NULL,
                improved INTEGER NOT NULL,
                kept INTEGER NOT NULL,
                duration_ms INTEGER NOT NULL,
                tokens_used INTEGER NOT NULL,
                error TEXT,
                timestamp TEXT NOT NULL,
                UNIQUE(session_id, iteration)
            );

            CREATE INDEX IF NOT EXISTS idx_iterations_session
                ON iterations(session_id);
            CREATE INDEX IF NOT EXISTS idx_sessions_status
                ON sessions(status);
            CREATE INDEX IF NOT EXISTS idx_sessions_target
                ON sessions(target);
            ",
        )?;

        debug!("History schema initialized");
        Ok(())
    }

    /// Create a new session and return its ID.
    pub fn create_session(
        &self,
        target: &str,
        goal: Option<&str>,
        config_json: Option<&str>,
    ) -> Result<String> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        self.conn.execute(
            "INSERT INTO sessions (id, target, goal, config_json, started_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, target, goal, config_json, now, now],
        )?;

        info!("Created session: {}", id);
        Ok(id)
    }

    /// Record an experiment iteration.
    pub fn record_iteration(&self, record: &ExperimentRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO iterations
             (id, session_id, iteration, hypothesis, change_diff,
              metric_before, metric_after, improved, kept,
              duration_ms, tokens_used, error, timestamp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                record.id,
                record.session_id,
                record.iteration,
                record.hypothesis,
                record.change_diff,
                record.metric_before,
                record.metric_after,
                record.improved as i32,
                record.kept as i32,
                record.duration_ms as i64,
                record.tokens_used,
                record.error,
                record.timestamp.to_rfc3339(),
            ],
        )?;

        // Update session
        self.conn.execute(
            "UPDATE sessions SET
                current_iteration = ?1,
                best_metric = CASE
                    WHEN best_metric IS NULL THEN ?2
                    WHEN ?2 > best_metric THEN ?2
                    ELSE best_metric
                END,
                updated_at = ?3
             WHERE id = ?4",
            params![
                record.iteration,
                record.metric_after,
                Utc::now().to_rfc3339(),
                record.session_id,
            ],
        )?;

        debug!("Recorded iteration {} for session {}", record.iteration, record.session_id);
        Ok(())
    }

    /// Update the session's baseline metric.
    pub fn set_baseline(&self, session_id: &str, metric: f64) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET baseline_metric = ?1, best_metric = ?1, updated_at = ?2
             WHERE id = ?3",
            params![metric, Utc::now().to_rfc3339(), session_id],
        )?;
        Ok(())
    }

    /// Update session status.
    pub fn set_status(&self, session_id: &str, status: &SessionStatus) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![status.to_string(), Utc::now().to_rfc3339(), session_id],
        )?;
        Ok(())
    }

    /// Get the last N iterations for a session.
    pub fn get_iterations(
        &self,
        session_id: &str,
        limit: u32,
    ) -> Result<Vec<ExperimentRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, iteration, hypothesis, change_diff,
                    metric_before, metric_after, improved, kept,
                    duration_ms, tokens_used, error, timestamp
             FROM iterations
             WHERE session_id = ?1
             ORDER BY iteration DESC
             LIMIT ?2",
        )?;

        let records = stmt
            .query_map(params![session_id, limit], |row| {
                Ok(ExperimentRecord {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    iteration: row.get(2)?,
                    hypothesis: row.get(3)?,
                    change_diff: row.get(4)?,
                    metric_before: row.get(5)?,
                    metric_after: row.get(6)?,
                    improved: row.get::<_, i32>(7)? != 0,
                    kept: row.get::<_, i32>(8)? != 0,
                    duration_ms: row.get::<_, i64>(9)? as u64,
                    tokens_used: row.get::<_, i32>(10)? as u32,
                    error: row.get(11)?,
                    timestamp: DateTime::parse_from_rfc3339(
                        &row.get::<_, String>(12)?,
                    )
                    .unwrap_or_default()
                    .with_timezone(&Utc),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    /// Get a session by ID.
    pub fn get_session(&self, session_id: &str) -> Result<Option<SessionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, target, goal, baseline_metric, best_metric,
                    current_iteration, status, started_at, updated_at
             FROM sessions WHERE id = ?1",
        )?;

        let result = stmt
            .query_row(params![session_id], |row| {
                Ok(SessionRecord {
                    id: row.get(0)?,
                    target: row.get(1)?,
                    goal: row.get(2)?,
                    baseline_metric: row.get(3)?,
                    best_metric: row.get(4)?,
                    current_iteration: row.get(5)?,
                    status: SessionStatus::from_str(&row.get::<_, String>(6)?),
                    started_at: DateTime::parse_from_rfc3339(&row.get::<_, String>(7)?)
                        .unwrap_or_default()
                        .with_timezone(&Utc),
                    updated_at: DateTime::parse_from_rfc3339(&row.get::<_, String>(8)?)
                        .unwrap_or_default()
                        .with_timezone(&Utc),
                })
            })
            .optional()?;

        Ok(result)
    }

    /// List sessions, optionally filtered by target.
    pub fn list_sessions(
        &self,
        target_filter: Option<&str>,
        limit: u32,
    ) -> Result<Vec<SessionRecord>> {
        let (query, filter_val);

        if let Some(target) = target_filter {
            query = "SELECT id, target, goal, baseline_metric, best_metric,
                            current_iteration, status, started_at, updated_at
                     FROM sessions WHERE target LIKE ?1
                     ORDER BY updated_at DESC LIMIT ?2";
            filter_val = format!("%{}%", target);
        } else {
            query = "SELECT id, target, goal, baseline_metric, best_metric,
                            current_iteration, status, started_at, updated_at
                     FROM sessions
                     ORDER BY updated_at DESC LIMIT ?2";
            filter_val = String::new();
        }

        let mut stmt = self.conn.prepare(query)?;

        let rows = if target_filter.is_some() {
            stmt.query_map(params![filter_val, limit], Self::map_session)?
        } else {
            stmt.query_map(params![filter_val, limit], Self::map_session)?
        };

        let sessions = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(sessions)
    }

    /// Find the most recent resumable session for a target.
    pub fn find_resumable_session(&self, target: &str) -> Result<Option<SessionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, target, goal, baseline_metric, best_metric,
                    current_iteration, status, started_at, updated_at
             FROM sessions
             WHERE target = ?1 AND status IN ('running', 'paused')
             ORDER BY updated_at DESC
             LIMIT 1",
        )?;

        let result = stmt
            .query_row(params![target], Self::map_session)
            .optional()?;

        Ok(result)
    }

    fn map_session(row: &rusqlite::Row) -> rusqlite::Result<SessionRecord> {
        Ok(SessionRecord {
            id: row.get(0)?,
            target: row.get(1)?,
            goal: row.get(2)?,
            baseline_metric: row.get(3)?,
            best_metric: row.get(4)?,
            current_iteration: row.get(5)?,
            status: SessionStatus::from_str(&row.get::<_, String>(6)?),
            started_at: DateTime::parse_from_rfc3339(&row.get::<_, String>(7)?)
                .unwrap_or_default()
                .with_timezone(&Utc),
            updated_at: DateTime::parse_from_rfc3339(&row.get::<_, String>(8)?)
                .unwrap_or_default()
                .with_timezone(&Utc),
        })
    }

    /// Get the default database path.
    pub fn default_path() -> std::path::PathBuf {
        let base = dirs::data_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        base.join("sia").join("history.db")
    }
}

/// Extension trait for optional query results.
trait OptionalExt<T> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error>;
}

impl<T> OptionalExt<T> for rusqlite::Result<T> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error> {
        match self {
            Ok(val) => Ok(Some(val)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_session_and_record() {
        let store = HistoryStore::open_memory().unwrap();

        let session_id = store
            .create_session("test.txt", Some("improve tests"), None)
            .unwrap();

        store.set_baseline(&session_id, 5.0).unwrap();

        let record = ExperimentRecord {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.clone(),
            iteration: 1,
            hypothesis: "Add more assertions".to_string(),
            change_diff: "+assert!(true)".to_string(),
            metric_before: 5.0,
            metric_after: 7.0,
            improved: true,
            kept: true,
            duration_ms: 1500,
            tokens_used: 200,
            error: None,
            timestamp: Utc::now(),
        };

        store.record_iteration(&record).unwrap();

        let iterations = store.get_iterations(&session_id, 10).unwrap();
        assert_eq!(iterations.len(), 1);
        assert_eq!(iterations[0].hypothesis, "Add more assertions");
        assert!(iterations[0].kept);

        let session = store.get_session(&session_id).unwrap().unwrap();
        assert_eq!(session.current_iteration, 1);
    }

    #[test]
    fn test_list_sessions() {
        let store = HistoryStore::open_memory().unwrap();

        store.create_session("src/main.rs", None, None).unwrap();
        store.create_session("src/lib.rs", None, None).unwrap();
        store.create_session("src/main.rs", None, None).unwrap();

        let all = store.list_sessions(None, 10).unwrap();
        assert_eq!(all.len(), 3);

        let filtered = store.list_sessions(Some("main"), 10).unwrap();
        assert_eq!(filtered.len(), 2);
    }
}
