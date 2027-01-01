use super::*;
use crate::scope::{app_enabled, Feature};
use crate::{app_config::AppType, services::ProviderService, store::AppState};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use tauri::{Emitter, Manager};

#[path = "overview.rs"]
mod overview;
#[path = "recovery.rs"]
mod recovery;
#[path = "rotation.rs"]
mod rotation;
pub use overview::*;
const V7_PROMPT: &str = "请继续上一轮未完成的任务，先检查已有进度，避免重复操作。";

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Options {
    enabled: bool,
    model: String,
    effort: String,
    conversation: String,
    send_once: bool,
    switch_when_idle: bool,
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
    // Scheduled messages have their own receipt. They must never overwrite
    // the recovery batch or pretend that a provider switch took place.
    #[serde(skip_serializing_if = "Option::is_none")]
    scheduled: Option<recovery::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scheduled_guard: Option<recovery::scheduled::Guard>,
    send_revision: u32,
    recovery: Vec<recovery::Report>,
    // A confirmed interruption is distinct from an attempted delivery. These
    // fields never leave the private timer store, including in the UI DTO.
    #[serde(skip_serializing_if = "recovery::backlog::Pending::is_empty")]
    deferred: recovery::backlog::Pending,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    watching: BTreeMap<String, String>,
    // Belongs to last_event, including when this account is now on standby.
    #[serde(skip_serializing_if = "Option::is_none")]
    switch_target: Option<String>,
    #[serde(skip)]
    pending: Option<PendingSwitch>,
    #[serde(skip)]
    recovery_titles: BTreeMap<String, String>,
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
#[derive(Clone)]
enum PendingSwitch {
    Checking,
    Selected(rotation::Target),
}

impl Timer {
    fn record_selection(&mut self) {
        if let Some(PendingSwitch::Selected(target)) = self.pending.take() {
            self.switch_target = Some(target.account);
            recovery::monitor::keep_running(self);
        }
    }
}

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
            migrate_idle_switch(
                &mut t.options,
                v["options"].get("switch_when_idle").is_some(),
            );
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
// Only inherit an existing combination of permissions. Explicit opt-outs must
// survive future saves, including when the user edits a different section.
fn migrate_idle_switch(o: &mut Options, configured: bool) {
    if !configured {
        o.switch_when_idle = o.enabled && o.rotate && o.restart && !o.conversation.is_empty();
    }
}

fn normalize(t: &mut Timer, from_disk: bool) {
    if t.options.conversation.is_empty() {
        t.options.send_once = false;
        t.options.switch_when_idle = false;
    }
    if from_disk {
        recovery::scheduled::on_load(t);
        recovery::backlog::on_load(t);
        recovery::monitor::on_load(t);
    }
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
            || (o.conversation.is_empty()
                && (o.send_once
                    || o.switch_when_idle
                    || o.model.len() > 160
                    || o.effort.len() > 24
                    || (!o.effort.is_empty() && o.model.is_empty()))))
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
    recovery::present(&mut result, sessions_enabled());
    result.attempted.clear();
    result.scheduled_guard = None;
    if result.sessions_enabled == Some(false) {
        result.scheduled = None;
    }
    result
}

// A dialog opened before a one-shot was consumed must not silently restore it,
// even when an unrelated switch setting is saved in the same dialog.
#[derive(Deserialize)]
pub struct SendRevision {
    account: String,
    revision: u32,
}

fn check_revision(map: &Timers, expected: Option<&SendRevision>) -> Result<(), String> {
    if expected.is_some_and(|e| map.get(&e.account).map_or(0, |t| t.send_revision) != e.revision) {
        return Err("定时发送设置已更新，请重新打开设置确认，避免重复发送".into());
    }
    Ok(())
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
        if scope != TimerScope::Switch {
            if o.enabled && !t.options.enabled && t.due == 0 {
                t.due = now + 10;
            }
            recovery::scheduled::settings_changed(t, o)?;
            let dest = &mut t.options;
            dest.enabled = o.enabled;
            dest.prompt.clone_from(&o.prompt);
            dest.conversation.clone_from(&o.conversation);
            dest.send_once = o.send_once;
            dest.switch_when_idle = o.switch_when_idle;
            // The desktop owns its model and reasoning settings. Do not
            // copy an invisible model from another account in batch mode.
            if o.conversation.is_empty() {
                dest.model.clone_from(&o.model);
                dest.effort.clone_from(&o.effort);
            }
        }
        if scope != TimerScope::Send {
            let dest = &mut t.options;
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
            if !recovery::backlog::enabled(dest) {
                recovery::backlog::cancel_all(t);
            }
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
    expected: Option<SendRevision>,
    state: State<'_, Arc<Scheduler>>,
) -> Result<Timer, String> {
    crate::scope::require_enabled(&AppType::Codex).map_err(|e| e.to_string())?;
    let mut map = state.0.lock().map_err(|_| "计时服务不可用")?;
    if let Some(o) = options {
        check_revision(&map, expected.as_ref())?;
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
    expected: Option<SendRevision>,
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
    if scope != TimerScope::Switch
        && options.enabled
        && options.conversation.is_empty()
        && !options.model.is_empty()
    {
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
    if scope != TimerScope::Switch {
        check_revision(&map, expected.as_ref())?;
    }
    apply_settings(&mut map, &account_ids, &options, scope, save)
}

pub fn start_hi_timers(manager: Arc<CodexOAuthManager>, app: tauri::AppHandle) -> Arc<Scheduler> {
    let version = serde_json::from_str::<serde_json::Value>(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../autohi-release.json"
    )))
    .ok();
    let revision = version
        .as_ref()
        .and_then(|v| v["label"].as_str())
        .unwrap_or("AutoHi");
    log::info!(
        "Codex automation: started {} + {revision}",
        env!("CARGO_PKG_VERSION")
    );
    let timers = Arc::new(Scheduler(
        Mutex::new(load()),
        tokio::sync::Mutex::new(()),
        app,
    ));
    let state = timers.clone();
    recovery::monitor::start(timers.clone());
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
                            matches!(
                                t.status.as_str(),
                                "recovering" | "restoring" | "timed_switching"
                            ) || matches!(
                                t.scheduled_guard,
                                Some(recovery::scheduled::Guard::Claimed { .. })
                            )
                        })
                    {
                        result = Ok(task.await);
                    }
                    let mut map = s.0.lock().unwrap();
                    if let Some(t) = map.get_mut(&id).filter(|t| t.next == i64::MAX) {
                        let now = Utc::now().timestamp();
                        let (status, delay) =
                            result.ok().and_then(Result::ok).unwrap_or(("error", 120));
                        let status = if status == "error"
                            && matches!(t.pending, Some(PendingSwitch::Selected(_)))
                        {
                            "switch_failed"
                        } else {
                            status
                        };
                        if t.status != status {
                            log::info!("Codex automation: {status}");
                        }
                        t.record_selection();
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
            | "switch_failed"
            | "recheck_failed"
            | "default_failed"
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
            | "monitoring"
            | "quota_again"
            | "delivery_failed"
            | "task_failed"
            | "skipped"
            | "partial"
            | "recovery_aborted"
    )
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
fn active(s: &Scheduler) -> Option<String> {
    rotation::Pool::read(s).ok()?.current
}
fn rotating(s: &Scheduler, id: &str) -> bool {
    s.0.lock()
        .unwrap()
        .get(id)
        .is_some_and(|t| t.options.rotate)
}
// Both triggers must publish the official card, verify the live desktop login
// and update the authorization center's default account, in that order.
async fn switch_direct_account(
    s: &Scheduler,
    m: &CodexOAuthManager,
    other: &str,
    provider: &str,
) -> Result<(), &'static str> {
    if crate::commands::switch_provider(s.2.clone(), "codex".to_owned(), provider.to_owned())
        .await
        .is_err()
    {
        return Err("switch_failed");
    }
    let _ = s.2.emit(
        "provider-switched",
        serde_json::json!({"appType":"codex","providerId":provider}),
    );
    crate::tray::schedule_tray_refresh(&s.2);
    if active(s).as_deref() != Some(other) || !desktop::matches_account(m, other).await {
        return Err("unverified");
    }
    if m.set_default_account(other).await.is_err() {
        return Err("default_failed");
    }
    if m.default_account_id().await.as_deref() != Some(other) || active(s).as_deref() != Some(other)
    {
        return Err("unverified");
    }
    // The selected provider and the account manager have independent caches.
    let _ = s.2.emit(MANAGED_AUTH_UPDATED_EVENT, "codex_oauth");
    crate::tray::schedule_tray_refresh(&s.2);
    log::info!("Codex timer: verified account change");
    Ok(())
}

async fn rotate(
    s: &Scheduler,
    m: &CodexOAuthManager,
    id: &str,
    o: &Options,
) -> Result<(&'static str, i64), ()> {
    let guard = s.1.lock().await;
    let pool = rotation::Pool::read(s)?;
    if pool.current.as_deref() != Some(id) {
        return Ok(("standby", 90));
    }
    if !desktop::matches_account(m, id).await {
        return Ok(("identity", 90));
    }
    let valid = rotation::valid_accounts(m).await;
    let cards = {
        let mut map = s.0.lock().unwrap();
        map.get_mut(id).ok_or(())?.pending = Some(PendingSwitch::Checking);
        pool.candidates(&map, &valid)
    };
    let target = match rotation::select(s, m, cards).await {
        Ok(target) => target,
        Err(miss) => {
            // Scan while the failure is fresh, even if no replacement can
            // be selected for hours. A missing quota is never permission to send.
            let waiting = recovery::backlog::hold(s, id, o).await?;
            return Ok(match miss {
                rotation::Miss::Unavailable => ("quota_unavailable", 90),
                _ if waiting => ("waiting_quota", 90),
                _ => ("none", 90),
            });
        }
    };
    s.0.lock().unwrap().get_mut(id).ok_or(())?.pending =
        Some(PendingSwitch::Selected(target.clone()));
    let other = &target.account;
    let mut plan = if o.restart && sessions_enabled() {
        match recovery::discover(o).await {
            Ok(plan) => Some(plan),
            Err(reason) => return Ok((reason, 60)),
        }
    } else {
        None
    };
    if let Some(snapshot) = plan.as_mut().filter(|_| recovery::backlog::enabled(o)) {
        recovery::backlog::include(s, id, snapshot).await?;
    }
    let Some(fresh) = rotation::query(s, m, id).await else {
        return Ok(("recheck_failed", 60));
    };
    // A manual switch, logout, deleted/rebound card, or a reset while the
    // desktop scan was running invalidates the plan. Never switch on old ids.
    if !fresh.exhausted() || !desktop::matches_account(m, id).await {
        return Ok(("changed", 60));
    }
    let valid = rotation::valid_accounts(m).await;
    if !rotation::Pool::read(s)?.still_eligible(id, &target, &s.0.lock().unwrap(), &valid) {
        return Ok(("changed", 60));
    }
    if target
        .quota
        .resets_at
        .is_some_and(|end| end <= Utc::now().timestamp())
    {
        return Ok(("changed", 5));
    }
    if let Some(plan) = plan.as_mut() {
        plan.seal_before_switch();
    }
    if let Err(reason) = switch_direct_account(s, m, other, &target.provider).await {
        return Ok((reason, if reason == "switch_failed" { 90 } else { 120 }));
    }
    if let Some(plan) = plan {
        let event = recovery::run(s, m, id, other, o, plan, guard).await;
        log::info!("Codex recovery: batch outcome={event}");
        return Ok((event, 120));
    }
    Ok(("switched", 120))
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
    let Some(quota) = rotation::query(s, m, id).await else {
        return Ok(("quota_failed", 120));
    };
    let (five, week) = (quota.five_used, quota.week_used);
    let end = quota.resets_at.map(|v| v + 10);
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
            recovery::scheduled::end_wait(t);
            save(&map).map_err(|_| ())?
        }
        result
    };
    if let Some(result) = recovery::backlog::retry(s, m, id, &o, quota).await? {
        return Ok(result);
    }
    if quota.exhausted() {
        if o.rotate {
            return rotate(s, m, id, &o).await;
        }
        return Ok((if week >= 100. { "weekly" } else { "exhausted" }, 300));
    }
    if o.enabled
        && !o.conversation.is_empty()
        && can_send(&o)
        && recovery::scheduled::unresolved(s, id)
    {
        // Reconcile a possible write before considering the next window,
        // even if that message already used some of the new quota.
        return Ok(recovery::scheduled::reconcile(s, m, id).await);
    }
    if !o.enabled || !should_send(due, now, five, week) {
        return Ok(("armed", 300));
    }
    if !can_send(&o) {
        return Ok(("standby", 30));
    }
    if !o.conversation.is_empty() {
        return Ok(recovery::scheduled::send(s, m, id, &o, due).await);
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
    let token = m.get_valid_token_for_account(id).await.map_err(|_| ())?;
    let account = m.chatgpt_account_id_for_account(id).await.map_err(|_| ())?;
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
        assert!(is_recovery_event("switch_failed"));
        assert!(is_recovery_event("default_failed"));
        assert!(is_recovery_event("recheck_failed"));
        assert!(is_recovery_event("batch_done"));
        assert!(is_recovery_event("partial"));
        assert!(!is_recovery_event("standby"));
        assert!(!is_recovery_event("armed"));
    }
    #[test]
    fn quota_guard() {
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
