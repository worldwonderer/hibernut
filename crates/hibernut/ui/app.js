// hibernut local UI. Plain JS, no build step. All text from sessions goes
// through textContent (never innerHTML): titles and messages are untrusted.
"use strict";

// The desktop shell's init script tags <html> before first paint; repeat it here in case it ran too early.
if (window.__HIBERNUT_DESKTOP__) document.documentElement.classList.add("native", String(window.__HIBERNUT_DESKTOP__));

const PAGES = new Set(["home", "sessions", "memory", "usage", "settings"]);
const hashPage = () => { const p = location.hash.slice(1); return PAGES.has(p) ? p : "home"; };

const S = {
  page: hashPage(),
  lang: (navigator.language || "").toLowerCase().startsWith("zh") ? "zh" : "en",
  ov: null,
  seg: "all",
  agent: "",
  device: "",
  q: "",
  limit: 60,
  open: "",
  mode: "idle",
  detail: null,
  ver: "",
  done: null,
  free: { stage: "idle" }, // old sessions card: idle | confirm | running | done
  settings: null,
  devices: [],
  requests: [],
  adv: false,
  addDest: "",
  keyShown: null,
  job: null,
  pathAsk: null,
  use: { range: "30d", agent: "", session: null, by: "model", data: null, stale: false, model: "", sort: "newest", limit: 50, reqs: null, open: "", at: -1, error: "" }, // usage page
  mem: { q: "", agent: "", project: "", neighbors: 1, limit: 12, status: null, res: null, loading: false, error: "", ctxOpen: {}, projects: [] }, // memory page
  segPos: {}, // last indicator position per segmented control, so it slides instead of jumping
  lastPage: null,
  dlg: null,
};

// ------------------------------------------------------------------- i18n
/** Pick the Chinese or the English text. */
const L = (zh, en) => (S.lang === "zh" ? zh : en);
const AG = {
  claude: { name: "Claude Code", mark: "C" },
  codex: { name: "Codex", mark: ">" },
  agy: { name: "Antigravity", mark: "A" },
};
const stateLabel = (st) => ({
  local: L("在本机", "Here"),
  archived: L("已收起", "Hibernating"),
  moved: L("已移走", "Moved out"),
  gone: L("只在备份里", "In backup"),
  remote: L("在另一台", "Elsewhere"),
}[st] || st);
const rootLabel = (r) => ({
  claude: "Claude Code",
  codex: "Codex",
  "agy-cli": L("Antigravity 命令行", "Antigravity CLI"),
  "agy-ide": L("Antigravity 应用", "Antigravity app"),
}[r.label] || r.label);
const kindLabel = (k) => ({ 文件夹: L("文件夹", "Folder"), 对象存储: L("对象存储", "Object storage") }[k] || k);
const n = (x) => x.toLocaleString(S.lang === "zh" ? "zh-CN" : "en-US");
const sessionsN = (x) => L(`${n(x)} 个会话`, `${n(x)} session${x === 1 ? "" : "s"}`);

// ---------------------------------------------------------------- helpers
function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "style") el.style.cssText = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of kids.flat()) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}
const $ = (id) => document.getElementById(id);
async function api(path, opts = {}) {
  const r = await fetch(path, {
    method: opts.method || (opts.body ? "POST" : "GET"),
    headers: opts.body ? { "content-type": "application/json" } : {},
    body: opts.body ? JSON.stringify(opts.body) : undefined,
    credentials: "same-origin",
  });
  const t = await r.text();
  let j;
  try { j = JSON.parse(t); } catch { j = t; }
  if (!r.ok) throw new Error((j && j.error) || t || r.statusText);
  return j;
}
function bytes(v) {
  if (!v) return "0 B";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (v >= 1000 && i < u.length - 1) { v /= 1000; i++; }
  return (i === 0 ? v : v.toFixed(v >= 100 ? 0 : 1)) + " " + u[i];
}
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
/** Inline SVG from [tag, attrs] pairs (static markup only, never session text). */
function svg(size, kids, vb, sw) {
  const NS = "http://www.w3.org/2000/svg";
  const el = document.createElementNS(NS, "svg");
  const a = { width: size, height: size, viewBox: vb || `0 0 ${size} ${size}`, fill: "none", stroke: "currentColor", "stroke-width": sw || 1.5, "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true" };
  for (const [k, v] of Object.entries(a)) el.setAttribute(k, v);
  for (const [tag, at] of kids) {
    const c = document.createElementNS(NS, tag);
    for (const [k, v] of Object.entries(at)) c.setAttribute(k, v);
    el.append(c);
  }
  return el;
}
const IC = {
  chev: () => svg(12, [["path", { d: "M4.5 2.5 8 6l-3.5 3.5" }]]),
  ok: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "m5.4 8.2 1.8 1.8 3.4-3.7" }]]),
  err: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "M8 4.9v3.6" }], ["path", { d: "M8 11h.01", "stroke-width": 2 }]]),
  info: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "M8 7.4v3.7" }], ["path", { d: "M8 5h.01", "stroke-width": 2 }]]),
  warn: () => svg(16, [["path", { d: "M8 2.6 14.2 13H1.8L8 2.6Z" }], ["path", { d: "M8 6.6v2.9" }], ["path", { d: "M8 11.4h.01", "stroke-width": 2 }]]),
  chart: () => svg(20, [["path", { d: "M3.5 16.5h13M6 13V9.5M10 13V4M14 13V6.5" }]], "0 0 20 20"),
  list: () => svg(20, [["path", { d: "M4 5.5h12M4 10h12M4 14.5h8" }]], "0 0 20 20"),
  search: () => svg(20, [["circle", { cx: 9, cy: 9, r: 5.25 }], ["path", { d: "m13 13 3.5 3.5" }]], "0 0 20 20"),
  plug: () => svg(20, [["path", { d: "M7 3v4M13 3v4M5 7h10v3a5 5 0 0 1-10 0V7Z" }], ["path", { d: "M10 15v2.5" }]], "0 0 20 20"),
  memory: () => svg(20, [["path", { d: "M4.5 3h11A1.5 1.5 0 0 1 17 4.5v11a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 15.5v-11A1.5 1.5 0 0 1 4.5 3Z" }], ["path", { d: "M7.5 3v6.5L10 7.7l2.5 1.8V3" }]], "0 0 20 20"),
  spark: () => svg(18, [["path", { d: "M9 2.2c.5 3.2 1.6 4.3 4.8 4.8-3.2.5-4.3 1.6-4.8 4.8-.5-3.2-1.6-4.3-4.8-4.8 3.2-.5 4.3-1.6 4.8-4.8Z" }], ["path", { d: "M14.2 11.8c.2 1.4.7 1.9 2.1 2.1-1.4.2-1.9.7-2.1 2.1-.2-1.4-.7-1.9-2.1-2.1 1.4-.2 1.9-.7 2.1-2.1Z" }]], "0 0 18 18"),
};
/** One toast at a time: a new one replaces the current; each shows for 4.5 s. kind only picks the icon. */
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
/** A native-feeling confirm dialog (wry has no window.confirm on macOS). Resolves true / false. */
function ask({ title, body, ok, cancel = L("取消", "Cancel"), danger = false }) {
  return new Promise((resolve) => {
    const prev = document.activeElement;
    const done = (v) => {
      if (S.dlg !== ctl) return;
      S.dlg = null;
      modal.classList.add("closing");
      setTimeout(() => modal.remove(), 140);
      if (prev && prev.focus && document.contains(prev)) prev.focus({ preventScroll: true });
      resolve(v);
    };
    const okB = h("button", { type: "button", class: "btn" + (danger ? " danger" : ""), onclick: () => done(true) }, ok);
    const noB = h("button", { type: "button", class: "btn ghost", onclick: () => done(false) }, cancel);
    const modal = h("div", { class: "modal" },
      h("div", { class: "modal-drag", "data-drag": true }),
      h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
        h("h2", { id: "dlg-title" }, title),
        body ? h("p", {}, body) : null,
        h("div", { class: "actions" }, noB, okB)));
    const ctl = { ok: () => done(true), cancel: () => done(false), el: modal };
    S.dlg = ctl;
    $("dialog-host").append(modal);
    okB.focus({ preventScroll: true }); // Enter confirms, as window.confirm did
  });
}
function projName(p) {
  if (!p) return "";
  const parts = p.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || p;
}
/** /Users/me/x → ~/x */
const tilde = (p) => String(p || "").replace(/^(\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)/, "~");
const hasDest = () => !!(S.ov && S.ov.destinations.length);
const destName = () => (S.ov && S.ov.destinations.length ? S.ov.destinations.map((d) => d.name).join(L("、", ", ")) : "");
/** What 收起 would save, from the sampled compression ratio. */
const keepSaves = (raw) => {
  const r = S.ov && S.ov.ratio_estimate;
  return r > 1 ? raw * (1 - 1 / r) : 0;
};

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
    if (S.page === "memory") { loadMemoryStatus(true); }
    await new Promise((r) => setTimeout(r, 700));
  }
  await refresh();
}
function jobError(j) {
  if (!j.error) return null;
  try {
    const e = JSON.parse(j.error);
    if (e.path_gone) return { pathGone: e.path_gone };
  } catch {}
  return { msg: j.error };
}

// ------------------------------------------------------------------ chrome
function paintChrome() {
  document.documentElement.lang = S.lang === "zh" ? "zh-CN" : "en";
  const names = { home: L("概览", "Overview"), sessions: L("会话", "Sessions"), memory: L("记忆", "Memory"), usage: L("用量", "Usage"), settings: L("设置", "Settings") };
  let active = null;
  for (const b of $("tabs").querySelectorAll("button")) {
    const on = b.dataset.page === S.page;
    b.classList.toggle("on", on);
    b.setAttribute("role", "tab");
    b.setAttribute("aria-selected", String(on));
    b.querySelector("span").textContent = names[b.dataset.page];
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
    pill.replaceChildren(h("span", {}, L(`有新版本 ${up.latest}`, `hibernut ${up.latest} is out`)), h("small", {}, L("点击更新", "Click to update")));
    pill.onclick = openUpdate;
  }
  const bn = $("backup-now");
  bn.hidden = !hasDest();
  bn.dataset.tip = L("立即备份", "Back up now");
  bn.setAttribute("aria-label", bn.dataset.tip);
  $("drawer-close").setAttribute("aria-label", L("关闭", "Close"));
  // The Sessions search lives in the toolbar; keep the same element so typing never loses focus.
  const tools = $("page-tools");
  if (S.page === "sessions") { const q = searchBox(); if (q.parentNode !== tools) tools.replaceChildren(q); }
  else if (tools.firstChild) tools.replaceChildren();
  $("drawer-tools-label").textContent = L("显示工具调用", "Show tool calls");
}
function paintRun() {
  const j = S.job;
  const o = S.ov;
  const dot = $("run-dot");
  const txt = $("run-text");
  if (j && j.running) {
    dot.className = "dot orange";
    const names = {
      backup: L("正在备份", "Backing up"), archive: L("正在收起", "Hibernating"), restore: L("正在放回", "Restoring"),
      sync: L("正在同步", "Syncing"), prune: L("正在清理", "Cleaning up"), verify: L("正在校验", "Verifying"),
      request: L("正在执行", "Working"), scan: L("正在读取", "Reading"), usage: L("正在统计 token", "Counting tokens"), upload: L("正在上传", "Uploading"),
      download: L("正在下载", "Downloading"), delete: L("正在删除", "Deleting"),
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
    const label = (["archive", "delete", "restore"].includes(j.kind) ? names[j.kind] : names[j.stage] || names[j.kind]) || L("正在处理", "Working");
    txt.textContent = j.total > 0 ? `${label} ${j.done} / ${j.total}` : label + "…";
  } else if (o && o.scanning && o.scanning.running) {
    dot.className = "dot orange";
    if (o.scanning.stage === "usage") txt.textContent = L("正在统计 token", "Counting tokens") + (o.scanning.total > 0 ? ` ${o.scanning.done} / ${o.scanning.total}` : "…");
    else txt.textContent = o.scanning.total > 0 ? L(`正在扫描会话 ${o.scanning.done} / ${o.scanning.total}`, `Scanning sessions ${o.scanning.done} / ${o.scanning.total}`) : L("正在读取会话…", "Reading sessions…");
  } else if (S.mem.status && S.mem.status.backfill_running) {
    dot.className = "dot orange";
    const ms = S.mem.status;
    txt.textContent = ms.total_sessions > 0 ? L(`正在索引记忆 ${ms.indexed_sessions} / ${ms.total_sessions}`, `Indexing memory ${ms.indexed_sessions} / ${ms.total_sessions}`) : L("正在索引记忆…", "Indexing memory…");
  } else if (o && o.paused) {
    dot.className = "dot gray";
    txt.textContent = L("已暂停", "Paused");
  } else if (o && !o.destinations.length) {
    dot.className = "dot gray";
    txt.textContent = L("还没设置备份", "No backup set up");
  } else if (o) {
    const err = o.destinations.find((d) => d.error);
    dot.className = err ? "dot red" : o.last_backup ? "dot" : "dot gray";
    txt.textContent = err ? L(`${err.name} 出错`, `${err.name} failed`) : o.last_backup ? L(`已备份 · ${ago(o.last_backup)}`, `Backed up · ${ago(o.last_backup)}`) : L("还没有备份", "Not backed up yet");
  }
}

// --------------------------------------------------------------- overview
function home() {
  const o = S.ov;
  if (!o) {
    const sk = () => h("div", { class: "tile" }, h("span", { class: "sk v" }), h("span", { class: "sk l" }), h("span", { class: "sk s" }));
    return [h("section", { class: "card tiles four", "aria-busy": "true", "aria-label": L("加载中…", "Loading…") }, sk(), sk(), sk(), sk())];
  }
  const out = [requestsBanner()];
  const scanning = o.scanning && o.scanning.running;
  const tools = o.agents.length;
  if (o.sessions === 0 && scanning) {
    // First run: the scanning message, shown as a progress card above the usual overview.
    const t = o.scanning.total;
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "spin" }),
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("正在扫描这台电脑上的会话。第一次会久一点，找到的会陆续显示。", "Scanning sessions on this computer. The first time takes a bit — they'll appear here as they're found.")),
        h("div", { class: "bar" + (t > 0 ? "" : " indet") }, h("span", { style: t > 0 ? `width:${Math.max(3, Math.round((o.scanning.done / t) * 100))}%` : "" }))))));
  } else if (o.sessions === 0) out.push(h("p", { class: "lead" },
    L("还没有会话。用过 Claude Code、Codex 或 Antigravity 后，记录会出现在这里。", "No sessions yet. Use Claude Code, Codex, or Antigravity and your sessions will appear here.")));

  const backupTile = !o.destinations.length
    ? tile(L("未设置", "Off"), L("备份", "Backup"), L("添加移动硬盘、NAS 或网盘", "Add a drive, NAS, or cloud storage"), false, true, () => go("settings", { addDest: "folder" }))
    : tile(o.last_backup ? ago(o.last_backup) : "—", L("备份", "Backup"), L(`到 ${destName()}`, `to ${destName()}`), false, true, () => go("settings"));
  const mem = o.memory || S.mem.status;
  const memVal = mem ? (mem.total_chunks ? count(mem.total_chunks) : n(mem.indexed_sessions || 0)) : "—";
  const memSub = mem
    ? (mem.model_ready
        ? L(`已索引 ${n(mem.indexed_sessions || 0)} 个会话 · 语义就绪`, `${n(mem.indexed_sessions || 0)} sessions · semantic ready`)
        : L(`已索引 ${n(mem.indexed_sessions || 0)} 个会话 · 关键词就绪`, `${n(mem.indexed_sessions || 0)} sessions · keyword ready`))
    : L("跨工具原话检索", "Cross-tool verbatim recall");
  const memoryTile = tile(memVal, L("记忆", "Memory"), memSub, false, false, () => go("memory"));
  const hibernating = o.archived + o.moved;
  out.push(h("section", { class: "card tiles four" },
    tile(n(o.here), L("会话在本机", "Sessions here"), hibernating ? L(`另有 ${hibernating} 个已收起或移走`, `+ ${hibernating} hibernating or moved out`) : tools ? L(`来自 ${tools} 个工具`, `from ${tools} tool${tools === 1 ? "" : "s"}`) : "", false, false, () => go("sessions")),
    tile(bytes(o.local_bytes), L("占用空间", "Space used"),
      o.store_local_bytes ? L(`收起的另占 ${bytes(o.store_local_bytes)}`, `+ ${bytes(o.store_local_bytes)} hibernating`) : L(`磁盘还剩 ${bytes(o.free_bytes)}`, `${bytes(o.free_bytes)} free on disk`)),
    memoryTile,
    backupTile));

  if (o.sessions) out.push(oldCard(o));
  const hc = hibernatedCard(o);
  if (hc) out.push(hc);

  if (o.agents.length) {
    out.push(h("span", { class: "label" }, L("各工具", "By tool")));
    out.push(h("section", { class: "card" },
      o.agents.map((a) =>
        h("div", { class: "row click", onclick: () => go("sessions", { agent: a.agent, seg: a.archivable ? "old" : "all" }) },
          h("span", { class: "mark " + a.agent }, AG[a.agent].mark),
          h("span", { class: "grow" },
            h("span", { class: "t" }, a.name),
            h("span", { class: "sub" }, !a.here && a.archived ? L(`${a.archived} 个都已收起或移走`, `All ${a.archived} hibernating or moved out`)
              : `${sessionsN(a.here)} · ${bytes(a.here_bytes)}`
                + (a.archivable ? L(` · 其中 ${a.archivable} 个是旧会话`, ` · ${a.archivable} of them old`) : "")
                + (a.archived ? L(` · 另有 ${a.archived} 个已收起或移走`, ` · + ${a.archived} hibernating or moved out`) : ""))),
          h("span", { class: "btn quiet sm" }, L("查看", "View"), chev())))));
  }

  out.push(h("span", { class: "label" }, L("备份", "Backup")));
  const rows = [];
  for (const d of o.destinations) {
    rows.push(h("div", { class: "row" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, d.name),
        h("span", { class: "sub" }, h("span", { class: d.error ? "dot red" : d.last_sync ? "dot" : "dot gray" }),
          d.error ? L("出错：", "Error: ") + d.error.slice(0, 90) : d.last_sync ? L(`${kindLabel(d.kind)} · ${ago(d.last_sync)}同步 · 已加密`, `${kindLabel(d.kind)} · synced ${ago(d.last_sync)} · encrypted`) : L(`${kindLabel(d.kind)} · 还没同步`, `${kindLabel(d.kind)} · not synced yet`))),
      h("button", { type: "button", class: "btn quiet sm", onclick: () => go("settings") }, L("管理", "Manage"), chev())));
  }
  if (!o.destinations.length) {
    rows.push(h("div", { class: "row" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("还没有备份位置", "No backup location yet")),
        h("span", { class: "sub wrap" }, L("备份加密后直接存到移动硬盘、NAS 或网盘，不占本机空间。", "Encrypted backups go straight to a drive, NAS, or cloud storage, using no space on this computer."))),
      h("button", { class: "btn sm", onclick: () => go("settings", { addDest: "folder" }) }, L("添加", "Add"))));
  }
  out.push(h("section", { class: "card" }, rows));
  return out;
}
const chev = () => { const c = IC.chev(); c.classList.add("ch"); return c; };
function tile(v, l, s, good, small, onclick) {
  const attrs = onclick
    ? { class: "tile click", role: "button", tabindex: "0", onclick, onkeydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onclick(); } } }
    : { class: "tile" };
  return h("div", attrs, h("span", { class: "v" + (good ? " good" : "") + (small ? " small" : "") }, v), h("span", { class: "l" }, l), h("span", { class: "s" }, s));
}

/** Old sessions: 收起 / 移走 / 删除, each saying exactly what it does. */
function oldCard(o) {
  const f = S.free;
  const j = S.job;
  const days = o.archive_days;
  const verb = (a) => ({ keep: L("收起", "Hibernate"), move: L("移走", "Move out"), delete: L("删除", "Delete") }[a]);
  if (f.stage === "running" || (j && j.running && ["archive", "delete"].includes(j.kind))) {
    const pct = j && j.total ? Math.round((j.done / j.total) * 100) : 5;
    return h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, L(`正在${verb(f.action || "keep")}…`, `${verb(f.action || "keep")} in progress…`)),
        h("span", { class: "sub" }, f.action === "delete" ? L("正在删除原文件和备份", "Removing the files and their backups") : L("逐个压缩并校验，确认完整后才删原文件", "Compressing and verifying each session before removing the originals")),
        h("div", { class: "bar" }, h("span", { id: "free-bar", style: `width:${pct}%` })))));
  }
  if (f.stage === "done" && f.result) {
    const r = f.result;
    const count = (r.archived || r.deleted || []).length;
    const skipped = (r.skipped_in_use || []).length;
    const other = (r.skipped_other || []).length;
    const what = f.action === "keep"
      ? L(`已收起 ${count} 个会话，本机省出 ${bytes(r.freed)}。压缩后存在 ${tilde(S.ov && S.ov.store_dir)}，随时能在「会话」里放回。`, `Hibernated ${sessionsN(count)}, freeing ${bytes(r.freed)}. Stored compressed in ${tilde(S.ov && S.ov.store_dir)}; wake them anytime from Sessions.`)
      : f.action === "move"
        ? L(`已把 ${count} 个会话移到 ${destName()}，本机省出 ${bytes(r.freed)}。`, `Moved ${sessionsN(count)} to ${destName()}, freeing ${bytes(r.freed)}.`)
        : L(`已删除 ${count} 个会话，省出 ${bytes(r.freed)}。`, `Deleted ${sessionsN(count)}, freeing ${bytes(r.freed)}.`);
    const extra = [skipped ? L(`${skipped} 个正在使用，已跳过`, `Skipped ${skipped} in use`) : null, other ? L(`${other} 个没处理：${r.skipped_other[0][1]}`, `${other} skipped: ${r.skipped_other[0][1]}`) : null].filter(Boolean).join(L("；", "; "));
    return h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow" }, h("span", { class: "t" }, what), extra ? h("span", { class: "sub" }, extra) : null),
      f.action !== "delete" ? h("button", { class: "btn ghost", onclick: () => go("sessions", { seg: f.action === "keep" ? "archived" : "moved", agent: "" }) }, L("查看", "View")) : null,
      h("button", { class: "btn ghost", onclick: () => { S.free = { stage: "idle" }; paint(); } }, L("好", "OK"))));
  }
  if (!o.archivable) {
    return h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("没有旧会话", "No old sessions")),
        h("span", { class: "sub" }, L(`超过 ${days} 天没打开的旧会话会出现在这里，可以收起、移走或删除`, `Sessions unopened for ${days} days appear here so you can hibernate, move out, or delete them`)))));
  }
  if (f.stage === "confirm" && f.preview) {
    const p = f.preview;
    const text = {
      keep: L(`收起 ${sessionsN(p.sessions)}？压缩后留在本机${p.keep_freed ? `，约省 ${bytes(p.keep_freed)}` : ""}。每个都校验过才删原文件，随时能放回。`,
              `Hibernate ${sessionsN(p.sessions)}? They're compressed and kept here${p.keep_freed ? `, saving about ${bytes(p.keep_freed)}` : ""}. Each one is verified before the original is removed. Wake them anytime.`),
      move: L(`把 ${sessionsN(p.sessions)}移到 ${destName()}？本机不留副本，可省 ${bytes(p.move_freed || p.raw)}。确认备份完整后才删原文件，放回时再从备份位置取回。`,
              `Move ${sessionsN(p.sessions)} to ${destName()}? Nothing stays locally, freeing ${bytes(p.move_freed || p.raw)}. Originals are deleted only after the backup checks out, and you can wake them back from there.`),
      delete: L(`彻底删除 ${sessionsN(p.sessions)}（${bytes(p.raw)}）？原文件和所有备份都会删掉，找不回来。`,
                `Delete ${sessionsN(p.sessions)} (${bytes(p.raw)}) permanently? Originals and all backups will be removed. This can't be undone.`),
    }[f.action];
    const skip = p.skipped_in_use.length ? L(` ${p.skipped_in_use.length} 个正在使用，会自动跳过。`, ` ${p.skipped_in_use.length} in use will be skipped.`) : "";
    return h("section", { class: "card" }, h("div", { class: "free confirm" },
      h("span", { class: "grow" }, h("span", { class: "t" + (f.action === "delete" ? " danger-text" : "") }, text + skip)),
      h("button", { class: "btn ghost", onclick: () => { S.free = { stage: "idle" }; paint(); } }, L("取消", "Cancel")),
      h("button", { class: "btn" + (f.action === "delete" ? " danger" : ""), onclick: () => doOld(f.action, p.keys) }, L(`确认${verb(f.action)}`, verb(f.action)))));
  }
  const raw = o.archivable_bytes;
  const keep = keepSaves(raw);
  const choice = (action, title, sub, button, cls) =>
    h("div", { class: "choice" },
      h("span", { class: "grow" }, h("span", { class: "t" }, title), h("span", { class: "sub" }, sub)),
      button || h("button", { class: "btn wide " + (cls || "ghost"), onclick: () => confirmOld(action) }, title));
  return h("section", { class: "card" },
    h("div", { class: "free head" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, L(`${sessionsN(o.archivable)}超过 ${days} 天没打开，占 ${bytes(raw)}`, `${sessionsN(o.archivable)} unopened for ${days} days, using ${bytes(raw)}`)),
        h("span", { class: "sub" }, L("选一种处理方式。正在使用的会话会自动跳过。", "Choose what to do with them. Sessions in use are skipped."))),
      h("button", { type: "button", class: "btn quiet sm", onclick: () => go("sessions", { seg: "old", agent: "" }) }, L("看看是哪些", "See which"), chev())),
    choice("keep", L("收起", "Hibernate"),
      L(`压缩后留在本机${keep ? `，约省 ${bytes(keep)}` : ""}。工具里先看不到，想用时点一下就回来。`, `Compressed and kept here${keep ? `, saving about ${bytes(keep)}` : ""}. Out of the tool's list until you wake it.`)),
    choice("move", L("移走", "Move out"),
      hasDest() ? L(`只存在 ${destName()}，本机不留，可省 ${bytes(raw)}。放回时从备份位置取。`, `Stored only in ${destName()}, freeing ${bytes(raw)} locally. Wake them anytime from there.`)
                : L("只存在移动硬盘、NAS 或网盘，本机不留。请先添加备份位置。", "Stored only on a drive, NAS, or cloud storage, nothing kept locally. Add a backup location first."),
      hasDest() ? null : h("button", { class: "btn wide ghost", onclick: () => go("settings", { addDest: "folder" }) }, L("添加备份位置", "Add a location"))),
    choice("delete", L("删除", "Delete"),
      L(`删除原文件和所有备份，可省 ${bytes(raw)}，找不回来。`, `Removes originals and all backups, freeing ${bytes(raw)}. Can't be undone.`), null, "ghost danger"));
}
async function confirmOld(action) {
  try {
    const p = await api("/api/archive/preview", { body: { older_than_days: S.ov.archive_days } });
    if (!p.sessions) { toast(L("这些会话都在使用，关闭后再处理", "All sessions are in use. Close them first."), "info"); return; }
    S.free = { stage: "confirm", action, preview: p };
    paint();
  } catch (e) { toast(e.message, "err"); }
}
// Hibernated sessions: where they are, and the next step from there.
function hibernatedCard(o) {
  if (!o.archived || S.free.stage !== "idle") return null;
  const at = tilde(o.store_dir);
  const title = L(`已收起 ${o.archived} 个会话，在本机占 ${bytes(o.store_local_bytes)}`, `${sessionsN(o.archived)} hibernating, using ${bytes(o.store_local_bytes)} here`);
  const view = h("button", { class: "btn ghost", onclick: () => go("sessions", { seg: "archived", agent: "" }) }, L("查看", "View"));
  if (!o.destinations.length) {
    return h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow" }, h("span", { class: "t" }, title),
        h("span", { class: "sub" }, L(`压缩后只存在 ${at}，还没有别的备份。添加备份位置后会自动备一份，也能再移走腾出空间。`, `Compressed in ${at} only, with no other backup yet. Add a backup location to copy them there, or to move them out and free the space.`))),
      view,
      h("button", { class: "btn", onclick: () => go("settings", { addDest: "folder" }) }, L("添加备份位置", "Add a backup location"))));
  }
  const moveAll = async () => {
    const yes = await ask({
      title: L(`把 ${o.archived} 个已收起的会话移到 ${destName()}？`, `Move ${sessionsN(o.archived)} to ${destName()}?`),
      body: L(`本机的压缩副本会删掉，省出约 ${bytes(o.store_local_bytes)}。确认 ${destName()} 里的备份完整后才删。之后放回时从 ${destName()} 取，需要它连着。`,
        `The compressed copies here are removed, freeing about ${bytes(o.store_local_bytes)}, only after the copy in ${destName()} checks out. Waking them later needs ${destName()} connected.`),
      ok: L("全部移走", "Move them all"),
    });
    if (!yes) return;
    S.free = { stage: "running", action: "move" };
    runJob("/api/archive", { hibernated: true, mode: "move" }, (j) => {
      const err = jobError(j);
      if (err) { S.free = { stage: "idle" }; toast(err.msg || L("没有完成", "Didn't finish"), "err"); return; }
      S.free = { stage: "done", action: "move", result: j.result };
    });
    paint();
  };
  return h("section", { class: "card" }, h("div", { class: "free" },
    h("span", { class: "grow" }, h("span", { class: "t" }, title),
      h("span", { class: "sub" }, L(`压缩后存在 ${at}，${destName()} 里也有一份。想再省空间，可以全部移到 ${destName()}。`, `Compressed in ${at}, with a copy in ${destName()}. To free more space, move them all to ${destName()}.`))),
    view,
    h("button", { class: "btn ghost", onclick: moveAll }, L("全部移走", "Move all out"))));
}
function doOld(action, keys) {
  S.free = { stage: "running", action };
  const [path, body] = action === "delete" ? ["/api/delete", { keys }] : ["/api/archive", { keys, mode: action }];
  runJob(path, body, (j) => {
    const err = jobError(j);
    if (err) { S.free = { stage: "idle" }; toast(err.msg || L("没有完成", "Didn't finish"), "err"); return; }
    S.free = { stage: "done", action, result: j.result };
  });
  paint();
}
function paintFreeProgress() {
  const j = S.job;
  const bar = $("free-bar");
  if (bar && j && j.total) bar.style.width = Math.round((j.done / j.total) * 100) + "%";
}
function requestsBanner() {
  const pending = (S.requests || []).filter((r) => r.status === "pending");
  if (!pending.length) return null;
  return pending.map((r) =>
    h("div", { class: "req" }, IC.warn(),
      h("span", {}, h("strong", {}, L("AI 请求：", "AI request: ")), r.summary),
      h("button", { class: "btn sm", onclick: () => decide(r.id, "approve") }, L("同意", "Allow")),
      h("button", { class: "btn ghost sm", onclick: () => decide(r.id, "deny") }, L("拒绝", "Deny"))));
}
async function decide(id, action) {
  if (action === "deny") {
    await api(`/api/requests/${id}/deny`, { body: {} });
    toast(L("已拒绝", "Denied"), "info");
    refresh();
    return;
  }
  runJob(`/api/requests/${id}/approve`, {}, (j) => toast(j.error ? L("失败：", "Failed: ") + j.error : j.result.result || L("已完成", "Done"), j.error ? "err" : "ok"));
}

// --------------------------------------------------------------- sessions
let rowsCache = { items: [], total: 0, loading: true };
function sessions() {
  const o = S.ov;
  const out = [requestsBanner()];
  const segs = [["all", L("全部", "All")], ["old", L("旧会话", "Old"), o && o.archivable ? o.archivable : null], ["archived", L("已收起", "Hibernating")]];
  if (o && o.moved) segs.push(["moved", L("已移走", "Moved out")]);
  if (S.devices.length > 1) segs.push(["remote", L("其他电脑", "Other computers")]);
  const agentSel = h("select", { "aria-label": L("工具", "Tool"), onchange: (e) => { S.agent = e.target.value; S.open = ""; loadRows(); } },
    h("option", { value: "" }, L("全部工具", "All tools")),
    Object.entries(AG).map(([k, a]) => h("option", { value: k, selected: S.agent === k }, a.name)));
  const devSel = S.devices.length > 1
    ? h("select", { "aria-label": L("电脑", "Computer"), onchange: (e) => { S.device = e.target.value; S.open = ""; loadRows(); } },
        h("option", { value: "" }, L("全部电脑", "All computers")),
        S.devices.map((d) => h("option", { value: d.id, selected: S.device === d.id }, d.me ? L(`这台 ${d.name}`, `This ${d.name}`) : d.name)))
    : null;
  out.push(
    h("div", { class: "filters" },
      h("div", { class: "seg small segs", "data-seg": "state", role: "group", "aria-label": L("状态", "State") },
        segs.map(([id, label, count]) => h("button", { type: "button", class: S.seg === id ? "on" : "", onclick: () => { S.seg = id; S.open = ""; paint(); loadRows(); } }, label, count ? h("span", { class: "count" }, count) : null))),
      h("span", { class: "sp" }), h("span", { class: "fsel" }, agentSel, devSel)));
  const card = h("section", { class: "card", id: "rows" });
  paintRows(card);
  out.push(card);
  return out;
}
/** One search field for the toolbar, created once so focus and caret survive repaints. */
function searchBox() {
  if (searchBox.el) { if (searchBox.el.value !== S.q && document.activeElement !== searchBox.el) searchBox.el.value = S.q; }
  else {
    const el = h("input", { type: "search", id: "q", autocomplete: "off", spellcheck: "false", value: S.q });
    el.addEventListener("input", () => {
      clearTimeout(el.t);
      el.t = setTimeout(() => { S.q = el.value; S.open = ""; loadRows(); }, 250);
    });
    searchBox.el = el;
  }
  searchBox.el.placeholder = L("搜索标题、项目、聊天内容", "Search titles, projects, messages");
  searchBox.el.setAttribute("aria-label", L("搜索", "Search"));
  return searchBox.el;
}
async function loadRows() {
  const p = new URLSearchParams();
  if (S.agent) p.set("agent", S.agent);
  if (S.device) p.set("device", S.device);
  if (S.q) p.set("q", S.q);
  p.set("limit", S.limit);
  if (["archived", "moved", "remote"].includes(S.seg)) p.set("state", S.seg);
  if (S.seg === "old") { p.set("state", "local"); p.set("idle_days", S.ov ? S.ov.archive_days : 7); }
  const prevOpen = S.mode === "done" && S.open ? rowsCache.items.find((r) => r.key === S.open) : null;
  const seq = (loadRows.seq = (loadRows.seq || 0) + 1);
  try {
    const res = await api("/api/sessions?" + p);
    if (seq !== loadRows.seq) return;
    rowsCache = res;
  } catch (e) {
    if (seq !== loadRows.seq) return;
    toast(e.message, "err");
    if (rowsCache.loading) rowsCache = { items: [], total: 0 };
  }
  // Keep the row you just acted on visible (with its result), even if it no longer matches the filter.
  if (prevOpen && !rowsCache.items.some((r) => r.key === prevOpen.key)) {
    try {
      const fresh = await api("/api/session/" + encodeURIComponent(prevOpen.key));
      rowsCache.items.unshift({ ...prevOpen, ...fresh });
    } catch {
      rowsCache.items.unshift(prevOpen);
    }
  }
  if (S.seg === "old") rowsCache.items = rowsCache.items.filter((r) => r.here || r.key === S.open);
  if (S.page === "sessions") paint();
}
function paintRows(el) {
  const card = el || $("rows");
  if (!card) return;
  const fk = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.key : null;
  card.replaceChildren();
  if (fk) queueMicrotask(() => { const r = [...card.querySelectorAll(".row[data-key]")].find((x) => x.dataset.key === fk); if (r) r.focus({ preventScroll: true }); });
  const o = S.ov;
  if (S.seg === "old" && o && o.archivable && !S.agent && !S.q) {
    card.append(h("div", { class: "bulk" },
      h("span", {}, L(`${sessionsN(o.archivable)}超过 ${o.archive_days} 天没打开，共 ${bytes(o.archivable_bytes)}`, `${sessionsN(o.archivable)} unopened for ${o.archive_days} days (${bytes(o.archivable_bytes)})`)),
      h("button", { class: "btn ghost sm", onclick: () => { go("home"); confirmOld("keep"); } }, L("全部收起", "Hibernate all")),
      hasDest() ? h("button", { class: "btn ghost sm", onclick: () => { go("home"); confirmOld("move"); } }, L("全部移走", "Move all out")) : null,
      h("button", { class: "btn ghost sm danger", onclick: () => { go("home"); confirmOld("delete"); } }, L("全部删除", "Delete all"))));
  }
  const items = rowsCache.items;
  const scanning = o && o.scanning && o.scanning.running;
  if (rowsCache.loading || (!items.length && scanning && !S.q && !S.agent && S.seg === "all")) {
    card.append(h("div", { class: "loading" }, h("span", { class: "spin" }), rowsCache.loading ? L("加载中…", "Loading…") : L("正在读取会话…", "Reading sessions…")));
    return;
  }
  if (!items.length) {
    const filtered = S.q || S.agent || S.seg !== "all";
    card.append(h("div", { class: "empty" }, filtered
      ? [h("span", { class: "ic" }, IC.search()), h("span", { class: "h" }, L("没有匹配的会话", "Nothing matches")),
         h("button", { type: "button", class: "btn ghost sm", onclick: () => { S.q = ""; S.agent = ""; S.seg = "all"; S.device = ""; if (searchBox.el) searchBox.el.value = ""; paint(); loadRows(); } }, L("清除筛选", "Clear filters"))]
      : [h("span", { class: "ic" }, IC.list()), h("span", { class: "h" }, L("还没有会话", "No sessions yet"))]));
    return;
  }
  for (const r of items) card.append(...sessionRow(r));
  if (rowsCache.total > items.length) {
    card.append(h("div", { class: "more" }, L(`显示 ${items.length} 个 · 共 ${rowsCache.total} 个`, `Showing ${items.length} of ${rowsCache.total}`), h("button", { type: "button", class: "btn quiet sm", onclick: () => { S.limit += 100; loadRows(); } }, L("显示更多", "Show more"))));
  }
}
function sessionRow(r) {
  const open = S.open === r.key;
  const a = AG[r.agent];
  const row = h("div", { class: "row click" + (open ? " open" : ""), role: "button", tabindex: "0", "aria-expanded": String(open), "data-key": r.key, onclick: () => toggleRow(r),
      onkeydown: (e) => { if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); toggleRow(r); } } },
    h("span", { class: "mark sm " + r.agent, "data-tip": a.name, "aria-label": a.name }, a.mark),
    h("span", { class: "grow" },
      h("span", { class: "t" }, r.meta.title || L("(无标题)", "(untitled)")),
      h("span", { class: "sub" }, [projName(r.meta.project) || L("无项目", "no project"), r.here ? null : r.device_label, ago(r.mtime)].filter(Boolean).join(" · "))),
    h("span", { class: "right size" }, bytes(r.size)),
    h("span", { class: "status st-" + r.state }, stateLabel(r.state)));
  const out = [row];
  if (r.snippet && !open) out.push(h("div", { class: "detail snip-only" }, h("span", { class: "snip" }, "…" + plainMd(r.snippet) + "…")));
  if (open) out.push(detail(r));
  return out;
}
async function toggleRow(r) {
  if (S.open === r.key) { S.open = ""; paintRows(); return; }
  S.open = r.key;
  S.mode = "idle";
  S.detail = null;
  S.done = null;
  S.pathAsk = null;
  paintRows();
  const d = $("rows") && $("rows").querySelector(".row.open + .detail");
  if (d) d.classList.add("expand-in");
  try {
    const det = await api("/api/session/" + encodeURIComponent(r.key));
    // A slower answer for a row opened earlier must not replace this row's details.
    if (S.open !== r.key) return;
    S.detail = det;
    paintRows();
  } catch (e) { if (S.open === r.key) toast(e.message, "err"); }
}
/** The session's tokens, one line; models too when it used more than one. */
function usageLine(u) {
  const t = u.total;
  const cost = money(t);
  const models = u.models.map((m) => modelLabel(m.model) + (u.models.length > 1 ? L(`（${n(m.calls)} 次）`, ` (${n(m.calls)})`) : ""));
  return [L("模型：", "Model: ") + models.join(L("、", ", ")), `${L("Token：", "Tokens: ")}${L("输入", "input")} ${count(t.input)}`, `${L("输出", "output")} ${count(t.output)}`, `${L("缓存读取", "cache read")} ${count(t.cache_read)}`,
    cost === "—" ? null : L(`牌价 ${cost}`, `${cost} at list price`)].filter(Boolean).join(" · ");
}
const stop = (f) => (e) => { e.stopPropagation(); f(e); };
function detail(r) {
  const d = S.detail && S.detail.key === r.key ? S.detail : null;
  const a = AG[r.agent];
  const st = r.state;
  const box = h("div", { class: "detail" });
  const where = {
    local: L("原文件在本机", "The files are on this computer"),
    archived: hasDest()
      ? L(`已收起：压缩后存在 ${tilde(S.ov && S.ov.store_dir)}，${destName()} 里也有一份`, `Hibernating: compressed in ${tilde(S.ov && S.ov.store_dir)}, with a copy in ${destName()}`)
      : L(`已收起：压缩后只存在 ${tilde(S.ov && S.ov.store_dir)}，还没有别的备份`, `Hibernating: compressed in ${tilde(S.ov && S.ov.store_dir)} only, no other backup yet`),
    moved: L(`已移走 · 只存在 ${destName() || "备份位置"}，本机不占空间`, `Moved out · only in ${destName() || "the backup location"}, nothing on this computer`),
    gone: L("原文件已被工具删除，但备份还在", "Deleted by the tool, but the backup is safe"),
    remote: L(`原文件在 ${r.device_label}`, `Originals are on ${r.device_label}`),
  }[st];
  box.append(h("span", { class: "meta" }, [a.name, r.meta.model, r.account_label, r.meta.turns ? L(`${r.meta.turns} 轮`, `${r.meta.turns} turn${r.meta.turns === 1 ? "" : "s"}`) : null, where].filter(Boolean).join(" · ")));
  if (st === "archived") box.append(h("span", { class: "meta" }, h("a", { class: "link", style: "padding:0", onclick: stop(() => reveal("store")) }, L("打开这个文件夹", "Show this folder"))));
  if (r.meta.project) box.append(h("span", { class: "meta mono" }, r.meta.project));
  if (d && d.usage && d.usage.total.calls) {
    box.append(h("span", { class: "meta" }, usageLine(d.usage), " · ",
      h("button", { type: "button", class: "link", onclick: stop(() => showRequests({ key: r.key, title: r.meta.title })) }, L(`查看 ${n(d.usage.total.calls)} 个请求`, `See ${requestsEn(d.usage.total.calls)}`))));
  }
  if (r.meta.first_user || r.meta.last_reply) {
    box.append(h("div", { class: "quote" },
      r.meta.first_user ? h("span", {}, h("span", { class: "who" }, L("你", "You")), plainMd(r.meta.first_user)) : null,
      r.meta.last_reply ? h("span", {}, h("span", { class: "who" }, "AI"), plainMd(r.meta.last_reply)) : null));
  }
  const busy = S.job && S.job.running;
  if (S.mode === "done" && S.done) {
    box.append(h("div", { class: "okline" }, h("span", { class: "dot" }), S.done.title,
      S.done.cmd ? [h("code", { class: "cmd" }, S.done.cmd), h("button", { type: "button", class: "btn quiet sm", onclick: stop(() => copy(S.done.cmd)) }, L("复制", "Copy"))] : null));
    return box;
  }
  if (S.mode.startsWith("confirm:")) {
    const act = S.mode.slice(8);
    const ks = keepSaves(r.size);
    const text = {
      keep: st === "moved"
        ? (S.shiftFetch == null ? L("正在计算要占多少空间…", "Working out the space needed…")
          : !S.shiftFetch ? L(`压缩副本已经在本机，不另占空间。之后不连 ${destName()} 也能放回。`, `Its compressed copy is already here, so it takes no extra space. You can then wake it without ${destName()}.`)
          : L(`从 ${destName()} 取回压缩副本存在本机，要占 ${bytes(S.shiftFetch)}${S.shiftFetch > r.size ? "（和别的会话压缩在同一批里，会一起取回）" : ""}。之后不连 ${destName()} 也能放回。`,
              `Brings the compressed copy back from ${destName()}, using ${bytes(S.shiftFetch)} here${S.shiftFetch > r.size ? " (it's packed with other sessions, which come back too)" : ""}. You can then wake it without ${destName()}.`))
        : L(`压缩后留在本机${ks ? `，约省 ${bytes(ks)}` : ""}。随时能放回。`, `Compressed and kept here${ks ? `, saving about ${bytes(ks)}` : ""}. Wake it anytime.`),
      move: st === "archived"
        ? (S.shiftFreed == null ? L("正在计算能省多少…", "Working out the space saved…")
          : S.shiftFreed > 0 ? L(`删掉本机的压缩副本，只留在 ${destName()}，省出 ${bytes(S.shiftFreed)}。放回时从 ${destName()} 取。`, `Removes the compressed copy here and keeps it only in ${destName()}, freeing ${bytes(S.shiftFreed)}. Waking it fetches it from there.`)
          : L(`只留在 ${destName()}，放回时从那里取。它和别的已收起会话压缩在同一批里，等那些也移走才腾出空间，现在本机不会变小。`, `Keeps it only in ${destName()}; waking fetches it from there. It's packed together with other hibernating sessions, so no space frees up until those move out too.`))
        : L(`只存在 ${destName()}，本机不留，可省 ${bytes(r.size)}。`, `Stored only in ${destName()}, freeing ${bytes(r.size)} locally.`),
      delete: L("原文件和所有备份都会删掉，找不回来。", "Removes the originals and all backup versions. Can't be undone."),
      restore: st === "remote" ? L(`复制一份到这台电脑的 ${a.name}，${r.device_label} 上的原文件不动。`, `Copies it to ${a.name} on this computer. The copy on ${r.device_label} stays untouched.`) : L(`放回 ${a.name} 的会话列表，本机重新占用 ${bytes(r.size)}。`, `Wakes it back into ${a.name}, using ${bytes(r.size)} locally.`),
    }[act];
    box.append(h("span", { class: act === "delete" ? "danger-text" : "" }, text));
    if (S.pathAsk) {
      const inp = h("input", { class: "inp full", value: S.pathAsk.suggest || "", placeholder: "/Users/me/work/project", onclick: (e) => e.stopPropagation() });
      box.append(h("span", { class: "warn" }, L(`原来的项目目录不见了（${S.pathAsk.old}）。这个会话要关联到哪个目录？只用来定位项目，不会往里写文件。`, `The original project folder is missing (${S.pathAsk.old}). Pick a folder to link this session to — nothing will be written there.`)), inp);
      S.pathAsk.input = inp;
    }
    const label = { keep: st === "moved" ? L("改为收起", "Hibernate instead") : L("收起", "Hibernate"), move: st === "archived" ? L("改为移走", "Move out instead") : L("移走", "Move out"), delete: L("确认删除", "Delete"), restore: st === "remote" ? L("取过来", "Copy here") : L(`放回 ${a.name}`, `Wake in ${a.name}`) }[act];
    box.append(h("div", { class: "actions" },
      h("button", { class: "btn" + (act === "delete" ? " danger" : ""), disabled: busy, onclick: stop(() => doAction(r, act)) }, label),
      h("button", { class: "btn ghost", onclick: stop(() => { S.mode = "idle"; S.pathAsk = null; paintRows(); }) }, L("取消", "Cancel"))));
    return box;
  }
  if (S.mode === "versions" && d) {
    const vs = d.versions;
    if (!S.ver && vs.length) S.ver = vs[Math.min(1, vs.length - 1)].id;
    box.append(h("div", { class: "vers" }, vs.slice(0, 12).map((v) =>
      h("button", { type: "button", class: S.ver === v.id ? "on" : "", onclick: stop(() => { S.ver = v.id; paintRows(); }) },
        `${when(v.created)} · ${v.turns || "?"} ${L("轮", v.turns === 1 ? "turn" : "turns")}` + (v.pinned ? " · 📌" : "")))));
    const asNew = r.agent !== "agy";
    box.append(h("span", { class: "muted" }, asNew ? L("会另存为新会话，当前这份不动。", "Saves as a new session without touching the current one.") : L("Antigravity 不支持另存，会覆盖当前会话（覆盖前会自动备份）。", "Antigravity can't save a copy, so this replaces the current session (backed up first).")));
    box.append(h("div", { class: "actions" },
      h("button", { class: "btn", disabled: busy || !S.ver, onclick: stop(() => doVersion(r, asNew)) }, asNew ? L("另存这个版本", "Save this version as new") : L("恢复这个版本", "Restore this version")),
      h("button", { class: "btn ghost", onclick: stop(() => { S.mode = "idle"; paintRows(); }) }, L("取消", "Cancel"))));
    return box;
  }
  const ask = (act) => stop(() => {
    S.mode = "confirm:" + act;
    if ((act === "move" && st === "archived") || (act === "keep" && st === "moved")) {
      S.shiftFreed = S.shiftFetch = null;
      api("/api/archive/preview", { body: { keys: [r.key] } })
        .then((p) => { S.shiftFreed = p.move_freed || 0; S.shiftFetch = p.keep_fetch || 0; paintRows(); })
        .catch(() => { S.shiftFreed = S.shiftFetch = 0; paintRows(); });
    }
    paintRows();
  });
  const mine = r.here || st === "archived" || st === "moved" || st === "gone";
  box.append(h("div", { class: "actions" },
    st === "local" && r.here ? [
      h("button", { class: "btn", disabled: busy, onclick: ask("keep") }, L("收起", "Hibernate")),
      hasDest() ? h("button", { class: "btn ghost", disabled: busy, onclick: ask("move") }, L("移走", "Move out")) : null,
    ] : null,
    st !== "local" ? h("button", { class: "btn", disabled: busy, onclick: ask("restore") }, st === "remote" ? L("在这台电脑继续", "Continue here") : L(`放回 ${a.name}`, `Wake in ${a.name}`)) : null,
    st === "archived" && hasDest() ? h("button", { class: "btn ghost", disabled: busy, onclick: ask("move") }, L("改为移走", "Move out instead")) : null,
    d && d.versions.length > 1 ? h("button", { class: "btn ghost", onclick: stop(() => { S.mode = "versions"; S.ver = ""; paintRows(); }) }, L(`历史版本 ${d.versions.length}`, `${d.versions.length} versions`)) : null,
    h("button", { class: "btn ghost", onclick: stop(() => openTranscript(r)) }, L("看完整对话", "Read it")),
    h("a", { class: "btn ghost", href: "/api/session/" + encodeURIComponent(r.key) + "/export", download: true, onclick: (e) => e.stopPropagation() }, L("导出 Markdown", "Export Markdown")),
    mine && st !== "remote" ? h("button", { class: "btn ghost danger", disabled: busy, onclick: ask("delete") }, L("删除", "Delete")) : null,
    st === "local" && d && d.resume ? h("button", { type: "button", class: "btn quiet sm", onclick: stop(() => copy(d.resume)) }, L("复制继续命令", "Copy resume command")) : null));
  return box;
}
function doAction(r, act) {
  const a = AG[r.agent];
  const fail = (msg) => { toast(msg, "err"); S.mode = "idle"; };
  if (act === "keep" || act === "move") {
    runJob("/api/archive", { keys: [r.key], mode: act }, (j) => {
      const err = jobError(j);
      if (err) return fail(err.msg);
      const res = j.result;
      if (res.skipped_in_use.length) return fail(L("这个会话正在使用，请先关闭再试", "This session is in use. Close it first, then try again."));
      if (res.skipped_other.length) return fail(res.skipped_other[0][1]);
      S.mode = "done";
      S.done = { title: act === "keep" && r.state === "moved" ? L("已改为收起，压缩副本存在本机", "Now hibernating, with the compressed copy on this computer") : act === "keep" ? L(`已收起，本机省出 ${bytes(res.freed)}`, `Hibernated, freeing ${bytes(res.freed)}`) : L((res.freed ? `已移到 ${destName()}，本机省出 ${bytes(res.freed)}` : `已移到 ${destName()}`), res.freed ? `Moved to ${destName()}, freeing ${bytes(res.freed)}` : `Moved to ${destName()}`) };
    });
  } else if (act === "delete") {
    runJob("/api/delete", { keys: [r.key] }, (j) => {
      const err = jobError(j);
      if (err) return fail(err.msg);
      const res = j.result;
      if (res.skipped_in_use.length) return fail(L("这个会话正在使用，请先关闭再删", "This session is in use. Close it first before deleting."));
      if (res.skipped_other.length) return fail(res.skipped_other[0][1]);
      S.open = "";
      toast(L(`已删除，省出 ${bytes(res.freed)}`, `Deleted, freeing ${bytes(res.freed)}`));
    });
  } else {
    const body = { key: r.key };
    if (S.pathAsk && S.pathAsk.input) body.project_dir = S.pathAsk.input.value.trim();
    runJob("/api/restore", body, (j) => {
      const err = jobError(j);
      if (err && err.pathGone) {
        S.mode = "confirm:restore";
        S.pathAsk = { old: err.pathGone, suggest: "" };
        return;
      }
      if (err) return fail(err.msg);
      S.mode = "done";
      S.pathAsk = null;
      const cmd = j.result.resume;
      S.done = { title: cmd ? L("已放好，接着聊：", "Back in place. Continue with:") : L(`已放回。打开 ${a.name}，在会话列表里就能接着聊`, `Woken up. Open ${a.name} to resume it from your session list`), cmd };
    });
  }
  paintRows();
}
function doVersion(r, asNew) {
  runJob("/api/restore", { key: r.key, version: S.ver, as_new: asNew, force: !asNew }, (j) => {
    const err = jobError(j);
    if (err) { toast(err.pathGone ? L("原项目目录不见了，请在终端运行 hibernut restore --map 指定", "Project folder is missing. Run hibernut restore --map in a terminal") : err.msg, "err"); S.mode = "idle"; return; }
    S.mode = "done";
    S.done = { title: asNew ? L("已另存为新会话，原会话没动", "Saved as a new session. The original is untouched.") : L("已恢复这个版本", "Restored this version"), cmd: j.result.resume };
  });
  paintRows();
}
function copy(text) {
  navigator.clipboard.writeText(text).then(() => toast(L("已复制", "Copied")), () => toast(text, "info"));
}
/** Markdown markers stripped for one-line previews (headings, bold, code ticks, table pipes and rules). */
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
/** Light Markdown: ``` fences, **bold** and `code`, built as DOM nodes (never innerHTML). */
function richText(text) {
  const out = [];
  String(text).split(/```/).forEach((part, i) => {
    if (i % 2) {
      const code = part.replace(/^[\w+-]*\n/, "").replace(/\n$/, "");
      out.push(h("pre", { class: "mono" }, code));
      return;
    }
    // "- item" / "* item" lines become bullets with a hanging indent.
    part.split(/(^[ \t]*[-*] [^\n]*\n?)/m).forEach((chunk, j) => {
      if (!chunk) return;
      if (j % 2) {
        const m = /^([ \t]*)[-*] ([^\n]*)/.exec(chunk);
        const lvl = Math.min(3, Math.floor(m[1].replace(/\t/g, "  ").length / 2));
        out.push(h("span", { class: "li", style: lvl ? `margin-left:${lvl * 16}px` : "" }, h("span", { class: "bul", "aria-hidden": "true" }, "•"), h("span", {}, inlineMd(m[2]))));
      } else out.push(...inlineMd(chunk));
    });
  });
  return out;
}
function inlineMd(part) {
  const out = [];
  // "## Heading" lines read as bold lines.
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
  clearTimeout(closeDrawer.timer); // reopened while the close animation runs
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

// --------------------------------------------------------------- settings
function settings() {
  const c = S.settings;
  if (!c) return [h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…"))];
  const out = [requestsBanner()];
  const group = (label, rows) => [h("span", { class: "label" }, label), h("section", { class: "card" }, rows)];
  const row = (title, sub, right) => h("div", { class: "row" }, h("span", { class: "grow" }, h("span", { class: "t" }, title), sub ? (sub instanceof Node ? sub : h("span", { class: "sub wrap" }, sub)) : null), right);
  const toggle = (key, on, disabled) => h("button", { type: "button", role: "switch", "aria-checked": String(on), class: "switch" + (on ? " on" : ""), disabled, onclick: () => setKey(key, on ? "off" : "on") }, h("span"));
  const select = (key, value, options) => h("select", { class: "pick", onchange: (e) => setKey(key, e.target.value) },
    options.map(([v, l]) => h("option", { value: v, selected: v === value }, l)));

  // Backup
  const dests = [];
  for (const d of c.destinations) {
    const st = (S.ov && S.ov.destinations.find((x) => x.name === d.name)) || {};
    const where = d.type === "folder" ? tilde(d.path) : d.type === "webdav" ? d.endpoint : d.type === "s3" ? `${d.endpoint} / ${d.bucket}` : "Google Drive";
    dests.push(row(d.name, `${where} · ${st.error ? L("出错：", "Error: ") + st.error.slice(0, 60) : st.last_sync ? L(`${ago(st.last_sync)}同步`, `synced ${ago(st.last_sync)}`) : L("还没同步", "not synced yet")}`,
      h("span", { class: "actions" },
        h("button", { class: "btn ghost sm", onclick: () => runJob("/api/sync", {}, (j) => {
          const bad = (j.result || []).filter((r) => r.error);
          const most = (what) => Math.max(0, ...(j.result || []).map((r) => r[what] || 0));
          const damaged = most("damaged"), newer = most("newer");
          const err = j.error || bad.map((r) => `${r.destination}: ${r.error}`).join("\n")
            || (damaged ? L(`已同步，但有 ${damaged} 个版本的记录已损坏。请在你的其他电脑上各同步一次，会自动修复`, `Synced, but ${damaged} version(s) can't be read: their record is damaged. Sync once on each of your other computers to repair it`) : "")
            || (newer ? L(`已同步，但有 ${newer} 个版本来自更新的 hibernut，请更新这台电脑上的 hibernut`, `Synced, but ${newer} version(s) were made by a newer hibernut. Update hibernut on this computer`) : "");
          toast(err || L("已同步", "Synced"), err ? "err" : "ok");
        }) }, L("同步", "Sync")),
        h("button", { class: "btn ghost sm", onclick: () => removeDest(d.name) }, L("移除", "Remove")))));
  }
  dests.push(row(c.destinations.length ? L("再加一个备份位置", "Add another location") : L("添加备份位置", "Add a backup location"),
    L("支持移动硬盘、NAS、WebDAV 网盘和对象存储（S3 / R2 / OSS / COS），上传前会在本地加密。", "External drive, NAS, WebDAV, or object storage (S3 / R2 / OSS / COS). Encrypted before upload."),
    S.addDest ? null : h("button", { class: c.destinations.length ? "btn ghost sm" : "btn sm", onclick: () => { S.addDest = "folder"; paint(); } }, L("添加", "Add"))));
  if (S.addDest) dests.push(destForm());
  const keyRow = S.keyShown && S.keyShown !== "load"
    ? h("div", { class: "row stack" },
        h("span", { class: "t" }, L("恢复密钥", "Recovery key")),
        h("span", { class: "sub wrap" }, L("已和备份存在一起。换电脑时添加同一个备份位置就会自动用上，不用手动输入。", "Stored with your backups. On a new computer, add the same backup location and it's picked up automatically.")),
        h("div", { class: "keybox mono" }, S.keyShown),
        h("div", { class: "actions" },
          h("button", { class: "btn ghost", onclick: () => copy(S.keyShown.replace(/\s+/g, "")) }, L("复制", "Copy")),
          h("button", { class: "btn ghost", onclick: () => { S.keyShown = null; paint(); } }, L("收起", "Hide"))))
    : row(L("恢复密钥", "Recovery key"), c.destinations.length ? L("已和备份存在一起，换电脑时自动用上", "Stored with your backups — picked up automatically on a new computer") : L("添加备份位置后，会和备份存在一起", "Saved with your backups once you add a backup location"),
        h("button", { class: "btn ghost sm", onclick: showKey }, L("查看", "Show")));
  dests.push(keyRow);
  dests.push(row(L("自动备份", "Automatic backup"),
    c.destinations.length ? L(`每 ${c.backup_interval_min} 分钟自动备份有变化的会话`, `Back up changed sessions every ${c.backup_interval_min} minutes`) : L("添加备份位置后才会开始", "Starts once there's a backup location"),
    autoToggle(c)));
  out.push(...group(L("备份", "Backup"), dests));

  // Old sessions
  out.push(...group(L("旧会话", "Old sessions"), [
    row(L("多久算旧", "Old after"), L("超过这个时间没打开的会话，会在概览里提示收起、移走或删除", "Sessions unopened for this long appear on Overview as old sessions"),
      select("old-after", String(c.old_after_days || 7), [["7", L("7 天", "7 days")], ["14", L("14 天", "14 days")], ["30", L("30 天", "30 days")], ["90", L("90 天", "90 days")]])),
    row(L("自动收起", "Hibernate automatically"), L("自动收起旧会话（压缩后留在本机，随时放回）", "Auto-hibernate old sessions (compressed locally, wake anytime)"),
      toggle("auto-archive", !!c.auto_archive_days)),
    row(L("收起的会话存在哪", "Where hibernated sessions are"),
      h("span", { class: "sub wrap" }, h("span", { class: "mono", "data-tip": S.ov && S.ov.store_dir }, tilde(S.ov && S.ov.store_dir)),
        L(` · ${S.ov && S.ov.store_local_bytes ? bytes(S.ov.store_local_bytes) : "还没有"}。压缩加密存放，用 hibernut 放回，不要手动改动。`,
          ` · ${S.ov && S.ov.store_local_bytes ? bytes(S.ov.store_local_bytes) : "empty"}. Compressed and encrypted; wake sessions from hibernut, don't edit these files.`)),
      h("button", { class: "btn ghost sm", onclick: () => reveal("store") }, L("打开", "Open"))),
  ]));

  // Devices
  if (S.devices.length > 1) {
    out.push(...group(L("电脑", "Computers"), S.devices.map((d) => row(d.me ? L(`这台 ${d.name}`, `This ${d.name}`) : d.name,
      `${d.os} · ${sessionsN(d.sessions)}` + (d.me ? "" : L(" · 只同步会话，登录信息留在各自电脑", " · sessions only, logins stay local")),
      h("span", { class: "value" + (d.me ? " good" : "") }, d.me ? L("当前", "Current") : ago(d.updated))))));
  }

  // AI
  out.push(...group(L("让 AI 帮你查会话", "Let AI look things up"), [
    row(L("允许 AI 搜索和阅读会话", "Let AI search and read sessions"), L("AI 只能读，放回或收起要你在这里确认", "Read-only. Waking or hibernating asks for your OK here."), toggle("ai", c.ai.enabled)),
    row(L("发给 AI 前遮掉密钥", "Mask secrets for AI"), L("把 API key、token 和密码替换成 ***", "Replace API keys, tokens, and passwords with ***"), toggle("ai-mask", c.ai.mask_secrets)),
    row(L("接入 AI 工具", "Connect AI tools"), L("在 Claude Code 或 Codex 里添加 hibernut 的 MCP 服务，支持 recall_memory 原话回忆", "Add hibernut's MCP server to Claude Code or Codex for recall_memory"), h("span", { class: "actions" },
      h("button", { class: "btn ghost sm", onclick: () => mcpInstall(["claude"]) }, "Claude Code"),
      h("button", { class: "btn ghost sm", onclick: () => mcpInstall(["codex"]) }, "Codex"))),
  ]));

  // General
  const roots = c.roots.filter((x) => x.exists);
  const up = S.update || {};
  const upSub = up.available ? L(`当前 ${up.current}，有新版本 ${up.latest}`, `You have ${up.current}; ${up.latest} is out`)
    : up.checked ? L(`${up.current || ""} · 已是最新 · ${ago(up.checked)}检查`, `${up.current || ""} · up to date · checked ${ago(up.checked)}`)
    : (up.current || "");
  out.push(...group(L("通用", "General"), [
    row(L("语言", "Language"), null, select("language", /^zh/i.test(c.language) ? "zh" : /^en/i.test(c.language) ? "en" : "auto", [["auto", L("跟随系统", "System")], ["zh", "简体中文"], ["en", "English"]])),
    row(L("自动检查更新", "Check for updates"), L("每天向 GitHub 查一次有没有新版本，不发送任何会话内容", "Asks GitHub once a day whether there's a new version. Nothing about your sessions is sent."), toggle("check-updates", c.check_updates !== false)),
    row(L("会话在哪", "Where sessions are"), roots.length
      ? h("div", { class: "paths" }, roots.flatMap((x) => [h("span", { class: "k" }, rootLabel(x)), h("span", { class: "p mono", "data-tip": x.path }, tilde(x.path))]))
      : h("span", { class: "sub" }, L("没找到 Claude Code、Codex 或 Antigravity 的会话目录", "No Claude Code, Codex, or Antigravity session folders found")), null),
    row(L("版本", "Version"), h("span", { class: "sub wrap" }, upSub, up.available && up.url ? [" · ", h("a", { class: "link", style: "padding:0", href: up.url, target: "_blank" }, L("更新内容", "What's new"))] : null),
      up.available
        ? h("button", { class: "btn sm", disabled: S.job && S.job.running, onclick: openUpdate }, L(`更新到 ${up.latest}`, `Update to ${up.latest}`))
        : h("button", { class: "btn ghost sm", disabled: !!S.checkingUpdate, onclick: checkUpdate }, S.checkingUpdate ? L("检查中…", "Checking…") : L("检查更新", "Check now"))),
  ]));

  const advChev = h("span", { class: "chev" + (S.advWas ? " down" : "") }, IC.chev());
  if (S.advWas !== S.adv) requestAnimationFrame(() => requestAnimationFrame(() => advChev.classList.toggle("down", S.adv)));
  S.advWas = S.adv;
  out.push(h("section", { class: "card" }, h("div", { class: "row click", id: "adv-row", role: "button", tabindex: "0", "aria-expanded": String(S.adv), onclick: () => { S.adv = !S.adv; paint(); },
      onkeydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); S.adv = !S.adv; paint(); $("adv-row") && $("adv-row").focus({ preventScroll: true }); } } },
    h("span", { class: "grow" }, h("span", { class: "t" }, L("高级设置", "Advanced"))), advChev)));
  if (S.adv) {
    const level = c.compression_level <= 3 ? "fast" : c.compression_level >= 15 ? "max" : "balanced";
    out.push(h("section", { class: "card" }, [
      row(L("历史版本", "Version history"), L(`近 ${c.retention.daily} 天每天 1 份，近 ${c.retention.weekly} 周每周 1 份，近 ${c.retention.monthly} 个月每月 1 份`, `Daily for ${c.retention.daily} days, weekly for ${c.retention.weekly} weeks, monthly for ${c.retention.monthly} months`),
        select("retention", `${c.retention.daily},${c.retention.weekly},${c.retention.monthly}`, [["7,4,12", L("保留 1 年", "Keep 1 year")], ["7,4,3", L("保留 3 个月", "Keep 3 months")], ["14,8,24", L("保留 2 年", "Keep 2 years")]])),
      row(L("压缩强度", "Compression"), L("越强越省空间，处理稍慢", "Stronger saves more space but takes longer"), select("compression", level, [["fast", L("快", "Fast")], ["balanced", L("均衡", "Balanced")], ["max", L("最强", "Strongest")]])),
      row("Claude Code", L("管理 Claude Code 的会话", "Manage Claude Code sessions"), toggle("agent.claude", c.agents.claude)),
      row("Codex", L("管理 Codex 的会话", "Manage Codex sessions"), toggle("agent.codex", c.agents.codex)),
      row("Antigravity", L("管理 Antigravity 命令行和应用的会话", "Manage Antigravity CLI and app sessions"), toggle("agent.agy", c.agents.agy)),
      row(L("清理旧版本", "Clean up old versions"), L("按上面的规则清理多余的历史版本", "Remove older versions outside the rules above"), h("button", { class: "btn ghost sm", onclick: () => runJob("/api/prune", {}, (j) => toast(j.error || L(`已回收 ${bytes(j.result.bytes_freed)}`, `Freed ${bytes(j.result.bytes_freed)}`), j.error ? "err" : "ok")) }, L("清理", "Clean up"))),
      row(L("完整校验", "Full check"), L("逐块解密核对所有备份", "Decrypt and check every piece of every backup"), h("button", { class: "btn ghost sm", onclick: () => runJob("/api/verify", {}, (j) => toast(j.error || (j.result.problems.length ? L(`发现 ${j.result.problems.length} 个问题`, `Found ${j.result.problems.length} issues`) : L(`${j.result.snapshots} 个版本全部完好`, `All ${j.result.snapshots} versions intact`)), j.error || j.result.problems.length ? "err" : "ok")) }, L("校验", "Check"))),
      row(L("数据位置", "Data folder"), h("span", { class: "sub mono", "data-tip": c.paths.data }, tilde(c.paths.data)), null),
    ]));
  }
  if (S.keyShown === "load") showKey();
  return out;
}
async function reveal(what) {
  try { await api("/api/reveal", { body: { what } }); } catch (e) { toast(e.message, "err"); }
}
async function showKey() {
  try {
    const k = await api("/api/key");
    S.keyShown = k.key;
    paint();
  } catch (e) { toast(e.message, "err"); }
}
// Automatic backup. A pause set from the menu bar shows as off here, and
// turning it on lifts the pause too.
function autoToggle(c) {
  const has = c.destinations.length > 0;
  const on = has && c.auto_backup && !c.paused;
  return h("button", { type: "button", role: "switch", "aria-checked": String(on), class: "switch" + (on ? " on" : ""), disabled: !has,
    onclick: async () => {
      if (on) return setKey("auto-backup", "off");
      try { if (c.paused) await api("/api/settings", { body: { key: "paused", value: "off" } }); } catch (e) { return toast(e.message, "err"); }
      setKey("auto-backup", "on");
    } }, h("span"));
}
// ------------------------------------------------------------------ update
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
      ? L("会下载新版，校验无误后替换 hibernut 程序，重新启动后生效。会话、备份和设置都不受影响。", "Downloads the new version, checks it, then replaces the hibernut program. It takes effect next time hibernut starts. Sessions, backups and settings stay as they are.")
      : L("会下载新版，校验无误后安装，hibernut 会自动重新打开。会话、备份和设置都不受影响。", "Downloads the new version, checks it, then installs it. hibernut reopens by itself. Sessions, backups and settings stay as they are."),
    ok: L("更新", "Update"),
  });
  if (!yes) return;
  runJob("/api/update/install", {}, (j) => {
    if (j.error) return toast(L("更新失败：", "Update failed: ") + j.error, "err");
    const r = j.result || {};
    if (r.kind !== "cli") { S.restarting = r.version; waitForRestart(); }
    else toast(L(`已更新到 ${r.version}，重新启动 hibernut 后生效`, `Updated to ${r.version}. Restart hibernut to use it.`), "ok");
  });
}
// The app is restarting into the new version: wait, then reload the page.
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
    title: L(`不再备份到「${name}」？`, `Stop backing up to “${name}”?`),
    body: L("已有的备份文件会保留。如果有已移走的会话，要先放回。", "Existing backups won't be deleted. Wake any moved-out sessions first."),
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
  f.path = h("input", { type: "text", placeholder: L("选一个文件夹，或粘贴路径", "Choose a folder, or paste a path"), autocomplete: "off" });
  if (S.pickedPath) f.path.value = S.pickedPath;
  const choose = h("button", { type: "button", class: "btn ghost", onclick: async () => {
    choose.disabled = true;
    try {
      const r = await api("/api/pick-folder", { body: {} });
      if (r.path) { f.path.value = r.path; S.pickedPath = r.path; }
    } catch (e) { toast(e.message, "err"); }
    choose.disabled = false;
  } }, L("选择…", "Choose…"));
  const drives = h("span", { class: "drives" });
  api("/api/volumes").then((vs) => {
    if (!vs.length) return;
    drives.append(h("span", { class: "muted" }, L("检测到：", "Found: ")),
      ...vs.map((v) => h("button", { type: "button", class: "btn ghost sm", "data-tip": v.path, onclick: () => { f.path.value = v.path; S.pickedPath = v.path; } }, v.name)));
  }).catch(() => {});
  return h("label", { class: "field full" }, L("文件夹", "Folder"),
    h("span", { class: "pickrow" }, f.path, choose), drives);
}
function destForm() {
  const kinds = [["folder", L("文件夹 / 移动硬盘 / NAS", "Folder / external drive / NAS")], ["webdav", "WebDAV"], ["s3", L("对象存储（S3 / R2 / OSS / COS）", "Object storage (S3 / R2 / OSS / COS)")]];
  const f = {};
  const input = (k, label, ph, type, full) => {
    f[k] = h("input", { type: type || "text", placeholder: ph || "", autocomplete: "off" });
    return h("label", { class: "field" + (full ? " full" : "") }, label, f[k]);
  };
  const opt = L("（可选）", " (optional)");
  const fields = {
    folder: [folderField(f)],
    webdav: [input("endpoint", L("地址", "URL"), "https://dav.example.com/remote.php/dav/files/me/", "text", true), input("username", L("账号", "Username")), input("password", L("密码", "Password"), "", "password"), input("root", L("子目录", "Subfolder") + opt, "hibernut-store")],
    s3: [input("endpoint", "Endpoint", "https://<account>.r2.cloudflarestorage.com", "text", true), input("bucket", "Bucket"), input("region", "Region" + opt, "auto"), input("access_key_id", "Access Key ID"), input("secret_access_key", "Secret Access Key", "", "password"), input("root", L("子目录", "Subfolder") + opt, "hibernut-store")],
  }[S.addDest];
  const kindSel = h("select", { class: "pick", onchange: (e) => { S.addDest = e.target.value; paint(); } }, kinds.map(([v, l]) => h("option", { value: v, selected: v === S.addDest }, l)));
  const name = h("input", { placeholder: L("可选", "Optional") });
  const save = async (e) => {
    e.target.disabled = true;
    const body = { type: S.addDest, name: name.value.trim() || null };
    for (const [k, el] of Object.entries(f)) body[k] = el.value.trim();
    try {
      const r = await api("/api/destinations", { body });
      S.addDest = "";
      S.pickedPath = "";
      toast(r.joined ? L("找到之前的备份，正在读取…", "Found existing backups. Loading them…") : L("已添加，正在第一次备份…", "Added. Running the first backup…"), "info");
      runJob("/api/backup", {}, (j) => toast(j.error ? L("备份出错：", "Backup failed: ") + j.error : L("第一次备份完成", "First backup done"), j.error ? "err" : "ok"));
    } catch (err) {
      toast(err.message, "err");
      e.target.disabled = false;
    }
  };
  return h("div", { class: "form" },
    h("label", { class: "field" }, L("类型", "Type"), kindSel),
    h("label", { class: "field" }, L("名称", "Name"), name),
    fields,
    h("span", { class: "full muted small selectable" }, L("上传前已在本地加密，云端看不到内容。Google Drive 请在终端添加：", "Encrypted locally before upload. For Google Drive, run: "), h("span", { class: "cmd" }, "hibernut dest add gdrive")),
    h("div", { class: "full actions end" }, h("button", { class: "btn ghost", onclick: () => { S.addDest = ""; S.pickedPath = ""; paint(); } }, L("取消", "Cancel")), h("button", { class: "btn", onclick: save }, L("测试并添加", "Test and add"))));
}

// ------------------------------------------------------------------ usage
/** 12345678 → "12.3M" */
function count(v) {
  if (v < 1e4) return n(v);
  const [d, u] = v < 999950 ? [1e3, "K"] : v < 999950000 ? [1e6, "M"] : [1e9, "B"];
  return (v / d).toFixed(1) + u;
}
/** Cost at list price; "≥" when some calls used a model without a known price. */
function money(s) {
  if (s.unpriced_calls === s.calls) return "—";
  if (s.cost > 0 && s.cost < 0.01) return s.unpriced_calls ? ">$0" : "<$0.01";
  return (s.unpriced_calls ? "≥$" : "$") + s.cost.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}
const requestsEn = (v) => `${n(v)} request${v === 1 ? "" : "s"}`;
const hitRate = (s) => (s.input + s.cache_read ? Math.round((s.cache_read / (s.input + s.cache_read)) * 100) + "%" : "—");
const modelLabel = (m) => m || L("未知模型", "Unknown model");
/** A bucket's name: on the axis (short) or in full. */
function bucketLabel(ms, unit, short) {
  const lang = S.lang === "zh" ? "zh-CN" : "en-US";
  const d = new Date(ms);
  if (unit === "hour") {
    const p = (x) => String(x).padStart(2, "0");
    return short ? `${p(d.getHours())}:00` : `${p(d.getHours())}:00 – ${p(d.getHours())}:59`;
  }
  if (unit === "month") return d.toLocaleDateString(lang, short ? { year: "2-digit", month: "short" } : { year: "numeric", month: "long" });
  return d.toLocaleDateString(lang, short ? { month: "short", day: "numeric" } : { year: "numeric", month: "short", day: "numeric", weekday: "short" });
}
/** The model filter's value for requests whose model isn't known. */
const NO_MODEL = "?";
/** Change what the page shows and load it; the list of requests starts over. */
function pickUsage(patch) {
  Object.assign(S.use, { limit: 50, open: "", at: -1, error: "" }, patch, { stale: true });
  paint();
  loadUsage();
}
/** One session's requests, from its details. */
function showRequests(session) {
  Object.assign(S.use, { range: "all", agent: "", session, by: "request", model: "", sort: "newest", limit: 50, open: "", data: null, reqs: null, at: -1, error: "" });
  go("usage");
}
/** 1234 → "1.2 秒", 75000 → "1 分 15 秒" */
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
    q.set("limit", u.limit);
    const [data, reqs] = await Promise.all([api("/api/usage?" + p), u.by === "request" ? api("/api/usage/requests?" + q) : null]);
    if (seq !== loadUsage.seq) return;
    // Nothing new since the last look: leave the page (hover, selection) alone.
    const shown = JSON.stringify([data, reqs]);
    const auto = !u.stale; // a refresh, not a choice made here
    const same = data.ready && !u.stale && !u.error && shown === loadUsage.shown && $("main").querySelector(".usage");
    loadUsage.shown = shown;
    if (same) return;
    u.data = data;
    if (reqs) u.reqs = reqs;
    u.error = "";
    // Rebuilding would close a menu that is open.
    const ae = document.activeElement;
    if (auto && ae && ae.tagName === "SELECT" && $("main").contains(ae) && $("main").querySelector(".usage")) { loadUsage.shown = ""; return; }
  } catch (e) {
    if (seq !== loadUsage.seq) return;
    // Numbers of another filter under this one would be wrong; on a refresh the old ones are fine.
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
  const out = [h("div", { class: "filters" },
    h("div", { class: "seg small segs", "data-seg": "usage-range", role: "group", "aria-label": L("时间范围", "Time range") },
      ranges.map(([id, label]) => h("button", { type: "button", id: "usage-range-" + id, class: u.range === id ? "on" : "", "aria-pressed": String(u.range === id), onclick: () => pick({ range: id }) }, label))),
    h("span", { class: "sp" }),
    h("span", { class: "fsel" }, h("select", { id: "usage-agent", "aria-label": L("工具", "Tool"), onchange: (e) => pick({ agent: e.target.value }) },
      h("option", { value: "" }, L("全部工具", "All tools")),
      Object.entries(AG).map(([k, a]) => h("option", { value: k, selected: u.agent === k }, a.name)))))];
  if (u.session) {
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow t" }, L("只看会话：", "Only this session: "), u.session.title || L("(无标题)", "(untitled)")),
      h("button", { type: "button", class: "btn ghost", onclick: () => pick({ session: null }) }, L("看全部会话", "All sessions")))));
  }
  if (!r && u.error) {
    return [...out, h("section", { class: "card" }, h("div", { class: "empty" }, h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("读取用量出错：", "Couldn't load usage: ") + u.error),
      h("button", { type: "button", id: "usage-retry", class: "btn", onclick: () => loadUsage() }, L("重试", "Try again"))))];
  }
  if (!r) return [...out, h("section", { class: "card" }, h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")))];
  const sc = S.ov && S.ov.scanning;
  if (!r.ready) {
    const done = sc && sc.stage === "usage" && sc.total > 0 ? Math.round((sc.done / sc.total) * 100) : 0;
    out.push(h("section", { class: "card" }, h("div", { class: "free" }, h("span", { class: "spin" }),
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("第一次统计，正在读取所有会话的 token 记录，数字会陆续增加。", "Counting for the first time: reading the tokens recorded in every session. The numbers will keep growing.")),
        h("div", { class: "bar" + (done ? "" : " indet") }, h("span", { style: `width:${Math.max(3, done)}%` }))))));
  }
  const t = r.total;
  if (!t.calls) {
    if (r.ready) out.push(h("section", { class: "card" }, h("div", { class: "empty" }, h("span", { class: "ic" }, IC.chart()),
      h("span", { class: "h" }, L("这段时间没有 token 记录", "No tokens recorded in this period")))));
    return out;
  }
  const body = h("div", { class: "usage" + (u.stale ? " stale" : "") },
    h("section", { class: "card tiles four" },
      tile(count(t.input + t.output), L("Token", "Tokens"), L(`输入 ${count(t.input)} · 输出 ${count(t.output)}`, `${count(t.input)} in · ${count(t.output)} out`)),
      tile(count(t.cache_read), L("缓存读取", "Cache read"), L(`命中率 ${hitRate(t)}`, `${hitRate(t)} hit rate`)),
      tile(n(t.calls), L("请求", "Requests"), t.reasoning ? L(`思考 ${count(t.reasoning)}，含在输出里`, `${count(t.reasoning)} thinking, in output`) : ""),
      tile(money(t), L("牌价估算", "At list price"), t.unpriced_calls ? L(`${n(t.unpriced_calls)} 次请求没有牌价`, `${requestsEn(t.unpriced_calls)} without a list price`) : L("不是实际账单", "An estimate, not a bill"))),
    usageChart(r),
    usageTable(r),
    h("p", { class: "note" }, L("只统计这台电脑，包含子代理和后台任务。输入不含缓存读取；费用按各家 API 牌价估算，订阅用户不会真的付这笔钱。会话删除或移走后，数字仍会保留。",
      "This computer only, sub-agents and background runs included. Input leaves out cache reads. Cost is estimated at API list prices, not what a subscription charges. Numbers stay after a session is deleted or moved out.")));
  out.push(body);
  return out;
}
/** Round up to 1, 2, 4 or 5 × 10ⁿ, so that half of it is short too. */
function niceMax(v) {
  const p = 10 ** Math.floor(Math.log10(Math.max(v, 1)));
  return [1, 2, 4, 5, 10].map((m) => m * p).find((x) => x >= v);
}
/** Stacked columns, input under output. One tab stop; arrow keys move between columns. */
function usageChart(r) {
  const bs = r.buckets;
  const top = niceMax(Math.max(...bs.map((b) => b.input + b.output)));
  const pct = (v) => (v / top) * 100;
  const title = { hour: L("每小时 token", "Tokens by hour"), day: L("每天 token", "Tokens by day"), month: L("每月 token", "Tokens by month") }[r.unit];
  const step = Math.ceil(bs.length / Math.max(2, Math.min(7, Math.floor(($("main").clientWidth - 110) / 76)))); // labels that fit
  let at = -1;
  const back = Math.min(S.use.at, bs.length - 1); // the column being read before a repaint
  let tipEl = null;
  const cols = bs.map((b, i) => h("div", { class: "col", onpointerenter: () => show(i) },
    h("div", { class: "stack" },
      // Under a pixel it would only be a stray line; the readout and the table still have it.
      pct(b.output) >= 0.6 ? h("span", { class: "out", style: `height:${pct(b.output)}%` }) : null,
      b.input ? h("span", { class: "in", style: `height:${pct(b.input)}%` }) : null)));
  const plot = h("div", { class: "plot", id: "usage-plot", tabindex: "0", role: "group", "aria-label": L(`${title}，用左右方向键查看`, `${title}. Use the arrow keys to read it.`),
    onpointerleave: () => hide(), onblur: () => { hide(); S.use.at = -1; },
    onfocus: () => { if (back >= 0 && at < 0) { S.use.at = back; show(back); } },
    onkeydown: (e) => {
      const to = { ArrowLeft: at < 0 ? bs.length - 1 : at - 1, ArrowRight: at + 1, Home: 0, End: bs.length - 1 }[e.key];
      if (to == null) return;
      e.preventDefault();
      S.use.at = Math.max(0, Math.min(bs.length - 1, to));
      show(S.use.at);
    } }, h("div", { class: "cols" }, cols));
  const live = h("span", { class: "sr", "aria-live": "polite" });
  function hide() {
    if (at >= 0) cols[at].classList.remove("on");
    at = -1;
    if (tipEl) tipEl.remove();
    tipEl = null;
  }
  function show(i) {
    if (i === at) return;
    hide();
    at = i;
    const b = bs[i];
    cols[i].classList.add("on");
    const line = (key, v, l) => h("span", { class: "tl" }, h("i", { class: key }), h("b", {}, v), l);
    tipEl = h("div", { class: "chart-tip" }, h("span", { class: "when" }, bucketLabel(b.start, r.unit)),
      line("out", count(b.output), L("输出", "output")), line("in", count(b.input), L("输入", "input")), line("", count(b.cache_read), L("缓存读取", "cache read")),
      b.calls ? line("", money(b), L("牌价", "list price")) : null);
    plot.append(tipEl);
    const c = cols[i];
    const w = tipEl.offsetWidth;
    const right = c.offsetLeft + c.offsetWidth + 8;
    tipEl.style.left = (right + w > plot.clientWidth ? Math.max(0, c.offsetLeft - w - 8) : right) + "px";
    live.textContent = document.activeElement === plot ? tipEl.innerText.replace(/\s+/g, " ") : "";
  }
  return h("section", { class: "card chart" },
    h("div", { class: "chart-head" }, h("span", { class: "t" }, title),
      h("span", { class: "legend" }, h("i", { class: "in" }), L("输入", "Input"), h("i", { class: "out" }), L("输出", "Output"))),
    h("div", { class: "chart-body" },
      h("div", { class: "yaxis", "aria-hidden": "true" }, [top, top / 2, 0].map((v) => h("span", {}, count(v).replace(".0", "")))),
      plot),
    h("div", { class: "xaxis", "aria-hidden": "true" }, bs.map((b, i) => h("span", {}, i % step === 0 ? h("em", {}, bucketLabel(b.start, r.unit, true)) : null))), live);
}
/** The same numbers as a table: by model, by tool, or by time. */
function usageTable(r) {
  const u = S.use;
  const time = { hour: L("小时", "Hour"), day: L("日期", "Day"), month: L("月份", "Month") }[r.unit];
  const tabs = [["model", L("模型", "Model")], ["tool", L("工具", "Tool")], ["time", time], ["request", L("请求", "Requests")]];
  const rows = u.by === "tool" ? r.agents.map((a) => ({ name: a.name, s: a }))
    : u.by === "time" ? r.buckets.filter((b) => b.calls).reverse().map((b) => ({ name: bucketLabel(b.start, r.unit), s: b }))
      : r.models.map((m) => ({ name: modelLabel(m.model), sub: m.agents.map((a) => AG[a].name).join(L("、", ", ")), s: m }));
  const max = Math.max(...rows.map((x) => x.s.input + x.s.output), 1);
  const all = Math.max(r.total.input + r.total.output, 1);
  const share = (s) => { const p = ((s.input + s.output) / all) * 100; return p > 0 && p < 1 ? "<1%" : Math.round(p) + "%"; };
  const head = h("div", { class: "table-head" }, h("div", { class: "seg small", "data-seg": "usage-by", role: "group", "aria-label": L("分组", "Group by") },
    tabs.map(([id, label]) => h("button", { type: "button", id: "usage-by-" + id, class: u.by === id ? "on" : "", "aria-pressed": String(u.by === id),
      onclick: () => { if (id === "request") pickUsage({ by: id }); else { u.by = id; paint(); } } }, label))));
  if (u.by === "request") return requestTable(r, head);
  return h("section", { class: "card" }, head,
    h("div", { class: "table-wrap" }, h("table", { class: "utable" },
      h("thead", {}, h("tr", {}, [tabs.find((x) => x[0] === u.by)[1], L("占比", "Share"), L("输入", "Input"), L("输出", "Output"), L("缓存读取", "Cache read"), L("命中率", "Hit rate"), L("请求", "Requests"), L("牌价", "List price")]
        .map((c) => h("th", { scope: "col" }, c)))),
      h("tbody", {}, rows.map(({ name, sub, s }) => h("tr", {},
        h("th", { scope: "row" }, h("span", { class: "nm" }, name), sub ? h("span", { class: "sub" }, sub) : null),
        h("td", { class: "share" }, h("span", { class: "meter" }, h("span", { style: `width:${((s.input + s.output) / max) * 100}%` })), h("span", { class: "pc" }, share(s))),
        h("td", {}, count(s.input)), h("td", {}, count(s.output)), h("td", {}, count(s.cache_read)), h("td", {}, hitRate(s)), h("td", {}, n(s.calls)), h("td", {}, money(s))))))));
}

const KIND = {
  subagent: () => L("子代理", "Sub-agent"), background: () => L("后台任务", "Background run"), compact: () => L("压缩上下文", "Compaction"),
};
/** Every single request, newest first; click one for its details. */
function requestTable(r, head) {
  const u = S.use;
  head.append(h("span", { class: "sp" }), h("span", { class: "fsel" },
    h("select", { id: "req-model", class: "pick", "aria-label": L("模型", "Model"), onchange: (e) => pickUsage({ model: e.target.value }) },
      h("option", { value: "" }, L("全部模型", "All models")),
      [...new Set([...r.models.map((m) => m.model || NO_MODEL), ...(u.model ? [u.model] : [])])].map((m) => h("option", { value: m, selected: u.model === m }, m === NO_MODEL ? modelLabel("") : m))),
    h("select", { id: "req-sort", class: "pick", "aria-label": L("排序", "Sort"), onchange: (e) => pickUsage({ sort: e.target.value }) },
      [["newest", L("最近的在前", "Newest first")], ["tokens", L("token 最多", "Most tokens")], ["slowest", L("耗时最长", "Slowest")]]
        .map(([v, l]) => h("option", { value: v, selected: u.sort === v }, l)))));
  if (!u.reqs) return h("section", { class: "card" }, head, h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")));
  const { items, total } = u.reqs;
  if (!items.length) return h("section", { class: "card" }, head, h("div", { class: "empty" }, h("span", { class: "h" }, L("没有符合的请求", "No matching requests"))));
  const cols = [L("模型", "Model"), L("时间", "Time"), L("输入", "Input"), L("输出", "Output"), L("缓存读取", "Cache read"), L("耗时", "Took"), L("牌价", "List price")];
  const rows = items.flatMap((q) => {
    const open = u.open === q.id;
    const flip = () => { u.open = open ? "" : q.id; paint(); const b = $("req-" + q.id); if (b) b.focus({ preventScroll: true }); };
    const row = h("tr", { class: "rq" + (open ? " open" : ""), onclick: () => { if (!String(getSelection())) flip(); } },
      h("th", { scope: "row" }, h("button", { type: "button", id: "req-" + q.id, class: "nm", "aria-expanded": String(open), onclick: stop(flip) }, modelLabel(q.model)),
        h("span", { class: "sub" }, [AG[q.agent].name, q.effort, KIND[q.kind] && KIND[q.kind](), q.title].filter(Boolean).join(" · "))),
      h("td", {}, reqTime(q.ts)),
      h("td", {}, count(q.input)), h("td", {}, count(q.output)), h("td", {}, count(q.cache_read)), h("td", {}, took(q.ms)), h("td", {}, reqCost(q)));
    return open ? [row, h("tr", { class: "rq-detail" }, h("td", { colspan: String(cols.length) }, requestDetail(q)))] : [row];
  });
  return h("section", { class: "card" }, head,
    h("div", { class: "table-wrap" }, h("table", { class: "utable reqs" },
      h("thead", {}, h("tr", {}, cols.map((c) => h("th", { scope: "col" }, c)))), h("tbody", {}, rows))),
    h("div", { class: "more" }, h("span", {}, L(`${n(items.length)} / ${n(total)} 个请求`, `${n(items.length)} of ${requestsEn(total)}`)),
      items.length < total && u.limit < 500
        ? h("button", { type: "button", id: "usage-more", class: "btn ghost", onclick: () => pickUsage({ limit: Math.min(500, u.limit + 100), open: u.open }) }, L("再显示一些", "Show more")) : null));
}
/** Single requests cost fractions of a cent: keep enough digits. */
const reqCost = (q) => (q.unpriced_calls ? "—" : q.cost > 0 && q.cost < 0.00005 ? "<$0.0001" : "$" + q.cost.toFixed(q.cost < 1 ? 4 : 2));
function reqTime(ms) {
  const d = new Date(ms);
  const time = d.toLocaleTimeString("en-GB");
  return d.toDateString() === new Date().toDateString() ? time : `${d.toLocaleDateString(S.lang === "zh" ? "zh-CN" : "en-US", { month: "short", day: "numeric" })} ${time}`;
}
function requestDetail(q) {
  const lang = S.lang === "zh" ? "zh-CN" : "en-US";
  const prompt = q.input + q.cache_read;
  const pairs = [
    [L("模型", "Model"), modelLabel(q.model) + (q.raw_model && q.raw_model !== q.model ? L(`（记录里写的是 ${q.raw_model}）`, ` (recorded as ${q.raw_model})`) : "")],
    [L("时间", "Time"), new Date(q.ts).toLocaleString(lang)],
    [L("来源", "From"), [AG[q.agent].name, KIND[q.kind] ? KIND[q.kind]() : L("主对话", "Main conversation")].join(" · ")],
    [L("思考强度", "Effort"), q.effort + (q.fast ? L(" · 快速模式", " · fast mode") : "")],
    [L("发送的上下文", "Context sent"), L(`${n(prompt)} token，${hitRate(q)} 来自缓存`, `${n(prompt)} tokens, ${hitRate(q)} from cache`)],
    [L("新输入", "New input"), n(q.input - q.cache_write)],
    [L("缓存写入", "Cache write"), q.cache_write ? n(q.cache_write) + (q.cache_write_1h ? L(`（${n(q.cache_write_1h)} 保留 1 小时）`, ` (${n(q.cache_write_1h)} kept for 1 hour)`) : "") : ""],
    [L("缓存读取", "Cache read"), n(q.cache_read)],
    [L("输出", "Output"), n(q.output) + (q.reasoning ? L(`（思考 ${n(q.reasoning)}）`, ` (${n(q.reasoning)} thinking)`) : "")],
    [L("耗时（含等待和重试）", "Took, waits and retries included"), q.ms == null ? "" : took(q.ms) + (q.ms >= 500 && q.output * 1000 >= q.ms ? L(`，平均每秒 ${n(Math.round(q.output / (q.ms / 1000)))} token`, `, ${n(Math.round(q.output / (q.ms / 1000)))} tokens per second overall`) : "")],
    [L("牌价", "List price"), reqCost(q)],
    [L("请求 ID", "Request ID"), q.request],
  ].filter(([, v]) => v);
  return h("div", { class: "rq-box" },
    h("dl", {}, pairs.flatMap(([k, v]) => [h("dt", {}, k), h("dd", {}, v)])),
    h("div", { class: "acts" },
      q.title ? h("button", { type: "button", class: "btn ghost", onclick: () => go("sessions", { q: q.session.slice(q.session.indexOf(":") + 1), seg: "all", agent: "", device: "" }) }, L(`打开会话「${short(q.title)}」`, `Open session “${short(q.title)}”`)) : null,
      S.use.session ? null : h("button", { type: "button", class: "btn ghost", onclick: () => { pickUsage({ session: { key: q.session, title: q.title }, range: "all" }); $("pane").scrollTop = 0; } }, L("只看这个会话的请求", "Only this session's requests"))));
}
const short = (t) => (t.length > 28 ? t.slice(0, 27) + "…" : t);

// ----------------------------------------------------------------- memory
function memQueryInput() {
  if (memQueryInput.el) {
    if (memQueryInput.el.value !== S.mem.q && document.activeElement !== memQueryInput.el) {
      memQueryInput.el.value = S.mem.q;
    }
  } else {
    const el = h("input", { type: "search", id: "mem-q", autocomplete: "off", spellcheck: "false", value: S.mem.q });
    el.addEventListener("input", () => {
      S.mem.q = el.value;
      clearTimeout(el.t);
      if (!el.value.trim()) {
        S.mem.res = null;
        S.mem.error = "";
        paintMemoryResults();
        return;
      }
      el.t = setTimeout(() => { if (!el.composing) runRecall(); }, 300);
    });
    el.addEventListener("compositionstart", () => { el.composing = true; });
    el.addEventListener("compositionend", () => {
      el.composing = false;
      S.mem.q = el.value;
      clearTimeout(el.t);
      if (el.value.trim()) el.t = setTimeout(() => runRecall(), 200);
    });
    el.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        clearTimeout(el.t);
        S.mem.q = el.value;
        runRecall();
      }
    });
    memQueryInput.el = el;
  }
  memQueryInput.el.placeholder = L("回忆过去的决策、报错解法、代码原因…", "Recall past decisions, bug fixes, or rationale…");
  memQueryInput.el.setAttribute("aria-label", memQueryInput.el.placeholder);
  return memQueryInput.el;
}

function memProjectInput() {
  if (memProjectInput.el) {
    if (memProjectInput.el.value !== S.mem.project && document.activeElement !== memProjectInput.el) {
      memProjectInput.el.value = S.mem.project;
    }
  } else {
    const el = h("input", { type: "text", id: "mem-project", class: "mem-proj", list: "mem-projects-list", autocomplete: "off", spellcheck: "false", value: S.mem.project });
    el.addEventListener("input", () => {
      S.mem.project = el.value;
      clearTimeout(el.t);
      el.t = setTimeout(() => { if (S.mem.q.trim()) runRecall(); }, 280);
    });
    el.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        clearTimeout(el.t);
        S.mem.project = el.value;
        if (S.mem.q.trim()) runRecall();
      }
    });
    memProjectInput.el = el;
  }
  memProjectInput.el.placeholder = L("筛选项目…", "Filter project…");
  memProjectInput.el.setAttribute("aria-label", L("按项目筛选", "Filter by project"));
  return memProjectInput.el;
}

async function loadMemoryStatus(inPlace) {
  try {
    const [st, sess] = await Promise.all([
      api("/api/memory/status"),
      S.mem.projects.length ? null : api("/api/sessions?limit=150").catch(() => null),
    ]);
    S.mem.status = st;
    if (sess && sess.items) {
      const seen = new Set();
      for (const r of sess.items) {
        const pn = projName(r.meta && r.meta.project);
        if (pn) seen.add(pn);
      }
      S.mem.projects = [...seen].sort();
    }
  } catch (e) {
    if (!inPlace) S.mem.error = S.mem.error || "";
  }
  paintRun();
  if (S.page === "memory") {
    if (inPlace && $("mem-status-host")) {
      $("mem-status-host").replaceChildren(...memoryStatusCards());
    } else {
      paint();
    }
  }
}

async function runRecall() {
  const m = S.mem;
  const q = m.q.trim();
  if (!q) {
    m.res = null;
    m.error = "";
    m.loading = false;
    paintMemoryResults();
    return;
  }
  const seq = (runRecall.seq = (runRecall.seq || 0) + 1);
  m.loading = true;
  m.error = "";
  paintMemoryResults();
  const p = new URLSearchParams({ query: q, limit: String(m.limit), neighbors: String(m.neighbors) });
  if (m.agent) p.set("agent", m.agent);
  if (m.project.trim()) p.set("project", m.project.trim());
  try {
    const res = await api("/api/memory/recall?" + p);
    if (seq !== runRecall.seq) return;
    m.res = res;
    m.error = "";
  } catch (e) {
    if (seq !== runRecall.seq) return;
    m.error = e.message;
  }
  m.loading = false;
  paintMemoryResults();
}

function enableMemoryModel() {
  runJob("/api/memory/enable", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("启用语义模型失败", "Couldn't enable semantic model"), "err"); return; }
    toast(L("语义向量模型已就绪，正在后台索引会话", "Local embedding model enabled"), "ok");
    loadMemoryStatus();
    if (S.mem.q.trim()) runRecall();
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
    if (S.mem.q.trim()) runRecall();
  });
  loadMemoryStatus(true);
}

async function toggleMemoryPause(paused) {
  try {
    await api("/api/memory/pause", { body: { paused } });
    await loadMemoryStatus(true);
  } catch (e) { toast(e.message, "err"); }
}

async function confirmMemoryRebuild() {
  const yes = await ask({
    title: L("重建记忆索引？", "Rebuild memory index?"),
    body: L("会重新切分所有会话并建立双语记忆索引，原始会话与备份不受影响。", "Re-chunks and re-indexes your sessions for memory recall. Original sessions and backups stay untouched."),
    ok: L("重建", "Rebuild"),
  });
  if (!yes) return;
  runJob("/api/memory/rebuild", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("重建失败", "Rebuild failed"), "err"); return; }
    toast(L("记忆索引已重建", "Memory index rebuilt"), "ok");
    loadMemoryStatus();
    if (S.mem.q.trim()) runRecall();
  });
  loadMemoryStatus(true);
}

function memoryStatusCards() {
  const st = S.mem.status;
  const j = S.job;
  const busy = !!(j && j.running);
  const memJob = busy && typeof j.kind === "string" && j.kind.startsWith("memory-");
  const out = [];

  if (st && !st.model_ready) {
    const enabling = busy && j.kind === "memory-enable";
    const pct = enabling && j.total > 0 ? Math.max(4, Math.round((j.done / j.total) * 100)) : 0;
    const dlBytes = st.model_bytes || st.model_download_bytes || 0;
    const modelMeta = [st.model_name || st.model_id, dlBytes ? `~${bytes(dlBytes)}` : null, L("下载后缓存在本机，离线可用", "Cached locally once downloaded")].filter(Boolean).join(" · ");
    out.push(h("section", { class: "card mem-banner" },
      h("div", { class: "mem-banner-ic" }, IC.spark()),
      h("div", { class: "grow" },
        h("span", { class: "t" }, L("启用语义向量模型（本地运行，不发外网）", "Enable local embedding model")),
        h("span", { class: "sub" }, L("当前关键词与代码标识符检索（BM25）已可直接使用。下载轻量双语向量模型后，即可跨 Claude Code、Codex 与 Antigravity 解锁中英语义回忆，会话原文绝不离开这台电脑。",
          "Keyword and code-identifier recall (BM25) already works immediately. Download the compact bilingual embedding model to unlock semantic recall across Claude Code, Codex, and Antigravity — session text never leaves this computer.")),
        modelMeta ? h("span", { class: "meta-line" }, modelMeta) : null,
        enabling ? h("div", { class: "bar" + (pct ? "" : " indet") }, h("span", { style: pct ? `width:${pct}%` : "" })) : null),
      h("div", { class: "acts" },
        h("button", { type: "button", class: "btn", id: "mem-enable-btn", disabled: busy, onclick: enableMemoryModel },
          enabling ? L("正在下载…", "Downloading…") : L("启用语义向量模型", "Enable local embedding model")))));
  }

  if (st) {
    const totalSess = st.total_sessions || 0;
    const pending = st.pending_sessions != null ? st.pending_sessions : Math.max(0, totalSess - (st.indexed_sessions || 0));
    const idxSess = st.model_ready && st.pending_sessions != null
      ? Math.max(0, totalSess - pending)
      : Math.min(totalSess || st.indexed_sessions || 0, st.indexed_sessions || 0);
    const running = !!(st.backfill_running || memJob);
    const modeBadge = h("span", { class: "status " + (st.model_ready ? "st-local" : "st-remote") },
      st.model_ready ? L("混合语义 + BM25", "Hybrid semantic + BM25") : L("关键词 BM25", "Keyword BM25"));
    const statsParts = [
      L(`已索引 ${n(idxSess)} / ${n(totalSess)} 个会话`, `${n(idxSess)} / ${n(totalSess)} sessions indexed`),
      L(`${n(st.total_chunks || 0)} 个片段`, `${n(st.total_chunks || 0)} chunks`),
      bytes(st.index_bytes || 0),
    ];
    if (st.model_ready && st.model_name) statsParts.push(st.model_name);
    if (st.paused) statsParts.push(L("后台索引已暂停", "Indexing paused"));

    const pct = memJob && j.total > 0
      ? Math.max(3, Math.round((j.done / j.total) * 100))
      : totalSess > 0 ? Math.max(2, Math.round((idxSess / totalSess) * 100)) : 0;
    const showBar = running || pending > 0;

    out.push(h("section", { class: "card mem-status" },
      h("div", { class: "mem-status-row" },
        modeBadge,
        h("span", { class: "mem-status-stats" }, statsParts.join(" · ")),
        h("span", { class: "actions" },
          pending > 0 || running || st.paused
            ? h("button", { type: "button", class: "btn ghost sm", onclick: () => toggleMemoryPause(!st.paused) },
                st.paused ? L("继续", "Resume") : L("暂停", "Pause"))
            : null,
          pending > 0
            ? h("button", { type: "button", class: "btn ghost sm", disabled: busy, onclick: startMemoryBackfill },
                running ? L("正在索引…", "Indexing…") : L("立即索引", "Backfill now"))
            : totalSess > 0
              ? h("button", { type: "button", class: "btn quiet sm muted", disabled: busy, onclick: confirmMemoryRebuild }, L("重建", "Rebuild"))
              : null)),
      showBar ? h("div", { class: "bar" + (running && !pct ? " indet" : "") + (st.paused ? " paused" : "") },
        h("span", { style: pct ? `width:${pct}%` : "" })) : null));
  }
  return out;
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
  let before = Array.isArray(hit.before) ? hit.before : [];
  let after = Array.isArray(hit.after) ? hit.after : [];
  if (!before.length && !after.length && Array.isArray(hit.neighbors)) {
    const idx = hit.chunk_idx ?? 0;
    before = hit.neighbors.filter((x) => (x.chunk_idx ?? -1) < idx);
    after = hit.neighbors.filter((x) => (x.chunk_idx ?? 999999) > idx);
  }
  return { before, after };
}

function neighborBlock(nb, dir, id) {
  if (!nb || !nb.text) return null;
  const open = !!S.mem.ctxOpen[id];
  const turns = turnBadgeText(nb.turn_start, nb.turn_end);
  const label = [dir === "before" ? L("上文上下文 (-1)", "Context before (-1)") : L("下文上下文 (+1)", "Context after (+1)"), turns].filter(Boolean).join(" · ");
  const toggle = () => {
    S.mem.ctxOpen[id] = !open;
    paintMemoryResults();
  };
  return h("div", { class: "mem-neighbor" },
    h("div", { class: "mem-nb-head" },
      h("span", {}, label),
      h("button", { type: "button", class: "btn quiet sm muted", onclick: toggle }, open ? L("收起", "Collapse") : L("展开全文", "Expand"))),
    open ? h("div", { class: "mem-rich mem-nb-full" }, richText(nb.text))
         : h("div", { class: "mem-nb-preview", onclick: toggle }, plainMd(nb.text)));
}

function memoryHitCard(hit, idx) {
  const agentKey = AG[hit.agent] ? hit.agent : "claude";
  const ag = AG[agentKey];
  const turns = turnBadgeText(hit.turn_start, hit.turn_end);
  const shortId = hit.short_id || String(hit.session_id || "").slice(0, 8);
  const { before, after } = splitNeighbors(hit);
  const hitKey = hit.key || `${agentKey}:${hit.session_id || idx}`;
  const state = hit.state && hit.state !== "local" ? h("span", { class: "status st-" + hit.state }, stateLabel(hit.state)) : null;

  return h("article", { class: "card mem-hit" },
    h("div", { class: "mem-hit-head" },
      h("span", { class: "mark sm " + agentKey, "data-tip": ag.name, "aria-label": ag.name }, ag.mark),
      h("div", { class: "grow" },
        h("div", { class: "mem-hit-title-row" },
          h("span", { class: "t" }, hit.title || L("(无标题)", "(untitled)")),
          turns ? h("span", { class: "mem-pill turns" }, turns) : null,
          state),
        h("div", { class: "mem-prov" },
          h("span", {}, ag.name),
          hit.project ? ["·", h("span", { "data-tip": hit.project }, projName(hit.project))] : null,
          hit.ts ? ["·", h("span", { "data-tip": new Date(hit.ts).toLocaleString() }, fmtDay(hit.ts))] : null,
          shortId ? ["·", h("span", { class: "mono" }, shortId)] : null,
          hit.score != null ? ["·", h("span", {}, L(`相关度 ${Number(hit.score).toFixed(2)}`, `score ${Number(hit.score).toFixed(2)}`))] : null)),
      h("div", { class: "mem-hit-acts" },
        hit.key ? h("button", {
          type: "button",
          class: "btn ghost sm",
          onclick: () => openTranscript({ key: hit.key, meta: { title: hit.title || shortId } }, { turnStart: hit.turn_start || 0 }),
        }, L("打开原会话", "Open session")) : null)),
    h("div", { class: "mem-hit-body" },
      before.map((nb, i) => neighborBlock(nb, "before", `${hitKey}:b:${i}`)),
      h("div", { class: "mem-rich mem-passage" }, richText(hit.text || "")),
      after.map((nb, i) => neighborBlock(nb, "after", `${hitKey}:a:${i}`))));
}

function paintMemoryResults(hostEl) {
  const host = hostEl || $("mem-results");
  if (!host) return;
  const m = S.mem;
  const st = m.status;
  host.replaceChildren();

  if (!m.q.trim()) {
    const examples = [
      L("为什么当时选了这个技术方案", "Why did we choose this design"),
      L("上次报错是怎么定位和修复的", "How did we debug and fix the error"),
      L("加密备份和恢复密钥是怎么处理的", "How does encrypted backup key sync work"),
    ];
    host.append(h("section", { class: "card mem-starter" },
      h("span", { class: "t" }, L("跨工具原话记忆检索", "Cross-tool verbatim memory")),
      h("span", { class: "sub" }, L("直接找回 Claude Code、Codex 与 Antigravity 里的原始对话片段（包括已收起和已移走的旧会话），不经大模型摘要损耗，附带完整出处与前后上下文。",
        "Recall exact, un-summarized passages across Claude Code, Codex, and Antigravity — including hibernating and moved-out sessions — with full provenance and neighboring context.")),
      h("div", { class: "mem-chips" }, examples.map((ex) =>
        h("button", {
          type: "button",
          class: "mem-chip",
          onclick: () => { m.q = ex; if (memQueryInput.el) memQueryInput.el.value = ex; runRecall(); },
        }, ex)))));
    return;
  }

  if (m.loading && !m.res) {
    host.append(h("section", { class: "card" }, h("div", { class: "loading" }, h("span", { class: "spin" }), L("正在回忆原话片段…", "Recalling verbatim passages…"))));
    return;
  }

  if (m.error) {
    host.append(h("section", { class: "card" }, h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("检索出错：", "Recall failed: ") + m.error),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => runRecall() }, L("重试", "Try again")))));
    return;
  }

  const res = m.res;
  if (!res) return;
  const hits = Array.isArray(res.hits) ? res.hits : [];
  if (!hits.length) {
    const pending = st ? Math.max(0, (st.total_sessions || 0) - (st.indexed_sessions || 0)) : 0;
    host.append(h("section", { class: "card" }, h("div", { class: "empty" },
      h("span", { class: "ic" }, IC.memory()),
      h("span", { class: "h" }, L("没有找到匹配的记忆片段", "No matching memory passages")),
      pending > 0 ? h("span", {}, L(`还有 ${n(pending)} 个会话尚未完成索引`, `${n(pending)} sessions haven't been indexed yet`)) : null,
      pending > 0
        ? h("button", { type: "button", class: "btn sm", onclick: startMemoryBackfill }, L("立即索引", "Backfill now"))
        : (m.agent || m.project.trim()
            ? h("button", { type: "button", class: "btn ghost sm", onclick: () => { m.agent = ""; m.project = ""; if (memProjectInput.el) memProjectInput.el.value = ""; paint(); runRecall(); } }, L("清除筛选", "Clear filters"))
            : null))));
    return;
  }

  const modeText = res.mode === "hybrid" || res.model_ready
    ? L("混合语义 + BM25", "Hybrid semantic + BM25")
    : L("关键词 BM25", "Keyword BM25");
  const elapsed = res.elapsed_ms ?? res.took_ms;
  const metaParts = [
    L(`找到 ${n(hits.length)} 段原话记忆`, `${n(hits.length)} verbatim passage${hits.length === 1 ? "" : "s"}`),
    modeText,
    elapsed != null ? `${elapsed} ms` : null,
  ].filter(Boolean);

  host.append(
    h("div", { class: "mem-meta-bar" }, h("span", {}, metaParts.join(" · ")), m.loading ? h("span", { class: "spin" }) : null),
    ...hits.map((hit, idx) => memoryHitCard(hit, idx)));
}

function memoryPage() {
  const m = S.mem;
  const agentTabs = [["", L("全部工具", "All tools")], ["claude", "Claude Code"], ["codex", "Codex"], ["agy", "Antigravity"]];
  const qEl = memQueryInput();
  const pEl = memProjectInput();
  const datalist = h("datalist", { id: "mem-projects-list" }, m.projects.map((p) => h("option", { value: p })));
  const ctxCheck = h("input", {
    type: "checkbox",
    checked: m.neighbors > 0,
    onchange: (e) => { m.neighbors = e.target.checked ? 1 : 0; if (m.q.trim()) runRecall(); },
  });

  const searchCard = h("section", { class: "card mem-bar" },
    h("div", { class: "mem-search-row" },
      qEl,
      h("button", { type: "button", class: "btn", onclick: () => { m.q = qEl.value; runRecall(); } }, L("回忆", "Recall"))),
    h("div", { class: "mem-filter-row" },
      h("div", { class: "seg small segs", "data-seg": "mem-agent", role: "group", "aria-label": L("工具筛选", "Filter by tool") },
        agentTabs.map(([id, label]) => h("button", {
          type: "button",
          class: m.agent === id ? "on" : "",
          onclick: () => { m.agent = id; paint(); if (m.q.trim()) runRecall(); },
        }, label))),
      h("span", { class: "sp" }),
      pEl,
      datalist,
      h("label", { class: "check" }, ctxCheck, h("span", {}, L("上下文 (±1)", "Context (±1)")))));

  const statusHost = h("div", { id: "mem-status-host", style: "display:contents" }, ...memoryStatusCards());
  const resultsHost = h("div", { id: "mem-results", class: "mem-results" });
  paintMemoryResults(resultsHost);

  return [requestsBanner(), searchCard, statusHost, resultsHost];
}

// ----------------------------------------------------------------- router
function go(page, patch) {
  Object.assign(S, patch || {});
  S.page = PAGES.has(page) ? page : "home";
  history.replaceState(null, "", "#" + S.page);
  S.open = "";
  paint();
  if (S.page === "sessions") loadRows();
  if (S.page === "memory") { loadMemoryStatus(); if (S.mem.q.trim()) runRecall(); }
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
  const view = S.page === "sessions" ? sessions() : S.page === "memory" ? memoryPage() : S.page === "settings" ? settings() : S.page === "usage" ? usagePage() : home();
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
/** Slide each segmented control's selection pill from where it was on the last paint. */
function placeSegs(root) {
  for (const seg of root.querySelectorAll(".seg[data-seg]")) {
    const on = seg.querySelector("button.on");
    const ind = seg.querySelector(".seg-ind") || seg.appendChild(h("span", { class: "seg-ind", "aria-hidden": "true" }));
    if (!on) { ind.hidden = true; continue; }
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
    } else requestAnimationFrame(() => ind.classList.remove("still"));
    S.segPos[id] = next;
  }
}
async function loadSettings() {
  try {
    [S.settings, S.devices] = await Promise.all([api("/api/settings"), api("/api/devices")]);
  } catch (e) { toast(e.message, "err"); }
  if (S.page === "settings") paint();
}
/** `auto`: a timer's, which mustn't clear a form being filled in. */
async function refresh(auto) {
  try {
    [S.ov, S.requests, S.devices, S.settings, S.update, S.mem.status] = await Promise.all([api("/api/overview"), api("/api/requests"), api("/api/devices"),
      S.page === "settings" ? api("/api/settings").catch((e) => { if (!S.settings) toast(e.message, "err"); return S.settings; }) : S.settings,
      api("/api/update").catch(() => S.update),
      api("/api/memory/status").catch(() => S.mem.status)]);
  } catch (e) {
    if (S.restarting) return waitForRestart();
    paintChrome();
    $("run-dot").className = "dot red";
    $("run-text").textContent = L("未连接", "Not connected");
    $("page-tools").replaceChildren();
    $("main").replaceChildren(h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.plug()),
      h("span", { class: "h selectable" }, L("连不上 hibernut（请确认在运行）：", "Can't reach hibernut (is it running?): ") + e.message)));
    return;
  }
  if (S.ov.lang) S.lang = S.ov.lang;
  // While the first scan runs, keep the numbers moving.
  if (S.ov.scanning && S.ov.scanning.running && !S.scanTimer) {
    S.scanTimer = setTimeout(() => { S.scanTimer = null; refresh(true); }, 1500);
  } else if (S.mem.status && S.mem.status.backfill_running && !S.scanTimer) {
    S.scanTimer = setTimeout(() => { S.scanTimer = null; refresh(true); }, 2500);
  }
  if (S.page === "sessions") { await loadRows(); return; }
  if (S.page === "memory") {
    paintChrome();
    paintRun();
    if (!S.mem.projects.length) loadMemoryStatus(true);
    else if (auto && $("mem-status-host")) $("mem-status-host").replaceChildren(...memoryStatusCards());
    else paint();
    return;
  }
  if (S.page === "usage") { paintChrome(); paintRun(); await loadUsage(); return; }
  if (auto && S.page === "settings" && S.addDest) { paintChrome(); paintRun(); return; }
  paint();
}

$("tabs").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) go(b.dataset.page); });
$("backup-now").addEventListener("click", () => runJob("/api/backup", {}, (j) => {
  if (j.error) return toast(L("备份出错：", "Backup failed: ") + j.error, "err");
  const b = j.result.backup;
  toast(b.snapshots ? L(`已备份 ${b.snapshots} 个有变化的会话，新增 ${bytes(b.new_bytes)}`, `Backed up ${b.snapshots} changed sessions (${bytes(b.new_bytes)} new)`) : L("都已经是最新的", "Everything is up to date"));
}));
window.addEventListener("hashchange", () => { const p = hashPage(); if (p !== S.page) go(p); });
$("drawer-close").addEventListener("click", closeDrawer);
// The sessions filter bar sticks under the toolbar; draw its hairline only once it is stuck.
$("pane").addEventListener("scroll", () => {
  const f = $("main").querySelector(".filters");
  if (f) { f.classList.toggle("stuck", $("pane").scrollTop > 12); $("main").style.setProperty("--filters-h", f.offsetHeight + "px"); }
}, { passive: true });
$("drawer").addEventListener("click", (e) => { if (e.target.id === "drawer") closeDrawer(); });

// ------------------------------------------------------- desktop behaviour
const ROOT = document.documentElement;
// Drag the window by its toolbar / sidebar top; double-click zooms (macOS overlay title bar only).
if (window.ipc && ROOT.classList.contains("mac")) {
  document.addEventListener("mousedown", (e) => {
    if (e.button !== 0) return;
    const t = e.target;
    if (!t.closest || !t.closest("[data-drag]") || t.closest("button,input,select,textarea,a,[data-no-drag]")) return;
    if (e.detail === 2) { window.ipc.postMessage("zoom"); return; }
    window.ipc.postMessage("drag");
  });
}
// Focus rings for keyboard users only.
document.addEventListener("keydown", (e) => {
  if (!e.metaKey && !e.ctrlKey && !e.altKey && /^(Tab|Arrow\w+|Home|End|PageUp|PageDown)$/.test(e.key)) ROOT.dataset.kbd = "";
}, true);
document.addEventListener("pointerdown", () => { delete ROOT.dataset.kbd; }, true);
// Pause ambient animation while the window is in the background.
const setActive = () => { if (document.hasFocus()) ROOT.dataset.active = ""; else delete ROOT.dataset.active; };
window.addEventListener("focus", setActive);
window.addEventListener("blur", setActive);
setActive();
// Dropping a file must not navigate the webview away.
document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener("drop", (e) => e.preventDefault());
// Keys: the confirm dialog behaves like window.confirm (Enter confirms, Escape cancels); Escape closes the transcript.
document.addEventListener("keydown", (e) => {
  if (S.dlg) {
    if (e.key === "Escape") { e.preventDefault(); S.dlg.cancel(); }
    else if (e.key === "Enter") {
      e.preventDefault();
      const a = document.activeElement;
      if (a && a.tagName === "BUTTON" && S.dlg.el.contains(a)) a.click(); else S.dlg.ok();
    } else if (e.key === "Tab") {
      const bs = [...S.dlg.el.querySelectorAll("button")];
      const i = bs.indexOf(document.activeElement);
      e.preventDefault();
      bs[(i + (e.shiftKey ? bs.length - 1 : 1)) % bs.length].focus();
    }
    return;
  }
  if (e.key === "Escape") closeDrawer();
});
// One shared tooltip for [data-tip], shown after a short hover.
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
    const el = h("div", { class: "tip", role: "tooltip" }, t.dataset.tip);
    document.body.append(el);
    const r = t.getBoundingClientRect();
    const w = el.offsetWidth, ht = el.offsetHeight;
    // In a list row, open above and from the target's left edge, so the next row's title stays readable.
    const inRow = !!t.closest(".row");
    let x = inRow ? r.left - 4 : r.left + r.width / 2 - w / 2;
    let y = inRow ? r.top - ht - 6 : r.bottom + 6;
    x = Math.max(8, Math.min(x, innerWidth - w - 8));
    if (inRow && y < 8) y = r.bottom + 6;
    if (!inRow && y + ht > innerHeight - 8) y = r.top - ht - 6;
    el.style.left = x + "px";
    el.style.top = y + "px";
    tip.el = el;
  }, 500);
});
document.addEventListener("mousedown", hideTip, true);
document.addEventListener("scroll", hideTip, true);

(async () => {
  paint();
  await refresh();
  const j = await api("/api/job").catch(() => null);
  if (j && j.running) pollJob();
  setInterval(() => { if (!(S.job && S.job.running) && document.visibilityState === "visible") refresh(true); }, 60000);
})();
