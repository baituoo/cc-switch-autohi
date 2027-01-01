//! Snapshot failed desktop turns before changing accounts. Only their ids,
//! structured status and timestamps enter the queue. Never log conversation text.
use super::*;
use desktop::{desktop_thread, Client};
use serde_json::{json, Value};
use std::collections::HashSet;

mod activity;
pub(super) mod backlog;
mod history;
pub(super) mod monitor;
pub(super) mod scheduled;

const RECENT: i64 = 600;
const IDLE_LIMIT: Duration = Duration::from_secs(600);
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

// Synthesize a safe view without exposing private turn or login identifiers.
pub(super) fn present(t: &mut Timer, sessions: bool) {
    if sessions {
        backlog::present(t);
        if !t.watching.is_empty() && t.deferred.is_empty() && t.status != "recovering" {
            t.status = "monitoring".into();
            t.last_event = t.status.clone();
        }
    } else {
        t.recovery.clear();
        t.recovery_titles.clear();
    }
    t.watching.clear();
    t.deferred = Default::default();
}

pub(super) fn abort(t: &mut Timer) {
    for r in &mut t.recovery {
        match r.state.as_str() {
            "queued" | "checking" => r.set("aborted"),
            "submitted" => r.set("queue_pending"),
            "running" if t.watching.contains_key(&r.thread_id) => {}
            "submitting" | "running" => r.set("unconfirmed"),
            _ => {}
        }
    }
    t.status = "recovery_aborted".into();
    t.last_event = t.status.clone();
    t.last_at = Utc::now().timestamp();
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Job {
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
    fn quota_in(&self, since: i64, now: i64) -> bool {
        self.status == "failed"
            && self.quota
            && self.ended.is_some_and(|ts| (since..=now).contains(&ts))
    }

    fn eligible(&self, auto: bool, now: i64) -> bool {
        if auto {
            self.quota_in(now - RECENT, now)
        } else {
            matches!(self.status.as_str(), "failed" | "interrupted") && !self.busy()
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    // Keep the discovery window fixed while waiting, even for long sleeps.
    since: i64,
    // Seconds resolution. A previously unseen turn must have ended strictly
    // before the provider write; a first-scan live turn must match by ID.
    switch_at: Option<i64>,
    jobs: Vec<Job>,
    unread: Vec<String>,
    // Desktop titles only. Never fall back to the message preview or save to disk.
    titles: BTreeMap<String, String>,
    incomplete: bool,
    // A second simultaneous failure may still be missing even when one is visible.
    index_pending: bool,
    live: bool,
    // Only these exact turns may join with a post-switch end time.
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
    pub(super) fn seal_before_switch(&mut self) {
        self.switch_at = Some(Utc::now().timestamp());
    }

    fn collect_late_failures(&mut self, current: &Plan) {
        if self.pinned.is_some() {
            return;
        }
        for job in &current.jobs {
            if self.jobs.iter().any(|known| known.thread == job.thread) {
                continue;
            }
            if !job.quota_in(self.since, i64::MAX) {
                continue;
            }
            let original = self.live_turns.get(&job.thread);
            let pre_switch = self
                .switch_at
                .is_some_and(|end| job.ended.is_some_and(|at| (self.since..end).contains(&at)));
            if original.map_or(pre_switch, |turn| turn == &job.turn) {
                trace_thread(
                    &job.thread,
                    "recheck",
                    if original.is_some() {
                        "original_live_turn"
                    } else {
                        "missed_before_switch"
                    },
                );
                if let Some(name) = current.titles.get(&job.thread) {
                    self.titles.insert(job.thread.clone(), name.clone());
                }
                self.jobs.push(job.clone());
            } else {
                trace_thread(&job.thread, "recheck", "new_or_changed_turn");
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
    fn needs_index_retry(&self, current: &Plan) -> bool {
        self.pinned.is_none()
            && (self.jobs.is_empty() || self.index_pending || current.index_pending)
    }
}

// Keep discovery and validation independent of the queue's write interface.
trait Reader: Send {
    fn request(
        &mut self,
        method: &'static str,
        params: Value,
    ) -> impl std::future::Future<Output = Result<Value, ()>> + Send;
}
impl Reader for Client {
    async fn request(&mut self, method: &'static str, params: Value) -> Result<Value, ()> {
        self.call(method, params).await
    }
}

async fn latest(client: &mut impl Reader, id: &str) -> Result<Option<Job>, ()> {
    let page = client
        .request(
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

// Do not log paths, account data, prompt text or full session identifiers.
fn trace_thread(id: &str, source: &'static str, reason: &'static str) {
    if let Ok(uuid) = uuid::Uuid::parse_str(id) {
        let short = uuid.as_u128() & 0xff_ffff;
        if source == "scheduled" {
            log::info!("Codex scheduled: thread={short:06x} state={reason}");
        } else {
            log::info!("Codex recovery: thread={short:06x} source={source} reason={reason}");
        }
    }
}

impl Plan {
    fn record(&mut self, job: Job, source: &'static str, now: i64) {
        if job.busy() {
            trace_thread(&job.thread, source, "active");
            self.live = true;
            self.live_turns.insert(job.thread, job.turn);
        } else if job.quota_in(self.since, now) {
            trace_thread(&job.thread, source, "quota_candidate");
            self.jobs.push(job);
        } else {
            let reason = match job.status.as_str() {
                "failed" if !job.quota => "other_error",
                "failed" if job.ended.is_none() => "missing_end",
                "failed" => "outside_window",
                "completed" => "completed",
                _ => "not_quota_failure",
            };
            trace_thread(&job.thread, source, reason);
        }
    }

    fn reconcile(&mut self, id: &str, rpc: Option<Job>, hint: Option<Job>, now: i64) {
        self.index_pending |= rpc.is_none();
        match (rpc, hint) {
            (None, None) => trace_thread(id, "rpc", "no_turn"),
            (None, Some(local)) => {
                trace_thread(id, "rpc", "no_turn");
                self.record(local, "sqlite", now);
            }
            (Some(remote), Some(local)) if !remote.busy() && local.busy() => {
                self.record(local, "sqlite", now);
            }
            // A stale RPC page may still end at the preceding completed turn.
            // A different, newer RPC turn always wins over an old index row.
            (Some(remote), Some(local)) if !remote.busy() && remote.ended < local.ended => {
                self.index_pending = true;
                trace_thread(id, "rpc", "older_turn");
                self.record(local, "sqlite", now);
            }
            (Some(remote), _) => self.record(remote, "rpc", now),
        }
    }
}

async fn scan(
    client: &mut Client,
    plan: &mut Plan,
    watched: &BTreeMap<String, String>,
) -> Result<(), ()> {
    let hints = history::recent(plan.since).await;
    scan_with(client, plan, watched, hints).await
}

async fn scan_with(
    client: &mut impl Reader,
    plan: &mut Plan,
    watched: &BTreeMap<String, String>,
    mut hints: BTreeMap<String, Job>,
) -> Result<(), ()> {
    let mut seen = HashSet::new();
    let mut cursor = Value::Null;
    let mut stale = 0;
    let mut excluded = 0;
    // Include local desktop history even when the user opened the project
    // under a different login. This scope is explicit in the opt-in UI.
    for _ in 0..10 {
        let page = client
            .request(
                "thread/list",
                json!({
                    "cursor":cursor, "limit":100, "sortKey":"updated_at","sortDirection":"desc",
                    "archived":false,"currentAccountOnly":false,"sourceKinds":["vscode"],"modelProviders":["openai"]
                }),
            )
            .await?;
        let mut end = false;
        for t in page["data"].as_array().ok_or(())? {
            let id = t["id"].as_str().unwrap_or_default();
            if !desktop_thread(t) {
                hints.remove(id);
                excluded += 1;
                if t["updatedAt"].as_i64().is_some_and(|v| v >= plan.since) {
                    trace_thread(id, "rpc", "not_desktop_main");
                }
                continue;
            }
            let active = t["status"]["type"] == "active";
            if !active
                && !watched.contains_key(id)
                && !hints.contains_key(id)
                && t["updatedAt"].as_i64().is_some_and(|v| v < plan.since)
            {
                end = true;
                stale += 1;
                continue;
            }
            if !seen.insert(id.to_string()) {
                continue;
            }
            let hint = hints.remove(id);
            if active {
                trace_thread(id, "rpc", "active");
                plan.live = true;
                // Keep watching even if the active turn ID is not visible yet.
                // An unknown ID can never authorize a post-switch follow-up.
                let turn = latest(client, id)
                    .await
                    .ok()
                    .flatten()
                    .or_else(|| hint.filter(Job::busy))
                    .map(|job| job.turn)
                    .unwrap_or_default();
                plan.live_turns.insert(id.to_owned(), turn);
                continue;
            }
            match latest(client, id).await {
                Ok(None) if watched.contains_key(id) => {
                    trace_thread(id, "rpc", "watched_turn_missing");
                    plan.unread.push(id.to_owned());
                }
                Ok(job) => {
                    plan.reconcile(id, job, hint, Utc::now().timestamp());
                    if plan.jobs.last().is_some_and(|job| job.thread == id) {
                        plan.remember_title(id, t);
                    }
                }
                Err(()) => {
                    trace_thread(id, "rpc", "read_failed");
                    plan.unread.push(id.to_owned());
                }
            }
        }
        cursor = page["nextCursor"].clone();
        if !cursor.is_string() || (end && watched.keys().all(|id| seen.contains(id))) {
            // An omitted row can be discovered locally. Dispatch still needs
            // an exact, fresh desktop RPC match before it may enqueue anything.
            let omitted = hints.len();
            for (id, job) in hints {
                trace_thread(&id, "rpc", "not_listed");
                plan.index_pending = true;
                if !watched.contains_key(&id) {
                    plan.record(job, "sqlite", Utc::now().timestamp());
                }
            }
            // A disappeared active thread is not evidence of an idle desktop.
            plan.unread
                .extend(watched.keys().filter(|id| !seen.contains(*id)).cloned());
            log::info!(
                "Codex recovery: scan recent={} stale={stale} excluded={excluded} index_only={omitted} candidates={} unread={}",
                seen.len(), plan.jobs.len(), plan.unread.len()
            );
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
fn check_duplicate(s: &Scheduler, job: &Job) -> Result<(), &'static str> {
    if s.0
        .lock()
        .unwrap()
        .values()
        .any(|t| t.attempted.get(&job.thread) == Some(&job.turn))
    {
        return Err("duplicate");
    }
    Ok(())
}

fn claim(
    map: &mut Timers,
    id: &str,
    job: &Job,
    scheduled_id: Option<&str>,
) -> Result<(), &'static str> {
    if map
        .values()
        .any(|t| t.attempted.get(&job.thread) == Some(&job.turn))
    {
        return Err("duplicate");
    }
    let timer = map.get_mut(id).ok_or("aborted")?;
    if let Some(message) = scheduled_id {
        scheduled::claim(timer, job, message)?;
    } else {
        let item = timer
            .recovery
            .iter_mut()
            .find(|r| r.thread_id == job.thread && r.state == "checking")
            .ok_or("aborted")?;
        item.set("submitting");
    }
    timer.attempted.insert(job.thread.clone(), job.turn.clone());
    // The durable guard and removal must be in the same pre-enqueue write.
    // Never reissue a message if the desktop receipt was lost.
    for timer in map.values_mut() {
        timer.deferred.remove(job);
    }
    Ok(())
}

fn update_report(t: &mut Timer, job: &Job, state: &'static str) -> bool {
    if matches!(state, "changed" | "queue_busy" | "duplicate") {
        backlog::cancel(t, job);
    }
    let Some(item) = t.recovery.iter_mut().find(|r| r.thread_id == job.thread) else {
        return false;
    };
    item.set(state);
    // Persist the exact successor with its own receipt. A crash or an
    // account mismatch on the next item cannot erase a confirmed start.
    if state == "running" && job.busy() {
        t.watching.insert(job.thread.clone(), job.turn.clone());
    }
    true
}

fn report(s: &Scheduler, id: &str, job: &Job, state: &'static str) {
    let mut map = s.0.lock().unwrap();
    if let Some(t) = map.get_mut(id) {
        if !update_report(t, job, state) {
            return;
        }
        log::info!("Codex recovery: item state={state}");
        trace_thread(&job.thread, "delivery", state);
        if save(&map).is_err() {
            log::warn!("Codex recovery: could not persist item state");
        }
    }
}

fn still_active(s: &Scheduler, id: &str) -> bool {
    sessions_enabled() && active(s).as_deref() == Some(id) && rotating(s, id)
}

async fn check_ready(reader: &mut Client, job: &Job, auto: bool) -> Result<(), &'static str> {
    check_latest(reader, job, auto).await?;
    if !reader.queued(&job.thread).await?.is_empty() {
        return Err("queue_busy");
    }
    Ok(())
}

async fn check_latest(reader: &mut Client, job: &Job, auto: bool) -> Result<(), &'static str> {
    check_remote(reader, job, auto).await?;
    if auto {
        history::verify(job).await?;
    }
    Ok(())
}

async fn check_remote(reader: &mut impl Reader, job: &Job, auto: bool) -> Result<(), &'static str> {
    // Recheck a still-empty page briefly. Never retry a queue write or a
    // changed turn, and do not proceed on the strength of SQLite alone.
    for attempt in 0..=2 {
        match confirm_remote(reader, job, auto).await {
            Err("not_indexed") if auto && attempt < 2 => {
                trace_thread(&job.thread, "rpc", "waiting_for_index");
                tokio::time::sleep(Duration::from_millis(750)).await;
            }
            Err("not_indexed") => return Err("read_failed"),
            result => return result,
        }
    }
    Err("read_failed")
}

async fn confirm_remote(
    reader: &mut impl Reader,
    job: &Job,
    auto: bool,
) -> Result<(), &'static str> {
    let page = reader
        .request(
            "thread/list",
            json!({
                "includedThreadIds":[job.thread], "modelProviders":["openai"], "archived":false,
                "currentAccountOnly":false,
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
        .ok_or("not_indexed")?;
    if t["modelProvider"] != "openai" || (auto && !desktop_thread(t)) {
        return Err("changed");
    }
    if t["status"]["type"] == "active" {
        return Err("busy");
    }
    let current = latest(reader, &job.thread)
        .await
        .map_err(|_| "read_failed")?;
    if current.is_none() {
        return Err("not_indexed");
    }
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
    // Reconciliation after a restart can also see later manual turns.
    // Only the direct successor of the original turn can be our receipt.
    let turns = turns
        .windows(2)
        .find(|pair| pair[1]["id"] == job.turn)
        .unwrap_or(turns);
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

#[derive(Clone, Copy)]
enum Trigger<'a> {
    Switch { auto: bool, prompt: &'a str },
    Scheduled { prompt: &'a str },
}

impl<'a> Trigger<'a> {
    fn prompt(self) -> &'a str {
        match self {
            Self::Switch { prompt, .. } | Self::Scheduled { prompt } => prompt,
        }
    }

    fn verify_desktop(self) -> bool {
        !matches!(self, Self::Switch { auto: false, .. })
    }
}

struct Batch<'a> {
    scheduler: &'a Scheduler,
    source: &'a str,
    target: &'a str,
    expected: &'a str,
    trigger: Trigger<'a>,
    opened: bool,
}

impl Batch<'_> {
    fn check_account(&self) -> Result<(), &'static str> {
        let valid = match self.trigger {
            Trigger::Switch { .. } => still_active(self.scheduler, self.target),
            Trigger::Scheduled { .. } => scheduled::active_account(self.scheduler, self.target),
        };
        valid.then_some(()).ok_or("unverified")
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
        if !entries.is_empty() {
            if entries.len() != 1
                || entries[0]["id"] != queued_id
                || entries[0]["clientUserMessageId"] != message
            {
                return Err("queue_busy");
            }
            check_latest(client, job, self.trigger.verify_desktop()).await?;
            self.check_account()?;
            desktop::open_thread(Some(&job.thread))
                .await
                .map_err(|_| "open_failed")?;
            self.opened = true;
        }
        // An already-open desktop can dequeue before the receipt is read.
        // An empty queue alone is never proof that our message started.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            self.check_account()?;
            if let Some(started) = confirmed_start(client, job, message, 2).await? {
                return Ok(started);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("timeout");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

async fn confirmed_start(
    client: &mut Client,
    job: &Job,
    message: &str,
    limit: u32,
) -> Result<Option<Job>, &'static str> {
    let page = client
        .call(
            "thread/turns/list",
            json!({"threadId":job.thread,"limit":limit,"sortDirection":"desc","itemsView":"summary","deferImages":true}),
        )
        .await
        .map_err(|_| "read_failed")?;
    let Some(started) = observed(job, &page, message)? else {
        return Ok(None);
    };
    if client
        .queued(&job.thread)
        .await?
        .iter()
        .any(|q| q["clientUserMessageId"] == message)
    {
        return Ok(None);
    }
    Ok(Some(started))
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
        self.check_account()?;
        let client = Client::connect_queue().await.map_err(|_| "queue_failed")?;
        self.dispatch_with_client(job, client).await
    }
}

impl Batch<'_> {
    async fn dispatch_with_client(
        &mut self,
        job: &Job,
        mut client: Client,
    ) -> Result<Job, &'static str> {
        let s = self.scheduler;
        self.check_account()?;
        check_duplicate(s, job)?;
        let identity = client
            .call("account/rateLimits/read", Value::Null)
            .await
            .map_err(|_| "account_failed")?;
        if identity["accountId"] != self.expected {
            return Err("unverified");
        }
        check_ready(&mut client, job, self.trigger.verify_desktop()).await?;
        self.check_account()?;
        let message = uuid::Uuid::new_v4().to_string();
        {
            let mut map = s.0.lock().unwrap();
            let mut updated = map.clone();
            let scheduled_id =
                matches!(self.trigger, Trigger::Scheduled { .. }).then_some(message.as_str());
            claim(&mut updated, self.source, job, scheduled_id)?;
            save(&updated).map_err(|_| "save_failed")?;
            *map = updated;
        }
        let receipt = client
            .enqueue(&job.thread, &message, self.trigger.prompt())
            .await;
        let queued_id = match receipt {
            Ok(id) => id,
            Err("unconfirmed") => {
                client.close().await;
                return Err(cancel(job, &message, None).await);
            }
            Err(reason) => return Err(reason),
        };
        match self.trigger {
            Trigger::Switch { .. } => report(s, self.source, job, "submitted"),
            Trigger::Scheduled { .. } => scheduled::submitted(s, self.source),
        }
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

fn prepare_batch(timer: &mut Timer, plan: &Plan, proceed: bool) {
    timer.record_selection();
    timer.deferred.assign(timer.switch_target.as_deref());
    if proceed {
        // A fresh, confirmed interruption supersedes only its own thread.
        timer
            .watching
            .retain(|thread, _| !plan.jobs.iter().any(|j| &j.thread == thread));
    }
    monitor::keep_running(timer);
    if proceed {
        timer.recovery_titles.extend(plan.titles.clone());
        timer.recovery.extend(
            plan.jobs
                .iter()
                .map(|job| Report::new(&job.thread, "queued")),
        );
        timer.recovery.extend(
            plan.unread
                .iter()
                .filter(|thread| !timer.watching.contains_key(*thread))
                .map(|thread| Report::new(thread, "read_failed")),
        );
    }
    timer.status = "recovering".into();
    timer.last_event = timer.status.clone();
    timer.last_at = Utc::now().timestamp();
}

fn begin(s: &Scheduler, id: &str, plan: &Plan, proceed: bool) -> bool {
    let mut map = s.0.lock().unwrap();
    let Some(timer) = map.get_mut(id) else {
        return false;
    };
    prepare_batch(timer, plan, proceed);
    if save(&map).is_err() {
        if let Some(timer) = map.get_mut(id) {
            for r in &mut timer.recovery {
                if r.state == "queued" {
                    r.set("save_failed");
                }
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
    let mut until = tokio::time::Instant::now() + IDLE_LIMIT;
    let mut last_error = "desktop_busy";
    let mut waiting = false;
    let mut retried_index = false;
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
                    if !retried_index && plan.needs_index_retry(&current) {
                        retried_index = true;
                        log::info!(
                            "Codex recovery: empty or lagging index, rechecking before restart"
                        );
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        continue;
                    }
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
                // A confirmed, still-running turn is not a scan failure.
                // Limit only the time spent unable to verify desktop activity.
                if current.live_turns.values().any(|turn| !turn.is_empty()) {
                    until = tokio::time::Instant::now() + IDLE_LIMIT;
                }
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
        backlog::desktop_ready(s, id, other);
        let mut batch = Batch {
            scheduler: s,
            source: id,
            target: other,
            expected: &expected,
            trigger: Trigger::Switch {
                auto: o.auto_resume,
                prompt: &o.resume_prompt,
            },
            opened: false,
        };
        let outcome = run_queue(&plan.jobs, &mut batch).await;
        if !batch.opened && desktop::open_thread(None).await.is_err() {
            return "open_failed";
        }
        let event = finish(s, id, outcome);
        drop(guard);
        return event;
    }
    let launch = match pending.open().await {
        Ok(launch) => launch,
        Err(()) => return "open_failed",
    };
    if launch == desktop::Launch::NewProcess {
        backlog::desktop_ready(s, id, other);
    }
    if plan.target().is_none() {
        if s.0
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|t| !t.deferred.is_empty())
        {
            return "waiting_verify";
        }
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

// Long turns must not hold a timer slot or the account-switch lock. Their
// exact successor IDs are monitored separately with read-only queries.
fn finish(
    s: &Scheduler,
    id: &str,
    outcome: Result<(Vec<Job>, bool), &'static str>,
) -> &'static str {
    let running = match outcome {
        Ok((jobs, _)) => jobs,
        Err(reason) => return stop_queue(s, id, reason, "unverified"),
    };
    let mut timers = s.0.lock().unwrap();
    let Some(timer) = timers.get_mut(id) else {
        return "recovery_aborted";
    };
    let event = monitor::register(timer, running);
    if save(&timers).is_err() {
        log::warn!("Codex recovery: could not save confirmed turns");
    }
    event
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
                delivery.notify(&started, "running");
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
            // Stop further submissions, preserving starts already confirmed.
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

    const FIRST: &str = "11111111-1111-4111-a111-111111111111";
    const SECOND: &str = "22222222-2222-4222-a222-222222222222";

    // Script only read-side RPCs. Any call to start a turn, load a session for
    // execution or write a queue entry during discovery must fail this test.
    #[derive(Default)]
    struct Script {
        pages: std::collections::VecDeque<Value>,
        turns: std::collections::VecDeque<Value>,
    }

    impl Reader for Script {
        async fn request(&mut self, method: &'static str, p: Value) -> Result<Value, ()> {
            let response = match method {
                "thread/list" => {
                    assert_eq!(p["archived"], false);
                    assert_eq!(p["modelProviders"], json!(["openai"]));
                    self.pages
                        .pop_front()
                        .expect("missing scripted thread list")
                }
                "thread/turns/list" => {
                    assert_eq!(p["limit"], 1);
                    assert_eq!(p["sortDirection"], "desc");
                    assert_eq!(p["itemsView"], "notLoaded");
                    self.turns
                        .pop_front()
                        .expect("missing scripted latest turn")
                }
                _ => panic!("unexpected method {method}"),
            };
            if response.is_null() {
                Err(())
            } else {
                Ok(response)
            }
        }
    }

    fn row(id: &str, when: i64) -> Value {
        json!({"id":id,"source":"vscode","originator":"Codex Desktop","modelProvider":"openai",
               "ephemeral":false,"threadSource":"user","parentThreadId":null,"updatedAt":when,
               "name":"Desktop title","status":{"type":"notLoaded"}})
    }

    fn failure(when: i64) -> Value {
        json!({"id":"original","status":"failed","completedAt":when,
            "error":{"codexErrorInfo":"usageLimitExceeded"}})
    }

    fn scripted(rows: Vec<Value>, turns: Vec<Value>) -> Script {
        Script {
            pages: [json!({"data":rows})].into(),
            turns: turns.into(),
        }
    }

    async fn snapshot(mut client: Script, since: i64, hints: Vec<Job>) -> Plan {
        let mut p = Plan {
            since,
            ..Default::default()
        };
        let hints = hints.into_iter().map(|j| (j.thread.clone(), j)).collect();
        scan_with(&mut client, &mut p, &BTreeMap::new(), hints)
            .await
            .unwrap();
        assert!(client.pages.is_empty() && client.turns.is_empty());
        p
    }

    #[tokio::test]
    async fn replay_both_incidents_with_a_missing_stale_empty_or_previous_first_result() {
        let now = Utc::now().timestamp();
        for (delay, recheck) in [(3, 11), (32, 38)] {
            let ended = now - recheck;
            let since = ended + delay - RECENT;
            for first in [
                scripted(vec![], vec![]),
                scripted(vec![row(FIRST, since - 1)], vec![]),
                scripted(vec![row(FIRST, ended)], vec![json!({"data":[]})]),
                scripted(
                    vec![row(FIRST, ended)],
                    vec![json!({"data":[
                        {"id":"previous","status":"completed","completedAt":ended-100}
                    ]})],
                ),
            ] {
                let mut plan = snapshot(first, since, vec![]).await;
                assert!(!plan.live && !plan.incomplete() && plan.jobs.is_empty());
                plan.switch_at = Some(ended + delay + 2);
                let again = snapshot(
                    scripted(
                        vec![row(FIRST, ended)],
                        vec![json!({"data":[failure(ended)]})],
                    ),
                    since,
                    vec![],
                )
                .await;
                plan.collect_late_failures(&again);
                plan.collect_late_failures(&again);
                assert_eq!(plan.jobs, [quota_job(FIRST, ended)]);
                assert_eq!(plan.target(), Some(FIRST));
                assert_eq!(plan.titles[FIRST], "Desktop title");
            }
        }
    }

    #[tokio::test]
    async fn database_supplements_an_omitted_thread_and_stale_turn_without_duplicates() {
        let now = Utc::now().timestamp();
        let job = quota_job(FIRST, now - 10);
        for client in [
            scripted(vec![], vec![]),
            scripted(vec![row(FIRST, now - 740)], vec![json!({"data":[]})]),
            scripted(
                vec![row(FIRST, now)],
                vec![json!({"data":[{"id":"old","status":"completed","completedAt":now-80}]})],
            ),
            scripted(
                vec![row(FIRST, now), row(FIRST, now)],
                vec![json!({"data":[failure(now-10)]})],
            ),
        ] {
            let plan = snapshot(client, now - 600, vec![job.clone()]).await;
            assert_eq!(plan.jobs.as_slice(), std::slice::from_ref(&job));
            assert!(!plan.incomplete());
        }
        let mut child = row(FIRST, now);
        child["parentThreadId"] = json!("parent");
        let excluded = snapshot(scripted(vec![child], vec![]), now - 600, vec![job]).await;
        assert!(excluded.jobs.is_empty());
    }

    #[tokio::test]
    async fn newer_manual_turn_and_busy_state_take_priority_over_a_stale_failure() {
        let now = Utc::now().timestamp();
        for (status, finished, busy) in [
            ("inProgress", None, true),
            ("interrupted", None, true),
            ("completed", Some(now), false),
        ] {
            let rpc = scripted(
                vec![row(FIRST, now)],
                vec![json!({"data":[
                    {"id":"manual","status":status,"completedAt":finished}
                ]})],
            );
            let plan = snapshot(rpc, now - 600, vec![quota_job(FIRST, now - 1)]).await;
            assert!(plan.jobs.is_empty());
            assert_eq!(plan.live, busy);
        }
        let busy = Job {
            status: "inProgress".into(),
            ended: None,
            ..quota_job(FIRST, now)
        };
        let rpc = scripted(
            vec![row(FIRST, now)],
            vec![json!({"data":[failure(now-1)]})],
        );
        let plan = snapshot(rpc, now - 600, vec![busy]).await;
        assert!(plan.live && plan.jobs.is_empty());
    }

    #[test]
    fn late_recheck_excludes_post_switch_new_turns_and_preserves_the_fixed_window() {
        let mut plan = Plan {
            since: 400,
            switch_at: Some(1000),
            live_turns: BTreeMap::from([
                ("prior".into(), "original".into()),
                ("manual".into(), "old".into()),
            ]),
            ..Default::default()
        };
        let next = Plan {
            jobs: vec![
                quota_job("fresh", 1001),
                quota_job("boundary", 1000),
                quota_job("prior", 1010),
                quota_job("manual", 990),
                quota_job("in_window", 400),
                quota_job("stale", 399),
            ],
            ..Default::default()
        };
        plan.collect_late_failures(&next);
        assert_eq!(
            plan.jobs,
            [quota_job("in_window", 400), quota_job("prior", 1010)]
        );
        let mut pinned = Plan {
            pinned: Some("only".into()),
            since: 400,
            switch_at: Some(1000),
            ..Default::default()
        };
        pinned.collect_late_failures(&next);
        assert!(pinned.jobs.is_empty());
    }

    #[tokio::test]
    async fn two_desktop_failures_are_combined_and_handed_off_in_failure_order() {
        let now = Utc::now().timestamp();
        let mut plan = snapshot(
            scripted(
                vec![row(SECOND, now)],
                vec![json!({"data":[failure(now-8)]})],
            ),
            now - 600,
            vec![],
        )
        .await;
        plan.switch_at = Some(now - 4);
        let again = snapshot(
            scripted(
                vec![row(SECOND, now)],
                vec![json!({"data":[failure(now-8)]})],
            ),
            now - 600,
            vec![quota_job(FIRST, now - 19), quota_job(SECOND, now - 8)],
        )
        .await;
        plan.collect_late_failures(&again);
        assert_eq!(plan.target(), Some(FIRST));
        let mut delivery = TestDelivery::default();
        let (running, ok) = run_queue(&plan.jobs, &mut delivery).await.unwrap();
        assert!(ok);
        assert_eq!(
            running
                .iter()
                .map(|job| job.thread.as_str())
                .collect::<Vec<_>>(),
            [FIRST, SECOND]
        );
        assert_eq!(delivery.events.len(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn missing_index_can_settle_but_a_newer_turn_cannot_be_retried_or_sent() {
        let job = quota_job(FIRST, 1000);
        let page = json!({"data":[row(FIRST,1000)]});
        let mut rpc = Script {
            pages: [json!({"data":[]}), page.clone(), page.clone()].into(),
            turns: [json!({"data":[]}), json!({"data":[failure(1000)]})].into(),
        };
        assert_eq!(check_remote(&mut rpc, &job, true).await, Ok(()));
        let mut missing = Script {
            pages: vec![json!({"data":[]}); 3].into(),
            ..Default::default()
        };
        assert_eq!(
            check_remote(&mut missing, &job, true).await,
            Err("read_failed")
        );
        let mut manual = scripted(
            vec![row(FIRST, 1001)],
            vec![json!({"data":[
                {"id":"manual","status":"completed","completedAt":1001}
            ]})],
        );
        assert_eq!(check_remote(&mut manual, &job, true).await, Err("changed"));
        let mut active = row(FIRST, 1002);
        active["status"]["type"] = json!("active");
        let mut active = scripted(vec![active], vec![]);
        assert_eq!(check_remote(&mut active, &job, true).await, Err("busy"));
    }

    #[tokio::test]
    async fn partial_scans_cannot_be_mistaken_for_idle_or_authorize_a_send() {
        let now = Utc::now().timestamp();
        let hint = quota_job(FIRST, now - 5);
        let plan = snapshot(
            scripted(vec![row(FIRST, now)], vec![Value::Null]),
            now - 600,
            vec![hint],
        )
        .await;
        assert!(plan.incomplete() && plan.jobs.is_empty());
        let mut lost = scripted(vec![], vec![]);
        let mut check = Plan::default();
        scan_with(
            &mut lost,
            &mut check,
            &BTreeMap::from([(FIRST.into(), "running".into())]),
            BTreeMap::new(),
        )
        .await
        .unwrap();
        assert!(check.incomplete());
    }

    #[tokio::test]
    async fn a_local_failure_cannot_clear_a_missing_active_thread() {
        let now = Utc::now().timestamp();
        let mut active = row(FIRST, now);
        active["status"]["type"] = json!("active");
        let watching = snapshot(
            scripted(vec![active], vec![json!({"data":[]})]),
            now - RECENT,
            vec![],
        )
        .await;
        assert!(watching.live && watching.live_turns[FIRST].is_empty());
        for mut rpc in [
            scripted(vec![], vec![]),
            scripted(vec![row(FIRST, now)], vec![json!({"data":[]})]),
        ] {
            let mut check = Plan::default();
            scan_with(
                &mut rpc,
                &mut check,
                &watching.live_turns,
                BTreeMap::from([(FIRST.into(), quota_job(FIRST, now - 3))]),
            )
            .await
            .unwrap();
            assert!(check.incomplete() && check.jobs.is_empty());
            assert_eq!(check.unread, [FIRST]);
        }
    }

    #[tokio::test]
    async fn a_partial_index_gets_one_more_chance_even_if_another_job_is_ready() {
        let now = Utc::now().timestamp();
        let mut first = snapshot(
            scripted(
                vec![row(FIRST, now), row(SECOND, now)],
                vec![json!({"data":[failure(now-9)]}), json!({"data":[]})],
            ),
            now - RECENT,
            vec![],
        )
        .await;
        first.switch_at = Some(now);
        let complete = snapshot(
            scripted(
                vec![row(FIRST, now), row(SECOND, now)],
                vec![
                    json!({"data":[failure(now-9)]}),
                    json!({"data":[failure(now-3)]}),
                ],
            ),
            now - RECENT,
            vec![],
        )
        .await;
        assert_eq!(first.jobs.len(), 1);
        assert!(first.needs_index_retry(&first));
        first.collect_late_failures(&complete);
        assert_eq!(first.jobs, complete.jobs);
        assert!(!complete.needs_index_retry(&complete));
        first.pinned = Some(FIRST.into());
        assert!(!first.needs_index_retry(&first));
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
        assert_eq!(claim(&mut map, "first", &job, None), Ok(()));
        let mut reloaded: Timers =
            serde_json::from_str(&serde_json::to_string(&map).unwrap()).unwrap();
        assert_eq!(claim(&mut reloaded, "second", &job, None), Err("duplicate"));
        let mut new_job = job;
        new_job.turn = "new".into();
        assert_eq!(claim(&mut reloaded, "second", &new_job, None), Ok(()));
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
