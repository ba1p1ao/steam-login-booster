# legacy —— 旧版 PowerShell 脚本（v1.1.0）

这里的脚本是最早的 PowerShell 实现，已归档，仅作为备用。新版本（Rust + Tauri 桌面应用）位于仓库根目录，覆盖了固定 IP / Fast-Fail / 快捷方式修复 / 诊断 / 恢复默认等功能，且与这里的 hosts 标记区块、`shortcuts-snapshot.json` 快照格式兼容。

| 文件 | 说明 |
| --- | --- |
| `SteamLoginBooster.ps1` | 主脚本：固定 IP、`-FastFail`、`-Restore`、`-DryRun`、`-Diagnose`、`-RestartSteam` 等 |
| `Start-Steam-WithProxy.ps1` | 临时开启 IE/WinINet 系统代理后启动 Steam（代理方案，Rust 版暂未包含） |
| `run.bat` / `run-failfast.bat` / `run-proxy.bat` | 双击入口 |

用法示例（需要时可右键“以管理员身份运行”或让脚本自行请求 UAC）：

```bat
run.bat
run-failfast.bat
```

完整参数与原说明见 `SteamLoginBooster.ps1` 顶部注释块。
