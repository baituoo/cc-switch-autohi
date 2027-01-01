# CC Switch AutoHi

English | [简体中文](README_ZH.md) | [繁體中文](README_ZH-TW.md) | [日本語](README_JA.md) | [한국어](README_KO.md) | [Türkçe](README_TR.md) | [Русский](README_RU.md) | [Deutsch](README_DE.md) | [Português-BR](README_BR.md) | [Changelog](CHANGELOG.md)

**Unofficial Windows x64 fork of [CC Switch v4.0.67](https://github.com/farion1231/cc-switch/tree/v4.0.67).** AutoHi 4.0.67 · AutoHi.4 adds opt-in Codex automation to the existing account manager. The upstream version remains the internal application version. AutoHi uses its own revision in release tags and package names. It is independently maintained by [baituoo](https://github.com/baituoo) and is unaffiliated with the upstream team and OpenAI.

[中文操作指南](docs/AUTOHI.md) · [Build and packaging](docs/AUTOHI_RELEASE.md) · [Fork releases](https://github.com/baituoo/cc-switch-autohi/releases) · [Upstream manual](https://github.com/farion1231/cc-switch/blob/v4.0.67/README.md)

**Upgrade notice**  Back up the shared data folder before upgrading. Version 4.0.67 uses the same database schema (32) as 4.0.66. Upgrading from 8.3.0 migrates schema 31 to 32. To return to 8.3.0, restore a pre-upgrade backup. Keep Codex and Sessions enabled for desktop recovery.

ChatGPT accounts follow Codex card order. Use **⋯ → Rename account** in Auth Center to set a local nickname. Enabling rotation preselects desktop restart, automatic recovery detection and a “继续” follow-up. Review these settings before saving.

ChatGPT sign-in now opens a private window with a fresh profile by default. Choose a browser under **Settings → General**. AutoHi also remembers confirmed quota interruptions across restarts. When quota returns, it checks each original turn and skips conversations you have already continued. Monitoring now follows long-running tasks beyond 30 minutes. Check Settings → About for 4.0.67 + AutoHi.4.

Both accounts must participate in rotation, and the current account must allow restarting Codex. AutoHi waits for active, sleeping and queued tasks. Once the original thread starts on the requested account, that account stays active.

## Features

| When | What AutoHi can do |
| --- | --- |
| An account enters a fresh five-hour window | Send a configurable message (default `hi`). Temporary messages can run for an inactive account without changing the active account. |
| A desktop schedule is due on another account | Enable **Switch to this account when idle** to make that account the default, restart Codex and send only the scheduled message. |
| The active account runs out of quota | Among eligible accounts with quota in both windows, prefer the most five-hour quota left. Break ties by earliest five-hour reset, remaining weekly quota and circular list order. |
| Check progress | See the current direct account, predicted or selected target, recovery queue and per-thread failure reasons in Auth Center. |
| A switch interrupts your work | Wait for Codex desktop to become idle and request a normal restart. Reopen a selected thread or resume recent quota failures in order. Each confirmed start lets the next thread proceed. The default prompt is `继续`. |
| Several accounts need the same setup | Preview changes and apply timer settings, switching and recovery settings, or both to selected accounts. |

Choose a model and reasoning effort for temporary messages. **Scheduled thread messages and switch recovery both run in Codex Desktop** with the thread’s model, reasoning effort, permissions and approval settings. Enable **Send once** to return to a temporary background `hi` on future resets after the desktop task starts. The scheduler checks reported usage periodically. Sending a message consumes quota and cannot guarantee when a service window starts.

## Install and use

1. Back up `~/.cc-switch`, quit any other CC Switch instance from the tray and stop any separate quota helper. Old automation settings can carry over.
2. If a [release](https://github.com/baituoo/cc-switch-autohi/releases) is available, choose the per-user MSI or extract the portable ZIP and run `cc-switch.exe`. Verify the SHA-256 checksum. Builds are unsigned. Updates are manual.
3. Open **Accounts → ChatGPT accounts** and use the automation button next to an account. Enable each feature separately. For switching, opt in at least two direct accounts and configure recovery on the account you switch **from**.
4. Start with a temporary message. Install Codex Desktop and keep its thread links enabled for thread delivery. Review existing instructions before upgrading as desktop tasks may change files. Turn off **Switch to this account when idle** to wait for a matching login without switching or restarting.

To build from the `autohi` branch on Windows, install the [build prerequisites](docs/AUTOHI_RELEASE.md), then run in PowerShell 7:

```powershell
pnpm install --frozen-lockfile
pnpm typecheck
pwsh -File scripts/package-autohi.ps1
```

Packages and checksums are written to `release/4.0.67-ah4/`. The GitHub tag is `autohi-v4.0.67-ah4`. Use `pnpm dev` for development.

## Data and permissions

The installer and update channel are separate. Installed and portable builds still share the CC Switch data directory, including `codex-hi-timers.json`. Avoid running multiple copies or enabling startup for both editions.

Recovery can send prior conversation context to a different account and run tools that modify your files. Use only accounts and projects you are authorized to access. Check the service terms and your workspace's data policy first. If desktop state is ambiguous, inspect the thread before sending again. Never publish session logs, tokens or account files.

## License and support

Distributed under the [MIT license](LICENSE). See [NOTICE.md](NOTICE.md) for attribution. The `autohi` branch contains this fork. `main` preserves the upstream snapshot. Direct AutoHi feedback to [this fork](SUPPORT.md). Read [SECURITY.md](SECURITY.md) before reporting sensitive issues.
