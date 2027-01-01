//! A scheduled message uses the desktop queue and keeps its own receipt.
//! Only the idle-switch path can change the direct account or request exit.
use super::*;

#[path = "idle_switch.rs"]
mod idle_switch;

// Only identifiers and turn metadata. A write may survive the process that
// requested it, so persist the client ID before contacting the native queue.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in super::super) enum Guard {
    Waiting {
        due: i64,
        turn: String,
        user: Option<String>,
    },
    Skipped {
        due: i64,
    },
    Claimed {
        job: Job,
        message: String,
    },
}

pub(in super::super) fn on_load(t: &mut Timer) {
    if t.status == "timed_switching" {
        t.status = "standby".into();
        if let Some(r) = &mut t.scheduled {
            if r.state == "timed_switching" {
                r.set("checking");
            }
        }
    }
    if matches!(t.scheduled_guard, Some(Guard::Claimed { .. })) {
        if let Some(r) = &mut t.scheduled {
            if matches!(r.state.as_str(), "submitting" | "submitted") {
                r.set("unconfirmed");
            }
        }
    }
}

pub(in super::super) fn settings_changed(t: &mut Timer, new: &Options) -> Result<(), String> {
    let old = &t.options;
    if new.conversation == old.conversation {
        let same = new.prompt == old.prompt && new.send_once == old.send_once;
        if matches!(t.scheduled_guard, Some(Guard::Claimed { .. })) {
            // Do not let a late receipt consume a replacement instruction.
            if !same {
                return Err(
                    "上次排队的指令尚未确认。请先核对桌面会话，或改回临时消息后再设置新指令".into(),
                );
            }
            return Ok(());
        }
        if same && new.enabled == old.enabled {
            return Ok(());
        }
    }
    end_wait(t);
    t.scheduled_guard = None;
    Ok(())
}

pub(in super::super) fn end_wait(t: &mut Timer) {
    if matches!(t.scheduled_guard, Some(Guard::Waiting { .. })) {
        t.scheduled_guard = None;
        if let Some(r) = &mut t.scheduled {
            if matches!(
                r.state.as_str(),
                "waiting_idle"
                    | "switch_waiting"
                    | "idle_unknown"
                    | "timed_switching"
                    | "switch_blocked"
            ) {
                r.set("changed");
            }
        }
    }
}

pub(super) fn active_account(s: &Scheduler, id: &str) -> bool {
    // A timer also works without opting into account rotation. The independent
    // live login check is mandatory, even without a managed direct card.
    sessions_enabled()
        && !crate::mode::current::is_proxy(&AppType::Codex)
        && rotation::Pool::read(s).is_ok_and(|pool| pool.current.as_deref().is_none_or(|v| v == id))
        && s.0
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|timer| timer.options.enabled && !timer.options.conversation.is_empty())
}

fn mark(t: &mut Timer, state: &'static str) {
    let thread = &t.options.conversation;
    if t.scheduled.as_ref().is_none_or(|r| r.thread_id != *thread) {
        t.scheduled = Some(Report::new(thread, state));
    }
    if let Some(r) = &mut t.scheduled {
        r.set(state);
    }
    trace_thread(thread, "scheduled", state);
}

fn store(s: &Scheduler, id: &str, update: impl FnOnce(&mut Timer)) -> Result<(), &'static str> {
    let mut map = s.0.lock().unwrap();
    let t = map.get_mut(id).ok_or("aborted")?;
    update(t);
    save(&map).map_err(|_| "save_failed")
}

pub(super) fn claim(t: &mut Timer, job: &Job, message: &str) -> Result<(), &'static str> {
    if !t.options.enabled
        || t.options.conversation != job.thread
        || !matches!(&t.scheduled_guard, Some(Guard::Waiting { due, turn, .. }) if *due == t.due && *turn == job.turn)
    {
        return Err("aborted");
    }
    t.scheduled_guard = Some(Guard::Claimed {
        job: job.clone(),
        message: message.to_owned(),
    });
    mark(t, "submitting");
    Ok(())
}

pub(super) fn submitted(s: &Scheduler, id: &str) {
    if store(s, id, |t| mark(t, "submitted")).is_err() {
        log::warn!("Codex scheduled: could not persist queue receipt");
    }
}

pub(in super::super) fn unresolved(s: &Scheduler, id: &str) -> bool {
    s.0.lock()
        .unwrap()
        .get(id)
        .is_some_and(|t| matches!(t.scheduled_guard, Some(Guard::Claimed { .. })))
}

fn confirm(t: &mut Timer, started: &Job, now: i64) {
    mark(t, "running");
    if let Some(result) = outcome(started) {
        mark(t, result);
    }
    t.scheduled_guard = None;
    // Preserve a newer reset already reported by the quota service. This
    // fallback only covers the gap until it reports the new window.
    if t.due <= now {
        t.due = now + 18010;
    }
    if t.options.send_once {
        t.options.send_once = false;
        t.options.switch_when_idle = false;
        t.options.conversation.clear();
        t.options.prompt = "hi".to_owned();
        t.options.model.clear();
        t.options.effort.clear();
        t.send_revision = t.send_revision.wrapping_add(1);
    }
}

// A missing reply is not an invitation to enqueue twice. The same client ID
// may become visible later, including after a restart. This is a read-only
// reconciliation; it never starts or withdraws a desktop task.
pub(in super::super) async fn reconcile(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
) -> (&'static str, i64) {
    let Some(Guard::Claimed { job, message }) =
        s.0.lock()
            .unwrap()
            .get(id)
            .and_then(|t| t.scheduled_guard.clone())
    else {
        return ("armed", 30);
    };
    let Ok(_lock) = s.1.try_lock() else {
        return ("standby", 15);
    };
    if !active_account(s, id) || !desktop::matches_account(m, id).await {
        return ("identity", 90);
    }
    if let Ok(mut client) = Client::connect_queue().await {
        if let Ok(Some(started)) = confirmed_start(&mut client, &job, &message, 10).await {
            if store(s, id, |t| confirm(t, &started, Utc::now().timestamp())).is_ok() {
                return ("sent", 30);
            }
            return ("error", 120);
        }
    }
    ("review", 300)
}

async fn snapshot(
    reader: &mut impl Reader,
    thread: &str,
) -> Result<(Job, Option<String>), &'static str> {
    let data = reader
        .request(
            "thread/turns/list",
            json!({
                "threadId":thread,"limit":1,"sortDirection":"desc","itemsView":"summary","deferImages":true
            }),
        )
        .await
        .map_err(|_| "read_failed")?;
    let turn = data["data"]
        .as_array()
        .and_then(|v| v.first())
        .ok_or("read_failed")?;
    let job = Job::parse(thread, turn).ok_or("read_failed")?;
    let user = turn["items"].as_array().and_then(|items| {
        items
            .iter()
            .rev()
            .find(|i| i["type"] == "userMessage")
            .and_then(|item| item["id"].as_str())
            .map(str::to_owned)
    });
    Ok((job, user))
}

fn prepare(t: &mut Timer, job: &Job, user: Option<String>, due: i64) -> Result<(), &'static str> {
    if t.due != due || !t.options.enabled || t.options.conversation != job.thread {
        return Err("aborted");
    }
    match &t.scheduled_guard {
        Some(Guard::Claimed { .. }) => return Err("unconfirmed"),
        Some(Guard::Skipped { due: old }) if *old == due => return Err("duplicate"),
        Some(Guard::Waiting {
            due: old,
            turn,
            user: last,
        }) if *old == due => {
            // An idle transition on the original turn is fine. A new turn
            // or manual follow-up while waiting supersedes this instruction.
            if *turn != job.turn || *last != user {
                return Err("changed");
            }
        }
        _ => {
            t.scheduled = Some(Report::new(&job.thread, "checking"));
            t.scheduled_guard = Some(Guard::Waiting {
                due,
                turn: job.turn.clone(),
                user,
            });
        }
    }
    if job.busy() {
        return Err("waiting_idle");
    }
    if !matches!(job.status.as_str(), "completed" | "failed" | "interrupted") {
        return Err("read_failed");
    }
    Ok(())
}

fn failed(t: &mut Timer, reason: &'static str) -> (&'static str, i64) {
    // After an actual write, only an explicit rejection or a confirmed
    // withdrawal is known not to have started work. Keep other claims.
    if let Some(Guard::Claimed { job, .. }) = &t.scheduled_guard {
        if matches!(reason, "queue_failed" | "withdrawn" | "open_failed") {
            if t.attempted.get(&job.thread) == Some(&job.turn) {
                t.attempted.remove(&job.thread);
            }
            t.scheduled_guard = Some(Guard::Skipped { due: t.due });
        }
        mark(t, reason);
        return ("review", 300);
    }
    if t.scheduled_guard.is_none() || t.scheduled.as_ref().is_some_and(|r| r.started) {
        t.scheduled = None;
    }
    // A provider change can succeed while updating the default account
    // fails. Do not let the next poll take the already-active shortcut and
    // send a message despite that failed handoff.
    if matches!(
        reason,
        "changed" | "queue_busy" | "duplicate" | "default_failed"
    ) {
        t.scheduled_guard = Some(Guard::Skipped { due: t.due });
    }
    let state = if reason == "busy" {
        "waiting_idle"
    } else {
        reason
    };
    mark(t, state);
    match state {
        "waiting_idle" => ("waiting_idle", 15),
        "switch_waiting" => ("switch_waiting", 15),
        "idle_unknown" => ("idle_unknown", 30),
        "switch_blocked" => ("switch_blocked", 90),
        "quota_changed" => ("standby", 30),
        "switch_failed" | "default_failed" | "restart_failed" => ("review", 120),
        "account_failed" | "unverified" => ("identity", 90),
        "changed" | "queue_busy" | "duplicate" => ("review", 300),
        _ => ("error", 120),
    }
}

async fn deliver(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    o: &Options,
    due: i64,
) -> Result<Job, &'static str> {
    let expected = m
        .chatgpt_account_id_for_account(id)
        .await
        .map_err(|_| "account_failed")?;
    // The summary's deferImages field and queue writes both require
    // experimentalApi. Keep the same session for the final turn recheck.
    let mut client = Client::connect_queue().await.map_err(|_| "queue_failed")?;
    let (job, user) = snapshot(&mut client, &o.conversation).await?;
    {
        let mut map = s.0.lock().unwrap();
        prepare(map.get_mut(id).ok_or("aborted")?, &job, user, due)?;
    }
    let mut batch = Batch {
        scheduler: s,
        source: id,
        target: id,
        expected: &expected,
        trigger: Trigger::Scheduled { prompt: &o.prompt },
        opened: false,
    };
    batch.dispatch_with_client(&job, client).await
}

pub(in super::super) async fn send(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    o: &Options,
    due: i64,
) -> (&'static str, i64) {
    if s.0.lock().unwrap().get(id).is_some_and(
        |t| matches!(t.scheduled_guard, Some(Guard::Skipped { due: old }) if old == due),
    ) {
        return ("review", 300);
    }
    // Busy sessions are polled by the scheduler. Never sleep with the
    // account-switch lock held, or block unrelated temporary requests.
    let Ok(_lock) = s.1.try_lock() else {
        return ("standby", 15);
    };
    let result = if active_account(s, id) {
        if !desktop::matches_account(m, id).await {
            return ("identity", 90);
        }
        deliver(s, m, id, o, due).await
    } else if o.switch_when_idle {
        idle_switch::run(s, m, id, o, due).await
    } else {
        return ("identity", 90);
    };
    let mut status = ("sent", 30);
    if store(s, id, |t| match result {
        Ok(started) => confirm(t, &started, Utc::now().timestamp()),
        Err(reason) => status = failed(t, reason),
    })
    .is_err()
    {
        log::warn!("Codex scheduled: could not persist handoff outcome");
        return ("error", 120);
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREAD: &str = "11111111-1111-4111-a111-111111111111";

    fn timer() -> Timer {
        Timer {
            due: 100,
            options: Options {
                enabled: true,
                conversation: THREAD.into(),
                prompt: "do this once".into(),
                send_once: true,
                model: "old-cli".into(),
                effort: "high".into(),
                resume: "22222222-2222-4222-a222-222222222222".into(),
                resume_prompt: "keep this".into(),
                ..Default::default()
            },
            last_event: "partial".into(),
            last_at: 51,
            recovery: vec![Report::new("other", "timeout")],
            ..Default::default()
        }
    }

    fn original() -> Job {
        Job {
            thread: THREAD.into(),
            turn: "original".into(),
            status: "completed".into(),
            ended: Some(90),
            quota: false,
        }
    }

    fn started() -> Job {
        Job {
            turn: "new".into(),
            status: "inProgress".into(),
            ended: None,
            ..original()
        }
    }

    fn reloaded(t: &Timer) -> Timer {
        let mut saved: Timer = serde_json::from_slice(&serde_json::to_vec(t).unwrap()).unwrap();
        normalize(&mut saved, true);
        saved
    }

    fn claimed() -> Timer {
        let mut t = timer();
        prepare(&mut t, &original(), None, 100).unwrap();
        let mut map = Timers::from([("source".into(), t)]);
        super::super::claim(&mut map, "source", &original(), Some("mine")).unwrap();
        map.remove("source").unwrap()
    }

    #[test]
    fn legacy_targets_repeat_and_only_temporary_messages_accept_model_overrides() {
        let mut old: Timer = serde_json::from_value(json!({
            "options":{"enabled":true,"conversation":THREAD,"prompt":"continue","effort":"obsolete"}
        }))
        .unwrap();
        normalize(&mut old, true);
        assert!(!old.options.send_once);
        assert!(validate(&old.options, TimerScope::Send).is_ok());
        old.options.conversation.clear();
        assert!(validate(&old.options, TimerScope::Send).is_err());
        old.options.effort.clear();
        old.options.send_once = true;
        assert!(validate(&old.options, TimerScope::Send).is_err());
        assert!(validate(&old.options, TimerScope::Switch).is_ok());
        normalize(&mut old, true);
        assert!(!old.options.send_once);
    }

    #[test]
    fn scheduled_message_uses_original_desktop_with_its_own_prompt_and_no_rotation() {
        let t = timer();
        assert!(!t.options.rotate && !t.options.restart && !t.options.proceed);
        let send = Trigger::Scheduled {
            prompt: &t.options.prompt,
        };
        assert_eq!(send.prompt(), "do this once");
        assert!(send.verify_desktop());
        let switch = Trigger::Switch {
            prompt: &t.options.resume_prompt,
            auto: false,
        };
        assert_eq!(switch.prompt(), "keep this");
        assert!(!switch.verify_desktop());
        let mut timer = t;
        prepare(&mut timer, &original(), None, 100).unwrap();
        assert!(timer.options.send_once);
        assert_eq!(timer.due, 100);
    }

    #[test]
    fn one_shot_switches_to_background_hi_only_on_a_matching_start() {
        let mut t = claimed();
        mark(&mut t, "submitted");
        let receipt = t.scheduled.as_ref().unwrap();
        assert!(receipt.submitted && !receipt.started);
        assert!(t.options.send_once && t.options.conversation == THREAD);
        assert_eq!(t.due, 100);
        assert!(t.options.enabled);
        let mut page = json!({"data":[
            {"id":"new","status":"inProgress","startedAt":122,"items":[{"type":"userMessage","clientId":"manual"}]},
            {"id":"original"}
        ]});
        assert_eq!(observed(&original(), &page, "mine"), Err("changed"));
        page["data"][0]["items"][0]["clientId"] = json!("mine");
        let job = observed(&original(), &page, "mine").unwrap().unwrap();
        confirm(&mut t, &job, 122);
        let saved = reloaded(&t);
        assert!(saved
            .scheduled
            .as_ref()
            .is_some_and(|r| r.started && r.submitted && r.thread_id == THREAD));
        assert!(saved.scheduled_guard.is_none());
        assert_eq!(saved.send_revision, 1);
        assert!(saved.options.enabled && !saved.options.send_once);
        assert!(saved.options.conversation.is_empty());
        assert_eq!(saved.options.prompt, "hi");
        assert!(saved.options.model.is_empty() && saved.options.effort.is_empty());
        assert_eq!(saved.options.resume_prompt, "keep this");
        assert_eq!(saved.options.resume, timer().options.resume);
        assert_eq!((saved.last_event.as_str(), saved.last_at), ("partial", 51));
        assert_eq!(saved.recovery[0].state, "timeout");
        assert_eq!(saved.due, 18132);
        assert!(!should_send(saved.due, 123, 0., 5.));
        assert!(should_send(saved.due, 18133, 0., 5.));
        assert!(is_recovery_event(&saved.last_event));
        for state in ["waiting_idle", "review", "sent", "identity"] {
            assert!(!is_recovery_event(state))
        }
    }

    #[test]
    fn late_confirmation_matches_the_successor_even_after_a_later_manual_turn() {
        let mut page = json!({"data":[
            {"id":"later","status":"inProgress","startedAt":140,"items":[{"type":"userMessage","clientId":"manual"}]},
            {"id":"started","status":"completed","completedAt":124,"items":[{"type":"userMessage","clientId":"mine"}]},
            {"id":"original"}
        ]});
        assert_eq!(
            observed(&original(), &page, "mine").unwrap().unwrap().turn,
            "started"
        );
        page["data"][1]["items"][0]["clientId"] = json!("other");
        page["data"][0]["items"][0]["clientId"] = json!("mine");
        assert_eq!(observed(&original(), &page, "mine"), Err("changed"));
    }

    #[test]
    fn repeating_send_retains_target_and_newer_server_deadline() {
        let mut t = claimed();
        t.options.send_once = false;
        t.due = 9000;
        confirm(&mut t, &started(), 123);
        assert_eq!(t.due, 9000);
        assert_eq!(t.send_revision, 0);
        assert_eq!(t.options.conversation, THREAD);
        assert_eq!(t.options.prompt, "do this once");
        assert!(t.scheduled_guard.is_none());
    }

    #[test]
    fn a_task_that_already_finished_or_failed_has_still_started_once() {
        for (status, state) in [
            ("failed", "turn_failed"),
            ("completed", "completed"),
            ("interrupted", "interrupted"),
        ] {
            let mut t = claimed();
            confirm(
                &mut t,
                &Job {
                    status: status.into(),
                    ended: Some(123),
                    ..started()
                },
                123,
            );
            let receipt = t.scheduled.unwrap();
            assert!(receipt.started && receipt.submitted);
            assert_eq!(receipt.state, state);
            assert_eq!(t.options.prompt, "hi");
        }
    }

    #[test]
    fn busy_wait_is_durable_and_allows_only_the_original_turn_to_become_idle() {
        let mut t = timer();
        let busy = Job {
            status: "inProgress".into(),
            ended: None,
            ..original()
        };
        let user = Some("u1".to_owned());
        assert_eq!(
            prepare(&mut t, &busy, user.clone(), 100),
            Err("waiting_idle")
        );
        assert_eq!(failed(&mut t, "waiting_idle"), ("waiting_idle", 15));
        assert!(t.attempted.is_empty());
        let mut idle = reloaded(&t);
        prepare(&mut idle, &original(), user.clone(), 100).unwrap();
        for (job, input) in [
            (started(), user.clone()),
            (original(), Some("new-user".to_owned())),
        ] {
            let mut copy = reloaded(&t);
            assert_eq!(prepare(&mut copy, &job, input, 100), Err("changed"));
            failed(&mut copy, "changed");
            assert_eq!(
                prepare(&mut copy, &original(), user.clone(), 100),
                Err("duplicate")
            );
            assert_eq!(copy.scheduled.unwrap().state, "changed");
            assert!(copy.options.send_once);
            assert_eq!(copy.due, 100);
        }
        let mut later = reloaded(&t);
        later.due = 300;
        prepare(
            &mut later,
            &Job {
                turn: "later".into(),
                ..original()
            },
            None,
            300,
        )
        .unwrap();
    }

    #[test]
    fn default_account_failure_cannot_be_bypassed_on_the_next_active_poll() {
        let mut t = timer();
        prepare(&mut t, &original(), None, 100).unwrap();
        assert_eq!(failed(&mut t, "default_failed"), ("review", 120));
        let mut saved = reloaded(&t);
        assert_eq!(
            prepare(&mut saved, &original(), None, 100),
            Err("duplicate")
        );
        assert_eq!(saved.scheduled.as_ref().unwrap().state, "default_failed");
        assert!(saved.options.send_once && saved.attempted.is_empty());
        saved.due = 200;
        prepare(&mut saved, &original(), None, 200).unwrap();
    }

    #[test]
    fn no_queue_receipt_or_an_uncertain_start_is_never_replayed_even_on_restart() {
        for state in ["submitting", "submitted", "queue_pending", "unconfirmed"] {
            let mut t = claimed();
            mark(&mut t, state);
            let mut saved = reloaded(&t);
            let same = saved.options.clone();
            settings_changed(&mut saved, &same).unwrap();
            assert_eq!(
                prepare(&mut saved, &original(), None, 100),
                Err("unconfirmed")
            );
            assert!(
                matches!(&saved.scheduled_guard,Some(Guard::Claimed{message,..}) if message=="mine")
            );
            assert_eq!(saved.attempted[THREAD], "original");
            assert!(!saved.scheduled.as_ref().unwrap().started);
            assert!(saved.options.send_once);
            assert_eq!(saved.due, 100);
            assert!(view(&saved).scheduled_guard.is_none());
            assert!(view(&saved).attempted.is_empty());
        }
    }

    #[test]
    fn a_late_receipt_never_consumes_an_edited_prompt_and_failed_edits_are_atomic() {
        let mut opts = timer().options;
        opts.prompt = "replacement".into();
        let mut map = Timers::from([("a".into(), timer()), ("b".into(), claimed())]);
        assert!(apply_settings(
            &mut map,
            &["a".into(), "b".into()],
            &opts,
            TimerScope::Send,
            |_| panic!("no write")
        )
        .is_err());
        assert_eq!(map["a"].options.prompt, "do this once");
        assert_eq!(map["b"].options.prompt, "do this once");
        let mut opts = timer().options;
        opts.enabled = false;
        apply_settings(&mut map, &["b".into()], &opts, TimerScope::Send, |_| Ok(())).unwrap();
        assert!(matches!(
            map["b"].scheduled_guard,
            Some(Guard::Claimed { .. })
        ));
        opts.conversation.clear();
        opts.send_once = false;
        opts.prompt = "hi".into();
        apply_settings(&mut map, &["b".into()], &opts, TimerScope::Send, |_| Ok(())).unwrap();
        assert!(map["b"].scheduled_guard.is_none());
        assert_eq!(map["b"].attempted[THREAD], "original");
    }

    #[test]
    fn a_new_window_ends_the_idle_wait_but_keeps_an_uncertain_claim() {
        let mut t = timer();
        let busy = Job {
            ended: None,
            status: "interrupted".into(),
            ..original()
        };
        assert_eq!(prepare(&mut t, &busy, None, 100), Err("waiting_idle"));
        failed(&mut t, "waiting_idle");
        end_wait(&mut t);
        assert!(t.scheduled_guard.is_none());
        assert_eq!(t.scheduled.as_ref().unwrap().state, "changed");
        assert!(t.options.send_once);
        let mut active = claimed();
        end_wait(&mut active);
        assert!(matches!(
            active.scheduled_guard,
            Some(Guard::Claimed { .. })
        ));
    }

    #[test]
    fn failures_and_withdrawals_keep_one_shot_armed_and_never_fall_back_to_hi() {
        for reason in [
            "read_failed",
            "queue_busy",
            "busy",
            "unverified",
            "save_failed",
            "account_failed",
        ] {
            let mut t = timer();
            prepare(&mut t, &original(), None, 100).unwrap();
            failed(&mut t, reason);
            assert!(t.options.send_once && t.options.conversation == THREAD);
            assert_eq!(t.due, 100);
            assert!(!t.scheduled.as_ref().unwrap().started);
        }
        for reason in ["withdrawn", "open_failed", "queue_failed"] {
            let mut t = claimed();
            failed(&mut t, reason);
            assert!(t.attempted.is_empty());
            assert_eq!(t.due, 100);
            assert!(t.options.send_once);
            assert_eq!(prepare(&mut t, &original(), None, 100), Err("duplicate"));
            t.due = 300;
            prepare(&mut t, &original(), None, 300).unwrap();
        }
    }

    #[test]
    fn matching_turn_cannot_be_claimed_again_by_switch_recovery_or_another_timer() {
        let mut map = Timers::from([
            ("first".into(), reloaded(&claimed())),
            ("second".into(), timer()),
        ]);
        let job = original();
        for msg in [Some("other"), None] {
            assert_eq!(
                super::super::claim(&mut map, "second", &job, msg),
                Err("duplicate")
            );
        }
        assert!(map["second"].scheduled.is_none());
        assert_eq!(map["first"].recovery[0].state, "timeout");
    }

    #[test]
    fn batches_do_not_copy_guard_and_stale_dialog_cannot_rearm_consumed_send() {
        let mut map = Timers::from([
            ("a".into(), timer()),
            (
                "b".into(),
                Timer {
                    due: 200,
                    ..Timer::default()
                },
            ),
        ]);
        let ids = ["a".into(), "b".into()];
        let opts = timer().options;
        apply_settings(&mut map, &ids, &opts, TimerScope::Send, |_| Ok(())).unwrap();
        assert!(map["b"].options.model.is_empty());
        assert_eq!(map["b"].options.prompt, "do this once");
        assert!(map["b"].options.send_once);
        let expected = SendRevision {
            account: "a".into(),
            revision: 0,
        };
        check_revision(&map, Some(&expected)).unwrap();
        let mut a = claimed();
        confirm(&mut a, &started(), 122);
        map.insert("a".into(), a);
        assert!(check_revision(&map, Some(&expected)).is_err());
        assert!(map["b"].options.send_once && map["b"].due == 200);
        assert!(map["b"].scheduled.is_none() && map["b"].attempted.is_empty());
        apply_settings(&mut map, &ids, &opts, TimerScope::Switch, |_| Ok(())).unwrap();
        assert!(!map["a"].options.send_once && map["b"].options.send_once);
        assert_eq!(map["a"].options.prompt, "hi");
    }

    struct Response(Value);
    impl Reader for Response {
        async fn request(&mut self, method: &'static str, p: Value) -> Result<Value, ()> {
            assert_eq!(method, "thread/turns/list");
            assert_eq!(
                p,
                json!({"threadId":THREAD,"limit":1,"sortDirection":"desc","itemsView":"summary","deferImages":true})
            );
            Ok(self.0.take())
        }
    }
    #[tokio::test]
    async fn scheduling_reads_only_the_last_turn_and_keeps_no_prompt_in_its_guard() {
        let mut reply = Response(
            json!({"data":[{"id":"original","status":"completed","completedAt":90,
            "items":[{"type":"userMessage","id":"u1","content":"private"},
                     {"type":"userMessage","id":"u2","content":"private"},
                     {"type":"agentMessage","id":"ignored"}]}]}),
        );
        let (job, user) = snapshot(&mut reply, THREAD).await.unwrap();
        assert_eq!(job, original());
        assert_eq!(user.as_deref(), Some("u2"));
        let mut t = timer();
        prepare(&mut t, &job, user, 100).unwrap();
        let guard = serde_json::to_string(&t.scheduled_guard).unwrap();
        assert!(!guard.contains("private") && !guard.contains("do this once"));
        assert_eq!(snapshot(&mut reply, THREAD).await, Err("read_failed"));
    }
}
