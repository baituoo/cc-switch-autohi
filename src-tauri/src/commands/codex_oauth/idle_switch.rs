//! A due, explicitly selected desktop conversation can bring its own account
//! to the foreground. This is not quota failover: no ranking, discovery of
//! failed turns, or additional "continue" instruction is involved.
use super::*;
use std::path::Path;

type Check<T = ()> = Result<T, &'static str>;
const BUSY: &str = "switch_waiting";
const UNKNOWN: &str = "idle_unknown";
const BLOCKED: &str = "switch_blocked";

#[derive(Debug, PartialEq, Eq)]
struct Route {
    from: String,
    to: rotation::Card,
}

fn select(
    pool: &rotation::Pool,
    timers: &Timers,
    valid: &HashSet<String>,
    id: &str,
    options: &Options,
    due: i64,
) -> Check<Route> {
    let from = pool.current.as_deref().ok_or(BLOCKED)?;
    let source = timers.get(from).ok_or(BLOCKED)?;
    let target = timers.get(id).ok_or(BLOCKED)?;
    if from == id
        || !valid.contains(from)
        || !source.options.rotate
        || !source.options.restart
        || !options.enabled
        || !options.switch_when_idle
        || options.conversation.is_empty()
        || target.options != *options
        || target.due != due
        || target.next != i64::MAX
    {
        return Err(BLOCKED);
    }
    if !source.deferred.is_empty()
        || timers
            .values()
            .any(|t| matches!(t.status.as_str(), "restoring" | "recovering"))
    {
        return Err(BUSY);
    }
    let to = pool
        .candidates(timers, valid)
        .into_iter()
        .find(|card| card.account == id)
        .ok_or(BLOCKED)?;
    Ok(Route {
        from: from.to_owned(),
        to,
    })
}

async fn route(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    o: &Options,
    due: i64,
) -> Check<Route> {
    let valid = rotation::valid_accounts(m).await;
    if !sessions_enabled() {
        return Err(BLOCKED);
    }
    let pool = rotation::Pool::read(s).map_err(|_| BLOCKED)?;
    select(&pool, &s.0.lock().unwrap(), &valid, id, o, due)
}

fn still_due(quota: rotation::Quota, due: i64, now: i64) -> bool {
    should_send(due, now, quota.five_used, quota.week_used)
        && quota
            .resets_at
            .is_none_or(|end| end.saturating_add(10) <= now)
}

// The ten-minute recovery window is not an idle timeout. A task sleeping
// since this desktop started still counts. Old abandoned workers from a
// prior desktop process should not prevent a switch forever.
fn since_launch(started: Option<i64>, now: i64) -> i64 {
    let recent = now.saturating_sub(RECENT);
    started.map_or(recent, |t| recent.min(t.saturating_sub(3)))
}

// Read only queue existence and latest turn metadata. The separate app-server
// may not report another writer's active status. Never inspect queued text.
fn local_idle(state_path: &Path, since: i64) -> rusqlite::Result<bool> {
    let queue = activity::reader(&state_path.with_file_name("queue_1.sqlite"))?;
    let queued: bool = queue.query_row("SELECT EXISTS(SELECT 1 FROM queued_items)", [], |r| {
        r.get(0)
    })?;
    if queued {
        return Ok(false);
    }
    let history = activity::reader(&state_path.with_file_name("thread_history_1.sqlite"))?;
    let state = activity::reader(state_path)?;
    let mut updated = state.prepare("SELECT updated_at FROM threads WHERE id=?1")?;
    let mut pending = history.prepare(
        "SELECT t.thread_id, t.started_at FROM thread_turns t
         WHERE (t.status='inProgress' OR t.rollout_end_ordinal IS NULL
              OR (t.status='interrupted' AND t.completed_at IS NULL))
           AND NOT EXISTS (SELECT 1 FROM thread_turns newer
             WHERE newer.thread_id=t.thread_id AND newer.rollout_ordinal>t.rollout_ordinal)",
    )?;
    let mut rows = pending.query([])?;
    while let Some(row) = rows.next()? {
        let thread: String = row.get(0)?;
        let start: Option<i64> = row.get(1)?;
        if start.is_some_and(|time| time >= since) {
            return Ok(false);
        }
        let last: i64 = updated.query_row([thread], |r| r.get(0))?;
        if last >= since {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn check_local(since: i64) -> Check {
    tokio::task::spawn_blocking(move || {
        let home = crate::codex_config::get_codex_config_dir();
        let state = activity::databases(&home)
            .into_iter()
            .find(|path| path.is_file())
            .ok_or(UNKNOWN)?;
        match local_idle(&state, since) {
            Ok(true) => Ok(()),
            Ok(false) => Err(BUSY),
            Err(_) => Err(UNKNOWN),
        }
    })
    .await
    .map_err(|_| UNKNOWN)?
}

// Scan recent interactive threads across accounts and providers. SQLite
// independently covers older sleeps, attached tasks and other worker types.
async fn check_recent(reader: &mut impl Reader, since: i64) -> Check {
    let mut cursor = Value::Null;
    let mut visited = HashSet::new();
    for _ in 0..10 {
        let page = reader
            .request(
                "thread/list",
                json!({
                    "cursor": cursor, "limit": 100, "sortKey": "updated_at", "sortDirection": "desc",
                    "archived": false, "currentAccountOnly": false, "modelProviders": [], "sourceKinds": ["vscode"]
                }),
            )
            .await
            .map_err(|_| UNKNOWN)?;
        let mut past = false;
        for t in page["data"].as_array().ok_or(UNKNOWN)? {
            match t["status"]["type"].as_str() {
                Some("active") => return Err(BUSY),
                Some("notLoaded" | "idle") => {}
                _ => return Err(UNKNOWN),
            }
            if t["updatedAt"].as_i64().ok_or(UNKNOWN)? < since {
                past = true;
                continue;
            }
            let id = t["id"]
                .as_str()
                .filter(|v| uuid::Uuid::parse_str(v).is_ok())
                .ok_or(UNKNOWN)?;
            let job = latest(reader, id)
                .await
                .map_err(|_| UNKNOWN)?
                .ok_or(UNKNOWN)?;
            if job.busy() {
                return Err(BUSY);
            }
            if !matches!(job.status.as_str(), "completed" | "failed" | "interrupted") {
                return Err(UNKNOWN);
            }
        }
        cursor = page["nextCursor"].clone();
        if cursor.is_null() || past {
            return Ok(());
        }
        if !cursor.is_string() || !visited.insert(cursor.clone()) {
            return Err(UNKNOWN);
        }
    }
    Err(UNKNOWN)
}

async fn idle(client: &mut Client, since: i64) -> Check {
    check_local(since).await?;
    tokio::time::timeout(
        Duration::from_secs(20),
        check_recent(client, Utc::now().timestamp() - RECENT),
    )
    .await
    .map_err(|_| UNKNOWN)??;
    Ok(())
}

// Keep the irreversible steps in one order. Every path following an exit
// request goes through restore, including a failed login or a lost receipt.
trait Handoff {
    async fn verify(&mut self) -> Check;
    async fn exit_idle_desktop(&mut self) -> Check;
    async fn activate(&mut self) -> Check;
    async fn send(&mut self) -> Check<Job>;
    async fn restore(&mut self) -> Check;
}

async fn handoff(steps: &mut impl Handoff) -> Check<Job> {
    steps.verify().await?;
    let result = async {
        steps.exit_idle_desktop().await?;
        steps.activate().await?;
        steps.send().await
    }
    .await;
    if steps.restore().await.is_err() {
        log::warn!("Codex scheduled: unable to restore desktop after idle switch");
        // Preserve a known start or an uncertain receipt. A failed window
        // launch must never become permission to replay an instruction.
    }
    result
}

struct Switch<'a> {
    scheduler: &'a Scheduler,
    manager: &'a CodexOAuthManager,
    route: Route,
    options: &'a Options,
    due: i64,
    expected: String,
    instance: desktop::DesktopInstance,
    since: i64,
    job: Job,
    reopen: bool,
}

impl Switch<'_> {
    async fn recheck(&self) -> Check {
        let id = &self.route.to.account;
        if route(self.scheduler, self.manager, id, self.options, self.due).await? != self.route
            || desktop::unique_account(self.manager, id).await.as_ref() != Some(&self.expected)
        {
            return Err("unverified");
        }
        check_duplicate(self.scheduler, &self.job)
    }
}

impl Handoff for Switch<'_> {
    async fn verify(&mut self) -> Check {
        let s = self.scheduler;
        let id = &self.route.to.account;
        let mut reader = Client::connect_queue().await.map_err(|_| UNKNOWN)?;
        check_ready(&mut reader, &self.job, true).await?;
        idle(&mut reader, self.since).await?;
        // The user may have submitted input, switched accounts, changed a
        // binding or used the new quota while a slow check was in progress.
        let fresh = rotation::query(s, self.manager, id)
            .await
            .ok_or("quota_changed")?;
        if !still_due(fresh, self.due, Utc::now().timestamp()) {
            return Err("quota_changed");
        }
        if !desktop::matches_account(self.manager, &self.route.from).await {
            return Err("unverified");
        }
        if desktop::inspect().await.map_err(|_| UNKNOWN)? != self.instance {
            return Err(UNKNOWN);
        }
        idle(&mut reader, self.since).await?;
        check_ready(&mut reader, &self.job, true).await?;
        reader.close().await;
        self.recheck().await?;
        store(s, id, |t| {
            t.status = "timed_switching".to_owned();
            mark(t, "timed_switching");
        })?;
        Ok(())
    }

    async fn exit_idle_desktop(&mut self) -> Check {
        check_local(self.since).await?;
        log::info!("Codex scheduled: desktop idle, preparing account switch");
        let pending = self
            .instance
            .request(None, true)
            .await
            .map_err(|_| "restart_failed")?;
        self.reopen = self.instance.running();
        pending
            .wait_for_exit()
            .await
            .map_err(|_| "restart_failed")?;
        Ok(())
    }

    async fn activate(&mut self) -> Check {
        // The old writer must be gone before replacing the login. No switch
        // for an unverified source, an edited target or a new desktop window.
        if !desktop::matches_account(self.manager, &self.route.from).await {
            return Err("unverified");
        }
        if desktop::inspect().await.map_err(|_| UNKNOWN)?.running() {
            return Err(BUSY);
        }
        self.recheck().await?;
        check_local(self.since).await?;
        switch_direct_account(
            self.scheduler,
            self.manager,
            &self.route.to.account,
            &self.route.to.provider,
        )
        .await?;
        Ok(())
    }

    async fn send(&mut self) -> Check<Job> {
        let id = &self.route.to.account;
        if !active_account(self.scheduler, id)
            || active(self.scheduler).as_deref() != Some(id.as_str())
            || self.manager.default_account_id().await.as_ref() != Some(id)
            || desktop::inspect().await.map_err(|_| UNKNOWN)?.running()
        {
            return Err("unverified");
        }
        let mut batch = Batch {
            scheduler: self.scheduler,
            source: id,
            target: id,
            expected: &self.expected,
            trigger: Trigger::Scheduled {
                prompt: &self.options.prompt,
            },
            opened: false,
        };
        // Open a new queue client under the new account. dispatch verifies
        // the exact old turn, queue and live account again before claiming.
        let result = batch.dispatch(&self.job).await;
        self.reopen &= !batch.opened;
        result
    }

    async fn restore(&mut self) -> Check {
        if self.reopen
            && !desktop::inspect()
                .await
                .map_err(|_| "open_failed")?
                .running()
        {
            desktop::open_thread(None)
                .await
                .map_err(|_| "open_failed")?;
        }
        Ok(())
    }
}

pub(super) async fn run(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    o: &Options,
    due: i64,
) -> Check<Job> {
    let route = route(s, m, id, o, due).await?;
    let expected = desktop::unique_account(m, id).await.ok_or("unverified")?;
    let mut reader = Client::connect_queue().await.map_err(|_| UNKNOWN)?;
    let (job, user) = snapshot(&mut reader, &o.conversation).await?;
    {
        let mut map = s.0.lock().unwrap();
        prepare(map.get_mut(id).ok_or("aborted")?, &job, user, due)?;
    }
    check_duplicate(s, &job)?;
    if !reader.queued(&job.thread).await?.is_empty() {
        return Err("queue_busy");
    }
    reader.close().await;
    // Skip another process lookup and a full RPC scan on the common busy path.
    // A quick pass can delay a switch but can never authorize one.
    check_local(Utc::now().timestamp() - RECENT).await?;
    let instance = desktop::inspect().await.map_err(|_| UNKNOWN)?;
    let since = since_launch(instance.started_at(), Utc::now().timestamp());
    let mut steps = Switch {
        scheduler: s,
        manager: m,
        route,
        options: o,
        due,
        expected,
        instance,
        since,
        job,
        reopen: false,
    };
    handoff(&mut steps).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const THREAD: &str = "00000001-1111-4222-8333-444444444444";

    fn card(id: &str) -> rotation::Card {
        rotation::Card {
            account: id.into(),
            provider: format!("card-{id}"),
        }
    }
    fn fixture() -> (rotation::Pool, Timers, HashSet<String>) {
        let pool = rotation::Pool::from_cards("card-a", vec![card("a"), card("c"), card("b")]);
        let mut timers = Timers::new();
        let mut valid = HashSet::new();
        for id in ["a", "b", "c"] {
            valid.insert(id.to_owned());
            timers.insert(
                id.to_owned(),
                Timer {
                    due: 100,
                    next: i64::MAX,
                    options: Options {
                        enabled: true,
                        rotate: true,
                        restart: true,
                        auto_resume: true,
                        switch_when_idle: true,
                        send_once: true,
                        conversation: THREAD.to_owned(),
                        prompt: "custom task".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
        }
        (pool, timers, valid)
    }

    #[test]
    fn exact_account_is_selected_even_when_not_first_in_the_pool() {
        let (pool, timers, valid) = fixture();
        let options = &timers["b"].options;
        assert_eq!(
            select(&pool, &timers, &valid, "b", options, 100),
            Ok(Route {
                from: "a".into(),
                to: card("b")
            })
        );
        assert_eq!(
            select(&pool, &timers, &valid, "a", options, 100),
            Err(BLOCKED)
        );
        let missing = rotation::Pool::from_cards("card-a", vec![card("a"), card("c")]);
        assert_eq!(
            select(&missing, &timers, &valid, "b", options, 100),
            Err(BLOCKED)
        );
        assert_eq!(
            select(
                &rotation::Pool::default(),
                &timers,
                &valid,
                "b",
                options,
                100
            ),
            Err(BLOCKED)
        );
        let rebound = rotation::Pool::from_cards(
            "card-a",
            vec![
                card("a"),
                rotation::Card {
                    account: "b".into(),
                    provider: "new".into(),
                },
            ],
        );
        assert_ne!(
            select(&pool, &timers, &valid, "b", options, 100),
            select(&rebound, &timers, &valid, "b", options, 100)
        );
    }

    #[test]
    fn permissions_and_current_binding_must_remain_valid() {
        let (pool, original, valid) = fixture();
        for id in ["a", "b"] {
            let mut logged_out = valid.clone();
            logged_out.remove(id);
            assert_eq!(
                select(
                    &pool,
                    &original,
                    &logged_out,
                    "b",
                    &original["b"].options,
                    100
                ),
                Err(BLOCKED)
            );
        }
        for change in 0..10 {
            let mut timers = original.clone();
            let mut expected = original["b"].options.clone();
            match change {
                0 => timers.get_mut("a").unwrap().options.rotate = false,
                1 => timers.get_mut("a").unwrap().options.restart = false,
                2 => timers.get_mut("b").unwrap().options.rotate = false,
                3 => timers.get_mut("b").unwrap().options.enabled = false,
                4 => timers.get_mut("b").unwrap().options.switch_when_idle = false,
                5 => timers.get_mut("b").unwrap().options.conversation.clear(),
                6 => timers.get_mut("b").unwrap().due = 101,
                7 => timers.get_mut("b").unwrap().next = 0,
                8 => timers
                    .get_mut("b")
                    .unwrap()
                    .options
                    .prompt
                    .push_str(" changed"),
                _ => timers.get_mut("c").unwrap().status = "recovering".into(),
            }
            if change != 8 {
                expected = timers["b"].options.clone();
            }
            let error = if change == 9 { BUSY } else { BLOCKED };
            assert_eq!(
                select(&pool, &timers, &valid, "b", &expected, 100),
                Err(error),
                "case {change}"
            );
        }
    }

    #[test]
    fn new_window_consumed_quota_and_weekly_exhaustion_stop_an_idle_switch() {
        let q = rotation::Quota {
            five_used: 0.,
            week_used: 90.,
            resets_at: Some(90),
        };
        assert!(still_due(q, 100, 100));
        assert!(still_due(
            rotation::Quota {
                resets_at: None,
                ..q
            },
            100,
            101
        ));
        assert!(!still_due(
            rotation::Quota {
                resets_at: Some(91),
                ..q
            },
            100,
            100
        ));
        assert!(!still_due(
            rotation::Quota {
                five_used: 0.1,
                ..q
            },
            100,
            100
        ));
        assert!(!still_due(
            rotation::Quota {
                week_used: 100.,
                ..q
            },
            100,
            100
        ));
        assert!(!still_due(q, 101, 100));
    }

    #[test]
    fn migration_does_not_arm_temporary_messages_or_undo_explicit_opt_out() {
        let (_, mut timers, _) = fixture();
        let t = timers.get_mut("b").unwrap();
        t.options.switch_when_idle = false;
        migrate_idle_switch(&mut t.options, true);
        assert!(!t.options.switch_when_idle);
        migrate_idle_switch(&mut t.options, false);
        assert!(t.options.switch_when_idle);
        let enabled = t.options.clone();
        for i in 0..4 {
            let mut o = enabled.clone();
            match i {
                0 => o.restart = false,
                1 => o.rotate = false,
                2 => o.enabled = false,
                _ => o.conversation.clear(),
            }
            migrate_idle_switch(&mut o, false);
            assert!(!o.switch_when_idle);
        }
        let mut temporary = enabled.clone();
        temporary.conversation.clear();
        temporary.send_once = false;
        assert!(validate(&temporary, TimerScope::Send).is_err());
        let mut opted_out = enabled.clone();
        opted_out.switch_when_idle = false;
        for t in timers.values_mut() {
            t.next = 0;
        }
        apply_settings(
            &mut timers,
            &["b".into(), "c".into()],
            &opted_out,
            TimerScope::Send,
            |_| Ok(()),
        )
        .unwrap();
        assert!(!timers["b"].options.switch_when_idle && !timers["c"].options.switch_when_idle);
        apply_settings(
            &mut timers,
            &["b".into()],
            &enabled,
            TimerScope::Switch,
            |_| Ok(()),
        )
        .unwrap();
        assert!(!timers["b"].options.switch_when_idle);
        apply_settings(
            &mut timers,
            &["b".into()],
            &enabled,
            TimerScope::Send,
            |_| Ok(()),
        )
        .unwrap();
        assert!(timers["b"].options.switch_when_idle);
    }

    #[test]
    fn sqlite_waits_for_long_sleeps_and_any_queued_input_but_ignores_old_abandoned_turns() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().join("state_5.sqlite");
        let s = rusqlite::Connection::open(&state).unwrap();
        let h = rusqlite::Connection::open(temp.path().join("thread_history_1.sqlite")).unwrap();
        assert!(local_idle(&state, 100).is_err());
        let q = rusqlite::Connection::open(temp.path().join("queue_1.sqlite")).unwrap();
        assert!(local_idle(&state, 100).is_err());
        s.execute_batch("CREATE TABLE threads(id TEXT,updated_at INTEGER); INSERT INTO threads VALUES('worker',120),('other',60000),('stale',10);").unwrap();
        h.execute_batch("CREATE TABLE thread_turns(thread_id TEXT, started_at INTEGER, rollout_ordinal INTEGER, status TEXT, completed_at INTEGER, rollout_end_ordinal INTEGER);
            INSERT INTO thread_turns VALUES('stale',1,1,'inProgress',null,null),('worker',101,1,'inProgress',null,null),
                ('other',59999,2,'completed',60000,9);").unwrap();
        q.execute_batch("CREATE TABLE queued_items(thread_id TEXT);")
            .unwrap();
        let since = since_launch(Some(103), 60000);
        assert_eq!(since, 100);
        assert_eq!(since_launch(None, 60000), 59400);
        assert!(!local_idle(&state, since).unwrap());
        h.execute_batch("INSERT INTO thread_turns VALUES('worker',102,2,'completed',120,4);")
            .unwrap();
        assert!(local_idle(&state, since).unwrap());
        q.execute_batch("INSERT INTO queued_items VALUES('different account');")
            .unwrap();
        assert!(!local_idle(&state, since).unwrap());
        q.execute_batch("DELETE FROM queued_items;").unwrap();
        h.execute_batch("INSERT INTO thread_turns VALUES('worker',1,5,'interrupted',NULL,8);")
            .unwrap();
        assert!(!local_idle(&state, since).unwrap());
        h.execute_batch("UPDATE thread_turns SET completed_at=125 WHERE rollout_ordinal=5;")
            .unwrap();
        assert!(local_idle(&state, since).unwrap());
        h.execute_batch("INSERT INTO thread_turns VALUES('unindexed',1,6,'inProgress',NULL,NULL);")
            .unwrap();
        assert!(local_idle(&state, since).is_err());
    }

    struct ReaderScript(VecDeque<Value>);
    impl Reader for ReaderScript {
        async fn request(&mut self, method: &'static str, params: Value) -> Result<Value, ()> {
            match method {
                "thread/list" => {
                    assert_eq!(params["currentAccountOnly"], false);
                    assert_eq!(params["modelProviders"], json!([]));
                    assert_eq!(params["sourceKinds"], json!(["vscode"]));
                }
                "thread/turns/list" => {
                    assert_eq!(params["limit"], 1);
                    assert_eq!(params["itemsView"], "notLoaded");
                }
                _ => panic!("Idle scan must not write or load a thread"),
            }
            self.0.pop_front().ok_or(())
        }
    }
    fn thread(status: &str) -> Value {
        json!({"data":[{"id":THREAD,"updatedAt":100,"status":{"type":status}}]})
    }
    fn turn(status: &str, end: Option<i64>) -> Value {
        json!({"data":[{"id":"turn","status":status,"completedAt":end}]})
    }

    #[tokio::test]
    async fn active_other_page_unknown_or_interrupted_without_an_end_never_authorizes_exit() {
        let closed = thread("notLoaded");
        let mut page = closed.clone();
        page["nextCursor"] = json!("next");
        let done = turn("completed", Some(100));
        for (script, expected) in [
            (
                vec![page.clone(), done.clone(), thread("active")],
                Err(BUSY),
            ),
            (vec![closed.clone(), turn("inProgress", None)], Err(BUSY)),
            (vec![closed.clone(), turn("interrupted", None)], Err(BUSY)),
            (vec![closed.clone(), turn("interrupted", Some(99))], Ok(())),
            (vec![thread("idle"), done.clone()], Ok(())),
            (vec![closed.clone(), turn("failed", Some(100))], Ok(())),
            (vec![thread("systemError")], Err(UNKNOWN)),
            (vec![closed.clone(), json!({"data":[]})], Err(UNKNOWN)),
            (vec![json!({"data":null})], Err(UNKNOWN)),
            (vec![closed.clone()], Err(UNKNOWN)),
            (vec![page.clone(), done.clone(), page, done], Err(UNKNOWN)),
            (vec![closed, turn("unexpected", None)], Err(UNKNOWN)),
        ] {
            assert_eq!(
                check_recent(&mut ReaderScript(script.into()), 90).await,
                expected
            );
        }
    }

    #[derive(Default)]
    struct Attempt {
        calls: Vec<&'static str>,
        fail: Option<&'static str>,
    }
    impl Attempt {
        fn record(&mut self, step: &'static str) -> Check {
            self.calls.push(step);
            if self.fail == Some(step) {
                return Err(step);
            }
            Ok(())
        }
    }
    fn task(status: &str) -> Job {
        Job {
            thread: THREAD.into(),
            turn: status.to_owned(),
            status: status.to_owned(),
            ended: Some(100),
            quota: false,
        }
    }
    impl Handoff for Attempt {
        async fn verify(&mut self) -> Check {
            self.record("idle")
        }
        async fn exit_idle_desktop(&mut self) -> Check {
            self.record("exit")
        }
        async fn activate(&mut self) -> Check {
            self.record("select")
        }
        async fn send(&mut self) -> Check<Job> {
            self.record("send")?;
            Ok(task("inProgress"))
        }
        async fn restore(&mut self) -> Check {
            self.record("restore")
        }
    }
    #[tokio::test]
    async fn exit_before_switch_send_once_and_always_restore_if_exit_was_requested() {
        for (fail, sequence) in [
            (Some("idle"), vec!["idle"]),
            (Some("exit"), vec!["idle", "exit", "restore"]),
            (Some("select"), vec!["idle", "exit", "select", "restore"]),
            (
                Some("send"),
                vec!["idle", "exit", "select", "send", "restore"],
            ),
            (
                Some("restore"),
                vec!["idle", "exit", "select", "send", "restore"],
            ),
            (None, vec!["idle", "exit", "select", "send", "restore"]),
        ] {
            let mut attempt = Attempt {
                fail,
                ..Default::default()
            };
            let actual = handoff(&mut attempt).await;
            assert_eq!(attempt.calls, sequence);
            if let Some(reason) = fail.filter(|&v| v != "restore") {
                assert_eq!(actual, Err(reason));
            } else {
                assert_eq!(actual, Ok(task("inProgress")));
            }
        }
    }

    #[test]
    fn waiting_survives_restart_and_manual_input_wins_over_a_pending_switch() {
        let (_, mut timers, _) = fixture();
        let t = timers.get_mut("b").unwrap();
        let original = task("completed");
        prepare(t, &original, Some("first".into()), 100).unwrap();
        assert_eq!(failed(t, BUSY), ("switch_waiting", 15));
        assert!(t.options.switch_when_idle && t.options.send_once);
        t.status = "timed_switching".into();
        mark(t, "timed_switching");
        let mut restored: Timer =
            serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
        normalize(&mut restored, true);
        assert_eq!(restored.status, "standby");
        assert_eq!(
            prepare(&mut restored, &original, Some("manual".into()), 100),
            Err("changed")
        );
        failed(&mut restored, "changed");
        assert_eq!(
            prepare(&mut restored, &original, None, 100),
            Err("duplicate")
        );
        assert!(restored.options.send_once);
        let mut job = task("inProgress");
        job.ended = None;
        confirm(t, &job, 200);
        assert!(t.options.enabled && t.options.rotate && t.options.restart);
        assert!(!t.options.switch_when_idle && !t.options.send_once);
        assert_eq!(t.options.prompt, "hi");
        assert!(t.options.conversation.is_empty());
    }
}
