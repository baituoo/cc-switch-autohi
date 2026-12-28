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

const APP_LOOKUP: &str = r#"
$ErrorActionPreference='Stop'
$root=(Get-AppxPackage OpenAI.Codex).InstallLocation
if(!$root){exit 2}
$paths=@("$root\app\ChatGPT.exe","$root\app\Codex.exe")
$session=(Get-Process -Id $PID).SessionId
function Get-CodexDesktopMain {
  $procs=@(Get-CimInstance Win32_Process -Filter "Name='ChatGPT.exe' OR Name='Codex.exe'" |
    Where-Object {$_.SessionId -eq $session -and $_.ExecutablePath -in $paths -and $_.CommandLine -and $_.CommandLine -notmatch '(?:^|\s)--type[= ]'})
  if($procs.Count -gt 1){exit 3}
  if($procs.Count -eq 1){
    $p=Get-Process -Id $procs[0].ProcessId -ErrorAction SilentlyContinue
    if($p -and $p.Path -in $paths -and $p.SessionId -eq $session){return $p}
  }
}
"#;
fn parse_instance(line: &str) -> Result<(u32, u64), ()> {
    let (pid, time) = line.split_once(':').ok_or(())?;
    Ok((pid.parse().map_err(|_| ())?, time.parse().map_err(|_| ())?))
}
async fn desktop_command(script: &str) -> Result<String, ()> {
    tokio::time::timeout(
        Duration::from_secs(35),
        windows(&format!("{APP_LOOKUP}\n{script}")),
    )
    .await
    .map_err(|_| ())?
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
    before: String,
    open: String,
}

pub(super) async fn prepare_restart(
    id: Option<&str>,
    allow_exit: bool,
) -> Result<PendingLaunch, ()> {
    let open = open_command(id)?;
    let before=desktop_command(r#"
$p=Get-CodexDesktopMain
if(!$p){'absent'}else{
  $visible=@(Get-Process -Name ChatGPT,Codex -ErrorAction SilentlyContinue | Where-Object {$_.SessionId -eq $session -and $_.Path -in $paths -and $_.MainWindowHandle -ne 0})
  if($visible.Count -gt 1){exit 3}
  '{0}:{1}' -f $p.Id,$p.StartTime.ToFileTimeUtc()
}"#).await?;
    if allow_exit && before != "absent" {
        #[cfg(windows)]
        {
            let (pid, created) = parse_instance(&before)?;
            let result =
                tokio::task::spawn_blocking(move || restart_manager::request_exit(pid, created))
                    .await
                    .map_err(|_| ())?;
            log::info!("Codex recovery: normal exit request pid={pid} result={result:?}");
        }
        // Only the Windows restart manager can request a verified normal exit.
        #[cfg(not(windows))]
        return Err(());
    }
    Ok(PendingLaunch { before, open })
}

impl PendingLaunch {
    pub(super) async fn wait_for_exit(&self) -> Result<(), ()> {
        let state = desktop_command(
            r#"
for($i=0;$i -lt 20;$i++){
  if(!(Get-CodexDesktopMain)){'absent'; exit 0}
  Start-Sleep -Milliseconds 400
}
exit 4
"#,
        )
        .await?;
        (state == "absent").then_some(()).ok_or(())
    }

    pub(super) async fn open(self) -> Result<Launch, ()> {
        launch(&self.before, &self.open).await
    }
}

pub(super) async fn open_thread(id: Option<&str>) -> Result<Launch, ()> {
    launch("", &open_command(id)?).await
}

async fn launch(before: &str, open: &str) -> Result<Launch, ()> {
    let script = r#"
OPEN_CODEX
for($i=0;$i -lt 36;$i++){
  Start-Sleep -Milliseconds 500
  $p=Get-CodexDesktopMain
  if($p -and $p.MainWindowHandle -ne 0){
    '{0}:{1}' -f $p.Id,$p.StartTime.ToFileTimeUtc()
    exit 0
  }
}
exit 4
"#;
    let after = desktop_command(&script.replace("OPEN_CODEX", open)).await?;
    let (pid, _) = parse_instance(&after)?;
    let outcome = if before == after {
        Launch::Resident
    } else {
        Launch::NewProcess
    };
    log::info!("Codex recovery: visible pid={pid} launch={outcome:?}");
    Ok(outcome)
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn invalid_target_cannot_trigger_shutdown() {
        assert!(open_command(Some("not-a-thread")).is_err());
        let id = uuid::Uuid::new_v4().to_string();
        let open = open_command(Some(&id)).unwrap();
        assert_eq!(open, format!("Start-Process 'codex://threads/{id}'"));
        assert!(!open_command(None).unwrap().contains("threads/"));
    }
}
