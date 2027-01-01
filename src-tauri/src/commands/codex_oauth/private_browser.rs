//! Per-login Windows browser profiles. A private flag alone can share a
//! cookie jar with another private window that has not been closed yet.
use super::CodexOAuthState;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoginBrowser {
    Edge,
    Chrome,
    Brave,
    Firefox,
}

#[derive(Default, Serialize)]
pub struct LoginBrowsers {
    available: Vec<LoginBrowser>,
    automatic: Option<LoginBrowser>,
}

#[tauri::command]
pub async fn codex_login_browsers() -> Result<LoginBrowsers, &'static str> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(platform::inventory)
            .await
            .map_err(|_| "unavailable")
    }
    #[cfg(not(windows))]
    Ok(LoginBrowsers::default())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn open_codex_private_login(
    flow_id: String,
    browser: Option<LoginBrowser>,
    state: tauri::State<'_, CodexOAuthState>,
) -> Result<LoginBrowser, &'static str> {
    #[cfg(windows)]
    {
        let launch = tokio::task::spawn_blocking(move || platform::prepare(browser))
            .await
            .map_err(|_| "unavailable")??;
        let url = state
            .0
            .pending_browser_url(&flow_id)
            .await
            .ok_or("expired")?;
        platform::open(launch, &url).await
    }
    #[cfg(not(windows))]
    {
        let _ = (flow_id, browser, state);
        Err("unavailable")
    }
}

#[cfg(windows)]
mod platform {
    use super::{LoginBrowser, LoginBrowsers};
    use std::{
        ffi::OsString,
        fs,
        os::windows::fs::MetadataExt,
        path::{Component, Path, PathBuf, Prefix},
        process::Stdio,
        time::Duration,
    };
    use tempfile::TempDir;
    use tokio::process::Command;
    use winreg::{
        enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        RegKey,
    };

    const ORDER: [LoginBrowser; 4] = [
        LoginBrowser::Edge,
        LoginBrowser::Chrome,
        LoginBrowser::Brave,
        LoginBrowser::Firefox,
    ];

    impl LoginBrowser {
        fn program(self) -> (&'static str, &'static str) {
            match self {
                Self::Edge => ("msedge.exe", r"Microsoft\Edge\Application"),
                Self::Chrome => ("chrome.exe", r"Google\Chrome\Application"),
                Self::Brave => ("brave.exe", r"BraveSoftware\Brave-Browser\Application"),
                Self::Firefox => ("firefox.exe", "Mozilla Firefox"),
            }
        }

        // Never follow a shell association command, use PATH, or accept a
        // path from JavaScript. A custom install must have an App Paths entry.
        fn executable(self) -> Option<PathBuf> {
            let (exe, folder) = self.program();
            let registered = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
                .into_iter()
                .filter_map(|hive| {
                    let key = RegKey::predef(hive)
                        .open_subkey(format!(
                            r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}"
                        ))
                        .ok()?;
                    let location: String = key.get_value("").ok()?;
                    Some(PathBuf::from(location.trim().trim_matches('"')))
                });
            let installed = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|base| PathBuf::from(base).join(folder).join(exe));
            registered
                .chain(installed)
                .find(|p| valid_program(p, exe) && p.is_file())
        }

        // A managed profile directory can override the per-launch directory.
        // Respect the policy and let the user choose another login method.
        fn blocked(self) -> bool {
            let (key, flag) = match self {
                Self::Edge => (r"Microsoft\Edge", "InPrivateModeAvailability"),
                Self::Chrome => (r"Google\Chrome", "IncognitoModeAvailability"),
                Self::Brave => (r"BraveSoftware\Brave", "IncognitoModeAvailability"),
                Self::Firefox => (r"Mozilla\Firefox", "DisablePrivateBrowsing"),
            };
            [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
                .into_iter()
                .any(|hive| {
                    let Ok(policy) =
                        RegKey::predef(hive).open_subkey(format!(r"Software\Policies\{key}"))
                    else {
                        return false;
                    };
                    matches!(policy.get_value::<u32, _>(flag), Ok(1))
                        || policy.get_raw_value("UserDataDir").is_ok()
                })
        }
    }

    fn valid_program(path: &Path, exe: &str) -> bool {
        path.is_absolute()
            && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(exe))
    }

    fn from_prog_id(prog_id: &str) -> Option<LoginBrowser> {
        let id = prog_id.to_ascii_lowercase();
        if id == "msedgehtm" {
            Some(LoginBrowser::Edge)
        } else if id.starts_with("chromehtml") {
            Some(LoginBrowser::Chrome)
        } else if id.starts_with("bravehtml") {
            Some(LoginBrowser::Brave)
        } else if id.starts_with("firefoxurl") || id.starts_with("firefoxhtml") {
            Some(LoginBrowser::Firefox)
        } else {
            None
        }
    }

    fn system_choice() -> Option<LoginBrowser> {
        let id: String = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(
                r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
            )
            .ok()?
            .get_value("ProgId")
            .ok()?;
        from_prog_id(&id)
    }

    fn choose(
        requested: Option<LoginBrowser>,
        default: Option<LoginBrowser>,
        available: &[LoginBrowser],
    ) -> Option<LoginBrowser> {
        // An explicit choice must never silently fall back to another browser.
        match requested {
            Some(browser) => available.contains(&browser).then_some(browser),
            None => default
                .filter(|b| available.contains(b))
                .or_else(|| available.first().copied()),
        }
    }

    pub(super) fn inventory() -> LoginBrowsers {
        let available: Vec<_> = ORDER
            .into_iter()
            .filter(|browser| !browser.blocked() && browser.executable().is_some())
            .collect();
        LoginBrowsers {
            automatic: choose(None, system_choice(), &available),
            available,
        }
    }

    const OWNER: &str = ".autohi-login-pid";
    const PREFIX: &str = "login-";

    fn plain_dir(path: &Path) -> bool {
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        fs::symlink_metadata(path)
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    }

    // Only a missing process authorizes recovery of a profile orphaned
    // when CC Switch quit first. A denied query or a reused PID means skip.
    fn gone(pid: u32) -> bool {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER},
            System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        };
        if pid == 0 {
            return false;
        }
        // SAFETY: no process mutation. Each successful handle is closed once.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                GetLastError() == ERROR_INVALID_PARAMETER
            } else {
                CloseHandle(process);
                false
            }
        }
    }

    fn clean_orphans(root: &Path) {
        if !plain_dir(root) {
            return;
        }
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let Some(suffix) = name.to_str().and_then(|n| n.strip_prefix(PREFIX)) else {
                continue;
            };
            if suffix.len() != 16
                || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                || !plain_dir(&path)
            {
                continue;
            }
            let marker = path.join(OWNER);
            if !fs::symlink_metadata(&marker).is_ok_and(|m| m.is_file() && m.len() <= 10) {
                continue;
            }
            let pid = fs::read_to_string(marker)
                .ok()
                .and_then(|s| s.parse::<u32>().ok());
            if pid.is_some_and(gone) {
                cleanup(&path);
            }
        }
    }

    fn cleanup(dir: &Path) {
        // Keep the owner marker until the browser files have been removed,
        // so a late lock can be retried on the next private sign-in.
        if !plain_dir(dir) {
            return;
        }
        let data = dir.join("profile");
        if plain_dir(&data) && fs::remove_dir_all(&data).is_err() {
            return;
        }
        let _ = fs::remove_file(dir.join(OWNER));
        let _ = fs::remove_dir(dir);
    }

    fn fresh_profile(root: &Path) -> std::io::Result<TempDir> {
        fs::create_dir_all(root)?;
        if !plain_dir(root) {
            return Err(std::io::Error::other("invalid profile root"));
        }
        clean_orphans(root);
        let dir = tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(16)
            .tempdir_in(root)?;
        fs::create_dir(dir.path().join("profile"))?;
        Ok(dir)
    }

    pub(super) struct Launch {
        browser: LoginBrowser,
        exe: PathBuf,
        dir: TempDir,
    }

    pub(super) fn prepare(requested: Option<LoginBrowser>) -> Result<Launch, &'static str> {
        if requested.is_some_and(LoginBrowser::blocked) {
            return Err("blocked");
        }
        let available = inventory();
        let browser =
            choose(requested, available.automatic, &available.available).ok_or("unavailable")?;
        let exe = browser.executable().ok_or("unavailable")?;
        let root = std::env::temp_dir().join("cc-switch-autohi-login");
        let dir = fresh_profile(&root).map_err(|_| "profile")?;
        Ok(Launch { browser, exe, dir })
    }

    fn arguments(browser: LoginBrowser, profile: &Path, url: &str) -> Vec<OsString> {
        if browser == LoginBrowser::Firefox {
            return vec![
                // Keep the Windows launcher alive until the browser using this
                // profile exits. Otherwise cleanup can race the child process.
                "-wait-for-browser".into(),
                "-no-remote".into(),
                "-new-instance".into(),
                "-profile".into(),
                profile.as_os_str().to_owned(),
                "-private-window".into(),
                url.into(),
            ];
        }
        let mut data_dir = OsString::from("--user-data-dir=");
        data_dir.push(profile);
        vec![
            data_dir,
            if browser == LoginBrowser::Edge {
                "--inprivate"
            } else {
                "--incognito"
            }
            .into(),
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
            "--disable-background-mode".into(),
            "--disable-sync".into(),
            "--new-window".into(),
            url.into(),
        ]
    }

    pub(super) async fn open(launch: Launch, url: &str) -> Result<LoginBrowser, &'static str> {
        let Launch { browser, exe, dir } = launch;
        launch_window(browser, Command::new(exe), dir, url).await
    }

    async fn launch_window(
        browser: LoginBrowser,
        mut command: Command,
        dir: TempDir,
        url: &str,
    ) -> Result<LoginBrowser, &'static str> {
        let mut child = command
            .args(arguments(browser, &dir.path().join("profile"), url))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "launch")?;
        let path = dir.keep();
        if let Some(pid) = child.id() {
            let _ = fs::write(path.join(OWNER), pid.to_string());
        }
        // GUI browsers own this fresh profile until their process exits.
        // Completing/cancelling a login must never close a user window.
        let early = tokio::time::timeout(Duration::from_millis(650), child.wait()).await;
        let failed = early.is_ok();
        tokio::spawn(async move {
            if matches!(early, Ok(Ok(_))) || child.wait().await.is_ok() {
                let _ = tokio::task::spawn_blocking(move || cleanup(&path)).await;
            }
        });
        if failed {
            Err("launch")
        } else {
            Ok(browser)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use LoginBrowser::*;

        #[test]
        fn automatic_prefers_supported_default_but_explicit_selection_never_falls_back() {
            assert_eq!(choose(None, Some(Chrome), &[Edge, Chrome]), Some(Chrome));
            assert_eq!(choose(None, None, &[Edge, Chrome]), Some(Edge));
            assert_eq!(choose(None, Some(Brave), &[Firefox]), Some(Firefox));
            assert_eq!(
                choose(Some(Chrome), Some(Edge), &[Edge, Chrome]),
                Some(Chrome)
            );
            assert_eq!(choose(Some(Firefox), Some(Edge), &[Edge]), None);
            assert_eq!(choose(None, Some(Chrome), &[]), None);
            for (id, expected) in [
                ("MSEdgeHTM", Edge),
                ("ChromeHTML.QT", Chrome),
                ("BraveHTML", Brave),
                ("FirefoxURL-abc", Firefox),
            ] {
                assert_eq!(from_prog_id(id), Some(expected));
                assert_eq!(
                    serde_json::from_value::<LoginBrowser>(serde_json::to_value(expected).unwrap())
                        .unwrap(),
                    expected
                );
            }
            assert_eq!(from_prog_id("unrelated"), None);
        }

        #[test]
        fn only_known_browser_names_and_local_executables_are_accepted() {
            for name in [
                r"C:\test.exe",
                "chrome.exe",
                "chrome --extra",
                "EDGE",
                "auto",
                "",
            ] {
                assert!(serde_json::from_value::<LoginBrowser>(serde_json::json!(name)).is_err());
            }
            assert!(valid_program(
                Path::new(r"D:\Apps with spaces\谷歌\CHROME.EXE"),
                "chrome.exe"
            ));
            for name in [
                r"\\host\apps\chrome.exe",
                r"chrome.exe",
                r"X:\other.exe",
                r"\\?\C:\chrome.exe",
                r"C:\chrome.exe --redirect",
            ] {
                assert!(!valid_program(Path::new(name), "chrome.exe"));
            }
        }

        #[test]
        fn every_launch_has_private_mode_and_a_distinct_empty_profile() {
            let root = tempfile::tempdir().unwrap();
            let parent = root.path().join("私密 browser");
            const URL: &str =
                "https://auth.openai.com/oauth/authorize?state=test&response_type=code";
            for browser in ORDER {
                let first = fresh_profile(&parent).unwrap();
                let second = fresh_profile(&parent).unwrap();
                let a = first.path().join("profile");
                let b = second.path().join("profile");
                fs::write(a.join("marker"), "A").unwrap();
                assert_ne!(a, b);
                assert!(fs::read_dir(&b).unwrap().next().is_none());
                let args = arguments(browser, &b, URL);
                assert_eq!(args.last().unwrap(), URL);
                assert_eq!(args.iter().filter(|s| *s == URL).count(), 1);
                let has = |v: &str| args.iter().any(|s| s == v);
                if browser == Firefox {
                    assert!(
                        has("-wait-for-browser")
                            && has("-no-remote")
                            && has("-new-instance")
                            && has("-private-window")
                    );
                    assert!(args
                        .windows(2)
                        .any(|pair| pair[0] == "-profile" && pair[1] == b));
                } else {
                    assert!(has(if browser == Edge {
                        "--inprivate"
                    } else {
                        "--incognito"
                    }));
                    assert!(has(&format!("--user-data-dir={}", b.display())));
                }
            }
        }

        #[test]
        fn orphan_cleanup_never_removes_current_or_unowned_directories() {
            let root = tempfile::tempdir().unwrap();
            let active = fresh_profile(root.path()).unwrap();
            let unowned = fresh_profile(root.path()).unwrap();
            let stale = fresh_profile(root.path()).unwrap().keep();
            let other = root.path().join("other");
            fs::create_dir(&other).unwrap();
            for path in [active.path(), unowned.path(), &stale, &other] {
                assert!(path.starts_with(root.path()));
            }
            fs::write(active.path().join(OWNER), std::process::id().to_string()).unwrap();
            fs::write(stale.join(OWNER), "4294967295").unwrap();
            fs::write(other.join(OWNER), "4294967295").unwrap();
            fs::write(stale.join("profile").join("test"), "demo").unwrap();
            clean_orphans(root.path());
            assert!(active.path().is_dir() && unowned.path().is_dir() && other.is_dir());
            assert!(!stale.exists());
        }

        #[tokio::test]
        async fn failed_spawn_leaves_no_profile_and_never_launches_a_fallback() {
            let root = tempfile::tempdir().unwrap();
            let dir = fresh_profile(root.path()).unwrap();
            let path = dir.path().to_owned();
            let missing = root.path().join("nonexistent.exe");
            assert_eq!(
                launch_window(Edge, Command::new(missing), dir, "about:blank").await,
                Err("launch")
            );
            assert!(!path.exists());
        }

        #[tokio::test]
        #[ignore = "requires local Chromium browsers; opens two isolated, headless loopback pages per browser"]
        async fn installed_browsers_do_not_share_cookies_or_local_storage() {
            use axum::{response::Html, routing::get, Router};
            use std::sync::Arc;
            use tokio::sync::{mpsc, Notify};

            let browsers = inventory();
            println!(
                "available {:?}, automatic {:?}",
                browsers.available, browsers.automatic
            );
            let mut checked = 0;
            for browser in browsers.available.into_iter().filter(|b| *b != Firefox) {
                let (send, mut seen) = mpsc::channel(8);
                let release = Arc::new(Notify::new());
                let gate = release.clone();
                // Each page sets a test cookie and localStorage entry on the same
                // origin. Its blocking image keeps the window alive until both
                // report whether it started empty and can read its own values.
                let app = Router::new()
                    .route("/", get(|| async {
                        Html(r#"<!doctype html><script>
                          const id = location.search.slice(1);
                          const empty = !document.cookie && !localStorage.getItem('test');
                          document.cookie = 'slot='+id+'; path=/; SameSite=Lax';
                          localStorage.setItem('test', id);
                          const own = document.cookie === 'slot='+id && localStorage.getItem('test') === id;
                          document.write('<img src="/hold/'+(empty && own ? id : 'failed')+'">');
                        </script>"#)
                    }))
                    .route("/hold/:id", get(move |axum::extract::Path(id): axum::extract::Path<String>| {
                        let (send, gate) = (send.clone(),gate.clone());
                        async move {
                            let wait = gate.notified();
                            let _ = send.send(id).await;
                            let _ = tokio::time::timeout(Duration::from_secs(30),wait).await;
                            ""
                        }
                    }));
                let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = socket.local_addr().unwrap();
                let server = tokio::spawn(async move {
                    let _ = axum::serve(socket, app).await;
                });
                let parent = tempfile::tempdir().unwrap();
                let mut profiles = Vec::new();
                for slot in ["first", "second"] {
                    let mut cmd = Command::new(browser.executable().unwrap());
                    cmd.args([
                        "--headless=new",
                        "--disable-gpu",
                        "--disable-background-networking",
                        "--dump-dom",
                    ]);
                    let dir = fresh_profile(parent.path()).unwrap();
                    profiles.push(dir.path().to_owned());
                    let url = format!("http://{address}/?{slot}");
                    assert_eq!(launch_window(browser, cmd, dir, &url).await, Ok(browser));
                    let result = tokio::time::timeout(Duration::from_secs(12), seen.recv())
                        .await
                        .unwrap();
                    assert_eq!(result.as_deref(), Some(slot), "{browser:?}");
                    assert!(profiles.iter().all(|p| p.join(OWNER).exists()));
                }
                release.notify_waiters();
                tokio::time::timeout(Duration::from_secs(20), async {
                    while profiles.iter().any(|p| p.exists()) {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                    }
                })
                .await
                .expect("browser profiles were not cleaned after exit");
                server.abort();
                println!("{browser:?} passed, both profiles removed");
                checked += 1;
            }
            assert!(checked > 0);
        }
    }
}
