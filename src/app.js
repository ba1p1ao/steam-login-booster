const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);

const state = {
  snapshot: null,
  probe: null,
  busy: false,
  logLines: [],
  diagUpdatedAt: "",
};

const $ = (id) => document.getElementById(id);

function esc(value) {
  return String(value ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function errText(e) {
  if (!e) return "未知错误";
  if (typeof e === "string") return e;
  if (e.message) return String(e.message);
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

function nowTime() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, "0");
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

// ---------------------------------------------------------------------------
// 日志 / toast / 弹窗
// ---------------------------------------------------------------------------

function addLog(level, text) {
  state.logLines.push({ level, text, time: nowTime() });
  if (state.logLines.length > 300) state.logLines.shift();
  renderEventLog();
}

function renderEventLog() {
  const box = $("eventLog");
  if (!box) return;
  if (state.logLines.length === 0) {
    box.innerHTML = '<span class="empty">暂无操作记录</span>';
    return;
  }
  box.innerHTML = state.logLines
    .map(
      (l) =>
        `<div class="ln-${esc(l.level)}">[${esc(l.time)}] ${esc(l.text)}</div>`
    )
    .join("");
  box.scrollTop = box.scrollHeight;
}

function toast(message, kind = "info", ms = 4500) {
  const root = $("toastRoot");
  const el = document.createElement("div");
  el.className = `toast ${kind}`;
  el.textContent = message;
  root.appendChild(el);
  setTimeout(() => {
    el.style.transition = "opacity .25s";
    el.style.opacity = "0";
    setTimeout(() => el.remove(), 260);
  }, ms);
}

function confirmDialog(title, message, confirmLabel = "确认") {
  return new Promise((resolve) => {
    const root = $("modalRoot");
    const mask = document.createElement("div");
    mask.className = "modal-mask";
    mask.innerHTML = `
      <div class="modal" role="dialog" aria-modal="true">
        <h3>${esc(title)}</h3>
        <p>${esc(message)}</p>
        <div class="modal-actions">
          <button class="btn ghost" data-act="cancel">取消</button>
          <button class="btn primary" data-act="ok">${esc(confirmLabel)}</button>
        </div>
      </div>`;
    const close = (result) => {
      document.removeEventListener("keydown", onKey);
      mask.remove();
      resolve(result);
    };
    const onKey = (ev) => {
      if (ev.key === "Escape") close(false);
      if (ev.key === "Enter") close(true);
    };
    mask.addEventListener("click", (ev) => {
      if (ev.target === mask) close(false);
      const act = ev.target.closest("[data-act]")?.getAttribute("data-act");
      if (act === "cancel") close(false);
      if (act === "ok") close(true);
    });
    document.addEventListener("keydown", onKey);
    root.appendChild(mask);
    mask.querySelector('[data-act="ok"]').focus();
  });
}

function setBusy(busy) {
  state.busy = busy;
  const ids = [
    "btnProbe",
    "btnApplyFailFast",
    "btnRestore",
    "btnRestart",
    "btnRefresh",
  ];
  for (const id of ids) {
    const b = $(id);
    if (b) b.disabled = busy;
  }
  const fixed = $("btnApplyFixed");
  if (fixed) {
    fixed.disabled = busy || !(state.probe && state.probe.selected.length > 0);
  }
  const ws = $("chkWs");
  if (ws) ws.disabled = busy;
}

async function runWithBusy(btn, busyLabel, fn) {
  if (state.busy) return;
  setBusy(true);
  if (btn) btn.innerHTML = `<span class="spinner"></span> ${esc(busyLabel)}`;
  try {
    await fn();
  } catch (e) {
    const msg = errText(e);
    toast(msg, "err", 6500);
    addLog("err", msg);
  } finally {
    if (btn && btn.dataset.label) btn.innerHTML = btn.dataset.label;
    setBusy(false);
    renderAll();
  }
}

// ---------------------------------------------------------------------------
// 状态总览
// ---------------------------------------------------------------------------

function statCard(title, value, dotClass, detail) {
  return `
    <div class="stat">
      <div class="k"><span>${esc(title)}</span></div>
      <div class="v"><span class="dot ${esc(dotClass)}"></span>${value}</div>
      <div class="d">${detail}</div>
    </div>`;
}

function renderStats() {
  const s = state.snapshot;
  const root = $("stats");
  if (!s) {
    root.innerHTML = "";
    return;
  }

  $("version").textContent = `v${s.version}`;
  const admin = $("adminPill");
  admin.textContent = s.isAdmin ? "管理员模式" : "标准权限（操作时请求 UAC）";
  admin.classList.toggle("ok", s.isAdmin);

  // 1. Steam
  const steamDetail = s.steamRoot
    ? `${esc(s.steamRoot)} · ${s.steamRunning ? "运行中" : "未运行"}`
    : "未找到 steam.exe，请确认已安装 Steam";
  const cardSteam = statCard(
    "Steam",
    s.steamRoot ? "已找到" : "未找到",
    s.steamRoot ? "ok" : "err",
    steamDetail
  );

  // 2. hosts
  let hostsVal, hostsDot, hostsDetail;
  if (s.hostsMode === "fixed") {
    hostsVal = "固定 IP";
    hostsDot = "ok";
    hostsDetail = esc(s.hostsIps.join(", "));
  } else if (s.hostsMode === "failfast") {
    hostsVal = "应急 Fast-Fail";
    hostsDot = "warn";
    hostsDetail = "api.steampowered.com → 127.0.0.1";
  } else {
    hostsVal = "未配置";
    hostsDot = "warn";
    hostsDetail = "使用普通 DNS 解析";
  }
  const cardHosts = statCard("hosts 规则", hostsVal, hostsDot, hostsDetail);

  // 3. -websocket
  const total = s.targets.length;
  const wsDot = total > 0 && s.wsReady === total ? "ok" : "warn";
  const wsDetail =
    total > 0
      ? s.targets
          .map((t) =>
            t.hasWebsocket
              ? `<span class="ok-text">✓</span> ${esc(t.kind === "run" ? "开机启动项" : "快捷方式")}`
              : `<span class="warn-text">✗</span> ${esc(t.kind === "run" ? "开机启动项" : "快捷方式")}`
          )
          .join(" · ")
      : "未找到 Steam 快捷方式或开机启动项";
  const cardWs = statCard(
    "-websocket 启动参数",
    `${s.wsReady}/${total} 入口已覆盖`,
    wsDot,
    wsDetail
  );

  // 4. 账号选择器
  let chooserVal, chooserDot, chooserDetail;
  if (s.chooser === null || s.chooser === undefined) {
    chooserVal = "未检测到";
    chooserDot = "warn";
    chooserDetail = "config.vdf 中没有 AlwaysShowUserChooser 字段";
  } else if (s.chooser === 0) {
    chooserVal = "已关闭";
    chooserDot = "ok";
    chooserDetail = "将自动使用缓存凭据登录";
  } else {
    chooserVal = `仍开启 (${s.chooser})`;
    chooserDot = "warn";
    chooserDetail = "多账号时每次启动会停在“谁要玩游戏？”窗口，关闭方法见 README";
  }
  const cardChooser = statCard("账号选择器", chooserVal, chooserDot, chooserDetail);

  // 5. 启动耗时
  let startVal, startDot, startDetail;
  if (s.startup.exists && s.startup.values.length > 0) {
    startVal = `${s.startup.median} s`;
    startDot = s.startup.median < 10 ? "ok" : "warn";
    startDetail = `最近 ${s.startup.values.length} 次 · 最大 ${s.startup.max} s · ≥30s ${s.startup.slow} 次`;
  } else {
    startVal = "暂无记录";
    startDot = "warn";
    startDetail = "未找到 console_log.txt 中的启动耗时";
  }
  const cardStart = statCard("启动耗时中位数", startVal, startDot, startDetail);

  root.innerHTML = cardSteam + cardHosts + cardWs + cardChooser + cardStart;
}

// ---------------------------------------------------------------------------
// 线路测试
// ---------------------------------------------------------------------------

function renderProbe() {
  const box = $("probeArea");
  const p = state.probe;
  const btnFixed = $("btnApplyFixed");
  const hint = $("applyHint");
  if (btnFixed) {
    btnFixed.disabled = state.busy || !(p && p.selected && p.selected.length > 0);
  }

  if (!p) {
    box.innerHTML =
      '<div class="probe-empty">点击右上角“测试 API 可达性”：将同时使用系统 DNS、公共 DNS 与 DoH 收集候选 IP，并验证 HTTPS 接口是否返回有效的 CM 列表。</div>';
    if (hint) hint.textContent = "先测试线路，或直接启用 Fast-Fail。";
    return;
  }

  const isFixed = p.recommended === "fixed";
  const stableSet = new Set((p.stable || []).map((x) => x.ip));
  const stableMs = new Map((p.stable || []).map((x) => [x.ip, x.ms]));
  const selectedSet = new Set(p.selected || []);

  let html = `
    <div class="rec-banner ${isFixed ? "fixed" : "failfast"}">
      <span class="badge">${isFixed ? "推荐：固定 IP" : "推荐：应急 Fast-Fail"}</span>
      <span>${esc(p.message)}</span>
    </div>`;

  if (p.selected && p.selected.length > 0) {
    html += `<div class="kpis">${p.selected
      .map(
        (ip) =>
          `<span class="kpi">选用 <b>${esc(ip)}</b>${
            stableMs.has(ip) ? ` · ${esc(stableMs.get(ip))} ms` : ""
          }</span>`
      )
      .join("")}</div>`;
  }

  if (p.candidates && p.candidates.length > 0) {
    html += `
      <table class="ip-table">
        <thead><tr><th>候选 IP</th><th>初测</th><th>复测</th><th>状态</th></tr></thead>
        <tbody>
          ${p.candidates
            .map((r) => {
              const isStable = stableSet.has(r.ip);
              const isSel = selectedSet.has(r.ip);
              const cls = isSel ? "sel" : !r.ok ? "bad" : "";
              const again = isStable ? `${esc(stableMs.get(r.ip))} ms` : "—";
              let badge;
              if (isSel) badge = '<span class="tag info">已选用</span>';
              else if (isStable) badge = '<span class="tag ok">稳定</span>';
              else if (r.ok)
                badge = '<span class="tag warn">初测通过 · 复测不稳定</span>';
              else badge = '<span class="tag bad">不可用</span>';
              const detail =
                !r.ok && r.error
                  ? `<div class="muted small">${esc(r.error)}</div>`
                  : "";
              return `<tr class="${cls}">
                <td>${esc(r.ip)}${detail}</td>
                <td>${r.ok ? `${esc(r.ms)} ms` : `${esc(r.ms)} ms`}</td>
                <td>${again}</td>
                <td>${badge}</td>
              </tr>`;
            })
            .join("")}
        </tbody>
      </table>`;
  } else {
    html += '<div class="probe-empty">没有候选 IP：系统 DNS、公共 DNS 与 DoH 均未返回结果。</div>';
  }

  box.innerHTML = html;

  if (hint) {
    if (p.selected && p.selected.length > 0) {
      hint.textContent = `将写入 hosts: ${p.selected.join(", ")} → api.steampowered.com`;
    } else if (!isFixed) {
      hint.textContent = "没有可用的固定 IP，建议使用“启用应急 Fast-Fail”。";
    } else {
      hint.textContent = "";
    }
  }
}

// ---------------------------------------------------------------------------
// 诊断信息
// ---------------------------------------------------------------------------

function renderDiagnosis() {
  const s = state.snapshot;
  const box = $("diagArea");
  if (!s) {
    box.innerHTML = "";
    return;
  }

  const sections = [];

  // 启动耗时
  if (s.startup.exists && s.startup.values.length > 0) {
    sections.push(`
      <div class="diag-section">
        <div class="diag-title"><span>最近启动耗时（console_log.txt）</span>
          <span class="muted small">中位数 ${esc(s.startup.median)}s · 最大 ${esc(s.startup.max)}s</span></div>
        <div class="chips">
          ${s.startup.values
            .map(
              (v) =>
                `<span class="chip ${v >= 30 ? "slow" : ""}">${esc(Number(v).toFixed(2))}s</span>`
            )
            .join("")}
        </div>
      </div>`);
  } else {
    sections.push(`
      <div class="diag-section">
        <div class="diag-title"><span>最近启动耗时</span></div>
        <div class="muted small">未找到 console_log.txt 中的 System startup time 记录（启动过一次 Steam 后会有数据）。</div>
      </div>`);
  }

  // CM 列表请求
  if (s.cm && s.cm.total > 0) {
    const events = (s.cm.events || [])
      .map(
        (e) =>
          `<tr><td>${esc(e.time)}</td><td>${esc(e.seconds)}s</td><td>${
            e.failed
              ? '<span class="tag bad">FAIL</span>'
              : '<span class="tag ok">OK</span>'
          }</td></tr>`
      )
      .join("");
    sections.push(`
      <div class="diag-section">
        <div class="diag-title"><span>GetCMListForConnect 请求（最近 30 天）</span></div>
        <div class="kpis">
          <span class="kpi">请求 <b>${esc(s.cm.total)}</b> 次</span>
          <span class="kpi">失败 <b>${esc(s.cm.failed)}</b> 次</span>
          <span class="kpi">失败平均 <b>${esc(s.cm.failAvg)}</b> s</span>
          <span class="kpi">最长 <b>${esc(s.cm.max)}</b> s</span>
        </div>
        ${
          events
            ? `<div class="cm-events"><table>
                <thead><tr><th>时间</th><th>耗时</th><th>结果</th></tr></thead>
                <tbody>${events}</tbody>
              </table></div>`
            : ""
        }
      </div>`);
  }

  // CM 连接统计
  const c = s.conn || {};
  const connTotal =
    (c.udpChosen || 0) +
    (c.wsChosen || 0) +
    (c.udpTimeouts || 0) +
    (c.wsTimeouts || 0);
  if (connTotal > 0) {
    sections.push(`
      <div class="diag-section">
        <div class="diag-title"><span>CM 连接方式（最近 30 天）</span></div>
        <div class="kpis">
          <span class="kpi">选中 UDP <b>${esc(c.udpChosen)}</b> 次（30 秒超时 <b>${esc(c.udpTimeouts)}</b> 次）</span>
          <span class="kpi">选中 WebSocket <b>${esc(c.wsChosen)}</b> 次（超时 <b>${esc(c.wsTimeouts)}</b> 次）</span>
        </div>
        <div class="muted small">选到 UDP 且本机 UDP 27017 不通时，每个地址会多等约 30 秒；加 <code>-websocket</code> 可跳过。</div>
      </div>`);
  }

  // 启动入口
  const targets = s.targets || [];
  sections.push(`
    <div class="diag-section">
      <div class="diag-title"><span>Steam 启动入口</span>
        <span class="muted small">${esc(s.wsReady)}/${esc(targets.length)} 已带 -websocket</span></div>
      ${
        targets.length
          ? `<div class="target-list">${targets
              .map(
                (t) => `
            <div class="target-item">
              <div>
                <div class="p">${esc(t.display)}</div>
                <div class="a">参数: ${t.arguments ? esc(t.arguments) : "(无)"}</div>
              </div>
              ${
                t.hasWebsocket
                  ? '<span class="tag ok">已含 -websocket</span>'
                  : '<span class="tag warn">未包含</span>'
              }
            </div>`
              )
              .join("")}</div>`
          : '<div class="muted small">未找到 Steam 桌面/开始菜单快捷方式或开机启动项。</div>'
      }
    </div>`);

  // hosts / DNS 解析 / 账号选择器 / 说明
  const resolved = (s.apiResolution || []).length
    ? s.apiResolution.map((ip) => `<span class="chip">${esc(ip)}</span>`).join("")
    : '<span class="muted small">解析失败或为空</span>';

  sections.push(`
    <div class="diag-section">
      <div class="diag-title"><span>当前 api.steampowered.com 解析</span></div>
      <div class="chips">${resolved}</div>
      <div class="muted small" style="margin-top:8px">
        hosts 标记区块：${
          s.hostsMode === "none"
            ? "未写入"
            : s.hostsMode === "fixed"
            ? `固定 IP（${esc(s.hostsIps.join(", "))}）`
            : "应急 Fast-Fail（127.0.0.1）"
        }
      </div>
      <div class="muted small" style="margin-top:4px">
        UDP CM 缓存（config.vdf）：${
          s.cmCacheCleared
            ? '<span class="ok-text">已清空</span>（重连 / 切换账号直接走 WebSocket）'
            : "正常（保留 netfilter 列表）"
        }
      </div>
    </div>`);

  box.innerHTML = sections.join("");
  const upd = $("diagUpdated");
  if (upd) upd.textContent = state.diagUpdatedAt ? `更新于 ${state.diagUpdatedAt}` : "";
}

function renderAll() {
  renderStats();
  renderProbe();
  renderDiagnosis();
  setBusy(state.busy);
}

// ---------------------------------------------------------------------------
// 动作
// ---------------------------------------------------------------------------

async function loadSnapshot() {
  state.snapshot = await invoke("get_snapshot");
  state.diagUpdatedAt = nowTime();
  renderAll();
}

function appendResultLogs(res) {
  if (!res) return;
  if (res.message) addLog(res.ok ? "ok" : "err", res.message);
  if (res.hostsBackup) addLog("info", `hosts 备份: ${res.hostsBackup}`);
  if (res.ws) {
    for (const x of res.ws.patched || []) addLog("ok", `已追加 -websocket: ${x}`);
    for (const x of res.ws.already || []) addLog("info", `已包含 -websocket: ${x}`);
    for (const x of res.ws.failed || []) addLog("warn", `未能修改(可能需要管理员权限): ${x}`);
    if (res.ws.files === 0) {
      addLog("warn", "未找到 Steam 快捷方式或开机启动项，请手动用 -websocket 参数启动 Steam。");
    }
  }
  for (const x of res.restored || []) addLog("ok", `已还原启动参数: ${x}`);
  for (const x of res.failed || []) addLog("warn", `还原失败: ${x}`);
  if (res.cmCache && res.cmCache.message) {
    addLog(
      res.cmCache.ok ? (res.cmCache.changed ? "ok" : "info") : "warn",
      res.cmCache.message
    );
  }
}

async function doProbe() {
  await runWithBusy($("btnProbe"), "测试中...", async () => {
    addLog("step", "开始探测 api.steampowered.com 候选 IP（系统 DNS + 公共 DNS + DoH）...");
    const outcome = await invoke("probe_api", { extraIps: [], timeoutMs: 4000 });
    state.probe = outcome;
    addLog(
      outcome.recommended === "fixed" ? "ok" : "warn",
      `探测完成：候选 ${outcome.candidates.length} 个，稳定 ${outcome.stable.length} 个；${outcome.message}`
    );
    toast(outcome.message, outcome.recommended === "fixed" ? "ok" : "warn", 6000);
    await loadSnapshot();
  });
}

async function doApplyFixed() {
  const p = state.probe;
  if (!p || !p.selected || p.selected.length === 0) return;
  const patchWs = $("chkWs").checked;
  const ipLines = p.selected.map((ip) => `${ip} api.steampowered.com`).join("\n");
  const ok = await confirmDialog(
    "应用固定 IP 加速",
    `将修改系统 hosts（修改前自动备份），写入：\n\n${ipLines}\n\n${
      patchWs ? "同时为 Steam 快捷方式 / 开机启动项追加 -websocket 参数。\n" : ""
    }\n需要管理员权限，将弹出 UAC 确认窗口。`,
    "应用"
  );
  if (!ok) return;

  await runWithBusy($("btnApplyFixed"), "应用中...", async () => {
    addLog("step", `应用固定 IP：${p.selected.join(", ")}${patchWs ? "（同时补齐 -websocket）" : ""}`);
    const res = await invoke("apply_fixed", {
      ips: p.selected,
      patchWebsocket: patchWs,
    });
    appendResultLogs(res);
    toast(res.message, res.ok ? "ok" : "warn", 6000);
    await loadSnapshot();
  });
}

async function doApplyFailFast() {
  const patchWs = $("chkWs").checked;
  const ok = await confirmDialog(
    "启用应急 Fast-Fail 模式",
    `将把 hosts 中的 api.steampowered.com 指向 127.0.0.1（修改前自动备份），让 CM 列表请求立即失败，Steam 改用缓存列表登录。\n\n同时会清空 Steam 缓存的 UDP CM 节点列表（config.vdf，修改前自动备份），这样在客户端内切换账号 / 重连时会直接走 WebSocket，不再等 30 秒 UDP 超时。\n\n${
      patchWs ? "同时为 Steam 快捷方式 / 开机启动项追加 -websocket 参数。\n" : ""
    }\n若 Steam 正在运行，会先自动关闭 Steam 再应用（完成后请重新启动 Steam）。\n注意：依赖该域名的商店 / 好友 / 库存等功能可能受影响。\n需要管理员权限，将弹出 UAC 确认窗口。`,
    "启用"
  );
  if (!ok) return;

  await runWithBusy($("btnApplyFailFast"), "应用中...", async () => {
    addLog("step", `启用应急 Fast-Fail${patchWs ? "（同时补齐 -websocket）" : ""}`);
    const res = await invoke("apply_fastfail", { patchWebsocket: patchWs });
    appendResultLogs(res);
    toast(res.message, res.ok ? "ok" : "warn", 6000);
    await loadSnapshot();
  });
}

async function doRestore() {
  const ok = await confirmDialog(
    "恢复默认设置",
    "将移除 hosts 中由本工具写入的规则（修改前自动备份），还原 Steam 快捷方式 / 开机启动项中的 -websocket 参数（如有），并还原清空过的 UDP CM 缓存。\n\n若 Steam 正在运行，会先自动关闭 Steam。\n需要管理员权限，将弹出 UAC 确认窗口。",
    "恢复"
  );
  if (!ok) return;

  await runWithBusy($("btnRestore"), "恢复中...", async () => {
    addLog("step", "恢复默认设置：移除 hosts 规则并还原启动参数...");
    const res = await invoke("restore_default");
    appendResultLogs(res);
    toast(res.message, res.ok ? "ok" : "warn", 6000);
    await loadSnapshot();
  });
}

async function doRestartSteam() {
  const websocket = $("chkWs").checked;
  const ok = await confirmDialog(
    "重启 Steam 并测量启动耗时",
    `将关闭正在运行的 Steam（如已开启），然后${websocket ? "带 -websocket 参数" : ""}重新启动并等待启动完成，最多约 4 分钟。\n\n期间请勿手动操作，完成后会显示本次启动耗时。`,
    "开始"
  );
  if (!ok) return;

  await runWithBusy($("btnRestart"), "等待启动完成...", async () => {
    addLog("step", `重启 Steam 并测量启动耗时（-websocket ${websocket ? "开启" : "关闭"}）...`);
    const seconds = await invoke("restart_steam", { websocket });
    if (seconds !== null && seconds !== undefined) {
      const v = Number(seconds);
      const msg = `本次 Steam 启动耗时：${v.toFixed(2)} 秒`;
      addLog("ok", msg);
      toast(msg, "ok", 6000);
    } else {
      const msg = "未在 240 秒内检测到启动完成（可能需要手动登录）；登录后点击“重新检测”即可看到记录。";
      addLog("warn", msg);
      toast(msg, "warn", 6500);
    }
    await loadSnapshot();
  });
}

async function doRefresh() {
  await runWithBusy($("btnRefresh"), "检测中...", async () => {
    await loadSnapshot();
    addLog("info", "已重新检测当前状态");
  });
}

async function doOpenDataDir() {
  try {
    await invoke("open_data_dir");
  } catch (e) {
    toast(errText(e), "err");
  }
}

// ---------------------------------------------------------------------------
// 启动
// ---------------------------------------------------------------------------

function bind() {
  const buttons = [
    "btnProbe",
    "btnApplyFixed",
    "btnApplyFailFast",
    "btnRestore",
    "btnRestart",
    "btnRefresh",
    "btnOpenData",
  ];
  for (const id of buttons) {
    const b = $(id);
    if (b) b.dataset.label = b.innerHTML;
  }
  $("btnProbe").addEventListener("click", doProbe);
  $("btnApplyFixed").addEventListener("click", doApplyFixed);
  $("btnApplyFailFast").addEventListener("click", doApplyFailFast);
  $("btnRestore").addEventListener("click", doRestore);
  $("btnRestart").addEventListener("click", doRestartSteam);
  $("btnRefresh").addEventListener("click", doRefresh);
  $("btnOpenData").addEventListener("click", doOpenDataDir);
  $("chkWs").addEventListener("change", () => {
    /* 仅影响下一次操作 */
  });
}

async function init() {
  bind();
  renderEventLog();
  setBusy(true);
  try {
    await loadSnapshot();
    addLog("info", "已载入当前状态");
  } catch (e) {
    const msg = `读取当前状态失败：${errText(e)}`;
    toast(msg, "err", 6500);
    addLog("err", msg);
  } finally {
    setBusy(false);
    renderAll();
  }
}

window.addEventListener("DOMContentLoaded", init);
