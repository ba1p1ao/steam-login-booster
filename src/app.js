const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);

const state = {
  snapshot: null,
  probe: null,
  busy: false,
  busyAction: null,
  busyLabel: "",
  logLines: [],
  diagUpdatedAt: "",
  lastRestart: null,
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
    .map((l) => `<div class="ln-${esc(l.level)}">[${esc(l.time)}] ${esc(l.text)}</div>`)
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

// ---------------------------------------------------------------------------
// 状态分析
// ---------------------------------------------------------------------------

function analyze(s) {
  if (!s) {
    return {
      total: 0,
      wsAll: false,
      isFastFail: false,
      isFixed: false,
      cmCleared: false,
      fully: false,
      fixedDone: false,
      done: false,
      anyConfigured: false,
    };
  }
  const total = (s.targets || []).length;
  const wsAll = total > 0 && s.wsReady === total;
  const isFastFail = s.hostsMode === "failfast";
  const isFixed = s.hostsMode === "fixed";
  const cmCleared = !!s.cmCacheCleared;
  const fully = isFastFail && wsAll && cmCleared;
  const fixedDone = isFixed && wsAll;
  const anyConfigured = s.hostsMode !== "none" || s.wsReady > 0 || cmCleared;
  return {
    total,
    wsAll,
    isFastFail,
    isFixed,
    cmCleared,
    fully,
    fixedDone,
    done: fully || fixedDone,
    anyConfigured,
  };
}

// ---------------------------------------------------------------------------
// 渲染：顶栏 / 状态横幅
// ---------------------------------------------------------------------------

function renderHeader() {
  const s = state.snapshot;
  if (!s) return;
  $("version").textContent = `v${s.version}`;
  const admin = $("adminPill");
  admin.textContent = s.isAdmin ? "管理员模式" : "标准权限（需要时会弹出授权）";
  admin.classList.toggle("ok", s.isAdmin);
}

function renderBanner(info) {
  const s = state.snapshot;
  const root = $("statusBanner");
  let cls, icon, title, desc;

  if (!s) {
    cls = "info";
    icon = "⏳";
    title = "正在读取状态…";
    desc = "请稍候，马上就好。";
  } else if (!s.steamRoot) {
    cls = "err";
    icon = "⚠️";
    title = "没有找到 Steam";
    desc =
      "请确认这台电脑已安装 Steam（能在桌面或开始菜单找到 Steam 图标），然后点右上角“刷新状态”。";
  } else if (info.fully) {
    cls = "ok";
    icon = "✅";
    title = "加速已开启，一切就绪";
    desc =
      "现在启动 Steam 和切换账号都会直接走快速通道。直接点第 3 步的“重启 Steam 并测速”，或者自己打开 Steam 切换一次账号试试。";
  } else if (info.fixedDone) {
    cls = "ok";
    icon = "✅";
    title = "已启用固定 IP 加速";
    desc =
      "当前是固定 IP 模式。如果切换账号时仍要等 30 秒，建议在第 2 步点一下“改用一键加速（Fast-Fail）”。";
  } else if (info.anyConfigured) {
    const miss = [];
    if (!info.isFastFail) miss.push("快速通道规则（hosts）");
    if (!info.wsAll) miss.push("启动参数 -websocket");
    if (!info.cmCleared) miss.push("切换账号加速（UDP 缓存）");
    cls = "warn";
    icon = "⚠️";
    title = "还差一步：加速还没完整开启";
    desc = `还缺少：${miss.join("、")}。点第 2 步的按钮可以一键补齐（会自动备份，随时可恢复）。`;
  } else {
    cls = "info";
    icon = "🚀";
    title = "Steam 还没有加速";
    desc =
      "按下面 3 步操作：第 1 步自动检查，第 2 步点一下“立即一键加速”，第 3 步重启 Steam 验证。全程约 1 分钟，所有修改都会先备份。";
  }

  root.className = `banner ${cls}`;
  root.innerHTML = `
    <div class="b-icon">${icon}</div>
    <div>
      <p class="b-title">${esc(title)}</p>
      <p class="b-desc">${esc(desc)}</p>
    </div>`;
}

// ---------------------------------------------------------------------------
// 渲染：第 1 步 检查状态
// ---------------------------------------------------------------------------

function checkItem(cls, icon, title, value) {
  return `
    <div class="check-item">
      <div class="c-icon ${cls}">${icon}</div>
      <div class="c-main">
        <div class="c-title">${esc(title)}</div>
        <div class="c-value">${esc(value)}</div>
      </div>
    </div>`;
}

function renderStep1(info) {
  const s = state.snapshot;
  const card = $("step1");
  const body = $("step1Body");
  const stateEl = $("step1State");
  if (!s) {
    body.innerHTML = "";
    return;
  }

  const items = [];

  if (s.steamRoot) {
    items.push(
      checkItem(
        "ok",
        "✓",
        "Steam 已找到",
        `${s.steamRoot}${s.steamRunning ? " · 正在运行" : " · 未运行"}`
      )
    );
  } else {
    items.push(checkItem("err", "✗", "没有找到 Steam", "请确认这台电脑已安装 Steam"));
  }

  if (s.hostsMode === "failfast") {
    items.push(
      checkItem(
        "ok",
        "✓",
        "快速通道规则（hosts）",
        "已开启（Fast-Fail：api.steampowered.com → 127.0.0.1）"
      )
    );
  } else if (s.hostsMode === "fixed") {
    items.push(
      checkItem("ok", "✓", "网络规则（hosts）", `固定 IP 模式：${(s.hostsIps || []).join(", ")}`)
    );
  } else {
    items.push(checkItem("warn", "!", "快速通道规则（hosts）", "未设置，第 2 步会自动开启"));
  }

  if (info.total > 0 && info.wsAll) {
    items.push(
      checkItem(
        "ok",
        "✓",
        "Steam 启动参数 -websocket",
        `${s.wsReady}/${info.total} 个入口已设置（快捷方式 + 开机启动项）`
      )
    );
  } else if (info.total > 0) {
    items.push(
      checkItem(
        "warn",
        "!",
        "Steam 启动参数 -websocket",
        `只有 ${s.wsReady}/${info.total} 个入口已设置，第 2 步会自动补齐`
      )
    );
  } else {
    items.push(
      checkItem(
        "warn",
        "!",
        "Steam 启动参数 -websocket",
        "没有找到桌面 / 开始菜单的 Steam 快捷方式，也没有开机启动项；第 2 步无法自动加参数"
      )
    );
  }

  if (info.cmCleared) {
    items.push(
      checkItem(
        "ok",
        "✓",
        "切换账号加速（UDP 缓存已清空）",
        "已开启：重连 / 切换账号会直接走 WebSocket，不用等 30 秒"
      )
    );
  } else {
    items.push(
      checkItem(
        "warn",
        "!",
        "切换账号加速（UDP 缓存已清空）",
        "未开启：切换账号仍可能随机走 UDP 并等 30 秒，第 2 步会自动开启"
      )
    );
  }

  if (s.chooser === 0) {
    items.push(
      checkItem("ok", "✓", "Steam 账号选择窗口", "已关闭：启动时会自动登录上次使用的账号")
    );
  } else if (s.chooser === null || s.chooser === undefined) {
    items.push(
      checkItem(
        "warn",
        "!",
        "Steam 账号选择窗口",
        "未检测到该设置；多账号时每次启动可能会停在选择窗口等待点击"
      )
    );
  } else {
    items.push(
      checkItem(
        "warn",
        "!",
        "Steam 账号选择窗口",
        `仍开启：多账号时每次启动会停在“谁要玩游戏？”等你点击。可在 Steam 设置 → 账户 中取消勾选“每次启动 Steam 时询问要使用哪个账户”`
      )
    );
  }

  body.innerHTML = items.join("");

  if (s.steamRoot) {
    stateEl.className = "step-state ok";
    stateEl.textContent = "已检查 ✓";
    card.className = "step-card done";
  } else {
    stateEl.className = "step-state warn";
    stateEl.textContent = "需要处理";
    card.className = "step-card active";
  }
}

// ---------------------------------------------------------------------------
// 渲染：第 2 步 开启加速
// ---------------------------------------------------------------------------

function btnWithBusy(act, html) {
  if (state.busy && state.busyAction === act) {
    return `<span class="spinner"></span> ${esc(state.busyLabel)}`;
  }
  return html;
}

function renderStep2(info) {
  const s = state.snapshot;
  const card = $("step2");
  const desc = $("step2Desc");
  const actions = $("step2Actions");
  const hint = $("step2Hint");
  const stateEl = $("step2State");
  if (!s) {
    actions.innerHTML = "";
    return;
  }

  const dis = state.busy ? "disabled" : "";
  const quickfixLabel = btnWithBusy("quickfix", "立即一键加速");
  const quickfixLabelSmall = btnWithBusy("quickfix", "重新应用加速设置");
  const restoreBtn = `<button class="btn ghost" data-act="restore" ${dis}>${btnWithBusy(
    "restore",
    "恢复原状"
  )}</button>`;

  if (!s.steamRoot) {
    stateEl.className = "step-state warn";
    stateEl.textContent = "等待中";
    desc.textContent = "先确认电脑上安装了 Steam（见第 1 步），再回来开启加速。";
    actions.innerHTML = "";
    hint.textContent = "";
    card.className = "step-card";
    return;
  }

  if (info.fully) {
    stateEl.className = "step-state ok";
    stateEl.textContent = "已完成 ✓";
    desc.textContent =
      "加速已经开启：网络规则、启动参数和切换账号加速都已设置好，不需要重复操作。如果以后换了快捷方式或怀疑失效了，可以点“重新应用加速设置”修复。";
    actions.innerHTML = `<button class="btn" data-act="quickfix" ${dis}>${quickfixLabelSmall}</button>${restoreBtn}`;
    hint.textContent =
      "“恢复原状”会移除 hosts 规则、还原快捷方式参数，并把 UDP CM 缓存还原（都会先自动备份）。";
    card.className = "step-card done";
    return;
  }

  card.className = "step-card active";
  stateEl.className = "step-state info";
  stateEl.textContent = "当前步骤";

  if (info.fixedDone) {
    desc.textContent =
      "当前是固定 IP 模式，适合 Steam 联网接口能正常访问的网络。如果你经常在 Steam 里切换账号、切换后要等 30 秒，建议改用一键加速（Fast-Fail）。";
    actions.innerHTML = `<button class="btn primary big" data-act="quickfix" ${dis}>${btnWithBusy(
      "quickfix",
      "改用一键加速（推荐）"
    )}</button>${restoreBtn}`;
    hint.textContent =
      "会先把 hosts 改为一键加速（Fast-Fail），同时补齐 -websocket 并清空 UDP 缓存；修改前都会自动备份。";
    return;
  }

  desc.textContent = info.anyConfigured
    ? "检测到已经设置了一部分，但还没有完整开启。点下面的大按钮会自动补齐缺少的部分，所有修改都会先备份，不用担心。"
    : "不需要懂技术：点一下下面的大按钮，应用会自动完成 3 件事——① 让 Steam 启动时不再卡在联网检查；② 给 Steam 图标加上 -websocket 快速通道参数；③ 让切换账号 / 重连也直接走快速通道。所有修改都会先自动备份，可以随时点“恢复原状”撤销。";

  actions.innerHTML = `<button class="btn primary big" data-act="quickfix" ${dis}>${quickfixLabel}</button>${
    info.anyConfigured ? restoreBtn : ""
  }`;

  hint.textContent =
    "点击后会弹出一次系统确认框（UAC，问你是否允许修改），点“是”即可。" +
    (s.steamRunning ? "（Steam 正开着，应用时会自动关闭 Steam，完成后到第 3 步重新启动。）" : "");
}

// ---------------------------------------------------------------------------
// 渲染：第 3 步 重启验证
// ---------------------------------------------------------------------------

function renderStep3(info) {
  const s = state.snapshot;
  const card = $("step3");
  const stateEl = $("step3State");
  const result = $("lastResult");
  if (!s) {
    result.innerHTML = "";
    return;
  }

  if (state.lastRestart) {
    const sec = state.lastRestart.seconds;
    const good = sec < 10;
    stateEl.className = `step-state ${good ? "ok" : "warn"}`;
    stateEl.textContent = `本次 ${sec.toFixed(2)} 秒`;
    result.innerHTML = `
      <div class="result-box ok">
        <div><span class="r-big">${esc(sec.toFixed(2))} 秒</span>本次 Steam 启动耗时${
          good ? "，很快！" : "，仍然偏慢，可以稍等再测一次，或展开下方“详细诊断”看看原因。"
        }</div>
        <div class="muted small" style="margin-top:4px">
          记录于 ${esc(state.lastRestart.at)} · 现在可以打开 Steam，点右下角头像 → 切换账户，选择另一个账号试试，应该几秒内就能进入。
        </div>
      </div>`;
  } else if (s.startup && s.startup.exists && s.startup.values.length > 0) {
    const good = s.startup.median < 10;
    stateEl.className = `step-state ${good ? "ok" : "warn"}`;
    stateEl.textContent = `最近中位数 ${s.startup.median} 秒`;
    result.innerHTML = `
      <div class="result-box">
        历史启动耗时（最近 ${esc(s.startup.values.length)} 次）：中位数 <b>${esc(
          s.startup.median
        )} 秒</b>，最大 ${esc(s.startup.max)} 秒，≥30 秒 ${esc(s.startup.slow)} 次。
        点击上方“重启 Steam 并测速”可以测这一次的启动耗时。
      </div>`;
  } else {
    stateEl.className = "step-state";
    stateEl.textContent = "尚未测试";
    result.innerHTML = `<div class="result-box">还没有启动耗时记录。点击上方“重启 Steam 并测速”，完成后这里会显示本次耗时。</div>`;
  }

  card.className = info.done ? "step-card active" : "step-card";
}

// ---------------------------------------------------------------------------
// 渲染：线路测试（高级）
// ---------------------------------------------------------------------------

function renderProbe() {
  const box = $("probeArea");
  const btnFixed = $("btnApplyFixed");
  const hint = $("applyHint");
  const p = state.probe;
  if (btnFixed) {
    btnFixed.disabled =
      state.busy || !(p && p.selected && p.selected.length > 0);
  }

  if (!p) {
    box.innerHTML =
      '<div class="probe-empty">点击右上角“测试 API 可达性”：将同时使用系统 DNS、公共 DNS 与 DoH 收集候选 IP，并验证 HTTPS 接口是否返回有效的 CM 列表。</div>';
    if (hint) hint.textContent = "";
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
              else if (r.ok) badge = '<span class="tag warn">初测通过 · 复测不稳定</span>';
              else badge = '<span class="tag bad">不可用</span>';
              const detail = !r.ok && r.error ? `<div class="muted small">${esc(r.error)}</div>` : "";
              return `<tr class="${cls}">
                <td>${esc(r.ip)}${detail}</td>
                <td>${esc(r.ms)} ms</td>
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
      hint.textContent = "没有可用的固定 IP，建议直接使用页面顶部的“一键加速（Fast-Fail）”。";
    } else {
      hint.textContent = "";
    }
  }
}

// ---------------------------------------------------------------------------
// 渲染：详细诊断（高级）
// ---------------------------------------------------------------------------

function renderDiagnosis() {
  const s = state.snapshot;
  const box = $("diagArea");
  if (!s) {
    box.innerHTML = "";
    return;
  }

  const sections = [];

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

  if (s.cm && s.cm.total > 0) {
    const events = (s.cm.events || [])
      .map(
        (e) =>
          `<tr><td>${esc(e.time)}</td><td>${esc(e.seconds)}s</td><td>${
            e.failed ? '<span class="tag bad">FAIL</span>' : '<span class="tag ok">OK</span>'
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

  const c = s.conn || {};
  const connTotal =
    (c.udpChosen || 0) + (c.wsChosen || 0) + (c.udpTimeouts || 0) + (c.wsTimeouts || 0);
  if (connTotal > 0) {
    sections.push(`
      <div class="diag-section">
        <div class="diag-title"><span>CM 连接方式（最近 30 天）</span></div>
        <div class="kpis">
          <span class="kpi">选中 UDP <b>${esc(c.udpChosen)}</b> 次（30 秒超时 <b>${esc(c.udpTimeouts)}</b> 次）</span>
          <span class="kpi">选中 WebSocket <b>${esc(c.wsChosen)}</b> 次（超时 <b>${esc(c.wsTimeouts)}</b> 次）</span>
        </div>
        <div class="muted small">选到 UDP 且本机 UDP 27017 不通时，每个地址会多等约 30 秒；加 <code>-websocket</code> 或清空 UDP 缓存可跳过。</div>
      </div>`);
  }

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

// ---------------------------------------------------------------------------
// 忙碌状态与统一渲染
// ---------------------------------------------------------------------------

function applyBusyState() {
  const map = {
    btnRestart: "restart",
    btnRefresh: "refresh",
    btnProbe: "probe",
    btnApplyFixed: "applyFixed",
  };
  for (const [id, key] of Object.entries(map)) {
    const b = $(id);
    if (!b) continue;
    const label = b.dataset.label || b.dataset.busyDefault || "";
    if (state.busy && state.busyAction === key) {
      b.innerHTML = `<span class="spinner"></span> ${esc(state.busyLabel)}`;
    } else {
      b.innerHTML = label;
    }
    b.disabled = state.busy;
  }
  const fixed = $("btnApplyFixed");
  if (fixed) {
    fixed.disabled =
      state.busy || !(state.probe && state.probe.selected && state.probe.selected.length > 0);
  }
  const chk = $("chkWs");
  if (chk) chk.disabled = state.busy;
  const openBtn = $("btnOpenData");
  if (openBtn) openBtn.disabled = state.busy;
}

function renderAll() {
  const info = analyze(state.snapshot);
  renderHeader();
  renderBanner(info);
  renderStep1(info);
  renderStep2(info);
  renderStep3(info);
  renderProbe();
  renderDiagnosis();
  applyBusyState();
}

async function runAction(key, label, fn) {
  if (state.busy) return;
  state.busy = true;
  state.busyAction = key;
  state.busyLabel = label;
  renderAll();
  try {
    await fn();
  } catch (e) {
    const msg = errText(e);
    toast(msg, "err", 6500);
    addLog("err", msg);
  } finally {
    state.busy = false;
    state.busyAction = null;
    state.busyLabel = "";
    renderAll();
  }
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

async function doQuickAccelerate() {
  const s = state.snapshot;
  if (!s || !s.steamRoot) {
    toast("未找到 Steam，无法开启加速。", "warn");
    return;
  }
  const running = s.steamRunning;
  const ok = await confirmDialog(
    "开启一键加速",
    `应用会自动完成以下设置：\n\n1. 修改 hosts：让 Steam 启动时不再卡在联网检查（Fast-Fail）\n2. 给 Steam 桌面 / 开始菜单快捷方式和开机启动项追加 -websocket\n3. 清空缓存的 UDP 节点，让切换账号 / 重连也直接走快速通道\n\n所有修改都会先自动备份，之后可随时点“恢复原状”撤销。\n${
      running ? "\nSteam 正在运行，应用时会先自动关闭 Steam，完成后请到第 3 步重新启动。\n" : ""
    }\n需要管理员权限，将弹出系统确认框（UAC），请点“是”。`,
    "立即加速"
  );
  if (!ok) return;

  await runAction("quickfix", "正在开启加速...", async () => {
    addLog("step", "开始一键加速（Fast-Fail + -websocket + 清空 UDP CM 缓存）...");
    const res = await invoke("apply_fastfail", { patchWebsocket: true });
    appendResultLogs(res);
    toast(
      res.ok ? "加速已开启！请到第 3 步重启 Steam 验证。" : res.message || "操作未成功",
      res.ok ? "ok" : "warn",
      6500
    );
    await loadSnapshot();
  });
}

async function doRestore() {
  const ok = await confirmDialog(
    "恢复原状",
    "确定要恢复原状吗？将会：\n\n• 移除 hosts 中由本工具写入的快速通道规则\n• 还原 Steam 快捷方式和开机启动项的 -websocket 参数（如有）\n• 还原清空过的 UDP CM 缓存\n\n修改前仍会自动备份；若 Steam 正在运行会先自动关闭。\n需要管理员权限，将弹出系统确认框（UAC）。",
    "恢复原状"
  );
  if (!ok) return;

  await runAction("restore", "正在恢复原状...", async () => {
    addLog("step", "恢复原状：移除 hosts 规则并还原启动参数与 UDP CM 缓存...");
    const res = await invoke("restore_default");
    appendResultLogs(res);
    toast(res.message, res.ok ? "ok" : "warn", 6000);
    await loadSnapshot();
  });
}

async function doRestartSteam() {
  const s = state.snapshot;
  if (!s || !s.steamRoot) {
    toast("未找到 Steam，无法重启。", "warn");
    return;
  }
  const websocket = $("chkWs").checked;
  const ok = await confirmDialog(
    "重启 Steam 并测速",
    `将关闭正在运行的 Steam（如果开着），然后${
      websocket ? "带 -websocket 参数" : ""
    }重新启动并等待启动完成，最多约 4 分钟。\n\n期间请不要手动操作，完成后会显示本次启动耗时。`,
    "开始"
  );
  if (!ok) return;

  await runAction("restart", "等待 Steam 启动完成...", async () => {
    addLog("step", `重启 Steam 并测量启动耗时（-websocket ${websocket ? "开启" : "关闭"}）...`);
    const seconds = await invoke("restart_steam", { websocket });
    if (seconds !== null && seconds !== undefined) {
      const v = Number(seconds);
      state.lastRestart = { seconds: v, at: nowTime() };
      const msg = `本次 Steam 启动耗时：${v.toFixed(2)} 秒`;
      addLog("ok", msg);
      toast(msg, "ok", 6000);
    } else {
      state.lastRestart = null;
      const msg = "未在 240 秒内检测到启动完成（可能需要手动登录）；登录后点“刷新状态”即可看到记录。";
      addLog("warn", msg);
      toast(msg, "warn", 6500);
    }
    await loadSnapshot();
  });
}

async function doProbe() {
  await runAction("probe", "测试中...", async () => {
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

  await runAction("applyFixed", "应用中...", async () => {
    addLog("step", `应用固定 IP：${p.selected.join(", ")}${patchWs ? "（同时补齐 -websocket）" : ""}`);
    const res = await invoke("apply_fixed", { ips: p.selected, patchWebsocket: patchWs });
    appendResultLogs(res);
    toast(res.message, res.ok ? "ok" : "warn", 6000);
    await loadSnapshot();
  });
}

async function doRefresh() {
  await runAction("refresh", "检测中...", async () => {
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
  for (const id of ["btnRefresh", "btnRestart", "btnProbe", "btnApplyFixed", "btnOpenData"]) {
    const b = $(id);
    if (b) b.dataset.label = b.innerHTML;
  }
  $("btnRefresh").addEventListener("click", doRefresh);
  $("btnRestart").addEventListener("click", doRestartSteam);
  $("btnProbe").addEventListener("click", doProbe);
  $("btnApplyFixed").addEventListener("click", doApplyFixed);
  $("btnOpenData").addEventListener("click", doOpenDataDir);
  $("chkWs").addEventListener("change", () => {
    /* 仅影响下一次操作 */
  });
  $("step2Actions").addEventListener("click", (ev) => {
    const act = ev.target.closest("[data-act]")?.dataset.act;
    if (act === "quickfix") doQuickAccelerate();
    if (act === "restore") doRestore();
  });
}

async function init() {
  bind();
  renderEventLog();
  renderAll();
  try {
    await loadSnapshot();
    addLog("info", "已载入当前状态");
  } catch (e) {
    const msg = `读取当前状态失败：${errText(e)}`;
    toast(msg, "err", 6500);
    addLog("err", msg);
  }
  renderAll();
}

window.addEventListener("DOMContentLoaded", init);
