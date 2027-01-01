//! One read-only view per ChatGPT account group. Never launch the desktop
//! client, refresh tokens, or return account settings / prompts to this view.
use super::*;
use rotation::{Miss, Pool, Quota, Target};
use std::collections::HashSet;

#[derive(Serialize)]
pub struct AutomationStatus {
    current: Option<String>,
    current_quota: Option<Quota>,
    mode: &'static str,
    target: Option<Target>,
    issue: Option<&'static str>,
    recovery_paused: bool,
    batches: Vec<BatchStatus>,
}

#[derive(Serialize)]
struct BatchStatus {
    source: String,
    target: Option<String>,
    event: String,
    at: i64,
    live: bool,
    wait_wake_at: Option<i64>,
    recovery: Vec<recovery::Report>,
    titles: BTreeMap<String, String>,
}

fn batches(timers: &Timers, sessions: bool) -> Vec<BatchStatus> {
    let mut live = Vec::new();
    let mut latest = None;
    for (source, t) in timers {
        if matches!(t.status.as_str(), "recovering" | "restoring")
            || (sessions && (!t.deferred.is_empty() || !t.watching.is_empty()))
        {
            live.push((source, t, true));
        } else if t.last_at > 0
            && is_recovery_event(&t.last_event)
            && latest.is_none_or(|(_, last, _): (_, &Timer, _)| last.last_at < t.last_at)
        {
            latest = Some((source, t, false));
        }
    }
    if live.is_empty() {
        live.extend(latest);
    } else {
        live.sort_by_key(|(_, t, _)| t.last_at);
    }
    live.into_iter()
        .map(|(source, timer, live)| {
            let mut t = timer.clone();
            recovery::present(&mut t, sessions);
            BatchStatus {
                source: source.clone(),
                target: t.switch_target.clone(),
                event: if live {
                    t.status.clone()
                } else {
                    t.last_event.clone()
                },
                at: t.last_at,
                live,
                wait_wake_at: if live && sessions {
                    t.wait_wake_at
                } else {
                    None
                },
                recovery: t.recovery,
                titles: t.recovery_titles,
            }
        })
        .collect()
}

fn snapshot(
    pool: &Pool,
    timers: &Timers,
    valid: &HashSet<String>,
    cached: impl Fn(&str) -> Option<Quota>,
    now: i64,
    sessions: bool,
) -> AutomationStatus {
    let mut result = AutomationStatus {
        current: pool.current.clone(),
        current_quota: pool
            .current
            .as_deref()
            .filter(|id| valid.contains(*id))
            .and_then(&cached),
        mode: "unmanaged",
        target: None,
        issue: None,
        recovery_paused: false,
        batches: batches(timers, sessions),
    };
    // Switching is serialized but the active card may already have changed
    // before the new identity is verified. Always show the live selection.
    if let Some(progress) = timers.values().find_map(|t| t.pending.as_ref()) {
        result.mode = match progress {
            PendingSwitch::Checking => "checking",
            PendingSwitch::Selected(target) => {
                result.target = Some(target.clone());
                "selected"
            }
        };
        return result;
    }
    let Some(id) = pool.current.as_deref() else {
        return result;
    };
    if !valid.contains(id) {
        result.mode = "reauth";
        return result;
    }
    let Some(timer) = timers.get(id).filter(|t| t.options.rotate) else {
        result.mode = "off";
        return result;
    };
    result.recovery_paused = timer.options.restart && !sessions;
    result.issue = match timer.status.as_str() {
        "identity" => Some("identity"),
        "error" => Some("error"),
        "quota_failed" => {
            result.current_quota = None;
            Some("quota_failed")
        }
        "quota_unavailable" => Some("quota_unavailable"),
        _ => None,
    };
    if timer.status == "quota_unavailable" {
        // A transport failure can leave a previous successful tray value in
        // the cache. Do not show that stale candidate as the next target.
        result.mode = "unknown";
        return result;
    }
    let candidates = pool
        .candidates(timers, valid)
        .into_iter()
        .map(|c| {
            let q = cached(&c.account);
            (c, q)
        })
        .collect();
    result.mode = match rotation::choose(candidates, now) {
        Ok(target) => {
            result.target = Some(target);
            "preview"
        }
        Err(Miss::NoCandidates) => "noCandidates",
        Err(Miss::Unavailable) => "unknown",
        Err(Miss::Exhausted) => "exhausted",
    };
    result
}

#[tauri::command]
pub async fn codex_automation_status(
    state: State<'_, Arc<Scheduler>>,
    oauth: State<'_, CodexOAuthState>,
    app_state: State<'_, AppState>,
) -> Result<Option<AutomationStatus>, String> {
    if !app_enabled(&AppType::Codex) {
        return Ok(None);
    }
    let valid = rotation::valid_accounts(&oauth.0).await;
    let pool = Pool::read(&state).map_err(|()| "无法读取直连账号")?;
    let sessions = sessions_enabled();
    let now = Utc::now().timestamp();
    let timers = state.0.lock().map_err(|_| "计时服务不可用")?;
    Ok(Some(snapshot(
        &pool,
        &timers,
        &valid,
        |id| {
            app_state
                .usage_cache
                .with_codex_oauth(id, |q| Quota::cached(q, now))
                .flatten()
        },
        now,
        sessions,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data() -> (Pool, Timers, HashSet<String>) {
        let mut timers = Timers::new();
        let mut valid = HashSet::new();
        let cards = ["current", "later", "soon"]
            .into_iter()
            .map(|id| {
                valid.insert(id.to_owned());
                timers.entry(id.to_owned()).or_default().options.rotate = true;
                rotation::Card {
                    account: id.into(),
                    provider: format!("provider-{id}"),
                }
            })
            .collect();
        (Pool::from_cards("provider-current", cards), timers, valid)
    }

    fn cached(id: &str) -> Option<Quota> {
        Some(Quota {
            five_used: 0.,
            week_used: 0.,
            resets_at: Some(if id == "soon" { 1260 } else { 10080 }),
        })
    }

    #[test]
    fn preview_and_live_selection_are_distinct_and_do_not_leak_settings() {
        let (pool, mut timers, valid) = data();
        let view = |timers: &Timers| snapshot(&pool, timers, &valid, cached, 0, true);
        let next = view(&timers);
        assert_eq!(next.mode, "preview");
        assert_eq!(next.current.as_deref(), Some("current"));
        assert_eq!(next.current_quota, cached("current"));
        assert_eq!(next.target.unwrap().account, "soon");
        let t = timers.get_mut("current").unwrap();
        t.options.prompt = "private-message".into();
        t.attempted.insert("thread".into(), "private-turn".into());
        t.pending = Some(PendingSwitch::Checking);
        assert_eq!(view(&timers).mode, "checking");
        let t = timers.get_mut("current").unwrap();
        t.pending = Some(PendingSwitch::Selected(Target {
            account: "later".into(),
            provider: "private-provider".into(),
            quota: cached("later").unwrap(),
        }));
        assert!(!serde_json::to_string(t)
            .unwrap()
            .contains("private-provider"));
        let result = view(&timers);
        assert_eq!(result.mode, "selected");
        assert!(!serde_json::to_string(&result).unwrap().contains("private-"));
        assert_eq!(result.target.unwrap().account, "later");
    }

    #[test]
    fn missing_or_stale_data_does_not_promise_a_target() {
        let (pool, mut timers, mut valid) = data();
        let view = |pool: &Pool, timers: &Timers, valid: &HashSet<String>| {
            snapshot(pool, timers, valid, |_| None, 0, true)
        };
        assert_eq!(view(&Pool::default(), &timers, &valid).mode, "unmanaged");
        assert_eq!(view(&pool, &timers, &valid).mode, "unknown");
        let exhausted = snapshot(
            &pool,
            &timers,
            &valid,
            |_| {
                Some(Quota {
                    five_used: 0.,
                    week_used: 100.,
                    resets_at: None,
                })
            },
            0,
            true,
        );
        assert_eq!(exhausted.mode, "exhausted");
        assert!(exhausted.target.is_none());
        valid.retain(|id| id == "current");
        assert_eq!(view(&pool, &timers, &valid).mode, "noCandidates");
        timers.get_mut("current").unwrap().options.rotate = false;
        assert_eq!(view(&pool, &timers, &valid).mode, "off");
        valid.clear();
        assert_eq!(view(&pool, &timers, &valid).mode, "reauth");
    }

    #[test]
    fn failed_live_queries_take_precedence_over_cached_readings() {
        let (pool, mut timers, valid) = data();
        let t = timers.get_mut("current").unwrap();
        t.status = "quota_failed".into();
        t.options.restart = true;
        let result = snapshot(&pool, &timers, &valid, cached, 0, false);
        assert_eq!(result.issue, Some("quota_failed"));
        assert!(result.current_quota.is_none() && result.recovery_paused);
        timers.get_mut("current").unwrap().status = "quota_unavailable".into();
        let result = snapshot(&pool, &timers, &valid, cached, 0, true);
        assert_eq!(result.issue, Some("quota_unavailable"));
        assert!(result.target.is_none() && !result.recovery_paused);
    }

    #[test]
    fn show_all_live_queues_then_only_the_latest_result_across_accounts() {
        let (_, mut timers, _) = data();
        for (source, at, status) in [
            ("current", 21, "recovering"),
            ("later", 14, "recovering"),
            ("soon", 26, "partial"),
        ] {
            let t = timers.get_mut(source).unwrap();
            t.status = status.into();
            t.last_event = status.into();
            t.last_at = at;
            t.wait_wake_at = Some(9999);
            t.recovery.push(
                serde_json::from_value(json!({"thread_id":"task","state":"turn_failed"})).unwrap(),
            );
        }
        let active = batches(&timers, true);
        assert_eq!(active.len(), 2);
        assert_eq!(active[0].source, "later");
        assert_eq!(active[0].wait_wake_at, Some(9999));
        assert_eq!(active[1].source, "current");
        assert!(batches(&timers, false)
            .iter()
            .all(|b| b.recovery.is_empty() && b.wait_wake_at.is_none()));
        for t in timers.values_mut() {
            t.status = "standby".into();
        }
        let history = batches(&timers, true);
        assert_eq!(history.len(), 1);
        assert!(!history[0].live);
        assert_eq!(history[0].event, "partial");
        assert_eq!(history[0].wait_wake_at, None);
        let t = timers.get_mut("soon").unwrap();
        t.pending = Some(PendingSwitch::Selected(Target {
            account: "later".into(),
            provider: "card".into(),
            quota: cached("later").unwrap(),
        }));
        t.record_selection();
        t.record_selection();
        let roundtrip: Timer = serde_json::from_value(serde_json::to_value(t).unwrap()).unwrap();
        assert_eq!(roundtrip.switch_target.as_deref(), Some("later"));
        assert!(roundtrip.recovery.is_empty());
    }
}
