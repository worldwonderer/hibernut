// hibernut local Butler UI. Plain JS, zero build step.
// Security invariant: every untrusted string goes through textContent / createTextNode
// or Canvas 2D fillText — DOM markup injection APIs are strictly forbidden.
"use strict";

if (window.__HIBERNUT_DESKTOP__) {
  document.documentElement.classList.add("native", String(window.__HIBERNUT_DESKTOP__));
}

const PAGES = new Set(["home", "find", "usage", "settings"]);
function normPage(raw) {
  const p = String(raw || "").replace(/^#/, "");
  if (p === "memory" || p === "sessions") return "find";
  return PAGES.has(p) ? p : "home";
}
function hashPage() {
  const raw = location.hash.slice(1);
  const p = normPage(raw);
  if (raw === "memory" || raw === "sessions") {
    history.replaceState(null, "", "#find");
  }
  return p;
}

const S = {
  page: hashPage(),
  lang: (navigator.language || "").toLowerCase().startsWith("zh") ? "zh" : "en",
  ov: null,
  volumes: null,
  onboardFolderOpen: false,
  onboardPath: "",
  limit: 80,
  device: "",
  open: "",
  moreOpen: "",
  mode: "idle",
  detail: null,
  ver: "",
  woken: null, // { key, title, agent, cmd, alreadyLocal }
  settings: null,
  devices: [],
  requests: [],
  adv: false,
  addDest: "",
  pickedPath: "",
  keyShown: null,
  job: null,
  update: null,
  checkingUpdate: false,
  heroQ: "",
  find: {
    q: "",
    agent: "",
    state: "all", // "all" | "on_hand" | "put_away"
    neighbors: 1,
    limit: 24,
    res: null,
    loading: false,
    error: "",
    ctxOpen: {},
  },
  mem: {
    status: null,
  },
  use: {
    range: "30d",
    agent: "",
    session: null,
    by: "model",
    data: null,
    stale: false,
    model: "",
    sort: "newest",
    limit: 50,
    reqs: null,
    open: "",
    at: -1,
    error: "",
  },
  share: {
    theme: typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark",
    range: "30d",
    cache: {},
    loading: false,
  },
  segPos: {},
  lastPage: null,
  dlg: null,
};

// ------------------------------------------------------------------- i18n
const L = (zh, en) => (S.lang === "zh" ? zh : en);
const AG = {
  claude: { name: "Claude Code", mark: "C", color: "#D97757" },
  codex: { name: "Codex", mark: ">", color: "#6E6E77" },
  agy: { name: "Antigravity", mark: "A", color: "#4A7DEB" },
};

const isPutAway = (st, item) => {
  if (item && typeof item.is_put_away === "boolean") return item.is_put_away;
  return Boolean(st && st !== "local");
};
const stateLabel = (st, item) => (isPutAway(st, item) ? L("收起来了", "Put away") : L("在手边", "On hand"));
const stateClass = (st, item) => "status " + (isPutAway(st, item) ? "st-archived" : "st-local");

const rootLabel = (r) => ({
  claude: "Claude Code",
  codex: "Codex",
  "agy-cli": L("Antigravity 命令行", "Antigravity CLI"),
  "agy-ide": L("Antigravity 应用", "Antigravity app"),
}[r.label] || r.label);
const kindLabel = (k) => ({ 文件夹: L("文件夹", "Folder"), 对象存储: L("对象存储", "Object storage") }[k] || k);
const n = (x) => Number(x || 0).toLocaleString(S.lang === "zh" ? "zh-CN" : "en-US");
const sessionsN = (x) => L(`${n(x)} 个会话`, `${n(x)} session${Number(x) === 1 ? "" : "s"}`);

// ---------------------------------------------------------------- helpers
function el(tag, attrs, ...kids) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") node.className = v;
    else if (k.startsWith("on")) node.addEventListener(k.slice(2), v);
    else if (k === "style") node.style.cssText = v;
    else if (k === "checked" || k === "disabled" || k === "selected" || k === "open" || k === "hidden") node[k] = Boolean(v);
    else if (k === "value" && (tag === "input" || tag === "textarea" || tag === "select")) node.value = String(v);
    else node.setAttribute(k, v === true ? "" : String(v));
  }
  for (const c of kids.flat(Infinity)) {
    if (c == null || c === false) continue;
    node.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return node;
}
const h = el;
const $ = (id) => document.getElementById(id);

async function api(path, opts = {}) {
  const hasBody = opts.body !== undefined;
  const r = await fetch(path, {
    method: opts.method || (hasBody ? "POST" : "GET"),
    headers: hasBody ? { "content-type": "application/json" } : {},
    body: hasBody ? JSON.stringify(opts.body) : undefined,
    credentials: "same-origin",
  });
  const t = await r.text();
  let j;
  try { j = JSON.parse(t); } catch { j = t; }
  if (!r.ok) throw new Error((j && j.error) || t || r.statusText);
  return j;
}

function bytes(v) {
  const num = Number(v || 0);
  if (!num || num <= 0) return "0 B";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let val = num;
  let i = 0;
  while (val >= 1000 && i < u.length - 1) { val /= 1000; i++; }
  return (i === 0 ? Math.round(val) : val.toFixed(val >= 100 ? 0 : 1)) + " " + u[i];
}

function fmtTok(v) {
  const num = Number(v || 0);
  if (!num) return "0";
  if (num < 1e4) return n(num);
  const [d, u] = num < 999950 ? [1e3, "K"] : num < 999950000 ? [1e6, "M"] : [1e9, "B"];
  return (num / d).toFixed(1) + u;
}
const count = fmtTok;

function fmtUsd(s) {
  if (typeof s === "number") {
    if (s > 0 && s < 0.01) return "<$0.01";
    return "$" + s.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  }
  if (!s) return "$0.00";
  const calls = Number(s.calls || 0);
  const unpriced = Number(s.unpriced_calls || 0);
  const cost = Number(s.cost || 0);
  if (calls > 0 && unpriced === calls && cost === 0) return "—";
  if (cost > 0 && cost < 0.01) return unpriced ? ">$0" : "<$0.01";
  return (unpriced ? "≥$" : "$") + cost.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}
const money = fmtUsd;

function ago(ms) {
  if (!ms) return L("从未", "never");
  const d = (Date.now() - ms) / 1000;
  if (d < 60) return L("刚刚", "just now");
  if (d < 3600) return L(`${Math.floor(d / 60)} 分钟前`, `${Math.floor(d / 60)}m ago`);
  if (d < 86400) return L(`${Math.floor(d / 3600)} 小时前`, `${Math.floor(d / 3600)}h ago`);
  if (d < 172800) return L("昨天", "yesterday");
  return L(`${Math.floor(d / 86400)} 天前`, `${Math.floor(d / 86400)}d ago`);
}

function when(ms) {
  const d = new Date(ms);
  const p = (x) => String(x).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function svg(size, kids, vb, sw) {
  const NS = "http://www.w3.org/2000/svg";
  const node = document.createElementNS(NS, "svg");
  const a = {
    width: size,
    height: size,
    viewBox: vb || `0 0 ${size} ${size}`,
    fill: "none",
    stroke: "currentColor",
    "stroke-width": sw || 1.5,
    "stroke-linecap": "round",
    "stroke-linejoin": "round",
    "aria-hidden": "true",
  };
  for (const [k, v] of Object.entries(a)) node.setAttribute(k, String(v));
  for (const [tag, at] of kids) {
    const c = document.createElementNS(NS, tag);
    for (const [k, v] of Object.entries(at)) c.setAttribute(k, String(v));
    node.append(c);
  }
  return node;
}

const IC = {
  chev: () => svg(12, [["path", { d: "M4.5 2.5 8 6l-3.5 3.5" }]]),
  ok: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "m5.4 8.2 1.8 1.8 3.4-3.7" }]]),
  err: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "M8 4.9v3.6" }], ["path", { d: "M8 11h.01", "stroke-width": 2 }]]),
  info: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "M8 7.4v3.7" }], ["path", { d: "M8 5h.01", "stroke-width": 2 }]]),
  warn: () => svg(16, [["path", { d: "M8 2.6 14.2 13H1.8L8 2.6Z" }], ["path", { d: "M8 6.6v2.9" }], ["path", { d: "M8 11.4h.01", "stroke-width": 2 }]]),
  chart: () => svg(18, [["path", { d: "M3 15h12M5.5 12V8.8M9 12V3.8M12.5 12V6.2" }]], "0 0 18 18"),
  list: () => svg(20, [["path", { d: "M4 5.5h12M4 10h12M4 14.5h8" }]], "0 0 20 20"),
  search: () => svg(20, [["circle", { cx: 9, cy: 9, r: 5.25 }], ["path", { d: "m13 13 3.5 3.5" }]], "0 0 20 20"),
  plug: () => svg(20, [["path", { d: "M7 3v4M13 3v4M5 7h10v3a5 5 0 0 1-10 0V7Z" }], ["path", { d: "M10 15v2.5" }]], "0 0 20 20"),
  memory: () => svg(18, [["path", { d: "M4 2.5h10A1.5 1.5 0 0 1 15.5 4v10a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 14V4A1.5 1.5 0 0 1 4 2.5Z" }], ["path", { d: "M6.8 2.5v5.8L9 6.7l2.2 1.6V2.5" }]], "0 0 18 18"),
  spark: () => svg(16, [["path", { d: "M8 2c.45 2.8 1.4 3.75 4.2 4.2-2.8.45-3.75 1.4-4.2 4.2-.45-2.8-1.4-3.75-4.2-4.2 2.8-.45 3.75-1.4 4.2-4.2Z" }], ["path", { d: "M12.6 10.5c.2 1.2.6 1.6 1.8 1.8-1.2.2-1.6.6-1.8 1.8-.2-1.2-.6-1.6-1.8-1.8 1.2-.2 1.6-.6 1.8-1.8Z" }]], "0 0 16 16"),
  folder: () => svg(18, [["path", { d: "M2.5 5A1.5 1.5 0 0 1 4 3.5h3.2l1.6 1.8H14A1.5 1.5 0 0 1 15.5 6.8v6.7A1.5 1.5 0 0 1 14 15H4a1.5 1.5 0 0 1-1.5-1.5V5Z" }]], "0 0 18 18"),
  dots: () => svg(16, [["circle", { cx: 3.5, cy: 8, r: 1, fill: "currentColor", stroke: "none" }], ["circle", { cx: 8, cy: 8, r: 1, fill: "currentColor", stroke: "none" }], ["circle", { cx: 12.5, cy: 8, r: 1, fill: "currentColor", stroke: "none" }]]),
  close: () => svg(15, [["path", { d: "M4 4l7 7M11 4l-7 7" }]], "0 0 15 15"),
};
const chev = () => { const c = IC.chev(); c.classList.add("ch"); return c; };
const stop = (f) => (e) => { e.stopPropagation(); f(e); };

function toast(msg, kind) {
  kind = kind || (/^(失败|Failed|备份出错|Backup failed)/.test(String(msg)) ? "err" : "ok");
  const host = $("toasts");
  const t = h("div", { class: "toast " + kind, role: kind === "err" ? "alert" : "status" }, IC[kind](), h("span", {}, msg));
  clearTimeout(toast.timer);
  host.replaceChildren(t);
  toast.timer = setTimeout(() => {
    t.classList.add("out");
    setTimeout(() => t.remove(), 160);
  }, 4500);
}

function closeActiveDialog(val) {
  if (S.dlg && S.dlg.close) S.dlg.close(val);
}

function openModal(dialogEl, onCancel) {
  closeActiveDialog(false);
  const prev = document.activeElement;
  let closed = false;
  const close = (val) => {
    if (closed) return;
    closed = true;
    if (S.dlg && S.dlg.el === modal) S.dlg = null;
    modal.classList.add("closing");
    setTimeout(() => modal.remove(), 140);
    if (prev && prev.focus && document.contains(prev)) prev.focus({ preventScroll: true });
    if (onCancel) onCancel(val);
  };
  const modal = h("div", {
    class: "modal",
    onclick: (e) => { if (e.target === modal) close(false); },
  }, h("div", { class: "modal-drag", "data-drag": true }), dialogEl);
  S.dlg = {
    el: modal,
    close,
    cancel: () => close(false),
    ok: () => {
      const def = dialogEl.querySelector("[data-dlg-ok]");
      if (def && !def.disabled) def.click();
    },
  };
  $("dialog-host").append(modal);
  return { modal, close };
}

function ask({ title, body, extra = null, ok, cancel = L("取消", "Cancel"), danger = false, ghostDanger = false }) {
  return new Promise((resolve) => {
    let ctl;
    const okCls = "btn" + (danger ? " danger" : ghostDanger ? " ghost danger" : "");
    const okB = h("button", { type: "button", class: okCls, "data-dlg-ok": "1", onclick: () => ctl.close(true) }, ok);
    const noB = h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, cancel);
    const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
      h("h2", { id: "dlg-title" }, title),
      body ? h("p", {}, body) : null,
      extra,
      h("div", { class: "actions" }, noB, okB));
    ctl = openModal(dlg, (v) => resolve(Boolean(v)));
    okB.focus({ preventScroll: true });
  });
}

function copy(text, msg) {
  if (!text) return;
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(text).then(
      () => toast(msg || L("已复制到剪贴板", "Copied to clipboard"), "ok"),
      () => toast(text, "info"),
    );
  } else {
    toast(text, "info");
  }
}

function projName(p) {
  if (!p) return "";
  const parts = String(p).split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || p;
}
const tilde = (p) => String(p || "").replace(/^(\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)/, "~");
const hasDest = () => !!(S.ov && S.ov.destinations && S.ov.destinations.length);
const destName = () => (hasDest() ? S.ov.destinations.map((d) => d.name).join(L("、", ", ")) : "");

// -------------------------------------------------------------- job runner
async function runJob(path, body, onDone) {
  try {
    await api(path, { body: body || {} });
  } catch (e) {
    toast(e.message, "err");
    return;
  }
  pollJob(onDone);
}

async function pollJob(onDone) {
  for (;;) {
    let j;
    try { j = await api("/api/job"); } catch { break; }
    S.job = j;
    paintRun();
    if (!j.running) {
      if (onDone) onDone(j);
      break;
    }
    if (S.page === "home") paintFreeProgress();
    if (S.page === "find") loadMemoryStatus(true);
    await new Promise((r) => setTimeout(r, 550));
  }
  await refresh();
}

function jobError(j) {
  if (!j || !j.error) return null;
  try {
    const e = JSON.parse(j.error);
    if (e.path_gone) return { pathGone: e.path_gone };
  } catch {}
  return { msg: j.error };
}

// ------------------------------------------------------------------ chrome
function paintChrome() {
  document.documentElement.lang = S.lang === "zh" ? "zh-CN" : "en";
  const names = {
    home: L("概览", "Overview"),
    find: L("查找", "Find"),
    usage: L("账本", "Usage"),
    settings: L("设置", "Settings"),
  };
  let active = null;
  for (const b of $("tabs").querySelectorAll("button")) {
    const tab = b.dataset.tab;
    const on = tab === S.page;
    b.classList.toggle("on", on);
    b.setAttribute("role", "tab");
    b.setAttribute("aria-selected", String(on));
    b.querySelector("span").textContent = names[tab] || "";
    if (on) active = b;
  }
  $("tabs").setAttribute("aria-label", L("主导航", "Main"));
  $("page-title").textContent = names[S.page] || "";
  document.title = `${names[S.page] || ""} · hibernut`;
  const ind = $("tabs").querySelector(".nav-ind");
  if (active) {
    const first = !ind.style.getPropertyValue("--y");
    if (first) ind.classList.add("still");
    ind.style.setProperty("--y", active.offsetTop + "px");
    if (first) requestAnimationFrame(() => requestAnimationFrame(() => ind.classList.remove("still")));
  }

  const up = S.update;
  const pill = $("update-pill");
  const showUp = !!(up && up.available && !(S.settings && S.settings.check_updates === false));
  pill.hidden = !showUp;
  if (showUp) {
    pill.replaceChildren(
      h("span", {}, L(`有新版本 ${up.latest}`, `hibernut ${up.latest} is out`)),
      h("small", {}, L("点击更新", "Click to update")),
    );
    pill.onclick = openUpdate;
  }

  const bn = $("backup-now");
  bn.hidden = !hasDest();
  bn.dataset.tip = L("立即备份同步", "Back up & sync now");
  bn.setAttribute("aria-label", bn.dataset.tip);
  $("drawer-close").setAttribute("aria-label", L("关闭", "Close"));
  $("drawer-tools-label").textContent = L("显示工具调用", "Show tool calls");

  const tools = $("page-tools");
  if (tools.firstChild) tools.replaceChildren();
}

function paintRun() {
  const j = S.job;
  const o = S.ov;
  const dot = $("run-dot");
  const txt = $("run-text");
  if (j && j.running) {
    dot.className = "dot orange";
    const names = {
      backup: L("正在备份", "Backing up"),
      archive: L("正在收起", "Putting away"),
      wake: L("正在唤醒", "Waking"),
      restore: L("正在唤醒", "Waking"),
      sync: L("正在同步", "Syncing"),
      prune: L("正在清理", "Cleaning up"),
      verify: L("正在校验", "Verifying"),
      request: L("正在执行", "Working"),
      scan: L("正在读取", "Reading"),
      usage: L("正在统计账本", "Counting tokens"),
      upload: L("正在上传", "Uploading"),
      download: L("正在下载", "Downloading"),
      delete: L("正在删除", "Deleting"),
      "memory-enable": L("正在启用向量模型", "Enabling semantic model"),
      "memory-backfill": L("正在建立记忆索引", "Indexing memory"),
      "memory-rebuild": L("正在重建记忆索引", "Rebuilding memory"),
      model: L("正在下载向量模型", "Downloading model"),
      memory: L("正在建立记忆索引", "Indexing memory"),
      backfill: L("正在建立记忆索引", "Indexing memory"),
    };
    if (j.kind === "update") {
      txt.textContent = L("正在下载更新", "Downloading update") + (j.total > 0 ? ` ${Math.round((j.done / j.total) * 100)}%` : "…");
      return;
    }
    const label = (["archive", "delete", "restore", "wake"].includes(j.kind) ? names[j.kind] : names[j.stage] || names[j.kind]) || L("正在处理", "Working");
    txt.textContent = j.total > 0 ? `${label} ${j.done} / ${j.total}` : label + "…";
  } else if (o && o.scanning && o.scanning.running) {
    dot.className = "dot orange";
    if (o.scanning.stage === "usage") {
      txt.textContent = L("正在统计账本", "Counting tokens") + (o.scanning.total > 0 ? ` ${o.scanning.done} / ${o.scanning.total}` : "…");
    } else {
      txt.textContent = o.scanning.total > 0
        ? L(`正在扫描会话 ${o.scanning.done} / ${o.scanning.total}`, `Scanning sessions ${o.scanning.done} / ${o.scanning.total}`)
        : L("正在读取会话…", "Reading sessions…");
    }
  } else if (S.mem.status && S.mem.status.backfill_running) {
    dot.className = "dot orange";
    const ms = S.mem.status;
    txt.textContent = ms.total_sessions > 0
      ? L(`正在索引记忆 ${ms.indexed_sessions} / ${ms.total_sessions}`, `Indexing memory ${ms.indexed_sessions} / ${ms.total_sessions}`)
      : L("正在索引记忆…", "Indexing memory…");
  } else if (o && o.paused) {
    dot.className = "dot gray";
    txt.textContent = L("管家已暂停", "Butler paused");
  } else if (o && o.destinations && o.destinations.length) {
    const err = o.destinations.find((d) => d.error);
    dot.className = err ? "dot red" : o.last_backup ? "dot" : "dot gray";
    txt.textContent = err
      ? L(`${err.name} 出错`, `${err.name} failed`)
      : o.last_backup
        ? L(`已备份 · ${ago(o.last_backup)}`, `Backed up · ${ago(o.last_backup)}`)
        : L("备份已就绪", "Backup ready");
  } else if (o) {
    const autoOn = o.auto_put_away_enabled != null ? o.auto_put_away_enabled : true;
    dot.className = autoOn ? "dot" : "dot gray";
    txt.textContent = autoOn ? L("管家守护中 · 本机模式", "Butler active · Local") : L("本机模式", "Local mode");
  }
}

// --------------------------------------------------------------- Overview (Action 1 & Action 2)
function ensureVolumesLoaded() {
  if (S.volumes !== null) return;
  S.volumes = [];
  api("/api/volumes").then((vs) => {
    S.volumes = Array.isArray(vs) ? vs : [];
    if (S.page === "home" && S.ov && isOnboardingNeeded(S.ov)) paint();
  }).catch(() => {});
}

function isOnboardingNeeded(o) {
  if (!o) return false;
  if (typeof o.onboarding_needed === "boolean") return o.onboarding_needed;
  return !(o.destinations && o.destinations.length) && !o.onboarding_done;
}

async function skipOnboarding() {
  if (S.ov) {
    S.ov.onboarding_needed = false;
    S.ov.onboarding_done = true;
    paint();
  }
  try {
    await api("/api/settings", { body: { key: "onboarding_done", value: true } });
    await refresh();
  } catch (e) {
    toast(e.message, "err");
  }
}

async function completeOnboardingFolder(folderPath, customName) {
  const clean = String(folderPath || "").trim();
  if (!clean) {
    toast(L("请选择或输入完整的文件夹路径", "Choose or enter an absolute folder path"), "info");
    return;
  }
  try {
    const r = await api("/api/destinations", { body: { type: "folder", path: clean, name: customName || null } });
    await api("/api/settings", { body: { key: "onboarding_done", value: true } }).catch(() => {});
    S.onboardFolderOpen = false;
    S.onboardPath = "";
    toast(
      r.joined
        ? L("已连接已有备份，正在同步会话…", "Connected existing backup. Syncing sessions…")
        : L("已设好备份位置，正在首次加密备份…", "Backup location saved. Running first encrypted backup…"),
      "ok",
    );
    runJob("/api/backup", {}, (j) => {
      if (j.error) toast(L("备份出错：", "Backup failed: ") + j.error, "err");
      else toast(L("首次加密备份完成", "First encrypted backup complete"), "ok");
    });
  } catch (e) {
    toast(e.message, "err");
  }
}

function onboardingCard(o) {
  if (!isOnboardingNeeded(o)) return null;
  ensureVolumesLoaded();
  const vols = S.volumes || [];
  const pickFolder = async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    try {
      const r = await api("/api/pick-folder", { body: {} });
      if (r && r.path) {
        await completeOnboardingFolder(r.path);
      } else {
        S.onboardFolderOpen = true;
        paint();
      }
    } catch {
      S.onboardFolderOpen = true;
      paint();
    }
    btn.disabled = false;
  };

  let inlineRow = null;
  if (S.onboardFolderOpen) {
    const inp = h("input", {
      type: "text",
      id: "onboard-path-input",
      value: S.onboardPath,
      placeholder: L("输入或粘贴备份文件夹绝对路径，如 /Volumes/Drive/hibernut", "Paste absolute backup folder path, e.g. /Volumes/Drive/hibernut"),
      autocomplete: "off",
      oninput: (e) => { S.onboardPath = e.target.value; },
      onkeydown: (e) => { if (e.key === "Enter") { e.preventDefault(); completeOnboardingFolder(inp.value); } },
    });
    inlineRow = h("div", { class: "onboard-inline" },
      inp,
      h("button", { type: "button", class: "btn sm", onclick: () => completeOnboardingFolder(inp.value) }, L("确定添加", "Use folder")),
      h("button", { type: "button", class: "btn quiet sm muted", onclick: () => { go("settings", { addDest: "webdav" }); } }, L("NAS / S3 / WebDAV…", "NAS / S3 / WebDAV…")));
  }

  return h("section", { class: "card onboard-card", id: "onboarding-card" },
    h("div", { class: "onboard-head" },
      h("div", { class: "onboard-ic" }, IC.folder()),
      h("div", { class: "grow" },
        h("span", { class: "t" }, L("选一个备份位置（可选）", "Choose a backup location (optional)")),
        h("span", { class: "sub" }, L(
          "Hibernut 默认自动收起 30 天未打开的旧会话。添加移动硬盘、NAS 或同步文件夹可跨 Mac 加密同步并彻底释放本机空间；跳过也能直接在本机无感压缩收起。",
          "Hibernut automatically puts away sessions unopened for 30 days. Add a folder or drive for encrypted cross-Mac sync and full space offload — or skip to compress locally out of the box.",
        )))),
    h("div", { class: "onboard-acts" },
      ...vols.map((v) => h("button", {
        type: "button",
        class: "btn ghost sm",
        "data-tip": v.path,
        onclick: () => completeOnboardingFolder(v.path.replace(/\/+$/, "") + "/hibernut", v.name),
      }, `💾 ${v.name}`)),
      h("button", { type: "button", class: "btn ghost", id: "onboarding-pick", onclick: pickFolder }, L("选择文件夹…", "Choose folder…")),
      h("button", { type: "button", class: "btn", id: "onboarding-skip", onclick: skipOnboarding }, L("先只用本机（跳过）", "Skip (use locally)"))),
    inlineRow);
}

function overviewMetrics(o) {
  return {
    putAway: o.put_away_sessions ?? 0,
    freed: o.freed_bytes ?? 0,
    ready: o.put_away_ready_sessions ?? 0,
    readyFreed: o.put_away_ready_freed ?? 0,
    autoOn: o.auto_put_away_enabled != null ? Boolean(o.auto_put_away_enabled) : true,
    autoDays: o.auto_put_away_days || 30,
    onHand: o.here ?? 0,
  };
}

function putAwayOldNow() {
  runJob("/api/archive", {}, (j) => {
    const err = jobError(j);
    if (err) {
      toast(err.msg || L("收起未完成", "Put away didn't finish"), "err");
      return;
    }
    const r = j.result || {};
    const doneCount = Array.isArray(r.archived) ? r.archived.length : 0;
    const skipped = Array.isArray(r.skipped_in_use) ? r.skipped_in_use.length : 0;
    if (doneCount > 0) {
      toast(L(`已收起 ${n(doneCount)} 个旧会话，腾出 ${bytes(r.freed || 0)}`, `Put away ${sessionsN(doneCount)}, freeing ${bytes(r.freed || 0)}`), "ok");
    } else if (skipped > 0) {
      toast(L(`${n(skipped)} 个会话正在使用中，已自动跳过`, `Skipped ${n(skipped)} active session${skipped === 1 ? "" : "s"}`), "info");
    } else {
      toast(L("没有需要收起的旧会话", "No older sessions need putting away"), "ok");
    }
  });
  paint();
}

function butlerReportCard(o) {
  const m = overviewMetrics(o);
  const j = S.job;
  const archiving = !!(j && j.running && j.kind === "archive");

  const headline = m.putAway > 0
    ? L(`已收起 ${n(m.putAway)} 个会话，腾出 ${bytes(m.freed)}，随时可唤醒。`,
        `Put away ${sessionsN(m.putAway)}, freeing ${bytes(m.freed)}. Ready to wake anytime.`)
    : m.onHand > 0
      ? L(`当前 ${n(m.onHand)} 个会话在手边（占 ${bytes(o.local_bytes || 0)}），随时可查找与唤醒。`,
          `${sessionsN(m.onHand)} on hand (${bytes(o.local_bytes || 0)}), indexed and ready anytime.`)
      : L("已收起 0 个会话，腾出 0 B，随时可唤醒。",
          "Put away 0 sessions, freeing 0 B. Ready to wake anytime.");

  const subline = m.putAway > 0 && m.onHand > 0
    ? L(`另有 ${n(m.onHand)} 个近期会话在手边（占 ${bytes(o.local_bytes || 0)}）` + (hasDest() ? ` · 已加密同步至 ${destName()}` : ""),
        `${sessionsN(m.onHand)} recent on hand (${bytes(o.local_bytes || 0)})` + (hasDest() ? ` · synced encrypted to ${destName()}` : ""))
    : hasDest()
      ? L(`备份位置：${destName()}（本地加密后同步）`, `Backup destination: ${destName()} (encrypted locally)`)
      : L("收起后的会话依然支持原话回忆，点一下即可唤醒继续聊。", "Put-away sessions remain searchable verbatim and wake back in one click.");

  const policyBtn = h("button", {
    type: "button",
    class: "policy-pill",
    onclick: () => go("settings"),
  },
  h("span", { class: m.autoOn ? "dot" : "dot gray" }),
  m.autoOn
    ? L(`自动管家已开启 · ${m.autoDays} 天未打开自动收起`, `Auto butler on · ${m.autoDays}d auto put-away`)
    : L("自动收起已关闭 · 去设置", "Auto put-away off · Settings"));

  let readyStrip = null;
  if (archiving) {
    const pct = j && j.total > 0 ? Math.max(5, Math.round((j.done / j.total) * 100)) : 12;
    readyStrip = h("div", { class: "butler-ready" },
      h("span", { class: "grow" },
        h("span", { class: "butler-ready-info" }, L("正在收起旧会话并校验完整性…", "Putting away older sessions safely…")),
        h("div", { class: "bar" }, h("span", { id: "free-bar", style: `width:${pct}%` }))));
  } else if (m.ready > 0) {
    const btnText = m.readyFreed > 0
      ? L(`立即收起 ${n(m.ready)} 个旧会话（预计腾出 ${bytes(m.readyFreed)}）`,
          `Put away ${n(m.ready)} older session${m.ready === 1 ? "" : "s"} (free ~${bytes(m.readyFreed)})`)
      : L(`立即收起 ${n(m.ready)} 个旧会话`,
          `Put away ${n(m.ready)} older session${m.ready === 1 ? "" : "s"}`);
    readyStrip = h("div", { class: "butler-ready" },
      h("span", { class: "butler-ready-info" },
        L(`有 ${sessionsN(m.ready)}超过 ${m.autoDays} 天未打开`, `${sessionsN(m.ready)} unopened for ${m.autoDays}+ days`)),
      h("button", {
        type: "button",
        class: "btn",
        id: "put-away-now",
        disabled: !!(j && j.running),
        onclick: putAwayOldNow,
      }, btnText));
  }

  return h("section", { class: "card butler-card", id: "butler-report" },
    h("div", { class: "butler-top" },
      h("div", { class: "grow" },
        h("div", { class: "butler-headline" }, headline),
        h("div", { class: "butler-sub" }, subline)),
      policyBtn),
    readyStrip);
}

function paintFreeProgress() {
  const j = S.job;
  const bar = $("free-bar");
  if (bar && j && j.total) bar.style.width = Math.max(5, Math.round((j.done / j.total) * 100)) + "%";
}

function jumpToFindWithQuery(raw) {
  const q = String(raw || "").trim();
  S.find.q = q;
  S.heroQ = "";
  if (findSearchInput.el) findSearchInput.el.value = q;
  go("find");
}

function heroMemoryCard(o) {
  const mem = o.memory || S.mem.status;
  const idxSess = mem ? (mem.indexed_sessions || 0) : (o.sessions || 0);
  const totSess = mem ? (mem.total_sessions || o.sessions || idxSess) : (o.sessions || 0);
  const chunks = mem ? (mem.indexed_chunks ?? mem.total_chunks ?? 0) : 0;
  const pending = mem && mem.pending_sessions != null ? mem.pending_sessions : Math.max(0, totSess - idxSess);
  const j = S.job;
  const busy = !!(j && j.running);
  const enabling = busy && j.kind === "memory-enable";
  const indexing = !!(mem && mem.backfill_running) || (busy && typeof j.kind === "string" && j.kind.startsWith("memory-"));

  const badge = h("span", { class: "status " + (mem && mem.model_ready ? "st-local" : "st-remote") },
    mem && mem.model_ready ? L("语义 + 关键词", "Semantic + BM25") : L("关键词就绪", "Keyword ready"));

  let strip = null;
  if (mem && !mem.model_ready) {
    const pct = enabling && j.total > 0 ? Math.max(4, Math.round((j.done / j.total) * 100)) : 0;
    strip = h("div", { class: "hero-strip" },
      h("div", { class: "hero-strip-row" },
        h("span", {}, enabling ? L("正在下载本地双语向量模型…", "Downloading local bilingual model…") : L("启用本地向量模型，解锁跨工具语义回忆", "Enable local vector model for semantic recall")),
        h("button", { type: "button", class: "btn ghost sm", disabled: busy, onclick: enableMemoryModel },
          enabling ? L("下载中…", "Downloading…") : L("启用语义", "Enable"))),
      enabling ? h("div", { class: "bar" + (pct ? "" : " indet"), style: "margin-top:0" }, h("span", { style: pct ? `width:${pct}%` : "" })) : null);
  } else if (mem && (indexing || pending > 0)) {
    const pct = totSess > 0 ? Math.max(4, Math.round((idxSess / totSess) * 100)) : 0;
    strip = h("div", { class: "hero-strip" },
      h("div", { class: "hero-strip-row" },
        h("span", {}, indexing
          ? L(`正在后台建立记忆索引（${n(idxSess)} / ${n(totSess)}）`, `Indexing sessions (${n(idxSess)} / ${n(totSess)})`)
          : L(`还有 ${n(pending)} 个会话待索引`, `${n(pending)} sessions pending index`)),
        !indexing ? h("button", { type: "button", class: "btn ghost sm", disabled: busy, onclick: startMemoryBackfill }, L("立即索引", "Index now")) : null),
      h("div", { class: "bar" + (indexing && !pct ? " indet" : ""), style: "margin-top:0" }, h("span", { style: pct ? `width:${pct}%` : "" })));
  }

  let composing = false;
  const qInp = h("input", {
    type: "search",
    id: "hero-mem-q",
    value: S.heroQ,
    autocomplete: "off",
    spellcheck: "false",
    placeholder: L("搜一句原话、技术决策或报错…", "Recall a decision, error, or exact quote…"),
    "aria-label": L("搜索原话记忆", "Search verbatim memory"),
    oncompositionstart: () => { composing = true; },
    oncompositionend: (e) => { composing = false; S.heroQ = e.target.value; },
    oninput: (e) => { S.heroQ = e.target.value; },
    onkeydown: (e) => {
      if (e.key === "Enter" && !composing && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        jumpToFindWithQuery(qInp.value);
      }
    },
  });

  return h("section", { class: "card hero-card", id: "hero-memory" },
    h("div", { class: "hero-head" },
      h("span", { class: "hero-label" }, IC.memory(), L("记忆", "Memory")),
      badge),
    h("div", { class: "hero-metric" },
      h("div", { class: "hero-num" }, totSess > idxSess ? `${n(idxSess)} / ${n(totSess)}` : n(idxSess)),
      h("div", { class: "hero-sub" }, L(`个可回忆会话 · ${n(chunks)} 段原话片段`, `recallable sessions · ${n(chunks)} verbatim passages`)),
      h("div", { class: "hero-meta" }, L("跨 Claude Code、Codex、Antigravity，在手边与收起来了混排直出", "Searches on-hand and put-away sessions together"))),
    strip,
    h("div", { class: "hero-search" },
      qInp,
      h("button", { type: "button", class: "btn ghost", onclick: () => jumpToFindWithQuery(qInp.value) }, L("查找", "Find"))));
}

function heroLedgerCard(o) {
  const mu = o.month_usage || { tokens: 0, cost: 0, calls: 0, input: 0, output: 0, cache_read: 0, ready: true };
  const tok = mu.tokens != null ? mu.tokens : ((mu.input || 0) + (mu.output || 0));
  const usd = fmtUsd(mu);
  const promptTotal = (mu.input || 0) + (mu.cache_read || 0);
  const hr = promptTotal > 0 ? Math.round(((mu.cache_read || 0) / promptTotal) * 100) + "%" : "—";

  return h("section", { class: "card hero-card", id: "hero-ledger" },
    h("div", { class: "hero-head" },
      h("span", { class: "hero-label" }, IC.chart(), L("本月账本", "This Month's Ledger")),
      h("span", { class: "mem-pill" }, L("近 30 天", "Last 30d"))),
    h("div", { class: "hero-metric" },
      h("div", { class: "hero-num" }, `${fmtTok(tok)} Tokens`),
      h("div", { class: "hero-sub" }, usd === "—"
        ? L("API 标价折算暂无定价记录", "API list-price equiv. unavailable")
        : L(`≈ ${usd} API 标价折算`, `≈ ${usd} API list-price equiv.`)),
      h("div", { class: "hero-meta" }, mu.ready === false
        ? L("正在后台统计会话 Token 账本…", "Counting local token ledger in background…")
        : L(`${n(mu.calls || 0)} 次模型请求 · 缓存命中率 ${hr}`, `${n(mu.calls || 0)} requests · ${hr} cache hit rate`))),
    h("div", { class: "hero-foot" },
      h("button", { type: "button", class: "btn", id: "hero-share-card", onclick: () => openShareModal("30d") }, IC.spark(), L("生成分享卡", "Share card")),
      h("button", { type: "button", class: "btn ghost", id: "hero-open-ledger", onclick: () => go("usage") }, L("查看账本", "Open ledger"))));
}

function home() {
  const o = S.ov;
  if (!o) {
    const sk = () => h("div", { class: "tile" }, h("span", { class: "sk v" }), h("span", { class: "sk l" }), h("span", { class: "sk s" }));
    return [h("section", { class: "card tiles", "aria-busy": "true", "aria-label": L("加载中…", "Loading…") }, sk(), sk(), sk())];
  }
  const out = [requestsBanner()];
  const scanning = o.scanning && o.scanning.running;
  if (o.sessions === 0 && scanning) {
    const t = o.scanning.total;
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "spin" }),
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("正在首次扫描这台电脑上的会话，找到后会陆续显示。", "Scanning sessions on this Mac for the first time — results appear as they're found.")),
        h("div", { class: "bar" + (t > 0 ? "" : " indet") }, h("span", { style: t > 0 ? `width:${Math.max(3, Math.round((o.scanning.done / t) * 100))}%` : "" }))))));
  }

  const ob = onboardingCard(o);
  if (ob) out.push(ob);

  out.push(butlerReportCard(o));
  out.push(h("div", { class: "hero-grid" }, heroMemoryCard(o), heroLedgerCard(o)));

  if (Array.isArray(o.agents) && o.agents.length) {
    out.push(h("span", { class: "label" }, L("各工具会话", "Tools")));
    out.push(h("section", { class: "card" },
      o.agents.map((a) => {
        const ag = AG[a.agent] || AG.claude;
        const onHand = a.here || 0;
        const putAway = a.archived || 0;
        const parts = [];
        if (onHand > 0) parts.push(L(`在手边 ${n(onHand)}（${bytes(a.here_bytes || 0)}）`, `${n(onHand)} on hand (${bytes(a.here_bytes || 0)})`));
        if (putAway > 0) parts.push(L(`收起来了 ${n(putAway)}`, `${n(putAway)} put away`));
        if (!parts.length) parts.push(L("暂无会话", "No sessions yet"));
        return h("div", {
          class: "row click",
          role: "button",
          tabindex: "0",
          onclick: () => { S.find.agent = a.agent; S.find.state = "all"; S.find.q = ""; if (findSearchInput.el) findSearchInput.el.value = ""; go("find"); },
          onkeydown: (e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              S.find.agent = a.agent; S.find.state = "all"; S.find.q = "";
              if (findSearchInput.el) findSearchInput.el.value = "";
              go("find");
            }
          },
        },
        h("span", { class: "mark " + a.agent }, ag.mark),
        h("span", { class: "grow" },
          h("span", { class: "t" }, a.name),
          h("span", { class: "sub" }, parts.join(" · "))),
        h("span", { class: "btn quiet sm" }, L("查找", "Find"), chev()));
      })));
  }

  return out;
}

function requestsBanner() {
  const pending = (S.requests || []).filter((r) => r.status === "pending");
  if (!pending.length) return null;
  return pending.map((r) =>
    h("div", { class: "req" }, IC.warn(),
      h("span", {}, h("strong", {}, L("AI 请求：", "AI request: ")), r.summary),
      h("button", { type: "button", class: "btn sm", onclick: () => decide(r.id, "approve") }, L("同意", "Allow")),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => decide(r.id, "deny") }, L("拒绝", "Deny"))));
}

async function decide(id, action) {
  if (action === "deny") {
    await api(`/api/requests/${id}/deny`, { body: {} });
    toast(L("已拒绝", "Denied"), "info");
    refresh();
    return;
  }
  runJob(`/api/requests/${id}/approve`, {}, (j) =>
    toast(j.error ? L("失败：", "Failed: ") + j.error : (j.result && j.result.result) || L("已完成", "Done"), j.error ? "err" : "ok"));
}

// --------------------------------------------------------------- Action 3: Unified Find (Recall + Sessions + 1-Step Wake + Isolated Delete)
let rowsCache = { items: [], total: 0, loading: true };

function findSearchInput() {
  if (findSearchInput.el) {
    if (findSearchInput.el.value !== S.find.q && document.activeElement !== findSearchInput.el) {
      findSearchInput.el.value = S.find.q;
    }
  } else {
    const inp = h("input", {
      type: "search",
      id: "find-q",
      autocomplete: "off",
      spellcheck: "false",
      value: S.find.q,
    });
    inp.addEventListener("compositionstart", () => { inp.composing = true; });
    inp.addEventListener("compositionend", () => {
      inp.composing = false;
      S.find.q = inp.value;
      clearTimeout(inp.t);
      inp.t = setTimeout(() => triggerFindSearch(), 180);
    });
    inp.addEventListener("input", () => {
      S.find.q = inp.value;
      clearTimeout(inp.t);
      if (!inp.value.trim()) {
        S.find.res = null;
        S.find.error = "";
        S.find.loading = false;
        loadRows();
        paintFindResults();
        return;
      }
      if (!inp.composing) {
        inp.t = setTimeout(() => triggerFindSearch(), 260);
      }
    });
    inp.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !inp.composing && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        clearTimeout(inp.t);
        S.find.q = inp.value;
        triggerFindSearch();
      }
    });
    findSearchInput.el = inp;
  }
  findSearchInput.el.placeholder = L(
    "搜索原话记忆、技术决策、报错解法，或留空浏览全部会话…",
    "Search verbatim memory, decisions, or errors — or leave blank for all sessions…",
  );
  findSearchInput.el.setAttribute("aria-label", findSearchInput.el.placeholder);
  return findSearchInput.el;
}

function triggerFindSearch() {
  if (S.find.q.trim()) runRecall();
  else {
    S.find.res = null;
    S.find.error = "";
    S.find.loading = false;
    loadRows();
    paintFindResults();
  }
}

async function loadRows() {
  const f = S.find;
  const p = new URLSearchParams();
  if (f.agent) p.set("agent", f.agent);
  if (S.device) p.set("device", S.device);
  if (f.state === "on_hand") p.set("state", "on_hand");
  else if (f.state === "put_away") p.set("state", "put_away");
  p.set("limit", String(S.limit));

  const seq = (loadRows.seq = (loadRows.seq || 0) + 1);
  try {
    const res = await api("/api/sessions?" + p);
    if (seq !== loadRows.seq) return;
    rowsCache = { items: Array.isArray(res.items) ? res.items : [], total: res.total || 0, loading: false };
  } catch (e) {
    if (seq !== loadRows.seq) return;
    toast(e.message, "err");
    if (rowsCache.loading) rowsCache = { items: [], total: 0, loading: false };
  }
  if (S.open && !S.detail) {
    api("/api/session/" + encodeURIComponent(S.open))
      .then((det) => { if (S.open === det.key) { S.detail = det; paintFindResults(); } })
      .catch(() => {});
  }
  if (S.page === "find" && !S.find.q.trim()) paintFindResults();
}

async function loadMemoryStatus(inPlace) {
  try {
    S.mem.status = await api("/api/memory/status");
  } catch {}
  paintRun();
  if (S.page === "find") {
    if (inPlace && $("mem-status-host")) {
      $("mem-status-host").replaceChildren(...compactMemoryBars());
    } else if (!inPlace) {
      paint();
    }
  }
}

async function runRecall() {
  const f = S.find;
  const q = f.q.trim();
  if (!q) {
    f.res = null;
    f.error = "";
    f.loading = false;
    paintFindResults();
    return;
  }
  const seq = (runRecall.seq = (runRecall.seq || 0) + 1);
  f.loading = true;
  f.error = "";
  paintFindResults();

  const p = new URLSearchParams({
    query: q,
    limit: String(f.limit),
    neighbors: String(f.neighbors),
  });
  if (f.agent) p.set("agent", f.agent);
  if (f.state === "on_hand" || f.state === "put_away") p.set("state", f.state);

  try {
    const res = await api("/api/memory/recall?" + p);
    if (seq !== runRecall.seq) return;
    f.res = res;
    f.error = "";
  } catch (e) {
    if (seq !== runRecall.seq) return;
    f.error = e.message;
  }
  f.loading = false;
  if (S.page === "find") paintFindResults();
}

function enableMemoryModel() {
  runJob("/api/memory/enable", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("启用语义模型失败", "Couldn't enable semantic model"), "err"); return; }
    toast(L("本地语义向量模型已启用，正在后台索引会话", "Local semantic model enabled"), "ok");
    loadMemoryStatus();
    if (S.find.q.trim()) runRecall();
  });
  loadMemoryStatus(true);
}

function startMemoryBackfill() {
  runJob("/api/memory/backfill", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("索引未完成", "Indexing failed"), "err"); return; }
    const nIdx = (j.result && (j.result.indexed_sessions ?? j.result.sessions)) || 0;
    toast(nIdx ? L(`已索引 ${n(nIdx)} 个会话`, `Indexed ${sessionsN(nIdx)}`) : L("记忆索引已是最新", "Memory index is up to date"), "ok");
    loadMemoryStatus();
    if (S.find.q.trim()) runRecall();
  });
  loadMemoryStatus(true);
}

function compactMemoryBars() {
  const st = S.mem.status || (S.ov && S.ov.memory);
  if (!st) return [];
  const j = S.job;
  const busy = !!(j && j.running);
  const memJob = busy && typeof j.kind === "string" && j.kind.startsWith("memory-");
  const totalSess = st.total_sessions || 0;
  const idxSess = Math.min(totalSess || st.indexed_sessions || 0, st.indexed_sessions || 0);
  const pending = st.pending_sessions != null ? st.pending_sessions : Math.max(0, totalSess - idxSess);
  const running = !!(st.backfill_running || memJob);

  // Stay quiet when everything is indexed and model is ready, unless a query is active or indexing is running.
  if (st.model_ready && !running && pending === 0 && !S.find.q.trim()) return [];

  const modeBadge = h("span", { class: "status " + (st.model_ready ? "st-local" : "st-remote") },
    st.model_ready ? L("混合语义 + 关键词", "Hybrid semantic + BM25") : L("关键词 BM25", "Keyword BM25"));
  const chunks = st.indexed_chunks ?? st.total_chunks ?? 0;
  const stats = [
    L(`已记住 ${n(idxSess)} / ${n(totalSess)} 个会话`, `${n(idxSess)} / ${n(totalSess)} sessions indexed`),
    L(`${n(chunks)} 段原话`, `${n(chunks)} passages`),
  ].join(" · ");

  const pct = memJob && j.total > 0
    ? Math.max(4, Math.round((j.done / j.total) * 100))
    : totalSess > 0 ? Math.max(3, Math.round((idxSess / totalSess) * 100)) : 0;

  return [h("section", { class: "card mem-status" },
    h("div", { class: "mem-status-row" },
      modeBadge,
      h("span", { class: "mem-status-stats" }, stats),
      h("span", { class: "actions" },
        !st.model_ready
          ? h("button", { type: "button", class: "btn ghost sm", id: "mem-enable-btn", disabled: busy, onclick: enableMemoryModel },
              busy && j.kind === "memory-enable" ? L("正在启用…", "Enabling…") : L("启用本地语义模型", "Enable semantic model"))
          : null,
        pending > 0
          ? h("button", { type: "button", class: "btn ghost sm", disabled: busy, onclick: startMemoryBackfill },
              running ? L("正在索引…", "Indexing…") : L("立即索引", "Index now"))
          : null)),
    running ? h("div", { class: "bar" + (!pct ? " indet" : "") }, h("span", { style: pct ? `width:${pct}%` : "" })) : null)];
}

// 1-Step Wake with seamless path_gone folder recovery
function askPathGoneRecovery(item, oldPath) {
  let picked = "";
  const inp = h("input", {
    type: "text",
    class: "inp full",
    placeholder: L("输入或选择现在的项目文件夹路径", "Enter or choose current project folder path"),
    autocomplete: "off",
    oninput: (e) => { picked = e.target.value; },
  });
  const chooseBtn = h("button", {
    type: "button",
    class: "btn ghost",
    onclick: async () => {
      chooseBtn.disabled = true;
      try {
        const r = await api("/api/pick-folder", { body: {} });
        if (r && r.path) { inp.value = r.path; picked = r.path; }
      } catch (e) { toast(e.message, "err"); }
      chooseBtn.disabled = false;
    },
  }, L("选择…", "Choose…"));

  let ctl;
  const okB = h("button", {
    type: "button",
    class: "btn",
    "data-dlg-ok": "1",
    onclick: () => {
      const dir = inp.value.trim() || picked.trim();
      if (!dir) { toast(L("请指定项目文件夹路径", "Please choose a project folder"), "info"); return; }
      ctl.close(true);
      wakeSession(item, dir);
    },
  }, L("关联并唤醒", "Link & wake"));
  const noB = h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("取消", "Cancel"));

  const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
    h("h2", { id: "dlg-title" }, L("原项目文件夹已移动或重命名", "Original project folder moved")),
    h("p", {}, L(`找不到原目录 ${oldPath}。请选择该会话现在对应的文件夹（仅用于关联会话，不会修改目录内文件）：`,
      `Couldn't find ${oldPath}. Choose the folder to link this session to (no project files will be modified):`)),
    h("div", { class: "pickrow" }, inp, chooseBtn),
    h("div", { class: "actions" }, noB, okB));
  ctl = openModal(dlg);
  inp.focus({ preventScroll: true });
}

function surfaceWokenResult(item, res) {
  const key = (res && res.key) || item.key;
  const agent = (res && res.agent) || item.agent || "claude";
  const title = (item.meta && item.meta.title) || item.title || (res && res.session_id) || "";
  const cmd = (res && res.resume) || item.resume || null;
  const alreadyLocal = Boolean(res && res.already_local);

  S.woken = { key, title, agent, cmd, alreadyLocal };

  // Flip state in local caches immediately so badges update without flicker.
  if (S.find.res && Array.isArray(S.find.res.hits)) {
    for (const hit of S.find.res.hits) {
      if (hit.key === key) {
        hit.state = "local";
        hit.is_put_away = false;
        if (cmd) hit.resume = cmd;
      }
    }
  }
  if (Array.isArray(rowsCache.items)) {
    for (const row of rowsCache.items) {
      if (row.key === key) {
        row.state = "local";
        row.is_put_away = false;
        row.here = true;
        if (cmd) row.resume = cmd;
      }
    }
  }

  if (cmd) {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(cmd).then(
        () => toast(alreadyLocal ? L(`已复制继续命令：${cmd}`, `Copied resume command: ${cmd}`) : L(`已唤醒并复制命令：${cmd}`, `Woken & copied: ${cmd}`), "ok"),
        () => toast(alreadyLocal ? L(`继续命令：${cmd}`, `Resume with: ${cmd}`) : L(`已唤醒：${cmd}`, `Woken — resume with: ${cmd}`), "ok"),
      );
    } else {
      toast(L(`已唤醒：${cmd}`, `Woken — resume with: ${cmd}`), "ok");
    }
  } else {
    const agName = (AG[agent] && AG[agent].name) || "AI Tool";
    toast(L(`已唤醒到 ${agName}，打开应用即可继续对话`, `Woken in ${agName} — open the app to continue`), "ok");
  }

  if (S.page === "find") paintFindResults();
}

function wakeSession(item, projectDir) {
  if (!item || !item.key) return;
  const putAway = isPutAway(item.state, item);
  if (!putAway && item.resume && !projectDir) {
    surfaceWokenResult(item, { key: item.key, agent: item.agent, resume: item.resume, already_local: true, woken: false });
    return;
  }
  const body = { key: item.key };
  if (projectDir) body.project_dir = projectDir;
  runJob("/api/wake", body, (j) => {
    const err = jobError(j);
    if (err && err.pathGone) {
      askPathGoneRecovery(item, err.pathGone);
      return;
    }
    if (err) {
      toast(err.msg || L("唤醒失败", "Wake failed"), "err");
      return;
    }
    surfaceWokenResult(item, j.result || {});
    loadRows();
  });
}

function putAwaySession(item) {
  if (!item || !item.key) return;
  runJob("/api/archive", { keys: [item.key] }, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("收起失败", "Put away failed"), "err"); return; }
    const res = j.result || {};
    if (Array.isArray(res.skipped_in_use) && res.skipped_in_use.length) {
      toast(L("这个会话正在使用中，请关闭后再收起", "This session is currently open. Close it first."), "info");
      return;
    }
    if (Array.isArray(res.skipped_other) && res.skipped_other.length) {
      toast(res.skipped_other[0][1], "err");
      return;
    }
    if (S.woken && S.woken.key === item.key) S.woken = null;
    toast(res.freed ? L(`已收起，腾出 ${bytes(res.freed)}`, `Put away, freeing ${bytes(res.freed)}`) : L("已收起，随时可唤醒", "Put away — ready to wake anytime"), "ok");
    loadRows();
  });
}

// Mandatory Two-Step Permanent Delete Confirmation (isolated inside secondary ⋯ menu)
async function confirmPermanentDelete(r) {
  S.moreOpen = "";
  paintFindResults();
  const title = (r.meta && r.meta.title) || r.title || r.session_id || L("(无标题)", "(untitled)");

  // Step 1: Warning dialog explaining Put Away vs Permanent Erase
  const step1 = await ask({
    title: L(`永久删除「${short(title)}」？`, `Permanently delete “${short(title)}”?`),
    body: L(
      "平时只需「收起」就能释放本机空间，且以后仍可搜索原话并一键唤醒。永久删除会同时抹除本机原文件、记忆索引与所有加密备份，无法恢复。",
      "Normally, “Put away” frees local disk space while keeping the session searchable and wakeable. Permanent deletion erases the local file, memory index, and all encrypted backups forever.",
    ),
    ok: L("继续删除…", "Continue to delete…"),
    cancel: L("取消", "Cancel"),
    ghostDanger: true,
  });
  if (!step1) return;

  // Step 2: Explicit arming checkbox + final destructive confirm button
  const step2 = await new Promise((resolve) => {
    let ctl;
    const arm = h("input", { type: "checkbox", id: "del-arm-check" });
    const finalBtn = h("button", {
      type: "button",
      id: "del-final-btn",
      class: "btn danger",
      disabled: true,
      "data-dlg-ok": "1",
      onclick: () => { if (arm.checked) ctl.close(true); },
    }, L("永久删除", "Delete permanently"));
    arm.addEventListener("change", () => { finalBtn.disabled = !arm.checked; });
    const cancelBtn = h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("取消", "Cancel"));

    const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title-2" },
      h("h2", { id: "dlg-title-2" }, L("二次确认：抹除全部副本", "Final confirmation: erase all copies")),
      h("p", {}, L(`即将彻底抹除会话「${title}」（${bytes(r.size || 0)}）。此操作不可撤销。`,
        `About to permanently erase “${title}” (${bytes(r.size || 0)}). This cannot be undone.`)),
      h("div", { class: "dlg-box" },
        h("label", { class: "check wrap" },
          arm,
          h("span", {}, L("我确认永久删除本机原文件与所有备份副本，不可恢复", "I understand local files and all backups will be permanently erased")))),
      h("div", { class: "actions" }, cancelBtn, finalBtn));
    ctl = openModal(dlg, (v) => resolve(Boolean(v)));
    arm.focus({ preventScroll: true });
  });
  if (!step2) return;

  runJob("/api/delete", { keys: [r.key] }, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("删除失败", "Delete failed"), "err"); return; }
    const res = j.result || {};
    if (Array.isArray(res.skipped_in_use) && res.skipped_in_use.length) {
      toast(L("这个会话正在使用中，请先关闭工具后再试", "This session is currently in use. Close it first."), "err");
      return;
    }
    if (Array.isArray(res.skipped_other) && res.skipped_other.length) {
      toast(res.skipped_other[0][1], "err");
      return;
    }
    if (S.open === r.key) S.open = "";
    if (S.woken && S.woken.key === r.key) S.woken = null;
    toast(L(`已永久删除，释放 ${bytes(res.freed || 0)}`, `Permanently deleted, freeing ${bytes(res.freed || 0)}`), "ok");
    loadRows();
  });
}

function wakeBannerCard() {
  const w = S.woken;
  if (!w) return null;
  const agName = (AG[w.agent] && AG[w.agent].name) || "AI";
  return h("section", { class: "card wake-banner", id: "wake-banner" },
    h("div", { class: "grow" },
      h("div", { class: "t" },
        IC.ok(),
        w.alreadyLocal
          ? L(`会话已在手边「${short(w.title || agName)}」`, `Ready on hand: “${short(w.title || agName)}”`)
          : L(`已唤醒会话「${short(w.title || agName)}」`, `Session awake: “${short(w.title || agName)}”`)),
      w.cmd
        ? h("div", { class: "wake-cmd-row" },
            h("code", { class: "cmd", id: "wake-cmd-text" }, w.cmd),
            h("button", { type: "button", class: "btn sm", onclick: () => copy(w.cmd) }, L("复制命令", "Copy command")),
            h("button", { type: "button", class: "btn ghost sm", onclick: () => openTranscript({ key: w.key, title: w.title }) }, L("查看对话", "Open transcript")))
        : h("span", { class: "sub" }, L(`已恢复至 ${agName} 会话目录，打开应用即可继续对话。`, `Restored to ${agName} — open the app to continue.`))),
    h("button", {
      type: "button",
      class: "icon-btn",
      "aria-label": L("关闭提示", "Dismiss"),
      onclick: () => { S.woken = null; paintFindResults(); },
    }, IC.close()));
}

function sessionRow(r) {
  const open = S.open === r.key;
  const a = AG[r.agent] || AG.claude;
  const putAway = isPutAway(r.state, r);
  const busy = !!(S.job && S.job.running);

  const primaryBtn = putAway
    ? h("button", {
        type: "button",
        class: "btn sm",
        disabled: busy,
        onclick: stop(() => wakeSession(r)),
      }, L("唤醒", "Wake"))
    : (r.here !== false
        ? h("button", {
            type: "button",
            class: "btn ghost sm",
            disabled: busy,
            onclick: stop(() => putAwaySession(r)),
          }, L("收起", "Put away"))
        : null);

  const row = h("div", {
    class: "row click" + (open ? " open" : ""),
    role: "button",
    tabindex: "0",
    "aria-expanded": String(open),
    "data-key": r.key,
    onclick: () => toggleRow(r),
    onkeydown: (e) => {
      if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
        e.preventDefault();
        toggleRow(r);
      }
    },
  },
  h("span", { class: "mark sm " + r.agent, "data-tip": a.name, "aria-label": a.name }, a.mark),
  h("span", { class: "grow" },
    h("span", { class: "t" }, (r.meta && r.meta.title) || L("(无标题)", "(untitled)")),
    h("span", { class: "sub" }, [projName(r.meta && r.meta.project) || L("无项目", "no project"), r.here === false ? r.device_label : null, ago(r.mtime)].filter(Boolean).join(" · "))),
  h("span", { class: "right size" }, bytes(r.size)),
  h("span", { class: stateClass(r.state, r) }, stateLabel(r.state, r)),
  primaryBtn);

  const out = [row];
  if (open) out.push(detail(r));
  return out;
}

async function toggleRow(r) {
  S.moreOpen = "";
  if (S.open === r.key) {
    S.open = "";
    paintFindResults();
    return;
  }
  S.open = r.key;
  S.mode = "idle";
  S.detail = null;
  S.ver = "";
  paintFindResults();
  const d = $("rows") && $("rows").querySelector(".row.open + .detail");
  if (d) d.classList.add("expand-in");
  try {
    const det = await api("/api/session/" + encodeURIComponent(r.key));
    if (S.open !== r.key) return;
    S.detail = det;
    paintFindResults();
  } catch (e) {
    if (S.open === r.key) toast(e.message, "err");
  }
}

function usageLine(u) {
  const t = u.total;
  const cost = fmtUsd(t);
  const models = u.models.map((m) => modelLabel(m.model) + (u.models.length > 1 ? L(`（${n(m.calls)} 次）`, ` (${n(m.calls)})`) : ""));
  return [
    models.length ? L("模型：", "Model: ") + models.join(L("、", ", ")) : null,
    `${L("Token：", "Tokens: ")}${L("输入", "in")} ${fmtTok(t.input)}`,
    `${L("输出", "out")} ${fmtTok(t.output)}`,
    `${L("缓存读取", "cache")} ${fmtTok(t.cache_read)}`,
    cost === "—" ? null : L(`标价折算 ${cost}`, `${cost} list equiv.`),
  ].filter(Boolean).join(" · ");
}

function detail(r) {
  const d = S.detail && S.detail.key === r.key ? S.detail : null;
  const a = AG[r.agent] || AG.claude;
  const st = r.state;
  const putAway = isPutAway(st, r);
  const box = h("div", { class: "detail" });

  // Quiet storage location metadata line ONLY inside expanded session detail
  const storageWhere = {
    local: L("存放在本机工具会话目录", "Stored in local tool folder"),
    archived: hasDest()
      ? L(`本机压缩存放（${tilde(S.ov && S.ov.store_dir)}），并已加密同步至 ${destName()}`, `Compressed on this Mac (${tilde(S.ov && S.ov.store_dir)}), synced encrypted to ${destName()}`)
      : L(`本机压缩存放（${tilde(S.ov && S.ov.store_dir)}）`, `Compressed on this Mac (${tilde(S.ov && S.ov.store_dir)})`),
    moved: L(`已加密存放在备份位置（${destName() || L("备份盘", "backup drive")}），不占本机空间`, `Offloaded encrypted to ${destName() || "backup destination"} (0 B on this Mac)`),
    gone: L("工具原文件已清理，加密备份完好可随时唤醒", "Tool removed original file; encrypted copy ready to wake"),
    remote: L(`来自 ${r.device_label || L("另一台电脑", "another Mac")} 的加密同步副本`, `Synced encrypted from ${r.device_label || "another Mac"}`),
  }[st] || st;

  box.append(h("span", { class: "meta" }, [
    a.name,
    r.meta && r.meta.model,
    r.account_label,
    r.meta && r.meta.turns ? L(`${r.meta.turns} 轮对话`, `${r.meta.turns} turn${r.meta.turns === 1 ? "" : "s"}`) : null,
    storageWhere,
  ].filter(Boolean).join(" · ")));

  if (r.meta && r.meta.project) box.append(h("span", { class: "meta mono" }, r.meta.project));
  if (d && d.usage && d.usage.total && d.usage.total.calls) {
    box.append(h("span", { class: "meta" },
      usageLine(d.usage),
      " · ",
      h("button", {
        type: "button",
        class: "link",
        onclick: stop(() => showRequests({ key: r.key, title: r.meta && r.meta.title })),
      }, L(`查看 ${n(d.usage.total.calls)} 次请求`, `See ${requestsEn(d.usage.total.calls)}`))));
  }

  if (r.meta && (r.meta.first_user || r.meta.last_reply)) {
    box.append(h("div", { class: "quote" },
      r.meta.first_user ? h("span", {}, h("span", { class: "who" }, L("你", "You")), plainMd(r.meta.first_user)) : null,
      r.meta.last_reply ? h("span", {}, h("span", { class: "who" }, "AI"), plainMd(r.meta.last_reply)) : null));
  }

  const busy = !!(S.job && S.job.running);
  const resumeCmd = (d && d.resume) || r.resume || (S.woken && S.woken.key === r.key ? S.woken.cmd : null);

  if (!putAway && resumeCmd) {
    box.append(h("div", { class: "okline" },
      h("span", { class: "dot" }),
      L("继续对话命令：", "Resume command:"),
      h("code", { class: "cmd" }, resumeCmd),
      h("button", { type: "button", class: "btn quiet sm", onclick: stop(() => copy(resumeCmd)) }, L("复制", "Copy"))));
  }

  if (S.mode === "versions" && d && Array.isArray(d.versions)) {
    const vs = d.versions;
    if (!S.ver && vs.length) S.ver = vs[Math.min(1, vs.length - 1)].id;
    box.append(h("div", { class: "vers" }, vs.slice(0, 12).map((v) =>
      h("button", {
        type: "button",
        class: S.ver === v.id ? "on" : "",
        onclick: stop(() => { S.ver = v.id; paintFindResults(); }),
      }, `${when(v.created)} · ${v.turns || "?"} ${L("轮", v.turns === 1 ? "turn" : "turns")}` + (v.pinned ? " · 📌" : "")))));
    const asNew = r.agent !== "agy";
    box.append(h("span", { class: "muted small" },
      asNew
        ? L("会另存为新会话，当前这份不受影响。", "Saves as a new session without touching the current one.")
        : L("Antigravity 将恢复为该历史版本（恢复前自动备份当前状态）。", "Restores this version (current state is backed up first).")));
    box.append(h("div", { class: "actions" },
      h("button", { type: "button", class: "btn", disabled: busy || !S.ver, onclick: stop(() => doVersion(r, asNew)) },
        asNew ? L("另存这个版本", "Save version as new") : L("恢复这个版本", "Restore version")),
      h("button", { type: "button", class: "btn ghost", onclick: stop(() => { S.mode = "idle"; paintFindResults(); }) }, L("取消", "Cancel"))));
    return box;
  }

  const canDelete = r.here !== false || st === "archived" || st === "moved" || st === "gone";
  const moreOpen = S.moreOpen === r.key;

  box.append(h("div", { class: "actions" },
    putAway
      ? h("button", { type: "button", class: "btn", disabled: busy, onclick: stop(() => wakeSession(r)) }, L("唤醒", "Wake"))
      : [
          resumeCmd ? h("button", { type: "button", class: "btn", onclick: stop(() => copy(resumeCmd)) }, L("继续对话", "Resume")) : null,
          r.here !== false ? h("button", { type: "button", class: "btn ghost", disabled: busy, onclick: stop(() => putAwaySession(r)) }, L("收起", "Put away")) : null,
        ],
    h("button", { type: "button", class: "btn ghost", onclick: stop(() => openTranscript(r)) }, L("查看对话", "Open transcript")),
    h("a", {
      class: "btn ghost",
      href: "/api/session/" + encodeURIComponent(r.key) + "/export",
      download: true,
      onclick: (e) => e.stopPropagation(),
    }, L("导出 Markdown", "Export Markdown")),
    d && Array.isArray(d.versions) && d.versions.length > 1
      ? h("button", { type: "button", class: "btn ghost", onclick: stop(() => { S.mode = "versions"; S.ver = ""; paintFindResults(); }) },
          L(`历史版本 (${d.versions.length})`, `Versions (${d.versions.length})`))
      : null,
    canDelete && st !== "remote"
      ? h("div", { class: "more-wrap" },
          h("button", {
            type: "button",
            class: "icon-btn more-menu-btn",
            "aria-label": L("更多操作", "More actions"),
            "aria-expanded": String(moreOpen),
            "data-tip": L("更多操作", "More actions"),
            onclick: stop(() => { S.moreOpen = moreOpen ? "" : r.key; paintFindResults(); }),
          }, IC.dots()),
          moreOpen
            ? h("div", { class: "more-menu", role: "menu", onclick: (e) => e.stopPropagation() },
                h("button", {
                  type: "button",
                  role: "menuitem",
                  class: "more-item danger",
                  disabled: busy,
                  onclick: stop(() => confirmPermanentDelete(r)),
                }, L("永久删除…", "Delete permanently…")))
            : null)
      : null));

  return box;
}

function doVersion(r, asNew) {
  runJob("/api/restore", { key: r.key, version: S.ver, as_new: asNew, force: !asNew }, (j) => {
    const err = jobError(j);
    if (err) {
      toast(err.pathGone ? L("原项目目录已移动，请先唤醒会话指定新目录", "Project folder moved — wake the session first to re-link") : err.msg, "err");
      S.mode = "idle";
      return;
    }
    S.mode = "idle";
    const res = j.result || {};
    surfaceWokenResult(r, { key: r.key, agent: r.agent, resume: res.resume, already_local: false, woken: true });
    loadRows();
  });
}

function fmtDay(ms) {
  if (!ms) return "";
  const d = new Date(ms);
  const lang = S.lang === "zh" ? "zh-CN" : "en-US";
  return d.toLocaleDateString(lang, { year: "numeric", month: "short", day: "numeric" });
}

function turnBadgeText(start, end) {
  if (!start && !end) return "";
  const a = start || end;
  const b = end || start;
  return a === b ? L(`第 ${a} 轮`, `Turn ${a}`) : L(`第 ${a}–${b} 轮`, `Turns ${a}–${b}`);
}

function splitNeighbors(hit) {
  return {
    before: Array.isArray(hit.before) ? hit.before : [],
    after: Array.isArray(hit.after) ? hit.after : [],
  };
}

function neighborBlock(nb, dir, id) {
  if (!nb || !nb.text) return null;
  const open = !!S.find.ctxOpen[id];
  const turns = turnBadgeText(nb.turn_start, nb.turn_end);
  const label = [dir === "before" ? L("上文 (-1)", "Context before (-1)") : L("下文 (+1)", "Context after (+1)"), turns].filter(Boolean).join(" · ");
  const toggle = () => {
    S.find.ctxOpen[id] = !open;
    paintFindResults();
  };
  return h("div", { class: "mem-neighbor" },
    h("div", { class: "mem-nb-head" },
      h("span", {}, label),
      h("button", { type: "button", class: "btn quiet sm muted", onclick: toggle }, open ? L("折叠", "Collapse") : L("展开上下文", "Expand"))),
    open
      ? h("div", { class: "mem-rich mem-nb-full" }, richText(nb.text))
      : h("div", { class: "mem-nb-preview", onclick: toggle }, plainMd(nb.text)));
}

function memoryHitCard(hit, idx) {
  const agentKey = AG[hit.agent] ? hit.agent : "claude";
  const ag = AG[agentKey];
  const turns = turnBadgeText(hit.turn_start, hit.turn_end);
  const shortId = hit.short_id || String(hit.session_id || "").slice(0, 8);
  const { before, after } = splitNeighbors(hit);
  const hitKey = hit.key || `${agentKey}:${hit.session_id || idx}`;
  const putAway = isPutAway(hit.state, hit);
  const busy = !!(S.job && S.job.running);

  return h("article", { class: "card mem-hit", "data-key": hitKey },
    h("div", { class: "mem-hit-head" },
      h("span", { class: "mark sm " + agentKey, "data-tip": ag.name, "aria-label": ag.name }, ag.mark),
      h("div", { class: "grow" },
        h("div", { class: "mem-hit-title-row" },
          h("span", { class: "t" }, hit.title || L("(无标题)", "(untitled)")),
          h("span", { class: stateClass(hit.state, hit) }, stateLabel(hit.state, hit)),
          turns ? h("span", { class: "mem-pill turns" }, turns) : null),
        h("div", { class: "mem-prov" },
          h("span", {}, ag.name),
          hit.project ? ["·", h("span", { "data-tip": hit.project }, projName(hit.project))] : null,
          hit.ts ? ["·", h("span", { "data-tip": new Date(hit.ts).toLocaleString() }, fmtDay(hit.ts))] : null,
          turns ? ["·", h("span", {}, turns)] : null,
          shortId ? ["·", h("span", { class: "mono" }, shortId)] : null)),
      h("div", { class: "mem-hit-acts" },
        hit.key
          ? (putAway
              ? h("button", {
                  type: "button",
                  class: "btn sm",
                  disabled: busy,
                  onclick: () => wakeSession(hit),
                }, L("唤醒并继续", "Wake & resume"))
              : h("button", {
                  type: "button",
                  class: "btn ghost sm",
                  disabled: busy,
                  onclick: () => wakeSession(hit),
                }, L("继续对话", "Resume")))
          : null,
        hit.key
          ? h("button", {
              type: "button",
              class: "btn ghost sm",
              onclick: () => openTranscript({ key: hit.key, meta: { title: hit.title || shortId } }, { turnStart: hit.turn_start || 0 }),
            }, L("查看对话", "Open transcript"))
          : null)),
    h("div", { class: "mem-hit-body" },
      before.map((nb, i) => neighborBlock(nb, "before", `${hitKey}:b:${i}`)),
      h("div", { class: "mem-rich mem-passage" }, richText(hit.text || "")),
      after.map((nb, i) => neighborBlock(nb, "after", `${hitKey}:a:${i}`))));
}

function paintFindResults(hostEl) {
  const host = hostEl || $("find-results");
  if (!host) return;
  const f = S.find;
  const q = f.q.trim();
  host.replaceChildren();

  const wb = wakeBannerCard();
  if (wb) host.append(wb);

  // Mode A: Query entered -> Hybrid Verbatim Recall across On hand + Put away
  if (q) {
    if (f.loading && !f.res) {
      host.append(h("section", { class: "card" }, h("div", { class: "loading" }, h("span", { class: "spin" }), L("正在跨全部会话检索原话…", "Searching verbatim memory across all sessions…"))));
      return;
    }
    if (f.error) {
      host.append(h("section", { class: "card" }, h("div", { class: "empty" },
        h("span", { class: "ic bad" }, IC.warn()),
        h("span", { class: "h selectable" }, L("检索出错：", "Search failed: ") + f.error),
        h("button", { type: "button", class: "btn ghost sm", onclick: () => runRecall() }, L("重试", "Try again")))));
      return;
    }
    const res = f.res;
    if (!res) return;
    let hits = Array.isArray(res.hits) ? res.hits : [];
    if (f.state === "on_hand") hits = hits.filter((x) => !isPutAway(x.state, x));
    else if (f.state === "put_away") hits = hits.filter((x) => isPutAway(x.state, x));

    if (!hits.length) {
      const st = S.mem.status || (S.ov && S.ov.memory);
      const pending = st ? Math.max(0, (st.total_sessions || 0) - (st.indexed_sessions || 0)) : 0;
      host.append(h("section", { class: "card" }, h("div", { class: "empty" },
        h("span", { class: "ic" }, IC.search()),
        h("span", { class: "h" }, L("没有找到匹配的原话片段", "No matching verbatim passages")),
        pending > 0 ? h("span", {}, L(`还有 ${n(pending)} 个会话尚未建立记忆索引`, `${n(pending)} sessions haven't been indexed yet`)) : null,
        pending > 0
          ? h("button", { type: "button", class: "btn sm", onclick: startMemoryBackfill }, L("立即索引", "Index now"))
          : (f.agent || f.state !== "all"
              ? h("button", {
                  type: "button",
                  class: "btn ghost sm",
                  onclick: () => { f.agent = ""; f.state = "all"; paint(); runRecall(); },
                }, L("清除筛选条件", "Clear filters"))
              : null))));
      return;
    }

    const modeText = res.mode === "hybrid" || res.model_ready
      ? L("混合语义 + 关键词", "Hybrid semantic + BM25")
      : L("关键词 BM25", "Keyword BM25");
    const elapsed = res.elapsed_ms ?? res.took_ms;
    const metaParts = [
      L(`找到 ${n(hits.length)} 段原话记忆（在手边与收起来了混排）`, `${n(hits.length)} verbatim passage${hits.length === 1 ? "" : "s"}`),
      modeText,
      elapsed != null ? `${elapsed} ms` : null,
    ].filter(Boolean);

    host.append(
      h("div", { class: "mem-meta-bar" }, h("span", {}, metaParts.join(" · ")), f.loading ? h("span", { class: "spin" }) : null),
      ...hits.map((hit, idx) => memoryHitCard(hit, idx)),
    );
    return;
  }

  // Mode B: Empty query -> Unified session list across all states
  const examples = [
    L("为什么当时选了这个方案", "Why did we choose this design"),
    L("上次报错是怎么定位修复的", "How did we fix the error"),
    L("加密同步和密钥是怎么处理的", "How does encrypted key sync work"),
  ];
  host.append(h("div", { class: "mem-chips-bar" },
    h("span", {}, L("原话回忆示例：", "Try recalling:")),
    ...examples.map((ex) => h("button", {
      type: "button",
      class: "mem-chip",
      onclick: () => {
        f.q = ex;
        if (findSearchInput.el) findSearchInput.el.value = ex;
        runRecall();
      },
    }, ex))));

  const card = h("section", { class: "card", id: "rows" });
  const fk = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.key : null;
  const items = rowsCache.items || [];
  const scanning = S.ov && S.ov.scanning && S.ov.scanning.running;

  if (rowsCache.loading || (!items.length && scanning && !f.agent && f.state === "all")) {
    card.append(h("div", { class: "loading" }, h("span", { class: "spin" }), rowsCache.loading ? L("加载中…", "Loading…") : L("正在读取会话…", "Reading sessions…")));
  } else if (!items.length) {
    const filtered = Boolean(f.agent || f.state !== "all" || S.device);
    card.append(h("div", { class: "empty" }, filtered
      ? [
          h("span", { class: "ic" }, IC.search()),
          h("span", { class: "h" }, L("当前筛选下没有会话", "No sessions match these filters")),
          h("button", {
            type: "button",
            class: "btn ghost sm",
            onclick: () => { f.agent = ""; f.state = "all"; S.device = ""; paint(); loadRows(); },
          }, L("清除筛选", "Clear filters")),
        ]
      : [
          h("span", { class: "ic" }, IC.list()),
          h("span", { class: "h" }, L("还没有会话", "No sessions yet")),
          h("span", {}, L("用过 Claude Code、Codex 或 Antigravity 后，记录会自动出现在这里。", "Use Claude Code, Codex, or Antigravity and your sessions will appear here.")),
        ]));
  } else {
    for (const r of items) card.append(...sessionRow(r));
    if (rowsCache.total > items.length) {
      card.append(h("div", { class: "more" },
        L(`显示 ${n(items.length)} 个 · 共 ${n(rowsCache.total)} 个`, `Showing ${n(items.length)} of ${n(rowsCache.total)}`),
        h("button", { type: "button", class: "btn quiet sm", onclick: () => { S.limit += 100; loadRows(); } }, L("显示更多", "Show more"))));
    }
  }

  host.append(card);
  if (fk) {
    queueMicrotask(() => {
      const r = [...card.querySelectorAll(".row[data-key]")].find((x) => x.dataset.key === fk);
      if (r) r.focus({ preventScroll: true });
    });
  }
}

function findPage() {
  const f = S.find;
  const qEl = findSearchInput();
  const agentTabs = [
    ["", L("全部", "All")],
    ["claude", "Claude Code"],
    ["codex", "Codex"],
    ["agy", "Antigravity"],
  ];
  const stateTabs = [
    ["all", L("全部", "All")],
    ["on_hand", L("在手边", "On hand")],
    ["put_away", L("收起来了", "Put away")],
  ];

  const devSel = S.devices.length > 1
    ? h("select", {
        class: "pick",
        "aria-label": L("电脑", "Computer"),
        onchange: (e) => { S.device = e.target.value; S.open = ""; loadRows(); },
      },
      h("option", { value: "" }, L("全部电脑", "All Macs")),
      S.devices.map((d) => h("option", { value: d.id, selected: S.device === d.id }, d.me ? L(`这台 ${d.name}`, `This ${d.name}`) : d.name)))
    : null;

  const searchCard = h("section", { class: "card mem-bar", id: "find-bar" },
    h("div", { class: "mem-search-row" },
      qEl,
      f.q.trim()
        ? h("button", {
            type: "button",
            class: "btn ghost",
            onclick: () => {
              f.q = "";
              qEl.value = "";
              f.res = null;
              f.error = "";
              paint();
              loadRows();
            },
          }, L("清除", "Clear"))
        : null,
      h("button", {
        type: "button",
        class: "btn",
        onclick: () => { f.q = qEl.value; triggerFindSearch(); },
      }, L("查找", "Find"))),
    h("div", { class: "mem-filter-row" },
      h("div", { class: "seg small segs", "data-seg": "find-agent", role: "group", "aria-label": L("工具筛选", "Filter by tool") },
        agentTabs.map(([id, label]) => h("button", {
          type: "button",
          class: f.agent === id ? "on" : "",
          onclick: () => {
            f.agent = id;
            S.open = "";
            paint();
            if (f.q.trim()) runRecall(); else loadRows();
          },
        }, label))),
      h("span", { class: "sp" }),
      h("div", { class: "seg small segs", "data-seg": "find-state", role: "group", "aria-label": L("状态筛选", "Filter by state") },
        stateTabs.map(([id, label]) => h("button", {
          type: "button",
          class: f.state === id ? "on" : "",
          onclick: () => {
            f.state = id;
            S.open = "";
            paint();
            if (f.q.trim()) runRecall(); else loadRows();
          },
        }, label))),
      devSel));

  const statusHost = h("div", { id: "mem-status-host", style: "display:contents" }, ...compactMemoryBars());
  const resultsHost = h("div", { id: "find-results", class: "mem-results" });
  paintFindResults(resultsHost);

  return [requestsBanner(), searchCard, statusHost, resultsHost];
}

// --------------------------------------------------------------- Transcript & Markdown Helpers
function plainMd(text) {
  return String(text || "")
    .replace(/```[\w+-]*/g, " ")
    .replace(/(^|\s)#{1,6}\s+/g, "$1")
    .replace(/(^|\s)[-*+]\s+(?=\S)/g, "$1")
    .replace(/\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?/g, " ")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/__([^_]+)__/g, "$1")
    .replace(/`([^`]*)`/g, "$1")
    .replace(/\s*\|\s*/g, " · ")
    .replace(/(\s*·\s*){2,}/g, " · ")
    .replace(/^\s*·\s*|\s*·\s*$/g, "")
    .replace(/\s{2,}/g, " ")
    .trim();
}

/** Light Markdown rendered strictly via DOM nodes and textContent. */
function richText(text) {
  const out = [];
  String(text || "").split(/```/).forEach((part, i) => {
    if (i % 2) {
      const code = part.replace(/^[\w+-]*\n/, "").replace(/\n$/, "");
      out.push(h("pre", { class: "mono" }, code));
      return;
    }
    part.split(/(^[ \t]*[-*] [^\n]*\n?)/m).forEach((chunk, j) => {
      if (!chunk) return;
      if (j % 2) {
        const m = /^([ \t]*)[-*] ([^\n]*)/.exec(chunk);
        const lvl = Math.min(3, Math.floor(m[1].replace(/\t/g, "  ").length / 2));
        out.push(h("span", { class: "li", style: lvl ? `margin-left:${lvl * 16}px` : "" },
          h("span", { class: "bul", "aria-hidden": "true" }, "•"),
          h("span", {}, inlineMd(m[2]))));
      } else {
        out.push(...inlineMd(chunk));
      }
    });
  });
  return out;
}

function inlineMd(part) {
  const out = [];
  for (const bit of part.split(/(^#{1,6} [^\n]*$|\*\*[^*\n]+\*\*|`[^`\n]+`)/m)) {
    if (!bit) continue;
    if (/^#{1,6} /.test(bit)) { out.push(h("strong", {}, bit.replace(/^#+ /, ""))); continue; }
    if (bit.startsWith("**") && bit.endsWith("**") && bit.length > 4) out.push(h("strong", {}, bit.slice(2, -2)));
    else if (bit.startsWith("`") && bit.endsWith("`") && bit.length > 2) out.push(h("code", {}, bit.slice(1, -1)));
    else out.push(bit);
  }
  return out;
}

function openTranscript(r, opts = {}) {
  const dr = $("drawer");
  clearTimeout(closeDrawer.timer);
  dr.classList.remove("closing");
  dr.hidden = false;
  $("drawer-title").textContent = (r.meta && r.meta.title) || r.title || r.session_id || "";
  const load = async () => {
    const seq = (openTranscript.seq = (openTranscript.seq || 0) + 1);
    const body = $("drawer-body");
    body.replaceChildren(h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")));
    try {
      const t = await api(`/api/session/${encodeURIComponent(r.key)}/transcript?tools=${$("drawer-tools").checked}`);
      if (seq !== openTranscript.seq) return;
      const nodes = t.turns.map((x, i) => h("div", { class: "turn " + x.role + (i && t.turns[i - 1].role === x.role ? " cont" : "") },
        i && t.turns[i - 1].role === x.role ? null : h("div", { class: "who" }, x.role === "user" ? L("你", "You") : x.role === "assistant" ? "AI" : L("工具", "Tool")),
        h("div", { class: "body" }, x.role === "tool" ? x.text : richText(x.text))));
      body.replaceChildren(...nodes);
      if (opts.turnStart > 0 && nodes.length) {
        const idx = Math.min(nodes.length - 1, Math.max(0, opts.turnStart - 1));
        const target = nodes[idx];
        target.classList.add("flash");
        requestAnimationFrame(() => target.scrollIntoView({ block: "center" }));
        setTimeout(() => target.classList.remove("flash"), 2200);
      } else {
        body.scrollTop = 0;
      }
      if (!t.turns.length) body.append(h("div", { class: "empty" }, h("span", { class: "ic" }, IC.list()), h("span", { class: "h" }, L("没有对话内容", "Nothing to show"))));
    } catch (e) {
      if (seq !== openTranscript.seq) return;
      body.replaceChildren(h("p", { class: "warn" }, e.message));
    }
  };
  $("drawer-tools").onchange = load;
  load();
  setTimeout(() => $("drawer-close").focus({ preventScroll: true }), 0);
}

function closeDrawer() {
  const dr = $("drawer");
  if (dr.hidden || dr.classList.contains("closing")) return;
  dr.classList.add("closing");
  closeDrawer.timer = setTimeout(() => { dr.hidden = true; dr.classList.remove("closing"); }, 160);
}

// --------------------------------------------------------------- Settings (Requirement 5)
function settings() {
  const c = S.settings;
  if (!c) return [h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…"))];
  const out = [requestsBanner()];
  const group = (label, rows) => [h("span", { class: "label" }, label), h("section", { class: "card" }, rows)];
  const row = (title, sub, right) => h("div", { class: "row" },
    h("span", { class: "grow" },
      h("span", { class: "t" }, title),
      sub ? (sub instanceof Node ? sub : h("span", { class: "sub wrap" }, sub)) : null),
    right);
  const toggle = (key, on, disabled, customClick) => h("button", {
    type: "button",
    role: "switch",
    "aria-checked": String(Boolean(on)),
    class: "switch" + (on ? " on" : ""),
    disabled,
    onclick: customClick || (() => setKey(key, on ? "off" : "on")),
  }, h("span"));
  const select = (key, value, options, asNumber) => h("select", {
    class: "pick",
    onchange: (e) => setKey(key, asNumber ? Number(e.target.value) : e.target.value),
  }, options.map(([v, l]) => h("option", { value: v, selected: String(v) === String(value) }, l)));

  // 1. Top Card: Automatic Butler (自动管家)
  const autoEnabled = c.auto_archive_days != null && Number(c.auto_archive_days) > 0;
  const unopenedDays = String(c.auto_archive_days || c.old_after_days || 30);
  const policyMode = c.put_away_mode || "auto";
  const policyDesc = {
    auto: L("未设备份位置时在本机压缩；设有备份位置时加密存入备份盘并释放本机空间", "Compresses locally by default; offloads encrypted to backup drive once configured"),
    local: L("始终在本机保留压缩副本，不连备份盘也能离线唤醒", "Always keep a compressed copy on this Mac for offline wake"),
    backup: hasDest()
      ? L(`加密存入 ${destName()} 并释放本机空间`, `Offload encrypted to ${destName()} and free space on this Mac`)
      : L("请先在下方添加备份位置；未添加前会自动采用本机压缩", "Add a backup location below; safely compresses locally until one is added"),
  }[policyMode] || "";

  out.push(...group(L("自动管家", "Automatic Butler"), [
    row(
      L("自动收起旧会话", "Automatic put-away"),
      L("自动整理长期未打开的会话；收起后依然可搜索原话并一键唤醒", "Automatically puts away unopened sessions while keeping them searchable and wakeable"),
      toggle("auto_archive_days", autoEnabled, false, () => setKey("auto_archive_days", autoEnabled ? 0 : Number(unopenedDays))),
    ),
    row(
      L("未打开天数", "Unopened days"),
      L("超过这段时间没打开过的会话才会被自动收起（正在使用的会话绝不触碰）", "Only sessions unopened for this long are put away; active sessions are never touched"),
      select(
        autoEnabled ? "auto_archive_days" : "old_after_days",
        unopenedDays,
        [["7", L("7 天", "7 days")], ["14", L("14 天", "14 days")], ["30", L("30 天", "30 days")], ["90", L("90 天", "90 days")]],
        true,
      ),
    ),
    row(
      L("存储策略", "Storage policy"),
      policyDesc,
      select("put_away_mode", policyMode, [
        ["auto", L("自动（推荐）", "Automatic (recommended)")],
        ["local", L("仅本机压缩", "Compress on this Mac")],
        ["backup", L("存至备份盘释放本机空间", "Offload to backup drive")],
      ]),
    ),
  ]));

  // 2. Backup Destinations & Cross-Device Sync
  const dests = [];
  for (const d of c.destinations) {
    const st = (S.ov && S.ov.destinations && S.ov.destinations.find((x) => x.name === d.name)) || {};
    const where = d.type === "folder" ? tilde(d.path) : d.type === "webdav" ? d.endpoint : d.type === "s3" ? `${d.endpoint} / ${d.bucket}` : "Google Drive";
    dests.push(row(
      d.name,
      `${where} · ${st.error ? L("出错：", "Error: ") + st.error.slice(0, 60) : st.last_sync ? L(`${ago(st.last_sync)}同步`, `synced ${ago(st.last_sync)}`) : L("还没同步", "not synced yet")}`,
      h("span", { class: "actions" },
        h("button", {
          type: "button",
          class: "btn ghost sm",
          onclick: () => runJob("/api/sync", {}, (j) => {
            const bad = (j.result || []).filter((r) => r.error);
            const most = (what) => Math.max(0, ...(j.result || []).map((r) => r[what] || 0));
            const damaged = most("damaged");
            const newer = most("newer");
            const err = j.error || bad.map((r) => `${r.destination}: ${r.error}`).join("\n")
              || (damaged ? L(`已同步，但有 ${damaged} 个版本记录损坏。请再同步其他电脑自动修复`, `Synced, but ${damaged} version(s) need repair from your other Mac`) : "")
              || (newer ? L(`已同步，但有 ${newer} 个版本来自新版 hibernut，请先升级`, `Synced, but ${newer} version(s) require a newer hibernut`) : "");
            toast(err || L("已同步", "Synced"), err ? "err" : "ok");
          }),
        }, L("同步", "Sync")),
        h("button", { type: "button", class: "btn ghost sm", onclick: () => removeDest(d.name) }, L("移除", "Remove"))),
    ));
  }
  dests.push(row(
    c.destinations.length ? L("再加一个备份位置", "Add another backup location") : L("添加备份位置", "Add a backup location"),
    L("支持移动硬盘、NAS、同步目录、WebDAV 和对象存储（S3 / R2 / OSS / COS），全程本地加密。", "External drive, NAS, folder, WebDAV, or S3 / R2 / OSS / COS — encrypted locally before upload."),
    S.addDest ? null : h("button", {
      type: "button",
      class: c.destinations.length ? "btn ghost sm" : "btn sm",
      onclick: () => { S.addDest = "folder"; paint(); },
    }, L("添加", "Add")),
  ));
  if (S.addDest) dests.push(destForm());
  dests.push(row(
    L("自动加密备份与多端同步", "Automatic backup & sync"),
    c.destinations.length
      ? L(`每 ${c.backup_interval_min} 分钟自动增量备份并同步会话与记忆索引`, `Syncs changed sessions and memory every ${c.backup_interval_min} minutes`)
      : L("添加备份位置后自动开启", "Starts automatically once a backup location is added"),
    autoToggle(c),
  ));
  if (S.devices.length > 1) {
    for (const d of S.devices) {
      dests.push(row(
        d.me ? L(`这台电脑（${d.name}）`, `This Mac (${d.name})`) : d.name,
        `${d.os} · ${sessionsN(d.sessions)}` + (d.me ? "" : L(" · 仅同步会话与记忆，账号凭证留在本机", " · sessions & memory only, credentials stay local")),
        h("span", { class: "value" + (d.me ? " good" : "") }, d.me ? L("当前设备", "This device") : ago(d.updated)),
      ));
    }
  }
  out.push(...group(L("备份位置与跨设备同步", "Backup & Cross-Device Sync"), dests));

  // 3. Collapsible <details> Advanced & Manual Maintenance
  const roots = (c.roots || []).filter((x) => x.exists);
  const up = S.update || {};
  const upSub = up.available
    ? L(`当前 ${up.current}，有新版本 ${up.latest}`, `Current ${up.current}; ${up.latest} available`)
    : up.checked
      ? L(`${up.current || ""} · 已是最新 · ${ago(up.checked)}检查`, `${up.current || ""} · up to date · checked ${ago(up.checked)}`)
      : (up.current || "");
  const level = c.compression_level <= 3 ? "fast" : c.compression_level >= 15 ? "max" : "balanced";
  const readyCount = S.ov ? overviewMetrics(S.ov).ready : 0;

  const keyRow = S.keyShown && S.keyShown !== "load"
    ? h("div", { class: "row stack" },
        h("span", { class: "t" }, L("恢复密钥", "Recovery key")),
        h("span", { class: "sub wrap" }, L("已与加密备份存放在一起。换新电脑连接同一备份位置即可自动识别。", "Stored alongside your backups; picked up automatically when connecting another Mac.")),
        h("div", { class: "keybox mono" }, S.keyShown),
        h("div", { class: "actions" },
          h("button", { type: "button", class: "btn ghost", onclick: () => copy(S.keyShown.replace(/\s+/g, "")) }, L("复制", "Copy")),
          h("button", { type: "button", class: "btn ghost", onclick: () => { S.keyShown = null; paint(); } }, L("隐藏", "Hide"))))
    : row(
        L("恢复密钥", "Recovery key"),
        L("用于在新设备上离线恢复加密备份", "Used to recover encrypted backups on another computer"),
        h("button", { type: "button", class: "btn ghost sm", onclick: showKey }, L("查看", "Show")),
      );

  const advDetails = h("details", {
    class: "card adv-details",
    id: "adv-details",
    open: S.adv,
    ontoggle: (e) => { S.adv = e.currentTarget.open; },
  },
  h("summary", { class: "row click adv-summary" },
    h("span", { class: "grow" },
      h("span", { class: "t" }, L("高级设置与维护", "Advanced & manual maintenance")),
      h("span", { class: "sub" }, L("语言、恢复密钥、MCP 接入、手动批量整理、完整性校验与旧版本清理", "Language, recovery key, MCP integration, manual batch tools, verify & prune"))),
    h("span", { class: "chev" }, IC.chev())),
  h("div", { class: "adv-body" }, [
    row(
      L("界面语言", "Language"),
      null,
      select("language", /^zh/i.test(c.language) ? "zh" : /^en/i.test(c.language) ? "en" : "auto", [
        ["auto", L("跟随系统", "System")],
        ["zh", "简体中文"],
        ["en", "English"],
      ]),
    ),
    keyRow,
    row(
      L("接入 AI 工具（MCP）", "Connect AI tools (MCP)"),
      L("一键配置到 Claude Code 或 Codex，让 AI 调用 recall_memory 回忆历史原话", "Install hibernut's MCP server into Claude Code or Codex for recall_memory"),
      h("span", { class: "actions" },
        h("button", { type: "button", class: "btn ghost sm", onclick: () => mcpInstall(["claude"]) }, "Claude Code"),
        h("button", { type: "button", class: "btn ghost sm", onclick: () => mcpInstall(["codex"]) }, "Codex")),
    ),
    row(
      L("允许 AI 只读查询会话", "Allow AI read-only recall"),
      L("开启后 MCP 可检索对话片段，发给 AI 前默认自动脱敏密钥", "Lets MCP read redacted passages; secrets are masked automatically"),
      toggle("ai", c.ai && c.ai.enabled),
    ),
    row(
      L("发给 AI 前遮盖密钥", "Mask secrets for AI"),
      L("自动将 API Key、Token 和私钥替换为脱敏标记", "Automatically redacts API keys, tokens, and private keys"),
      toggle("ai-mask", c.ai && c.ai.mask_secrets),
    ),
    row(
      L("手动批量整理", "Manual batch put-away"),
      readyCount > 0
        ? L(`立即按当前存储策略收起 ${n(readyCount)} 个到期旧会话`, `Put away ${sessionsN(readyCount)} older sessions using your active policy`)
        : L("按当前存储策略立即检查并收起到期旧会话", "Run automatic put-away immediately using your active policy"),
      h("button", { type: "button", class: "btn ghost sm", disabled: !!(S.job && S.job.running), onclick: putAwayOldNow }, L("立即收起", "Put away now")),
    ),
    row(
      L("重建原话记忆索引", "Rebuild memory index"),
      L("重新切分所有会话并刷新双语检索索引，不影响原始会话文件", "Re-chunks and re-indexes all sessions without altering originals"),
      h("button", { type: "button", class: "btn ghost sm", disabled: !!(S.job && S.job.running), onclick: confirmMemoryRebuild }, L("重建索引", "Rebuild")),
    ),
    row(
      L("历史版本保留策略", "Version retention"),
      L(`近 ${c.retention.daily} 天每天 1 份，近 ${c.retention.weekly} 周每周 1 份，近 ${c.retention.monthly} 个月每月 1 份`,
        `Daily for ${c.retention.daily}d, weekly for ${c.retention.weekly}w, monthly for ${c.retention.monthly}m`),
      select("retention", `${c.retention.daily},${c.retention.weekly},${c.retention.monthly}`, [
        ["7,4,12", L("保留 1 年", "Keep 1 year")],
        ["7,4,3", L("保留 3 个月", "Keep 3 months")],
        ["14,8,24", L("保留 2 年", "Keep 2 years")],
      ]),
    ),
    row(
      L("压缩强度", "Compression level"),
      L("强度越高越省空间", "Higher compression saves more disk space"),
      select("compression", level, [["fast", L("快", "Fast")], ["balanced", L("均衡", "Balanced")], ["max", L("最强", "Strongest")]]),
    ),
    row(
      L("清理过期历史快照", "Prune old snapshots"),
      L("按保留策略回收超出期限的旧历史版本空间", "Reclaim disk space from snapshots older than retention rules"),
      h("button", {
        type: "button",
        class: "btn ghost sm",
        onclick: () => runJob("/api/prune", {}, (j) => toast(j.error || L(`已回收 ${bytes(j.result && j.result.bytes_freed)}`, `Freed ${bytes(j.result && j.result.bytes_freed)}`), j.error ? "err" : "ok")),
      }, L("清理", "Clean up")),
    ),
    row(
      L("完整加密校验", "Verify backups"),
      L("逐块解密核对所有会话归档与备份包完整性", "Decrypt and verify integrity of every backup chunk"),
      h("button", {
        type: "button",
        class: "btn ghost sm",
        onclick: () => runJob("/api/verify", {}, (j) => toast(
          j.error || (j.result.problems.length ? L(`发现 ${j.result.problems.length} 个问题`, `Found ${j.result.problems.length} issues`) : L(`${j.result.snapshots} 个快照全部完好`, `All ${j.result.snapshots} snapshots intact`)),
          j.error || (j.result && j.result.problems && j.result.problems.length) ? "err" : "ok",
        )),
      }, L("校验", "Verify")),
    ),
    row("Claude Code", L("管理 Claude Code 会话", "Manage Claude Code sessions"), toggle("agent.claude", c.agents.claude)),
    row("Codex", L("管理 Codex 会话", "Manage Codex sessions"), toggle("agent.codex", c.agents.codex)),
    row("Antigravity", L("管理 Antigravity 会话", "Manage Antigravity sessions"), toggle("agent.agy", c.agents.agy)),
    row(L("自动检查更新", "Check for updates"), L("每天检查一次 GitHub 新版本，绝不上传任何会话数据", "Checks GitHub releases daily; never sends session data"), toggle("check-updates", c.check_updates !== false)),
    row(
      L("当前版本", "Version"),
      h("span", { class: "sub wrap" }, upSub, up.available && up.url ? [" · ", h("a", { class: "link", style: "padding:0", href: up.url, target: "_blank" }, L("更新日志", "Release notes"))] : null),
      up.available
        ? h("button", { type: "button", class: "btn sm", disabled: !!(S.job && S.job.running), onclick: openUpdate }, L(`更新到 ${up.latest}`, `Update to ${up.latest}`))
        : h("button", { type: "button", class: "btn ghost sm", disabled: !!S.checkingUpdate, onclick: checkUpdate }, S.checkingUpdate ? L("检查中…", "Checking…") : L("检查更新", "Check now")),
    ),
    row(
      L("会话扫描目录", "Detected session folders"),
      roots.length
        ? h("div", { class: "paths" }, roots.flatMap((x) => [h("span", { class: "k" }, rootLabel(x)), h("span", { class: "p mono", "data-tip": x.path }, tilde(x.path))]))
        : h("span", { class: "sub" }, L("暂未检测到会话目录", "No tool session folders detected yet")),
      null,
    ),
    row(
      L("本机管家数据目录", "Local store folder"),
      h("span", { class: "sub mono", "data-tip": c.paths && c.paths.data }, tilde(c.paths && c.paths.data)),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => reveal("store") }, L("打开", "Open")),
    ),
  ]));

  out.push(advDetails);
  if (S.keyShown === "load") showKey();
  return out;
}

async function confirmMemoryRebuild() {
  const yes = await ask({
    title: L("重建记忆索引？", "Rebuild memory index?"),
    body: L("将重新切分所有会话并建立双语检索索引，原始会话与加密备份不受影响。", "Re-chunks and re-indexes all sessions for verbatim recall. Originals and backups stay untouched."),
    ok: L("重建", "Rebuild"),
  });
  if (!yes) return;
  runJob("/api/memory/rebuild", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("重建失败", "Rebuild failed"), "err"); return; }
    toast(L("记忆索引已重建", "Memory index rebuilt"), "ok");
    loadMemoryStatus();
    if (S.find.q.trim()) runRecall();
  });
}

async function reveal(what) {
  try { await api("/api/reveal", { body: { what } }); } catch (e) { toast(e.message, "err"); }
}

async function showKey() {
  try {
    const k = await api("/api/key");
    S.keyShown = k.key;
    S.adv = true;
    paint();
  } catch (e) { toast(e.message, "err"); }
}

function autoToggle(c) {
  const has = c.destinations.length > 0;
  const on = has && c.auto_backup && !c.paused;
  return h("button", {
    type: "button",
    role: "switch",
    "aria-checked": String(on),
    class: "switch" + (on ? " on" : ""),
    disabled: !has,
    onclick: async () => {
      if (on) return setKey("auto-backup", "off");
      try { if (c.paused) await api("/api/settings", { body: { key: "paused", value: "off" } }); } catch (e) { return toast(e.message, "err"); }
      setKey("auto-backup", "on");
    },
  }, h("span"));
}

async function checkUpdate() {
  S.checkingUpdate = true;
  paint();
  try { S.update = await api("/api/update/check", { body: {} }); } catch (e) { toast(e.message, "err"); }
  S.checkingUpdate = false;
  if (S.update && S.update.error) toast(L("检查更新失败：", "Couldn't check for updates: ") + S.update.error, "err");
  else if (S.update && !S.update.available) toast(L(`已经是最新版本（${S.update.current}）`, `You're up to date (${S.update.current})`), "ok");
  paint();
}

async function openUpdate() {
  const u = S.update;
  if (!u || !u.available) return;
  const yes = await ask({
    title: L(`更新到 ${u.latest}？`, `Update to ${u.latest}?`),
    body: u.kind === "cli"
      ? L("将下载并校验新版本替换程序，重启后生效。会话、备份和设置不受影响。", "Downloads and verifies the update. Restart hibernut after installation. Your sessions and backups stay intact.")
      : L("将下载并校验新版本，安装后自动重新打开。会话、备份和设置不受影响。", "Downloads and installs the update, then reopens automatically. Your sessions and backups stay intact."),
    ok: L("更新", "Update"),
  });
  if (!yes) return;
  runJob("/api/update/install", {}, (j) => {
    if (j.error) return toast(L("更新失败：", "Update failed: ") + j.error, "err");
    const r = j.result || {};
    if (r.kind !== "cli") { S.restarting = r.version; waitForRestart(); }
    else toast(L(`已更新到 ${r.version}，重启后生效`, `Updated to ${r.version}. Restart hibernut to use it.`), "ok");
  });
}

async function waitForRestart() {
  if (S.waiting) return;
  S.waiting = true;
  document.body.append(h("div", { class: "restarting" }, h("span", { class: "spin" }), L(`正在打开 hibernut ${S.restarting}…`, `Opening hibernut ${S.restarting}…`)));
  await new Promise((r) => setTimeout(r, 2500));
  for (let i = 0; i < 120; i++) {
    try {
      const st = await api("/api/update");
      if (st.current === S.restarting) { location.reload(); return; }
    } catch {}
    await new Promise((r) => setTimeout(r, 1000));
  }
  location.reload();
}

async function setKey(key, value) {
  try {
    await api("/api/settings", { body: { key, value } });
    await refresh();
  } catch (e) { toast(e.message, "err"); }
}

async function removeDest(name) {
  const yes = await ask({
    title: L(`移除备份位置「${name}」？`, `Remove backup location “${name}”?`),
    body: L("备份盘上已有的加密文件不会删除。若有仅存于该备份盘的已收起会话，建议先唤醒。", "Existing encrypted files on the destination won't be deleted. Wake any sessions stored only there first."),
    ok: L("移除", "Remove"),
    danger: true,
  });
  if (!yes) return;
  try {
    await api("/api/destinations/" + encodeURIComponent(name), { method: "DELETE" });
  } catch (e) { toast(e.message, "err"); }
  refresh();
}

async function mcpInstall(targets) {
  try {
    const r = await api("/api/mcp/install", { body: { targets } });
    toast(r.lines.join(L("；", "; ")));
  } catch (e) { toast(e.message, "err"); }
}

function folderField(f) {
  f.path = h("input", { type: "text", placeholder: L("选一个文件夹，或粘贴绝对路径", "Choose a folder, or paste an absolute path"), autocomplete: "off" });
  if (S.pickedPath) f.path.value = S.pickedPath;
  const choose = h("button", {
    type: "button",
    class: "btn ghost",
    onclick: async () => {
      choose.disabled = true;
      try {
        const r = await api("/api/pick-folder", { body: {} });
        if (r.path) { f.path.value = r.path; S.pickedPath = r.path; }
      } catch (e) { toast(e.message, "err"); }
      choose.disabled = false;
    },
  }, L("选择…", "Choose…"));
  const drives = h("span", { class: "drives" });
  api("/api/volumes").then((vs) => {
    if (!vs.length) return;
    drives.append(
      h("span", { class: "muted" }, L("检测到：", "Detected: ")),
      ...vs.map((v) => h("button", {
        type: "button",
        class: "btn ghost sm",
        "data-tip": v.path,
        onclick: () => { f.path.value = v.path; S.pickedPath = v.path; },
      }, v.name)),
    );
  }).catch(() => {});
  return h("label", { class: "field full" }, L("文件夹", "Folder"), h("span", { class: "pickrow" }, f.path, choose), drives);
}

function destForm() {
  const kinds = [
    ["folder", L("文件夹 / 移动硬盘 / NAS", "Folder / external drive / NAS")],
    ["webdav", "WebDAV"],
    ["s3", L("对象存储（S3 / R2 / OSS / COS）", "Object storage (S3 / R2 / OSS / COS)")],
  ];
  const f = {};
  const input = (k, label, ph, type, full) => {
    f[k] = h("input", { type: type || "text", placeholder: ph || "", autocomplete: "off" });
    return h("label", { class: "field" + (full ? " full" : "") }, label, f[k]);
  };
  const opt = L("（可选）", " (optional)");
  const fields = {
    folder: [folderField(f)],
    webdav: [
      input("endpoint", L("地址", "URL"), "https://dav.example.com/remote.php/dav/files/me/", "text", true),
      input("username", L("账号", "Username")),
      input("password", L("密码", "Password"), "", "password"),
      input("root", L("子目录", "Subfolder") + opt, "hibernut-store"),
    ],
    s3: [
      input("endpoint", "Endpoint", "https://<account>.r2.cloudflarestorage.com", "text", true),
      input("bucket", "Bucket"),
      input("region", "Region" + opt, "auto"),
      input("access_key_id", "Access Key ID"),
      input("secret_access_key", "Secret Access Key", "", "password"),
      input("root", L("子目录", "Subfolder") + opt, "hibernut-store"),
    ],
  }[S.addDest];
  const kindSel = h("select", { class: "pick", onchange: (e) => { S.addDest = e.target.value; paint(); } },
    kinds.map(([v, l]) => h("option", { value: v, selected: v === S.addDest }, l)));
  const name = h("input", { placeholder: L("可选", "Optional") });
  const save = async (e) => {
    e.target.disabled = true;
    const body = { type: S.addDest, name: name.value.trim() || null };
    for (const [k, node] of Object.entries(f)) body[k] = node.value.trim();
    try {
      const r = await api("/api/destinations", { body });
      await api("/api/settings", { body: { key: "onboarding_done", value: true } }).catch(() => {});
      S.addDest = "";
      S.pickedPath = "";
      toast(r.joined ? L("已连接已有备份，正在读取…", "Found existing backups. Syncing…") : L("已添加，正在首次加密备份…", "Added. Running first backup…"), "info");
      runJob("/api/backup", {}, (j) => toast(j.error ? L("备份出错：", "Backup failed: ") + j.error : L("首次备份完成", "First backup done"), j.error ? "err" : "ok"));
    } catch (err) {
      toast(err.message, "err");
      e.target.disabled = false;
    }
  };
  return h("div", { class: "form" },
    h("label", { class: "field" }, L("类型", "Type"), kindSel),
    h("label", { class: "field" }, L("名称", "Name"), name),
    fields,
    h("span", { class: "full muted small" },
      L("上传前已在本地完成 age 加密，远端无法窥探内容。Google Drive 可在终端运行：", "Encrypted locally before upload. For Google Drive, run: "),
      h("span", { class: "cmd" }, "hibernut dest add gdrive")),
    h("div", { class: "full actions end" },
      h("button", { type: "button", class: "btn ghost", onclick: () => { S.addDest = ""; S.pickedPath = ""; paint(); } }, L("取消", "Cancel")),
      h("button", { type: "button", class: "btn", onclick: save }, L("测试并添加", "Test and add"))));
}

// ------------------------------------------------------------------ Usage Ledger + Canvas Share Card
function tile(v, l, s, good, small, onclick) {
  const attrs = onclick
    ? { class: "tile click", role: "button", tabindex: "0", onclick, onkeydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onclick(); } } }
    : { class: "tile" };
  return h("div", attrs,
    h("span", { class: "v" + (good ? " good" : "") + (small ? " small" : "") }, v),
    h("span", { class: "l" }, l),
    h("span", { class: "s" }, s));
}

const requestsEn = (v) => `${n(v)} request${v === 1 ? "" : "s"}`;
const hitRate = (s) => (s.input + s.cache_read ? Math.round((s.cache_read / (s.input + s.cache_read)) * 100) + "%" : "—");
const modelLabel = (m) => m || L("未知模型", "Unknown model");
const NO_MODEL = "?";
const short = (t) => {
  const s = String(t || "");
  return s.length > 28 ? s.slice(0, 27) + "…" : s;
};

function bucketLabel(ms, unit, isShort) {
  const lang = S.lang === "zh" ? "zh-CN" : "en-US";
  const d = new Date(ms);
  if (unit === "hour") {
    const p = (x) => String(x).padStart(2, "0");
    return isShort ? `${p(d.getHours())}:00` : `${p(d.getHours())}:00 – ${p(d.getHours())}:59`;
  }
  if (unit === "month") return d.toLocaleDateString(lang, isShort ? { year: "2-digit", month: "short" } : { year: "numeric", month: "long" });
  return d.toLocaleDateString(lang, isShort ? { month: "short", day: "numeric" } : { year: "numeric", month: "short", day: "numeric", weekday: "short" });
}

function pickUsage(patch) {
  Object.assign(S.use, { limit: 50, open: "", at: -1, error: "" }, patch, { stale: true });
  paint();
  loadUsage();
}

function showRequests(session) {
  Object.assign(S.use, { range: "all", agent: "", session, by: "request", model: "", sort: "newest", limit: 50, open: "", data: null, reqs: null, at: -1, error: "" });
  go("usage");
}

function took(ms) {
  if (ms == null) return "—";
  if (ms < 59950) return L(`${(ms / 1000).toFixed(1)} 秒`, `${(ms / 1000).toFixed(1)}s`);
  const s = Math.round(ms / 1000);
  return L(`${Math.floor(s / 60)} 分 ${s % 60} 秒`, `${Math.floor(s / 60)}m ${s % 60}s`);
}

async function loadUsage() {
  const u = S.use;
  const seq = (loadUsage.seq = (loadUsage.seq || 0) + 1);
  const p = new URLSearchParams({ range: u.range });
  if (u.agent) p.set("agent", u.agent);
  if (u.session) p.set("session", u.session.key);
  try {
    const q = new URLSearchParams(p);
    if (u.model) q.set("model", u.model === NO_MODEL ? "" : u.model);
    q.set("sort", u.sort);
    q.set("limit", String(u.limit));
    const [data, reqs] = await Promise.all([api("/api/usage?" + p), u.by === "request" ? api("/api/usage/requests?" + q) : null]);
    if (seq !== loadUsage.seq) return;
    if (!u.agent && !u.session && ["7d", "30d", "all"].includes(u.range)) {
      S.share.cache[u.range] = data;
    }
    const shown = JSON.stringify([data, reqs]);
    const auto = !u.stale;
    const same = data.ready && !u.stale && !u.error && shown === loadUsage.shown && $("main").querySelector(".usage");
    loadUsage.shown = shown;
    if (same) return;
    u.data = data;
    if (reqs) u.reqs = reqs;
    u.error = "";
    const ae = document.activeElement;
    if (auto && ae && ae.tagName === "SELECT" && $("main").contains(ae) && $("main").querySelector(".usage")) {
      loadUsage.shown = "";
      return;
    }
  } catch (e) {
    if (seq !== loadUsage.seq) return;
    if (u.stale || !u.data) Object.assign(u, { data: null, reqs: null, error: e.message });
    else toast(e.message, "err");
  }
  u.stale = false;
  if (S.page === "usage") paint();
}

function usagePage() {
  const u = S.use;
  const r = u.data;
  const pick = pickUsage;
  const ranges = [["today", L("今天", "Today")], ["7d", L("7 天", "7 days")], ["30d", L("30 天", "30 days")], ["all", L("全部", "All")]];
  const shareRange = ["7d", "30d", "all"].includes(u.range) ? u.range : "30d";

  const out = [h("div", { class: "filters" },
    h("div", { class: "seg small segs", "data-seg": "usage-range", role: "group", "aria-label": L("时间范围", "Time range") },
      ranges.map(([id, label]) => h("button", {
        type: "button",
        id: "usage-range-" + id,
        class: u.range === id ? "on" : "",
        "aria-pressed": String(u.range === id),
        onclick: () => pick({ range: id }),
      }, label))),
    h("span", { class: "sp" }),
    h("span", { class: "fsel" },
      h("select", { id: "usage-agent", "aria-label": L("工具", "Tool"), onchange: (e) => pick({ agent: e.target.value }) },
        h("option", { value: "" }, L("全部工具", "All tools")),
        Object.entries(AG).map(([k, a]) => h("option", { value: k, selected: u.agent === k }, a.name))),
      h("button", {
        type: "button",
        id: "open-share-card",
        class: "btn sm",
        onclick: () => openShareModal(shareRange),
      }, IC.spark(), L("生成分享卡", "Share card"))))];

  if (u.session) {
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow t" }, L("只看会话：", "Only this session: "), u.session.title || L("(无标题)", "(untitled)")),
      h("button", { type: "button", class: "btn ghost", onclick: () => pick({ session: null }) }, L("看全部会话", "All sessions")))));
  }
  if (!r && u.error) {
    return [...out, h("section", { class: "card" }, h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("读取账本出错：", "Couldn't load usage: ") + u.error),
      h("button", { type: "button", id: "usage-retry", class: "btn", onclick: () => loadUsage() }, L("重试", "Try again"))))];
  }
  if (!r) return [...out, h("section", { class: "card" }, h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")))];

  const sc = S.ov && S.ov.scanning;
  if (!r.ready) {
    const done = sc && sc.stage === "usage" && sc.total > 0 ? Math.round((sc.done / sc.total) * 100) : 0;
    out.push(h("section", { class: "card" }, h("div", { class: "free" }, h("span", { class: "spin" }),
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("正在首次统计所有会话的 Token 账本，数字会陆续更新。", "Counting tokens across all sessions for the first time — numbers will keep updating.")),
        h("div", { class: "bar" + (done ? "" : " indet") }, h("span", { style: `width:${Math.max(3, done)}%` }))))));
  }
  const t = r.total;
  if (!t.calls) {
    if (r.ready) {
      out.push(h("section", { class: "card" }, h("div", { class: "empty" },
        h("span", { class: "ic" }, IC.chart()),
        h("span", { class: "h" }, L("这段时间没有 Token 记录", "No tokens recorded in this period")))));
    }
    return out;
  }

  const body = h("div", { class: "usage" + (u.stale ? " stale" : "") },
    h("section", { class: "card tiles four" },
      tile(fmtTok(t.input + t.output), "Token", L(`输入 ${fmtTok(t.input)} · 输出 ${fmtTok(t.output)}`, `${fmtTok(t.input)} in · ${fmtTok(t.output)} out`)),
      tile(fmtTok(t.cache_read), L("缓存读取", "Cache read"), L(`命中率 ${hitRate(t)}`, `${hitRate(t)} hit rate`)),
      tile(n(t.calls), L("请求", "Requests"), t.reasoning ? L(`思考 ${fmtTok(t.reasoning)}（含在输出）`, `${fmtTok(t.reasoning)} thinking, in output`) : ""),
      tile(fmtUsd(t), L("API 标价折算", "API list-price equiv."), t.unpriced_calls ? L(`${n(t.unpriced_calls)} 次无公开牌价`, `${requestsEn(t.unpriced_calls)} unpriced`) : L("折算参考，非实际账单", "Reference value, not a bill"))),
    usageChart(r),
    usageTable(r),
    h("p", { class: "note" }, L(
      "仅统计本机用量（含子代理与后台任务）。费用按各厂商公开 API 标价折算；会话收起或清理后，历史账本数字依然完整保留。",
      "Counts usage on this Mac (sub-agents and background runs included) at public API list prices. Ledger totals persist even after sessions are put away.",
    )));
  out.push(body);
  return out;
}

function niceMax(v) {
  const p = 10 ** Math.floor(Math.log10(Math.max(v, 1)));
  return [1, 2, 4, 5, 10].map((m) => m * p).find((x) => x >= v);
}

function usageChart(r) {
  const bs = r.buckets;
  const top = niceMax(Math.max(...bs.map((b) => b.input + b.output), 1));
  const pct = (v) => (v / top) * 100;
  const title = { hour: L("每小时 Token", "Tokens by hour"), day: L("每日 Token", "Tokens by day"), month: L("每月 Token", "Tokens by month") }[r.unit];
  const mainEl = $("main");
  const wHint = (mainEl && mainEl.clientWidth) ? mainEl.clientWidth : 780;
  const step = Math.ceil(bs.length / Math.max(2, Math.min(7, Math.floor((wHint - 110) / 76))));
  let at = -1;
  const back = Math.min(S.use.at, bs.length - 1);
  let tipEl = null;

  const cols = bs.map((b, i) => h("div", { class: "col", onpointerenter: () => show(i) },
    h("div", { class: "stack" },
      pct(b.output) >= 0.6 ? h("span", { class: "out", style: `height:${pct(b.output)}%` }) : null,
      b.input ? h("span", { class: "in", style: `height:${pct(b.input)}%` }) : null)));

  const plot = h("div", {
    class: "plot",
    id: "usage-plot",
    tabindex: "0",
    role: "group",
    "aria-label": L(`${title}，用左右方向键查看`, `${title}. Use arrow keys to inspect.`),
    onpointerleave: () => hide(),
    onblur: () => { hide(); S.use.at = -1; },
    onfocus: () => { if (back >= 0 && at < 0) { S.use.at = back; show(back); } },
    onkeydown: (e) => {
      const to = { ArrowLeft: at < 0 ? bs.length - 1 : at - 1, ArrowRight: at + 1, Home: 0, End: bs.length - 1 }[e.key];
      if (to == null) return;
      e.preventDefault();
      S.use.at = Math.max(0, Math.min(bs.length - 1, to));
      show(S.use.at);
    },
  }, h("div", { class: "cols" }, cols));

  const live = h("span", { class: "sr", "aria-live": "polite" });
  function hide() {
    if (at >= 0 && cols[at]) cols[at].classList.remove("on");
    at = -1;
    if (tipEl) tipEl.remove();
    tipEl = null;
  }
  function show(i) {
    if (i === at || !bs[i]) return;
    hide();
    at = i;
    const b = bs[i];
    cols[i].classList.add("on");
    const line = (key, v, l) => h("span", { class: "tl" }, h("i", { class: key }), h("b", {}, v), l);
    tipEl = h("div", { class: "chart-tip" },
      h("span", { class: "when" }, bucketLabel(b.start, r.unit)),
      line("out", fmtTok(b.output), L("输出", "output")),
      line("in", fmtTok(b.input), L("输入", "input")),
      line("", fmtTok(b.cache_read), L("缓存读取", "cache read")),
      b.calls ? line("", fmtUsd(b), L("标价折算", "list price")) : null);
    plot.append(tipEl);
    const c = cols[i];
    const w = tipEl.offsetWidth;
    const right = c.offsetLeft + c.offsetWidth + 8;
    tipEl.style.left = (right + w > plot.clientWidth ? Math.max(0, c.offsetLeft - w - 8) : right) + "px";
    live.textContent = document.activeElement === plot ? tipEl.textContent.replace(/\s+/g, " ") : "";
  }

  return h("section", { class: "card chart" },
    h("div", { class: "chart-head" },
      h("span", { class: "t" }, title),
      h("span", { class: "legend" }, h("i", { class: "in" }), L("输入", "Input"), h("i", { class: "out" }), L("输出", "Output"))),
    h("div", { class: "chart-body" },
      h("div", { class: "yaxis", "aria-hidden": "true" }, [top, top / 2, 0].map((v) => h("span", {}, fmtTok(v).replace(".0", "")))),
      plot),
    h("div", { class: "xaxis", "aria-hidden": "true" }, bs.map((b, i) => h("span", {}, i % step === 0 ? h("em", {}, bucketLabel(b.start, r.unit, true)) : null))),
    live);
}

function usageTable(r) {
  const u = S.use;
  const time = { hour: L("小时", "Hour"), day: L("日期", "Day"), month: L("月份", "Month") }[r.unit];
  const tabs = [["model", L("模型", "Model")], ["tool", L("工具", "Tool")], ["time", time], ["request", L("请求", "Requests")]];
  const rows = u.by === "tool"
    ? r.agents.map((a) => ({ name: a.name, s: a }))
    : u.by === "time"
      ? r.buckets.filter((b) => b.calls).reverse().map((b) => ({ name: bucketLabel(b.start, r.unit), s: b }))
      : r.models.map((m) => ({ name: modelLabel(m.model), sub: m.agents.map((a) => (AG[a] && AG[a].name) || a).join(L("、", ", ")), s: m }));
  const max = Math.max(...rows.map((x) => x.s.input + x.s.output), 1);
  const all = Math.max(r.total.input + r.total.output, 1);
  const share = (s) => {
    const p = ((s.input + s.output) / all) * 100;
    return p > 0 && p < 1 ? "<1%" : Math.round(p) + "%";
  };
  const head = h("div", { class: "table-head" },
    h("div", { class: "seg small", "data-seg": "usage-by", role: "group", "aria-label": L("分组", "Group by") },
      tabs.map(([id, label]) => h("button", {
        type: "button",
        id: "usage-by-" + id,
        class: u.by === id ? "on" : "",
        "aria-pressed": String(u.by === id),
        onclick: () => { if (id === "request") pickUsage({ by: id }); else { u.by = id; paint(); } },
      }, label))));
  if (u.by === "request") return requestTable(r, head);
  return h("section", { class: "card" }, head,
    h("div", { class: "table-wrap" }, h("table", { class: "utable" },
      h("thead", {}, h("tr", {}, [
        tabs.find((x) => x[0] === u.by)[1],
        L("占比", "Share"),
        L("输入", "Input"),
        L("输出", "Output"),
        L("缓存读取", "Cache read"),
        L("命中率", "Hit rate"),
        L("请求", "Requests"),
        L("标价折算", "List equiv."),
      ].map((c) => h("th", { scope: "col" }, c)))),
      h("tbody", {}, rows.map(({ name, sub, s }) => h("tr", {},
        h("th", { scope: "row" }, h("span", { class: "nm" }, name), sub ? h("span", { class: "sub" }, sub) : null),
        h("td", { class: "share" }, h("span", { class: "meter" }, h("span", { style: `width:${((s.input + s.output) / max) * 100}%` })), h("span", { class: "pc" }, share(s))),
        h("td", {}, fmtTok(s.input)),
        h("td", {}, fmtTok(s.output)),
        h("td", {}, fmtTok(s.cache_read)),
        h("td", {}, hitRate(s)),
        h("td", {}, n(s.calls)),
        h("td", {}, fmtUsd(s))))))));
}

const KIND = {
  subagent: () => L("子代理", "Sub-agent"),
  background: () => L("后台任务", "Background run"),
  compact: () => L("压缩上下文", "Compaction"),
};
const reqCost = (q) => (q.unpriced_calls ? "—" : q.cost > 0 && q.cost < 0.00005 ? "<$0.0001" : "$" + q.cost.toFixed(q.cost < 1 ? 4 : 2));
function reqTime(ms) {
  const d = new Date(ms);
  const time = d.toLocaleTimeString("en-GB");
  return d.toDateString() === new Date().toDateString()
    ? time
    : `${d.toLocaleDateString(S.lang === "zh" ? "zh-CN" : "en-US", { month: "short", day: "numeric" })} ${time}`;
}

function requestTable(r, head) {
  const u = S.use;
  head.append(h("span", { class: "sp" }), h("span", { class: "fsel" },
    h("select", { id: "req-model", class: "pick", "aria-label": L("模型", "Model"), onchange: (e) => pickUsage({ model: e.target.value }) },
      h("option", { value: "" }, L("全部模型", "All models")),
      [...new Set([...r.models.map((m) => m.model || NO_MODEL), ...(u.model ? [u.model] : [])])].map((m) =>
        h("option", { value: m, selected: u.model === m }, m === NO_MODEL ? modelLabel("") : m))),
    h("select", { id: "req-sort", class: "pick", "aria-label": L("排序", "Sort"), onchange: (e) => pickUsage({ sort: e.target.value }) },
      [["newest", L("最近的在前", "Newest first")], ["tokens", L("Token 最多", "Most tokens")], ["slowest", L("耗时最长", "Slowest")]]
        .map(([v, l]) => h("option", { value: v, selected: u.sort === v }, l)))));
  if (!u.reqs) return h("section", { class: "card" }, head, h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")));
  const { items, total } = u.reqs;
  if (!items.length) return h("section", { class: "card" }, head, h("div", { class: "empty" }, h("span", { class: "h" }, L("没有符合的请求", "No matching requests"))));
  const cols = [L("模型", "Model"), L("时间", "Time"), L("输入", "Input"), L("输出", "Output"), L("缓存读取", "Cache read"), L("耗时", "Took"), L("标价折算", "List equiv.")];
  const rows = items.flatMap((q) => {
    const open = u.open === q.id;
    const flip = () => { u.open = open ? "" : q.id; paint(); const b = $("req-" + q.id); if (b) b.focus({ preventScroll: true }); };
    const row = h("tr", { class: "rq" + (open ? " open" : ""), onclick: () => { if (!String(getSelection())) flip(); } },
      h("th", { scope: "row" },
        h("button", { type: "button", id: "req-" + q.id, class: "nm", "aria-expanded": String(open), onclick: stop(flip) }, modelLabel(q.model)),
        h("span", { class: "sub" }, [(AG[q.agent] && AG[q.agent].name) || q.agent, q.effort, KIND[q.kind] && KIND[q.kind](), q.title].filter(Boolean).join(" · "))),
      h("td", {}, reqTime(q.ts)),
      h("td", {}, fmtTok(q.input)),
      h("td", {}, fmtTok(q.output)),
      h("td", {}, fmtTok(q.cache_read)),
      h("td", {}, took(q.ms)),
      h("td", {}, reqCost(q)));
    return open ? [row, h("tr", { class: "rq-detail" }, h("td", { colspan: String(cols.length) }, requestDetail(q)))] : [row];
  });
  return h("section", { class: "card" }, head,
    h("div", { class: "table-wrap" }, h("table", { class: "utable reqs" },
      h("thead", {}, h("tr", {}, cols.map((c) => h("th", { scope: "col" }, c)))),
      h("tbody", {}, rows))),
    h("div", { class: "more" },
      h("span", {}, L(`${n(items.length)} / ${n(total)} 次请求`, `${n(items.length)} of ${requestsEn(total)}`)),
      items.length < total && u.limit < 500
        ? h("button", { type: "button", id: "usage-more", class: "btn ghost", onclick: () => pickUsage({ limit: Math.min(500, u.limit + 100), open: u.open }) }, L("显示更多", "Show more"))
        : null));
}

function requestDetail(q) {
  const lang = S.lang === "zh" ? "zh-CN" : "en-US";
  const prompt = q.input + q.cache_read;
  const pairs = [
    [L("模型", "Model"), modelLabel(q.model) + (q.raw_model && q.raw_model !== q.model ? L(`（原始值 ${q.raw_model}）`, ` (raw ${q.raw_model})`) : "")],
    [L("时间", "Time"), new Date(q.ts).toLocaleString(lang)],
    [L("来源", "From"), [(AG[q.agent] && AG[q.agent].name) || q.agent, KIND[q.kind] ? KIND[q.kind]() : L("主对话", "Main conversation")].join(" · ")],
    [L("思考强度", "Effort"), q.effort ? q.effort + (q.fast ? L(" · 快速模式", " · fast mode") : "") : ""],
    [L("发送上下文", "Context sent"), L(`${n(prompt)} token，${hitRate(q)} 来自缓存`, `${n(prompt)} tokens, ${hitRate(q)} from cache`)],
    [L("新输入", "New input"), n(q.input - q.cache_write)],
    [L("缓存写入", "Cache write"), q.cache_write ? n(q.cache_write) + (q.cache_write_1h ? L(`（${n(q.cache_write_1h)} 保留 1 小时）`, ` (${n(q.cache_write_1h)} 1h)`) : "") : ""],
    [L("缓存读取", "Cache read"), n(q.cache_read)],
    [L("输出", "Output"), n(q.output) + (q.reasoning ? L(`（思考 ${n(q.reasoning)}）`, ` (${n(q.reasoning)} thinking)`) : "")],
    [L("耗时", "Duration"), q.ms == null ? "" : took(q.ms)],
    [L("标价折算", "List equiv."), reqCost(q)],
    [L("请求 ID", "Request ID"), q.request],
  ].filter(([, v]) => v);
  return h("div", { class: "rq-box" },
    h("dl", {}, pairs.flatMap(([k, v]) => [h("dt", {}, k), h("dd", {}, v)])),
    h("div", { class: "acts" },
      q.session ? h("button", {
        type: "button",
        class: "btn ghost",
        onclick: () => openTranscript({ key: q.session, title: q.title }),
      }, L("查看对话内容", "Open transcript")) : null,
      S.use.session ? null : h("button", {
        type: "button",
        class: "btn ghost",
        onclick: () => { pickUsage({ session: { key: q.session, title: q.title }, range: "all" }); $("pane").scrollTop = 0; },
      }, L("只看这个会话的请求", "Only this session's requests"))));
}

// ------------------------------------------------------------------ Retina <canvas> Usage Share Card
/** Strictly sanitize model identifiers so no path/email/username can ever appear on a share card. */
function safeShareModelName(raw) {
  const s = String(raw || "").trim();
  if (!s) return L("未知模型", "Unknown model");
  if (s.includes("@") || s.startsWith("/") || s.startsWith("~") || /^[A-Za-z]:\\/.test(s)) {
    const tail = s.split(/[\\/@:]/).filter(Boolean).pop() || "";
    return tail.replace(/[^A-Za-z0-9._-]/g, "").slice(0, 26) || L("自定义模型", "Custom model");
  }
  const last = s.includes("/") ? s.split("/").pop() : s;
  const clean = last.replace(/[^A-Za-z0-9._ -]/g, "").trim();
  return (clean.length > 26 ? clean.slice(0, 25) + "…" : clean) || L("未知模型", "Unknown model");
}

function roundRectPath(ctx, x, y, w, ht, r) {
  const rad = Math.min(r, w / 2, ht / 2);
  ctx.beginPath();
  ctx.moveTo(x + rad, y);
  ctx.arcTo(x + w, y, x + w, y + ht, rad);
  ctx.arcTo(x + w, y + ht, x, y + ht, rad);
  ctx.arcTo(x, y + ht, x, y, rad);
  ctx.arcTo(x, y, x + w, y, rad);
  ctx.closePath();
}

function drawShareCard(canvas, report, theme, range) {
  const W = 1200;
  const H = 675;
  canvas.width = W;
  canvas.height = H;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const dark = theme !== "light";
  const pal = dark
    ? {
        bg0: "#0D0F14",
        bg1: "#141822",
        card: "rgba(255,255,255,0.045)",
        card2: "rgba(255,255,255,0.065)",
        border: "rgba(255,255,255,0.11)",
        fg1: "#F4F5F8",
        fg2: "#C4C7D0",
        fg3: "#8B909E",
        track: "rgba(255,255,255,0.09)",
        pillBg: "rgba(94,140,255,0.16)",
        pillFg: "#9EB7FF",
        accent: "#5D8BFF",
        green: "#3AD26A",
        warm: "#F08C69",
        codex: "#9898A6",
        logoBg: "#F4F5F8",
        logoFg: "#11131A",
      }
    : {
        bg0: "#FAF8F4",
        bg1: "#F0EDE5",
        card: "rgba(255,255,255,0.88)",
        card2: "#FFFFFF",
        border: "rgba(24,24,28,0.10)",
        fg1: "#18181B",
        fg2: "#3F3F46",
        fg3: "#71717A",
        track: "rgba(24,24,28,0.08)",
        pillBg: "#E6EEFD",
        pillFg: "#2454C4",
        accent: "#3B6FE0",
        green: "#1D833A",
        warm: "#C65A38",
        codex: "#3F3F46",
        logoBg: "#18181B",
        logoFg: "#FAF8F4",
      };

  const fontSans = '-apple-system, BlinkMacSystemFont, "SF Pro Display", "PingFang SC", "Helvetica Neue", sans-serif';
  const fontMono = 'ui-monospace, "SF Mono", Menlo, Consolas, monospace';

  // Background gradient + soft ambient glows
  const bg = ctx.createLinearGradient(0, 0, W, H);
  bg.addColorStop(0, pal.bg0);
  bg.addColorStop(1, pal.bg1);
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, W, H);

  const glow1 = ctx.createRadialGradient(1040, 80, 20, 1040, 80, 460);
  glow1.addColorStop(0, dark ? "rgba(93,139,255,0.18)" : "rgba(59,111,224,0.10)");
  glow1.addColorStop(1, "rgba(93,139,255,0)");
  ctx.fillStyle = glow1;
  ctx.fillRect(0, 0, W, H);

  const glow2 = ctx.createRadialGradient(180, 610, 20, 180, 610, 420);
  glow2.addColorStop(0, dark ? "rgba(217,119,87,0.14)" : "rgba(217,119,87,0.09)");
  glow2.addColorStop(1, "rgba(217,119,87,0)");
  ctx.fillStyle = glow2;
  ctx.fillRect(0, 0, W, H);

  // Outer card frame
  roundRectPath(ctx, 24, 24, W - 48, H - 48, 26);
  ctx.strokeStyle = pal.border;
  ctx.lineWidth = 1.5;
  ctx.stroke();

  // Header: Brand logo + Period badge
  roundRectPath(ctx, 56, 52, 42, 42, 12);
  ctx.fillStyle = pal.logoBg;
  ctx.fill();
  ctx.save();
  ctx.translate(56, 52);
  ctx.scale(42 / 28, 42 / 28);
  if (typeof Path2D === "function") {
    const glyph = new Path2D("M8 17c0-4 3-7 7-7 2.5 0 4.5 1.5 5 3.5-1.5-.8-3.2-.6-4.3.5-1.4 1.4-1.2 3.6.2 4.8-2.4 1.6-7.9 1.2-7.9-1.8z");
    ctx.fillStyle = pal.logoFg;
    ctx.fill(glyph);
  }
  ctx.restore();

  ctx.fillStyle = pal.fg1;
  ctx.font = `700 26px ${fontSans}`;
  ctx.textBaseline = "middle";
  ctx.fillText("hibernut", 112, 66);

  ctx.fillStyle = pal.fg3;
  ctx.font = `500 15px ${fontSans}`;
  ctx.fillText(L("本地 AI 编程记忆与 Token 账本", "Local AI Coding Memory & Usage Ledger"), 112, 89);

  const rangeLabel = {
    "30d": L("近 30 天 · 30D", "LAST 30 DAYS"),
    "7d": L("近 7 天 · 7D", "LAST 7 DAYS"),
    all: L("全部累计 · ALL", "ALL TIME"),
  }[range] || L("近 30 天 · 30D", "LAST 30 DAYS");

  ctx.font = `600 15px ${fontSans}`;
  const pillW = Math.ceil(ctx.measureText(rangeLabel).width) + 34;
  const pillX = W - 56 - pillW;
  roundRectPath(ctx, pillX, 55, pillW, 36, 18);
  ctx.fillStyle = pal.pillBg;
  ctx.fill();
  ctx.fillStyle = pal.pillFg;
  ctx.textAlign = "center";
  ctx.fillText(rangeLabel, pillX + pillW / 2, 73);
  ctx.textAlign = "left";

  // Totals extraction (pure numbers only)
  const tot = (report && report.total) || { input: 0, output: 0, cache_read: 0, calls: 0, cost: 0, unpriced_calls: 0 };
  const freshTokens = (tot.input || 0) + (tot.output || 0);
  const promptSum = (tot.input || 0) + (tot.cache_read || 0);
  const cachePct = promptSum > 0 ? Math.round(((tot.cache_read || 0) / promptSum) * 100) + "%" : "0%";
  const costText = fmtUsd(tot) === "—" ? "$0.00" : fmtUsd(tot);

  // Hero Metric Block
  ctx.fillStyle = pal.fg3;
  ctx.font = `600 15px ${fontSans}`;
  ctx.fillText(L("累计消耗 TOKENS（输入 + 输出）", "TOTAL TOKENS (INPUT + OUTPUT)"), 58, 134);

  ctx.fillStyle = pal.fg1;
  ctx.font = `750 72px ${fontSans}`;
  const heroText = fmtTok(freshTokens);
  ctx.fillText(heroText, 56, 192);

  ctx.fillStyle = pal.fg2;
  ctx.font = `500 17px ${fontSans}`;
  ctx.fillText(
    L(`输入 ${fmtTok(tot.input || 0)}  ·  输出 ${fmtTok(tot.output || 0)}  ·  缓存读取 ${fmtTok(tot.cache_read || 0)}`,
      `In ${fmtTok(tot.input || 0)}  ·  Out ${fmtTok(tot.output || 0)}  ·  Cache read ${fmtTok(tot.cache_read || 0)}`),
    58,
    244,
  );

  // Right Stat Tiles (List-Price Equiv & Cache Hit Rate)
  const statBoxes = [
    {
      x: 632,
      w: 266,
      label: L("API 标价折算", "API LIST-PRICE EQUIV."),
      val: `≈ ${costText}`,
      valColor: pal.warm,
      sub: L(`${n(tot.calls || 0)} 次模型请求`, `${n(tot.calls || 0)} model requests`),
    },
    {
      x: 914,
      w: 230,
      label: L("缓存命中率", "CACHE HIT RATE"),
      val: cachePct,
      valColor: pal.green,
      sub: L(`省下大量重复上下文`, `Prompt cache efficiency`),
    },
  ];

  for (const sb of statBoxes) {
    roundRectPath(ctx, sb.x, 122, sb.w, 136, 18);
    ctx.fillStyle = pal.card2;
    ctx.fill();
    ctx.strokeStyle = pal.border;
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.fillStyle = pal.fg3;
    ctx.font = `600 13.5px ${fontSans}`;
    ctx.fillText(sb.label, sb.x + 22, 150);

    ctx.fillStyle = sb.valColor;
    ctx.font = `700 34px ${fontSans}`;
    ctx.fillText(sb.val, sb.x + 22, 192);

    ctx.fillStyle = pal.fg2;
    ctx.font = `500 14.5px ${fontSans}`;
    ctx.fillText(sb.sub, sb.x + 22, 232);
  }

  // Middle Bento Left: Tool Share (Claude Code / Codex / Antigravity)
  const boxY = 282;
  const boxH = 292;
  roundRectPath(ctx, 56, boxY, 526, boxH, 20);
  ctx.fillStyle = pal.card;
  ctx.fill();
  ctx.strokeStyle = pal.border;
  ctx.stroke();

  ctx.fillStyle = pal.fg1;
  ctx.font = `650 18px ${fontSans}`;
  ctx.fillText(L("工具占比", "Tool Share"), 82, boxY + 34);

  const rawAgents = Array.isArray(report && report.agents) ? report.agents : [];
  const toolOrder = ["claude", "codex", "agy"];
  const toolColors = { claude: "#D97757", codex: pal.codex, agy: pal.accent };
  const toolRows = toolOrder.map((key) => {
    const found = rawAgents.find((a) => a.agent === key);
    const tks = found ? ((found.input || 0) + (found.output || 0)) : 0;
    return { key, name: AG[key].name, tokens: tks, color: toolColors[key] };
  }).sort((a, b) => b.tokens - a.tokens);

  const toolSum = Math.max(toolRows.reduce((acc, x) => acc + x.tokens, 0), 1);

  // Stacked horizontal bar
  const barX = 82;
  const barY = boxY + 62;
  const barW = 474;
  const barH = 18;
  roundRectPath(ctx, barX, barY, barW, barH, 9);
  ctx.fillStyle = pal.track;
  ctx.fill();

  const activeTools = toolRows.filter((t) => t.tokens > 0);
  if (activeTools.length) {
    ctx.save();
    roundRectPath(ctx, barX, barY, barW, barH, 9);
    ctx.clip();
    let curX = barX;
    activeTools.forEach((tr, idx) => {
      const segW = idx === activeTools.length - 1 ? (barX + barW - curX) : Math.max(6, Math.round((tr.tokens / toolSum) * barW));
      ctx.fillStyle = tr.color;
      ctx.fillRect(curX, barY, segW, barH);
      curX += segW;
    });
    ctx.restore();
  }

  toolRows.forEach((tr, idx) => {
    const ry = boxY + 114 + idx * 54;
    ctx.beginPath();
    ctx.arc(barX + 7, ry, 6, 0, Math.PI * 2);
    ctx.fillStyle = tr.color;
    ctx.fill();

    ctx.fillStyle = pal.fg1;
    ctx.font = `600 17px ${fontSans}`;
    ctx.fillText(tr.name, barX + 24, ry);

    const pctNum = freshTokens > 0 ? Math.round((tr.tokens / toolSum) * 100) : 0;
    const pctStr = tr.tokens > 0 && pctNum === 0 ? "<1%" : `${pctNum}%`;
    ctx.textAlign = "right";
    ctx.fillStyle = pal.fg1;
    ctx.font = `600 16.5px ${fontMono}`;
    ctx.fillText(fmtTok(tr.tokens), barX + barW - 64, ry);
    ctx.fillStyle = pal.fg3;
    ctx.fillText(pctStr, barX + barW, ry);
    ctx.textAlign = "left";
  });

  // Middle Bento Right: Top 3 Models
  roundRectPath(ctx, 602, boxY, 542, boxH, 20);
  ctx.fillStyle = pal.card;
  ctx.fill();
  ctx.strokeStyle = pal.border;
  ctx.stroke();

  ctx.fillStyle = pal.fg1;
  ctx.font = `650 18px ${fontSans}`;
  ctx.fillText(L("主力模型 Top 3", "Top 3 Models"), 628, boxY + 34);

  const models = (Array.isArray(report && report.models) ? report.models : []).slice(0, 3);
  const topModelTokens = Math.max(...models.map((m) => (m.input || 0) + (m.output || 0)), 1);
  const mBarX = 628;
  const mBarW = 490;

  if (!models.length) {
    ctx.fillStyle = pal.fg3;
    ctx.font = `500 16px ${fontSans}`;
    ctx.fillText(L("暂无模型记录", "No model usage in this period"), mBarX, boxY + 135);
  } else {
    models.forEach((m, idx) => {
      const my = boxY + 80 + idx * 70;
      const mTok = (m.input || 0) + (m.output || 0);
      const pctNum = freshTokens > 0 ? Math.round((mTok / Math.max(freshTokens, 1)) * 100) : 0;
      const pctStr = mTok > 0 && pctNum === 0 ? "<1%" : `${pctNum}%`;

      ctx.fillStyle = pal.fg1;
      ctx.font = `600 16px ${fontMono}`;
      ctx.fillText(safeShareModelName(m.model), mBarX, my);

      ctx.textAlign = "right";
      ctx.fillStyle = pal.fg2;
      ctx.font = `600 15.5px ${fontMono}`;
      ctx.fillText(`${fmtTok(mTok)} · ${pctStr}`, mBarX + mBarW, my);
      ctx.textAlign = "left";

      roundRectPath(ctx, mBarX, my + 18, mBarW, 10, 5);
      ctx.fillStyle = pal.track;
      ctx.fill();

      const fillW = Math.max(10, Math.round((mTok / topModelTokens) * mBarW));
      roundRectPath(ctx, mBarX, my + 18, fillW, 10, 5);
      ctx.fillStyle = idx === 0 ? pal.accent : idx === 1 ? pal.warm : pal.green;
      ctx.fill();
    });
  }

  // Footer: Butler Memory/Space Summary + Clean Watermark (zero paths/names/emails)
  const o = S.ov || {};
  const mem = o.memory || S.mem.status || {};
  const remembered = Math.max(Number(o.sessions || 0), Number(mem.indexed_sessions || 0));
  const freedBytes = overviewMetrics(o).freed;
  const freedLabel = freedBytes > 0 ? bytes(freedBytes) : "0 GB";

  const footLeft = L(
    `已记住 ${n(remembered)} 个会话 · 腾出 ${freedLabel}`,
    `${n(remembered)} sessions remembered · ${freedLabel} freed`,
  );
  ctx.fillStyle = pal.fg2;
  ctx.font = `600 16px ${fontSans}`;
  ctx.fillText(footLeft, 58, 616);

  ctx.textAlign = "right";
  ctx.fillStyle = pal.fg3;
  ctx.font = `500 15px ${fontSans}`;
  ctx.fillText("hibernut · AI Coding Memory & Usage Ledger", W - 58, 616);
  ctx.textAlign = "left";
}

async function openShareModal(initialRange) {
  if (initialRange && ["7d", "30d", "all"].includes(initialRange)) {
    S.share.range = initialRange;
  }
  const canvas = h("canvas", { id: "share-canvas", width: "1200", height: "675" });
  const dlLink = h("a", {
    id: "share-download-link",
    class: "btn ghost",
    download: "hibernut-usage.png",
    href: "#",
    onclick: () => toast(L("已开始下载 PNG 分享卡", "Downloading PNG share card"), "ok"),
  }, L("下载 PNG", "Download PNG"));

  const copyBtn = h("button", {
    type: "button",
    id: "share-copy-btn",
    class: "btn",
    "data-dlg-ok": "1",
    onclick: () => {
      canvas.toBlob((blob) => {
        if (!blob) { toast(L("生成图片失败", "Couldn't generate PNG"), "err"); return; }
        if (navigator.clipboard && navigator.clipboard.write && typeof ClipboardItem !== "undefined") {
          navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]).then(
            () => toast(L("分享卡图片已复制到剪贴板", "Share card image copied to clipboard"), "ok"),
            () => toast(L("当前环境限制剪贴板写入，请点击「下载 PNG」保存", "Clipboard blocked by browser — click Download PNG instead"), "info"),
          );
        } else {
          toast(L("当前环境不支持复制图片，请点击「下载 PNG」", "Image clipboard unavailable — click Download PNG"), "info");
        }
      }, "image/png");
    },
  }, L("复制图片", "Copy Image"));

  let ctl;
  const themeHost = h("div", { class: "seg small", role: "group", "aria-label": L("卡片主题", "Card theme") });
  const rangeHost = h("div", { class: "seg small", role: "group", "aria-label": L("统计周期", "Time range") });

  const syncDownloadHref = () => {
    try { dlLink.href = canvas.toDataURL("image/png"); } catch {}
  };

  const fallbackReportFromOverview = () => {
    const mu = (S.ov && S.ov.month_usage) || { input: 0, output: 0, cache_read: 0, calls: 0, cost: 0 };
    return { total: mu, agents: [], models: [] };
  };

  const repaintModal = () => {
    themeHost.replaceChildren(
      ...[["dark", L("深色黑曜", "Dark")], ["light", L("浅色纸感", "Light")]].map(([id, label]) =>
        h("button", {
          type: "button",
          class: S.share.theme === id ? "on" : "",
          onclick: () => { S.share.theme = id; repaintModal(); },
        }, label)),
    );
    rangeHost.replaceChildren(
      ...[["30d", L("近 30 天", "30d")], ["7d", L("近 7 天", "7d")], ["all", L("全部", "All")]].map(([id, label]) =>
        h("button", {
          type: "button",
          class: S.share.range === id ? "on" : "",
          onclick: () => { S.share.range = id; ensureRangeData(id); repaintModal(); },
        }, label)),
    );
    placeSegs(dlg);
    const rep = S.share.cache[S.share.range] || (S.share.range === "30d" ? fallbackReportFromOverview() : { total: {}, agents: [], models: [] });
    drawShareCard(canvas, rep, S.share.theme, S.share.range);
    syncDownloadHref();
  };

  const ensureRangeData = async (rg) => {
    if (S.share.cache[rg]) {
      repaintModal();
      return;
    }
    try {
      const rep = await api("/api/usage?range=" + encodeURIComponent(rg));
      S.share.cache[rg] = rep;
      if (S.dlg && S.dlg.el.contains(canvas)) repaintModal();
    } catch (e) {
      toast(e.message, "err");
    }
  };

  const dlg = h("div", { class: "dialog share-dlg", role: "dialog", "aria-modal": "true", "aria-labelledby": "share-dlg-title" },
    h("div", { class: "share-head" },
      h("h2", { id: "share-dlg-title" }, L("用量分享卡", "Usage Share Card")),
      h("button", { type: "button", class: "icon-btn", "aria-label": L("关闭", "Close"), onclick: () => ctl.close(false) }, IC.close())),
    h("div", { class: "share-controls" }, rangeHost, themeHost),
    h("div", { class: "share-stage" }, canvas),
    h("div", { class: "share-foot" },
      h("span", { class: "share-privacy" }, L(
        "隐私承诺：卡片仅绘制汇总数字与公开模型名，绝不包含项目路径、电脑名、账号邮箱或会话标题。",
        "Privacy guarantee: contains aggregated counts & model names only — never paths, hostnames, emails, or titles.",
      )),
      h("div", { class: "actions tight" }, dlLink, copyBtn)));

  ctl = openModal(dlg);
  repaintModal();
  await ensureRangeData(S.share.range);
}

// ----------------------------------------------------------------- Router & Refresh
function go(page, patch) {
  closeActiveDialog(false);
  closeDrawer();
  if (patch) {
    if (patch.findQ !== undefined) {
      S.find.q = patch.findQ;
      if (findSearchInput.el) findSearchInput.el.value = patch.findQ;
      delete patch.findQ;
    }
    if (patch.findAgent !== undefined) { S.find.agent = patch.findAgent; delete patch.findAgent; }
    if (patch.findState !== undefined) { S.find.state = patch.findState; delete patch.findState; }
    Object.assign(S, patch);
  }
  S.page = normPage(page);
  history.replaceState(null, "", "#" + S.page);
  S.moreOpen = "";
  if (!patch || patch.open === undefined) S.open = "";
  paint();
  if (S.page === "find") {
    loadMemoryStatus(true);
    if (S.find.q.trim()) runRecall();
    else loadRows();
  }
  if (S.page === "settings") loadSettings();
  if (S.page === "usage") loadUsage();
}

function paint() {
  paintChrome();
  paintRun();
  const pane = $("pane");
  const main = $("main");
  const same = S.lastPage === S.page;
  const y = pane.scrollTop;
  const ae = document.activeElement;
  const fid = ae && ae.id && main.contains(ae) ? ae.id : null;
  const view = S.page === "find"
    ? findPage()
    : S.page === "settings"
      ? settings()
      : S.page === "usage"
        ? usagePage()
        : home();
  main.replaceChildren(...view.flat().filter(Boolean));
  placeSegs(main);
  if (same) pane.scrollTop = y;
  else {
    pane.scrollTop = 0;
    main.classList.remove("view-in");
    void main.offsetWidth;
    main.classList.add("view-in");
  }
  if (fid && $(fid) && document.activeElement !== $(fid)) $(fid).focus({ preventScroll: true });
  S.lastPage = S.page;
}

function placeSegs(root) {
  for (const seg of root.querySelectorAll(".seg[data-seg]")) {
    const on = seg.querySelector("button.on");
    const ind = seg.querySelector(".seg-ind") || seg.appendChild(h("span", { class: "seg-ind", "aria-hidden": "true" }));
    if (!on) { ind.hidden = true; continue; }
    ind.hidden = false;
    const id = seg.dataset.seg;
    const prev = S.segPos[id];
    const next = { x: on.offsetLeft, w: on.offsetWidth };
    const set = (p) => { ind.style.setProperty("--x", p.x + "px"); ind.style.setProperty("--w", p.w + "px"); };
    ind.classList.add("still");
    set(prev || next);
    void ind.offsetWidth;
    if (prev && (prev.x !== next.x || prev.w !== next.w)) {
      ind.classList.remove("still");
      requestAnimationFrame(() => set(next));
    } else {
      requestAnimationFrame(() => ind.classList.remove("still"));
    }
    S.segPos[id] = next;
  }
}

async function loadSettings() {
  try {
    [S.settings, S.devices] = await Promise.all([api("/api/settings"), api("/api/devices")]);
  } catch (e) { toast(e.message, "err"); }
  if (S.page === "settings") paint();
}

async function refresh(auto) {
  try {
    [S.ov, S.requests, S.devices, S.settings, S.update, S.mem.status] = await Promise.all([
      api("/api/overview"),
      api("/api/requests"),
      api("/api/devices"),
      S.page === "settings"
        ? api("/api/settings").catch((e) => { if (!S.settings) toast(e.message, "err"); return S.settings; })
        : S.settings,
      api("/api/update").catch(() => S.update),
      api("/api/memory/status").catch(() => S.mem.status),
    ]);
  } catch (e) {
    if (S.restarting) return waitForRestart();
    paintChrome();
    $("run-dot").className = "dot red";
    $("run-text").textContent = L("未连接", "Not connected");
    $("page-tools").replaceChildren();
    $("main").replaceChildren(h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.plug()),
      h("span", { class: "h selectable" }, L("连不上 hibernut（请确认正在运行）：", "Can't reach hibernut (is it running?): ") + e.message)));
    return;
  }
  if (S.ov.lang) S.lang = S.ov.lang;
  if (S.ov.scanning && S.ov.scanning.running && !S.scanTimer) {
    S.scanTimer = setTimeout(() => { S.scanTimer = null; refresh(true); }, 1500);
  } else if (S.mem.status && S.mem.status.backfill_running && !S.scanTimer) {
    S.scanTimer = setTimeout(() => { S.scanTimer = null; refresh(true); }, 2500);
  }

  if (S.page === "find") {
    paintChrome();
    paintRun();
    if ($("mem-status-host")) $("mem-status-host").replaceChildren(...compactMemoryBars());
    if (!S.find.q.trim()) await loadRows();
    else if (!auto) paint();
    return;
  }
  if (S.page === "usage") {
    paintChrome();
    paintRun();
    await loadUsage();
    return;
  }
  if (auto && S.page === "settings" && S.addDest) {
    paintChrome();
    paintRun();
    return;
  }
  if (auto && S.page === "home" && document.activeElement && document.activeElement.tagName === "INPUT") {
    paintChrome();
    paintRun();
    return;
  }
  paint();
}

// ------------------------------------------------------- Event Listeners & Desktop Shell
$("tabs").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b) go(b.dataset.tab);
});
$("backup-now").addEventListener("click", () => runJob("/api/backup", {}, (j) => {
  if (j.error) return toast(L("备份出错：", "Backup failed: ") + j.error, "err");
  const b = j.result.backup;
  toast(b.snapshots
    ? L(`已备份 ${b.snapshots} 个有变化的会话，新增 ${bytes(b.new_bytes)}`, `Backed up ${b.snapshots} changed sessions (${bytes(b.new_bytes)} new)`)
    : L("所有备份都已是最新", "Everything is up to date"));
}));
window.addEventListener("hashchange", () => {
  const p = hashPage();
  if (p !== S.page) go(p);
});
$("drawer-close").addEventListener("click", closeDrawer);
$("pane").addEventListener("scroll", () => {
  const f = $("main").querySelector(".filters");
  if (f) {
    f.classList.toggle("stuck", $("pane").scrollTop > 12);
    $("main").style.setProperty("--filters-h", f.offsetHeight + "px");
  }
}, { passive: true });
$("drawer").addEventListener("click", (e) => { if (e.target.id === "drawer") closeDrawer(); });
document.addEventListener("click", (e) => {
  if (S.moreOpen && !(e.target.closest && e.target.closest(".more-wrap"))) {
    S.moreOpen = "";
    if (S.page === "find") paintFindResults();
  }
});

const ROOT = document.documentElement;
if (window.ipc && ROOT.classList.contains("mac")) {
  document.addEventListener("mousedown", (e) => {
    if (e.button !== 0) return;
    const t = e.target;
    if (!t.closest || !t.closest("[data-drag]") || t.closest("button,input,select,textarea,a,summary,[data-no-drag]")) return;
    if (e.detail === 2) { window.ipc.postMessage("zoom"); return; }
    window.ipc.postMessage("drag");
  });
}
document.addEventListener("keydown", (e) => {
  if (!e.metaKey && !e.ctrlKey && !e.altKey && /^(Tab|Arrow\w+|Home|End|PageUp|PageDown)$/.test(e.key)) ROOT.dataset.kbd = "";
}, true);
document.addEventListener("pointerdown", () => { delete ROOT.dataset.kbd; }, true);

const setActive = () => { if (document.hasFocus()) ROOT.dataset.active = ""; else delete ROOT.dataset.active; };
window.addEventListener("focus", setActive);
window.addEventListener("blur", setActive);
setActive();

document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener("drop", (e) => e.preventDefault());

document.addEventListener("keydown", (e) => {
  if (S.dlg) {
    if (e.key === "Escape") {
      e.preventDefault();
      S.dlg.cancel();
    } else if (e.key === "Enter") {
      const a = document.activeElement;
      if (a && a.tagName === "INPUT" && a.type !== "checkbox") return;
      if (a && (a.tagName === "BUTTON" || a.tagName === "A") && S.dlg.el.contains(a)) return;
      e.preventDefault();
      S.dlg.ok();
    } else if (e.key === "Tab") {
      const focusables = [...S.dlg.el.querySelectorAll("button:not([disabled]), input:not([disabled]), select:not([disabled]), a[href]")];
      if (!focusables.length) return;
      const i = focusables.indexOf(document.activeElement);
      e.preventDefault();
      focusables[(i + (e.shiftKey ? focusables.length - 1 : 1) + focusables.length) % focusables.length].focus();
    }
    return;
  }
  if (e.key === "Escape") {
    if (S.moreOpen) { S.moreOpen = ""; if (S.page === "find") paintFindResults(); return; }
    closeDrawer();
  }
});

const tip = { el: null, timer: 0, target: null };
const hideTip = () => { clearTimeout(tip.timer); tip.target = null; if (tip.el) { tip.el.remove(); tip.el = null; } };
document.addEventListener("mouseover", (e) => {
  const t = e.target.closest && e.target.closest("[data-tip]");
  if (t === tip.target) return;
  hideTip();
  if (!t) return;
  tip.target = t;
  tip.timer = setTimeout(() => {
    if (!document.contains(t)) return;
    const node = h("div", { class: "tip", role: "tooltip" }, t.dataset.tip);
    document.body.append(node);
    const r = t.getBoundingClientRect();
    const w = node.offsetWidth;
    const ht = node.offsetHeight;
    const inRow = !!t.closest(".row");
    let x = inRow ? r.left - 4 : r.left + r.width / 2 - w / 2;
    let y = inRow ? r.top - ht - 6 : r.bottom + 6;
    x = Math.max(8, Math.min(x, innerWidth - w - 8));
    if (inRow && y < 8) y = r.bottom + 6;
    if (!inRow && y + ht > innerHeight - 8) y = r.top - ht - 6;
    node.style.left = x + "px";
    node.style.top = y + "px";
    tip.el = node;
  }, 500);
});
document.addEventListener("mousedown", hideTip, true);
document.addEventListener("scroll", hideTip, true);

(async () => {
  paint();
  await refresh();
  if (S.page === "find") {
    if (S.find.q.trim()) runRecall();
    else loadRows();
  } else if (S.page === "usage") {
    loadUsage();
  } else if (S.page === "settings") {
    loadSettings();
  }
  const j = await api("/api/job").catch(() => null);
  if (j && j.running) pollJob();
  setInterval(() => {
    if (!(S.job && S.job.running) && document.visibilityState === "visible") refresh(true);
  }, 60000);
})();
