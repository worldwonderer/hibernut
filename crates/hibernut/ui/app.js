// hibernut local UI. Plain JS, no build step. All text from sessions goes
// through textContent (never innerHTML): titles and messages are untrusted.
"use strict";

const S = {
  page: location.hash.slice(1) || "home",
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
  if (d < 3600) return L(`${Math.floor(d / 60)} 分钟前`, `${Math.floor(d / 60)} min ago`);
  if (d < 86400) return L(`${Math.floor(d / 3600)} 小时前`, `${Math.floor(d / 3600)} h ago`);
  if (d < 172800) return L("昨天", "yesterday");
  return L(`${Math.floor(d / 86400)} 天前`, `${Math.floor(d / 86400)} days ago`);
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
  toast.timer = setTimeout(() => (t.hidden = true), 4500);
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
function paintChrome() {
  document.documentElement.lang = S.lang === "zh" ? "zh-CN" : "en";
  const names = { home: L("概览", "Overview"), sessions: L("会话", "Sessions"), settings: L("设置", "Settings") };
  for (const b of $("tabs").querySelectorAll("button")) {
    b.classList.toggle("on", b.dataset.page === S.page);
    b.textContent = names[b.dataset.page];
  }
  $("tabs").setAttribute("aria-label", L("主导航", "Main"));
  const bn = $("backup-now");
  bn.hidden = !hasDest();
  bn.title = L("立即备份", "Back up now");
  bn.setAttribute("aria-label", bn.title);
  $("drawer-close").textContent = L("关闭", "Close");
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
      request: L("正在执行", "Working"), scan: L("正在读取", "Reading"), upload: L("正在上传", "Uploading"),
      download: L("正在下载", "Downloading"), delete: L("正在删除", "Deleting"),
    };
    const label = (["archive", "delete", "restore"].includes(j.kind) ? names[j.kind] : names[j.stage] || names[j.kind]) || L("正在处理", "Working");
    txt.textContent = j.total > 0 ? `${label} ${j.done} / ${j.total}` : label + "…";
  } else if (o && o.scanning && o.scanning.running) {
    dot.className = "dot orange";
    txt.textContent = o.scanning.total > 0 ? L(`正在读取会话 ${o.scanning.done} / ${o.scanning.total}`, `Reading sessions ${o.scanning.done} / ${o.scanning.total}`) : L("正在读取会话…", "Reading sessions…");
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
  if (!o) return [h("p", { class: "lead" }, L("加载中…", "Loading…"))];
  const out = [requestsBanner()];
  const scanning = o.scanning && o.scanning.running;
  const tools = o.agents.length;
  if (o.sessions === 0) out.push(h("p", { class: "lead" },
    scanning
      ? L("正在读取这台电脑上的会话，第一次会久一点，读到的会陆续出现在这里。", "Reading the sessions on this computer. The first time takes a little while; they'll show up here as they're found.")
      : o.sessions === 0
        ? L("还没有找到会话。装了 Claude Code、Codex 或 Antigravity 并用过之后，会话会出现在这里。", "No sessions yet. Once you've used Claude Code, Codex or Antigravity, they'll show up here.")
        : null));

  const backupTile = !o.destinations.length
    ? tile(L("未设置", "Off"), L("备份", "Backup"), L("加一个移动硬盘、NAS 或网盘", "Add a drive, NAS or cloud folder"), false, true)
    : tile(o.last_backup ? ago(o.last_backup) : "—", L("备份", "Backup"), L(`到 ${destName()}`, `to ${destName()}`), false, true);
  const hibernating = o.archived + o.moved;
  out.push(h("section", { class: "card tiles" },
    tile(n(o.here), L("会话在本机", "Sessions here"), hibernating ? L(`另有 ${hibernating} 个已收起或移走`, `+ ${hibernating} hibernating or moved`) : tools ? L(`来自 ${tools} 个工具`, `from ${tools} tool${tools === 1 ? "" : "s"}`) : ""),
    tile(bytes(o.local_bytes), L("占用空间", "Space used"),
      o.store_local_bytes ? L(`收起的另占 ${bytes(o.store_local_bytes)}`, `+ ${bytes(o.store_local_bytes)} hibernating`) : L(`磁盘还剩 ${bytes(o.free_bytes)}`, `${bytes(o.free_bytes)} free on disk`)),
    backupTile));

  if (o.sessions) out.push(oldCard(o));

  if (o.agents.length) {
    out.push(h("span", { class: "label" }, L("各工具", "By tool")));
    out.push(h("section", { class: "card" },
      o.agents.map((a) =>
        h("div", { class: "row click", onclick: () => go("sessions", { agent: a.agent, seg: a.archivable ? "old" : "all" }) },
          h("span", { class: "mark " + a.agent }, AG[a.agent].mark),
          h("span", { class: "grow" },
            h("span", { class: "t" }, a.name),
            h("span", { class: "sub" }, !a.here && a.archived ? L(`${a.archived} 个都已收起或移走`, `All ${a.archived} hibernating or moved out`)
              : `${sessionsN(a.here)} · ${bytes(a.here_bytes)}` + (a.archived ? L(` · 另有 ${a.archived} 个已收起或移走`, ` · + ${a.archived} hibernating or moved`) : ""))),
          h("span", { class: "right" }, a.archivable ? L(`${a.archivable} 个旧会话 ›`, `${a.archivable} old ›`) : L("查看 ›", "View ›"))))));
  }

  out.push(h("span", { class: "label" }, L("备份", "Backup")));
  const rows = [];
  for (const d of o.destinations) {
    rows.push(h("div", { class: "row" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, d.name),
        h("span", { class: "sub" }, h("span", { class: d.error ? "dot red" : d.last_sync ? "dot" : "dot gray" }),
          d.error ? L("出错：", "Error: ") + d.error.slice(0, 90) : d.last_sync ? L(`${kindLabel(d.kind)} · ${ago(d.last_sync)}同步 · 加密`, `${kindLabel(d.kind)} · synced ${ago(d.last_sync)} · encrypted`) : L(`${kindLabel(d.kind)} · 还没同步`, `${kindLabel(d.kind)} · not synced yet`))),
      h("a", { class: "right", onclick: () => go("settings") }, L("管理 ›", "Manage ›"))));
  }
  if (!o.destinations.length) {
    rows.push(h("div", { class: "row" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("还没有备份位置", "No backup location yet")),
        h("span", { class: "sub wrap" }, L("备份会直接存到移动硬盘、NAS 或网盘，加密后上传，不占这台电脑的空间。", "Backups go straight to a drive, NAS or cloud folder, encrypted, without using space on this computer."))),
      h("button", { class: "btn sm", onclick: () => go("settings", { addDest: "folder" }) }, L("添加", "Add"))));
  }
  rows.push(o.recovery_key_saved
    ? h("div", { class: "row" }, h("span", { class: "grow" }, h("span", { class: "t" }, L("恢复密钥", "Recovery key")), h("span", { class: "sub" }, h("span", { class: "dot" }), L("已保存", "Saved"))), h("a", { class: "right", onclick: () => go("settings") }, L("管理 ›", "Manage ›")))
    : h("div", { class: "row" },
        h("span", { class: "grow" }, h("span", { class: "t" }, L("恢复密钥", "Recovery key")), h("span", { class: "sub" }, h("span", { class: "dot orange" }), L("还没保存。电脑丢了，备份就解不开", "Not saved yet. Without it, backups can't be opened on another computer"))),
        h("button", { class: "btn sm", onclick: () => go("settings", { keyShown: "load" }) }, L("保存", "Save"))));
  out.push(h("section", { class: "card" }, rows));
  return out;
}
function tile(v, l, s, good, small) {
  return h("div", { class: "tile" }, h("span", { class: "v" + (good ? " good" : "") + (small ? " small" : "") }, v), h("span", { class: "l" }, l), h("span", { class: "s" }, s));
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
        h("span", { class: "sub" }, f.action === "delete" ? L("正在删除原文件和备份", "Removing the files and their backups") : L("逐个压缩、校验，确认无误才删原文件", "Compressing and checking each one; originals are removed only after that")),
        h("div", { class: "bar" }, h("span", { id: "free-bar", style: `width:${pct}%` })))));
  }
  if (f.stage === "done" && f.result) {
    const r = f.result;
    const count = (r.archived || r.deleted || []).length;
    const skipped = (r.skipped_in_use || []).length;
    const other = (r.skipped_other || []).length;
    const what = f.action === "keep"
      ? L(`已收起 ${count} 个会话，本机省出 ${bytes(r.freed)}。在「会话」里随时能放回。`, `${count} sessions are hibernating; ${bytes(r.freed)} freed. Wake them anytime from Sessions.`)
      : f.action === "move"
        ? L(`已把 ${count} 个会话移到 ${destName()}，本机省出 ${bytes(r.freed)}。`, `Moved ${count} sessions to ${destName()}; ${bytes(r.freed)} freed.`)
        : L(`已删除 ${count} 个会话，省出 ${bytes(r.freed)}。`, `Deleted ${count} sessions; ${bytes(r.freed)} freed.`);
    const extra = [skipped ? L(`${skipped} 个正在用，跳过了`, `${skipped} in use, skipped`) : null, other ? L(`${other} 个没处理：${r.skipped_other[0][1]}`, `${other} not done: ${r.skipped_other[0][1]}`) : null].filter(Boolean).join(L("；", "; "));
    return h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow" }, h("span", { class: "t" }, what), extra ? h("span", { class: "sub" }, extra) : null),
      f.action !== "delete" ? h("button", { class: "btn ghost", onclick: () => go("sessions", { seg: f.action === "keep" ? "archived" : "moved", agent: "" }) }, L("查看", "View")) : null,
      h("button", { class: "btn ghost", onclick: () => { S.free = { stage: "idle" }; paint(); } }, L("好", "OK"))));
  }
  if (!o.archivable) {
    return h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("没有旧会话", "No old sessions")),
        h("span", { class: "sub" }, L(`超过 ${days} 天没打开的会话会出现在这里，可以收起、移走或删除`, `Sessions not opened for ${days} days show up here, ready to hibernate, move out or delete`)))));
  }
  if (f.stage === "confirm" && f.preview) {
    const p = f.preview;
    const text = {
      keep: L(`收起 ${sessionsN(p.sessions)}？压缩后存在这台电脑，约省 ${bytes(p.keep_freed)}。逐个校验无误才删原文件，随时能放回。`,
              `Hibernate ${sessionsN(p.sessions)}? They're compressed and kept on this computer, saving about ${bytes(p.keep_freed)}. Originals are removed only after each is checked; wake them anytime.`),
      move: L(`把 ${sessionsN(p.sessions)}移到 ${destName()}？这台电脑不留副本，省 ${bytes(p.move_freed || p.raw)}。先确认那边完整可读，才删原文件；放回时从那里取。`,
              `Move ${sessionsN(p.sessions)} to ${destName()}? Nothing stays on this computer, freeing ${bytes(p.move_freed || p.raw)}. Originals are removed only after the copy there is checked; they come back from there.`),
      delete: L(`彻底删除 ${sessionsN(p.sessions)}（${bytes(p.raw)}）？原文件和所有备份都会删掉，找不回来。`,
                `Delete ${sessionsN(p.sessions)} (${bytes(p.raw)}) for good? The files and every backup of them are removed. This can't be undone.`),
    }[f.action];
    const skip = p.skipped_in_use.length ? L(` ${p.skipped_in_use.length} 个正在用的会跳过。`, ` ${p.skipped_in_use.length} in use will be skipped.`) : "";
    return h("section", { class: "card" }, h("div", { class: "free confirm" },
      h("span", { class: "grow" }, h("span", { class: "t" + (f.action === "delete" ? " danger-text" : "") }, text + skip)),
      h("button", { class: "btn" + (f.action === "delete" ? " danger" : ""), onclick: () => doOld(f.action, p.keys) }, L(`确认${verb(f.action)}`, verb(f.action))),
      h("button", { class: "btn ghost", onclick: () => { S.free = { stage: "idle" }; paint(); } }, L("取消", "Cancel"))));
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
        h("span", { class: "t" }, L(`${sessionsN(o.archivable)}超过 ${days} 天没打开，占 ${bytes(raw)}`, `${sessionsN(o.archivable)} not opened for ${days} days, using ${bytes(raw)}`)),
        h("span", { class: "sub" }, L("挑一种处理方式。正在用的会话不会被动。", "Pick what to do with them. Sessions in use are never touched."))),
      h("a", { class: "right link", onclick: () => go("sessions", { seg: "old", agent: "" }) }, L("看看是哪些", "See which"))),
    choice("keep", L("收起", "Hibernate"),
      L(`压缩后存在这台电脑${keep ? `，约省 ${bytes(keep)}` : ""}。工具里暂时看不到，随时一键放回。`, `Compressed and kept on this computer${keep ? `, saving about ${bytes(keep)}` : ""}. Hidden from the tool until you wake it.`)),
    choice("move", L("移走", "Move out"),
      hasDest() ? L(`只存在 ${destName()}，这台电脑不留，省 ${bytes(raw)}。放回时从那里取。`, `Kept only in ${destName()}, nothing left here: frees ${bytes(raw)}. Comes back from there.`)
                : L("只存在移动硬盘、NAS 或网盘，这台电脑不留。需要先添加备份位置。", "Kept only on a drive, NAS or cloud folder, nothing left here. Add a backup location first."),
      hasDest() ? null : h("button", { class: "btn wide ghost", onclick: () => go("settings", { addDest: "folder" }) }, L("添加备份位置", "Add a location"))),
    choice("delete", L("删除", "Delete"),
      L(`彻底删除，原文件和备份都不留，省 ${bytes(raw)}。找不回来。`, `Gone for good, files and backups, freeing ${bytes(raw)}. Can't be undone.`), null, "ghost danger"));
}
async function confirmOld(action) {
  try {
    const p = await api("/api/archive/preview", { body: { older_than_days: S.ov.archive_days } });
    if (!p.sessions) { toast(L("这些会话都正在使用，先不处理", "They're all in use right now")); return; }
    S.free = { stage: "confirm", action, preview: p };
    paint();
  } catch (e) { toast(e.message); }
}
function doOld(action, keys) {
  S.free = { stage: "running", action };
  const [path, body] = action === "delete" ? ["/api/delete", { keys }] : ["/api/archive", { keys, mode: action }];
  runJob(path, body, (j) => {
    const err = jobError(j);
    if (err) { S.free = { stage: "idle" }; toast(err.msg || L("没有完成", "Didn't finish")); return; }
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
    h("div", { class: "req" },
      h("span", {}, h("strong", {}, L("AI 请求：", "AI request: ")), r.summary),
      h("button", { class: "btn sm", onclick: () => decide(r.id, "approve") }, L("同意", "Allow")),
      h("button", { class: "btn ghost sm", onclick: () => decide(r.id, "deny") }, L("拒绝", "Deny"))));
}
async function decide(id, action) {
  if (action === "deny") {
    await api(`/api/requests/${id}/deny`, { body: {} });
    toast(L("已拒绝", "Denied"));
    refresh();
    return;
  }
  runJob(`/api/requests/${id}/approve`, {}, (j) => toast(j.error ? L("失败：", "Failed: ") + j.error : j.result.result || L("已完成", "Done")));
}

// --------------------------------------------------------------- sessions
let rowsCache = { items: [], total: 0 };
function sessions() {
  const o = S.ov;
  const out = [requestsBanner()];
  const segs = [["all", L("全部", "All")], ["old", L("旧会话", "Old") + (o && o.archivable ? " " + o.archivable : "")], ["archived", L("已收起", "Hibernating")]];
  if (o && o.moved) segs.push(["moved", L("已移走", "Moved out")]);
  if (S.devices.length > 1) segs.push(["remote", L("其他电脑", "Other computers")]);
  const search = h("input", { type: "search", placeholder: L("搜索标题、项目、聊天内容", "Search titles, projects, messages"), value: S.q, "aria-label": L("搜索", "Search") });
  search.addEventListener("input", () => {
    clearTimeout(search.t);
    search.t = setTimeout(() => { S.q = search.value; S.open = ""; loadRows(); }, 250);
  });
  const agentSel = h("select", { "aria-label": L("工具", "Tool"), onchange: (e) => { S.agent = e.target.value; S.open = ""; loadRows(); } },
    h("option", { value: "" }, L("全部工具", "All tools")),
    Object.entries(AG).map(([k, a]) => h("option", { value: k, selected: S.agent === k }, a.name)));
  const devSel = S.devices.length > 1
    ? h("select", { "aria-label": L("电脑", "Computer"), onchange: (e) => { S.device = e.target.value; S.open = ""; loadRows(); } },
        h("option", { value: "" }, L("全部电脑", "All computers")),
        S.devices.map((d) => h("option", { value: d.id, selected: S.device === d.id }, d.me ? L(`这台 ${d.name}`, `This ${d.name}`) : d.name)))
    : null;
  out.push(
    h("div", { class: "filters" }, search, agentSel, devSel),
    h("div", { class: "seg small segs", role: "group", "aria-label": L("状态", "State") },
      segs.map(([id, label]) => h("button", { type: "button", class: S.seg === id ? "on" : "", onclick: () => { S.seg = id; S.open = ""; loadRows(); } }, label))));
  out.push(h("section", { class: "card", id: "rows" }));
  setTimeout(() => paintRows(), 0);
  return out;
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
  if (S.seg === "old") rowsCache.items = rowsCache.items.filter((r) => r.here || r.key === S.open);
  if (S.page === "sessions") paint();
}
function paintRows() {
  const card = $("rows");
  if (!card) return;
  card.replaceChildren();
  const o = S.ov;
  if (S.seg === "old" && o && o.archivable && !S.agent && !S.q) {
    card.append(h("div", { class: "bulk" },
      h("span", {}, L(`${sessionsN(o.archivable)}超过 ${o.archive_days} 天没打开，共 ${bytes(o.archivable_bytes)}`, `${sessionsN(o.archivable)} not opened for ${o.archive_days} days, ${bytes(o.archivable_bytes)}`)),
      h("button", { class: "btn sm", onclick: () => { go("home"); confirmOld("keep"); } }, L("全部收起", "Hibernate all")),
      hasDest() ? h("button", { class: "btn ghost sm", onclick: () => { go("home"); confirmOld("move"); } }, L("全部移走", "Move all out")) : null,
      h("button", { class: "btn ghost sm danger", onclick: () => { go("home"); confirmOld("delete"); } }, L("全部删除", "Delete all"))));
  }
  const items = rowsCache.items;
  if (!items.length) {
    const filtered = S.q || S.agent || S.seg !== "all";
    card.append(h("div", { class: "empty" }, filtered
      ? [L("没有匹配的会话 · ", "Nothing matches · "), h("a", { class: "link", onclick: () => { S.q = ""; S.agent = ""; S.seg = "all"; S.device = ""; paint(); loadRows(); } }, L("清除筛选", "Clear filters"))]
      : L("还没有会话", "No sessions yet")));
    return;
  }
  for (const r of items) card.append(...sessionRow(r));
  if (rowsCache.total > items.length) {
    card.append(h("div", { class: "more" }, L(`显示 ${items.length} 个 · 共 ${rowsCache.total} 个 · `, `Showing ${items.length} of ${rowsCache.total} · `), h("a", { onclick: () => { S.limit += 100; loadRows(); } }, L("显示更多", "Show more"))));
  }
}
function sessionRow(r) {
  const open = S.open === r.key;
  const a = AG[r.agent];
  const row = h("div", { class: "row click" + (open ? " open" : ""), onclick: () => toggleRow(r) },
    h("span", { class: "mark sm " + r.agent, title: a.name }, a.mark),
    h("span", { class: "grow" },
      h("span", { class: "t" }, r.meta.title || L("(无标题)", "(untitled)")),
      h("span", { class: "sub" }, [projName(r.meta.project) || L("无项目", "no project"), r.here ? null : r.device_label, ago(r.mtime)].filter(Boolean).join(" · "))),
    h("span", { class: "right size" }, bytes(r.size)),
    h("span", { class: "status st-" + r.state }, stateLabel(r.state)));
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
const stop = (f) => (e) => { e.stopPropagation(); f(e); };
function detail(r) {
  const d = S.detail && S.detail.key === r.key ? S.detail : null;
  const a = AG[r.agent];
  const st = r.state;
  const box = h("div", { class: "detail" });
  const where = {
    local: L("原文件在本机", "The files are on this computer"),
    archived: L("已收起：压缩存在这台电脑", "Hibernating: compressed on this computer"),
    moved: L(`已移走：只在 ${destName() || "备份位置"}`, `Moved out: only in ${destName() || "the backup location"}`),
    gone: L("原文件已被工具删除，备份还在", "The tool deleted it; the backup is still here"),
    remote: L(`原文件在 ${r.device_label}`, `The files are on ${r.device_label}`),
  }[st];
  box.append(h("span", { class: "meta" }, [a.name, r.meta.model, r.account_label, r.meta.turns ? L(`${r.meta.turns} 轮`, `${r.meta.turns} turns`) : null, where].filter(Boolean).join(" · ")));
  if (r.meta.project) box.append(h("span", { class: "meta mono" }, r.meta.project));
  if (r.meta.first_user || r.meta.last_reply) {
    box.append(h("div", { class: "quote" },
      r.meta.first_user ? h("span", {}, h("span", { class: "who" }, L("你", "You")), r.meta.first_user) : null,
      r.meta.last_reply ? h("span", {}, h("span", { class: "who" }, "AI"), r.meta.last_reply) : null));
  }
  const busy = S.job && S.job.running;
  if (S.mode === "done" && S.done) {
    box.append(h("div", { class: "okline" }, h("span", { class: "dot" }), S.done.title,
      S.done.cmd ? [h("code", { class: "cmd" }, S.done.cmd), h("a", { class: "muted", onclick: stop(() => copy(S.done.cmd)) }, L("复制", "Copy"))] : null));
    return box;
  }
  if (S.mode.startsWith("confirm:")) {
    const act = S.mode.slice(8);
    const ks = keepSaves(r.size);
    const text = {
      keep: L(`压缩后存在这台电脑，原文件删掉${ks ? `，约省 ${bytes(ks)}` : ""}。随时能放回。`, `Compressed and kept here; the original files are removed${ks ? `, saving about ${bytes(ks)}` : ""}. Wake it anytime.`),
      move: L(`只存在 ${destName()}，这台电脑不留，省 ${bytes(r.size)}。`, `Kept only in ${destName()}; frees ${bytes(r.size)} here.`),
      delete: L("原文件和所有备份版本都删掉，找不回来。", "The files and every backed-up version are removed. This can't be undone."),
      restore: st === "remote" ? L(`复制一份到这台的 ${a.name}，${r.device_label}上的那份不动。`, `Copy it into ${a.name} on this computer; the one on ${r.device_label} stays.`) : L(`放回 ${a.name} 的会话列表，本机重新占用 ${bytes(r.size)}。`, `Put it back in ${a.name}; uses ${bytes(r.size)} here again.`),
    }[act];
    box.append(h("span", { class: act === "delete" ? "danger-text" : "", style: "font-size:14px" }, text));
    if (S.pathAsk) {
      const inp = h("input", { value: S.pathAsk.suggest || "", style: "height:34px;padding:0 10px;border-radius:9px;border:1px solid var(--ctl);background:var(--card);width:100%", placeholder: "/Users/me/work/project" });
      box.append(h("span", { class: "warn" }, L(`原项目目录已不在（${S.pathAsk.old}）。这个会话要关联到哪个目录？只用来认项目，不往里写文件。`, `The project folder is gone (${S.pathAsk.old}). Which folder should this session belong to? It's only used to find the project; nothing is written there.`)), inp);
      S.pathAsk.input = inp;
    }
    const label = { keep: L("收起", "Hibernate"), move: L("移走", "Move out"), delete: L("确认删除", "Delete"), restore: st === "remote" ? L("取过来", "Copy here") : L("放回", "Wake up") }[act];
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
        `${when(v.created)} · ${v.turns || "?"} ${L("轮", "turns")}` + (v.pinned ? " · 📌" : "")))));
    const asNew = r.agent !== "agy";
    box.append(h("span", { class: "muted", style: "font-size:14px" }, asNew ? L("会另存成一个新会话，现在这份不动。", "Saved as a new session; the current one isn't touched.") : L("Antigravity 不支持另存，会覆盖现在这份（覆盖前先自动备份）。", "Antigravity can't save a copy, so this replaces the current one (it's backed up first).")));
    box.append(h("div", { class: "actions" },
      h("button", { class: "btn", disabled: busy || !S.ver, onclick: stop(() => doVersion(r, asNew)) }, asNew ? L("另存这个版本", "Save this version as new") : L("恢复这个版本", "Restore this version")),
      h("button", { class: "btn ghost", onclick: stop(() => { S.mode = "idle"; paintRows(); }) }, L("取消", "Cancel"))));
    return box;
  }
  const ask = (act) => stop(() => { S.mode = "confirm:" + act; paintRows(); });
  const mine = r.here || st === "archived" || st === "moved" || st === "gone";
  box.append(h("div", { class: "actions" },
    st === "local" && r.here ? [
      h("button", { class: "btn", disabled: busy, onclick: ask("keep") }, L("收起", "Hibernate")),
      hasDest() ? h("button", { class: "btn ghost", disabled: busy, onclick: ask("move") }, L("移走", "Move out")) : null,
    ] : null,
    st !== "local" ? h("button", { class: "btn", disabled: busy, onclick: ask("restore") }, st === "remote" ? L("在这台电脑继续", "Continue here") : L("放回本机", "Wake up")) : null,
    d && d.versions.length > 1 ? h("button", { class: "btn ghost", onclick: stop(() => { S.mode = "versions"; S.ver = ""; paintRows(); }) }, L(`历史版本 ${d.versions.length}`, `${d.versions.length} versions`)) : null,
    h("button", { class: "btn ghost", onclick: stop(() => openTranscript(r)) }, L("看完整对话", "Read it")),
    h("a", { class: "btn ghost", href: "/api/session/" + encodeURIComponent(r.key) + "/export", onclick: (e) => e.stopPropagation() }, L("导出 Markdown", "Export Markdown")),
    mine && st !== "remote" ? h("button", { class: "btn ghost danger", disabled: busy, onclick: ask("delete") }, L("删除", "Delete")) : null,
    st === "local" && d && d.resume ? h("a", { class: "muted small", onclick: stop(() => copy(d.resume)) }, L("复制继续命令", "Copy resume command")) : null));
  return box;
}
function doAction(r, act) {
  const a = AG[r.agent];
  const fail = (msg) => { toast(msg); S.mode = "idle"; };
  if (act === "keep" || act === "move") {
    runJob("/api/archive", { keys: [r.key], mode: act }, (j) => {
      const err = jobError(j);
      if (err) return fail(err.msg);
      const res = j.result;
      if (res.skipped_in_use.length) return fail(L("这个会话正在使用中，先不动它", "This session is in use, so it was left alone"));
      if (res.skipped_other.length) return fail(res.skipped_other[0][1]);
      S.mode = "done";
      S.done = { title: act === "keep" ? L(`已收起，本机省出 ${bytes(res.freed)}`, `Hibernating; ${bytes(res.freed)} freed`) : L(`已移到 ${destName()}，本机省出 ${bytes(res.freed)}`, `Moved to ${destName()}; ${bytes(res.freed)} freed`) };
    });
  } else if (act === "delete") {
    runJob("/api/delete", { keys: [r.key] }, (j) => {
      const err = jobError(j);
      if (err) return fail(err.msg);
      const res = j.result;
      if (res.skipped_in_use.length) return fail(L("这个会话正在使用中，先不删", "This session is in use, so it wasn't deleted"));
      if (res.skipped_other.length) return fail(res.skipped_other[0][1]);
      S.open = "";
      toast(L(`已删除，省出 ${bytes(res.freed)}`, `Deleted; ${bytes(res.freed)} freed`));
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
      S.done = { title: cmd ? L("已放好，接着聊：", "Back in place. Continue with:") : L(`已放好。打开 ${a.name}，在会话列表里接着聊`, `Back in place. Open ${a.name} and pick it from the list`), cmd };
    });
  }
  paintRows();
}
function doVersion(r, asNew) {
  runJob("/api/restore", { key: r.key, version: S.ver, as_new: asNew, force: !asNew }, (j) => {
    const err = jobError(j);
    if (err) { toast(err.pathGone ? L("原项目目录已不在，请在终端用 hibernut restore --map 指定", "The project folder is gone; use hibernut restore --map in a terminal") : err.msg); S.mode = "idle"; return; }
    S.mode = "done";
    S.done = { title: asNew ? L("已另存为新会话，原会话没动", "Saved as a new session; the original is untouched") : L("已恢复这个版本", "Restored this version"), cmd: j.result.resume };
  });
  paintRows();
}
function copy(text) {
  navigator.clipboard.writeText(text).then(() => toast(L("已复制", "Copied")), () => toast(text));
}
async function openTranscript(r) {
  $("drawer").hidden = false;
  $("drawer-title").textContent = r.meta.title;
  const load = async () => {
    const body = $("drawer-body");
    body.replaceChildren(h("p", { class: "muted" }, L("加载中…", "Loading…")));
    try {
      const t = await api(`/api/session/${encodeURIComponent(r.key)}/transcript?tools=${$("drawer-tools").checked}`);
      body.replaceChildren(...t.turns.map((x) => h("div", { class: "turn " + x.role }, h("div", { class: "who" }, x.role === "user" ? L("你", "You") : x.role === "assistant" ? "AI" : L("工具", "Tool")), x.text)));
      if (!t.turns.length) body.append(h("p", { class: "muted" }, L("没有对话内容", "Nothing to show")));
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
  if (!c) return [h("p", { class: "lead" }, L("加载中…", "Loading…"))];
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
        h("button", { class: "btn ghost sm", onclick: () => runJob("/api/sync", {}, (j) => toast(j.error ? j.error : L("已同步", "Synced"))) }, L("同步", "Sync")),
        h("button", { class: "btn ghost sm", onclick: () => removeDest(d.name) }, L("移除", "Remove")))));
  }
  dests.push(row(c.destinations.length ? L("再加一个备份位置", "Add another location") : L("添加备份位置", "Add a backup location"),
    L("移动硬盘、NAS、WebDAV 网盘、对象存储（S3 / R2 / OSS / COS）。上传前加密。", "External drive, NAS, WebDAV, object storage (S3 / R2 / OSS / COS). Encrypted before upload."),
    S.addDest ? null : h("button", { class: c.destinations.length ? "btn ghost sm" : "btn sm", onclick: () => { S.addDest = "folder"; paint(); } }, L("添加", "Add"))));
  if (S.addDest) dests.push(destForm());
  dests.push(row(L("自动备份", "Automatic backup"),
    c.destinations.length ? L(`每 ${c.backup_interval_min} 分钟把有变化的会话备份过去`, `Every ${c.backup_interval_min} minutes, changed sessions are backed up there`) : L("添加备份位置后才会开始", "Starts once there's a backup location"),
    toggle("auto-backup", c.auto_backup && c.destinations.length > 0, !c.destinations.length)));
  const keyRow = S.keyShown && S.keyShown !== "load"
    ? h("div", { class: "row", style: "flex-direction:column;align-items:stretch;gap:10px" },
        h("span", { class: "t" }, L("恢复密钥", "Recovery key")),
        h("span", { class: "sub wrap" }, L("换电脑或重装时，用它解开所有备份。存到密码管理器里，不要发给别人。", "Use it to open your backups on a new computer or after a reinstall. Keep it in a password manager; don't share it.")),
        h("div", { class: "keybox mono" }, S.keyShown),
        h("div", { class: "actions" },
          h("button", { class: "btn", onclick: () => copy(S.keyShown.replace(/\s+/g, "")) }, L("复制", "Copy")),
          h("button", { class: "btn ghost", onclick: async () => { await api("/api/key/saved", { body: {} }); S.keyShown = null; await refresh(); toast(L("好的，已标记为已保存", "Marked as saved")); } }, L("我已保存好", "I've saved it")),
          h("button", { class: "btn ghost", onclick: () => { S.keyShown = null; paint(); } }, L("收起", "Hide"))))
    : row(L("恢复密钥", "Recovery key"), c.recovery_key_saved ? L("换电脑或重装时用它解开备份", "Opens your backups on a new computer") : L("还没保存。电脑丢了，备份就解不开", "Not saved yet. Without it, backups can't be opened elsewhere"),
        h("button", { class: c.recovery_key_saved ? "btn ghost sm" : "btn sm", onclick: showKey }, c.recovery_key_saved ? L("查看", "Show") : L("保存", "Save")));
  dests.push(keyRow);
  out.push(...group(L("备份", "Backup"), dests));

  // Old sessions
  out.push(...group(L("旧会话", "Old sessions"), [
    row(L("多久算旧", "Old after"), L("没打开超过这个时间的会话，会在概览里提示收起、移走或删除", "Sessions not opened for this long show up on the overview"),
      select("old-after", String(c.old_after_days || 7), [["7", L("7 天", "7 days")], ["14", L("14 天", "14 days")], ["30", L("30 天", "30 days")], ["90", L("90 天", "90 days")]])),
    row(L("自动收起", "Hibernate automatically"), L("旧会话自动收起（压缩存在本机，随时放回）", "Old sessions are hibernated on their own (compressed here, wake anytime)"),
      toggle("auto-archive", !!c.auto_archive_days)),
  ]));

  // Devices
  if (S.devices.length > 1) {
    out.push(...group(L("电脑", "Computers"), S.devices.map((d) => row(d.me ? L(`这台 ${d.name}`, `This ${d.name}`) : d.name,
      `${d.os} · ${sessionsN(d.sessions)}` + (d.me ? "" : L(" · 只同步会话，登录信息各自保管", " · only sessions sync, sign-ins stay put")),
      h("span", { class: "value" + (d.me ? " good" : "") }, d.me ? L("当前", "Current") : ago(d.updated))))));
  }

  // AI
  out.push(...group(L("让 AI 帮你查会话", "Let AI look things up"), [
    row(L("允许 AI 搜索和阅读会话", "Let AI search and read sessions"), L("AI 只能读；放回、收起要你在这里点同意", "Read only; anything else needs your OK here"), toggle("ai", c.ai.enabled)),
    row(L("接入 AI 工具", "Connect AI tools"), L("在 Claude Code、Codex 里注册 hibernut 的 MCP 服务", "Register hibernut's MCP server in Claude Code or Codex"), h("span", { class: "actions" },
      h("button", { class: "btn ghost sm", onclick: () => mcpInstall(["claude"]) }, "Claude Code"),
      h("button", { class: "btn ghost sm", onclick: () => mcpInstall(["codex"]) }, "Codex"))),
    row(L("发给 AI 前遮掉密钥", "Mask secrets for AI"), L("API key、token、密码换成 ***", "API keys, tokens and passwords become ***"), toggle("ai-mask", c.ai.mask_secrets)),
  ]));

  // General
  const roots = c.roots.filter((x) => x.exists);
  out.push(...group(L("通用", "General"), [
    row(L("语言", "Language"), null, select("language", /^zh/i.test(c.language) ? "zh" : /^en/i.test(c.language) ? "en" : "auto", [["auto", L("跟随系统", "System")], ["zh", "简体中文"], ["en", "English"]])),
    row(L("暂停", "Pause"), L("暂停所有自动备份和同步", "Pause all automatic backup and sync"), toggle("paused", c.paused)),
    row(L("会话在哪", "Where sessions are"), roots.length
      ? h("div", { class: "paths" }, roots.flatMap((x) => [h("span", { class: "k" }, rootLabel(x)), h("span", { class: "p mono", title: x.path }, tilde(x.path))]))
      : h("span", { class: "sub" }, L("没找到 Claude Code、Codex 或 Antigravity 的会话目录", "No Claude Code, Codex or Antigravity folders found")), null),
  ]));

  out.push(h("section", { class: "card" }, h("div", { class: "row click", onclick: () => { S.adv = !S.adv; paint(); } },
    h("span", { class: "grow" }, h("span", { class: "t" }, L("高级设置", "Advanced"))), h("span", { class: "chev" }, S.adv ? "⌃" : "›"))));
  if (S.adv) {
    const level = c.compression_level <= 3 ? "fast" : c.compression_level >= 15 ? "max" : "balanced";
    out.push(h("section", { class: "card" }, [
      row(L("历史版本", "Version history"), L(`近 ${c.retention.daily} 天每天 1 份，近 ${c.retention.weekly} 周每周 1 份，近 ${c.retention.monthly} 个月每月 1 份`, `Daily for ${c.retention.daily} days, weekly for ${c.retention.weekly} weeks, monthly for ${c.retention.monthly} months`),
        select("retention", `${c.retention.daily},${c.retention.weekly},${c.retention.monthly}`, [["7,4,12", L("保留 1 年", "Keep 1 year")], ["7,4,3", L("保留 3 个月", "Keep 3 months")], ["14,8,24", L("保留 2 年", "Keep 2 years")]])),
      row(L("压缩强度", "Compression"), L("越强越省空间，处理稍慢", "Stronger saves more space but takes longer"), select("compression", level, [["fast", L("快", "Fast")], ["balanced", L("均衡", "Balanced")], ["max", L("最强", "Strongest")]])),
      row("Claude Code", L("管理 Claude Code 的会话", "Manage Claude Code sessions"), toggle("agent.claude", c.agents.claude)),
      row("Codex", L("管理 Codex 的会话", "Manage Codex sessions"), toggle("agent.codex", c.agents.codex)),
      row("Antigravity", L("管理 Antigravity 命令行和应用的会话", "Manage Antigravity CLI and app sessions"), toggle("agent.agy", c.agents.agy)),
      row(L("清理旧版本", "Clean up old versions"), L("按上面的保留规则删掉多余的历史版本", "Remove versions the rule above doesn't keep"), h("button", { class: "btn ghost sm", onclick: () => runJob("/api/prune", {}, (j) => toast(j.error || L(`回收了 ${bytes(j.result.bytes_freed)}`, `Freed ${bytes(j.result.bytes_freed)}`))) }, L("清理", "Clean up"))),
      row(L("完整校验", "Full check"), L("逐块解密核对所有备份", "Decrypt and check every piece of every backup"), h("button", { class: "btn ghost sm", onclick: () => runJob("/api/verify", {}, (j) => toast(j.error || (j.result.problems.length ? L(`发现 ${j.result.problems.length} 个问题`, `${j.result.problems.length} problems found`) : L(`${j.result.snapshots} 个版本全部完好`, `All ${j.result.snapshots} versions are fine`)))) }, L("校验", "Check"))),
      row(L("数据位置", "Data folder"), h("span", { class: "sub mono", title: c.paths.data }, tilde(c.paths.data)), null),
    ]));
  }
  if (S.keyShown === "load") showKey();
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
  if (!confirm(L(`不再备份到「${name}」？那里已有的备份文件不会被删除。已移走的会话要先放回。`, `Stop backing up to "${name}"? Backups already there aren't deleted. Wake moved-out sessions first.`))) return;
  try {
    await api("/api/destinations/" + encodeURIComponent(name), { method: "DELETE" });
  } catch (e) { toast(e.message); }
  refresh();
}
async function mcpInstall(targets) {
  try {
    const r = await api("/api/mcp/install", { body: { targets } });
    toast(r.lines.join(L("；", "; ")));
  } catch (e) { toast(e.message); }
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
    folder: [input("path", L("文件夹路径", "Folder path"), L("/Volumes/备份盘", "/Volumes/Backup"), "text", true)],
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
      await api("/api/destinations", { body });
      S.addDest = "";
      toast(L("已添加，正在第一次备份…", "Added. Running the first backup…"));
      runJob("/api/backup", {}, (j) => toast(j.error ? L("备份出错：", "Backup failed: ") + j.error : L("第一次备份完成", "First backup done")));
    } catch (err) {
      toast(err.message);
      e.target.disabled = false;
    }
  };
  return h("div", { class: "form" },
    h("label", { class: "field" }, L("类型", "Type"), kindSel),
    h("label", { class: "field" }, L("名称", "Name"), name),
    fields,
    h("span", { class: "full muted small" }, L("上传前已经加密，存储服务看不到内容。Google Drive 请在终端添加：hibernut dest add gdrive", "Everything is encrypted before upload. For Google Drive, run in a terminal: hibernut dest add gdrive")),
    h("div", { class: "full actions" }, h("button", { class: "btn", onclick: save }, L("测试并添加", "Test and add")), h("button", { class: "btn ghost", onclick: () => { S.addDest = ""; paint(); } }, L("取消", "Cancel"))));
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
  paintChrome();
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
    $("main").replaceChildren(h("p", { class: "lead" }, L("连不上 hibernut：", "Can't reach hibernut: ") + e.message));
    return;
  }
  if (S.ov.lang) S.lang = S.ov.lang;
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
  if (j.error) return toast(L("备份出错：", "Backup failed: ") + j.error);
  const b = j.result.backup;
  toast(b.snapshots ? L(`备份了 ${b.snapshots} 个有变化的会话，新数据 ${bytes(b.new_bytes)}`, `Backed up ${b.snapshots} changed sessions, ${bytes(b.new_bytes)} of new data`) : L("都已经是最新的", "Everything is up to date"));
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
