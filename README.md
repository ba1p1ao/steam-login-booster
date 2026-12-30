# Steam 登录加速器 · Steam Login Booster

Windows 桌面工具（Tauri + Rust），用于解决 Steam 启动、登录缓慢的问题。当前版本：`v0.2.1`。

Steam 启动链路上有三个串行的卡顿点：

1. `GetCMListForConnect` 请求 `api.steampowered.com` 超时（DNS 污染 / 链路阻断）；
2. Steam 每次启动会随机选择 UDP 或 WebSocket 连接 CM，选到 UDP 时如果本机 UDP 27017 不通，每个地址要等 30 秒才超时重试；
3. 多账号且 `AlwaysShowUserChooser=1` 时停在“谁要玩游戏？”窗口等待手动点账号，等待多久启动耗时就算多久。

本工具通过 hosts 固定 IP 或 Fast-Fail、给 Steam 快捷方式/开机启动项追加 `-websocket` 参数解决前两个问题；第三个属于 Steam 账户偏好，应用只做检测和提示，不静默修改。工具不修改 Steam 程序文件、存档、缓存或账号数据。

## 下载与运行

从 GitHub Releases 下载最新的 `SteamLoginBooster-<版本>-win-x64.zip`，解压后双击 `SteamLoginBooster.exe` 即可。每个压缩包附带 `.sha256` 校验文件。

- 系统要求：Windows 10 / 11 x64，需要 WebView2 运行时（Windows 11 已自带；Windows 10 若缺失可由系统提示或自行安装）。
- 应用未做代码签名，首次运行可能出现 SmartScreen 提示：点击“更多信息”→“仍要运行”。
- 修改 hosts 与受保护的快捷方式需要管理员权限：点击应用/恢复按钮时会弹出一次 UAC。
- 写 hosts 等系统级操作由独立的管理员子进程完成，Steam 本身仍由普通权限启动，避免继承管理员权限。

## 使用步骤（界面为 3 步向导）

打开应用后，顶部横幅会直接显示当前状态（未加速 / 还差一步 / 已开启），按下面顺序操作即可，小白用户也不用懂原理：

1. **第 1 步 · 检查状态（自动完成）**：自动检测 Steam 安装路径、hosts 规则、启动参数 `-websocket`、切换账号加速（UDP CM 缓存）和账号选择器状态，逐项显示 ✓ 或提醒。
2. **第 2 步 · 开启加速**：只需点一次大按钮 **立即一键加速**（已经开启过会显示“重新应用加速设置”）。它会一次完成三件事：① hosts 启用 Fast-Fail 快速通道；② 给 Steam 快捷方式 / 开机启动项追加 `-websocket`；③ 清空 `config.vdf` 缓存的 UDP CM 节点列表，让切换账号 / 重连也直接走 WebSocket（详见下文“切换账号慢”）。所有修改都会先自动备份；若 Steam 正在运行会先自动关闭，完成后到第 3 步重新启动。想撤销时点同一张卡片里的 **恢复原状**。
3. **第 3 步 · 重启 Steam 验证**：点 **重启 Steam 并测速**，应用会关闭并重新启动 Steam，完成后直接显示本次启动耗时；也可以自己双击桌面 Steam 图标，点右下角头像 → 切换账户测试另一个账号。
4. **高级选项与详细诊断**（默认折叠，普通用户无需操作）：包含“测试 API 可达性 → 应用固定 IP”的固定 IP 模式、详细诊断数据与操作日志。

### 模式说明

| 模式 | 做法 | 适用场景 |
| --- | --- | --- |
| 固定 IP + WebSocket | hosts 写入 1~3 个实测可用的 `api.steampowered.com` 边缘 IP；快捷方式、启动项追加 `-websocket` | `api.steampowered.com` 可访问，追求最快启动 |
| 应急 Fast-Fail + WebSocket | hosts 将 `api.steampowered.com` 指向 `127.0.0.1`，让 CM 列表请求立即失败；快捷方式、启动项追加 `-websocket`；并清空 `config.vdf` 中缓存的 UDP CM 列表，让重连/切换账号直接走 WebSocket | API 被阻断/不稳定；经常在客户端内切换账号 |

Fast-Fail 会让依赖 `api.steampowered.com` 的部分在线功能（如部分商店/好友请求）受影响，但 Steam 会使用缓存的 CM 列表完成登录，启动最快。应用内第 2 步的 **恢复原状** 可随时撤销。

## 实测数据

以下为本机 2026-12-21 实测，代理数据来自 2026-12-07；不同地区、运营商和时段的结果会不同。

| 场景 | 启动耗时 | 说明 |
| --- | --- | --- |
| 优化失效时（21:29） | 73.70 秒 | 连续抽到 UDP，两次 30 秒超时后才走 WebSocket |
| 固定 IP + `-websocket`（21:35，API 正常） | 4.82 秒 | `GetCMListForConnect -- got 0 Netfilter CMs and 105 WebSocket CMs` |
| 固定 IP + `-websocket`（21:48，API 阻断窗口） | 86.82 秒 | `GetCMListForConnect` 本身等了约 85 秒，hosts 救不了整体阻断 |
| 应急 Fast-Fail + `-websocket` | **3.37 秒** | 关闭账号选择器后，本机当前采用 |
| 代理启动 + `-websocket`（旧版脚本，2026-12-07） | 10.37 秒 | 临时开启 IE/WinINet 系统代理后启动 |
| 客户端内切换账号（Fast-Fail + `-websocket`，未清 UDP CM 缓存，2026-12-30 10:13） | 35.28 秒 | 切换账号后的新一轮登录不沿用 `-websocket`，掷到 UDP 后收到 `Service Unavailable`，等满 30 秒超时才回退 WebSocket |
| 清空 UDP CM 缓存后无参数启动（2026-12-30 10:30） | **3.34 秒** | 日志 `No NetFilter CMs, defaulting to WebSockets`，无需 `-websocket` 也直接走 WebSocket |

**关键结论**：只要本机到 CM 的 UDP 27017 不通，`-websocket` 就能避开随机的 30 秒超时；`GetCMListForConnect` 请求本身若被整体阻断，hosts 固定 IP 帮不上忙，需要 Fast-Fail 或代理。

### 切换账号慢（v0.1.1 修复）

现象：自动登录的账号启动很快，但在 Steam 客户端里切换到另一个账号后要等 30 多秒。

原因：`-websocket` 只对 Steam **进程启动时**的那次登录生效；在客户端内切换账号会触发一轮新的登录任务（`LogOff()` → `LogOn()`），它不再看启动参数，而是重新按百分比在 UDP 与 WebSocket 之间随机选择（日志：`CM Directory list says 57% of connections should be websockets, we rolled 89 - using UDP as default`）。一旦选中 UDP 且该线路登录失败（`RecvMsgClientLogOnResponse 'Service Unavailable'`），Steam 要等约 30 秒连接超时才会重连并回退 WebSocket。

修复：Fast-Fail 模式下 `GetCMListForConnect` 本就失败，Steam 会退回本地缓存的 CM 列表。v0.1.1 在应用 Fast-Fail 时把 `Steam\config\config.vdf` 中缓存的 netfilter（UDP）节点列表字段 `"CM"` 清空（保留 `"CMWebSocket"` 的 WebSocket 缓存），Steam 找不到 UDP 节点时会打印 `No NetFilter CMs, defaulting to WebSockets`，于是任何重连/切换账号都直接走 WebSocket，无需再等 30 秒。

- 修改前自动备份 `config.vdf` 并记录原始 `"CM"` 值；**恢复默认**会把它还原。
- 应用前会先关闭 Steam（避免退出时用内存配置覆盖修改），完成后重新启动 Steam 即可。
- 若 Steam 尚未缓存任何 WebSocket 节点（`CMWebSocket` 为空），会跳过清空并提示，避免无节点可用。
- 固定 IP 模式下 `GetCMListForConnect` 可正常访问，Steam 会重新拉取包含 UDP 节点的目录列表，因此该修复主要针对 Fast-Fail 模式；经常切换账号建议使用 Fast-Fail。

## 诊断指标

- **启动耗时中位数 / 最大 / ≥30s 次数**：读取 `Steam\logs\console_log.txt` 中的 `System startup time: X seconds`，取最近 12 次。
- **GetCMListForConnect 请求**：从 `Steam\logs\connection_log.txt` 统计最近 30 天的请求次数、失败次数、失败平均耗时与最近事件。
- **CM 连接方式**：统计最近 30 天选中 UDP / WebSocket 的次数与 `I/O Operation Failed` 超时次数。
- **启动入口**：桌面（含公共桌面）、开始菜单（3 层内）、任务栏固定与开机启动项 `HKCU\...\Run\Steam` 中指向 `steam.exe` 的 `.lnk`/启动项；检查是否带 `-websocket`。
- **账号选择器**：读取 `Steam\config\config.vdf` 中的 `AlwaysShowUserChooser`，值为 `0` 表示已关闭。应用只提示，不修改。

## 数据与备份

所有数据存放在 `%LOCALAPPDATA%\SteamLoginBooster`：

| 路径 | 内容 |
| --- | --- |
| `backups\hosts-时间戳.bak` | 每次修改 hosts 前的完整备份 |
| `shortcuts-snapshot.json` | 快捷方式/启动项原始参数快照（用于“恢复默认”） |
| `shortcut-backups\` | 快照的历史备份 |
| `steam-config-backups\config.vdf-时间戳.bak` | 清空 UDP CM 缓存前的 `config.vdf` 完整备份 |
| `cm-cache-snapshot.json` | 原始 `"CM"` 字段快照（用于“恢复默认”还原 UDP CM 缓存） |
| `tasks\` | 提权子任务的临时输入/输出文件（完成后自动清理） |
| `logs\SteamLoginBooster-yyyyMMdd.log` | 运行日志 |

写入 hosts 时会保留原文件编码与 BOM 形式（UTF-8 / UTF-8 BOM / UTF-16LE / UTF-16BE），并调用 `ipconfig /flushdns`。

### 关闭账号选择器（可选，手动）

多账号时 Steam 每次启动都会显示“谁要玩游戏？”窗口。在完成一次账号选择后关闭 Steam，编辑 `Steam\config\config.vdf`，在 `"Auth"` 段把 `"AlwaysShowUserChooser"` 改为 `"0"`（建议先备份该文件），之后会直接用缓存凭据自动登录。本应用不会自动修改该字段。

## 常见问题

- **SmartScreen 提示“Windows 已保护你的电脑”**：应用未签名，点“更多信息”→“仍要运行”。
- **点击应用后没有弹 UAC 或等待很久**：提权会启动本应用的管理员子进程执行任务，若被安全软件拦截会超时报错，重试即可。
- **杀毒软件误报**：工具会修改 hosts 并扫描快捷方式，行为上可能触发启发式告警；可从源码自行构建校验。
- **恢复原状能做什么**：对应第 2 步的“恢复原状”按钮，会移除 hosts 里的 `SteamLoginBooster` 标记区块，还原快照中的快捷方式参数（没有快照时兜底移除 `-websocket`），并把清空过的 UDP CM 缓存写回 `config.vdf`。
- **在客户端里切换账号后仍等 30 秒？** 确认使用的是 Fast-Fail 模式并再点一次第 2 步的“立即一键加速 / 重新应用加速设置”，让工具清空 `config.vdf` 的 UDP CM 缓存；也可展开“高级选项与详细诊断”确认“UDP CM 缓存”显示“已清空”。
- **和旧版 PowerShell 脚本的关系**：`legacy/` 目录保留了 v1.1.0 的脚本（含代理启动模式）。Rust 版与旧版共用同一套 hosts 标记与快照格式，可互相识别；需要使用临时系统代理时仍可用 `legacy/Start-Steam-WithProxy.ps1`。

## 从源码构建

需要 Rust stable 工具链与 WebView2 运行时；Windows 上推荐 MSVC 工具链（GitHub Actions 使用 `windows-latest`）：

```powershell
cd src-tauri
cargo build --release --locked --features tauri/custom-protocol
# 产物: src-tauri\target\release\SteamLoginBooster.exe
```

也可以用 Tauri CLI：`cargo install tauri-cli --locked` 后执行 `cargo tauri build`（生成 NSIS 安装包，需要网络下载 NSIS）。

运行测试：`cargo test --manifest-path src-tauri/Cargo.toml`（hosts 标记区块、参数注入、DNS 响应解析、日志解析等纯逻辑）。

发布：推送 `v*` 标签（如 `v0.1.0`）会触发 `.github/workflows/release.yml`，在 `windows-latest` 上构建、打包便携 zip 与 `.sha256` 并上传 GitHub Release。

## 目录结构

```
src/                    Tauri 前端（原生 HTML / CSS / JS，无 Node 依赖）
src-tauri/              Rust 后端（Tauri v2）
  src/core/             hosts / 快捷方式 / 启动项 / 网络探测 / 诊断 / 工具
  src/elevated.rs       UAC 提权子任务
  src/commands.rs       Tauri 命令
  icons/                应用图标
legacy/                 旧版 PowerShell 脚本（v1.1.0，归档）
.github/workflows/      GitHub Actions 发布流程
```

## 许可

[MIT](LICENSE)
