//! Secondary, read-only evidence for Codex Desktop's paginated local history.
//! It can nominate a thread, never authorize a queue write. The Desktop RPC
//! must still confirm its identity and exact failed turn before delivery.
use super::{activity, Job, QUOTA};
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::BTreeMap, path::Path};

const HISTORY: &str = "thread_history_1.sqlite";

const LATEST: &str = "SELECT t.turn_id, t.status, t.completed_at,
           CASE WHEN json_valid(t.error_json)
             THEN json_extract(t.error_json, '$.codexErrorInfo') END,
           t.rollout_end_ordinal IS NULL OR EXISTS (
             SELECT 1 FROM thread_items i
             WHERE i.thread_id=t.thread_id AND i.item_type='userMessage'
               AND i.rollout_ordinal>t.rollout_end_ordinal)
    FROM thread_turns t WHERE t.thread_id=?1
    ORDER BY t.rollout_ordinal DESC LIMIT 1";
const DESKTOP: &str = "SELECT updated_at FROM threads
    WHERE id=?1 AND archived=0 AND source='vscode' AND originator='Codex Desktop'
      AND model_provider='openai' AND thread_source='user' AND agent_path IS NULL
      AND attached_thread_parent_id IS NULL AND history_mode='paginated'
      AND NOT EXISTS (SELECT 1 FROM thread_spawn_edges WHERE child_thread_id=?1)";

// Use one matched pair. Mixing a copied state DB and a different history DB
// could resurrect a conversation that is no longer on this device.
struct Index {
    state: Connection,
    history: Connection,
}

impl Index {
    fn open(home: &Path) -> Option<Self> {
        let state = activity::databases(home)
            .into_iter()
            .find(|p| p.is_file())?;
        Self::pair(&state)
    }

    fn pair(state: &Path) -> Option<Self> {
        let history = state.with_file_name(HISTORY);
        if !history.is_file() {
            return None;
        }
        let state = activity::reader(state).ok()?;
        let history = activity::reader(&history).ok()?;
        // Older or future Codex schemas must leave the RPC path usable.
        state.prepare(DESKTOP).ok()?;
        history.prepare(LATEST).ok()?;
        Some(Self { state, history })
    }

    // The most recent turn is defined by rollout order, not completion time.
    // A user submission can be visible before its new turn has been indexed.
    fn latest(&self, id: &str) -> rusqlite::Result<Option<(Job, bool)>> {
        self.history
            .prepare_cached(LATEST)?
            .query_row([id], |row| {
                Ok((
                    Job {
                        thread: id.to_owned(),
                        turn: row.get(0)?,
                        status: row.get(1)?,
                        ended: row.get(2)?,
                        quota: row.get::<_, Option<String>>(3)?.as_deref() == Some(QUOTA),
                    },
                    row.get(4)?,
                ))
            })
            .optional()
    }

    // Read the exact successor we observed starting. A later manual turn
    // must never be attributed to a previously submitted recovery message.
    fn exact(&self, id: &str, turn: &str) -> rusqlite::Result<Option<Job>> {
        self.history
            .prepare_cached(
                "SELECT status, completed_at,
                    CASE WHEN json_valid(error_json)
                      THEN json_extract(error_json, '$.codexErrorInfo') END
                 FROM thread_turns WHERE thread_id=?1 AND turn_id=?2",
            )?
            .query_row(params![id, turn], |row| {
                Ok(Job {
                    thread: id.to_owned(),
                    turn: turn.to_owned(),
                    status: row.get(0)?,
                    ended: row.get(1)?,
                    quota: row.get::<_, Option<String>>(2)?.as_deref() == Some(QUOTA),
                })
            })
            .optional()
    }

    fn desktop(&self, home: &Path, id: &str) -> rusqlite::Result<Option<i64>> {
        let updated = self
            .state
            .prepare_cached(DESKTOP)?
            .query_row([id], |r| r.get(0))
            .optional()?;
        Ok(updated.filter(|_| activity::rollout(home, &self.state, id).is_some()))
    }

    fn candidates(
        &self,
        home: &Path,
        since: i64,
        now: i64,
    ) -> rusqlite::Result<BTreeMap<String, Job>> {
        // Avoid relying on threads.updated_at for failures. A long turn may
        // finish before the desktop refreshes the thread list timestamp.
        let mut stmt = self.history.prepare(
            "SELECT t.thread_id FROM thread_turns t
             WHERE ((t.status='failed' AND t.completed_at BETWEEN ?1 AND ?2)
                     OR t.status='inProgress')
               AND NOT EXISTS (SELECT 1 FROM thread_turns n
                   WHERE n.thread_id=t.thread_id AND n.rollout_ordinal>t.rollout_ordinal)",
        )?;
        let ids = stmt.query_map(params![since, now], |r| r.get::<_, String>(0))?;
        let mut found = BTreeMap::new();
        for id in ids {
            let id = id?;
            if uuid::Uuid::parse_str(&id).is_err() {
                continue;
            }
            let Some((job, newer_input)) = self.latest(&id)? else {
                continue;
            };
            if job.turn.trim().is_empty() {
                continue;
            }
            let Some(updated) = self.desktop(home, &id)? else {
                super::trace_thread(&id, "sqlite", "not_desktop_main");
                continue;
            };
            if (job.busy() && updated >= since) || (!newer_input && job.quota_in(since, now)) {
                found.insert(id, job);
            } else {
                super::trace_thread(
                    &id,
                    "sqlite",
                    if newer_input {
                        "newer_input_or_unfinished"
                    } else {
                        "not_latest_quota"
                    },
                );
            }
        }
        Ok(found)
    }

    fn verify(&self, home: &Path, expected: &Job) -> rusqlite::Result<Result<(), &'static str>> {
        let Some((current, newer_input)) = self.latest(&expected.thread)? else {
            // The optional index may not cover older rollout formats.
            return Ok(Ok(()));
        };
        if self.desktop(home, &expected.thread)?.is_none() {
            return Ok(Err("changed"));
        }
        if current.busy() {
            return Ok(Err("busy"));
        }
        if newer_input || current != *expected {
            return Ok(Err("changed"));
        }
        Ok(Ok(()))
    }
}

pub(super) async fn recent(since: i64) -> BTreeMap<String, Job> {
    tokio::task::spawn_blocking(move || {
        let home = crate::codex_config::get_codex_config_dir();
        let index = Index::open(&home)?;
        index
            .candidates(&home, since, chrono::Utc::now().timestamp())
            .ok()
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_else(|| {
        log::info!("Codex recovery: sqlite index unavailable, using desktop RPC");
        BTreeMap::new()
    })
}

pub(super) async fn tracked(turns: &[(String, String)]) -> BTreeMap<(String, String), Job> {
    let turns = turns.to_vec();
    tokio::task::spawn_blocking(move || {
        let home = crate::codex_config::get_codex_config_dir();
        let Some(index) = Index::open(&home) else {
            return BTreeMap::new();
        };
        turns
            .into_iter()
            .filter_map(|(thread, turn)| {
                let job = index.exact(&thread, &turn).ok()??;
                Some(((thread, turn), job))
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

pub(super) async fn verify(job: &Job) -> Result<(), &'static str> {
    let job = job.clone();
    tokio::task::spawn_blocking(move || {
        let home = crate::codex_config::get_codex_config_dir();
        let Some(index) = Index::open(&home) else {
            return Ok(());
        };
        index.verify(&home, &job).map_err(|_| "read_failed")?
    })
    .await
    .map_err(|_| "read_failed")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const ID: &str = "01010101-1111-4111-a111-111111111111";

    struct Fixture {
        state: Connection,
        history: Connection,
        dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let state = Connection::open(dir.path().join("state_5.sqlite")).unwrap();
            let history = Connection::open(dir.path().join(HISTORY)).unwrap();
            state.execute_batch(
                "PRAGMA journal_mode=WAL;
                CREATE TABLE threads(id TEXT PRIMARY KEY, rollout_path TEXT, updated_at INTEGER,
                    archived INTEGER DEFAULT 0, source TEXT DEFAULT 'vscode',
                    originator TEXT DEFAULT 'Codex Desktop', model_provider TEXT DEFAULT 'openai',
                    thread_source TEXT DEFAULT 'user', agent_path TEXT, attached_thread_parent_id TEXT,
                    history_mode TEXT DEFAULT 'paginated');
                CREATE TABLE thread_spawn_edges(child_thread_id TEXT);"
            ).unwrap();
            history
                .execute_batch(
                    "PRAGMA journal_mode=WAL;
                CREATE TABLE thread_turns(thread_id TEXT,turn_id TEXT,rollout_ordinal INTEGER,
                    status TEXT,completed_at INTEGER,error_json TEXT,rollout_end_ordinal INTEGER);
                CREATE TABLE thread_items(thread_id TEXT,item_type TEXT,rollout_ordinal INTEGER);",
                )
                .unwrap();
            fs::create_dir(dir.path().join("sessions")).unwrap();
            let f = Self {
                state,
                history,
                dir,
            };
            f.add(ID, 1000);
            f
        }
        fn add(&self, id: &str, end: i64) {
            let file = self
                .dir
                .path()
                .join("sessions")
                .join(format!("rollout-test-{id}.jsonl"));
            fs::write(&file, "no conversation text needed").unwrap();
            self.state
                .execute(
                    "INSERT INTO threads(id,rollout_path,updated_at) VALUES(?1,?2,?3)",
                    params![id, file.to_string_lossy(), end],
                )
                .unwrap();
            self.history.execute(
                r#"INSERT INTO thread_turns VALUES(?1,'original',1,'failed',?2,'{"codexErrorInfo":"usageLimitExceeded"}',8)"#,
                params![id,end],
            ).unwrap();
        }
        fn index(&self) -> Index {
            Index::pair(&self.dir.path().join("state_5.sqlite")).unwrap()
        }
        fn recent(&self) -> BTreeMap<String, Job> {
            self.index().candidates(self.dir.path(), 400, 1000).unwrap()
        }
    }

    #[test]
    fn real_read_only_wal_queries_find_recent_failures_even_when_thread_timestamps_lag() {
        let f = Fixture::new();
        let second = "02020202-2222-4222-a222-222222222222";
        f.add(second, 400);
        f.state
            .execute("UPDATE threads SET updated_at=1", [])
            .unwrap();
        let index = f.index();
        assert!(index.state.execute("DELETE FROM threads", []).is_err());
        assert!(index
            .history
            .execute("DELETE FROM thread_turns", [])
            .is_err());
        let found = f.recent();
        assert_eq!(found.len(), 2);
        assert_eq!(found[ID].ended, Some(1000));
        assert_eq!(found[second].ended, Some(400));
        assert_eq!(index.verify(f.dir.path(), &found[ID]).unwrap(), Ok(()));
        assert!(index.candidates(f.dir.path(), 401, 999).unwrap().is_empty());
    }

    #[test]
    fn exact_turn_tracking_does_not_mistake_a_later_manual_completion_for_recovery() {
        let f = Fixture::new();
        f.history
            .execute(
                "INSERT INTO thread_turns VALUES(?1,'manual',9,'completed',5000,NULL,12)",
                [ID],
            )
            .unwrap();
        let index = f.index();
        let old = index.exact(ID, "original").unwrap().unwrap();
        assert!(old.quota_in(1, 5000));
        assert_eq!(
            index.exact(ID, "manual").unwrap().unwrap().status,
            "completed"
        );
        assert!(index.exact(ID, "unknown").unwrap().is_none());
        assert!(index.exact("another-thread", "original").unwrap().is_none());
        assert_eq!(index.verify(f.dir.path(), &old).unwrap(), Err("changed"));
    }

    #[test]
    fn unavailable_or_incompatible_db_is_optional_and_never_created() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state_5.sqlite");
        assert!(Index::pair(&state).is_none());
        assert!(!state.exists());
        assert!(!dir.path().join(HISTORY).exists());
        let f = Fixture::new();
        f.history.execute("DROP TABLE thread_items", []).unwrap();
        assert!(Index::pair(&f.dir.path().join("state_5.sqlite")).is_none());
    }

    #[test]
    fn rules_reject_other_errors_and_unfinished_or_malformed_turns() {
        let f = Fixture::new();
        for e in [
            "not json",
            r#"{"message":"usageLimitExceeded"}"#,
            r#"{"codexErrorInfo":"other"}"#,
            r#"{"codexErrorInfo":"rateLimitExceeded"}"#,
            r#"{"codexErrorInfo":{"httpError":{}}}"#,
        ] {
            f.history
                .execute("UPDATE thread_turns SET error_json=?1", [e])
                .unwrap();
            assert!(f.recent().is_empty());
        }
        f.history.execute_batch(
            r#"UPDATE thread_turns SET error_json='{"codexErrorInfo":"usageLimitExceeded"}', rollout_end_ordinal=NULL;"#
        ).unwrap();
        assert!(f.recent().is_empty());
        f.history
            .execute(
                "UPDATE thread_turns SET rollout_end_ordinal=8,turn_id=' '",
                [],
            )
            .unwrap();
        assert!(f.recent().is_empty());
    }

    #[test]
    fn archived_subagent_attached_and_untrusted_paths_are_not_candidates() {
        let f = Fixture::new();
        let original = f.recent().remove(ID).unwrap();
        for change in [
            "archived=1",
            "source='cli'",
            "originator='other'",
            "model_provider='custom'",
            "thread_source='subagent'",
            "agent_path='worker'",
            "attached_thread_parent_id='parent'",
            "rollout_path='../../../a.jsonl'",
            "history_mode='legacy'",
        ] {
            f.state
                .execute(&format!("UPDATE threads SET {change}"), [])
                .unwrap();
            assert!(f.recent().is_empty(), "{change}");
            f.state.execute("DELETE FROM threads", []).unwrap();
            f.history.execute("DELETE FROM thread_turns", []).unwrap();
            f.add(ID, 1000);
        }
        f.state
            .execute("INSERT INTO thread_spawn_edges VALUES(?1)", [ID])
            .unwrap();
        assert!(f.recent().is_empty());
        assert_eq!(
            f.index().verify(f.dir.path(), &original).unwrap(),
            Err("changed")
        );
    }

    #[test]
    fn rollout_order_wins_over_end_time_and_manual_input_blocks_a_second_send() {
        let f = Fixture::new();
        let job = f.recent().remove(ID).unwrap();
        f.history
            .execute("INSERT INTO thread_items VALUES(?1,'userMessage',9)", [ID])
            .unwrap();
        assert!(f.recent().is_empty());
        assert_eq!(
            f.index().verify(f.dir.path(), &job).unwrap(),
            Err("changed")
        );
        f.history
            .execute(
                "INSERT INTO thread_turns VALUES(?1,'new',10,'inProgress',NULL,NULL,NULL)",
                [ID],
            )
            .unwrap();
        assert!(f.recent()[ID].busy());
        assert_eq!(f.index().verify(f.dir.path(), &job).unwrap(), Err("busy"));
        f.history.execute("UPDATE thread_turns SET status='completed',completed_at=999,rollout_end_ordinal=12 WHERE turn_id='new'",[]).unwrap();
        assert!(f.recent().is_empty());
        assert_eq!(
            f.index().verify(f.dir.path(), &job).unwrap(),
            Err("changed")
        );
    }
}
