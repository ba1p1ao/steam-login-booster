# Steam Login Booster

一个 Windows PowerShell 工具集，用来解决 Steam 启动/登录时卡住几十秒到几分钟的问题。

Steam 启动链路里实际有 **三个串行的卡顿点**：

1. `GetCMListForConnect` 请求 `api.steampowered.com` 超时（DNS 污染 / 链路阻断）；
2. Steam 每次启动随机选择 UDP 或 WebSocket 连接 CM；选到 UDP 时如果本机 UDP 27017 不通，每个地址要等 30 秒超时重试；
3. 多账号时 `AlwaysShowUserChooser=1` 会让 Steam 停在“谁要玩游戏？”窗口等待手动点账号，等待多久启动耗时就算多久。

本工具通过 hosts（固定 IP 或 Fast-Fail）、给 Steam 快捷方式/开机启动项追加 `-websocket`、以及可选的临时系统代理解决前两个问题；第三个问题属于 Steam 账户偏好，不在脚本里静默修改，关闭方法见下文。

A small Windows PowerShell toolkit for the Steam login delay caused by
`GetCMListForConnect` timeouts, UDP CM 30-second timeouts, and the account
chooser wait. The scripts only touch Windows hosts, Steam shortcuts / the
current-user Run entry, and (temporarily) IE/WinINet proxy settings. They do
**not** modify Steam program files, saves, caches, or account data.

> **本机当前配置（2026-12-21）**：hosts 为 Fast-Fail 模式，4 个 Steam 启动入口
> （3 个快捷方式 + 开机启动项）已追加 `-websocket`，并在备份后关闭了
> `AlwaysShowUserChooser`（设为 `0`）。连续两次实测启动耗时 **3.37 秒**。

| 模式 | 入口 | 默认动作 | 适用场景 | 本机实测 |
| --- | --- | --- | --- | --- |
| 固定 IP + WebSocket | `SteamLoginBooster.ps1` / `run.bat` | hosts 固定可用边缘 IP；快捷方式/启动项加 `-websocket` | `api.steampowered.com` 可访问时最快 | 4.82 秒（API 正常、及时点账号）；API 阻断窗口内仍会等 86.82 秒 |
| 代理启动 + WebSocket | `Start-Steam-WithProxy.ps1` / `run-proxy.bat` | 临时开启 IE/WinINet 代理；重启 Steam 时加 `-websocket` | API 被阻断且本机有 HTTP 代理 | 10.37 秒（2026-12-07 旧版数据） |
| 应急 Fast-Fail + WebSocket | `SteamLoginBooster.ps1 -FastFail` / `run-failfast.bat` | hosts 把 API 指向 `127.0.0.1`；快捷方式/启动项加 `-websocket` | API 不可用、没有代理，或 API 呈波浪式阻断 | **3.37 秒**（关闭账号选择器后，本机当前采用） |

---

## 问题现象

### 卡顿点 1：`GetCMListForConnect` 超时

Steam 每次启动都要先请求 `api.steampowered.com` 获取 CM 服务器列表。网络对不上时，`Steam\logs\connection_log.txt` 里能看到：

```text
CCMInterface::YieldingConnect -- calling ISteamDirectory/GetCMListForConnect/?cellid=46&qoslevel=3
[约 60~170 秒后]
GetCMListForConnect -- web API call failed (status = 0)
```

随后 Steam 才回退到本地缓存的 CM 服务器列表连接香港/东京节点并完成登录。也就是说，**这段时间几乎全部花在这个 HTTPS 请求超时上**，与游戏文件、缓存大小、硬盘速度无关。

### 卡顿点 2：UDP CM 30 秒超时（旧优化失效的主因）

即使 CM 列表已经拿到、甚至 hosts 固定 IP 已经生效，Steam 仍会按服务端下发的概率随机选择连接协议。日志里会出现：

```text
CM Directory list says 42% of connections should be websockets, we rolled 82 - using UDP as default.
[约 30 秒后]
ConnectionDisconnected('I/O Operation Failed') ... (103.28.54.165:27017, UDP)
```

随后 Steam 重新随机选择，可能又选到 UDP，再等 30 秒；连续两三次就会多出 60~100 秒。只要本机到 CM 的 UDP 27017 不通，这就是每次启动都可能复发的随机卡顿。

Steam 客户端接受 `-websocket` 参数强制使用 WebSocket(443) 连接 CM（日志会打印 `Defaulting back to WebSocket because -websocket`）。把该参数加到桌面/开始菜单快捷方式和开机启动项后，不再掷骰子选 UDP。

### 卡顿点 3：账号选择窗口等待手动点击

在 `Steam\config\config.vdf` 的 `"Auth"` 段中：

```text
"Auth"
{
    "AlwaysShowUserChooser"        "1"
}
```

当本机保存了多个 Steam 账号（本机有 3 个）且该值为 `1` 时，Steam 每次启动都会先显示“谁要玩游戏？”窗口。此时登录状态是 `WaitingForCredentials`，用户点账号之前不会开始登录；`System startup time` 会把等待点击的时间也算进去。

用 CDP 和日志确认：窗口在 1~2 秒内就已绘制完成；点账号后才会出现 `Starting login` → `WaitingForServerResponse`，约 3 秒即收到登录成功响应。一次实测等 25 秒才点，启动耗时就是 28.71 秒；等 109 秒才点，就是 113.35 秒。把它设为 `0` 后，日志直接出现 `Starting auto-login early`，用缓存凭据自动登录，启动耗时稳定在 3.37 秒。

### 本机实测（2026-12-21）

| 状态 | 启动耗时 | 说明 |
| --- | --- | --- |
| 优化失效时（21:29） | 73.70 秒 | 连续抽到 UDP，两次 30 秒超时后才走 WebSocket |
| 固定 IP + `-websocket`（21:35，API 正常） | 4.82 秒 | `GetCMListForConnect -- got 0 Netfilter CMs and 105 WebSocket CMs` |
| 固定 IP + `-websocket`（21:48，API 阻断窗口） | 86.82 秒 | `GetCMListForConnect` 本身等了约 85 秒，hosts 救不了整体阻断 |
| Fast-Fail + `-websocket`（21:49~22:09，账号选择器开启） | 9.90 ~ 113.35 秒 | 网络连接和登录只要约 3 秒；其余全是等人工点账号的时间，点击快就 9.90 秒，没人点就 113.35 秒 |
| Fast-Fail + `-websocket` + 关闭账号选择器（22:16） | **3.37 秒** | 两次连续实测（直接启动、通过桌面快捷方式各一次）均为 3.37 秒，自动登录成功 |

2026-12-07 的历史基线（当时尚未发现 UDP 与账号选择器问题）：优化前 86.41 秒；固定 IP 模式 5.15~5.52 秒；代理启动模式 10.37 秒；无代理应急模式 11.00~16.37 秒。

日志中的对应行：

```text
[2026-12-21 21:29:17] System startup time: 73.70 seconds
[2026-12-21 21:35:19] System startup time: 4.82 seconds
[2026-12-21 21:48:02] System startup time: 86.82 seconds
[2026-12-21 22:16:17] System startup time: 3.37 seconds
[2026-12-21 22:16:56] System startup time: 3.37 seconds
```

---

## 原理

```text
Steam 启动
   ├─ 请求 api.steampowered.com 的 CM 服务器列表
   │    ├─ 固定 IP（hosts）→ API 可用时 1 秒内返回 → 拿到 CM 列表
   │    ├─ 临时走本地 HTTP 代理 → API 可用时 1 秒内返回
   │    └─ Fast-Fail（hosts → 127.0.0.1）→ 约 2 秒快速失败 → 用缓存列表
   ├─ 选择连接 CM 的协议
   │    ├─ 不带参数：随机 UDP / WebSocket；抽到 UDP 且 27017 不通 → 每次等 30 秒
   │    └─ 带 -websocket：强制 WebSocket(443) → 约 1~2 秒连上
   └─ 登录界面
        ├─ AlwaysShowUserChooser=1（多账号）→ 停在“谁要玩游戏？”等人工点击
        └─ AlwaysShowUserChooser=0 → 自动用缓存凭据登录 → 约 3 秒完成
```

### 模式一：固定 IP + WebSocket（hosts + 启动参数）

1. 从系统 DNS、阿里/腾讯公共 DNS（直接查询，可绕过 hosts）和 DoH 获取候选 IP；
2. 对每个候选 IP 做真实的 TLS 握手，并请求 `ISteamDirectory/GetCMListForConnect`，验证返回的是有效 CM 列表；
3. 对初测通过的 IP 再做一次稳定性复测，避免选到“秒挂”的节点；
4. 优先保留当前 hosts 中仍然稳定的 IP，按耗时取最快的若干个写入独立标记区块；
5. 写入后逐个复查；如果全部失效，自动回滚到修改前的 hosts；
6. 修改前自动备份 hosts，修改后刷新 DNS 缓存；
7. 找出所有指向 Steam 的快捷方式（桌面、公共桌面、开始菜单、快速启动、任务栏固定）以及当前用户开机启动项 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Steam`，给它们追加 `-websocket`（已有则不重复添加），并保存原始值快照。

它只影响 `api.steampowered.com` 这一个域名的解析，不修改 Steam 客户端，也不绕过任何购买/区域限制。

> **注意**：API 整体被阻断（波浪式丢包）时，固定 IP 仍可能等 80 秒以上；此时请改用应急 Fast-Fail 或代理启动模式。

### 模式二：代理启动 + WebSocket（IE/WinINet 系统代理）

实测发现：

- Steam 的 CM 列表请求**不跟随 WinHTTP 代理**（设置 `netsh winhttp set proxy` 后仍然等 93 秒）；
- 但 Steam **会跟随 IE/WinINet 系统代理**（开启后启动 10.37 秒，CM 请求 1 秒）。

因此代理启动器会：

1. 探测本机可用的 HTTP 代理（默认尝试 `10808/10809/7890/7897` 等常见端口）；
2. 校验该代理确实能访问 Steam CM 接口；
3. 备份当前 IE 代理设置后，临时开启系统代理；
4. 重启 Steam（默认追加 `-websocket`），等待启动完成并记录耗时；
5. 启动成功后自动还原 IE 代理设置（`-KeepProxy` 可保持开启）；
6. 若未检测到自动登录，会保留代理并提示你登录后运行 `-RestoreProxy`。

它不修改 hosts，不修改 Steam 文件或快捷方式；只临时读写
`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`，并在
`%LOCALAPPDATA%\SteamLoginBooster\proxy-backups` 与 `proxy-snapshot.json` 留存快照。

### 模式三：无代理应急 + WebSocket（Fast-Fail）

当没有代理、直连又被整体阻断，或者 `api.steampowered.com` 时通时断时，可以让它**立即失败**：
把它指向 `127.0.0.1`，Steam 会在约 2 秒内放弃 CM 列表请求，直接使用缓存的 WebSocket CM 列表，再配合 `-websocket` 跳过 UDP 30 秒超时。

- 本机关闭账号选择器后实测 **3.37 秒**；
- 只修改 hosts 的一个标记区块，默认同样给快捷方式/启动项追加 `-websocket`；
- **代价**：依赖 `api.steampowered.com` 的商店/好友/库存等在线功能可能不可用；
- 有稳定代理时优先用代理启动模式；想要正常访问 Steam API 且确认 IP 可用时优先用固定 IP 模式；
- `-Restore` 可恢复普通 DNS 并移除启动参数。

双击 `run-failfast.bat`，或：

```powershell
.\SteamLoginBooster.ps1 -FastFail -RestartSteam
```

### 额外一步：关闭账号选择器（手动、可选）

如果本机保存了多个 Steam 账号，且每次启动都停在“谁要玩游戏？”，可以在 Steam 中关闭：

- 中文界面：**设置 → 账户 → 取消勾选“每次启动 Steam 时询问要使用哪个账户”**（不同版本措辞可能略有差异）；
- 英文界面：**Settings → Account → 取消勾选 “Ask which account to use every time Steam starts”**。

或者完全退出 Steam 后，备份 `Steam\config\config.vdf`，仅把
`"AlwaysShowUserChooser"` 的值从 `"1"` 改成 `"0"`（该文件还包含会话令牌，**不要外传**；只改这一个值，保留其余字节和编码）。

- 关闭后 Steam 会使用 `loginusers.vdf` 中 `AutoLogin=1` 的账号自动登录，约 3 秒完成；
- 想保留每次选择账号的行为，就不要关闭，或随时在 Steam 设置里重新勾选；
- 脚本不会自动修改 `config.vdf`，因为这属于用户账户偏好；
- 本机已备份原文件到 `%LOCALAPPDATA%\SteamLoginBooster\steam-config-backups\config.vdf-20261221-221600-before-chooser-off.bak`。

---

## 环境要求

- Windows 10 / 11
- Windows PowerShell 5.1（系统自带）
- 固定 IP 模式 / Fast-Fail 模式：需要管理员权限写 hosts，脚本会自动弹出 UAC
- 代理启动模式：不需要管理员权限，但需要一个可用的本地 HTTP 代理
- 修改快捷方式/开机启动项：当前用户自己的快捷方式不需要管理员；公共桌面、公共开始菜单快捷方式需要管理员（脚本会分别处理）
- 仅处理 IPv4

---

## 使用方法

### 模式一：固定 IP + WebSocket

右键 `run.bat` 选择“以管理员身份运行”，或在终端运行：

```bat
run.bat
```

或：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\SteamLoginBooster.ps1
```

首次运行会先测速、显示将写入的 hosts 内容以及将追加 `-websocket` 的快捷方式/启动项，确认后弹 UAC。

#### 参数

| 参数 | 说明 |
| --- | --- |
| `-DryRun` | 只测速并打印将写入的 hosts 内容与启动参数改动，不做任何修改，不需要管理员权限 |
| `-Diagnose` | 读取 Steam 日志与配置，统计启动耗时、CM 请求失败、UDP/WebSocket 选择与超时、启动参数就绪状态、hosts 模式、账号选择器状态 |
| `-RestartSteam` | 写入后自动重启 Steam（带 `-websocket`）并测量本次启动耗时 |
| `-Restore` | 移除 hosts 中的标记区块，并把 Steam 快捷方式/开机启动项还原为修改前的参数（或兜底移除 `-websocket`），恢复普通 DNS |
| `-FastFail` | 无代理应急：让 CM 请求快速失败，使用缓存 WebSocket CM 列表（部分在线功能受限） |
| `-NoWebSocket` | 不修改 Steam 快捷方式/开机启动项，重启 Steam 时也不加 `-websocket`（只改 hosts） |
| `-Ip 1.2.3.4,5.6.7.8` | 手动追加候选 IP |
| `-SteamPath "D:\Steam"` | 手动指定 Steam 安装目录 |
| `-Top 3` | 保留最快的前 N 个 IP（默认 3） |
| `-TimeoutMs 4000` | 单个 IP 的测速超时（默认 4000 毫秒） |
| `-HostsPath .\hosts-test` | 指定 hosts 文件路径（测试用，不改系统 hosts） |
| `-Force` | 跳过交互确认，便于脚本化调用 |
| `-NoElevate` | 不自动弹 UAC，需要管理员时直接报错 |

示例：

```powershell
.\SteamLoginBooster.ps1 -DryRun            # 只诊断/测速/预览启动参数改动
.\SteamLoginBooster.ps1 -RestartSteam      # 写入并重启验证
.\SteamLoginBooster.ps1 -Restore           # 还原 hosts 和启动参数
.\SteamLoginBooster.ps1 -Diagnose          # 查看启动耗时与各项状态
.\SteamLoginBooster.ps1 -FastFail -RestartSteam  # 无代理应急模式
.\SteamLoginBooster.ps1 -NoWebSocket       # 只写 hosts，不动启动参数
```

### 模式二：代理启动（直连被整体阻断时）

先启动你的代理客户端（v2rayN / xray / Clash 等），确认本地 HTTP 端口可用，然后：

```bat
run-proxy.bat
```

或：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\Start-Steam-WithProxy.ps1
```

脚本会自动探测 `10808 / 10809 / 7890 / 7897 / 2080 / 8889` 等常见端口；也可以手动指定：

```powershell
.\Start-Steam-WithProxy.ps1 -Proxy 127.0.0.1:10808
```

#### 参数

| 参数 | 说明 |
| --- | --- |
| `-Proxy 127.0.0.1:10808` | 手动指定本地 HTTP 代理 |
| `-KeepProxy` | 启动完成后不还原系统代理（整个会话走代理） |
| `-RestoreProxy` | 只还原上一次保存的系统代理设置，不启动 Steam |
| `-NoWebSocket` | 重启 Steam 时不追加 `-websocket` |
| `-TimeoutSec 180` | 等待 Steam 启动完成的最长时间 |
| `-SteamPath "D:\Steam"` | 手动指定 Steam 安装目录 |
| `-Force` | 跳过交互确认 |

示例：

```powershell
.\Start-Steam-WithProxy.ps1
.\Start-Steam-WithProxy.ps1 -Proxy 127.0.0.1:10808
.\Start-Steam-WithProxy.ps1 -RestoreProxy
```

### 模式三：Fast-Fail + WebSocket（本机当前采用）

```powershell
.\SteamLoginBooster.ps1 -FastFail -RestartSteam
```

或双击 `run-failfast.bat`。只想立即写入而不重启：

```powershell
.\SteamLoginBooster.ps1 -FastFail -Force
```

### 怎么选

1. 先运行 `.\SteamLoginBooster.ps1 -Diagnose` 看当前状态；
2. 再运行 `.\SteamLoginBooster.ps1 -DryRun` 测速；
3. 如果有 IP 能连续复测通过且不是阻断高峰 → 用**模式一**（固定 IP + WebSocket，API 正常，启动最快）；
4. 如果所有 IP 失败/不稳定、处于晚高峰阻断，或像本机一样 API 呈波浪式阻断 → 用**模式三** `-FastFail`（约 3 秒启动，但部分在线功能受限），有稳定本地 HTTP 代理时可用**模式二**；
5. 多账号且每次停在账号选择窗口 → 按上文关闭 `AlwaysShowUserChooser`，否则任何模式都还要加上你点账号的时间；
6. 用 `-Diagnose` 确认“Steam 快捷方式/启动项: 4/4 已包含 -websocket”，账号选择器状态符合预期。

---

## 它到底改了什么

### hosts（固定 IP 模式 / Fast-Fail 模式）

只会在 `%SystemRoot%\System32\drivers\etc\hosts` 末尾追加独立标记区块，固定 IP 模式类似：

```text
# >>> SteamLoginBooster BEGIN (auto-generated; run -Restore to remove)
184.26.43.51 api.steampowered.com
184.26.43.39 api.steampowered.com
184.26.43.9 api.steampowered.com
# <<< SteamLoginBooster END
```

- 修改前会备份到：
  `%ProgramData%\SteamLoginBooster\backups\hosts-YYYYMMDD-HHMMSS-fff.bak`
- 使用独立标记区块，重复运行不会产生重复条目；
- 写入后逐个复查；全部失效时自动回滚到修改前的 hosts；
- `-FastFail` 时该区块内容为 `127.0.0.1 api.steampowered.com`；
- `-Restore` 只删除这个标记区块，不会动 hosts 里其他内容（Docker、Ubi、公司内网等）。

### Steam 快捷方式与开机启动项（`-websocket`）

脚本会扫描以下位置中目标为 `steam.exe` 的快捷方式：

- 当前用户桌面、公共桌面
- 当前用户开始菜单、公共开始菜单
- 当前用户快速启动目录、任务栏固定快捷方式
- 开机启动项 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Steam`

默认给它们追加 `-websocket`（幂等，不会重复添加）：

- 原始参数快照：`%LOCALAPPDATA%\SteamLoginBooster\shortcuts-snapshot.json`
- 快照历史备份：`%LOCALAPPDATA%\SteamLoginBooster\shortcut-backups\`
- 本机原始值：3 个快捷方式参数均为空；开机启动项为 `"D:\game\steam\steam.exe" -silent`
- 生效值：快捷方式为 `-websocket`；开机启动项为 `"D:\game\steam\steam.exe" -silent -websocket`
- `-Restore` 会按快照还原；没有快照时兜底移除 `-websocket`；
- 如果之后重建/新建了 Steam 快捷方式，需要重新运行一次脚本给它补上参数；
- `-NoWebSocket` 可完全跳过这部分修改。

### 代理启动模式

- 临时修改 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`
  中的 `ProxyEnable`、`ProxyServer`、`AutoConfigURL`；
- 修改前把原设置保存到：
  `%LOCALAPPDATA%\SteamLoginBooster\proxy-backups\proxy-YYYYMMDD-HHMMSS-fff.json`
  以及最新快照 `%LOCALAPPDATA%\SteamLoginBooster\proxy-snapshot.json`；
- Steam 启动成功后自动还原；也可运行 `-RestoreProxy` 手动还原；
- 不修改 hosts，不修改 Steam 快捷方式/启动项，不修改 Steam 文件。

### 手动改动（不在脚本内）

- 本机关闭账号选择器：`D:\game\steam\config\config.vdf` 中
  `"AlwaysShowUserChooser"` 由 `"1"` 改为 `"0"`，只替换了该值，保留其余字节；
- 备份：`%LOCALAPPDATA%\SteamLoginBooster\steam-config-backups\config.vdf-20261221-221600-before-chooser-off.bak`；
- 恢复：在 Steam 设置 → 账户中重新勾选“每次启动 Steam 时询问要使用哪个账户”，或在 Steam 完全退出后把该值改回 `"1"`。

### 共同点

- **不删除任何文件**；
- **不修改** Steam 安装目录中的程序文件、`userdata`、`steamapps`、存档、账号数据；
- **不清理** `appcache`、`librarycache` 等缓存（本问题与缓存无关）；
- 不修改 Steam 核心文件（`config.vdf` 仅由用户按上文手动调整账号偏好，脚本本身不碰）。

---

## 如何验证

运行：

```powershell
.\SteamLoginBooster.ps1 -Diagnose
```

会输出：

- 最近的 Steam 启动耗时、平均值、最大值、>=30 秒次数；
- 最近 30 天 CM 列表请求失败统计与明细；
- 最近 30 天 CM 连接：选中 UDP/WebSocket 次数及各自超时次数；
- Steam 快捷方式/启动项中有多少已包含 `-websocket`；
- hosts 当前是固定 IP、Fast-Fail 还是未配置；
- Steam 账号选择器当前是开启还是关闭。

也可以直接看：

```text
Steam\logs\console_log.txt      → System startup time: x.xx seconds
Steam\logs\connection_log.txt   → GetCMListForConnect -- ...
                                → Defaulting back to WebSocket because -websocket
                                → Connect() starting connection (..., WebSocket)
                                → RecvMsgClientLogOnResponse() : ... 'OK'
Steam\logs\steamui_login.txt    → Starting auto-login early
                                → WaitingForCredentials → Starting login（等人工点击时）
```

正常情况下，关闭账号选择器后启动应在 3~6 秒；如果仍出现：

- `GetCMListForConnect` 等 60 秒以上 → 当前网络整体阻断 API，改用 `-FastFail` 或代理；
- `connection_log.txt` 仍有 `using UDP as default` → 当前启动入口没带上 `-websocket`（可能新建了快捷方式），重新运行脚本或检查启动参数；
- `connection_log.txt` 登录只要 3 秒但 `System startup time` 是十几秒到上百秒 → 多半在等你在账号选择窗口点账号，按上文关闭 `AlwaysShowUserChooser`。

---

## 常见问题

**1. 所有候选 IP 都失败怎么办？**

说明网络对 Steam API 的整体阻断已经超出 hosts 能解决的范围。

- 如果本机有可用 HTTP 代理，运行：
  ```powershell
  .\Start-Steam-WithProxy.ps1 -Proxy 127.0.0.1:10808
  ```
- 如果完全没有代理，或 API 时通时断，用应急模式：
  ```powershell
  .\SteamLoginBooster.ps1 -FastFail -RestartSteam
  ```
  它会让 CM 请求快速失败并改用缓存 WebSocket 列表，本机关闭账号选择器后实测约 3.4 秒，但商店/好友/库存等依赖 API 的功能可能受限。

**2. 为什么加了 hosts 还是慢，甚至随机快随机慢？**

因为 Steam 还会随机选择 UDP/WebSocket CM。选到 UDP 且 27017 不通时就会多等 30 秒并重试。确认启动入口已带 `-websocket`，用 `-Diagnose` 看“已包含 -websocket”的数量。

**3. 过一段时间又变慢了？**

- Akamai 边缘 IP 会变化，旧的固定 IP 可能失效；重新运行一次脚本即可刷新；
- 本网络 `api.steampowered.com` 会波浪式阻断，固定 IP 也会在阻断窗口等 80 秒以上；此时切到 `-FastFail`；
- 新建或重建 Steam 快捷方式后，需要重新运行脚本给新快捷方式加 `-websocket`；
- 在 Steam 设置里重新打开“每次启动询问账号”也会重新出现等待点击的时间。

**4. Fast-Fail + `-websocket` 连不上怎么办？**

Fast-Fail 让 CM 列表请求失败后，Steam 依赖本地缓存中的 WebSocket CM 列表。如果缓存列表为空或全部失效，可能连不上：

1. 运行 `.\SteamLoginBooster.ps1 -Restore -Force` 恢复 hosts 并移除 `-websocket`；
2. 用正常网络或代理模式（`Start-Steam-WithProxy.ps1`）启动一次 Steam，让它重新获取并缓存 CM 列表；
3. 再重新运行 `.\SteamLoginBooster.ps1 -FastFail -RestartSteam`。

**5. 为什么每次启动还是停在“谁要玩游戏？”？**

这是 `AlwaysShowUserChooser=1` 导致的账号选择窗口，不是网络问题。关闭方法见上文“额外一步：关闭账号选择器”。本机已在备份后设为 `0`，连续两次启动自动登录成功、耗时 3.37 秒。

**6. 为什么 Cloudflare / Google 的 DoH 查询失败？**

国内网络下这两个 DoH 端点经常不可达，属于正常现象；脚本还会使用系统 DNS、阿里/腾讯公共 DNS 和阿里 DoH，失败不会影响主流程。

**7. 杀毒软件/安全软件拦截修改 hosts 或快捷方式？**

请将脚本加入信任，或以管理员身份手动运行。企业管控电脑可能禁止修改 hosts 或快捷方式。

**8. 会影响商店、下载或其他功能吗？**

- 固定 IP 模式只固定 `api.steampowered.com` 的解析，指向 Akamai 的真实 Steam API 边缘节点，不改变账号地区、不修改客户端；商店、下载、云存档走各自域名，不受影响。
- Fast-Fail 模式会阻断本机对 `api.steampowered.com` 的访问（指向 `127.0.0.1`），所以依赖该域名的商店/好友/库存等在线功能可能受限；需要完整功能时用固定 IP 或代理模式，或 `-Restore`。
- 代理启动模式在 Steam 启动完成后会还原系统代理；如果之后商店/社区打不开，开启你的代理客户端的系统代理即可（或使用 `-KeepProxy` 让整个会话都走代理）。

**9. 需要每次开机都运行吗？**

- 固定 IP / Fast-Fail 模式：不需要，hosts 和快捷方式/启动项参数会持久生效；只有 IP 失效、切换模式、或快捷方式重建后才需要重新运行。
- 代理启动模式：每次直连被阻断、需要走代理启动 Steam 时运行一次。

**10. 为什么脚本弹出 UAC 后 Steam 不是管理员？**

hosts 的测速和选 IP 在普通权限下完成；UAC 子进程只负责写 hosts 以及需要管理员权限的公共快捷方式。重启 Steam 由普通权限的父进程执行，避免 Steam 继承管理员权限。

代理启动模式不需要管理员权限，也不会改变 Steam 的运行权限。

**11. 为什么设置 WinHTTP 代理没有用？**

实测 Steam 的 CM 列表请求不跟随 WinHTTP 代理（设置后仍等 93 秒），但会跟随 IE/WinINet 系统代理。因此工具使用的是 IE 代理开关，而不是 `netsh winhttp`。

**12. 代理模式支持 SOCKS5 吗？**

只支持 HTTP 代理（能处理 CONNECT）。v2rayN / xray 一般同时提供 HTTP 端口，请填写 HTTP 端口；需要账号密码认证的代理暂不支持。

**13. 如何完全还原所有改动？**

- hosts 与快捷方式/启动参数：`.\SteamLoginBooster.ps1 -Restore -Force`
- 代理：`.\Start-Steam-WithProxy.ps1 -RestoreProxy`
- 账号选择器：在 Steam 设置 → 账户中重新勾选即可（或退出 Steam 后把 `AlwaysShowUserChooser` 改回 `1`）。

**14. 直接修改 `config.vdf` 安全吗？**

`config.vdf` 还保存了 Steam 会话令牌等敏感信息，不要把它发给别人或提交到仓库。只改 `AlwaysShowUserChooser` 这一个值、先备份、在 Steam 完全退出时操作；优先使用 Steam 界面里的开关。

---

## 安全与免责声明

- 固定 IP / Fast-Fail 模式只修改 Windows hosts 中一个独立标记区块，并提供备份与还原；
- 启动参数功能只修改 Steam 快捷方式和当前用户 Run 启动项，修改前保存快照，`-Restore` 可还原；
- 代理启动模式只临时修改 IE/WinINet 系统代理设置，并在启动后自动还原；
- 账号选择器是 Steam 用户偏好，脚本不会自动修改，需用户按文档手动调整；
- 不包含任何 Steam 客户端补丁、注入、破解或“入库”功能；
- 与 Valve / Steam 官方无关；
- 使用前建议先运行 `-DryRun` 查看将要写入的内容；
- 因网络环境差异，本工具不保证对所有网络都有效。

---

## 开发与测试

- 固定 IP / Fast-Fail 模式日志：`%LOCALAPPDATA%\SteamLoginBooster\logs\SteamLoginBooster-YYYYMMDD.log`
- 代理启动模式日志：`%LOCALAPPDATA%\SteamLoginBooster\logs\SteamProxyLauncher-YYYYMMDD.log`
- hosts 备份：`%ProgramData%\SteamLoginBooster\backups\`
- 启动参数快照与备份：`%LOCALAPPDATA%\SteamLoginBooster\shortcuts-snapshot.json`、`%LOCALAPPDATA%\SteamLoginBooster\shortcut-backups\`
- IE 代理快照：`%LOCALAPPDATA%\SteamLoginBooster\proxy-backups\`、`%LOCALAPPDATA%\SteamLoginBooster\proxy-snapshot.json`
- 账号选择器配置备份：`%LOCALAPPDATA%\SteamLoginBooster\steam-config-backups\`
- 可在不修改系统 hosts 的情况下测试：

```powershell
# 复制一份 hosts 到临时位置
Copy-Item C:\Windows\System32\drivers\etc\hosts .\hosts-test
.\SteamLoginBooster.ps1 -HostsPath .\hosts-test -DryRun
.\SteamLoginBooster.ps1 -HostsPath .\hosts-test -Force
.\SteamLoginBooster.ps1 -HostsPath .\hosts-test -Restore -Force
```

- 脚本使用 UTF-8 BOM 保存，兼容 Windows PowerShell 5.1 的中文显示；
- 本项目使用 MIT License，详见 [LICENSE](LICENSE)。
