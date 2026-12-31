use super::*;
use serde_json::{json, Value};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command};

#[path = "protocol.rs"]
mod protocol;
pub(super) use protocol::Client;

fn process(file: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut p = Command::new(file);
    #[cfg(windows)]
    p.creation_flags(0x08000000);
    p.kill_on_drop(true).stderr(Stdio::null());
    p
}
async fn windows(script: &str) -> Result<String, ()> {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").ok_or(())?)
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let result = process(exe)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .await
        .map_err(|_| ())?;
    if !result.status.success() {
        return Err(());
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}
async fn cli() -> Result<PathBuf, ()> {
    let root=windows("[Console]::OutputEncoding=[Text.Encoding]::UTF8; (Get-AppxPackage OpenAI.Codex).InstallLocation").await?;
    let path = PathBuf::from(root).join("app/resources/codex.exe");
    if path.is_absolute() && path.is_file() {
        Ok(path)
    } else {
        Err(())
    }
}
fn command(path: &PathBuf) -> Command {
    let mut cmd = process(path);
    cmd.current_dir(crate::codex_config::get_codex_config_dir())
        .env("CODEX_HOME", crate::codex_config::get_codex_config_dir())
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .env_remove("CODEX_ACCESS_TOKEN")
        .env_remove("CODEX_THREAD_ID");
    cmd
}
async fn rpc(method: &str, params: Value) -> Result<Value, ()> {
    tokio::time::timeout(Duration::from_secs(25), async {
        Client::connect().await?.call(method, params).await
    })
    .await
    .map_err(|_| ())?
}
pub(super) async fn matches_account(m: &CodexOAuthManager, id: &str) -> bool {
    let Ok(expected) = m.chatgpt_account_id_for_account(id).await else {
        return false;
    };
    let Ok(live) = rpc("account/rateLimits/read", Value::Null).await else {
        return false;
    };
    if live["accountId"].as_str() != Some(expected.as_str()) {
        return false;
    }
    // Reject ambiguous workspaces shared by more than one managed user.
    for other in m.list_accounts().await {
        if other.id != id
            && m.chatgpt_account_id_for_account(&other.id)
                .await
                .ok()
                .as_ref()
                == Some(&expected)
        {
            return false;
        }
    }
    true
}
#[tauri::command]
pub async fn codex_timer_threads() -> Result<Vec<Value>, String> {
    crate::scope::Feature::Sessions
        .require_for(&crate::app_config::AppType::Codex)
        .map_err(|e| e.to_string())?;
    let mut list = Vec::new();
    let mut cursor = Value::Null;
    let mut client = Client::connect().await.map_err(|_| "无法连接本机 Codex")?;
    for _ in 0..10 {
        let response = client
            .call(
                "thread/list",
                json!({"limit":100,"sourceKinds":[],"cursor":cursor,"archived":false}),
            )
            .await
            .map_err(|_| "无法读取桌面端会话")?;
        for item in response["data"].as_array().ok_or("无会话列表")? {
            if item["ephemeral"] == true
                || item["parentThreadId"].is_string()
                || item["modelProvider"] != "openai"
            {
                continue;
            }
            let Some(id) = item["id"].as_str() else {
                continue;
            };
            if uuid::Uuid::parse_str(id).is_err() {
                continue;
            }
            let name = item["name"]
                .as_str()
                .or_else(|| item["preview"].as_str())
                .unwrap_or("")
                .chars()
                .take(70)
                .collect::<String>();
            list.push(json!({"id":id,"name":name,"updated":item["updatedAt"]}));
        }
        cursor = response["nextCursor"].clone();
        if !cursor.is_string() {
            break;
        }
    }
    Ok(list)
}
#[tauri::command]
pub async fn codex_timer_models(
    account_id: String,
    state: State<'_, CodexOAuthState>,
) -> Result<Vec<Value>, String> {
    crate::scope::require_enabled(&crate::app_config::AppType::Codex).map_err(|e| e.to_string())?;
    let remote = models_for_account(&state.0, &account_id).await?;
    crate::scope::require_enabled(&crate::app_config::AppType::Codex).map_err(|e| e.to_string())?;
    let local = rpc("model/list", json!({"limit":100}))
        .await
        .unwrap_or_default();
    let mut out = Vec::new();
    for model in remote {
        let found = local["data"]
            .as_array()
            .and_then(|a| a.iter().find(|v| v["model"] == model.id));
        let levels: Vec<_> = found
            .and_then(|v| v["supportedReasoningEfforts"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|x| x["reasoningEffort"].as_str())
            .collect();
        out.push(json!({"id":model.id,"levels":levels}));
    }
    Ok(out)
}
pub(super) async fn thread(id: &str) -> Result<(PathBuf, String, String), ()> {
    uuid::Uuid::parse_str(id).map_err(|_| ())?;
    let t = rpc("thread/read", json!({"threadId":id,"includeTurns":true})).await?;
    let v = &t["thread"];
    let last = v["turns"].as_array().and_then(|a| a.last()).ok_or(())?;
    if v["id"] != id
        || v["modelProvider"] != "openai"
        || last["status"] == "inProgress"
        || v["status"]["type"] == "active"
    {
        return Err(());
    }
    let cwd = PathBuf::from(v["cwd"].as_str().ok_or(())?);
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err(());
    }
    Ok((
        cwd,
        last["id"].as_str().ok_or(())?.to_string(),
        last["status"].as_str().ok_or(())?.to_string(),
    ))
}
pub(super) async fn resume(
    id: &str,
    cwd: PathBuf,
    model: Option<&str>,
    effort: Option<&str>,
    msg: &str,
) -> Result<(), ()> {
    let mut cmd = command(&cli().await?);
    cmd.current_dir(cwd).args([
        "exec",
        "--sandbox",
        "read-only",
        "--skip-git-repo-check",
        "resume",
    ]);
    if let Some(v) = model {
        cmd.arg("--model").arg(v);
    }
    if let Some(v) = effort {
        cmd.arg("--effort").arg(v);
    }
    let mut child = cmd
        .args([id, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|_| ())?;
    child
        .stdin
        .take()
        .ok_or(())?
        .write_all(msg.as_bytes())
        .await
        .map_err(|_| ())?;
    if child.wait().await.map_err(|_| ())?.success() {
        Ok(())
    } else {
        Err(())
    }
}
#[cfg(windows)]
#[path = "restart_manager.rs"]
mod restart_manager;

#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) enum Launch {
    NewProcess,
    Resident,
}

// Keep paths and command lines local. Only process identities from this
// session and the registered stable package are candidates for recovery.
#[cfg(windows)]
const APP_LOOKUP: &str = r#"
$ErrorActionPreference='Stop'
$app=Get-AppxPackage OpenAI.Codex
$root=$app.InstallLocation
if(!$root -or !$app.PackageFamilyName){exit 2}
$paths=@("$root\app\ChatGPT.exe","$root\app\Codex.exe")
$session=(Get-Process -Id $PID).SessionId
$all=@([Diagnostics.Process]::GetProcessesByName('ChatGPT')) + @([Diagnostics.Process]::GetProcessesByName('Codex'))
$instances=@($all |
  Where-Object {$_.SessionId -eq $session -and $_.Path -in $paths} |
  ForEach-Object { ,@($_.Id,$_.StartTime.ToFileTimeUtc(),($_.MainWindowHandle -ne 0)) })
@{family=$app.PackageFamilyName;instances=$instances} | ConvertTo-Json -Depth 4 -Compress
"#;

type Instance = (u32, u64);

#[cfg(any(windows, test))]
fn select_instance(
    candidates: &[(u32, u64, bool)],
    is_main: impl Fn(u32, u64) -> Result<bool, ()>,
) -> Result<Option<(Instance, bool)>, ()> {
    let mut selected = None;
    for &(pid, created, visible) in candidates {
        if !is_main(pid, created)? {
            continue;
        }
        if selected.is_some() {
            return Err(());
        }
        selected = Some(((pid, created), visible));
    }
    Ok(selected)
}

#[cfg(windows)]
async fn desktop_instance() -> Result<Option<(Instance, bool)>, ()> {
    #[derive(serde::Deserialize)]
    struct Snapshot {
        family: String,
        instances: Vec<(u32, u64, bool)>,
    }
    let snapshot = windows(APP_LOOKUP).await?;
    let data: Snapshot = serde_json::from_str(&snapshot).map_err(|_| ())?;
    tokio::task::spawn_blocking(move || {
        select_instance(&data.instances, |pid, created| {
            crate::services::desktop_app::is_codex_recovery_main(pid, created, &data.family)
        })
    })
    .await
    .map_err(|_| ())?
}

#[cfg(not(windows))]
async fn desktop_instance() -> Result<Option<(Instance, bool)>, ()> {
    Err(())
}

fn open_command(id: Option<&str>) -> Result<String, ()> {
    let open = match id {
        Some(id) => {
            let uuid = uuid::Uuid::parse_str(id).map_err(|_| ())?;
            format!("Start-Process 'codex://threads/{uuid}'")
        }
        // No matching thread: launch the registered app without navigating
        // to an arbitrary (potentially unrelated) conversation.
        None => r#"
$family=(Get-AppxPackage OpenAI.Codex).PackageFamilyName
if(!$family){exit 2}
Start-Process explorer.exe -ArgumentList ("shell:AppsFolder\"+$family+"!App")
"#
        .to_owned(),
    };
    Ok(open)
}

// The native queue is consumed on load. Never enqueue while an old desktop
// process could still load the thread using its previous sign-in.
#[must_use]
pub(super) struct PendingLaunch {
    before: Option<Instance>,
    open: String,
}

pub(super) async fn prepare_restart(
    id: Option<&str>,
    allow_exit: bool,
) -> Result<PendingLaunch, ()> {
    let open = open_command(id)?;
    let before = tokio::time::timeout(Duration::from_secs(35), desktop_instance())
        .await
        .map_err(|_| ())??
        .map(|(id, _)| id);
    if let Some((pid, created)) = before.filter(|_| allow_exit) {
        #[cfg(windows)]
        {
            let result =
                tokio::task::spawn_blocking(move || restart_manager::request_exit(pid, created))
                    .await
                    .map_err(|_| ())?;
            log::info!("Codex recovery: normal exit request pid={pid} result={result:?}");
        }
        #[cfg(not(windows))]
        {
            let _ = (pid, created);
            return Err(());
        }
    }
    Ok(PendingLaunch { before, open })
}

impl PendingLaunch {
    pub(super) async fn wait_for_exit(&self) -> Result<(), ()> {
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                // A process can vanish mid-scan. Only an unambiguous empty
                // snapshot is evidence that it is safe to queue a message.
                if let Ok(None) = desktop_instance().await {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        })
        .await
        .map_err(|_| ())
    }

    pub(super) async fn open(self) -> Result<Launch, ()> {
        launch(self.before, &self.open).await
    }
}

pub(super) async fn open_thread(id: Option<&str>) -> Result<Launch, ()> {
    launch(None, &open_command(id)?).await
}

async fn launch(before: Option<Instance>, open: &str) -> Result<Launch, ()> {
    let after = tokio::time::timeout(Duration::from_secs(35), async {
        windows(&format!("$ErrorActionPreference='Stop'\n{open}")).await?;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Ok(Some((id, true))) = desktop_instance().await {
                break Ok::<_, ()>(id);
            }
        }
    })
    .await
    .map_err(|_| ())??;
    let outcome = if before == Some(after) {
        Launch::Resident
    } else {
        Launch::NewProcess
    };
    log::info!("Codex recovery: visible pid={} launch={outcome:?}", after.0);
    Ok(outcome)
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn recovery_never_chooses_an_independent_window_or_an_ambiguous_main() {
        let apps = [(1, 10, true), (2, 20, false), (3, 30, true)];
        let default = |pid, time| Ok(pid == 2 && time == 20);
        assert_eq!(select_instance(&apps, default), Ok(Some(((2, 20), false))));
        assert_eq!(select_instance(&apps[..1], default), Ok(None));
        assert_eq!(select_instance(&[], default), Ok(None));
        assert!(select_instance(&apps, |_, _| Ok(true)).is_err());
        let unreadable = |pid, _| if pid == 3 { Err(()) } else { Ok(pid == 2) };
        assert!(select_instance(&apps, unreadable).is_err());
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires an open default Codex desktop window, read-only"]
    async fn detect_running_codex_without_restarting_it() {
        let (instance, visible) = desktop_instance().await.unwrap().unwrap();
        assert!(visible);
        let pending = prepare_restart(None, false).await.unwrap();
        assert_eq!(pending.before, Some(instance));
    }

    #[test]
    fn invalid_target_cannot_trigger_shutdown() {
        assert!(open_command(Some("not-a-thread")).is_err());
        let id = uuid::Uuid::new_v4().to_string();
        let open = open_command(Some(&id)).unwrap();
        assert_eq!(open, format!("Start-Process 'codex://threads/{id}'"));
        assert!(!open_command(None).unwrap().contains("threads/"));
    }
}
