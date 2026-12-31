//! Read-only hints for active Codex Desktop turns. A wake time is never
//! evidence that it is safe to quit. The desktop scan makes that decision.
use super::*;
use crate::codex_state_db::{codex_state_db_is_lockable, codex_state_db_paths};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const TAIL: u64 = 256 * 1024;
const MAX_SLEEP_MS: i64 = 12 * 60 * 60 * 1000;

pub(super) fn databases(home: &Path) -> Vec<PathBuf> {
    let config = std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    codex_state_db_paths(home, &config)
        .into_iter()
        .rev()
        .filter(|p| codex_state_db_is_lockable(p))
        .collect()
}

pub(super) fn reader(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(400))?;
    Ok(db)
}

pub(super) fn rollout(home: &Path, db: &Connection, thread: &str) -> Option<PathBuf> {
    let path: String = db
        .query_row(
            "SELECT rollout_path FROM threads WHERE id=?1 AND archived=0",
            [thread],
            |r| r.get(0),
        )
        .ok()?;
    let path = PathBuf::from(path);
    if !path.is_absolute() || uuid::Uuid::parse_str(thread).is_err() {
        return None;
    }
    let root = home.join("sessions").canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    (path.starts_with(root)
        && path
            .file_name()?
            .to_str()?
            .ends_with(&format!("-{thread}.jsonl"))
        && path.is_file())
    .then_some(path)
}

fn read_tail(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.take(TAIL).read_to_end(&mut buf).ok()?;
    if start > 0 {
        let line = buf.iter().position(|&x| x == b'\n')?;
        buf.drain(..=line);
    }
    Some(buf)
}

#[derive(Deserialize)]
struct Event {
    timestamp: String,
    #[serde(rename = "type")]
    kind: String,
    payload: Call,
}

#[derive(Deserialize)]
struct Call {
    #[serde(rename = "type")]
    kind: String,
    call_id: String,
    name: Option<String>,
    namespace: Option<String>,
    arguments: Option<String>,
    internal_chat_message_metadata_passthrough: Option<TurnRef>,
}

#[derive(Deserialize)]
struct TurnRef {
    turn_id: String,
}

fn wake_time(tail: &[u8], turn: &str, now_ms: i64) -> Option<i64> {
    if turn.is_empty() {
        return None;
    }
    let mut pending = None;
    for bytes in tail.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(bytes) else {
            continue;
        };
        if !line.contains("\"function_call") {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Event>(line) else {
            continue;
        };
        let call = event.payload;
        if event.kind != "response_item" || call.call_id.is_empty() {
            continue;
        }
        if call.kind == "function_call_output" {
            if pending.as_ref().is_some_and(|(id, _)| id == &call.call_id) {
                pending = None;
            }
            continue;
        }
        if call.kind != "function_call"
            || call.namespace.as_deref() != Some("clock")
            || call.name.as_deref() != Some("sleep")
            || call
                .internal_chat_message_metadata_passthrough
                .as_ref()
                .is_none_or(|meta| meta.turn_id != turn)
        {
            continue;
        }
        let args: Value = serde_json::from_str(call.arguments.as_deref()?).ok()?;
        let duration = args["duration_ms"].as_i64()?;
        let start = chrono::DateTime::parse_from_rfc3339(&event.timestamp)
            .ok()?
            .timestamp_millis();
        if !(1..=MAX_SLEEP_MS).contains(&duration) || start > now_ms {
            return None;
        }
        pending = Some((call.call_id, start.checked_add(duration)?));
    }
    pending
        .map(|(_, deadline)| deadline)
        .filter(|&end| end > now_ms)
}

fn hints(home: &Path, live: &BTreeMap<String, String>, now_ms: i64) -> Vec<i64> {
    let dbs: Vec<_> = databases(home)
        .iter()
        .filter_map(|p| reader(p).ok())
        .collect();
    live.iter()
        .filter_map(|(thread, turn)| {
            let path = dbs.iter().find_map(|db| rollout(home, db, thread))?;
            wake_time(&read_tail(&path)?, turn, now_ms)
        })
        .collect()
}

pub(super) async fn deadlines(live: &BTreeMap<String, String>) -> Vec<i64> {
    if live.is_empty() {
        return Vec::new();
    }
    let live = live.clone();
    tokio::task::spawn_blocking(move || {
        hints(
            &crate::codex_config::get_codex_config_dir(),
            &live,
            Utc::now().timestamp_millis(),
        )
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(ts: &str, turn: &str, id: &str, output: bool, duration: i64) -> String {
        let kind = if output {
            "function_call_output"
        } else {
            "function_call"
        };
        let payload = if output {
            json!({"type":kind,"call_id":id})
        } else {
            json!({"type":kind,"call_id":id,"name":"sleep","namespace":"clock",
                "arguments":serde_json::to_string(&json!({"duration_ms":duration})).unwrap(),
                "internal_chat_message_metadata_passthrough":{"turn_id":turn}})
        };
        serde_json::to_string(&json!({"timestamp":ts,"type":"response_item","payload":payload}))
            .unwrap()
    }

    #[test]
    fn finds_pending_sleep_deadline_for_the_current_turn() {
        let now = 1_700_000_000_000_i64;
        let start = chrono::DateTime::from_timestamp_millis(now - 2_000)
            .unwrap()
            .to_rfc3339();
        let tail = call(&start, "turn", "call", false, 10_000);
        assert_eq!(wake_time(tail.as_bytes(), "turn", now), Some(now + 8_000));
        assert_eq!(wake_time(tail.as_bytes(), "other", now), None);
    }

    #[test]
    fn completed_or_expired_sleep_is_not_a_live_deadline() {
        let now = 1_700_000_000_000_i64;
        let start = chrono::DateTime::from_timestamp_millis(now - 2_000)
            .unwrap()
            .to_rfc3339();
        let completed = format!(
            "{}\n{}",
            call(&start, "turn", "call", false, 10_000),
            call(&start, "turn", "call", true, 0)
        );
        assert_eq!(wake_time(completed.as_bytes(), "turn", now), None);
        let expired = call(&start, "turn", "call", false, 1_000);
        assert_eq!(wake_time(expired.as_bytes(), "turn", now), None);
    }

    #[test]
    fn skips_unrelated_output_and_uses_the_new_sleep_after_an_early_wake() {
        let now = 1_700_000_000_000_i64;
        let start = chrono::DateTime::from_timestamp_millis(now - 2_000)
            .unwrap()
            .to_rfc3339();
        let tail = [
            call(&start, "turn", "first", false, 50_000),
            call(&start, "turn", "first", true, 0),
            call(&start, "turn", "next", false, 12_000),
            call(&start, "turn", "unrelated", true, 0),
            "{".to_owned(),
        ]
        .join("\n");
        assert_eq!(wake_time(tail.as_bytes(), "turn", now), Some(now + 10_000));
        for duration in [0, -1, MAX_SLEEP_MS + 1] {
            let tail = call(&start, "turn", "invalid", false, duration);
            assert_eq!(wake_time(tail.as_bytes(), "turn", now), None);
        }
    }

    #[test]
    fn bounded_rollout_lookup_checks_the_thread_and_session_root() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let thread = uuid::Uuid::new_v4().to_string();
        let sessions = home.join("sessions");
        std::fs::create_dir(&sessions).unwrap();
        let name = format!("rollout-test-{thread}.jsonl");
        let file = sessions.join(&name);
        let outside = home.join(&name);
        let wrong = sessions.join("rollout-other.jsonl");
        let now = 1_700_000_000_000_i64;
        let start = chrono::DateTime::from_timestamp_millis(now)
            .unwrap()
            .to_rfc3339();
        let event = call(&start, "turn", "pending", false, 147_000);
        std::fs::write(&file, format!("{}\n{event}\n", "x".repeat(TAIL as usize))).unwrap();
        std::fs::write(&outside, &event).unwrap();
        std::fs::write(&wrong, &event).unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT, archived INTEGER)",
            [],
        )
        .unwrap();
        for path in [&outside, &wrong, &file] {
            db.execute(
                "INSERT OR REPLACE INTO threads VALUES (?1, ?2, 0)",
                [&thread, &path.to_string_lossy().into_owned()],
            )
            .unwrap();
            let selected = rollout(home, &db, &thread);
            if path == &file {
                let tail = read_tail(&selected.unwrap()).unwrap();
                assert_eq!(tail.len(), event.len() + 1);
                assert_eq!(wake_time(&tail, "turn", now), Some(now + 147_000));
            } else {
                assert!(selected.is_none());
            }
        }
        db.execute("UPDATE threads SET archived=1", []).unwrap();
        assert!(rollout(home, &db, &thread).is_none());
    }
}
