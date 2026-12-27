//! Snapshot failed desktop turns before changing accounts. Only their ids,
//! structured status and timestamps enter the queue. Never log conversation text.
use super::*;
use desktop::Client;
use serde_json::{json, Value};
use std::collections::HashSet;

const RECENT: i64 = 600;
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
    jobs: Vec<Job>,
    unread: Vec<String>,
    incomplete: bool,
    live: bool,
    // A pinned conversation may already be complete. Still open it, but
    // do not enqueue anything. Automatic mode never invents a target.
    pinned: Option<String>,
}
impl Plan {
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

async fn scan(client: &mut Client, plan: &mut Plan) -> Result<(), ()> {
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
        let now = Utc::now().timestamp();
        let mut end = false;
        for t in page["data"].as_array().ok_or(())? {
            if !desktop_thread(t) {
                continue;
            }
            if t["updatedAt"].as_i64().is_some_and(|v| v < now - RECENT) {
                end = true;
                continue;
            }
            let id = t["id"].as_str().ok_or(())?;
            if !seen.insert(id.to_string()) {
                continue;
            }
            if t["status"]["type"] == "active" {
                plan.live = true;
                continue;
            }
            match latest(client, id).await {
                Ok(Some(job)) if job.busy() => plan.live = true,
                Ok(Some(job)) if job.eligible(true, Utc::now().timestamp()) => plan.jobs.push(job),
                Ok(_) => {}
                Err(()) => plan.unread.push(id.to_owned()),
            }
        }
        cursor = page["nextCursor"].clone();
        if end || !cursor.is_string() {
            return Ok(());
        }
    }
    Err(())
}

pub(super) async fn discover(o: &Options) -> Result<Plan, &'static str> {
    let mut plan = Plan::default();
    if o.auto_resume {
        // Let simultaneous failures be written to disk before taking the snapshot.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let scan_local = async {
            let mut reader = Client::connect().await?;
            scan(&mut reader, &mut plan).await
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
    active(s).as_deref() == Some(id) && rotating(s, id)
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

    // Only watch the exact turn whose userMessage was matched. Never stop a
    // running desktop task, even if the user changes accounts or quits here.
    async fn finish(&self, client: &mut Client, job: Job) -> &'static str {
        if let Some(state) = outcome(&job) {
            return state;
        }
        let end = tokio::time::Instant::now() + Duration::from_secs(1800);
        while tokio::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if self.check_account().is_err() {
                return "unverified";
            }
            match latest(client, &job.thread).await {
                Ok(Some(current)) if current.turn == job.turn => {
                    if let Some(state) = outcome(&current) {
                        return state;
                    }
                }
                _ => return "unconfirmed",
            }
        }
        "timeout"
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

    async fn dispatch(&mut self, job: &Job) -> Result<&'static str, &'static str> {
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
            Ok(started) => {
                report(s, self.source, job, "running");
                self.finish(&mut client, started).await
            }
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
    timer.recovery.clear();
    if proceed {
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

async fn safe_to_exit(plan: &Plan) -> bool {
    if plan.live || plan.incomplete() {
        return false;
    }
    // The switch can take several seconds. Check once more before requesting
    // shutdown so a user who just started a turn keeps their desktop process.
    // Never add jobs discovered under the new login to the original batch.
    let verify = async {
        let mut reader = Client::connect().await?;
        let mut current = Plan::default();
        scan(&mut reader, &mut current).await?;
        if let Some(id) = plan.pinned.as_deref() {
            let Some(job) = latest(&mut reader, id).await? else {
                return Ok::<_, ()>(false);
            };
            if job.busy() {
                return Ok(false);
            }
        }
        Ok(!current.live && !current.incomplete())
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(20), verify).await,
        Ok(Ok(true))
    )
}

pub(super) async fn run(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    other: &str,
    o: &Options,
    plan: Plan,
) -> &'static str {
    if !begin(s, id, &plan, o.proceed) {
        return "recovery_aborted";
    }
    let send = o.proceed && !plan.jobs.is_empty();
    let allow_exit = safe_to_exit(&plan).await;
    if !still_active(s, other) {
        return stop_queue(s, id, "unverified", "unverified");
    }
    if send && !allow_exit {
        return stop_queue(s, id, "desktop_busy", "desktop_busy");
    }
    let pending = match desktop::prepare_restart(plan.target(), allow_exit).await {
        Ok(launch) => launch,
        Err(()) => return stop_queue(s, id, "restart_failed", "restart_failed"),
    };
    if send {
        if pending.wait_for_exit().await.is_err() {
            return stop_queue(s, id, "desktop_busy", "desktop_busy");
        }
        // Do not navigate to a thread with an existing queue if no handoff
        // is made. Restore just the app when all jobs were skipped.
        let mut opened = false;
        let result = run_queue(s, m, id, other, o, &plan, &mut opened).await;
        if !opened && desktop::open_thread(None).await.is_err() {
            return "open_failed";
        }
        return result;
    }
    let launch = match pending.open().await {
        Ok(launch) => launch,
        Err(()) => return "open_failed",
    };
    if plan.jobs.is_empty() && plan.incomplete() {
        return "scan_failed";
    }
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

async fn run_queue(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    other: &str,
    o: &Options,
    plan: &Plan,
    opened: &mut bool,
) -> &'static str {
    if !still_active(s, other) || !desktop::matches_account(m, other).await {
        return stop_queue(s, id, "unverified", "unverified");
    }
    let Ok(expected) = m.chatgpt_account_id_for_account(other).await else {
        return stop_queue(s, id, "account_failed", "unverified");
    };
    let mut batch = Batch {
        scheduler: s,
        source: id,
        target: other,
        expected: &expected,
        options: o,
        opened: false,
    };
    let mut all_ok = !plan.incomplete();
    for job in &plan.jobs {
        report(s, id, job, "checking");
        let state = batch.dispatch(job).await.unwrap_or_else(|reason| reason);
        *opened = batch.opened;
        report(s, id, job, state);
        all_ok &= state == "completed";
        match state {
            "unverified" | "account_failed" => return stop_queue(s, id, state, "unverified"),
            "unconfirmed" | "queue_pending" | "timeout" | "quota" | "open_failed" => {
                return stop_queue(s, id, "aborted", "partial")
            }
            _ => {}
        }
    }
    if all_ok {
        "batch_done"
    } else {
        "partial"
    }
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
