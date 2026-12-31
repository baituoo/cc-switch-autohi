# CC Switch AutoHi

[English](README.md) | 简体中文 | [繁體中文](README_ZH-TW.md) | [日本語](README_JA.md) | [한국어](README_KO.md) | [Türkçe](README_TR.md) | [Русский](README_RU.md) | [Deutsch](README_DE.md) | [Português-BR](README_BR.md) | [更新记录](CHANGELOG.md)

**基于 [CC Switch v4.0.66](https://github.com/farion1231/cc-switch/tree/v4.0.66) 的 Windows x64 非官方分支。** AutoHi 4.0.66 · AutoHi.2 由 [baituoo](https://github.com/baituoo) 独立维护，在原有授权中心增加 Codex 账号自动化功能。上游版本用于程序内部兼容，AutoHi 修订号用于发布标签和安装包。与 CC Switch 原团队及 OpenAI 无隶属关系。

[中文操作指南](docs/AUTOHI.md) · [编译和打包](docs/AUTOHI_RELEASE.md) · [本分支发布页](https://github.com/baituoo/cc-switch-autohi/releases) · [原版使用说明](https://github.com/farion1231/cc-switch/blob/v4.0.66/README_ZH.md)

**升级提醒**　升级前请备份共享数据目录。4.0.66 和 4.0.65 都使用数据库版本 32。从 8.3.0 升级时数据库将从版本 31 升至 32，回退到 8.3.0 需要升级前的备份。如需重启续发，请保留 Codex 和「会话」功能。

AutoHi.2 修复了额度耗尽后已重启却漏发「继续」的问题。程序结合桌面接口和本地记录查找中断会话，复查时可以找回首次漏掉的任务。安装后可在「设置 → 关于」确认版本为 4.0.66 + AutoHi.2。

4.0.66 会在切号面板、定时设置和批量选择中显示同邮箱的工作区名称。多开 Codex 时，切号后只尝试重启默认桌面实例，跳过使用独立 `--user-data-dir` 的实例。详情见[本版变化](docs/AUTOHI.md#4066-的变化)。

## 功能

| 场景 | 启用后会做什么 |
| --- | --- |
| 账号的五小时额度刷新 | 各账号独立检查，符合条件时发送自定义消息，默认 `hi`。选择临时消息时，后台账号也可发送，当前账号保持不变。 |
| 当前账号额度耗尽 | 在两个窗口都有额度的备选账号中，优先选五小时余量最多的。余量相同先用更早刷新的，再比较周余量和列表顺序。 |
| 查看切号和恢复进度 | 在授权中心查看当前直连账号、预计或已选的目标、恢复队列和逐条失败原因。 |
| 切号后需要接着工作 | 等待桌面任务空闲后尝试正常重启 Codex。可指定一个会话，也可自动识别近期因额度中断的多个会话。确认一个任务启动后即续发下一个，默认内容为「继续」。 |
| 多个账号需要相同设置 | 多选账号并预览覆盖范围。可只应用定时发送、只应用切号与恢复，或同时应用两者。 |

临时消息可选择模型和思考强度。**定时发送到指定会话和切号后续发均由 Codex 桌面端执行**，沿用原会话的模型、思考强度和权限。定时发送可开启「仅发送一次」，确认任务启动后，下一轮自动恢复为后台临时消息 `hi`。软件定期检查服务端返回的额度。消息会消耗用量，额度窗口的起算时间由服务端决定。

## 安装与使用

1. 备份 `~/.cc-switch`，从托盘退出其他版本的 CC Switch，停用旧额度助手。已有的自动化设置可能会沿用。
2. 在[本分支发布页](https://github.com/baituoo/cc-switch-autohi/releases)查看可用版本。若已有安装包，核对 SHA-256 后，选择当前用户 MSI 或解压免安装 ZIP 并运行 `cc-switch.exe`。安装包未签名，更新需手动下载。
3. 前往 **授权中心 → ChatGPT 账号**，点击账号旁的自动化按钮。各项功能分别开启。自动切号至少需要两个直连账号参与，重启和恢复规则配置在**被切出的账号**上。
4. 建议先用临时消息测试。指定会话需要安装 Codex 桌面端并保持会话链接可用。升级前请复核原有的定时指令，桌面端执行时可能修改文件。定时发送只在登录账号匹配时执行，不为发送消息切号或重启。

如尚无发布包，可在 Windows 上下载 `autohi` 分支源码，按[打包指南](docs/AUTOHI_RELEASE.md)安装依赖，在 PowerShell 7 中运行以下命令。

```powershell
pnpm install --frozen-lockfile
pnpm typecheck
pwsh -File scripts/package-autohi.ps1
```

产物位于 `release/4.0.66-ah2/`，GitHub 标签为 `autohi-v4.0.66-ah2`，开发调试可运行 `pnpm dev`。

## 数据与权限

安装标识、快捷方式和更新入口已分开。安装版、免安装版与原版仍共用 CC Switch 数据目录，自动化设置保存在 `codex-hi-timers.json`。请避免同时运行或同时开启多个版本的自启动。

跨账号恢复可能让新账号接收原会话上下文，也可能调用工具修改项目文件。请只使用有权访问的账号和项目，核对数据边界、服务条款和桌面权限。状态不明时先查看原会话，避免重复发送。请勿公开账号文件、令牌或会话日志。

## 许可与反馈

项目采用 [MIT 许可证](LICENSE)，详见[非官方声明与致谢](NOTICE.md)。本分支在 `autohi` 上维护，`main` 保留上游快照。AutoHi 相关问题请按[反馈说明](SUPPORT.md)联系本分支，涉及安全问题请先查看[安全说明](SECURITY.md)。
