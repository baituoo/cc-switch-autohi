use super::*;
use crate::scope::{app_enabled, Feature};
use crate::{app_config::AppType, services::ProviderService, store::AppState};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use tauri::{Emitter, Manager};

#[path = "recovery.rs"]
mod recovery;
const V7_PROMPT: &str = "请继续上一轮未完成的任务，先检查已有进度，避免重复操作。";

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Options {
    enabled: bool,
    model: String,
    effort: String,
    conversation: String,
    prompt: String,
    rotate: bool,
    restart: bool,
    resume: String,
    proceed: bool,
    auto_resume: bool,
    resume_prompt: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Timer {
    due: i64,
    status: String,
    last_event: String,
    last_at: i64,
    options: Options,
    recovery: Vec<recovery::Report>,
    // Ephemeral UI hint only. Zero means a recheck without a known wake time.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    wait_wake_at: Option<i64>,
    // A view of the current device setting, never persisted with an account.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    sessions_enabled: Option<bool>,
    // Last submitted turn per thread. Kept separately from the latest UI
    // batch so a restart or another account switching cannot replay it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    attempted: BTreeMap<String, String>,
    #[serde(skip)]
    next: i64,
}
type Timers = BTreeMap<String, Timer>;
pub struct Scheduler(Mutex<Timers>, tokio::sync::Mutex<()>, tauri::AppHandle);

fn path() -> std::path::PathBuf {
    crate::config::get_app_config_dir().join("codex-hi-timers.json")
}
fn save(map: &Timers) -> Result<(), String> {
    crate::config::write_json_file_private(&path(), map).map_err(|e| e.to_string())
}
fn load() -> Timers {
    let old: BTreeMap<String, serde_json::Value> =
        crate::config::read_json_file(&path()).unwrap_or_default();
    old.into_iter()
        .filter_map(|(id, v)| {
            let mut t: Timer = serde_json::from_value(v.clone()).ok()?;
            if v.get("options").is_none() {
                let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
                t.options = Options {
                    enabled: text("conversation_id").is_empty(),
                    prompt: text("prompt"),
                    model: text("model"),
                    effort: text("effort"),
                    conversation: text("conversation_id"),
                    ..Default::default()
                };
                if !t.options.enabled || v["auto_switch"] == true {
                    t.status = "review".into()
                }
            }
            normalize(&mut t, true);
            Some((id, t))
        })
        .collect()
}
fn normalize(t: &mut Timer, from_disk: bool) {
    if t.options.prompt.is_empty() {
        t.options.prompt = "hi".into()
    }
    // Previous releases persisted the built-in prompt like a custom one.
    // Migrate that exact value on load, preserving every other instruction.
    let prompt = t.options.resume_prompt.trim();
    if prompt.is_empty() || (from_disk && prompt == V7_PROMPT) {
        t.options.resume_prompt = "继续".into();
    }
    if from_disk && matches!(t.status.as_str(), "recovering" | "restoring") {
        recovery::abort(t);
    }
}
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TimerScope {
    Send,
    Switch,
    All,
}

fn validate(o: &Options, scope: TimerScope) -> Result<(), String> {
    let valid_id = |v: &str| v.is_empty() || uuid::Uuid::parse_str(v).is_ok();
    if scope != TimerScope::Switch
        && (!valid_id(&o.conversation)
            || o.prompt.trim().is_empty()
            || o.prompt.len() > 32768
            || o.model.len() > 160
            || o.effort.len() > 24
            || (!o.effort.is_empty() && o.model.is_empty()))
    {
        return Err("请检查定时消息、模型、思考强度及会话设置".into());
    }
    if scope != TimerScope::Send
        && (!valid_id(&o.resume)
            || o.proceed && !o.restart
            || o.restart && (!o.rotate || (!o.auto_resume && o.resume.is_empty()))
            || o.proceed && o.resume_prompt.trim().is_empty()
            || o.resume_prompt.trim().chars().count() > 2000)
    {
        return Err("请检查切号、恢复会话和续发指令设置".into());
    }
    Ok(())
}

fn view(timer: &Timer) -> Timer {
    let mut result = timer.clone();
    normalize(&mut result, false);
    result.sessions_enabled = Some(sessions_enabled());
    result.attempted.clear();
    result
}

// Merge each selected section into the latest account data under one mutex.
// Never copy deadlines, execution history or replay guards between accounts.
fn apply_settings(
    current: &mut Timers,
    ids: &[String],
    o: &Options,
    scope: TimerScope,
    persist: impl FnOnce(&Timers) -> Result<(), String>,
) -> Result<Timers, String> {
    validate(o, scope)?;
    if ids.is_empty() || ids.iter().any(|v| v.trim().is_empty()) {
        return Err("请选择至少一个可用账号".into());
    }
    let mut updated = current.clone();
    let mut results = Timers::new();
    let now = Utc::now().timestamp();
    for id in ids {
        if results.contains_key(id) {
            return Err("账号重复，请重新选择".into());
        }
        let t = updated.entry(id.clone()).or_default();
        if t.next == i64::MAX {
            return Err("所选账号正在核对额度或执行任务，未保存任何更改，请稍后再试".into());
        }
        normalize(t, false);
        let dest = &mut t.options;
        if scope != TimerScope::Switch {
            if o.enabled && !dest.enabled && t.due == 0 {
                t.due = now + 10;
            }
            dest.enabled = o.enabled;
            dest.prompt.clone_from(&o.prompt);
            dest.model.clone_from(&o.model);
            dest.effort.clone_from(&o.effort);
            dest.conversation.clone_from(&o.conversation);
        }
        if scope != TimerScope::Send {
            dest.rotate = o.rotate;
            dest.restart = o.restart;
            dest.proceed = o.proceed;
            dest.auto_resume = o.auto_resume;
            dest.resume.clone_from(&o.resume);
            dest.resume_prompt = if o.resume_prompt.trim().is_empty() {
                "继续".into()
            } else {
                o.resume_prompt.trim().to_owned()
            };
        }
        t.next = 0;
        t.status.clear();
        results.insert(id.clone(), view(t));
    }
    persist(&updated)?;
    *current = updated;
    Ok(results)
}

#[tauri::command(rename_all = "camelCase")]
pub fn codex_hi_timer(
    account_id: String,
    options: Option<Options>,
    state: State<'_, Arc<Scheduler>>,
) -> Result<Timer, String> {
    crate::scope::require_enabled(&AppType::Codex).map_err(|e| e.to_string())?;
    let mut map = state.0.lock().map_err(|_| "计时服务不可用")?;
    if let Some(o) = options {
        apply_settings(
            &mut map,
            std::slice::from_ref(&account_id),
            &o,
            TimerScope::All,
            save,
        )?;
    }
    Ok(view(map.get(&account_id).unwrap_or(&Timer::default())))
}

fn supports_selection(models: &[serde_json::Value], o: &Options) -> bool {
    models.iter().any(|m| {
        m["id"] == o.model
            && (o.effort.is_empty()
                || m["levels"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|e| e == &o.effort)))
    })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn codex_hi_timer_batch(
    account_ids: Vec<String>,
    options: Options,
    scope: TimerScope,
    state: State<'_, Arc<Scheduler>>,
    oauth: State<'_, CodexOAuthState>,
) -> Result<BTreeMap<String, Timer>, String> {
    crate::scope::require_enabled(&AppType::Codex).map_err(|e| e.to_string())?;
    validate(&options, scope)?;
    let accounts = oauth.0.list_accounts().await;
    let known = |id: &str| accounts.iter().any(|a| a.id == id && !a.reauth_required);
    if account_ids.is_empty()
        || account_ids.len() > accounts.len()
        || !account_ids.iter().all(|id| known(id))
        || account_ids
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != account_ids.len()
    {
        return Err("请选择有效且已登录的账号，未保存任何更改".into());
    }
    // A model offered to the editing account may not be offered to a target.
    // Check each target before taking the scheduler lock. No prompt is sent.
    if scope != TimerScope::Switch && options.enabled && !options.model.is_empty() {
        for id in &account_ids {
            let account = accounts
                .iter()
                .find(|a| a.id == *id)
                .ok_or("所选账号已移除")?;
            let models = tokio::time::timeout(
                Duration::from_secs(40),
                desktop::codex_timer_models(id.clone(), oauth.clone()),
            )
            .await;
            match models {
                Ok(Ok(rows)) if supports_selection(&rows, &options) => {}
                Ok(Ok(_)) => {
                    return Err(format!(
                        "{} 不支持所选模型或思考强度，请更改选择。所有账号均未修改",
                        account.login
                    ))
                }
                _ => {
                    return Err(format!(
                        "无法核对 {} 的可用模型，请稍后重试。所有账号均未修改",
                        account.login
                    ))
                }
            }
        }
        let refreshed = oauth.0.list_accounts().await;
        if !account_ids
            .iter()
            .all(|id| refreshed.iter().any(|a| a.id == *id && !a.reauth_required))
        {
            return Err("所选账号的登录状态已变化，所有账号均未修改".into());
        }
    }
    crate::scope::require_enabled(&AppType::Codex).map_err(|e| e.to_string())?;
    let mut map = state.0.lock().map_err(|_| "计时服务不可用")?;
    apply_settings(&mut map, &account_ids, &options, scope, save)
}

pub fn start_hi_timers(manager: Arc<CodexOAuthManager>, app: tauri::AppHandle) -> Arc<Scheduler> {
    let timers = Arc::new(Scheduler(
        Mutex::new(load()),
        tokio::sync::Mutex::new(()),
        app,
    ));
    let state = timers.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            // Preserve all deadlines while Codex is disabled or setup is pending.
            if !app_enabled(&AppType::Codex) {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
            let now = Utc::now().timestamp();
            let ids: Vec<_> = {
                let mut map = state.0.lock().unwrap();
                map.iter_mut()
                    .filter_map(|(id, t)| {
                        if t.next > now || !(t.options.enabled || t.options.rotate) {
                            return None;
                        }
                        t.next = i64::MAX;
                        Some(id.clone())
                    })
                    .collect()
            };
            for id in ids {
                let (s, m) = (state.clone(), manager.clone());
                tauri::async_runtime::spawn(async move {
                    // Do not let the quota poll watchdog terminate a live
                    // turn or a serial batch. Each RPC has its own deadline.
                    let task = check(&s, &m, &id);
                    tokio::pin!(task);
                    let mut result =
                        tokio::time::timeout(Duration::from_secs(600), &mut task).await;
                    if result.is_err()
                        && s.0.lock().unwrap().get(&id).is_some_and(|t| {
                            matches!(t.status.as_str(), "recovering" | "restoring")
                        })
                    {
                        result = Ok(task.await);
                    }
                    let mut map = s.0.lock().unwrap();
                    if let Some(t) = map.get_mut(&id).filter(|t| t.next == i64::MAX) {
                        let now = Utc::now().timestamp();
                        let (status, delay) =
                            result.ok().and_then(Result::ok).unwrap_or(("error", 120));
                        if t.status != status {
                            log::info!("Codex automation: {status}");
                        }
                        if is_recovery_event(status) {
                            t.last_event = status.into();
                            t.last_at = now;
                        }
                        t.status = status.into();
                        t.wait_wake_at = None;
                        t.next = now
                            + if t.options.rotate {
                                delay.min(90)
                            } else {
                                delay
                            };
                        if t.options.enabled && t.due > now {
                            t.next = t.next.min(t.due)
                        }
                        if is_recovery_event(status) && save(&map).is_err() {
                            log::warn!("Codex recovery: unable to persist outcome");
                        }
                    }
                });
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    timers
}
fn is_recovery_event(event: &str) -> bool {
    matches!(
        event,
        "unverified"
            | "switched"
            | "continued"
            | "opened"
            | "reopened_continued"
            | "reopen"
            | "changed"
            | "resume_failed"
            | "restart_failed"
            | "desktop_busy"
            | "open_failed"
            | "completed"
            | "busy"
            | "no_match"
            | "scan_failed"
            | "batch_done"
            | "partial"
            | "recovery_aborted"
    )
}
fn candidate(source: &str, target: &str, opted: bool, valid: bool) -> bool {
    source != target && opted && valid
}
fn sessions_enabled() -> bool {
    Feature::Sessions.enabled_for(&AppType::Codex)
}
fn can_send(o: &Options) -> bool {
    app_enabled(&AppType::Codex) && (o.conversation.is_empty() || Feature::Sessions.enabled())
}
fn should_send(due: i64, now: i64, used: f64, weekly: f64) -> bool {
    due > 0 && now >= due && used == 0.0 && weekly < 100.
}
fn exhausted(five: f64, week: f64) -> bool {
    five >= 100. || week >= 100.
}
fn available(q: &SubscriptionQuota) -> Option<(f64, f64, Option<i64>)> {
    if !q.success {
        return None;
    }
    let five = q.tiers.iter().find(|t| t.name == "five_hour")?;
    let week = q.tiers.iter().find(|t| t.name == "seven_day")?;
    let end = five
        .resets_at
        .as_deref()
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .map(|v| v.timestamp() + 10);
    Some((five.utilization, week.utilization, end))
}
fn active(s: &Scheduler) -> Option<String> {
    if !app_enabled(&AppType::Codex) {
        return None;
    }
    let state = s.2.try_state::<AppState>()?;
    if crate::mode::current::is_proxy(&AppType::Codex) {
        return None;
    }
    let card = ProviderService::current(&state, AppType::Codex).ok()?;
    let cards = state.db.get_all_providers(&AppType::Codex).ok()?;
    let p = cards.get(&card)?;
    if p.category.as_deref() != Some("official") {
        return None;
    }
    ProviderService::managed_codex_oauth_account_id(p)
}
fn rotating(s: &Scheduler, id: &str) -> bool {
    s.0.lock()
        .unwrap()
        .get(id)
        .is_some_and(|t| t.options.rotate)
}
async fn rotate(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    o: &Options,
) -> Result<(&'static str, i64), ()> {
    let guard = s.1.lock().await;
    if active(s).as_deref() != Some(id) {
        return Ok(("standby", 90));
    }
    if !desktop::matches_account(m, id).await {
        return Ok(("identity", 90));
    }
    let cards =
        s.2.state::<AppState>()
            .db
            .get_all_providers(&AppType::Codex)
            .map_err(|_| ())?;
    let mut candidates: Vec<_> = cards
        .values()
        .filter(|p| p.category.as_deref() == Some("official"))
        .filter_map(|p| {
            Some((
                ProviderService::managed_codex_oauth_account_id(p)?,
                p.id.clone(),
            ))
        })
        .collect();
    if let Some(i) = candidates.iter().position(|(x, _)| x == id) {
        let n = candidates.len();
        candidates.rotate_left((i + 1) % n)
    }
    let accounts = m.list_accounts().await;
    for (other, card) in candidates {
        if !candidate(
            id,
            &other,
            rotating(s, &other),
            accounts.iter().any(|a| a.id == other && !a.reauth_required),
        ) {
            continue;
        }
        let Ok(q) = query_codex_oauth_quota_for(m, &other).await else {
            continue;
        };
        let Some((five, week, _)) = available(&q) else {
            continue;
        };
        if exhausted(five, week) || !(five >= 0. && week >= 0.) {
            continue;
        }
        let plan = if o.restart && sessions_enabled() {
            match recovery::discover(o).await {
                Ok(plan) => Some(plan),
                Err(reason) => return Ok((reason, 60)),
            }
        } else {
            None
        };
        let fresh = query_codex_oauth_quota_for(m, id).await.map_err(|_| ())?;
        let (f, w, _) = available(&fresh).ok_or(())?;
        if !exhausted(f, w)
            || !rotating(s, &other)
            || active(s).as_deref() != Some(id)
            || !desktop::matches_account(m, id).await
            || !app_enabled(&AppType::Codex)
        {
            return Ok(("changed", 60));
        }
        crate::commands::switch_provider(s.2.clone(), "codex".to_owned(), card.clone())
            .await
            .map_err(|_| ())?;
        let _ = s.2.emit(
            "provider-switched",
            serde_json::json!({"appType":"codex","providerId":card}),
        );
        crate::tray::schedule_tray_refresh(&s.2);
        if active(s).as_deref() != Some(other.as_str())
            || !desktop::matches_account(m, &other).await
        {
            return Ok(("unverified", 120));
        }
        m.set_default_account(&other).await.map_err(|_| ())?;
        log::info!("Codex timer: verified account change");
        if let Some(plan) = plan {
            let event = recovery::run(s, m, id, &other, o, plan, guard).await;
            log::info!("Codex recovery: batch outcome={event}");
            return Ok((event, 120));
        }
        return Ok(("switched", 120));
    }
    Ok(("none", 90))
}
async fn check(s: &Scheduler, m: &CodexOAuthManager, id: &str) -> Result<(&'static str, i64), ()> {
    if !app_enabled(&AppType::Codex) {
        return Ok(("standby", 5));
    }
    if !m.list_accounts().await.iter().any(|a| a.id == id) {
        let mut map = s.0.lock().unwrap();
        map.remove(id);
        save(&map).map_err(|_| ())?;
        return Ok(("removed", 0));
    }
    let q = query_codex_oauth_quota_for(m, id).await.map_err(|_| ())?;
    let (five, week, end) = available(&q).ok_or(())?;
    let now = Utc::now().timestamp();
    let (due, o) = {
        let mut map = s.0.lock().unwrap();
        let t = map.get_mut(id).ok_or(())?;
        let old = t.due;
        if let Some(new) = end.filter(|v| *v > now) {
            t.due = new;
        }
        let result = (t.due, t.options.clone());
        if old != result.0 {
            save(&map).map_err(|_| ())?
        }
        result
    };
    if exhausted(five, week) {
        if o.rotate {
            return rotate(s, m, id, &o).await;
        }
        return Ok((if week >= 100. { "weekly" } else { "exhausted" }, 300));
    }
    if !o.enabled || !should_send(due, now, five, week) {
        return Ok(("armed", 300));
    }
    if !can_send(&o) {
        return Ok(("standby", 30));
    }
    let models = models_for_account(m, id).await.map_err(|_| ())?;
    let model = if o.model.is_empty() {
        models
            .iter()
            .find(|v| v.id.ends_with("-luna") || v.id.ends_with("-mini"))
            .or_else(|| models.iter().find(|v| v.id.starts_with("gpt-")))
    } else {
        models.iter().find(|v| v.id == o.model)
    }
    .ok_or(())?;
    // A model lookup may have refreshed the login. Resolve credentials only
    // after that lookup and only for a temporary request.
    enum Route<'a> {
        Thread(tokio::sync::MutexGuard<'a, ()>, std::path::PathBuf),
        Temporary(String, String),
    }
    let route = if !o.conversation.is_empty() {
        let guard = s.1.lock().await;
        if !can_send(&o) || !desktop::matches_account(m, id).await {
            return Ok(("identity", 90));
        }
        let (cwd, _, _) = desktop::thread(&o.conversation).await?;
        Route::Thread(guard, cwd)
    } else {
        let token = m.get_valid_token_for_account(id).await.map_err(|_| ())?;
        let account = m.chatgpt_account_id_for_account(id).await.map_err(|_| ())?;
        Route::Temporary(token, account)
    };
    if !can_send(&o) {
        return Ok(("standby", 30));
    }
    {
        let mut map = s.0.lock().unwrap();
        let t = map
            .get_mut(id)
            .filter(|t| t.next == i64::MAX && t.due == due)
            .ok_or(())?;
        t.due = Utc::now().timestamp() + 18010;
        save(&map).map_err(|_| ())?;
    }
    let (token, account) = match route {
        Route::Temporary(token, account) => (token, account),
        Route::Thread(_guard, cwd) => {
            desktop::resume(
                &o.conversation,
                cwd,
                (!o.model.is_empty()).then_some(o.model.as_str()),
                (!o.effort.is_empty()).then_some(o.effort.as_str()),
                &o.prompt,
            )
            .await?;
            return Ok(("sent", 30));
        }
    };
    use crate::proxy::providers::codex_oauth_auth::{
        CODEX_OAUTH_CLIENT_VERSION, CODEX_OAUTH_ORIGINATOR,
    };
    let mut body = serde_json::json!({"model":model.id,"store":false,"stream":true,"instructions":if o.prompt=="hi"{"Reply only with hi."}else{"Answer the user request."},"input":[{"role":"user","content":[{"type":"input_text","text":o.prompt}]}]});
    if !o.effort.is_empty() {
        body["reasoning"] = serde_json::json!({"effort":o.effort});
    }
    let mut response = crate::proxy::http_client::get()
        .post("https://chatgpt.com/backend-api/codex/responses")
        .bearer_auth(token)
        .header("chatgpt-account-id", account)
        .header("originator", CODEX_OAUTH_ORIGINATOR)
        .header("version", CODEX_OAUTH_CLIENT_VERSION)
        .header("accept", "text/event-stream")
        .timeout(Duration::from_secs(90))
        .json(&body)
        .send()
        .await
        .map_err(|_| ())?
        .error_for_status()
        .map_err(|_| ())?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
        body.extend_from_slice(&chunk);
        if body.len() > 1048576 {
            return Err(());
        }
        if String::from_utf8_lossy(&body)
            .lines()
            .any(|l| l.trim() == "event: response.completed")
        {
            return Ok(("sent", 30));
        }
    }
    Err(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn template() -> Options {
        Options {
            enabled: true,
            prompt: "morning".into(),
            model: "test".into(),
            effort: "high".into(),
            rotate: true,
            restart: true,
            proceed: true,
            auto_resume: true,
            resume_prompt: "  继续测试  ".into(),
            ..Default::default()
        }
    }

    #[test]
    fn disabled_apps_and_sessions_suspend_only_the_affected_automation() {
        let temporary = Options::default();
        let thread = Options {
            conversation: "thread".into(),
            ..Default::default()
        };
        let _features = crate::scope::disable_features_for_test(&[]);
        let _apps = crate::scope::enable_only_for_test(&[AppType::Codex]);
        assert!(can_send(&temporary) && can_send(&thread) && sessions_enabled());
        {
            let _other = crate::scope::enable_only_for_test(&[AppType::Claude]);
            assert!(!can_send(&temporary) && !can_send(&thread) && !sessions_enabled());
        }
        let _sessions = crate::scope::disable_features_for_test(&[Feature::Sessions]);
        assert!(can_send(&temporary));
        assert!(!can_send(&thread) && !sessions_enabled());
        let timer = Timer::default();
        assert_eq!(view(&timer).sessions_enabled, Some(false));
        assert!(serde_json::to_value(timer)
            .unwrap()
            .get("sessions_enabled")
            .is_none());
    }

    #[test]
    fn only_selected_accounts_and_sections_change() {
        let base = Timer {
            options: Options {
                prompt: "custom".into(),
                resume_prompt: "keep".into(),
                ..Default::default()
            },
            due: 777,
            last_event: "opened".into(),
            attempted: BTreeMap::from([("id".into(), "turn".into())]),
            ..Default::default()
        };
        let mut map = Timers::from([
            ("a".into(), base.clone()),
            ("b".into(), base.clone()),
            ("other".into(), base.clone()),
        ]);
        let ids = ["a".into(), "b".into()];
        let mut o = template();
        o.prompt.clear();
        let result = apply_settings(&mut map, &ids, &o, TimerScope::Switch, |pending| {
            assert!(pending["a"].options.rotate && pending["b"].options.rotate);
            Ok(())
        })
        .unwrap();
        assert_eq!(result.len(), 2);
        assert!(!map["other"].options.rotate);
        for id in ["a", "b"] {
            assert_eq!(map[id].options.prompt, "custom");
            assert_eq!(map[id].options.resume_prompt, "继续测试");
            assert_eq!(map[id].due, 777);
            assert_eq!(map[id].last_event, "opened");
            assert_eq!(map[id].attempted["id"], "turn");
            assert!(result[id].attempted.is_empty());
        }
        let mut send = template();
        send.restart = false;
        send.resume_prompt.clear();
        apply_settings(&mut map, &ids, &send, TimerScope::Send, |_| Ok(())).unwrap();
        assert!(map["a"].options.restart);
        assert_eq!(map["a"].options.resume_prompt, "继续测试");
        assert_eq!(map["b"].options.prompt, "morning");
        assert_eq!(map["b"].options.effort, "high");
        assert_eq!(map["other"].options.prompt, "custom");
    }
    #[test]
    fn batch_is_all_or_nothing_and_preserves_individual_deadlines() {
        let mut map = Timers::from([(
            "b".into(),
            Timer {
                next: i64::MAX,
                due: 1234,
                ..Default::default()
            },
        )]);
        let ids = ["a".into(), "b".into()];
        let o = template();
        assert!(apply_settings(&mut map, &ids, &o, TimerScope::All, |_| panic!("busy")).is_err());
        assert!(!map.contains_key("a"));
        map.get_mut("b").unwrap().next = 1;
        assert!(
            apply_settings(&mut map, &ids, &o, TimerScope::All, |_| Err("disk".into())).is_err()
        );
        assert!(!map.contains_key("a"));
        assert!(!map["b"].options.enabled);
        assert!(apply_settings(&mut map, &[], &o, TimerScope::All, |_| panic!("empty")).is_err());
        assert!(apply_settings(
            &mut map,
            &["a".into(), "a".into()],
            &o,
            TimerScope::All,
            |_| panic!("duplicate")
        )
        .is_err());
        let before = Utc::now().timestamp();
        apply_settings(&mut map, &ids, &o, TimerScope::All, |_| Ok(())).unwrap();
        assert!(map["a"].due >= before + 10);
        assert_eq!(map["b"].due, 1234);
        assert!(map["a"].options == map["b"].options);
    }
    #[test]
    fn batch_checks_each_model_and_effort_pair() {
        let o = template();
        assert!(supports_selection(
            &[serde_json::json!({"id":"test","levels":["high","low"]})],
            &o
        ));
        assert!(!supports_selection(
            &[serde_json::json!({"id":"other","levels":["high"]})],
            &o
        ));
        assert!(!supports_selection(
            &[serde_json::json!({"id":"test","levels":["medium"]})],
            &o
        ));
        let bad = Options {
            resume_prompt: "x".repeat(2001),
            ..template()
        };
        assert!(validate(&bad, TimerScope::Switch).is_err());
        assert!(validate(&bad, TimerScope::All).is_err());
        assert!(validate(&bad, TimerScope::Send).is_ok());
    }
    #[test]
    fn rotation_and_resume() {
        assert!(candidate("a", "b", true, true));
        assert!(!candidate("a", "a", true, true));
        assert!(!candidate("a", "b", false, true));
        assert!(!candidate("a", "b", true, false));
        assert!(is_recovery_event("batch_done"));
        assert!(is_recovery_event("partial"));
        assert!(!is_recovery_event("standby"));
        assert!(!is_recovery_event("armed"));
    }
    #[test]
    fn quota_guard() {
        assert!(exhausted(100., 0.));
        assert!(exhausted(0., 100.));
        assert!(!exhausted(99., 99.));
        assert!(should_send(100, 101, 0., 15.));
        for (due, now, used, weekly) in [
            (0, 100, 0., 1.),
            (101, 100, 0., 2.),
            (100, 101, 0.1, 1.),
            (100, 101, 0., 100.),
        ] {
            assert!(!should_send(due, now, used, weekly));
        }
    }
}
