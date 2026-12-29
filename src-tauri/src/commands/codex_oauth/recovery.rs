//! Snapshot failed desktop turns before changing accounts. Only their ids,
//! structured status and timestamps enter the queue. Never log conversation text.
use super::*;
use desktop::Client;
use serde_json::{json, Value};
use std::collections::HashSet;

mod activity;

const RECENT: i64 = 600;
const IDLE_LIMIT: Duration = Duration::from_secs(600);
const FINISH_LIMIT: Duration = Duration::from_secs(1800);
const QUOTA: &str = "usageLimitExceeded";

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub(super) struct Report {
    thread_id: String,
    state: String,
    at: i64,
    submitted: bool,
    started: bool,
}

impl Report {
    fn new(id: &str, state: &str) -> Self {
        Self {
            thread_id: id.to_owned(),
            state: state.to_owned(),
            at: Utc::now().timestamp(),
            ..Default::default()
        }
    }
    fn set(&mut self, state: &str) {
        self.submitted |= matches!(state, "submitted" | "running" | "completed");
        self.started |= matches!(state, "running" | "completed");
        self.state = state.into();
        self.at = Utc::now().timestamp();
    }
}

pub(super) fn abort(t: &mut Timer) {
    for r in &mut t.recovery {
        match r.state.as_str() {
            "queued" | "checking" => r.set("aborted"),
            "submitted" => r.set("queue_pending"),
            "submitting" | "running" => r.set("unconfirmed"),
            _ => {}
        }
    }
    t.status = "recovery_aborted".into();
    t.last_event = t.status.clone();
    t.last_at = Utc::now().timestamp();
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Job {
    thread: String,
    turn: String,
    status: String,
    quota: bool,
    ended: Option<i64>,
}

impl Job {
    fn parse(thread: &str, value: &Value) -> Option<Self> {
        Some(Self {
            thread: thread.to_owned(),
            turn: value["id"].as_str()?.trim().to_string(),
            status: value["status"].as_str()?.to_string(),
            quota: value["error"]["codexErrorInfo"] == QUOTA,
            ended: value["completedAt"].as_i64(),
        })
        .filter(|j| !j.turn.is_empty())
    }

    // An independent app-server can report an active desktop turn as
    // "interrupted" without a completedAt. Never send input in that case.
    fn busy(&self) -> bool {
        self.status == "inProgress" || (self.status == "interrupted" && self.ended.is_none())
    }
    fn eligible(&self, auto: bool, now: i64) -> bool {
        if auto {
            self.status == "failed"
                && self.quota
                && self
                    .ended
                    .is_some_and(|ts| (now - RECENT..=now).contains(&ts))
        } else {
            matches!(self.status.as_str(), "failed" | "interrupted") && !self.busy()
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    // Keep the discovery window fixed while waiting, even for long sleeps.
    since: i64,
    jobs: Vec<Job>,
    unread: Vec<String>,
    // Desktop titles only. Never fall back to the message preview or save to disk.
    titles: BTreeMap<String, String>,
    incomplete: bool,
    live: bool,
    // Only turns already running before the switch may join this batch later.
    live_turns: BTreeMap<String, String>,
    // A pinned conversation may already be complete. Still open it, but
    // do not enqueue anything. Automatic mode never invents a target.
    pinned: Option<String>,
}
impl Plan {
    fn recent() -> Self {
        Self {
            since: Utc::now().timestamp() - RECENT,
            ..Self::default()
        }
    }
    fn collect_late_failures(&mut self, current: &Plan) {
        if self.pinned.is_some() {
            return;
        }
        for job in &current.jobs {
            if self.live_turns.get(&job.thread) == Some(&job.turn)
                && !self.jobs.iter().any(|known| known.thread == job.thread)
            {
                if let Some(name) = current.titles.get(&job.thread) {
                    self.titles.insert(job.thread.clone(), name.clone());
                }
                self.jobs.push(job.clone());
            }
        }
        self.sort();
    }
    fn remember_title(&mut self, id: &str, thread: &Value) {
        if let Some(title) = thread["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.titles
                .insert(id.to_owned(), title.chars().take(120).collect());
        }
    }
    fn target(&self) -> Option<&str> {
        self.pinned
            .as_deref()
            .or_else(|| self.jobs.first().map(|j| j.thread.as_str()))
    }
    fn sort(&mut self) {
        self.jobs
            .sort_by(|a, b| a.ended.cmp(&b.ended).then(a.thread.cmp(&b.thread)));
    }
    fn incomplete(&self) -> bool {
        self.incomplete || !self.unread.is_empty()
    }
}

fn desktop_thread(t: &Value) -> bool {
    t["source"] == "vscode"
        && t["originator"] == "Codex Desktop"
        && t["modelProvider"] == "openai"
        && t["ephemeral"] == false
        && t["parentThreadId"].is_null()
        && t["id"]
            .as_str()
            .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
}

async fn latest(client: &mut Client, id: &str) -> Result<Option<Job>, ()> {
    let page = client
        .call(
            "thread/turns/list",
            json!({
                "threadId":id,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"
            }),
        )
        .await?;
    let turns = page["data"].as_array().ok_or(())?;
    turns
        .first()
        .map(|v| Job::parse(id, v).ok_or(()))
        .transpose()
}

async fn scan(
    client: &mut Client,
    plan: &mut Plan,
    watched: &BTreeMap<String, String>,
) -> Result<(), ()> {
    let mut seen = HashSet::new();
    let mut cursor = Value::Null;
    // Include local desktop history even when the user opened the project
    // under a different login. This scope is explicit in the opt-in UI.
    for _ in 0..10 {
        let page = client
            .call(
                "thread/list",
                json!({
                    "cursor":cursor, "limit":100, "sortKey":"updated_at","sortDirection":"desc",
                    "archived":false,"sourceKinds":["vscode"],"modelProviders":["openai"]
                }),
            )
            .await?;
        let mut end = false;
        for t in page["data"].as_array().ok_or(())? {
            if !desktop_thread(t) {
                continue;
            }
            let id = t["id"].as_str().ok_or(())?;
            let active = t["status"]["type"] == "active";
            if !active
                && !watched.contains_key(id)
                && t["updatedAt"].as_i64().is_some_and(|v| v < plan.since)
            {
                end = true;
                continue;
            }
            if !seen.insert(id.to_string()) {
                continue;
            }
            if active {
                plan.live = true;
                if let Ok(Some(job)) = latest(client, id).await {
                    plan.live_turns.insert(job.thread, job.turn);
                }
                continue;
            }
            match latest(client, id).await {
                Ok(Some(job)) if job.busy() => {
                    plan.live = true;
                    plan.live_turns.insert(job.thread, job.turn);
                }
                Ok(Some(job)) if job.eligible(true, Utc::now().timestamp()) => {
                    plan.remember_title(id, t);
                    plan.jobs.push(job);
                }
                Ok(None) if watched.contains_key(id) => plan.unread.push(id.to_owned()),
                Ok(_) => {}
                Err(()) => plan.unread.push(id.to_owned()),
            }
        }
        cursor = page["nextCursor"].clone();
        if !cursor.is_string() || (end && watched.keys().all(|id| seen.contains(id))) {
            // A disappeared active thread is not evidence of an idle desktop.
            plan.unread
                .extend(watched.keys().filter(|id| !seen.contains(*id)).cloned());
            return Ok(());
        }
    }
    Err(())
}

pub(super) async fn discover(o: &Options) -> Result<Plan, &'static str> {
    let mut plan = Plan::recent();
    if o.auto_resume {
        // Let simultaneous failures be written to disk before taking the snapshot.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let scan_local = async {
            let mut reader = Client::connect().await?;
            scan(&mut reader, &mut plan, &BTreeMap::new()).await
        };
        plan.incomplete = !matches!(
            tokio::time::timeout(Duration::from_secs(45), scan_local).await,
            Ok(Ok(()))
        );
        plan.sort();
        log::info!(
            "Codex recovery: quota failures={}, live={}, incomplete={}",
            plan.jobs.len(),
            plan.live,
            plan.incomplete()
        );
    } else {
        let mut reader = Client::connect().await.map_err(|_| "busy")?;
        let meta = reader
            .call(
                "thread/read",
                json!({"threadId":o.resume,"includeTurns":false}),
            )
            .await
            .map_err(|_| "busy")?;
        let t = &meta["thread"];
        if t["id"] != o.resume || t["modelProvider"] != "openai" || t["status"]["type"] == "active"
        {
            return Err("busy");
        }
        let job = latest(&mut reader, &o.resume)
            .await
            .ok()
            .flatten()
            .ok_or("busy")?;
        if job.busy() {
            return Err("busy");
        }
        plan.pinned = Some(o.resume.clone());
        if job.eligible(false, Utc::now().timestamp()) {
            plan.remember_title(&o.resume, t);
            plan.jobs.push(job);
        }
    }
    Ok(plan)
}

// Serialised with the timer file's existing mutex. A claim is written BEFORE
// enqueueing. Lost acknowledgements must not cause another automatic submission.
fn claim(map: &mut Timers, id: &str, job: &Job) -> Result<(), &'static str> {
    if map
        .values()
        .any(|t| t.attempted.get(&job.thread) == Some(&job.turn))
    {
        return Err("duplicate");
    }
    let timer = map.get_mut(id).ok_or("aborted")?;
    let item = timer
        .recovery
        .iter_mut()
        .find(|r| r.thread_id == job.thread && r.state == "checking")
        .ok_or("aborted")?;
    item.set("submitting");
    timer.attempted.insert(job.thread.clone(), job.turn.clone());
    Ok(())
}

fn report(s: &Scheduler, id: &str, job: &Job, state: &str) {
    let mut map = s.0.lock().unwrap();
    if let Some(item) = map
        .get_mut(id)
        .and_then(|t| t.recovery.iter_mut().find(|r| r.thread_id == job.thread))
    {
        item.set(state);
        log::info!("Codex recovery: item state={state}");
        if save(&map).is_err() {
            log::warn!("Codex recovery: could not persist item state");
        }
    }
}

fn still_active(s: &Scheduler, id: &str) -> bool {
    sessions_enabled() && active(s).as_deref() == Some(id) && rotating(s, id)
}

async fn check_latest(reader: &mut Client, job: &Job, auto: bool) -> Result<(), &'static str> {
    let page = reader
        .call(
            "thread/list",
            json!({
                "includedThreadIds":[job.thread], "modelProviders":["openai"], "archived":false,
                "sourceKinds":[], "limit":100
            }),
        )
        .await
        .map_err(|_| "read_failed")?;
    let t = page["data"]
        .as_array()
        .ok_or("read_failed")?
        .iter()
        .find(|t| t["id"] == job.thread)
        .ok_or("changed")?;
    if t["modelProvider"] != "openai" || (auto && !desktop_thread(t)) {
        return Err("changed");
    }
    if t["status"]["type"] == "active" {
        return Err("busy");
    }
    let current = latest(reader, &job.thread)
        .await
        .map_err(|_| "read_failed")?;
    unchanged(job, current.as_ref())
}

fn unchanged(job: &Job, current: Option<&Job>) -> Result<(), &'static str> {
    match current {
        Some(j) if j.turn != job.turn => Err("changed"),
        Some(j) if j.busy() => Err("busy"),
        Some(j) if j == job => Ok(()),
        _ => Err("changed"),
    }
}

// The queue and the transcript are saved separately. In particular an empty
// queue can precede the userMessage by seconds. Never match on the prompt:
// a manual "continue" has the same text but a different client ID.
fn observed(job: &Job, page: &Value, message: &str) -> Result<Option<Job>, &'static str> {
    let turns = page["data"].as_array().ok_or("read_failed")?;
    let newest = turns.first().ok_or("read_failed")?;
    let current = Job::parse(&job.thread, newest).ok_or("read_failed")?;
    if current.turn == job.turn {
        unchanged(job, Some(&current))?;
        return Ok(None);
    }
    if turns
        .get(1)
        .is_some_and(|previous| previous["id"] != job.turn)
    {
        return Err("changed");
    }
    let Some(items) = newest["items"].as_array() else {
        return Ok(None);
    };
    let mut users = items.iter().filter(|item| item["type"] == "userMessage");
    if users.any(|item| item["clientId"] == message) {
        if newest["startedAt"].as_i64().is_some() || current.ended.is_some() {
            return Ok(Some(current));
        }
    } else if items.iter().any(|item| item["type"] == "userMessage") {
        return Err("changed");
    }
    Ok(None)
}

fn outcome(current: &Job) -> Option<&'static str> {
    if current.busy() {
        return None;
    }
    Some(match current.status.as_str() {
        "completed" => "completed",
        "interrupted" => "interrupted",
        "failed" if current.quota => "quota",
        "failed" => "turn_failed",
        _ => "unconfirmed",
    })
}

struct Batch<'a> {
    scheduler: &'a Scheduler,
    source: &'a str,
    target: &'a str,
    expected: &'a str,
    options: &'a Options,
    opened: bool,
}

impl Batch<'_> {
    fn check_account(&self) -> Result<(), &'static str> {
        still_active(self.scheduler, self.target)
            .then_some(())
            .ok_or("unverified")
    }

    // Watch all confirmed starts with one read-only client. This runs after
    // the last handoff, outside the switch lock. Never stop a desktop task.
    async fn monitor(&self, mut running: Vec<Job>, mut all_ok: bool) -> &'static str {
        let mut reader = None;
        let end = tokio::time::Instant::now() + FINISH_LIMIT;
        while !running.is_empty() {
            if self.check_account().is_err() {
                for job in &running {
                    report(self.scheduler, self.source, job, "unverified");
                }
                return "unverified";
            }
            if tokio::time::Instant::now() >= end {
                for job in &running {
                    report(self.scheduler, self.source, job, "timeout");
                }
                return "partial";
            }
            if reader.is_none() {
                reader = Client::connect().await.ok();
            }
            if let Some(client) = &mut reader {
                let mut pending = Vec::new();
                for job in running {
                    let state = match latest(client, &job.thread).await {
                        Ok(Some(current)) if current.turn == job.turn => outcome(&current),
                        _ => Some("unconfirmed"),
                    };
                    if let Some(state) = state {
                        all_ok &= state == "completed";
                        report(self.scheduler, self.source, &job, state);
                    } else {
                        pending.push(job);
                    }
                }
                running = pending;
            }
            if !running.is_empty() {
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
        }
        if all_ok {
            "batch_done"
        } else {
            "partial"
        }
    }

    // Hand off one instruction. The private process only talks to the queue
    // and reads metadata. Only the desktop deep link loads the conversation.
    async fn handoff(
        &mut self,
        client: &mut Client,
        job: &Job,
        message: &str,
        queued_id: &str,
    ) -> Result<Job, &'static str> {
        let entries = client.queued(&job.thread).await?;
        if entries.len() != 1
            || entries[0]["id"] != queued_id
            || entries[0]["clientUserMessageId"] != message
        {
            return Err("queue_busy");
        }
        let current = latest(client, &job.thread)
            .await
            .map_err(|_| "read_failed")?;
        unchanged(job, current.as_ref())?;
        self.check_account()?;
        desktop::open_thread(Some(&job.thread))
            .await
            .map_err(|_| "open_failed")?;
        self.opened = true;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            self.check_account()?;
            let page = client
                .call(
                    "thread/turns/list",
                    json!({
                        "threadId":job.thread,"limit":2,"sortDirection":"desc","itemsView":"summary"
                    }),
                )
                .await
                .map_err(|_| "read_failed")?;
            if let Some(started) = observed(job, &page, message)? {
                if client
                    .queued(&job.thread)
                    .await?
                    .iter()
                    .all(|q| q["clientUserMessageId"] != message)
                {
                    return Ok(started);
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("timeout");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

trait Delivery: Send {
    fn dispatch(
        &mut self,
        job: &Job,
    ) -> impl std::future::Future<Output = Result<Job, &'static str>> + Send;
    fn notify(&mut self, job: &Job, state: &'static str);
}

impl Delivery for Batch<'_> {
    fn notify(&mut self, job: &Job, state: &'static str) {
        report(self.scheduler, self.source, job, state);
    }

    async fn dispatch(&mut self, job: &Job) -> Result<Job, &'static str> {
        let s = self.scheduler;
        self.check_account()?;
        if s.0
            .lock()
            .unwrap()
            .values()
            .any(|t| t.attempted.get(&job.thread) == Some(&job.turn))
        {
            return Err("duplicate");
        }
        let mut client = Client::connect_queue().await.map_err(|_| "queue_failed")?;
        let identity = client
            .call("account/rateLimits/read", Value::Null)
            .await
            .map_err(|_| "account_failed")?;
        if identity["accountId"] != self.expected {
            return Err("unverified");
        }
        if !client.queued(&job.thread).await?.is_empty() {
            return Err("queue_busy");
        }
        check_latest(&mut client, job, self.options.auto_resume).await?;
        self.check_account()?;
        {
            let mut map = s.0.lock().unwrap();
            claim(&mut map, self.source, job)?;
            save(&map).map_err(|_| "save_failed")?;
        }
        let message = uuid::Uuid::new_v4().to_string();
        let receipt = client
            .enqueue(&job.thread, &message, &self.options.resume_prompt)
            .await;
        let queued_id = match receipt {
            Ok(id) => id,
            Err("unconfirmed") => {
                client.close().await;
                return Err(cancel(job, &message, None).await);
            }
            Err(reason) => return Err(reason),
        };
        report(s, self.source, job, "submitted");
        let result = match self.handoff(&mut client, job, &message, &queued_id).await {
            Ok(started) => started,
            Err(reason) => {
                log::warn!("Codex recovery: desktop handoff not confirmed ({reason})");
                client.close().await;
                let state = cancel(job, &message, Some(&queued_id)).await;
                if reason == "open_failed" && state == "withdrawn" {
                    return Err("open_failed");
                }
                return Err(state);
            }
        };
        client.close().await;
        Ok(result)
    }
}

// Use a fresh connection even when the write reply was lost. A random message
// ID and, when available, the receipt must both match. Never clear the queue.
async fn cancel(job: &Job, message: &str, receipt: Option<&str>) -> &'static str {
    let Ok(mut client) = Client::connect_queue().await else {
        return "queue_pending";
    };
    let Ok(entries) = client.queued(&job.thread).await else {
        return "queue_pending";
    };
    let Some(entry) = entries.iter().find(|q| q["clientUserMessageId"] == message) else {
        return "unconfirmed";
    };
    let Some(id) = entry["id"].as_str() else {
        return "queue_pending";
    };
    if receipt.is_some_and(|v| v != id) || client.withdraw(&job.thread, id).await.is_err() {
        return "queue_pending";
    }
    "withdrawn"
}

fn begin(s: &Scheduler, id: &str, plan: &Plan, proceed: bool) -> bool {
    let mut map = s.0.lock().unwrap();
    let Some(timer) = map.get_mut(id) else {
        return false;
    };
    timer.record_selection();
    timer.recovery.clear();
    timer.recovery_titles.clear();
    if proceed {
        timer.recovery_titles.clone_from(&plan.titles);
        timer.recovery.extend(
            plan.jobs
                .iter()
                .map(|job| Report::new(&job.thread, "queued")),
        );
        timer.recovery.extend(
            plan.unread
                .iter()
                .map(|thread| Report::new(thread, "read_failed")),
        );
    }
    timer.status = "recovering".into();
    timer.last_event = timer.status.clone();
    timer.last_at = Utc::now().timestamp();
    if save(&map).is_err() {
        if let Some(timer) = map.get_mut(id) {
            for r in &mut timer.recovery {
                r.set("save_failed");
            }
        }
        return false;
    }
    true
}

fn stop_queue(s: &Scheduler, id: &str, state: &str, event: &'static str) -> &'static str {
    let mut map = s.0.lock().unwrap();
    if let Some(timer) = map.get_mut(id) {
        for item in &mut timer.recovery {
            if item.state == "queued" {
                item.set(state);
            }
        }
    }
    event
}

// A wake time is a hint for scheduling a fresh check, never permission to exit.
// A long sleep can end early, and a new sleep may start in the same turn.
fn next_check(deadlines: &[i64], now_ms: i64) -> (Duration, i64) {
    let Some(&wake) = deadlines.iter().filter(|&&t| t > now_ms).min() else {
        return (Duration::from_secs(5), 0);
    };
    let delay = (wake.saturating_sub(now_ms) as u64).min(15_000);
    (Duration::from_millis(delay + 250), wake)
}

async fn refresh(plan: &Plan) -> Result<Plan, ()> {
    let mut reader = Client::connect().await?;
    let mut current = Plan {
        since: plan.since,
        ..Default::default()
    };
    scan(&mut reader, &mut current, &plan.live_turns).await?;
    if let Some(id) = plan.pinned.as_deref() {
        let job = latest(&mut reader, id).await?.ok_or(())?;
        if job.busy() {
            current.live = true;
            current.live_turns.insert(job.thread, job.turn);
        }
    }
    Ok(current)
}

async fn wait_for_idle(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    other: &str,
    plan: &mut Plan,
    proceed: bool,
) -> Result<(), &'static str> {
    if plan.incomplete() {
        return Err("scan_failed");
    }
    let until = tokio::time::Instant::now() + IDLE_LIMIT;
    let mut last_error = "desktop_busy";
    let mut waiting = false;
    loop {
        if !still_active(s, other) {
            return Err("unverified");
        }
        if tokio::time::Instant::now() >= until {
            return Err(last_error);
        }
        let check = tokio::time::timeout(Duration::from_secs(20), refresh(plan));
        let mut wake_times = Vec::new();
        match tokio::time::timeout_at(until, check).await {
            Ok(Ok(Ok(current))) if !current.incomplete() => {
                let before = plan.jobs.len();
                plan.collect_late_failures(&current);
                if plan.jobs.len() != before {
                    log::info!(
                        "Codex recovery: additional quota failures={}, total={}",
                        plan.jobs.len() - before,
                        plan.jobs.len()
                    );
                    if !begin(s, id, plan, proceed) {
                        return Err("recovery_aborted");
                    }
                }
                if !current.live {
                    if waiting {
                        // Scan once more after the network lookup in case
                        // another desktop turn started in the meantime.
                        if !desktop::matches_account(m, other).await {
                            return Err("unverified");
                        }
                        waiting = false;
                        continue;
                    }
                    log::info!(
                        "Codex recovery: desktop idle, rechecked {} candidate(s)",
                        plan.jobs.len()
                    );
                    return Ok(());
                }
                last_error = "desktop_busy";
                wake_times = activity::deadlines(&current.live_turns).await;
            }
            _ => last_error = "scan_failed",
        }
        let (delay, wake) = next_check(&wake_times, Utc::now().timestamp_millis());
        let changed = {
            let mut map = s.0.lock().unwrap();
            let timer = map.get_mut(id).ok_or("recovery_aborted")?;
            timer.wait_wake_at.replace(wake) != Some(wake)
        };
        if changed {
            let remaining = wake.saturating_sub(Utc::now().timestamp_millis()).max(0);
            log::info!("Codex recovery: waiting for idle, reason={last_error}, next known wake in {remaining} ms (0=unknown)");
        }
        waiting = true;
        let next = (tokio::time::Instant::now() + delay).min(until);
        tokio::time::sleep_until(next).await;
    }
}

pub(super) async fn run(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    other: &str,
    o: &Options,
    mut plan: Plan,
    guard: tokio::sync::MutexGuard<'_, ()>,
) -> &'static str {
    // The timer watchdog must not cancel a recovery during a long sleep.
    if !begin(s, id, &plan, o.proceed) {
        return "recovery_aborted";
    }
    let idle = wait_for_idle(s, m, id, other, &mut plan, o.proceed).await;
    if let Some(timer) = s.0.lock().unwrap().get_mut(id) {
        timer.wait_wake_at = None;
    }
    if let Err(reason) = idle {
        let state = match reason {
            "scan_failed" => "read_failed",
            "recovery_aborted" => "aborted",
            _ => reason,
        };
        return stop_queue(s, id, state, reason);
    }
    if !still_active(s, other) {
        return stop_queue(s, id, "unverified", "unverified");
    }
    let pending = match desktop::prepare_restart(plan.target(), true).await {
        Ok(launch) => launch,
        Err(()) => return stop_queue(s, id, "restart_failed", "restart_failed"),
    };
    if o.proceed && !plan.jobs.is_empty() {
        if pending.wait_for_exit().await.is_err() {
            return stop_queue(s, id, "desktop_busy", "desktop_busy");
        }
        // Restore the app even if all handoffs have to be skipped.
        let expected = if !still_active(s, other) || !desktop::matches_account(m, other).await {
            Err("unverified")
        } else {
            m.chatgpt_account_id_for_account(other)
                .await
                .map_err(|_| "account_failed")
        };
        let expected = match expected {
            Ok(account) => account,
            Err(reason) => {
                let result = stop_queue(s, id, reason, "unverified");
                return if desktop::open_thread(None).await.is_ok() {
                    result
                } else {
                    "open_failed"
                };
            }
        };
        let mut batch = Batch {
            scheduler: s,
            source: id,
            target: other,
            expected: &expected,
            options: o,
            opened: false,
        };
        let outcome = run_queue(&plan.jobs, &mut batch).await;
        if !batch.opened && desktop::open_thread(None).await.is_err() {
            return "open_failed";
        }
        drop(guard);
        return match outcome {
            Ok((running, all_ok)) => batch.monitor(running, all_ok).await,
            Err(reason) => stop_queue(s, id, reason, "unverified"),
        };
    }
    let launch = match pending.open().await {
        Ok(launch) => launch,
        Err(()) => return "open_failed",
    };
    if plan.target().is_none() {
        return "no_match";
    }
    if o.proceed {
        "completed"
    } else if launch == desktop::Launch::Resident {
        "reopen"
    } else {
        "opened"
    }
}

// Delivery is ordered, execution is independent. Only a global identity
// failure stops the rest of the batch. Never retry an uncertain handoff.
async fn run_queue(
    jobs: &[Job],
    delivery: &mut impl Delivery,
) -> Result<(Vec<Job>, bool), &'static str> {
    let mut running = Vec::new();
    let mut all_ok = true;
    for job in jobs {
        delivery.notify(job, "checking");
        let state = match delivery.dispatch(job).await {
            Ok(started) => {
                delivery.notify(job, "running");
                let Some(state) = outcome(&started) else {
                    running.push(started);
                    continue;
                };
                state
            }
            Err(reason) => reason,
        };
        delivery.notify(job, state);
        all_ok &= state == "completed";
        if matches!(state, "unverified" | "account_failed") {
            for active in &running {
                delivery.notify(active, "unverified");
            }
            return Err(state);
        }
    }
    Ok((running, all_ok))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quota_job(thread: &str, ended: i64) -> Job {
        Job::parse(
            thread,
            &json!({
                "id":"original","status":"failed","completedAt":ended,
                "error":{"codexErrorInfo":"usageLimitExceeded"}
            }),
        )
        .unwrap()
    }

    #[test]
    fn queue_titles_are_ephemeral_and_never_use_message_previews() {
        let mut plan = Plan::default();
        plan.remember_title("first", &json!({"preview":"secret prompt"}));
        plan.remember_title("second", &json!({"name":"   ", "preview":"secret prompt"}));
        plan.remember_title("third", &json!({"name":"  Batch title  "}));
        assert_eq!(plan.titles.len(), 1);
        assert_eq!(plan.titles["third"], "Batch title");
        let timer = Timer {
            recovery_titles: plan.titles,
            ..Default::default()
        };
        assert!(!serde_json::to_string(&timer)
            .unwrap()
            .contains("Batch title"));
    }

    #[test]
    fn waiting_preserves_the_first_failure_and_collects_only_the_original_live_turn() {
        let mut plan = Plan {
            jobs: vec![quota_job("first", 10)],
            live_turns: BTreeMap::from([
                ("late".into(), "original".into()),
                ("manual".into(), "older".into()),
            ]),
            ..Default::default()
        };
        let current = Plan {
            jobs: vec![
                quota_job("unrelated", 1001),
                quota_job("manual", 1002),
                quota_job("late", 1003),
            ],
            ..Default::default()
        };
        plan.collect_late_failures(&current);
        plan.collect_late_failures(&current);
        assert_eq!(plan.jobs, [quota_job("first", 10), quota_job("late", 1003)]);
        let mut pinned = Plan {
            pinned: Some("first".into()),
            live_turns: plan.live_turns,
            ..Default::default()
        };
        pinned.collect_late_failures(&current);
        assert!(pinned.jobs.is_empty());
    }

    #[test]
    fn rechecks_near_the_first_wake_and_polls_for_early_wakes() {
        assert_eq!(
            next_check(&[2000, 1000, 1500], 1000),
            (Duration::from_millis(750), 1500)
        );
        assert_eq!(next_check(&[1000, 999], 1000), (Duration::from_secs(5), 0));
        assert_eq!(
            next_check(&[148000], 1000),
            (Duration::from_millis(15250), 148000)
        );
    }

    #[test]
    fn only_recent_structured_quota_failures_are_automatic() {
        let good = quota_job("a", 1000);
        assert!(good.eligible(true, 1600));
        assert!(!good.eligible(true, 1601));
        assert!(!good.eligible(true, 999));
        for code in [
            "rateLimitExceeded",
            "sessionBudgetExceeded",
            "unauthorized",
            "other",
        ] {
            let job = Job::parse(
                "b",
                &json!({"id":"t","status":"failed","completedAt":1000,
                "error":{"codexErrorInfo":code,"message":"usageLimitExceeded"}}),
            )
            .unwrap();
            assert!(!job.eligible(true, 1000));
        }
        for status in ["completed", "inProgress", "interrupted"] {
            let mut job = good.clone();
            job.status = status.into();
            assert!(!job.eligible(true, 1000));
        }
        assert!(Job::parse("b", &json!({"status":"failed"})).is_none());
    }

    #[derive(Default)]
    struct TestDelivery {
        events: Vec<String>,
        account_changed: bool,
    }

    impl Delivery for TestDelivery {
        fn notify(&mut self, job: &Job, state: &'static str) {
            self.events.push(format!("{}:{state}", job.thread));
        }

        async fn dispatch(&mut self, job: &Job) -> Result<Job, &'static str> {
            if self.account_changed {
                return Err("unverified");
            }
            if job.thread == "b" {
                return Err("unconfirmed");
            }
            Ok(Job {
                thread: job.thread.clone(),
                turn: format!("new-{}", job.thread),
                status: "inProgress".into(),
                quota: false,
                ended: None,
            })
        }
    }

    #[tokio::test]
    async fn hands_off_the_next_thread_while_the_first_is_still_running() {
        let jobs = [
            quota_job("a", 100),
            quota_job("b", 101),
            quota_job("c", 102),
        ];
        let mut delivery = TestDelivery::default();
        let (running, all_ok) = run_queue(&jobs, &mut delivery).await.unwrap();
        assert!(!all_ok);
        assert_eq!(
            delivery.events,
            [
                "a:checking",
                "a:running",
                "b:checking",
                "b:unconfirmed",
                "c:checking",
                "c:running"
            ]
        );
        assert_eq!(
            running.iter().map(|j| j.turn.as_str()).collect::<Vec<_>>(),
            ["new-a", "new-c"]
        );
    }

    #[tokio::test]
    async fn an_unverified_account_stops_all_further_submissions() {
        let jobs = [quota_job("a", 100), quota_job("b", 101)];
        let mut delivery = TestDelivery {
            account_changed: true,
            ..Default::default()
        };
        let result = run_queue(&jobs, &mut delivery).await;
        assert_eq!(result, Err("unverified"));
        assert_eq!(delivery.events, ["a:checking", "a:unverified"]);
    }

    #[test]
    fn live_desktop_turn_is_never_resumed_even_if_it_looks_interrupted() {
        let mut job = quota_job("a", 1000);
        job.status = "interrupted".into();
        job.ended = None;
        assert!(job.busy());
        assert!(!job.eligible(false, 1001));
        assert!(!job.eligible(true, 1001));
        job.ended = Some(1000);
        assert!(job.eligible(false, 1001));
        assert!(!job.eligible(true, 1001));
    }

    #[test]
    fn only_local_desktop_main_threads_qualify() {
        let row = json!({"id":uuid::Uuid::new_v4().to_string(),"originator":"Codex Desktop",
            "source":"vscode","modelProvider":"openai","ephemeral":false});
        assert!(desktop_thread(&row));
        for (key, val) in [
            ("ephemeral", json!(true)),
            ("source", json!("exec")),
            ("originator", json!("unrelated")),
            ("parentThreadId", json!("parent")),
            ("modelProvider", json!("other")),
            ("id", json!("bad")),
        ] {
            let mut modified = row.clone();
            modified[key] = val;
            assert!(!desktop_thread(&modified));
        }
    }

    #[test]
    fn oldest_first_and_manual_followup_skips_only_that_thread() {
        let mut plan = Plan {
            jobs: vec![
                quota_job("c", 102),
                quota_job("a", 100),
                quota_job("b", 101),
            ],
            ..Default::default()
        };
        plan.sort();
        assert_eq!(plan.target(), Some("a"));
        let mut processed = Vec::new();
        for job in &plan.jobs {
            let mut latest = job.clone();
            if job.thread == "b" {
                latest.turn = "manual".into();
            }
            if unchanged(job, Some(&latest)).is_ok() {
                processed.push(job.thread.as_str());
            }
        }
        assert_eq!(processed, ["a", "c"]);
        assert_eq!(unchanged(&plan.jobs[0], None), Err("changed"));
        let mut current = plan.jobs[0].clone();
        current.status = "completed".into();
        assert_eq!(unchanged(&plan.jobs[0], Some(&current)), Err("changed"));
    }

    #[test]
    fn claim_survives_restart_and_prevents_cross_account_replay() {
        let job = quota_job("a", 101);
        let mut map = Timers::new();
        for key in ["first", "second"] {
            map.insert(
                key.into(),
                Timer {
                    recovery: vec![Report::new("a", "checking")],
                    ..Default::default()
                },
            );
        }
        assert_eq!(claim(&mut map, "first", &job), Ok(()));
        let mut reloaded: Timers =
            serde_json::from_str(&serde_json::to_string(&map).unwrap()).unwrap();
        assert_eq!(claim(&mut reloaded, "second", &job), Err("duplicate"));
        let mut new_job = job;
        new_job.turn = "new".into();
        assert_eq!(claim(&mut reloaded, "second", &new_job), Ok(()));
    }

    #[test]
    fn interrupted_batch_keeps_confirmations_without_replaying() {
        let mut t = Timer {
            status: "recovering".into(),
            recovery: vec![
                Report::new("a", "completed"),
                Report::new("b", "queued"),
                Report::new("c", "queued"),
                Report::new("d", "submitting"),
            ],
            ..Default::default()
        };
        t.recovery[1].set("submitted");
        t.recovery[1].set("running");
        normalize(&mut t, true);
        assert_eq!(t.last_event, "recovery_aborted");
        assert!(t.recovery[1].started && t.recovery[1].submitted);
        let states: Vec<_> = t.recovery.iter().map(|r| r.state.as_str()).collect();
        assert_eq!(
            states,
            ["completed", "unconfirmed", "aborted", "unconfirmed"]
        );
    }

    #[test]
    fn legacy_settings_stay_pinned_and_custom_instruction_is_independent() {
        let mut t: Timer = serde_json::from_value(
            json!({"options":{"proceed":true,"resume":"old","prompt":"hi"}}),
        )
        .unwrap();
        normalize(&mut t, true);
        assert!(!t.options.auto_resume);
        assert_eq!(t.options.resume_prompt, "继续");
        assert_eq!(t.options.resume, "old");
        for automatic in [false, true] {
            t.options.auto_resume = automatic;
            t.options.resume_prompt = V7_PROMPT.into();
            normalize(&mut t, true);
            assert_eq!(t.options.resume_prompt, "继续");
        }
        t.options.resume_prompt = "按上次计划继续".into();
        normalize(&mut t, true);
        assert_eq!(t.options.resume_prompt, "按上次计划继续");
        assert_eq!(t.options.prompt, "hi");
        let mut new = Timer::default();
        normalize(&mut new, false);
        assert_eq!(new.options.resume_prompt, "继续");
    }

    #[test]
    fn queue_is_not_a_receipt_for_a_started_turn() {
        let original = quota_job("a", 120);
        let mut page = json!({"data":[
            {"id":"new","status":"interrupted","startedAt":121,"items":[]},
            {"id":"original"}
        ]});
        // A new turn can be visible before its userMessage is persisted.
        assert_eq!(observed(&original, &page, "mine"), Ok(None));
        page["data"][0]["items"] =
            json!([{"type":"userMessage","clientId":"manual","text":"继续"}]);
        assert_eq!(observed(&original, &page, "mine"), Err("changed"));
        page["data"][0]["items"][0]["clientId"] = json!("mine");
        let started = observed(&original, &page, "mine").unwrap().unwrap();
        assert_eq!(outcome(&started), None);
        page["data"][0]["status"] = json!("completed");
        page["data"][0]["completedAt"] = json!(124);
        assert_eq!(
            outcome(&observed(&original, &page, "mine").unwrap().unwrap()),
            Some("completed")
        );
        page["data"][1]["id"] = json!("intervening");
        assert_eq!(observed(&original, &page, "mine"), Err("changed"));
    }

    #[test]
    fn receipt_history_survives_an_interrupted_handoff() {
        let mut t = Timer {
            recovery: vec![Report::new("a", "queued")],
            ..Default::default()
        };
        t.recovery[0].set("submitted");
        abort(&mut t);
        assert_eq!(t.recovery[0].state, "queue_pending");
        assert!(t.recovery[0].submitted);
        assert!(!t.recovery[0].started);
    }
}
