//! Retain only confirmed quota failures observed during normal discovery.
//! No broader history scan, prompt copy, or queue write is allowed here.
//! Every retained turn must pass the regular desktop checks again.
use super::*;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(in super::super) struct Pending {
    jobs: Vec<Job>,
    // Set only by a verified automatic switch. Opening a different account
    // by hand is not permission to execute a dormant instruction there.
    assigned: Option<String>,
    // A process restart between the account write and the desktop exit
    // must not fall through to an in-place send to the old desktop.
    desktop_ready: bool,
}

impl Pending {
    pub(in super::super) fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }
    pub(super) fn assign(&mut self, target: Option<&str>) {
        if !self.jobs.is_empty() && self.assigned.as_deref() != target {
            self.assigned = target.map(str::to_owned);
            self.desktop_ready = false;
        }
    }
    pub(super) fn remove(&mut self, job: &Job) -> bool {
        let n = self.jobs.len();
        self.jobs
            .retain(|j| j.thread != job.thread || j.turn != job.turn);
        if self.jobs.is_empty() {
            self.assigned = None;
            self.desktop_ready = false;
        }
        n != self.jobs.len()
    }
}

pub(in super::super) fn enabled(o: &Options) -> bool {
    o.rotate && o.restart && o.proceed && o.auto_resume
}

pub(super) fn desktop_ready(s: &Scheduler, id: &str, target: &str) {
    let mut map = s.0.lock().unwrap();
    let Some(t) = map.get_mut(id) else { return };
    if t.deferred.assigned.as_deref() == Some(target) && !t.deferred.desktop_ready {
        t.deferred.desktop_ready = true;
        if save(&map).is_err() {
            log::warn!("Codex recovery: unable to persist desktop exit receipt");
        }
    }
}

fn valid(job: &Job, now: i64) -> bool {
    uuid::Uuid::parse_str(&job.thread).is_ok()
        && !job.turn.trim().is_empty()
        && job.quota_in(1, now)
}

pub(in super::super) fn on_load(t: &mut Timer) {
    let mut seen = HashSet::new();
    let now = Utc::now().timestamp();
    t.deferred.jobs.retain(|j| {
        enabled(&t.options)
            && valid(j, now)
            && t.attempted.get(&j.thread) != Some(&j.turn)
            && seen.insert(j.thread.clone())
    });
    if t.deferred.is_empty() {
        t.deferred.assigned = None;
        t.deferred.desktop_ready = false;
    }
}

pub(super) fn present(t: &mut Timer) {
    let pending = &t.deferred;
    if pending.is_empty() || matches!(t.status.as_str(), "recovering" | "restoring") {
        return;
    }
    // The current account can regain quota before any switch is needed.
    // Prefer the latest verified poll over the presence of a switch target.
    let on_hold = match t.status.as_str() {
        "waiting_quota" => "waiting_quota",
        "waiting_verify" => "waiting_verify",
        _ if pending.assigned.is_some() => "waiting_verify",
        _ => "waiting_quota",
    };
    t.status = on_hold.to_owned();
    t.last_event = on_hold.to_owned();
    t.switch_target.clone_from(&pending.assigned);
    t.last_at = pending
        .jobs
        .iter()
        .filter_map(|j| j.ended)
        .min()
        .unwrap_or(t.last_at);
    let existing = std::mem::take(&mut t.recovery);
    t.recovery = pending
        .jobs
        .iter()
        .map(|job| Report {
            thread_id: job.thread.clone(),
            at: job.ended.unwrap_or_default(),
            state: on_hold.to_owned(),
            ..Default::default()
        })
        .collect();
    t.recovery.extend(existing.into_iter().filter(|r| {
        t.watching.contains_key(&r.thread_id)
            && !pending.jobs.iter().any(|j| j.thread == r.thread_id)
    }));
}

pub(super) fn cancel(t: &mut Timer, job: &Job) {
    if t.deferred.remove(job) {
        // A manual queue entry may later disappear. Prevent discovery from
        // re-arming that same turn while it is still within the normal window.
        t.attempted.insert(job.thread.clone(), job.turn.clone());
        trace_thread(&job.thread, "backlog", "cancelled");
    }
}

pub(in super::super) fn cancel_all(t: &mut Timer) {
    for job in t.deferred.jobs.clone() {
        cancel(t, &job);
    }
}

fn claimed(timers: &Timers, job: &Job) -> bool {
    timers
        .values()
        .any(|t| t.attempted.get(&job.thread) == Some(&job.turn))
}

fn remember(timers: &mut Timers, id: &str, plan: &Plan, now: i64) -> bool {
    let mut changed = false;
    for job in &plan.jobs {
        if !valid(job, now)
            || !job.quota_in(plan.since, now)
            || claimed(timers, job)
            || timers
                .values()
                .any(|t| t.deferred.jobs.iter().any(|j| j.thread == job.thread))
        {
            continue;
        }
        let Some(timer) = timers.get_mut(id) else {
            break;
        };
        if !enabled(&timer.options) {
            break;
        }
        timer.deferred.jobs.push(job.clone());
        if let Some(title) = plan.titles.get(&job.thread) {
            timer
                .recovery_titles
                .insert(job.thread.clone(), title.clone());
        }
        changed = true;
        trace_thread(&job.thread, "backlog", "waiting_quota");
    }
    if let Some(t) = timers.get_mut(id).filter(|_| changed) {
        t.deferred
            .jobs
            .sort_by(|a, b| a.ended.cmp(&b.ended).then(a.thread.cmp(&b.thread)));
    }
    changed
}

// The desktop queue is the first place a user's new input may be visible.
// A transient read failure defers that item only. It never authorizes a write.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
enum Verdict {
    Ready,
    Cancel(&'static str),
    Unknown,
}

fn verdict(result: Result<(), &'static str>) -> Verdict {
    match result {
        Ok(()) => Verdict::Ready,
        Err(reason @ ("changed" | "queue_busy" | "duplicate")) => Verdict::Cancel(reason),
        _ => Verdict::Unknown,
    }
}

async fn verify(reader: &mut Client, job: &Job) -> Result<(), &'static str> {
    // Inspect the latest turn first, since thread/list reports "active"
    // even when a different, manually submitted turn is already running.
    let current = latest(reader, &job.thread).await;
    if let Ok(Some(current)) = current.as_ref() {
        if current.ended.is_some() && current.ended < job.ended {
            return Err("read_failed"); // an older RPC page is not a new user turn
        }
        unchanged(job, Some(current))?;
    }
    // An archived thread may already be absent from the desktop RPC.
    // Local evidence can veto it, never authorize sending by itself.
    history::verify(job).await?;
    current.map_err(|_| "read_failed")?;
    check_ready(reader, job, true).await
}

fn merge(timers: &mut Timers, id: &str, plan: &mut Plan, decisions: Vec<(Job, Verdict)>) -> bool {
    let mut skipped = Vec::new();
    for (job, disposition) in decisions {
        let disposition = if claimed(timers, &job) {
            Verdict::Cancel("duplicate")
        } else {
            disposition
        };
        let Some(t) = timers.get_mut(id) else { break };
        if !t.deferred.jobs.contains(&job) {
            continue;
        }
        // An older queued job may also appear in a fresh scan. There can
        // only be one attempt per thread even when the two indexes disagree.
        let conflict = plan
            .jobs
            .iter()
            .any(|j| j.thread == job.thread && j != &job);
        plan.jobs.retain(|j| j.thread != job.thread);
        if let Verdict::Cancel(reason) = disposition {
            skipped.push(Report::new(&job.thread, reason));
            cancel(t, &job);
        } else if !conflict && disposition == Verdict::Ready {
            plan.jobs.push(job);
        }
    }
    plan.jobs.retain(|job| !claimed(timers, job));
    plan.sort();
    if skipped.is_empty() {
        return false;
    }
    // Once the last deferred item has been handled manually, do not let
    // an unrelated, older failure reappear as the latest recovery result.
    if let Some(t) = timers
        .get_mut(id)
        .filter(|t| t.deferred.is_empty() && t.watching.is_empty() && plan.jobs.is_empty())
    {
        t.recovery = skipped;
        t.recovery_titles
            .retain(|id, _| t.recovery.iter().any(|r| r.thread_id == *id));
        t.switch_target = None;
        t.last_event = "skipped".into();
        t.last_at = Utc::now().timestamp();
    }
    true
}

pub(in super::super) async fn include(s: &Scheduler, id: &str, plan: &mut Plan) -> Result<(), ()> {
    let jobs = {
        let timers = s.0.lock().unwrap();
        timers.get(id).ok_or(())?.deferred.jobs.clone()
    };
    let mut decisions = Vec::new();
    if !jobs.is_empty() {
        let mut reader = Client::connect_queue().await.ok();
        for job in jobs {
            let decision = match &mut reader {
                Some(r) => verdict(verify(r, &job).await),
                None => Verdict::Unknown,
            };
            decisions.push((job, decision));
        }
        if let Some(reader) = reader {
            reader.close().await;
        }
    }
    let mut timers = s.0.lock().unwrap();
    if merge(&mut timers, id, plan, decisions) {
        save(&timers).map_err(|_| ())?;
    }
    Ok(())
}

pub(in super::super) async fn hold(s: &Scheduler, id: &str, o: &Options) -> Result<bool, ()> {
    if !enabled(o) || !sessions_enabled() {
        return Ok(false);
    }
    let mut plan = discover(o).await.map_err(|_| ())?;
    if !still_active(s, id) {
        return Ok(false);
    }
    // First save even when another thread could not be read. Confirmation
    // before enqueue remains mandatory, including after a restart.
    {
        let mut timers = s.0.lock().unwrap();
        if remember(&mut timers, id, &plan, Utc::now().timestamp()) {
            save(&timers).map_err(|_| ())?;
        }
    }
    include(s, id, &mut plan).await?;
    Ok(s.0
        .lock()
        .unwrap()
        .get(id)
        .is_some_and(|t| !t.deferred.is_empty()))
}

fn recipient(t: &Timer, id: &str, quota: rotation::Quota) -> Option<String> {
    if !enabled(&t.options) || t.deferred.is_empty() {
        return None;
    }
    match t.deferred.assigned.as_ref() {
        Some(to) if to != id => Some(to.clone()),
        _ if !quota.exhausted() => Some(id.to_owned()),
        _ => None,
    }
}

// The original account can reset first. It already owns the desktop, so
// deliver directly through the same verified queue with no forced restart.
// The same path reconciles an interrupted handoff to an assigned account.
pub(in super::super) async fn retry(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    o: &Options,
    quota: rotation::Quota,
) -> Result<Option<(&'static str, i64)>, ()> {
    let Some(to) = ({
        let timers = s.0.lock().unwrap();
        recipient(timers.get(id).ok_or(())?, id, quota)
    }) else {
        return Ok(None);
    };
    if !sessions_enabled() {
        return Ok(None);
    }
    let Ok(guard) = s.1.try_lock() else {
        return Ok(Some(("standby", 15)));
    };
    if !still_active(s, &to) {
        return Ok(None);
    }
    if to != id && m.default_account_id().await.as_ref() != Some(&to) {
        return Ok(Some(("identity", 90)));
    }
    let mut plan = Plan::recent();
    include(s, id, &mut plan).await?;
    if plan.jobs.is_empty() {
        return Ok(Some(
            if s.0
                .lock()
                .unwrap()
                .get(id)
                .is_some_and(|t| t.deferred.is_empty())
            {
                ("skipped", 15)
            } else {
                ("waiting_verify", 30)
            },
        ));
    }
    let Some(expected) = desktop::unique_account(m, &to).await else {
        return Ok(Some(("identity", 90)));
    };
    if !desktop::matches_account(m, &to).await || !still_active(s, &to) {
        return Ok(Some(("identity", 90)));
    }
    match rotation::query(s, m, &to).await {
        None => return Ok(Some(("quota_unavailable", 30))),
        Some(fresh) if fresh.exhausted() => return Ok(Some(("waiting_quota", 30))),
        Some(_) => {}
    }
    let restart = {
        let mut timers = s.0.lock().unwrap();
        let t = timers.get_mut(id).ok_or(())?;
        if t.options != *o || !enabled(o) || !sessions_enabled() {
            return Ok(None);
        }
        t.switch_target = (id != to).then(|| to.clone());
        plan.titles.clone_from(&t.recovery_titles);
        id != to && !t.deferred.desktop_ready
    };
    if restart {
        // No new pre-switch cutoff: only the saved turns can join this batch.
        let event = super::run(s, m, id, &to, o, plan, guard).await;
        return Ok(Some((event, 60)));
    }
    if !begin(s, id, &plan, true) {
        return Ok(Some(("recovery_aborted", 90)));
    }
    let mut batch = Batch {
        scheduler: s,
        source: id,
        target: &to,
        expected: &expected,
        trigger: Trigger::Switch {
            auto: true,
            prompt: &o.resume_prompt,
        },
        opened: false,
    };
    let outcome = run_queue(&plan.jobs, &mut batch).await;
    let event = finish(s, id, outcome);
    log::info!("Codex recovery: deferred batch outcome={event}");
    Ok(Some((event, 30)))
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "01010101-1111-4111-a111-111111111111";
    const B: &str = "02020202-2222-4222-a222-222222222222";
    const C: &str = "03030303-3333-4333-a333-333333333333";
    const FAIL: i64 = 12 * 3600 + 39 * 60 + 8;
    const RESET: i64 = 15 * 3600 + 5 * 60 + 20;

    fn job(thread: &str, turn: &str, end: i64) -> Job {
        Job {
            thread: thread.into(),
            turn: turn.into(),
            ended: Some(end),
            status: "failed".into(),
            quota: true,
        }
    }
    fn timers() -> Timers {
        let t = Timer {
            options: Options {
                rotate: true,
                restart: true,
                proceed: true,
                auto_resume: true,
                resume_prompt: "continue private".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        Timers::from([("out".into(), t.clone()), ("in".into(), t)])
    }
    fn initial(jobs: Vec<Job>) -> Plan {
        Plan {
            since: FAIL + 12 - RECENT,
            jobs,
            ..Default::default()
        }
    }
    fn restart(t: &Timers) -> Timers {
        let mut timers: Timers = serde_json::from_slice(&serde_json::to_vec(t).unwrap()).unwrap();
        for v in timers.values_mut() {
            normalize(v, true);
        }
        timers
    }
    fn quota(five_used: f64, week_used: f64) -> rotation::Quota {
        rotation::Quota {
            five_used,
            week_used,
            resets_at: None,
        }
    }
    fn remember_one() -> (Timers, Job) {
        let mut map = timers();
        let j = job(A, "exact-failed", FAIL);
        assert!(remember(
            &mut map,
            "out",
            &initial(vec![j.clone()]),
            FAIL + 12
        ));
        (map, j)
    }

    #[test]
    fn replay_123908_to_150520_persists_exact_failure_without_extending_discovery() {
        let (mut map, old) = remember_one();
        assert_eq!(RESET - FAIL, 8772);
        let plan = initial(vec![old.clone()]);
        assert!(!remember(&mut map, "out", &plan, FAIL + 90));
        let mut restored = restart(&map);
        let mut later = Plan {
            since: RESET - RECENT,
            ..Default::default()
        };
        later.record(old.clone(), "rpc", RESET);
        later.record(job(B, "unrelated-history", FAIL + 1), "rpc", RESET);
        assert!(later.jobs.is_empty());
        later.record(job(C, "just-failed", RESET - 1), "rpc", RESET);
        assert!(!merge(
            &mut restored,
            "out",
            &mut later,
            vec![(old.clone(), Verdict::Ready)]
        ));
        assert_eq!(
            later.jobs,
            vec![old.clone(), job(C, "just-failed", RESET - 1)]
        );
        assert_eq!(later.since, RESET - 600);
        let current = restored.get_mut("out").unwrap();
        current.deferred.assign(Some("in"));
        current.recovery.push(Report::new(A, "checking"));
        let mut reopened = restart(&restored);
        assert_eq!(
            recipient(&reopened["out"], "out", quota(100., 100.)).as_deref(),
            Some("in")
        );
        claim(&mut reopened, "out", &old, None).unwrap();
        let mut saved = restart(&reopened);
        assert!(saved["out"].deferred.is_empty());
        assert_eq!(claim(&mut saved, "in", &old, None), Err("duplicate"));
        assert!(!remember(&mut saved, "out", &plan, FAIL + 90));
    }

    #[test]
    fn waits_for_either_limit_and_can_resume_on_the_same_current_account() {
        let (map, _) = remember_one();
        let t = &map["out"];
        for q in [quota(0., 100.), quota(100., 1.), quota(100., 100.)] {
            assert_eq!(recipient(t, "out", q), None);
        }
        assert_eq!(recipient(t, "out", quota(0., 22.)).as_deref(), Some("out"));
        assert_eq!(recipient(t, "out", quota(21., 0.)).as_deref(), Some("out"));
        assert!(recipient(&map["in"], "in", quota(0., 0.)).is_none());
    }

    #[test]
    fn manual_turn_or_queued_input_removes_only_that_job_even_after_restart() {
        for reason in ["changed", "queue_busy", "duplicate"] {
            let (mut map, a) = remember_one();
            let b = job(B, "second", FAIL + 1);
            let c = job(C, "third", FAIL + 2);
            let mut plan = initial(vec![c.clone(), b.clone(), a.clone()]);
            assert!(remember(&mut map, "out", &plan, FAIL + 90));
            let mut updated = job(A, "manual", FAIL + 20);
            updated.status = "inProgress".into();
            assert_eq!(
                verdict(unchanged(&a, Some(&updated))),
                Verdict::Cancel("changed")
            );
            assert!(merge(
                &mut map,
                "out",
                &mut plan,
                vec![
                    (c.clone(), Verdict::Ready),
                    (a.clone(), verdict(Err(reason))),
                    (b.clone(), Verdict::Ready)
                ]
            ));
            assert_eq!(plan.jobs, vec![b, c]);
            let mut reopened = restart(&map);
            assert!(claimed(&reopened, &a));
            assert!(!remember(
                &mut reopened,
                "out",
                &initial(vec![a]),
                FAIL + 100
            ));
            assert_eq!(reopened["out"].deferred.jobs.len(), 2);
        }
    }

    #[test]
    fn waiting_status_follows_recheck_even_without_a_switch() {
        let (map, _) = remember_one();
        for (target, status) in [(None, "waiting_verify"), (Some("in"), "waiting_quota")] {
            let mut t = map["out"].clone();
            t.status = status.into();
            t.deferred.assign(target);
            present(&mut t);
            assert_eq!(t.last_event, status);
            assert_eq!(t.recovery[0].state, status);
            assert_eq!(t.switch_target.as_deref(), target);
        }
    }

    #[test]
    fn cancelling_the_last_item_replaces_stale_failure_with_the_actual_reason() {
        for reason in ["changed", "queue_busy", "duplicate"] {
            let (mut map, a) = remember_one();
            let t = map.get_mut("out").unwrap();
            t.last_event = "partial".into();
            t.switch_target = Some("old".into());
            t.recovery.push(Report::new(B, "timeout"));
            let mut plan = initial(vec![a.clone()]);
            assert!(merge(
                &mut map,
                "out",
                &mut plan,
                vec![(a.clone(), verdict(Err(reason)))]
            ));
            assert!(plan.jobs.is_empty());
            let saved = restart(&map);
            assert!(claimed(&saved, &a));
            let t = &saved["out"];
            assert_eq!(t.last_event, "skipped");
            assert!(t.switch_target.is_none());
            assert_eq!(t.recovery.len(), 1);
            assert_eq!(t.recovery[0].state, reason);
            assert_eq!(t.recovery[0].thread_id, A);
        }
    }

    #[test]
    fn missing_evidence_does_not_discard_or_send_and_each_turn_is_checked_separately() {
        for reason in ["read_failed", "queue_failed", "busy", "not_indexed"] {
            let (mut map, a) = remember_one();
            let b = job(B, "fresh", FAIL + 100);
            let mut plan = initial(vec![a.clone(), b.clone()]);
            assert!(!merge(
                &mut map,
                "out",
                &mut plan,
                vec![(a.clone(), verdict(Err(reason)))]
            ));
            assert_eq!(plan.jobs, vec![b]);
            let mut saved = restart(&map);
            assert_eq!(saved["out"].deferred.jobs, vec![a.clone()]);
            assert!(!merge(
                &mut saved,
                "out",
                &mut plan,
                vec![(a.clone(), verdict(Ok(())))]
            ));
            assert_eq!(plan.jobs[0], a);
        }
    }

    #[test]
    fn invalid_legacy_private_and_ineligible_data_cannot_arm_a_queue() {
        let mut map = timers();
        let legacy: Timer = serde_json::from_value(json!({"last_event":"partial","recovery":[{
            "thread_id":A,"state":"quota","started":true,"at":FAIL
        }]}))
        .unwrap();
        assert!(legacy.deferred.is_empty());
        let mut wrong = job(A, "server", FAIL);
        wrong.quota = false;
        let mut busy = job(B, "busy", FAIL);
        busy.status = "inProgress".into();
        let bad = initial(vec![
            wrong,
            busy,
            job("not-a-uuid", "a", FAIL),
            job(A, "", FAIL),
            job(A, "future", FAIL + 60),
            job(B, "stale", FAIL - 601),
        ]);
        assert!(!remember(&mut map, "out", &bad, FAIL + 12));
        let mut plan = initial(vec![job(C, "private-turn", FAIL)]);
        plan.titles.insert(C.into(), "not persisted".into());
        assert!(remember(&mut map, "out", &plan, FAIL + 12));
        let t = &map["out"];
        let persisted = serde_json::to_string(&t.deferred).unwrap();
        assert!(!persisted.contains("continue private") && !persisted.contains("not persisted"));
        let mut result = t.clone();
        super::super::present(&mut result, true);
        assert_eq!(result.status, "waiting_quota");
        assert_eq!(result.recovery[0].at, FAIL);
        assert_eq!(result.recovery[0].thread_id, C);
        assert!(!serde_json::to_string(&result)
            .unwrap()
            .contains("private-turn"));
        let mut paused = t.clone();
        super::super::present(&mut paused, false);
        assert!(paused.recovery.is_empty() && paused.deferred.is_empty());
    }

    struct Replayer {
        timers: Timers,
        writes: Vec<String>,
    }
    impl Delivery for Replayer {
        async fn dispatch(&mut self, job: &Job) -> Result<Job, &'static str> {
            claim(&mut self.timers, "out", job, None)?;
            // The pre-enqueue store alone must prevent a duplicate even on
            // process death after the desktop has accepted this instruction.
            let mut disk = restart(&self.timers);
            assert_eq!(claim(&mut disk, "in", job, None), Err("duplicate"));
            assert!(!disk["out"].deferred.jobs.contains(job));
            self.writes.push(job.thread.clone());
            Ok(Job {
                turn: format!("resumed-{}", job.turn),
                status: "inProgress".into(),
                quota: false,
                ended: None,
                ..job.clone()
            })
        }
        fn notify(&mut self, job: &Job, state: &'static str) {
            assert!(update_report(
                self.timers.get_mut("out").unwrap(),
                job,
                state
            ));
        }
    }

    #[tokio::test]
    async fn multiple_waiting_tasks_restart_then_only_untouched_turns_reach_the_desktop() {
        let mut map = timers();
        let (a, b, c) = (
            job(A, "one", FAIL),
            job(B, "two", FAIL + 2),
            job(C, "three", FAIL + 4),
        );
        assert!(remember(
            &mut map,
            "out",
            &initial(vec![c.clone(), b.clone(), a.clone()]),
            FAIL + 10
        ));
        let mut saved = restart(&map);
        let mut plan = Plan {
            since: RESET - RECENT,
            ..Default::default()
        };
        for j in [&c, &b, &a] {
            plan.record(j.clone(), "rpc", RESET);
        }
        assert!(plan.jobs.is_empty());
        let mut manual = b.clone();
        manual.turn = "manual".into();
        manual.status = "completed".into();
        merge(
            &mut saved,
            "out",
            &mut plan,
            vec![
                (a.clone(), verdict(unchanged(&a, Some(&a)))),
                (b.clone(), verdict(unchanged(&b, Some(&manual)))),
                (c.clone(), verdict(unchanged(&c, Some(&c)))),
            ],
        );
        let timer = saved.get_mut("out").unwrap();
        timer.pending = Some(PendingSwitch::Selected(rotation::Target {
            account: "in".into(),
            provider: "target-card".into(),
            quota: quota(5., 20.),
        }));
        prepare_batch(timer, &plan, true);
        assert_eq!(timer.deferred.assigned.as_deref(), Some("in"));
        assert!(!timer.deferred.desktop_ready);
        let mut reopened = restart(&saved);
        let t = reopened.get_mut("out").unwrap();
        assert_eq!(t.status, "recovery_aborted");
        assert_eq!(t.deferred.jobs, vec![a.clone(), c.clone()]);
        assert!(!t.deferred.desktop_ready);
        prepare_batch(t, &plan, true);
        let mut d = Replayer {
            timers: reopened,
            writes: Vec::new(),
        };
        let (started, ok) = run_queue(&plan.jobs, &mut d).await.unwrap();
        assert!(ok);
        assert_eq!(d.writes, vec![A, C]);
        assert_eq!(
            monitor::register(d.timers.get_mut("out").unwrap(), started),
            "monitoring"
        );
        let restored = restart(&d.timers);
        assert_eq!(restored["out"].watching.len(), 2);
        assert!(restored["out"].deferred.is_empty());
        assert!(restored["out"]
            .recovery
            .iter()
            .all(|r| r.submitted && r.started));
        assert!(claimed(&restored, &a) && claimed(&restored, &b) && claimed(&restored, &c));
    }

    #[test]
    fn monitoring_one_task_does_not_hide_the_other_waiting_for_quota() {
        let (mut map, _) = remember_one();
        let t = map.get_mut("out").unwrap();
        let mut r = Report::new(B, "checking");
        r.set("running");
        t.recovery.push(r);
        t.watching.insert(B.into(), "monitoring-turn".into());
        let mut status = t.clone();
        super::super::present(&mut status, true);
        assert_eq!(status.recovery.len(), 2);
        assert_eq!(status.recovery[0].state, "waiting_quota");
        assert_eq!(status.recovery[1].state, "running");
        assert!(status.watching.is_empty());
        assert!(status.deferred.is_empty());
    }

    #[test]
    fn disable_or_pin_clears_waiting_turns_but_send_only_edits_do_not() {
        for change in 0..4 {
            let (mut map, a) = remember_one();
            let mut o = map["out"].options.clone();
            match change {
                0 => {
                    o.rotate = false;
                    o.proceed = false;
                    o.restart = false;
                }
                1 => {
                    o.restart = false;
                    o.proceed = false;
                }
                2 => o.proceed = false,
                _ => {
                    o.auto_resume = false;
                    o.resume = B.into();
                }
            }
            o.prompt = "hi".into();
            apply_settings(&mut map, &["out".into()], &o, TimerScope::Send, |_| Ok(())).unwrap();
            assert!(!map["out"].deferred.is_empty());
            apply_settings(
                &mut map,
                &["out".into()],
                &o,
                TimerScope::Switch,
                |_| Ok(()),
            )
            .unwrap();
            let restored = restart(&map);
            assert!(restored["out"].deferred.is_empty());
            assert!(claimed(&restored, &a));
        }
    }
}
