// hibernut local UI. Plain JS, no build step. All text from sessions goes
// through textContent (never innerHTML): titles and messages are untrusted.
"use strict";

const AG = {
  claude: { name: "Claude Code", mark: "C" },
  codex: { name: "Codex", mark: ">" },
  agy: { name: "Antigravity", mark: "A" },
};
const S = {
  page: location.hash.slice(1) || "home",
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
  freeMode: "idle",
  settings: null,
  devices: [],
  requests: [],
  adv: false,
  addDest: "",
  keyShown: null,
  job: null,
  busyKey: "",
  pathAsk: null,
};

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
  if (!r.ok) {
    const msg = (j && j.error) || t || r.statusText;
    throw new Error(msg);
  }
  return j;
}
function bytes(n) {
  if (!n) return "0 B";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  let v = n;
  while (v >= 1000 && i < u.length - 1) { v /= 1000; i++; }
  return (i === 0 ? v : v.toFixed(v >= 100 ? 0 : 1)) + " " + u[i];
}
function ago(ms) {
  if (!ms) return "从未";
  const d = (Date.now() - ms) / 1000;
  if (d < 60) return "刚刚";
  if (d < 3600) return Math.floor(d / 60) + " 分钟前";
  if (d < 86400) return Math.floor(d / 3600) + " 小时前";
  if (d < 172800) return "昨天";
  return Math.floor(d / 86400) + " 天前";
}
function when(ms) {
  const d = new Date(ms);
  const p = (x) => String(x).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}
function toast(msg) {
  const t = $("toast");
  t.textContent = msg;
  t.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => (t.hidden = true), 4000);
}
function projName(p) {
  if (!p) return "";
  const parts = p.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || p;
}
const STATE = { local: "在本机", archived: "已归档", gone: "只在备份里", remote: "在另一台" };

// -------------------------------------------------------------- job runner
async function runJob(path, body, onDone) {
  try {
    await api(path, { body: body || {} });
  } catch (e) {
    toast(e.message);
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
function paintTabs() {
  for (const b of $("tabs").querySelectorAll("button")) b.classList.toggle("on", b.dataset.page === S.page);
}
function paintRun() {
  const j = S.job;
  const o = S.ov;
  const dot = $("run-dot");
  const txt = $("run-text");
  if (j && j.running) {
    dot.className = "dot orange";
    const names = { backup: "正在备份", archive: "正在归档", restore: "正在放回", sync: "正在同步", prune: "正在清理", verify: "正在校验", request: "正在执行", scan: "正在扫描", upload: "正在上传", download: "正在下载" };
    const label = names[j.stage] || names[j.kind] || "正在处理";
    txt.textContent = j.total > 0 ? `${label} ${j.done} / ${j.total}` : label + "…";
  } else if (o && o.scanning && o.scanning.running) {
    dot.className = "dot orange";
    txt.textContent = o.scanning.total > 0 ? `正在读取会话 ${o.scanning.done} / ${o.scanning.total}` : "正在读取会话…";
  } else if (o && o.paused) {
    dot.className = "dot gray";
    txt.textContent = "已暂停";
  } else if (o) {
    dot.className = o.last_backup ? "dot" : "dot gray";
    txt.textContent = o.last_backup ? "已备份 · " + ago(o.last_backup) : "还没有备份";
  }
}

// --------------------------------------------------------------- overview
function home() {
  const o = S.ov;
  if (!o) return [h("p", { class: "lead" }, "加载中…")];
  const days = o.archive_days;
  const out = [];
  out.push(requestsBanner());
  const scanning = o.scanning && o.scanning.running;
  const lead = scanning && o.sessions === 0
    ? "正在读取这台电脑上的会话，第一次会久一点，读到的会陆续出现在这里。"
    : o.sessions === 0
    ? "还没有找到会话。装了 Claude Code、Codex 或 Antigravity 并用过之后，会话会出现在这里。"
    : o.last_backup
      ? `${o.sessions} 个会话都有备份。超过 ${days} 天没打开的可以`
      : `找到 ${o.sessions} 个会话。点右上角的按钮先备份一次；超过 ${days} 天没打开的可以`;
  out.push(h("p", { class: "lead" }, lead, o.sessions ? h("strong", {}, "归档") : null, o.sessions ? "，释放本机空间，需要时一键放回。" : null));

  const freed = S.freeMode === "done" && S.done;
  out.push(
    h("section", { class: "card tiles" },
      tile(String(o.sessions), "会话", o.devices > 1 ? `${o.devices} 台电脑` : "这台电脑"),
      tile(bytes(o.raw_bytes), "原会话", o.local_bytes < o.raw_bytes ? `本机现占 ${bytes(o.local_bytes)}` : "都还在本机"),
      tile(o.stored_bytes ? bytes(o.stored_bytes) : "—", "备份", o.ratio ? `压缩 ${o.ratio.toFixed(1)}×` : "还没有备份"),
      freed ? tile("已释放", "可释放", bytes(S.done.freed), true) : tile(bytes(o.archivable_bytes), "可释放", `${o.archivable} 个超过 ${days} 天没打开`)
    )
  );
  out.push(freeCard(o));

  out.push(h("span", { class: "label" }, "各工具"));
  const agents = o.agents.length ? o.agents : [];
  out.push(
    h("section", { class: "card" },
      agents.length
        ? agents.map((a) =>
            h("div", { class: "row click", onclick: () => go("sessions", { agent: a.agent, seg: a.archivable ? "can" : "all" }) },
              h("span", { class: "mark " + a.agent }, AG[a.agent].mark),
              h("span", { class: "grow" },
                h("span", { class: "t" }, a.name),
                h("span", { class: "sub" }, h("span", { class: "dot" }), `${a.sessions} 个会话 · ${bytes(a.raw)}` + (a.archived ? ` · 已归档 ${a.archived} 个` : ""))),
              h("span", { class: "right" }, a.archivable_bytes ? `可释放 ${bytes(a.archivable_bytes)} ›` : "查看 ›")))
        : h("div", { class: "empty" }, "没有找到 Claude Code、Codex 或 Antigravity 的会话目录")
    )
  );

  out.push(h("span", { class: "label" }, "备份在哪"));
  const places = [
    h("div", { class: "row" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, "本机"),
        h("span", { class: "sub" }, h("span", { class: o.stored_bytes ? "dot" : "dot gray" }), o.stored_bytes ? `${bytes(o.stored_bytes)} · 加密压缩` : "还没有备份")),
      h("a", { class: "right", onclick: () => go("settings") }, "管理 ›")),
  ];
  for (const d of o.destinations) {
    places.push(
      h("div", { class: "row" },
        h("span", { class: "grow" },
          h("span", { class: "t" }, d.name),
          h("span", { class: "sub" }, h("span", { class: d.error ? "dot red" : d.last_sync ? "dot" : "dot gray" }),
            d.error ? "出错：" + d.error.slice(0, 80) : d.last_sync ? `${d.kind} · ${ago(d.last_sync)}同步 · 加密存储` : `${d.kind} · 还没同步`)),
        h("a", { class: "right", onclick: () => go("settings") }, "管理 ›")));
  }
  if (!o.destinations.length) {
    places.push(
      h("div", { class: "row" },
        h("span", { class: "grow" }, h("span", { class: "t" }, "再备份一份"), h("span", { class: "sub" }, h("span", { class: "dot orange" }), "现在只在这台电脑上。加一个移动硬盘、NAS 或网盘更安全")),
        h("button", { class: "btn sm", onclick: () => go("settings", { addDest: "folder" }) }, "添加")));
  }
  places.push(
    o.recovery_key_saved
      ? h("div", { class: "row" }, h("span", { class: "grow" }, h("span", { class: "t" }, "恢复密钥"), h("span", { class: "sub" }, h("span", { class: "dot" }), "已保存")), h("a", { class: "right", onclick: () => go("settings") }, "管理 ›"))
      : h("div", { class: "row" },
          h("span", { class: "grow" }, h("span", { class: "t" }, "恢复密钥"), h("span", { class: "sub" }, h("span", { class: "dot orange" }), "还没保存。电脑丢了，备份就解不开")),
          h("button", { class: "btn sm", onclick: () => go("settings", { keyShown: "load" }) }, "保存")));
  out.push(h("section", { class: "card" }, places));
  return out;
}
function tile(v, l, s, good) {
  return h("div", { class: "tile" }, h("span", { class: "v" + (good ? " good" : "") }, v), h("span", { class: "l" }, l), h("span", { class: "s" }, s));
}
function freeCard(o) {
  const j = S.job;
  if (j && j.running && j.kind === "archive") {
    const pct = j.total ? Math.round((j.done / j.total) * 100) : 5;
    return h("section", { class: "card free", id: "free-card" },
      h("span", { class: "grow" }, h("span", { class: "t" }, "正在归档…"), h("span", { class: "sub", id: "free-sub" }, "先备份、逐个校验，确认无误才移走原文件"),
        h("div", { class: "bar" }, h("span", { id: "free-bar", style: `width:${pct}%` }))));
  }
  if (S.freeMode === "done" && S.done) {
    const d = S.done;
    return h("section", { class: "card free" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, `已释放 ${bytes(d.freed)}`),
        h("span", { class: "sub" }, `${d.archived.length} 个会话已归档，在「会话」里随时能放回` + (d.skipped_in_use.length ? `；${d.skipped_in_use.length} 个正在用，先跳过了` : ""))),
      h("button", { class: "btn ghost", onclick: () => go("sessions", { seg: "archived", agent: "" }) }, "查看"),
      h("button", { class: "btn ghost", onclick: () => { S.freeMode = "idle"; paint(); } }, "好"));
  }
  if (!o.archivable) {
    return h("section", { class: "card free" },
      h("span", { class: "grow" }, h("span", { class: "t" }, "暂时没有可释放的"), h("span", { class: "sub" }, `超过 ${o.archive_days} 天没打开的会话会出现在这里`)));
  }
  if (S.freeMode === "confirm") {
    return h("section", { class: "card free" },
      h("span", { class: "grow" }, h("span", { class: "t" }, `归档 ${o.archivable} 个会话，释放 ${bytes(o.archivable_bytes)}？`), h("span", { class: "sub" }, "先备份并逐个校验，确认无误才移走原文件。正在用的会自动跳过。随时能一键放回。")),
      h("button", { class: "btn", onclick: doFree }, "确认释放"),
      h("button", { class: "btn ghost", onclick: () => { S.freeMode = "idle"; paint(); } }, "取消"));
  }
  return h("section", { class: "card free" },
    h("span", { class: "grow" }, h("span", { class: "t" }, `本机可释放 ${bytes(o.archivable_bytes)}`), h("span", { class: "sub" }, `${o.archivable} 个会话超过 ${o.archive_days} 天没打开`)),
    h("button", { class: "btn ghost", onclick: () => go("sessions", { seg: "can", agent: "" }) }, "先看看是哪些"),
    h("button", { class: "btn", onclick: () => { S.freeMode = "confirm"; paint(); } }, `释放 ${bytes(o.archivable_bytes)}`));
}
function paintFreeProgress() {
  const j = S.job;
  const bar = $("free-bar");
  if (bar && j && j.total) bar.style.width = Math.round((j.done / j.total) * 100) + "%";
  else if (!bar && j && j.kind === "archive") paint();
}
function doFree() {
  S.freeMode = "running";
  runJob("/api/archive", { older_than_days: S.ov.archive_days }, (j) => {
    const err = jobError(j);
    if (err) {
      S.freeMode = "idle";
      toast(err.msg || "归档失败");
    } else {
      S.freeMode = "done";
      S.done = j.result;
    }
  });
  paint();
}
function requestsBanner() {
  const pending = (S.requests || []).filter((r) => r.status === "pending");
  if (!pending.length) return null;
  return pending.map((r) =>
    h("div", { class: "req" },
      h("span", {}, h("strong", {}, "AI 请求："), r.summary),
      h("button", { class: "btn sm", onclick: () => decide(r.id, "approve") }, "同意"),
      h("button", { class: "btn ghost sm", onclick: () => decide(r.id, "deny") }, "拒绝")));
}
async function decide(id, action) {
  if (action === "deny") {
    await api(`/api/requests/${id}/deny`, { body: {} });
    toast("已拒绝");
    refresh();
    return;
  }
  runJob(`/api/requests/${id}/approve`, {}, (j) => toast(j.error ? "失败：" + j.error : j.result.result || "已完成"));
}

// --------------------------------------------------------------- sessions
let rowsCache = { items: [], total: 0 };
function sessions() {
  const o = S.ov;
  const out = [requestsBanner()];
  const segs = [["all", "全部"], ["can", "可归档" + (o && o.archivable ? " " + o.archivable : "")], ["archived", "已归档"]];
  if (S.devices.length > 1) segs.push(["remote", "其他电脑"]);
  const search = h("input", { type: "search", placeholder: "搜索标题、项目、聊天内容", value: S.q, "aria-label": "搜索" });
  search.addEventListener("input", () => {
    clearTimeout(search.t);
    search.t = setTimeout(() => { S.q = search.value; S.open = ""; loadRows(); }, 250);
  });
  const agentSel = h("select", { "aria-label": "工具", onchange: (e) => { S.agent = e.target.value; S.open = ""; loadRows(); } },
    h("option", { value: "" }, "全部工具"),
    Object.entries(AG).map(([k, a]) => h("option", { value: k, selected: S.agent === k }, a.name)));
  const devSel = S.devices.length > 1
    ? h("select", { "aria-label": "电脑", onchange: (e) => { S.device = e.target.value; S.open = ""; loadRows(); } },
        h("option", { value: "" }, "全部电脑"),
        S.devices.map((d) => h("option", { value: d.id, selected: S.device === d.id }, d.me ? `这台 ${d.name}` : d.name)))
    : null;
  out.push(
    h("div", { class: "filters" },
      h("div", { class: "seg small", role: "group", "aria-label": "状态" },
        segs.map(([id, label]) => h("button", { type: "button", class: S.seg === id ? "on" : "", onclick: () => { S.seg = id; S.open = ""; loadRows(); } }, label))),
      h("span", { class: "sp" }), agentSel, devSel, search));
  const card = h("section", { class: "card", id: "rows" });
  out.push(card);
  setTimeout(() => paintRows(), 0);
  return out;
}
async function loadRows() {
  const p = new URLSearchParams();
  if (S.agent) p.set("agent", S.agent);
  if (S.device) p.set("device", S.device);
  if (S.q) p.set("q", S.q);
  p.set("limit", S.limit);
  if (S.seg === "archived") p.set("state", "archived");
  if (S.seg === "remote") p.set("state", "remote");
  if (S.seg === "can") { p.set("state", "local"); p.set("idle_days", S.ov ? S.ov.archive_days : 7); }
  const prevOpen = S.mode === "done" && S.open ? rowsCache.items.find((r) => r.key === S.open) : null;
  try {
    rowsCache = await api("/api/sessions?" + p);
  } catch (e) {
    toast(e.message);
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
  if (S.seg === "can" && S.ov) rowsCache.items = rowsCache.items.filter((r) => r.here);
  if (S.page === "sessions") paint();
}
function paintRows() {
  const card = $("rows");
  if (!card) return;
  card.replaceChildren();
  const o = S.ov;
  if (S.seg === "can" && o && o.archivable && !S.agent && !S.q) {
    card.append(h("div", { class: "bulk" }, h("span", {}, `${o.archivable} 个会话超过 ${o.archive_days} 天没打开，归档后可释放 ${bytes(o.archivable_bytes)}`),
      h("button", { class: "btn sm", onclick: () => { S.freeMode = "confirm"; go("home"); } }, "全部归档")));
  }
  const items = rowsCache.items;
  if (!items.length) {
    card.append(h("div", { class: "empty" }, S.q || S.agent || S.seg !== "all" ? ["没有匹配的会话 · ", h("a", { style: "color:var(--ink);text-decoration:underline", onclick: () => { S.q = ""; S.agent = ""; S.seg = "all"; S.device = ""; paint(); loadRows(); } }, "清除筛选")] : "还没有会话"));
    return;
  }
  for (const r of items) card.append(...sessionRow(r));
  if (rowsCache.total > items.length) {
    card.append(h("div", { class: "more" }, `显示 ${items.length} 个 · 共 ${rowsCache.total} 个 · `, h("a", { onclick: () => { S.limit += 100; loadRows(); } }, "显示更多")));
  }
}
function sessionRow(r) {
  const open = S.open === r.key;
  const a = AG[r.agent];
  const st = r.state;
  const size = st === "local" ? bytes(r.size) : bytes(r.size);
  const row = h("div", { class: "row click" + (open ? " open" : ""), onclick: () => toggleRow(r) },
    h("span", { class: "mark sm " + r.agent, title: a.name }, a.mark),
    h("span", { class: "grow" },
      h("span", { class: "t" }, r.meta.title || "(无标题)"),
      h("span", { class: "sub" }, [projName(r.meta.project) || "无项目", r.here ? null : r.device_label, ago(r.mtime)].filter(Boolean).join(" · "))),
    h("span", { class: "right" }, size),
    h("span", { class: "status st-" + st }, STATE[st] || st));
  const out = [row];
  if (r.snippet && !open) out.push(h("div", { class: "detail", style: "padding-top:0;padding-bottom:10px;background:transparent" }, h("span", { class: "snip" }, "…" + r.snippet + "…")));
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
  try {
    S.detail = await api("/api/session/" + encodeURIComponent(r.key));
    if (S.open === r.key) paintRows();
  } catch (e) { toast(e.message); }
}
function detail(r) {
  const d = S.detail && S.detail.key === r.key ? S.detail : null;
  const a = AG[r.agent];
  const st = r.state;
  const box = h("div", { class: "detail" });
  const metaBits = [a.name, r.meta.model, r.account_label, r.meta.turns ? `${r.meta.turns} 轮` : null,
    st === "archived" ? "原文件已移走，备份还在" : st === "remote" ? "原文件在 " + r.device_label : st === "gone" ? "原文件已被删除，备份还在" : "原文件在本机"].filter(Boolean);
  box.append(h("span", { class: "meta" }, metaBits.join(" · ")));
  if (r.meta.project) box.append(h("span", { class: "meta mono" }, r.meta.project));
  if (r.meta.first_user || r.meta.last_reply) {
    box.append(h("div", { class: "quote" },
      r.meta.first_user ? h("span", {}, h("span", { class: "who" }, "你"), r.meta.first_user) : null,
      r.meta.last_reply ? h("span", {}, h("span", { class: "who" }, "AI"), r.meta.last_reply) : null));
  }
  const busy = S.job && S.job.running;
  if (S.mode === "done" && S.done) {
    box.append(h("div", { class: "okline" }, h("span", { class: "dot" }), S.done.title,
      S.done.cmd ? [h("code", { class: "cmd" }, S.done.cmd), h("a", { class: "muted", onclick: (e) => { e.stopPropagation(); copy(S.done.cmd); } }, "复制")] : null));
    return box;
  }
  if (S.mode === "confirm") {
    const text = st === "local" ? `原文件移走，释放 ${bytes(r.size)}，随时能放回。` : st === "remote" ? `复制一份到这台的 ${a.name}，${r.device_label}上的那份不动。` : `放回 ${a.name} 的会话列表，本机重新占用 ${bytes(r.size)}。`;
    box.append(h("span", { style: "font-size:14px" }, text));
    if (S.pathAsk) {
      const inp = h("input", { value: S.pathAsk.suggest || "", style: "height:34px;padding:0 10px;border-radius:10px;border:1px solid #D1D1D6;width:100%", placeholder: "/Users/me/work/project" });
      box.append(h("span", { class: "warn" }, `原项目目录已不在（${S.pathAsk.old}）。这个会话要关联到哪个目录？只用来认项目，不往里写文件。`), inp);
      S.pathAsk.input = inp;
    }
    box.append(h("div", { class: "actions" },
      h("button", { class: "btn", disabled: busy, onclick: (e) => { e.stopPropagation(); doPrimary(r); } }, st === "local" ? "归档" : st === "remote" ? "取过来" : "放回"),
      h("button", { class: "btn ghost", onclick: (e) => { e.stopPropagation(); S.mode = "idle"; S.pathAsk = null; paintRows(); } }, "取消")));
    return box;
  }
  if (S.mode === "versions" && d) {
    const vs = d.versions;
    if (!S.ver && vs.length) S.ver = vs[Math.min(1, vs.length - 1)].id;
    box.append(h("div", { class: "vers" }, vs.slice(0, 12).map((v) =>
      h("button", { type: "button", class: S.ver === v.id ? "on" : "", onclick: (e) => { e.stopPropagation(); S.ver = v.id; paintRows(); } },
        `${when(v.created)} · ${v.turns || "?"} 轮` + (v.pinned ? " · 📌" : "")))));
    const asNew = r.agent !== "agy";
    box.append(h("span", { class: "muted", style: "font-size:14px" }, asNew ? "会另存成一个新会话，现在这份不动。" : "Antigravity 不支持另存，会覆盖现在这份（覆盖前先自动备份）。"));
    box.append(h("div", { class: "actions" },
      h("button", { class: "btn", disabled: busy || !S.ver, onclick: (e) => { e.stopPropagation(); doVersion(r, asNew); } }, asNew ? "另存这个版本" : "恢复这个版本"),
      h("button", { class: "btn ghost", onclick: (e) => { e.stopPropagation(); S.mode = "idle"; paintRows(); } }, "取消")));
    return box;
  }
  const primary = st === "local" ? `归档，释放 ${bytes(r.size)}` : st === "remote" ? "在这台电脑继续" : "放回本机";
  const canPrimary = !(st === "local" && !r.here);
  box.append(h("div", { class: "actions" },
    canPrimary ? h("button", { class: "btn", disabled: busy, onclick: (e) => { e.stopPropagation(); S.mode = "confirm"; paintRows(); } }, primary) : null,
    d && d.versions.length > 1 ? h("button", { class: "btn ghost", onclick: (e) => { e.stopPropagation(); S.mode = "versions"; S.ver = ""; paintRows(); } }, `历史版本 ${d.versions.length}`) : null,
    h("button", { class: "btn ghost", onclick: (e) => { e.stopPropagation(); openTranscript(r); } }, "看完整对话"),
    h("a", { class: "btn ghost", style: "display:inline-flex;align-items:center", href: "/api/session/" + encodeURIComponent(r.key) + "/export", onclick: (e) => e.stopPropagation() }, "导出 Markdown"),
    st === "local" && d && d.resume ? h("a", { class: "muted small", onclick: (e) => { e.stopPropagation(); copy(d.resume); } }, "复制继续命令") : null));
  return box;
}
function doPrimary(r) {
  const st = r.state;
  const a = AG[r.agent];
  if (st === "local") {
    runJob("/api/archive", { keys: [r.key] }, (j) => {
      const err = jobError(j);
      if (err) { toast(err.msg); S.mode = "idle"; return; }
      const res = j.result;
      if (res.skipped_in_use && res.skipped_in_use.length) { toast("这个会话正在使用中，先不归档"); S.mode = "idle"; return; }
      if (res.skipped_other && res.skipped_other.length) { toast(res.skipped_other[0][1]); S.mode = "idle"; return; }
      S.mode = "done";
      S.done = { title: `已归档，释放了 ${bytes(res.freed)}` };
    });
  } else {
    const body = { key: r.key };
    if (S.pathAsk && S.pathAsk.input) body.project_dir = S.pathAsk.input.value.trim();
    runJob("/api/restore", body, (j) => {
      const err = jobError(j);
      if (err && err.pathGone) {
        S.mode = "confirm";
        S.pathAsk = { old: err.pathGone, suggest: "" };
        return;
      }
      if (err) { toast(err.msg); S.mode = "idle"; return; }
      S.mode = "done";
      S.pathAsk = null;
      const cmd = j.result.resume;
      S.done = { title: cmd ? "已放好，接着聊：" : `已放好。打开 ${a.name}，在会话列表里接着聊`, cmd };
    });
  }
  paintRows();
}
function doVersion(r, asNew) {
  runJob("/api/restore", { key: r.key, version: S.ver, as_new: asNew, force: !asNew }, (j) => {
    const err = jobError(j);
    if (err) { toast(err.pathGone ? "原项目目录已不在，请在终端用 hibernut restore --map 指定" : err.msg); S.mode = "idle"; return; }
    S.mode = "done";
    S.done = { title: asNew ? "已另存为新会话，原会话没动" : "已恢复这个版本", cmd: j.result.resume };
  });
  paintRows();
}
function copy(text) {
  navigator.clipboard.writeText(text).then(() => toast("已复制"), () => toast(text));
}
async function openTranscript(r) {
  $("drawer").hidden = false;
  $("drawer-title").textContent = r.meta.title;
  const load = async () => {
    const body = $("drawer-body");
    body.replaceChildren(h("p", { class: "muted" }, "加载中…"));
    try {
      const t = await api(`/api/session/${encodeURIComponent(r.key)}/transcript?tools=${$("drawer-tools").checked}`);
      body.replaceChildren(...t.turns.map((x) => h("div", { class: "turn " + x.role }, h("div", { class: "who" }, x.role === "user" ? "你" : x.role === "assistant" ? "AI" : "工具"), x.text)));
      if (!t.turns.length) body.append(h("p", { class: "muted" }, "没有对话内容"));
    } catch (e) {
      body.replaceChildren(h("p", { class: "warn" }, e.message));
    }
  };
  $("drawer-tools").onchange = load;
  load();
}

// --------------------------------------------------------------- settings
function settings() {
  const c = S.settings;
  if (!c) return [h("p", { class: "lead" }, "加载中…")];
  const out = [requestsBanner()];
  const group = (label, rows) => [h("span", { class: "label" }, label), h("section", { class: "card" }, rows)];
  const row = (title, sub, right) => h("div", { class: "row" }, h("span", { class: "grow" }, h("span", { class: "t" }, title), sub ? h("span", { class: "sub" }, sub) : null), right);
  const toggle = (key, on) => h("button", { type: "button", role: "switch", "aria-checked": String(on), class: "switch" + (on ? " on" : ""), onclick: () => setKey(key, on ? "off" : "on") }, h("span"));
  const select = (key, value, options) => h("select", { class: "", style: "height:34px;padding:0 10px;border-radius:10px;border:0;background:#F2F2F4;font-size:14px", onchange: (e) => setKey(key, e.target.value) },
    options.map(([v, l]) => h("option", { value: v, selected: v === value }, l)));

  // Where backups are
  const dests = [row("本机", (S.ov ? bytes(S.ov.stored_bytes) + " · " : "") + (c.paths.data + "/store"), h("span", { class: "value good" }, "最新"))];
  for (const d of c.destinations) {
    const st = (S.ov && S.ov.destinations.find((x) => x.name === d.name)) || {};
    const where = d.type === "folder" ? d.path : d.type === "webdav" ? d.endpoint : d.type === "s3" ? `${d.endpoint} / ${d.bucket}` : "Google Drive";
    dests.push(row(d.name, `${where} · ${st.error ? "出错：" + st.error.slice(0, 60) : st.last_sync ? ago(st.last_sync) + "同步" : "还没同步"}`,
      h("span", { class: "actions" },
        h("button", { class: "btn ghost sm", onclick: () => runJob("/api/sync", {}, (j) => toast(j.error ? j.error : "已同步")) }, "同步"),
        h("button", { class: "btn ghost sm", onclick: () => removeDest(d.name) }, "移除"))));
  }
  dests.push(row("添加备份位置", "移动硬盘、NAS、WebDAV 网盘、对象存储（S3 / R2 / OSS / COS）", S.addDest ? null : h("button", { class: "btn ghost sm", onclick: () => { S.addDest = "folder"; paint(); } }, "添加")));
  if (S.addDest) dests.push(destForm());
  out.push(...group("备份在哪", dests));

  // Devices
  out.push(...group("电脑", S.devices.map((d) => row(d.me ? `这台 ${d.name}` : d.name, `${d.os} · ${d.sessions} 个会话` + (d.me ? " · 当前这台" : " · 只同步会话，登录信息各自保管"), h("span", { class: "value" + (d.me ? " good" : "") }, d.me ? "最新" : ago(d.updated))))));

  // AI
  out.push(...group("让 AI 帮你查会话", [
    row("允许 AI 搜索和阅读会话", "AI 只能读；放回、归档要你在这里点同意", toggle("ai", c.ai.enabled)),
    row("接入 AI 工具", "在 Claude Code、Codex 里注册 hibernut 的 MCP 服务", h("span", { class: "actions" },
      h("button", { class: "btn ghost sm", onclick: () => mcpInstall(["claude"]) }, "Claude Code"),
      h("button", { class: "btn ghost sm", onclick: () => mcpInstall(["codex"]) }, "Codex"))),
    row("发给 AI 前遮掉密钥", "API key、token、密码换成 ***", toggle("ai-mask", c.ai.mask_secrets)),
  ]));

  // General
  const keyRow = S.keyShown && S.keyShown !== "load"
    ? h("div", { class: "row", style: "flex-direction:column;align-items:stretch;gap:10px" },
        h("span", { class: "t" }, "恢复密钥"),
        h("span", { class: "sub", style: "white-space:normal" }, "换电脑或重装时，用它解开所有备份。存到密码管理器里，不要发给别人。"),
        h("div", { class: "keybox mono" }, S.keyShown),
        h("div", { class: "actions" },
          h("button", { class: "btn", onclick: () => copy(S.keyShown.replace(/\s+/g, "")) }, "复制"),
          h("button", { class: "btn ghost", onclick: async () => { await api("/api/key/saved", { body: {} }); S.keyShown = null; await refresh(); toast("好的，已标记为已保存"); } }, "我已保存好"),
          h("button", { class: "btn ghost", onclick: () => { S.keyShown = null; paint(); } }, "收起")))
    : row("恢复密钥", c.recovery_key_saved ? "换电脑或重装时用它解开备份" : "还没保存。电脑丢了，备份就解不开",
        h("button", { class: c.recovery_key_saved ? "btn ghost sm" : "btn sm", onclick: showKey }, c.recovery_key_saved ? "查看" : "保存"));
  out.push(...group("通用", [
    row("自动备份", `每 ${c.backup_interval_min} 分钟检查一次，有变化就备份（需要后台运行）`, toggle("auto-backup", c.auto_backup)),
    row("自动归档", "多久没打开的会话自动归档", select("auto-archive", c.auto_archive_days ? c.auto_archive_days + "d" : "off", [["off", "只手动"], ["7d", "7 天"], ["14d", "14 天"], ["30d", "30 天"], ["90d", "90 天"]])),
    keyRow,
    row("暂停", "暂停所有自动备份和同步", toggle("paused", c.paused)),
    row("会话目录", c.roots.map((x) => `${x.label}: ${x.path}${x.exists ? "" : "（不存在）"}`).join("  ·  "), null),
  ]));
  if (S.keyShown === "load") showKey();

  if (S.adv) {
    const level = c.compression_level <= 3 ? "fast" : c.compression_level >= 15 ? "max" : "balanced";
    out.push(...group("高级", [
      row("历史版本", `近 ${c.retention.daily} 天每天 1 份，近 ${c.retention.weekly} 周每周 1 份，近 ${c.retention.monthly} 个月每月 1 份`, select("retention", `${c.retention.daily},${c.retention.weekly},${c.retention.monthly}`, [["7,4,12", "保留 1 年"], ["7,4,3", "保留 3 个月"], ["14,8,24", "保留 2 年"]])),
      row("压缩强度", "越强越省空间，备份稍慢", select("compression", level, [["fast", "快"], ["balanced", "均衡"], ["max", "最强"]])),
      row("外部修改前自动保护", "会话文件被其他工具改写或截短时，上一份自动保留", h("span", { class: "value good" }, "开")),
      row("Claude Code", "备份 Claude Code 的会话", toggle("agent.claude", c.agents.claude)),
      row("Codex", "备份 Codex 的会话", toggle("agent.codex", c.agents.codex)),
      row("Antigravity", "备份 Antigravity 命令行和应用的会话", toggle("agent.agy", c.agents.agy)),
      row("清理旧版本", "按上面的保留规则删掉多余的历史版本，回收空间", h("button", { class: "btn ghost sm", onclick: () => runJob("/api/prune", {}, (j) => toast(j.error || `回收了 ${bytes(j.result.bytes_freed)}`)) }, "清理")),
      row("完整校验", "逐块解密核对所有备份", h("button", { class: "btn ghost sm", onclick: () => runJob("/api/verify", {}, (j) => toast(j.error || (j.result.problems.length ? `发现 ${j.result.problems.length} 个问题` : `${j.result.snapshots} 个版本全部完好`))) }, "校验")),
      row("配置文件", c.paths.config, null),
    ]));
  }
  out.push(h("button", { type: "button", class: "adv", onclick: () => { S.adv = !S.adv; paint(); } }, S.adv ? "收起高级设置 ⌃" : "高级设置 ⌄"));
  return out;
}
async function showKey() {
  try {
    const k = await api("/api/key");
    S.keyShown = k.key;
    paint();
  } catch (e) { toast(e.message); }
}
async function setKey(key, value) {
  try {
    await api("/api/settings", { body: { key, value } });
    await refresh();
  } catch (e) { toast(e.message); }
}
async function removeDest(name) {
  if (!confirm(`不再备份到「${name}」？那里已有的备份文件不会被删除。`)) return;
  await api("/api/destinations/" + encodeURIComponent(name), { method: "DELETE" });
  refresh();
}
async function mcpInstall(targets) {
  try {
    const r = await api("/api/mcp/install", { body: { targets } });
    toast(r.lines.join("；"));
  } catch (e) { toast(e.message); }
}
function destForm() {
  const kinds = [["folder", "文件夹 / 移动硬盘 / NAS"], ["webdav", "WebDAV"], ["s3", "对象存储（S3 / R2 / OSS / COS）"]];
  const f = {};
  const input = (k, label, ph, type, full) => {
    f[k] = h("input", { type: type || "text", placeholder: ph || "", autocomplete: "off" });
    return h("label", { class: "field" + (full ? " full" : "") }, label, f[k]);
  };
  const fields = {
    folder: [input("path", "文件夹路径", "/Volumes/备份盘", "text", true)],
    webdav: [input("endpoint", "地址", "https://dav.example.com/remote.php/dav/files/me/", "text", true), input("username", "账号"), input("password", "密码", "", "password"), input("root", "子目录（可选）", "hibernut-store")],
    s3: [input("endpoint", "Endpoint", "https://<account>.r2.cloudflarestorage.com", "text", true), input("bucket", "Bucket"), input("region", "Region（可选）", "auto"), input("access_key_id", "Access Key ID"), input("secret_access_key", "Secret Access Key", "", "password"), input("root", "子目录（可选）", "hibernut-store")],
  }[S.addDest];
  const kindSel = h("select", { onchange: (e) => { S.addDest = e.target.value; paint(); } }, kinds.map(([v, l]) => h("option", { value: v, selected: v === S.addDest }, l)));
  const name = h("input", { placeholder: "可选" });
  const save = async (e) => {
    e.target.disabled = true;
    const body = { type: S.addDest, name: name.value.trim() || null };
    for (const [k, el] of Object.entries(f)) body[k] = el.value.trim();
    try {
      await api("/api/destinations", { body });
      S.addDest = "";
      toast("已添加，正在第一次同步…");
      runJob("/api/sync", {}, (j) => toast(j.error ? "同步出错：" + j.error : "同步完成"));
    } catch (err) {
      toast(err.message);
      e.target.disabled = false;
    }
  };
  return h("div", { class: "form" },
    h("label", { class: "field" }, "类型", kindSel),
    h("label", { class: "field" }, "名称", name),
    fields,
    h("span", { class: "full muted small" }, "上传前已经加密，存储服务看不到内容。Google Drive 请在终端添加：hibernut dest add gdrive"),
    h("div", { class: "full actions" }, h("button", { class: "btn", onclick: save }, "测试并添加"), h("button", { class: "btn ghost", onclick: () => { S.addDest = ""; paint(); } }, "取消")));
}

// ----------------------------------------------------------------- router
function go(page, patch) {
  Object.assign(S, patch || {});
  S.page = page;
  history.replaceState(null, "", "#" + page);
  S.open = "";
  paint();
  if (page === "sessions") loadRows();
  if (page === "settings") loadSettings();
}
function paint() {
  paintTabs();
  paintRun();
  const view = S.page === "sessions" ? sessions() : S.page === "settings" ? settings() : home();
  $("main").replaceChildren(...view.flat().filter(Boolean));
}
async function loadSettings() {
  try {
    [S.settings, S.devices] = await Promise.all([api("/api/settings"), api("/api/devices")]);
  } catch (e) { toast(e.message); }
  if (S.page === "settings") paint();
}
async function refresh() {
  try {
    [S.ov, S.requests, S.devices] = await Promise.all([api("/api/overview"), api("/api/requests"), api("/api/devices")]);
  } catch (e) {
    $("main").replaceChildren(h("p", { class: "lead" }, "连不上 hibernut：" + e.message));
    return;
  }
  if (S.page === "settings") S.settings = await api("/api/settings").catch(() => S.settings);
  // While the first scan runs, keep the numbers moving.
  if (S.ov.scanning && S.ov.scanning.running && !S.scanTimer) {
    S.scanTimer = setTimeout(() => { S.scanTimer = null; refresh(); }, 1500);
  }
  if (S.page === "sessions") { await loadRows(); return; }
  paint();
}

$("tabs").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) go(b.dataset.page); });
$("backup-now").addEventListener("click", () => runJob("/api/backup", {}, (j) => {
  if (j.error) return toast("备份出错：" + j.error);
  const b = j.result.backup;
  toast(b.snapshots ? `备份了 ${b.snapshots} 个有变化的会话，新数据 ${bytes(b.new_bytes)}` : "都已经是最新的");
}));
window.addEventListener("hashchange", () => { const p = location.hash.slice(1) || "home"; if (p !== S.page) go(p); });
$("drawer-close").addEventListener("click", () => ($("drawer").hidden = true));
$("drawer").addEventListener("click", (e) => { if (e.target.id === "drawer") $("drawer").hidden = true; });
document.addEventListener("keydown", (e) => { if (e.key === "Escape") $("drawer").hidden = true; });

(async () => {
  paint();
  await refresh();
  if (S.page === "settings") loadSettings();
  const j = await api("/api/job").catch(() => null);
  if (j && j.running) pollJob();
  setInterval(() => { if (!(S.job && S.job.running) && document.visibilityState === "visible") refresh(); }, 60000);
})();
