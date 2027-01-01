//! Read-only observation of acknowledged desktop turns. The scheduler and
//! account-switch mutex are free as soon as the desktop has accepted a batch.
use super::*;

pub(super) fn summary(items: &[Report]) -> &'static str {
    if items.is_empty() {
        return "no_match";
    }
    if items
        .iter()
        .any(|r| matches!(r.state.as_str(), "running" | "monitor_unknown"))
    {
        return "monitoring";
    }
    if items.iter().all(|r| r.state == "completed") {
        return "batch_done";
    }
    if items
        .iter()
        .all(|r| matches!(r.state.as_str(), "completed" | "quota"))
    {
        return "quota_again";
    }
    if items.iter().all(|r| {
        matches!(
            r.state.as_str(),
            "completed" | "changed" | "queue_busy" | "duplicate"
        )
    }) {
        return "skipped";
    }
    if items.iter().all(|r| {
        !r.started
            && !r.submitted
            && matches!(
                r.state.as_str(),
                "queue_failed" | "open_failed" | "withdrawn" | "save_failed"
            )
    }) {
        return "delivery_failed";
    }
    if items.iter().all(|r| {
        r.started
            && matches!(
                r.state.as_str(),
                "completed" | "turn_failed" | "interrupted"
            )
    }) {
        return "task_failed";
    }
    "partial"
}

pub(in super::super) fn on_load(timer: &mut Timer) {
    timer.watching.retain(|thread, turn| {
        !turn.trim().is_empty()
            && uuid::Uuid::parse_str(thread).is_ok()
            && timer.recovery.iter().any(|r| {
                r.thread_id == *thread
                    && r.started
                    && matches!(r.state.as_str(), "running" | "monitor_unknown")
            })
    });
    if !timer.watching.is_empty() && !matches!(timer.status.as_str(), "recovering" | "restoring") {
        timer.status = "monitoring".to_owned();
        timer.last_event = timer.status.clone();
    }
}

// A second deferred item may become verifiable while another is still
// executing. Prune only terminal rows when starting the next handoff.
pub(in super::super) fn keep_running(timer: &mut Timer) {
    timer
        .recovery
        .retain(|r| timer.watching.contains_key(&r.thread_id));
    timer
        .recovery_titles
        .retain(|id, _| timer.watching.contains_key(id));
}

pub(super) fn register(timer: &mut Timer, running: Vec<Job>) -> &'static str {
    // A fast completion may have been recorded during a later handoff.
    // Do not re-arm a watch for a terminal row.
    for j in running {
        if timer.recovery.iter().any(|r| {
            r.thread_id == j.thread
                && r.started
                && matches!(r.state.as_str(), "running" | "monitor_unknown")
        }) {
            timer.watching.insert(j.thread, j.turn);
        }
    }
    let event = summary(&timer.recovery);
    timer.status = event.to_string();
    timer.last_event = event.to_string();
    timer.last_at = Utc::now().timestamp();
    event
}

fn observation(job: Option<&Job>, expected: &str, previous: Option<&str>) -> &'static str {
    match job {
        Some(j) if j.turn == expected && j.busy() => "running",
        Some(j) if j.turn == expected && j.ended.is_some() => {
            outcome(j).unwrap_or("monitor_unknown")
        }
        // A newly opened read client may still only see the prior, failed
        // turn. Keep observing; it is not a later user message.
        Some(j) if Some(j.turn.as_str()) == previous => "monitor_unknown",
        Some(j) if j.turn != expected => "unconfirmed",
        _ => "monitor_unknown",
    }
}

// Match both identifiers before recording an update. A late read must not
// rewrite a new recovery of the same conversation or trigger another send.
fn apply(timer: &mut Timer, thread: &str, turn: &str, state: &'static str) -> bool {
    if timer.watching.get(thread).map(String::as_str) != Some(turn) {
        return false;
    }
    let Some(item) = timer.recovery.iter_mut().find(|r| r.thread_id == thread) else {
        return false;
    };
    if item.state == state {
        return false;
    }
    item.set(state);
    trace_thread(thread, "monitor", state);
    if !matches!(state, "running" | "monitor_unknown") {
        timer.watching.remove(thread);
    }
    let event = summary(&timer.recovery);
    timer.last_event = event.into();
    timer.last_at = Utc::now().timestamp();
    if timer.status == "monitoring" {
        timer.status = event.into();
    }
    if timer.watching.is_empty() {
        log::info!("Codex recovery: batch outcome={event}");
    }
    true
}

async fn tick(s: &Scheduler) -> Duration {
    let turns: Vec<_> = {
        let timers = s.0.lock().unwrap();
        timers
            .iter()
            .flat_map(|(source, t)| {
                t.watching.iter().map(move |(thread, turn)| {
                    (
                        source.clone(),
                        (thread.clone(), turn.clone()),
                        t.attempted.get(thread).cloned(),
                    )
                })
            })
            .collect()
    };
    if turns.is_empty() {
        return Duration::from_secs(5);
    }
    let ids: Vec<_> = turns.iter().map(|(_, key, _)| key.clone()).collect();
    let local = history::tracked(&ids).await;
    // Most versions of Desktop support exact lookups. For older indexes or
    // startup lag, use a short-lived read client and never load a turn.
    let mut rpc = if ids.iter().any(|key| !local.contains_key(key)) {
        Client::connect().await.ok()
    } else {
        None
    };
    let mut updates = Vec::new();
    let mut busy = BTreeMap::new();
    let mut unread = false;
    for (source, key, previous) in turns {
        let (thread, turn) = &key;
        let job = match (local.get(&key), &mut rpc) {
            (Some(job), _) => Some(job.clone()),
            (None, Some(reader)) => latest(reader, thread).await.ok().flatten(),
            _ => None,
        };
        let state = observation(job.as_ref(), turn, previous.as_deref());
        if state == "running" {
            busy.insert(thread.clone(), turn.clone());
        }
        unread |= state == "monitor_unknown";
        updates.push((source, key, state));
    }
    if let Some(client) = rpc {
        client.close().await;
    }
    {
        let mut timers = s.0.lock().unwrap();
        let mut changed = false;
        for (source, (thread, turn), state) in updates {
            if let Some(t) = timers.get_mut(&source) {
                changed |= apply(t, &thread, &turn, state);
            }
        }
        if changed && save(&timers).is_err() {
            log::warn!("Codex recovery: unable to save observation");
        }
    }
    if unread && busy.is_empty() {
        return Duration::from_secs(30);
    }
    let deadlines = activity::deadlines(&busy).await;
    next_check(&deadlines, Utc::now().timestamp_millis()).0
}

pub(in super::super) fn start(s: Arc<Scheduler>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let delay = if sessions_enabled() {
                tick(&s).await
            } else {
                Duration::from_secs(5)
            };
            tokio::time::sleep(delay).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "11111111-1111-4111-a111-111111111111";
    const B: &str = "22222222-2222-4222-a222-222222222222";
    fn job(thread: &str, turn: &str) -> Job {
        Job {
            thread: thread.into(),
            turn: turn.into(),
            status: "inProgress".into(),
            ended: None,
            quota: false,
        }
    }
    fn report_for(id: &str, state: &str) -> Report {
        let mut r = Report::new(id, "checking");
        if matches!(state, "quota" | "turn_failed" | "interrupted") {
            r.set("running");
        }
        r.set(state);
        r
    }
    fn active() -> Timer {
        let mut t = Timer {
            recovery: vec![report_for(A, "running"), report_for(B, "running")],
            ..Default::default()
        };
        assert_eq!(
            register(&mut t, vec![job(A, "one"), job(B, "two")]),
            "monitoring"
        );
        t
    }
    #[test]
    fn long_task_survives_30_minutes_sleep_and_restart_without_blocking_another_result() {
        let mut t = active();
        assert!(apply(&mut t, B, "two", "completed"));
        let began = 11 * 3600 + 23 * 60 + 11;
        t.recovery[0].at = began;
        let mut current = job(A, "one");
        for elapsed in [1799, 1800, 1816, 2400, 3111] {
            let json = serde_json::to_vec(&t).unwrap();
            t = serde_json::from_slice(&json).unwrap();
            normalize(&mut t, true);
            if elapsed >= 1800 {
                current.status = "interrupted".into();
            }
            let s = observation(Some(&current), "one", None);
            assert_eq!(s, "running");
            assert!(!apply(&mut t, A, "one", s));
            assert_eq!(t.recovery[0].at, began);
            assert_eq!(t.recovery[1].state, "completed");
            assert_eq!(t.last_event, "monitoring");
            assert!(t.attempted.is_empty());
        }
        current.status = "failed".into();
        current.quota = true;
        current.ended = Some(began + 3112);
        assert!(apply(
            &mut t,
            A,
            "one",
            observation(Some(&current), "one", None)
        ));
        assert_eq!(t.last_event, "quota_again");
        assert_eq!(t.recovery[0].state, "quota");
        assert!(t.recovery[0].started && t.recovery[0].submitted);
        assert!(t.watching.is_empty());
        assert!(!apply(&mut t, A, "one", "completed"));
    }

    #[test]
    fn unknown_read_is_recoverable_and_late_or_unrelated_updates_are_ignored() {
        let mut t = active();
        assert!(apply(&mut t, A, "one", observation(None, "one", None)));
        assert_eq!(t.recovery[0].state, "monitor_unknown");
        assert_eq!(t.last_event, "monitoring");
        assert!(!apply(&mut t, A, "different", "completed"));
        assert_eq!(
            observation(Some(&quota_job(A, 100)), "one", Some("old")),
            "monitor_unknown"
        );
        assert_eq!(
            observation(Some(&job(A, "manual")), "one", Some("original")),
            "unconfirmed"
        );
        assert!(apply(&mut t, A, "one", "running"));
        assert!(apply(&mut t, A, "one", "completed"));
        assert!(apply(&mut t, B, "two", "completed"));
        assert_eq!(t.last_event, "batch_done");
        assert!(t.watching.is_empty());
        assert!(!apply(&mut t, B, "two", "quota"));
    }

    #[test]
    fn restart_mid_batch_keeps_accepted_receipt_and_does_not_replay_unsent_work() {
        let mut t = Timer::default();
        let plan = Plan {
            jobs: vec![quota_job(A, 100), quota_job(B, 101)],
            ..Default::default()
        };
        prepare_batch(&mut t, &plan, true);
        assert!(update_report(&mut t, &job(A, "confirmed-id"), "running"));
        let mut saved: Timer = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
        normalize(&mut saved, true);
        assert_eq!(saved.watching.len(), 1);
        assert_eq!(saved.watching[A], "confirmed-id");
        assert_eq!(saved.recovery[0].state, "running");
        assert_eq!(saved.recovery[1].state, "aborted");
        assert!(saved.deferred.is_empty());
        assert!(apply(&mut saved, A, "confirmed-id", "completed"));
        assert_eq!(saved.recovery[0].state, "completed");
        assert_eq!(saved.last_event, "partial");
    }

    #[test]
    fn late_handoff_does_not_lose_an_existing_watch_or_resurrect_a_finished_one() {
        let mut t = active();
        assert!(apply(&mut t, B, "two", "completed"));
        t.recovery_titles.insert(A.into(), "working".into());
        let plan = Plan {
            jobs: vec![quota_job(B, 200)],
            unread: vec![A.into()],
            ..Default::default()
        };
        prepare_batch(&mut t, &plan, true);
        assert_eq!(t.recovery.len(), 2);
        assert_eq!(t.watching[A], "one");
        assert_eq!(t.recovery_titles[A], "working");
        let next = job(B, "accepted-later");
        assert!(update_report(&mut t, &next, "running"));
        assert_eq!(t.watching.len(), 2);
        assert!(apply(&mut t, B, "accepted-later", "completed"));
        assert_eq!(register(&mut t, vec![next]), "monitoring");
        assert_eq!(t.watching.len(), 1);
        assert!(apply(&mut t, A, "one", "completed"));
        assert_eq!(t.last_event, "batch_done");
        assert!(t.watching.is_empty());
    }

    fn quota_job(id: &str, when: i64) -> Job {
        Job {
            status: "failed".into(),
            quota: true,
            ended: Some(when),
            ..job(id, "old")
        }
    }

    #[test]
    fn delivery_task_quota_and_manual_skip_are_distinct() {
        for (states, expected) in [
            (vec!["completed"], "batch_done"),
            (vec!["completed", "quota"], "quota_again"),
            (vec!["turn_failed"], "task_failed"),
            (vec!["interrupted", "completed"], "task_failed"),
            (vec!["withdrawn", "queue_failed"], "delivery_failed"),
            (vec!["duplicate", "queue_busy"], "skipped"),
            (vec!["changed", "completed"], "skipped"),
            (vec!["open_failed", "completed"], "partial"),
            (vec!["unconfirmed"], "partial"),
            (vec!["running", "completed"], "monitoring"),
            (vec!["quota", "monitor_unknown"], "monitoring"),
        ] {
            let reports: Vec<_> = states.iter().map(|s| report_for(A, s)).collect();
            assert_eq!(summary(&reports), expected, "{states:?}");
        }
    }

    #[test]
    fn no_turn_receipt_is_exported_or_inferred_for_older_timers() {
        let mut watched = active();
        watched.watching.insert(A.into(), "private-id".into());
        let mut ui = watched.clone();
        super::super::present(&mut ui, true);
        assert_eq!(ui.status, "monitoring");
        assert!(!serde_json::to_string(&ui).unwrap().contains("private-id"));
        let mut old: Timer = serde_json::from_value(json!({"last_event":"partial",
            "recovery":[{"thread_id":A,"state":"timeout","submitted":true,"started":true}]}))
        .unwrap();
        normalize(&mut old, true);
        assert!(old.watching.is_empty());
        assert_eq!(old.recovery[0].state, "timeout");
    }
}
