# Steam Login Booster

Windows PowerShell 工具，用于解决 Steam 启动、登录缓慢的问题。当前版本：`v1.1.0`。

Steam 启动链路上有三个串行的卡顿点：

1. `GetCMListForConnect` 请求 `api.steampowered.com` 超时；
2. 随机使用 UDP 或 WebSocket 连接 CM，选到不通的 UDP 27017 时每次等 30 秒；
3. 多账号且 `AlwaysShowUserChooser=1` 时停在账号选择窗口，等待手动点击。

脚本不修改 Steam 程序文件、存档、缓存或账号数据；账号选择器属于用户偏好，需要按文档手动关闭。

## 模式

| 模式 | 入口 | 动作 | 适用场景 |
| --- | --- | --- | --- |
| 固定 IP + WebSocket | `SteamLoginBooster.ps1` / `run.bat` | hosts 固定可用边缘 IP；快捷方式、启动项追加 `-websocket` | `api.steampowered.com` 稳定可访问 |
| Fast-Fail + WebSocket | `SteamLoginBooster.ps1 -FastFail` / `run-failfast.bat` | hosts 将 API 指向 `127.0.0.1`；快捷方式、启动项追加 `-websocket` | API 不稳定或被阻断、没有代理 |
| 代理启动 + WebSocket | `Start-Steam-WithProxy.ps1` / `run-proxy.bat` | 临时开启 IE/WinINet 系统代理；启动 Steam 时追加 `-websocket` | API 被阻断且本机有 HTTP 代理 |

## 实测

以下为本机 2026-12-21 实测，代理数据来自 2026-12-07；不同地区、运营商和时段的结果会不同。

| 场景 | 启动耗时 | 说明 |
| --- | --- | --- |
| 优化失效时 | 73.70 秒 | 连续选到 UDP，多次 30 秒超时 |
| 固定 IP + `-websocket` | 4.82 秒 | API 正常；API 阻断窗口内为 86.82 秒 |
| 代理启动 | 10.37 秒 | 旧版实测 |
| Fast-Fail + `-websocket`，关闭账号选择器 | **3.37 秒** | 连续两次实测，自动登录成功 |

## 环境要求

- Windows 10 / 11，Windows PowerShell 5.1，IPv4。
- 固定 IP / Fast-Fail 模式需要管理员权限写 hosts（脚本自动请求 UAC）。
- 代理启动模式需要本地 HTTP CONNECT 代理，不支持 SOCKS5 或账号密码认证。
- 仅支持 Windows；非 Windows 系统不适用。

## 使用方法

```powershell
# 查看状态、日志统计和当前配置
.\SteamLoginBooster.ps1 -Diagnose

# 仅预览，不修改系统
.\SteamLoginBooster.ps1 -DryRun

# 固定 IP + WebSocket，写入后重启 Steam 验证
.\SteamLoginBooster.ps1 -RestartSteam

# Fast-Fail + WebSocket
.\SteamLoginBooster.ps1 -FastFail -RestartSteam

# 还原 hosts 和启动参数
.\SteamLoginBooster.ps1 -Restore -Force

# 代理启动（默认探测常见本地端口，也可手动指定）
.\Start-Steam-WithProxy.ps1
.\Start-Steam-WithProxy.ps1 -Proxy 127.0.0.1:10808
.\Start-Steam-WithProxy.ps1 -RestoreProxy
```

也可以双击 `run.bat`、`run-failfast.bat`、`run-proxy.bat`。

### 模式选择

1. API 稳定可用：用固定 IP + WebSocket。
2. API 时通时断、整体阻断或无代理：用 Fast-Fail + WebSocket，部分在线功能可能受限。
3. 本机有可用 HTTP 代理：用代理启动模式。
4. 多账号且每次停在“谁要玩游戏？”：关闭账号选择器（见下文）。

### 关闭账号选择器

- **Steam 界面**：设置 → 账户 → 取消勾选“每次启动 Steam 时询问要使用哪个账户”（英文：Settings → Account → “Ask which account to use every time Steam starts”）。
- **手动修改**：完全退出 Steam 后备份 `Steam\config\config.vdf`，只把 `"AlwaysShowUserChooser"` 的值从 `"1"` 改为 `"0"`，保留其余内容和编码。

自动登录依赖 `loginusers.vdf` 中对应账号的 `AutoLogin=1` 和有效缓存凭据。`config.vdf` 包含会话令牌，请勿外传。

## 参数

### SteamLoginBooster.ps1

| 参数 | 说明 |
| --- | --- |
| `-Diagnose` | 查看启动耗时、CM/UDP/WebSocket 统计、启动参数、hosts 和账号选择器状态 |
| `-DryRun` | 仅测速并预览改动，不修改系统 |
| `-RestartSteam` | 应用后重启 Steam 并记录启动耗时 |
| `-Restore` | 移除 hosts 标记区块并还原快捷方式/启动参数 |
| `-FastFail` | 将 API 指向 `127.0.0.1`，快速失败后使用缓存 CM 列表 |
| `-NoWebSocket` | 不修改快捷方式/启动项，重启 Steam 时也不加 `-websocket` |
| `-Ip <ip1,ip2>` | 手动追加候选 IP |
| `-SteamPath <path>` | 手动指定 Steam 安装目录 |
| `-HostsPath <path>` | 指定 hosts 文件路径（测试用） |
| `-Top <n>` | 保留前 N 个可用 IP，默认 `3` |
| `-TimeoutMs <ms>` | 单个 IP 探测超时，默认 `4000` |
| `-Force` | 跳过交互确认 |
| `-NoElevate` | 不自动弹出 UAC，需要管理员权限时直接报错 |

### Start-Steam-WithProxy.ps1

| 参数 | 说明 |
| --- | --- |
| `-Proxy <host:port>` | 手动指定本地 HTTP 代理 |
| `-NoWebSocket` | 启动 Steam 时不追加 `-websocket` |
| `-KeepProxy` | 启动完成后保留系统代理设置 |
| `-RestoreProxy` | 只还原上次保存的系统代理设置 |
| `-TimeoutSec <seconds>` | 等待 Steam 启动完成的最长时间，默认 `180` |
| `-SteamPath <path>` | 手动指定 Steam 安装目录 |
| `-Force` | 跳过交互确认 |

## 改动与还原

| 项目 | 修改内容 | 备份 / 还原 |
| --- | --- | --- |
| hosts | 追加独立标记区块，重复运行不重复写入 | `%ProgramData%\SteamLoginBooster\backups\hosts-*.bak`；`-Restore` 只删除本工具的区块 |
| 快捷方式 / 启动项 | 给 Steam 快捷方式及 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Steam` 追加 `-websocket` | `%LOCALAPPDATA%\SteamLoginBooster\shortcuts-snapshot.json`、`shortcut-backups\`；`-Restore` 还原 |
| 系统代理 | 临时修改 IE/WinINet 的 `ProxyEnable`、`ProxyServer`、`AutoConfigURL` | `%LOCALAPPDATA%\SteamLoginBooster\proxy-backups\`、`proxy-snapshot.json`；启动后自动还原或 `-RestoreProxy` |
| 账号选择器（手动） | `config.vdf` 中 `AlwaysShowUserChooser` 由 `1` 改为 `0` | 在 Steam 设置中重新勾选，或退出 Steam 后改回 `1`；本机备份位于 `%LOCALAPPDATA%\SteamLoginBooster\steam-config-backups\` |

脚本不会删除文件，也不会修改 Steam 安装目录中的程序文件、`userdata`、`steamapps`、存档或缓存。新建或重建 Steam 快捷方式后，需要重新运行脚本补充 `-websocket`。

## 验证

```powershell
.\SteamLoginBooster.ps1 -Diagnose
```

检查输出中的“Steam 快捷方式/启动项: N/N 已包含 -websocket”、hosts 模式和账号选择器状态。也可以查看：

- `Steam\logs\console_log.txt`：`System startup time: x.xx seconds`
- `Steam\logs\connection_log.txt`：`Defaulting back to WebSocket because -websocket`、`RecvMsgClientLogOnResponse() ... 'OK'`
- `Steam\logs\steamui_login.txt`：`Starting auto-login early`

关闭账号选择器后，正常启动通常在 3~6 秒完成。

## 常见问题

**所有候选 IP 都失败，或固定 IP 在晚高峰仍等 80 秒以上？**

当前网络对 Steam API 整体阻断，固定 IP 无法解决。改用 `Start-Steam-WithProxy.ps1`，或使用 `SteamLoginBooster.ps1 -FastFail -RestartSteam`。

**启动仍偶尔很慢或随机变慢？**

检查启动入口是否缺少 `-websocket`，运行 `-Diagnose` 确认就绪数量；新建快捷方式后重新运行脚本。

**Fast-Fail 后连不上 Steam？**

可能是缓存的 WebSocket CM 列表为空或失效：先运行 `SteamLoginBooster.ps1 -Restore -Force`，用正常网络或代理启动一次 Steam 刷新列表，再重新应用 Fast-Fail。

**仍停在账号选择窗口？**

这是 `AlwaysShowUserChooser=1` 导致的，与网络无关。按“关闭账号选择器”处理。

**需要每次开机运行吗？**

固定 IP 和 Fast-Fail 模式不需要，hosts 与启动参数会持久生效；仅在 IP 失效、切换模式或快捷方式重建后重跑。代理启动模式按需运行。

**会影响商店、下载等功能吗？**

固定 IP 只改变 `api.steampowered.com` 的解析，不改变账号地区；Fast-Fail 会拦截该域名，部分在线功能可能受限；代理模式在启动后还原系统代理。

**为什么设置 WinHTTP 代理无效？**

Steam 的 CM 请求不跟随 WinHTTP 代理，但会跟随 IE/WinINet 系统代理，因此脚本使用后者。

**如何完全还原所有改动？**

```powershell
.\SteamLoginBooster.ps1 -Restore -Force
.\Start-Steam-WithProxy.ps1 -RestoreProxy
```

账号选择器在 Steam 设置中重新启用，或退出 Steam 后把 `AlwaysShowUserChooser` 改回 `1`。

## 安全说明

- 本工具不包含 Steam 客户端补丁、注入、破解或“入库”功能，与 Valve / Steam 官方无关。
- 首次使用建议先运行 `-DryRun` 查看将写入的内容。
- 企业管控电脑可能禁止修改 hosts 或快捷方式；需要时请以管理员身份运行。
- 因网络环境差异，本工具不保证对所有网络都有效。

## 日志与测试

- 固定 IP / Fast-Fail 日志：`%LOCALAPPDATA%\SteamLoginBooster\logs\SteamLoginBooster-YYYYMMDD.log`
- 代理启动日志：`%LOCALAPPDATA%\SteamLoginBooster\logs\SteamProxyLauncher-YYYYMMDD.log`
- 不修改系统 hosts 的测试方式：

```powershell
Copy-Item C:\Windows\System32\drivers\etc\hosts .\hosts-test
.\SteamLoginBooster.ps1 -HostsPath .\hosts-test -DryRun
.\SteamLoginBooster.ps1 -HostsPath .\hosts-test -Force
.\SteamLoginBooster.ps1 -HostsPath .\hosts-test -Restore -Force
```

脚本以 UTF-8 BOM 保存，兼容 Windows PowerShell 5.1。项目使用 MIT License，详见 [LICENSE](LICENSE)。
