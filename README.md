# Steam Login Booster

一个 Windows PowerShell 工具集，用来解决 Steam 启动/登录时卡住几十秒到几分钟的问题。

A small Windows PowerShell toolkit for the Steam login delay caused by
`GetCMListForConnect` timeouts. It provides two modes and does **not** modify any
Steam files, saves, caches, or account data.

| 模式 | 入口 | 适用场景 | 实测启动耗时 |
| --- | --- | --- | --- |
| 固定 IP 模式 | `SteamLoginBooster.ps1` / `run.bat` | DNS 污染 / 部分 IP 超时，但仍有可用边缘 IP | 5.15 ~ 5.52 秒 |
| 代理启动模式 | `Start-Steam-WithProxy.ps1` / `run-proxy.bat` | 网络对 Steam API 整体阻断，但本机有 HTTP 代理 | 10.37 秒 |
| 无代理应急模式 | `SteamLoginBooster.ps1 -FastFail` | 完全没有代理，直连整体阻断 | 11 ~ 16 秒（部分在线功能可能受限） |

---

## 问题现象

Steam 每次启动都要等很久，登录界面转圈几十秒甚至几分钟；网络和硬盘看起来都正常。

在 `Steam\logs\connection_log.txt` 里通常能看到：

```text
CCMInterface::YieldingConnect -- calling ISteamDirectory/GetCMListForConnect/?cellid=46&qoslevel=3
[约 60~170 秒后]
GetCMListForConnect -- web API call failed (status = 0)
```

随后 Steam 才回退到本地缓存的 CM 服务器列表，连接香港/东京节点并完成登录。
也就是说，**等待时间几乎全部花在这个 HTTPS 请求超时上**，与游戏文件、缓存大小、硬盘速度无关。

### 本机实测（2026-12）

| 指标 | 优化前 | 固定 IP 模式 | 代理启动模式 | 无代理应急模式 |
| --- | --- | --- | --- | --- |
| Steam 启动耗时 | 86.41 秒 | 5.15 ~ 5.52 秒 | 10.37 秒 | 11.00 ~ 16.37 秒 |
| CM 列表请求 | 12 月 46 次中 27 次失败，失败平均 40 秒，最长 167 秒 | 1 秒内成功 | 1 秒内成功 | 2 秒内快速失败，改用缓存列表 |

代理启动模式和无代理应急模式都是在“所有直连 IP 都超时”的晚高峰时段测试的：不开代理时 88.75 / 93.63 秒，开代理后 10.37 秒，应急模式 11.00 ~ 16.37 秒。

日志中的对应行：

```text
[2026-12-07 19:15:16] System startup time: 86.41 seconds
[2026-12-07 19:36:01] System startup time: 5.15 seconds
[2026-12-07 19:51:36] System startup time: 10.37 seconds
```

---

## 原理

```text
Steam 启动
   └─ 请求 api.steampowered.com 的 CM 服务器列表
        ├─ DNS 被污染 / 链路丢包 → 等 60~170 秒 → 请求失败 → 回退缓存
        ├─ 解析到当前可用的 Akamai 边缘 IP → 1 秒内返回 → 5~8 秒完成启动
        ├─ 临时走本地 HTTP 代理 → 1 秒内返回 → 10 秒左右完成启动
        └─ 无代理且全阻断 → 让请求立即失败 → 改用缓存列表 → 11~16 秒完成启动
```

### 模式一：固定 IP（hosts）

1. 从系统 DNS、阿里/腾讯公共 DNS（直接查询，可绕过 hosts）和 DoH 获取候选 IP；
2. 对每个候选 IP 做真实的 TLS 握手，并请求
   `ISteamDirectory/GetCMListForConnect`，验证返回的是有效 CM 列表；
3. 对初测通过的 IP 再做一次稳定性复测，避免选到“秒挂”的节点；
4. 优先保留当前 hosts 中仍然稳定的 IP，按耗时取最快的若干个写入独立标记区块；
5. 写入后逐个复查；如果全部失效，自动回滚到修改前的 hosts；
6. 修改前自动备份 hosts，修改后刷新 DNS 缓存。

它只影响 `api.steampowered.com` 这一个域名的解析，不修改 Steam 客户端，不改变账号地区，也不绕过任何购买/区域限制。

### 模式二：代理启动（IE/WinINet 系统代理）

实测发现：

- Steam 的 CM 列表请求**不跟随 WinHTTP 代理**（设置 `netsh winhttp set proxy` 后仍然等 93 秒）；
- 但 Steam **会跟随 IE/WinINet 系统代理**（开启后启动 10.37 秒，CM 请求 1 秒）。

因此代理启动器会：

1. 探测本机可用的 HTTP 代理（默认尝试 `10808/10809/7890/7897` 等常见端口）；
2. 校验该代理确实能访问 Steam CM 接口；
3. 备份当前 IE 代理设置后，临时开启系统代理；
4. 重启 Steam，等待启动完成并记录耗时；
5. 启动成功后自动还原 IE 代理设置（`-KeepProxy` 可保持开启）；
6. 若未检测到自动登录，会保留代理并提示你登录后运行 `-RestoreProxy`。

它不修改 hosts，不修改 Steam 文件；只临时读写
`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`，并在
`%LOCALAPPDATA%\SteamLoginBooster\proxy-backups` 与 `proxy-snapshot.json` 留存快照。

### 模式三：无代理应急（Fast-Fail）

当完全没有代理、直连又被整体阻断时，可以让 `api.steampowered.com` **立即失败**：
把它指向 `127.0.0.1`，Steam 会在约 2 秒内放弃 CM 列表请求，直接使用缓存列表登录。

- 实测启动 11 ~ 16 秒（原来 82 秒）；
- 只修改 hosts 的一个标记区块，不修改 Steam 文件；
- **代价**：依赖 `api.steampowered.com` 的商店/好友/库存等在线功能可能不可用；
- 有代理时不要用这个模式，优先用代理启动模式；
- `-Restore` 可恢复普通 DNS。

双击 `run-failfast.bat`，或：

```powershell
.\SteamLoginBooster.ps1 -FastFail -RestartSteam
```

---

## 环境要求

- Windows 10 / 11
- Windows PowerShell 5.1（系统自带）
- 固定 IP 模式：需要管理员权限，脚本会自动弹出 UAC
- 代理启动模式：不需要管理员权限，但需要一个可用的本地 HTTP 代理
- 仅处理 IPv4

---

## 使用方法

### 模式一：固定 IP（hosts）

右键 `run.bat` 选择“以管理员身份运行”，或在终端运行：

```bat
run.bat
```

或：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\SteamLoginBooster.ps1
```

首次运行会先测速、显示将写入的内容，确认后弹 UAC。

#### 参数

| 参数 | 说明 |
| --- | --- |
| `-DryRun` | 只测速并打印将写入的 hosts 内容，不做任何修改，不需要管理员权限 |
| `-Diagnose` | 读取 Steam 日志，统计最近启动耗时和 CM 请求失败情况 |
| `-RestartSteam` | 写入后自动重启 Steam 并测量本次启动耗时 |
| `-Restore` | 移除 hosts 中的标记区块，恢复普通 DNS 解析 |
| `-FastFail` | 无代理应急：让 CM 请求立即失败，使用缓存列表（部分在线功能受限） |
| `-Ip 1.2.3.4,5.6.7.8` | 手动追加候选 IP |
| `-SteamPath "D:\Steam"` | 手动指定 Steam 安装目录 |
| `-Top 3` | 保留最快的前 N 个 IP（默认 3） |
| `-TimeoutMs 4000` | 单个 IP 的测速超时（默认 4000 毫秒） |
| `-Force` | 跳过交互确认，便于脚本化调用 |
| `-NoElevate` | 不自动弹 UAC，需要管理员时直接报错 |

示例：

```powershell
.\SteamLoginBooster.ps1 -DryRun        # 只诊断/测速
.\SteamLoginBooster.ps1 -RestartSteam  # 写入并重启验证
.\SteamLoginBooster.ps1 -Restore       # 还原 hosts
.\SteamLoginBooster.ps1 -Diagnose      # 查看最近启动耗时
.\SteamLoginBooster.ps1 -FastFail -RestartSteam  # 无代理应急模式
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
| `-TimeoutSec 180` | 等待 Steam 启动完成的最长时间 |
| `-SteamPath "D:\Steam"` | 手动指定 Steam 安装目录 |
| `-Force` | 跳过交互确认 |

示例：

```powershell
.\Start-Steam-WithProxy.ps1
.\Start-Steam-WithProxy.ps1 -Proxy 127.0.0.1:10808
.\Start-Steam-WithProxy.ps1 -RestoreProxy
```

### 怎么选

1. 先运行 `.\SteamLoginBooster.ps1 -DryRun`；
2. 如果有 1 个以上 IP 能连续复测通过 → 用**模式一**（启动最快，约 5 秒，之后每次开机都生效）；
3. 如果全部失败或复测不稳定，但本机有 HTTP 代理 → 用**模式二**（约 10 秒）；
4. 如果完全没有代理 → 用**模式三** `-FastFail`（约 11~16 秒，部分在线功能可能受限）；
5. 晚高峰直连被整体阻断时，模式二/三通常比干等 80 秒更好。

---

## 它到底改了什么

### 固定 IP 模式

只会在 `%SystemRoot%\System32\drivers\etc\hosts` 末尾追加类似内容：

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

### 代理启动模式

- 临时修改 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`
  中的 `ProxyEnable`、`ProxyServer`、`AutoConfigURL`；
- 修改前把原设置保存到：
  `%LOCALAPPDATA%\SteamLoginBooster\proxy-backups\proxy-YYYYMMDD-HHMMSS-fff.json`
  以及最新快照 `%LOCALAPPDATA%\SteamLoginBooster\proxy-snapshot.json`；
- Steam 启动成功后自动还原；也可运行 `-RestoreProxy` 手动还原；
- 不修改 hosts，不修改 Steam 文件。

### 两种模式的共同点

- **不删除任何文件**；
- **不触碰** Steam 安装目录、`userdata`、`steamapps`、存档、账号数据；
- **不清理** `appcache`、`librarycache` 等缓存（本问题与缓存无关）。

---

## 如何验证

运行：

```powershell
.\SteamLoginBooster.ps1 -Diagnose
```

会输出最近启动耗时、CM 请求失败次数和失败耗时。

也可以直接看：

```text
Steam\logs\console_log.txt      → System startup time: x.xx seconds
Steam\logs\connection_log.txt   → GetCMListForConnect -- ...
```

正常情况下，优化后第一次启动应降到 5~10 秒；如果仍出现 60 秒以上的
`GetCMListForConnect -- web API call failed`，说明当前网络对该域名做了整体阻断，
hosts 方案无效，请改用模式二（代理启动）。

---

## 常见问题

**1. 所有候选 IP 都失败怎么办？**

说明网络对 Steam API 的整体阻断已经超出 hosts 能解决的范围。

- 如果本机有可用 HTTP 代理，运行：
  ```powershell
  .\Start-Steam-WithProxy.ps1 -Proxy 127.0.0.1:10808
  ```
- 如果完全没有代理，可以用应急模式：
  ```powershell
  .\SteamLoginBooster.ps1 -FastFail -RestartSteam
  ```
  它会让 CM 请求立即失败并改用缓存列表，登录约 11~16 秒，但商店/好友/库存等在线功能可能受限。

**2. 过一段时间又变慢了？**

Akamai 边缘 IP 会变化，旧的 IP 也可能失效。重新运行一次脚本即可刷新。
建议在 Steam 更新后、或明显变慢时重新运行。

**3. 为什么 Cloudflare / Google 的 DoH 查询失败？**

国内网络下这两个 DoH 端点经常不可达，属于正常现象；脚本还会使用系统 DNS、
阿里/腾讯公共 DNS 和阿里 DoH，失败不会影响主流程。

**4. 杀毒软件/安全软件拦截修改 hosts？**

请将脚本加入信任，或以管理员身份手动运行。企业管控电脑可能禁止修改 hosts。

**5. 会影响商店、下载或其他功能吗？**

固定 IP 模式只固定 `api.steampowered.com` 的解析，指向 Akamai 的真实 Steam API 边缘节点，
不改变账号地区、不修改客户端。商店、下载、云存档走各自域名，不受影响。

代理启动模式在 Steam 启动完成后会还原系统代理；如果之后商店/社区打不开，
开启你的代理客户端的系统代理即可（或使用 `-KeepProxy` 让整个会话都走代理）。

**6. 需要每次开机都运行吗？**

固定 IP 模式：不需要，hosts 会持久生效；只有 IP 失效或手动 `-Restore` 后才需要重新运行。

代理启动模式：每次直连被阻断、需要走代理启动 Steam 时运行一次。

**7. 为什么脚本弹出 UAC 后 Steam 不是管理员？**

固定 IP 模式的测速和选 IP 在普通权限下完成；UAC 子进程只负责写 hosts。
重启 Steam 由普通权限的父进程执行，避免 Steam 继承管理员权限。

代理启动模式不需要管理员权限，也不会改变 Steam 的运行权限。

**8. 为什么设置 WinHTTP 代理没有用？**

实测 Steam 的 CM 列表请求不跟随 WinHTTP 代理（设置后仍等 93 秒），
但会跟随 IE/WinINet 系统代理。因此工具使用的是 IE 代理开关，而不是 `netsh winhttp`。

**9. 代理模式支持 SOCKS5 吗？**

只支持 HTTP 代理（能处理 CONNECT）。v2rayN / xray 一般同时提供 HTTP 端口，请填写 HTTP 端口；
需要账号密码认证的代理暂不支持。

---

## 安全与免责声明

- 固定 IP 模式只修改 Windows hosts 中一个独立标记区块，并提供备份与还原；
- 代理启动模式只临时修改 IE/WinINet 系统代理设置，并在启动后自动还原；
- 不包含任何 Steam 客户端补丁、注入、破解或“入库”功能；
- 与 Valve / Steam 官方无关；
- 使用前建议先运行 `-DryRun` 查看将要写入的内容；
- 因网络环境差异，本工具不保证对所有网络都有效。

---

## 开发与测试

- 固定 IP 模式日志：`%LOCALAPPDATA%\SteamLoginBooster\logs\SteamLoginBooster-YYYYMMDD.log`
- 代理启动模式日志：`%LOCALAPPDATA%\SteamLoginBooster\logs\SteamProxyLauncher-YYYYMMDD.log`
- hosts 备份：`%ProgramData%\SteamLoginBooster\backups\`
- IE 代理快照：`%LOCALAPPDATA%\SteamLoginBooster\proxy-backups\`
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