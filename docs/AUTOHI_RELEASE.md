# CC Switch AutoHi 发布指南

本仓库独立维护 Windows x64 版本。安装包和免安装包均未进行代码签名。构建使用本仓库的配置，关闭上游应用更新，也不需要上游签名密钥或 Cloudflare 凭据。

## 检查代码

向 `autohi` 推送或提交 PR 时，CI 按改动范围自动执行前端、Windows 和 Linux 检查。普通提交和 PR 标签都不会申请 Mac。

要运行完整的 macOS 检查，请打开 [Actions → CI](https://github.com/baituoo/cc-switch-autohi/actions/workflows/ci.yml)，点击 **Run workflow** 并选择 `autohi`。默认使用 macOS 15 Intel，勾选 **Use Apple silicon** 则使用 Apple 芯片。手动运行会检查前端和三个操作系统，其中 macOS 会执行 Clippy、单元测试和集成测试。CI 仍会拦截失败或取消的任务。此操作不会发布安装包。

## 本地打包

准备 Windows x64、PowerShell 7、Visual Studio 的 C++ 桌面开发工具、Windows SDK、WebView2、Node.js、pnpm 和 Rust MSVC 工具链。版本分别参考 [.node-version](../.node-version)、[package.json](../package.json) 的 `packageManager` 和 [rust-toolchain.toml](../rust-toolchain.toml)。请在仓库根目录运行以下命令。

```powershell
pnpm install --frozen-lockfile
pnpm typecheck
pnpm exec vitest run tests/components/CodexHiTimer.test.tsx
pwsh -File scripts/package-autohi.ps1
```

打包脚本通过 Tauri 构建前端、Rust 程序和 MSI，使用默认的 `src-tauri/target/release` 目录。首次打包可能需要下载 WiX 工具。如果已从同一份源码生成当前版本的 EXE 和 MSI，可以运行 `pwsh -File scripts/package-autohi.ps1 -SkipBuild`。该参数会复用已有文件，校验版本、应用标识、MSI 重启策略和必备文件，无法判断源码是否又有改动。

AutoHi 将上游应用版本与分支修订号分开。当前内部应用版本是 `4.0.67`，当前分支修订是 `AutoHi.1`，Release 标签是 `autohi-v4.0.67-ah1`。输出目录为 `release/4.0.67-ah1/`。

| 文件 | 用途 |
| --- | --- |
| `CC-Switch-AutoHi-4.0.67-ah1-windows-x64.msi` | 当前用户安装包 |
| `CC-Switch-AutoHi-4.0.67-ah1-windows-x64-portable.zip` | 解压后运行 `cc-switch.exe`。保留同目录的 `portable.ini`，它不会隔离用户配置 |
| `SHA256SUMS.txt` | 两个文件的 SHA-256 校验值 |

从 4.0.66 + AutoHi.2 升级到 4.0.67 + AutoHi.1 时，MSI 内部版本变为 4.0.67。核对两个 MSI 的 UpgradeCode 一致、ProductCode 不同，且本次文件名使用 `ah1`。同一基础版本后续发布修订时，脚本还会检查同版本覆盖规则。安装后在「设置 → 关于」确认修订号。

在输出目录运行 `Get-FileHash -Algorithm SHA256 ./*.msi, ./*.zip`，与 `SHA256SUMS.txt` 逐项核对。哈希用于核对下载内容，不能替代代码签名。只分发这三个文件，请勿上传整个构建目录、账号配置或日志。

## GitHub Actions

Windows 正式版在选择项目固定的 Rust 工具链后，通过 [rust-cache](https://github.com/Swatinem/rust-cache/tree/6323deb102c322ba6fcbdcafc7e3dddab59af2b6) 缓存 Cargo 下载和 `src-tauri/target` 中的第三方依赖。缓存名为 `autohi-windows-2022-x64-release-v1`，与 CI 的 `backend-v3` 分开。只有 `autohi` 分支的成功构建可以写入。缓存不包含工作区程序、安装包或用户配置。每次仍会检查依赖锁定、编译 AutoHi、打包并重新生成校验值。

第一次构建需要建立缓存。在工作流摘要或 `Rust release cache` 步骤中查看命中情况。显示 `exact hit` 表明精确匹配，`no exact hit` 时仍可能复用部分依赖。更换工具链、更新依赖或 GitHub 淘汰缓存后，可能需要重新编译。若要比较耗时，使用相同提交连续运行两次，等第一次成功完成后再启动第二次，保持创建草稿的选项关闭。比较打包步骤和整个任务的耗时。

[AutoHi Windows x64](../.github/workflows/release.yml) 仅支持手动触发。推送代码或标签不会自行发布。工作流需要存在于 Fork 的默认分支，且仓库已启用 Actions。

1. 在 **Actions → AutoHi Windows x64 → Run workflow** 选定维护分支。首次构建请保留默认设置，完成后在该次运行的 Artifacts 下载压缩包。
2. 如需生成 GitHub Release 草稿，从默认分支运行并勾选 **Create an unpublished GitHub Release draft after building**。该步骤需要仓库允许 `contents: write`，会校验下载的构建产物，以当前提交为目标，使用形如 `autohi-v4.0.67-ah1` 的标签名。已有同名标签时会停止，不覆盖它。其他分支仅生成构建产物。
3. 在 **Releases** 中复核草稿的提交、文件、校验值及非官方说明，补充本次变更与兼容性提示。确认无误后由维护者手动发布。没有创建草稿时，也可以手工创建 Release 并从 Artifacts 解压上传这三个文件。

## 发版前检查

- 保持 `package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` 的版本一致，并同步更新 `src-tauri/Cargo.lock` 中的本地包版本、各语言 README 的版本号和更新记录。
- 合入上游更新后复核独立应用标识、WiX 升级标识、更新渠道和工作流。不要使用上游安装包、下载地址或签名材料作为 AutoHi 发行内容。
- 在隔离的测试环境检查安装、升级、卸载和免安装启动。确认包内含原 MIT 许可证、README 与非官方说明，授权中心不包含开发者的账号资料。
