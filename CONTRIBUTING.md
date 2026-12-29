# Contributing to CC Switch AutoHi

Target the `autohi` branch of [baituoo/cc-switch-autohi](https://github.com/baituoo/cc-switch-autohi). Keep automation opt-in and document behavior changes in [the user guide](docs/AUTOHI.md). For changes to upstream CC Switch, follow [the upstream contribution guide](https://github.com/farion1231/cc-switch/blob/v4.0.65/CONTRIBUTING.md).

Use [the Windows build guide](docs/AUTOHI_RELEASE.md) for prerequisites. Run checks relevant to your change and describe what you tested. Use synthetic accounts and sessions. Exclude credentials, recordings, logs, local app data and build artifacts.

```powershell
pnpm install --frozen-lockfile
pnpm typecheck
pnpm exec vitest run tests/components/CodexHiTimer.test.tsx tests/components/AutoHiUpdates.test.tsx tests/config/autoHiRelease.test.ts tests/config/readmeParity.test.ts
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib
```

## 参与贡献

请向本仓库的 `autohi` 分支提交改动，说明目的、影响和验证结果。自动化功能应由用户主动开启。行为变化请同步更新[操作指南](docs/AUTOHI.md)。开发环境见[打包指南](docs/AUTOHI_RELEASE.md)。只使用模拟账号与会话测试，提交前排除令牌、日志、个人数据和构建产物。贡献遵循仓库的 [MIT 许可证](LICENSE)。
