// hibernut local UI. Plain JS, zero build step.
// Security invariant: every untrusted string goes through textContent / createTextNode
// or Canvas 2D fillText — DOM markup injection APIs are strictly forbidden.
"use strict";

if (window.__HIBERNUT_DESKTOP__) {
  document.documentElement.classList.add("native", String(window.__HIBERNUT_DESKTOP__));
}
const IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform || "");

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
  onb: { choice: "", busy: false, adding: false, error: "" }, // first screen
  arc: { starting: false, step: "", done: null }, // archiving: the step it is at, and { j, req, single } when over
  limit: 80,
  device: "",
  open: "",
  moreOpen: "",
  mode: "idle",
  detail: null,
  ver: "",
  woken: null, // what a restore answered, with title, cmd and the search it belongs to
  settings: null,
  devices: [],
  requests: [],
  adv: false,
  addDest: "",
  destDraft: {},
  destError: "",
  destBusy: false,
  passSet: null,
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

// ------------------------------------------------------------------- i18n & Brand Vector Definitions
const L = (zh, en) => (S.lang === "zh" ? zh : en);

const BRAND_PATHS = {
  claude: "M4.7144 15.9555l4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z",
  codex: "M9.205 8.658v-2.26c0-.19.072-.333.238-.428l4.543-2.616c.619-.357 1.356-.523 2.117-.523 2.854 0 4.662 2.212 4.662 4.566 0 .167 0 .357-.024.547l-4.71-2.759a.797.797 0 00-.856 0l-5.97 3.473zm10.609 8.8V12.06c0-.333-.143-.57-.429-.737l-5.97-3.473 1.95-1.118a.433.433 0 01.476 0l4.543 2.617c1.309.76 2.189 2.378 2.189 3.948 0 1.808-1.07 3.473-2.76 4.163zM7.802 12.703l-1.95-1.142c-.167-.095-.239-.238-.239-.428V5.899c0-2.545 1.95-4.472 4.591-4.472 1 0 1.927.333 2.712.928L8.23 5.067c-.285.166-.428.404-.428.737v6.898zM12 15.128l-2.795-1.57v-3.33L12 8.658l2.795 1.57v3.33L12 15.128zm1.796 7.23c-1 0-1.927-.332-2.712-.927l4.686-2.712c.285-.166.428-.404.428-.737v-6.898l1.974 1.142c.167.095.238.238.238.428v5.233c0 2.545-1.974 4.472-4.614 4.472zm-5.637-5.303l-4.544-2.617c-1.308-.761-2.188-2.378-2.188-3.948A4.482 4.482 0 014.21 6.327v5.423c0 .333.143.571.428.738l5.947 3.449-1.95 1.118a.432.432 0 01-.476 0zm-.262 3.9c-2.688 0-4.662-2.021-4.662-4.519 0-.19.024-.38.047-.57l4.686 2.71c.286.167.571.167.856 0l5.97-3.448v2.26c0 .19-.07.333-.237.428l-4.543 2.616c-.619.357-1.356.523-2.117.523zm5.899 2.83a5.947 5.947 0 005.827-4.756C22.287 18.339 24 15.84 24 13.296c0-1.665-.713-3.282-1.998-4.448.119-.5.19-.999.19-1.498 0-3.401-2.759-5.947-5.946-5.947-.642 0-1.26.095-1.88.31A5.962 5.962 0 0010.205 0a5.947 5.947 0 00-5.827 4.757C1.713 5.447 0 7.945 0 10.49c0 1.666.713 3.283 1.998 4.448-.119.5-.19 1-.19 1.499 0 3.401 2.759 5.946 5.946 5.946.642 0 1.26-.095 1.88-.309a5.96 5.96 0 004.162 1.713z",
  agy: "M19.996 20.686C21.099 21.513 22.754 20.961 21.237 19.445C16.688 15.033 17.653 2.901 12 2.901C6.347 2.901 7.313 15.033 2.763 19.445C1.108 21.099 2.901 21.513 4.004 20.686C8.278 17.79 8.002 12.689 12 12.689C15.998 12.689 15.722 17.79 19.996 20.686Z",
};

const AG = {
  claude: { name: "Claude Code", color: "#D97757" },
  codex: { name: "Codex", color: "#6E6E77" },
  agy: { name: "Antigravity", color: "#3186FF" },
};

const isPutAway = (st, item) => {
  if (item && typeof item.is_put_away === "boolean") return item.is_put_away;
  return Boolean(st && st !== "local");
};
const stateLabel = (st, item) => (isPutAway(st, item) ? L("已归档", "Archived") : L("活跃", "Active"));
const archivedPill = (st, item) => (isPutAway(st, item) ? h("span", { class: "status st-archived" }, L("已归档", "Archived")) : null);

const rootLabel = (r) => ({
  claude: "Claude Code",
  codex: "Codex",
  "agy-cli": L("Antigravity 命令行", "Antigravity CLI"),
  "agy-ide": L("Antigravity 应用", "Antigravity app"),
}[r.label] || r.label);
const n = (x) => Number(x || 0).toLocaleString(S.lang === "zh" ? "zh-CN" : "en-US");
const enPl = (x, sing, plur) => `${n(x)} ${Number(x) === 1 ? sing : (plur || sing + "s")}`;
const sessionsN = (x) => L(`${n(x)} 个会话`, enPl(x, "session"));
const passagesN = (x) => L(`${n(x)} 段对话`, enPl(x, "passage"));

const SEARCH_PLACEHOLDER = () => L(
  "搜上次修好的报错、配通的环境变量、忘掉的命令…",
  "Search a bug you fixed, an env var that worked, or a forgotten command…",
);

// ---------------------------------------------------------------- DOM & SVG helpers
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

function brandSvg(agentKey, px = 15) {
  const key = BRAND_PATHS[agentKey] ? agentKey : "claude";
  const NS = "http://www.w3.org/2000/svg";
  const node = document.createElementNS(NS, "svg");
  node.setAttribute("width", String(px));
  node.setAttribute("height", String(px));
  node.setAttribute("viewBox", "0 0 24 24");
  node.setAttribute("fill", "none");
  node.setAttribute("aria-hidden", "true");
  const mkPath = (d, attrs) => {
    const p = document.createElementNS(NS, "path");
    p.setAttribute("d", d);
    for (const [k, v] of Object.entries(attrs)) p.setAttribute(k, v);
    return p;
  };
  if (key === "claude") {
    node.append(mkPath(BRAND_PATHS.claude, { fill: "#D97757" }));
  } else if (key === "codex") {
    node.append(mkPath(BRAND_PATHS.codex, { fill: "currentColor", "fill-rule": "evenodd", "clip-rule": "evenodd" }));
  } else {
    node.append(
      mkPath(BRAND_PATHS.agy, { fill: "url(#agy-brand-g1)" }),
      mkPath(BRAND_PATHS.agy, { fill: "url(#agy-brand-g2)" }),
    );
  }
  return node;
}

function brandMark(agentKey, small = false, withTip = false) {
  const key = AG[agentKey] ? agentKey : "claude";
  const ag = AG[key];
  const attrs = { class: "mark" + (small ? " sm " : " ") + key };
  if (withTip) {
    attrs["data-tip"] = ag.name;
    attrs["aria-label"] = ag.name;
  } else {
    attrs["aria-hidden"] = "true";
  }
  return h("span", attrs, brandSvg(key, small ? 14 : 16));
}

function kbdHint() {
  return h("kbd", { class: "kbd", "aria-hidden": "true" }, IS_MAC ? "⌘K" : "Ctrl K");
}

async function api(path, opts = {}) {
  const hasBody = opts.body !== undefined;
  let r;
  try {
    r = await fetch(path, {
      method: opts.method || (hasBody ? "POST" : "GET"),
      headers: hasBody ? { "content-type": "application/json" } : {},
      body: hasBody ? JSON.stringify(opts.body) : undefined,
      credentials: "same-origin",
    });
  } catch {
    throw new Error(L("hibernut 没有响应，请确认它还在运行", "hibernut doesn't answer. Check that it is still running"));
  }
  const t = await r.text();
  let j;
  try { j = JSON.parse(t); } catch { j = t; }
  if (!r.ok) {
    const err = new Error((j && j.error) || t || r.statusText);
    // "passphrase_new" and the like: what the page can act on.
    err.code = (j && j.code) || "";
    err.status = r.status;
    throw err;
  }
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
  if (cost > 0 && cost < 0.01) return unpriced ? ">$0.00" : "<$0.01";
  return (unpriced ? "≥$" : "$") + cost.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}
const approxUsd = (u) => (!u || u === "—" ? "—" : /^[≥<>]/.test(u) ? u : `≈ ${u}`);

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
  err: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "M8 4.9v3.6" }], ["path", { d: "M8 11h.01", "stroke-width": 1.8 }]]),
  info: () => svg(16, [["circle", { cx: 8, cy: 8, r: 6.25 }], ["path", { d: "M8 7.4v3.7" }], ["path", { d: "M8 5h.01", "stroke-width": 1.8 }]]),
  warn: () => svg(16, [["path", { d: "M8 2.6 14.2 13H1.8L8 2.6Z" }], ["path", { d: "M8 6.6v2.9" }], ["path", { d: "M8 11.4h.01", "stroke-width": 1.8 }]]),
  chart: () => svg(16, [["path", { d: "M2.5 13.5h11M5 11V8M8 11V3.5M11 11V5.8" }]]),
  list: () => svg(18, [["path", { d: "M3.5 5h11M3.5 9h11M3.5 13h7" }]], "0 0 18 18"),
  search: () => svg(18, [["circle", { cx: 8, cy: 8, r: 4.75 }], ["path", { d: "m11.6 11.6 3.2 3.2" }]], "0 0 18 18"),
  plug: () => svg(18, [["path", { d: "M6.5 2.5v3.5M11.5 2.5v3.5M4.5 6h9v2.8a4.5 4.5 0 0 1-9 0V6Z" }], ["path", { d: "M9 13.3v2.2" }]], "0 0 18 18"),
  memory: () => svg(16, [["path", { d: "M3.5 2.25h9A1.25 1.25 0 0 1 13.75 3.5v9a1.25 1.25 0 0 1-1.25 1.25h-9A1.25 1.25 0 0 1 2.25 12.5v-9A1.25 1.25 0 0 1 3.5 2.25Z" }], ["path", { d: "M6 2.25v5L8 5.8l2 1.45v-5" }]]),
  card: () => svg(16, [["rect", { x: 2, y: 3, width: 12, height: 10, rx: 1.75 }], ["path", { d: "M5 7h2.5M5 9.8h6M10.5 6.2h.5" }]]),
  drive: () => svg(15, [["rect", { x: 2, y: 3.5, width: 11, height: 8, rx: 1.5 }], ["path", { d: "M2 8.5h11M10.5 10h.01" }]], "0 0 15 15"),
  folder: () => svg(16, [["path", { d: "M2.25 4.5A1.25 1.25 0 0 1 3.5 3.25h2.9l1.4 1.6h4.7a1.25 1.25 0 0 1 1.25 1.25v5.9a1.25 1.25 0 0 1-1.25 1.25h-9a1.25 1.25 0 0 1-1.25-1.25V4.5Z" }]]),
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
    setTimeout(() => t.remove(), 150);
  }, kind === "err" ? 9000 : 4500);
}

/**
 * What had the focus on the page, by name: painting puts new elements in place
 * of old ones, and a button that is switched off for a while loses it too.
 */
let lastFocus = null;
document.addEventListener("focusin", (e) => {
  const t = e.target;
  if (!$("main").contains(t)) return;
  lastFocus = t.id ? { id: t.id } : t.dataset.f ? { f: t.dataset.f } : t.dataset.key ? { key: t.dataset.key } : null;
});
document.addEventListener("pointerdown", (e) => {
  // Clicked somewhere else: then that is where the user is.
  const a = document.activeElement;
  if ($("main").contains(e.target) && !(a && a.contains(e.target))) lastFocus = null;
}, true);

/** Gives the focus back if it got lost. Does nothing if something else has it. */
function refocus() {
  let a = document.activeElement;
  if (a && a.closest(".modal.closing")) a = null;
  if (!lastFocus || S.dlg || (a && a !== document.body && !a.disabled)) return;
  const { id, f, key } = lastFocus;
  const e = id ? $(id) : [...$("main").querySelectorAll(f ? "[data-f]" : ".row[data-key]")].find((x) => (f ? x.dataset.f === f : x.dataset.key === key));
  if (e && !e.disabled) e.focus({ preventScroll: true });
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
    refocus();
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
    const noB = cancel === null ? null : h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, cancel);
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
      () => toast(L("没能复制，请选中文字手动复制", "Couldn't copy it. Select the text and copy it by hand"), "err"),
    );
  } else {
    toast(L("这里不能直接复制，请选中文字手动复制", "Copying isn't possible here. Select the text and copy it by hand"), "err");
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
const KEY_UNSAVED = "recovery_key_unconfirmed";
const working = () => !!(S.arc.starting || runJob.sending || (S.job && S.job.running));

/** wait: if something else is running, start when that is over instead of giving up. */
async function runJob(path, body, onDone, wait) {
  if (runJob.sending) return; // a double click
  const again = () => runJob(path, body, onDone, wait);
  runJob.sending = true;
  try {
    await api(path, { body: body || {} });
    S.job = { running: true, kind: "", stage: "", done: 0, total: 0 };
  } catch (e) {
    runJob.sending = false;
    if (e.code === KEY_UNSAVED) { recoveryKeyDialog(again); return; }
    if (e.status === 409 && wait) pollJob.next = again;
    else toast(e.message, "err");
    // Something else is running. Show it, so there is a reason to wait.
    if (e.status === 409) pollJob();
    return;
  }
  runJob.sending = false;
  pollJob((j) => {
    if (j.code === KEY_UNSAVED) recoveryKeyDialog(again);
    else if (onDone) onDone(j);
  });
}

async function pollJob(onDone) {
  if (!onDone && pollJob.on) return;
  const me = (pollJob.on = {});
  let started = 0;
  let missed = 0;
  // Its buttons can't be used until the job is over.
  if (S.page === "find" && S.job && S.job.running) paintFindResults();
  for (;;) {
    let j;
    try {
      j = await api("/api/job");
      missed = 0;
    } catch {
      // A moment without an answer mustn't lose the result.
      if (++missed > 5) { S.job = null; break; }
      await new Promise((r) => setTimeout(r, 800));
      continue;
    }
    if (pollJob.on !== me) return;
    if (started && j.started !== started) {
      // Another job has taken the place of this one, or hibernut was started anew.
      S.job = j;
      resumeJob(j);
      break;
    }
    started = j.started;
    S.job = j;
    if ((j.steps || []).includes(j.stage)) S.arc.step = j.stage;
    paintRun();
    if (!j.running) {
      if (onDone) onDone(j);
      break;
    }
    if (S.page === "home" || S.page === "settings") {
      paintArchiveRun();
      if (typeof j.kind === "string" && j.kind.startsWith("memory-")) {
        await api("/api/memory/status").then((st) => { S.mem.status = st; }).catch(() => {});
        paint();
      }
    }
    if (S.page === "find") loadMemoryStatus(true);
    await new Promise((r) => setTimeout(r, 550));
  }
  if (pollJob.on === me) pollJob.on = null;
  await refresh();
  refocus();
  const { next } = pollJob;
  pollJob.next = null;
  if (next) next();
}

/** After a reload: go on showing what was started before, and what came of it. */
function resumeJob(j) {
  if (!j) return;
  const note = keptArchive();
  if (note && note.req && !note.over && !j.kind) {
    // Nothing is known of it any more: hibernut was closed in the middle.
    archiveDone({
      error: L("归档时 hibernut 停止了。已经归档的会话不受影响，其余会话的原文件还在原处。", "hibernut stopped while archiving. Sessions that were archived already are fine, and the others still have their original files."),
      result: {},
    }, note.req, note.single);
    paint();
    return;
  }
  if (note && !note.over && j.kind && j.kind !== "archive") keepArchive({ ...note, over: true });
  const mine = j.kind === "archive" && Array.isArray(j.steps) && j.steps.length > 0;
  const kept = mine ? note : null;
  const done = mine
    ? (x) => archiveDone(x, kept && kept.req, kept && kept.single)
    : j.kind === "wake" || j.kind === "restore"
      ? (x) => { const err = jobError(x); if (err) toast(err.msg || L("恢复失败", "Restore failed"), "err"); else surfaceWokenResult({}, x.result || {}); }
      : null;
  if (j.running) {
    S.job = j;
    pollJob(done);
  } else if (mine && j.finished && kept && !kept.seen) {
    // Said before, but not dismissed yet: only put it back in its place.
    if (kept.over) S.arc.done = { j, req: kept.req, single: kept.single };
    else done(j);
    paint();
  }
}

function jobError(j) {
  if (!j || !j.error) return null;
  try {
    const e = JSON.parse(j.error);
    if (e.path_gone) return { pathGone: e.path_gone };
  } catch {}
  return { msg: j.error };
}

/** Backup locations that failed in a sync, as text. "" if none did. */
const syncErrors = (reps) => (reps || []).filter((r) => r.error).map((r) => `${r.destination}: ${r.error}`).join(L("；", "; "));

function backupDone(j, first) {
  if (j.error) return toast(L("备份出错：", "Backup failed: ") + j.error, "err");
  const { backup: b = {}, sync } = j.result || {};
  const bad = syncErrors(sync);
  if (bad) return toast(L("已在本机备份，但没能同步：", "Backed up on this computer, but not synced: ") + bad, "err");
  const failed = b.failed || [];
  if (failed.length) return toast(L(`${n(failed.length)} 个会话没能备份：${failed[0][1]}`, `${sessionsN(failed.length)} could not be backed up: ${failed[0][1]}`), "err");
  if (first) return toast(L("第一次加密备份完成", "First encrypted backup done"), "ok");
  toast(b.snapshots
    ? (b.new_bytes > 0
        ? L(`已备份 ${n(b.snapshots)} 个有更新的会话，新增 ${bytes(b.new_bytes)}`, `Backed up ${enPl(b.snapshots, "changed session")} (${bytes(b.new_bytes)} new)`)
        : L(`已备份 ${n(b.snapshots)} 个有更新的会话`, `Backed up ${enPl(b.snapshots, "changed session")}`))
    : L("所有备份均已是最新", "Everything is up to date"), "ok");
}

/** Text for screen readers only; what is on screen says the same. */
function announce(text) {
  if (!announce.el) document.body.append((announce.el = h("div", { class: "sr", "aria-live": "polite" })));
  announce.el.textContent = "";
  setTimeout(() => { announce.el.textContent = text; }, 60);
}

// ------------------------------------------------- recovery key & backup passphrase
/**
 * Shows the recovery key. With `then` it stands in the way of something: once
 * the user says the key is saved, that goes on.
 */
async function recoveryKeyDialog(then) {
  let k;
  try {
    k = await api("/api/key");
  } catch (e) {
    toast(L("读不到恢复密钥：", "Couldn't get the recovery key: ") + e.message, "err");
    return;
  }
  const unsaved = !k.saved;
  let ctl;
  const err = h("p", { class: "dlg-err", role: "alert", hidden: true });
  const okB = h("button", {
    type: "button",
    class: "btn",
    id: "key-ok",
    disabled: unsaved,
    "data-dlg-ok": "1",
    onclick: async () => {
      if (!unsaved) return ctl.close(true);
      okB.disabled = true;
      err.hidden = true;
      try {
        await api("/api/key/saved", { body: {} });
        if (S.ov) S.ov.recovery_key_saved = true;
        ctl.close(true);
      } catch (e) {
        err.textContent = e.message;
        err.hidden = false;
        okB.disabled = false;
      }
    },
  }, unsaved ? (then ? L("继续", "Continue") : L("确认", "Confirm")) : L("完成", "Done"));
  const tick = h("input", { type: "checkbox", id: "key-saved", onchange: () => { okB.disabled = !tick.checked; } });
  const copyB = h("button", { type: "button", class: "btn ghost", id: "key-copy", onclick: () => copy(k.key.replace(/\s+/g, ""), L("恢复密钥已复制", "Recovery key copied")) }, L("复制", "Copy"));
  const dlg = h("div", { class: "dialog key-dlg", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
    h("h2", { id: "dlg-title" }, then ? L("先保存恢复密钥", "Save your recovery key first") : L("恢复密钥", "Recovery key")),
    h("p", {}, then
      ? L("归档会移除原文件，之后只剩加密副本。万一这台电脑坏了或丢了，要靠这把密钥打开它们。请把它存到别处，比如密码管理器。",
          "Archiving removes the original files and leaves encrypted copies. If this computer breaks or gets lost, this key is what opens them. Keep it somewhere else, such as a password manager.")
      : L("有了它，就能在任何电脑上打开你的加密备份。请存到这台电脑以外的地方，也不要给别人看。",
          "It opens your encrypted backups on any computer. Keep it somewhere other than this computer, and don't share it.")),
    h("div", { class: "keybox", id: "key-text" }, k.key),
    h("div", { class: "actions start" },
      copyB,
      h("a", { class: "btn ghost", id: "key-file", href: "/api/key/file", download: "hibernut-recovery-key.txt" }, L("存为文件", "Save to a file"))),
    unsaved ? h("label", { class: "check wrap" }, tick, h("span", {}, L("我已保存", "I've saved it"))) : null,
    err,
    h("div", { class: "actions" },
      unsaved ? h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, then ? L("取消", "Cancel") : L("以后再说", "Not now")) : null,
      okB));
  ctl = openModal(dlg, (ok) => {
    if (!ok) { if (then) toast(L("没有归档。保存恢复密钥后才能归档。", "Nothing was archived. Save the recovery key first."), "info"); return; }
    if (then) then();
    else if (unsaved) refresh();
  });
  (unsaved ? copyB : okB).focus({ preventScroll: true });
}

/**
 * Asks for the backup passphrase: twice for a new one, once for that of backups
 * which are there already. Stays open until `send(passphrase)` works.
 * Resolves to its answer, or to null if the user gave up.
 */
function passphraseDialog({ code, place, change, send }) {
  return new Promise((resolve) => {
    let ctl, answer = null, pending = null;
    let twice = code !== "passphrase_existing" && code !== "passphrase_wrong";
    const kind = () => (change ? "new-password" : twice ? "new-password" : "current-password");
    const show = h("input", { type: "checkbox", id: "pass-show", onchange: () => { for (const i of [one, two]) i.type = show.checked ? "text" : "password"; } });
    const enter = (e) => { if (e.key === "Enter" && !e.isComposing) { e.preventDefault(); submit(); } };
    const one = h("input", { type: "password", id: "pass-1", autocomplete: kind(), "aria-describedby": "pass-err", onkeydown: enter });
    const two = h("input", { type: "password", id: "pass-2", autocomplete: "new-password", "aria-describedby": "pass-err", onkeydown: enter });
    const title = h("h2", { id: "dlg-title" });
    const text = h("p", {});
    const second = h("label", { class: "field" }, L("再输入一次", "Enter it again"), two);
    const err = h("p", { class: "dlg-err", id: "pass-err", role: "alert", hidden: true });
    const okB = h("button", { type: "button", class: "btn", id: "pass-ok", "data-dlg-ok": "1", onclick: () => submit() });
    const say = (msg, where) => {
      err.textContent = msg;
      err.hidden = !msg;
      if (where) { where.focus({ preventScroll: true }); where.select(); }
    };
    const label = () => (change ? L("更新密码", "Update passphrase") : twice ? L("设置并添加", "Set and add") : L("连接", "Connect"));
    const draw = () => {
      const what = L("以后在另一台电脑上打开这些备份要用到它。hibernut 不保存也找不回这个密码：忘了的话，只能用恢复密钥打开。",
        "You will need it to open these backups on another computer. hibernut can't look it up for you: if you forget it, only the recovery key opens them.");
      title.textContent = change ? change : twice ? L("设置备份密码", "Set a backup passphrase") : L("输入备份密码", "Enter the backup passphrase");
      text.textContent = change
        ? L("已有的备份不用重传，已经连上的电脑也不受影响。", "Your backups don't have to be uploaded again, and computers already connected stay connected. ") + what
        : twice ? what
          : L(`「${place}」里已经有备份了。输入当时设置的备份密码，这台电脑就能使用它们。`, `There are backups in “${place}” already. Enter the passphrase they were set up with to use them on this computer.`);
      one.autocomplete = kind();
      second.hidden = !twice;
      okB.textContent = label();
    };
    const submit = async () => {
      if (pending) return;
      const pass = one.value;
      if (twice && [...pass].length < 8) return say(L("至少要 8 个字符。", "Use at least 8 characters."), one);
      if (!pass) return say(L("请输入备份密码。", "Enter the backup passphrase."), one);
      if (twice && pass !== two.value) return say(L("两次输入的不一样。", "The two don't match."), two);
      say("");
      okB.disabled = true;
      okB.textContent = L("请稍等…", "One moment…");
      try {
        pending = send(pass);
        answer = await pending;
        ctl.close(true);
        return;
      } catch (e) {
        pending = null;
        if (e.code === "passphrase_existing") twice = false;
        if (e.code === "passphrase_new") twice = true;
        draw();
        say(e.code === "passphrase_wrong"
          ? L("备份密码不对，没有做任何改动。请再试一次。", "That passphrase is not the right one. Nothing was changed. Try again.")
          : locationError(e), one);
      }
      okB.disabled = false;
    };
    draw();
    const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
      title, text,
      h("label", { class: "field" }, L("备份密码", "Backup passphrase"), one),
      second,
      h("label", { class: "check" }, show, h("span", {}, L("显示密码", "Show passphrase"))),
      err,
      h("div", { class: "actions" },
        h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("取消", "Cancel")),
        okB));
    // Closed while it was being sent: it may still work, so wait for the answer.
    ctl = openModal(dlg, () => (answer || !pending ? resolve(answer) : pending.then(resolve, () => resolve(null))));
    one.focus({ preventScroll: true });
  });
}

// ------------------------------------------------------------------ Unified 4-State Memory Status Derivation
function deriveMemoryViewState(st, j, fallbackSessions) {
  const totalSess = (st && st.total_sessions) || fallbackSessions || 0;
  const idxSess = st ? Math.min(totalSess || st.indexed_sessions || 0, st.indexed_sessions || 0) : totalSess;
  const chunks = st ? (st.total_chunks ?? st.indexed_chunks ?? 0) : 0;
  const embChunks = st ? (st.embedded_chunks ?? 0) : 0;
  const modelReady = Boolean(st && st.model_ready);
  const busy = Boolean(j && j.running);
  const memJob = busy && (
    (typeof j.kind === "string" && j.kind.startsWith("memory-")) ||
    ["download", "model", "embed", "memory", "backfill"].includes(j.stage)
  );
  const downloading = busy && (
    j.stage === "download" ||
    j.stage === "model" ||
    (j.kind === "memory-enable" && !modelReady && j.stage !== "embed")
  );
  const rawPending = st && st.pending_sessions != null ? st.pending_sessions : Math.max(0, totalSess - idxSess);
  let embeddedSess = 0;
  if (modelReady) {
    if (st && st.embedded_sessions != null) {
      embeddedSess = Math.min(totalSess, st.embedded_sessions);
    } else {
      embeddedSess = Math.max(0, totalSess - rawPending);
    }
    if (busy && j.stage === "embed" && j.total > 0 && j.total <= totalSess) {
      const batchStart = Math.max(0, totalSess - j.total);
      embeddedSess = Math.min(totalSess, Math.max(embeddedSess, batchStart + (j.done || 0)));
    }
  }
  const vectorPending = modelReady ? Math.max(rawPending, Math.max(0, totalSess - embeddedSess)) : 0;
  const embedding = modelReady && !downloading && (Boolean(st && st.backfill_running) || memJob);
  const fullTextIndexing = !modelReady && !downloading && idxSess < totalSess && (Boolean(st && st.backfill_running) || (busy && j.stage === "index"));

  return {
    st,
    busy,
    modelReady,
    downloading,
    fullTextIndexing,
    embedding,
    totalSess,
    idxSess,
    embeddedSess,
    vectorPending,
    chunks,
    embChunks,
    dlDone: downloading ? (j.done || 0) : 0,
    dlTotal: downloading ? (j.total || 0) : 0,
  };
}

// ------------------------------------------------------------------ chrome
function paintChrome() {
  document.documentElement.lang = S.lang === "zh" ? "zh-CN" : "en";
  const names = {
    home: L("概览", "Overview"),
    find: L("查找", "Find"),
    usage: L("用量", "Usage"),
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
      h("span", {}, L(`新版本 ${up.latest} 可用`, `hibernut ${up.latest} available`)),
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
    if (j.kind === "update") {
      txt.textContent = L("正在下载更新", "Downloading update") + (j.total > 0 ? ` ${Math.round((j.done / j.total) * 100)}%` : "…");
      return;
    }
    if (j.stage === "download" || j.stage === "model" || (j.kind === "memory-enable" && !(S.mem.status && S.mem.status.model_ready) && j.stage !== "embed")) {
      txt.textContent = j.total > 10000
        ? L(`下载模型 ${bytes(j.done).replace(/ [A-Z]+$/, "")} / ${bytes(j.total)}`, `Model ${bytes(j.done).replace(/ [A-Z]+$/, "")} / ${bytes(j.total)}`)
        : L("正在下载语义模型…", "Downloading model…");
      return;
    }
    const names = {
      backup: L("正在备份", "Backing up"),
      archive: L("正在归档", "Archiving"),
      wake: L("正在恢复", "Restoring"),
      restore: L("正在恢复", "Restoring"),
      sync: L("正在同步", "Syncing"),
      prune: L("正在清理", "Pruning"),
      verify: L("正在校验", "Verifying"),
      request: L("正在执行", "Working"),
      scan: L("正在扫描", "Scanning"),
      usage: L("正在统计用量", "Counting tokens"),
      upload: L("正在上传", "Uploading"),
      download: L("正在下载", "Downloading"),
      delete: L("正在删除", "Deleting"),
      embed: L("正在建立语义索引", "Building semantic index"),
      index: L("正在建立全文索引", "Indexing sessions"),
      "memory-enable": L("正在建立语义索引", "Building semantic index"),
      "memory-backfill": L("正在建立记忆索引", "Indexing sessions"),
      "memory-rebuild": L("正在重建记忆索引", "Rebuilding index"),
      memory: L("正在建立记忆索引", "Indexing sessions"),
      backfill: L("正在建立记忆索引", "Indexing sessions"),
    };
    const label = (["delete", "restore", "wake"].includes(j.kind) ? names[j.kind] : names[j.stage] || names[j.kind]) || L("正在处理", "Working");
    txt.textContent = j.total > 0 ? `${label} ${j.done} / ${j.total}` : label + "…";
  } else if (o && o.scanning && o.scanning.running) {
    dot.className = "dot orange";
    if (o.scanning.stage === "usage") {
      txt.textContent = L("正在统计用量", "Counting tokens") + (o.scanning.total > 0 ? ` ${o.scanning.done} / ${o.scanning.total}` : "…");
    } else {
      txt.textContent = o.scanning.total > 0
        ? L(`正在扫描会话 ${o.scanning.done} / ${o.scanning.total}`, `Scanning sessions ${o.scanning.done} / ${o.scanning.total}`)
        : L("正在扫描会话…", "Scanning sessions…");
    }
  } else if (S.mem.status && S.mem.status.backfill_running) {
    dot.className = "dot orange";
    const mv = deriveMemoryViewState(S.mem.status, S.job, o && o.sessions);
    const done = mv.modelReady ? mv.embeddedSess : mv.idxSess;
    txt.textContent = mv.totalSess > 0
      ? L(`建立语义索引 ${done} / ${mv.totalSess}`, `Indexing ${done} / ${mv.totalSess}`)
      : L("正在建立索引…", "Indexing…");
  } else if (o && o.paused) {
    dot.className = "dot gray";
    txt.textContent = L("自动归档已暂停", "Auto-archive paused");
  } else if (o && o.destinations && o.destinations.length) {
    const err = o.destinations.find((d) => d.error);
    dot.className = err ? "dot red" : o.last_backup ? "dot" : "dot gray";
    txt.textContent = err
      ? L(`${err.name} 同步出错`, `${err.name} sync error`)
      : o.last_backup
        ? L(`已备份 · ${ago(o.last_backup)}`, `Backed up · ${ago(o.last_backup)}`)
        : L("备份已就绪", "Backup ready");
  } else if (o) {
    const { autoOn, needsKey } = overviewMetrics(o);
    const runs = Boolean(o.scheduler && o.scheduler.running) && !needsKey;
    dot.className = autoOn ? (runs ? "dot" : "dot orange") : "dot gray";
    txt.textContent = isOnboardingNeeded(o)
      ? L("等你选择如何归档", "Waiting for your choice")
      : autoOn
        ? (runs ? L("自动归档已开启", "Auto-archive on") : needsKey ? L("自动归档还没有开始", "Auto-archive hasn't started") : L("自动归档没有在运行", "Auto-archive isn't running"))
        : L("只手动归档", "Manual archive only");
  }
}

// --------------------------------------------------------------- Overview
function ensureVolumesLoaded() {
  if (S.volumes !== null) return;
  S.volumes = [];
  api("/api/volumes").then((vs) => {
    S.volumes = Array.isArray(vs) ? vs : [];
    if (S.page === "home" && S.ov && isOnboardingNeeded(S.ov)) paint();
  }).catch(() => {});
}

const isOnboardingNeeded = (o) => Boolean(o && o.onboarding_needed);

/** 中文 / English, saved and applied at once. */
function languageSeg(id) {
  const set = async (lang) => {
    if (S.lang === lang) return;
    try {
      await api("/api/settings", { body: { key: "language", value: lang } });
      S.lang = lang;
      if (S.settings) S.settings.language = lang;
      paint();
      refresh();
    } catch (e) { toast(e.message, "err"); }
  };
  return h("div", { class: "seg segs", id, "data-seg": id, role: "group", "aria-label": "语言 / Language" },
    [["zh", "中文"], ["en", "English"]].map(([v, l]) => h("button", {
      type: "button",
      lang: v === "zh" ? "zh-CN" : "en",
      class: S.lang === v ? "on" : "",
      id: `${id}-${v}`,
      "aria-pressed": String(S.lang === v),
      onclick: () => set(v),
    }, l)));
}

async function finishOnboarding() {
  const w = S.onb;
  if (!w.choice || w.busy) return;
  // Filled in but never added: going on would drop it without a word.
  if (S.addDest && Object.values(S.destDraft).some((v) => String(v).trim())) {
    w.error = L("备份位置还没有添加。请先点「测试并添加」，或者取消它。", "The backup location hasn't been added yet. Click “Test and add” first, or cancel it.");
    paint();
    return;
  }
  w.busy = true;
  w.error = "";
  paint();
  try {
    await api("/api/settings", { body: { key: "auto_archive_days", value: w.choice === "auto" ? 30 : null } });
    if (S.ov) S.ov.onboarding_needed = false;
    S.addDest = "";
    S.destDraft = {};
  } catch (e) {
    w.error = L("没能保存这个选择：", "Couldn't save your choice: ") + e.message;
  }
  w.busy = false;
  await refresh();
}

async function pickLocation(e) {
  const btn = e.currentTarget;
  btn.disabled = true;
  let path = "";
  try { path = (await api("/api/pick-folder", { body: {} })).path || ""; } catch {}
  btn.disabled = false;
  if (path) return addFolder(path);
  // No picker here, or it was closed: a path can be typed too.
  S.addDest = "folder";
  paint();
  if ($("dest-path")) $("dest-path").focus({ preventScroll: true });
}

/** From the first screen: one click, and the form only if that didn't work. */
async function addFolder(path, name) {
  S.onb.adding = true;
  paint();
  try {
    const r = await addLocation({ type: "folder", path, name: name || null }, name || projName(path));
    if (r) locationAdded(r);
  } catch (e) {
    S.addDest = "folder";
    S.destDraft = { path, name: name || "" };
    S.destError = locationError(e);
  }
  S.onb.adding = false;
  paint();
}

/** The first screen: language, what happens to old sessions, and maybe a backup location. */
function onboardingPage(o) {
  ensureVolumesLoaded();
  const w = S.onb;
  const busy = w.busy || w.adding;
  const scanning = o.scanning && o.scanning.running;
  const found = o.here > 0
    ? L(`在这台电脑上找到 ${n(o.here)} 个会话，共 ${bytes(o.local_bytes || 0)}。`, `Found ${sessionsN(o.here)} on this computer, ${bytes(o.local_bytes || 0)} in all. `)
    : scanning
      ? L("正在查找这台电脑上的会话…", "Looking for sessions on this computer… ")
      : L("还没有找到会话。用过 Claude Code、Codex 或 Antigravity 之后，会话会自动出现在这里。", "No sessions found yet. They show up here once you use Claude Code, Codex, or Antigravity. ");
  const option = (id, title, sub) => h("label", { class: "choice" + (w.choice === id ? " on" : "") },
    h("input", {
      type: "radio",
      name: "old-sessions",
      id: "choose-" + id,
      value: id,
      checked: w.choice === id,
      disabled: w.busy,
      onchange: () => { w.choice = id; w.error = ""; paint(); },
    }),
    h("span", { class: "grow" }, h("span", { class: "t" }, title), h("span", { class: "sub" }, sub)));

  const dests = o.destinations || [];
  const places = dests.map((d) => h("p", { class: "place" }, IC.ok(),
    h("span", {}, L(`已添加「${d.name}」。`, `Added “${d.name}”. `),
      d.error ? L("同步出错：", "Sync problem: ") + d.error : L("归档的会话会先在本机加密，再存到那里。", "Archived sessions are encrypted here first, then stored there."))));

  return h("section", { class: "card onboard-card", id: "onboarding-card", "aria-labelledby": "onboard-title" },
    h("div", { class: "onboard-top" },
      h("h2", { id: "onboard-title" }, L("开始使用 hibernut", "Set up hibernut")),
      languageSeg("onboard-lang")),
    h("p", { class: "onboard-text" }, found, L("在你选好之前，不会归档任何会话。", "Nothing is archived until you choose.")),
    h("div", { class: "onboard-part", role: "radiogroup", "aria-labelledby": "onboard-q1" },
      h("h3", { id: "onboard-q1" }, L("旧会话怎么处理？", "What should happen to old sessions?")),
      option("manual", L("只手动归档", "Manual archive only"),
        L("hibernut 不会自己归档会话，由你挑选。", "hibernut never archives by itself. You pick the sessions.")),
      option("auto", L("自动归档超过 30 天未修改的会话", "Auto-archive sessions not modified for 30+ days"),
        L("每个会话先备份并校验，再移除原文件。归档后仍能搜索，随时可以恢复。", "Each one is backed up and checked before its original is removed. It stays searchable, and you can restore it anytime.")),
      h("p", { class: "onboard-note" }, AGE_RULE())),
    h("div", { class: "onboard-part" },
      h("h3", {}, L("备份位置（可选）", "Backup location (optional)")),
      dests.length ? places : h("p", { class: "onboard-note" },
        L("无需外置盘：本机加密压缩，可离线恢复，但没有异地副本", "No external drive needed: encrypted local compression, restorable offline, no off-device copy")),
      S.addDest
        ? destForm()
        : h("div", { class: "onboard-acts" },
            (dests.length ? [] : S.volumes || []).map((v) => h("button", {
              type: "button",
              class: "btn ghost",
              "data-tip": v.path,
              disabled: busy,
              onclick: () => addFolder(v.path.replace(/\/+$/, "") + "/hibernut", v.name),
            }, IC.drive(), v.name)),
            h("button", { type: "button", class: "btn ghost", id: "onboarding-pick", disabled: busy, onclick: pickLocation }, L("选择文件夹…", "Choose folder…")),
            h("button", { type: "button", class: "btn quiet", id: "onboarding-other", disabled: busy, onclick: () => { S.addDest = "webdav"; paint(); } }, L("WebDAV / 对象存储…", "WebDAV / object storage…")),
            w.adding ? h("span", { class: "spin", role: "status", "aria-label": L("正在添加…", "Adding…") }) : null)),
    h("div", { class: "onboard-foot" },
      h("button", { type: "button", class: "btn lg", id: "onboarding-done", disabled: !w.choice || busy, onclick: finishOnboarding }, L("开始使用", "Get started")),
      h("span", { class: w.error ? "onboard-note bad" : "onboard-note", role: w.error ? "alert" : null },
        w.error || (w.choice ? L("以后可以在设置里更改。", "You can change this later in Settings.") : L("请先选择旧会话的处理方式。", "First choose what happens to old sessions.")))));
}

/** What "old" means. The same sentence wherever an age decides. */
const AGE_RULE = () => L("天数从会话文件最后一次修改算起，只是查看不会重新计时。", "Age counts from when the session file was last modified. Viewing a session doesn't reset it.");

function overviewMetrics(o) {
  return {
    putAway: o.put_away_sessions ?? 0,
    freed: o.freed_bytes ?? 0,
    ready: o.put_away_ready_sessions ?? 0,
    readyFreed: o.put_away_ready_freed ?? 0,
    autoOn: Boolean(o.auto_put_away_enabled) && !o.onboarding_needed,
    needsKey: o.recovery_key_saved === false || (o.scheduler || {}).reason === KEY_UNSAVED,
    autoDays: o.auto_put_away_days || 30,
    oldDays: o.archive_days || 30,
    onHand: o.here ?? 0,
  };
}

function butlerReportCard(o) {
  const m = overviewMetrics(o);
  const sc = o.scheduler || {};
  const here = L(`本机现有 ${n(m.onHand)} 个活跃会话（${bytes(o.local_bytes || 0)}）`, `${sessionsN(m.onHand)} active on this computer (${bytes(o.local_bytes || 0)})`);
  const scanning = o.scanning && o.scanning.running;

  const headline = m.putAway > 0
    ? L(`当前已归档 ${n(m.putAway)} 个会话`, `${enPl(m.putAway, "archived session")}`) + (m.freed > 0 ? L(`，释放 ${bytes(m.freed)}`, `, ${bytes(m.freed)} freed`) : "")
    : m.onHand > 0
      ? L("还没有归档会话", "No archived sessions yet")
      : scanning ? L("正在查找会话…", "Looking for sessions…") : L("这台电脑上还没有会话", "No sessions on this computer yet");
  const subline = [
    m.onHand > 0 ? here : null,
    m.putAway > 0
      ? L("已归档的仍可搜索，随时可以恢复", "archived ones stay searchable and can be restored anytime")
      : m.onHand > 0 ? null : L("用过 Claude Code、Codex 或 Antigravity 之后会自动出现", "They show up once you use Claude Code, Codex, or Antigravity"),
    hasDest() ? L(`备份到 ${destName()}`, `backed up to ${destName()}`) : null,
  ].filter(Boolean).join(" · ");

  const stopped = o.paused || !sc.running || m.needsKey;
  const policy = h("button", { type: "button", class: "policy-pill", onclick: () => go("settings") },
    h("span", { class: m.autoOn && !stopped ? "dot" : m.autoOn ? "dot orange" : "dot gray" }),
    !m.autoOn
      ? L("只手动归档", "Manual archive only")
      : o.paused
        ? L("自动归档已暂停", "Auto-archive paused")
        : m.needsKey
          ? L("自动归档还没有开始", "Auto-archive hasn't started")
          : stopped
            ? L("自动归档没有在运行", "Auto-archive isn't running")
            : L(`自动归档已开启 · ${m.autoDays} 天未修改`, `Auto-archive on · not modified for ${m.autoDays}+ days`));

  const ready = m.ready > 0
    ? h("div", { class: "butler-ready" },
        h("span", { class: "butler-ready-info" },
          L(`${n(m.ready)} 个会话超过 ${m.oldDays} 天未修改`, `${sessionsN(m.ready)} not modified for ${m.oldDays}+ days`),
          m.readyFreed > 0 ? L(`，归档约可释放 ${bytes(m.readyFreed)}`, `, archiving frees about ${bytes(m.readyFreed)}`) : "",
          h("span", { class: "sub" }, AGE_RULE())),
        h("button", { type: "button", class: "btn", id: "put-away-now", disabled: working(), onclick: () => putAwayOldNow() },
          L("挑选并归档…", "Review and archive…")))
    : m.onHand > 0
      ? h("p", { class: "butler-note" }, L(`没有超过 ${m.oldDays} 天未修改的会话。`, `No sessions have gone ${m.oldDays}+ days without changes. `), AGE_RULE())
      : null;

  return h("section", { class: "card butler-card", id: "butler-report" },
    h("div", { class: "butler-top" },
      h("div", { class: "grow" },
        h("div", { class: "butler-headline" }, headline),
        h("div", { class: "butler-sub" }, subline)),
      policy),
    schedulerNotice(o),
    ready);
}

/** What keeps automatic work from happening, with the way out. Null if nothing does. */
function schedulerNotice(o) {
  const sc = o.scheduler || {};
  const m = overviewMetrics(o);
  if (m.autoOn && !o.paused && m.needsKey) {
    return h("div", { class: "notice" }, IC.warn(),
      h("span", {}, L("自动归档要等你保存恢复密钥后才会开始。", "Auto-archive starts once you have saved your recovery key.")),
      h("button", { type: "button", class: "btn sm", id: "save-key-now", onclick: () => recoveryKeyDialog() }, L("保存恢复密钥…", "Save recovery key…")));
  }
  if ((m.autoOn || (hasDest() && !o.onboarding_needed)) && !sc.running) {
    return h("div", { class: "notice" }, IC.info(), h("span", {}, schedulerStart()));
  }
  if (sc.last_error) {
    return h("div", { class: "notice" }, IC.warn(),
      h("span", { class: "selectable" }, L(`上次后台检查（${ago(sc.last_error_at)}）出错：`, `The last background check (${ago(sc.last_error_at)}) had a problem: `), sc.last_error),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => go("settings") }, L("去设置", "Settings")));
  }
  return null;
}

const schedulerStart = () => [
  L("后台没有运行，不会自动备份或归档。打开 hibernut 桌面应用，或在终端运行 ", "Nothing runs in the background, so there is no automatic backup or archiving. Open the hibernut desktop app, or run "),
  h("code", { class: "cmd" }, "hibernut service install"),
  L("。", " in a terminal."),
];

// ------------------------------------------------------------- archiving
/** With the year: these are old. */
function fullTime(ms) {
  if (!ms) return "—";
  return `${new Date(ms).getFullYear()}-${when(ms)}`;
}
const clock = (ms) => when(ms).slice(6);
const untitled = () => L("(无标题)", "(untitled)");
const shortId = (id) => String(id || "").slice(0, 8);

const ARCHIVE_NOTE = "hibernut.archive";
/** What was asked for, so that a reload can still offer to retry it. */
function keepArchive(v) {
  try { sessionStorage.setItem(ARCHIVE_NOTE, JSON.stringify(v)); } catch {}
}
function keptArchive() {
  try { return JSON.parse(sessionStorage.getItem(ARCHIVE_NOTE)); } catch { return null; }
}

/** Where archived sessions will be, in one sentence, from an archive preview. */
function archivePlace(p) {
  if (p.effective_mode === "move") {
    return L(`加密存到「${p.destination}」，本机不再保留副本。恢复时要能连上它。`, `Encrypted and stored in “${p.destination}”, with no copy left on this computer. Restoring needs that location.`);
  }
  return hasDest()
    ? L(`加密压缩后留在本机，并同步到「${destName()}」。`, `Encrypted and compressed on this computer, and synced to “${destName()}”.`)
    : L("加密压缩后留在本机，可离线恢复，没有异地副本。", "Encrypted and compressed on this computer. Restorable offline, no off-device copy.");
}

/** Why it may not work, seen before it starts. */
function archiveWarnings(p) {
  const out = [];
  const largest = Math.max(0, ...p.items.map((i) => i.size || 0));
  if ((p.not_connected || []).length) {
    const names = p.not_connected.join(L("、", ", "));
    out.push(L(`现在连不上「${names}」。先接好硬盘或检查网络，不然这次归档不会成功。`, `“${names}” can't be reached right now. Connect the drive or check the network first, or archiving will fail.`));
  }
  if (p.free_bytes != null && p.free_bytes < largest + 68e6) {
    out.push(L(`这台电脑只剩 ${bytes(p.free_bytes)} 可用。归档要先写好副本才会移除原文件，空间可能不够，请先清理一些。`,
      `This computer has only ${bytes(p.free_bytes)} free. Archiving writes a copy before it removes an original, so clear some space first.`));
  }
  return out.map((t) => h("div", { class: "notice" }, IC.warn(), h("span", {}, t)));
}

/** Codes of ArchiveItem in words: a heading for all with that code. */
function archiveReason(code, count, items, r) {
  // Without a count it is about one session that is named already.
  const say = (zh, en) => (count ? L(`${n(count)} 个会话：${zh}`, `${sessionsN(count)}: ${en}`) : L(zh, en[0].toUpperCase() + en.slice(1)));
  const where = destName();
  const full = (r.sync || []).filter((s) => s.code === "disk_full").map((s) => s.destination).join(L("、", ", "));
  switch (code) {
    case "disk_full": return full
      ? say(`备份位置「${full}」空间不够。在那里清出空间，或在设置里换一个位置，再重试。`, `the backup location “${full}” is full. Free up space there or use another location, then retry.`)
      : say(`这台电脑的磁盘空间不够${S.ov && S.ov.free_bytes ? `（只剩 ${bytes(S.ov.free_bytes)}）` : ""}。归档要先写好副本才会移除原文件。清空废纸篓或删掉一些大文件，再重试。`,
          `this computer's disk is full${S.ov && S.ov.free_bytes ? ` (${bytes(S.ov.free_bytes)} left)` : ""}. Archiving writes a copy before it removes an original. Empty the trash or delete some large files, then retry.`);
    case "destination_unreachable": return say(`连不上备份位置「${where}」。接好硬盘或检查网络，再重试。`, `the backup location “${where}” can't be reached. Connect the drive or check the network, then retry.`);
    case "verify_failed": return say(`备份没有通过校验，所以没有移除原文件。请重试；还不行的话，在设置里运行完整校验。`, `the backup didn't pass its check, so the originals were kept. Retry, and if it fails again run Verify in Settings.`);
    case "changed_meanwhile": return say(`归档时会话有变化，所以没有动。可以重试。`, `changed while being archived, so left as it was. You can retry.`);
    case "in_use": return say(`正在使用，没有动。用完半小时后可以归档。`, `in use, so left alone. Can be archived half an hour after the last change.`);
    case "grace": {
      const until = Math.max(0, ...items.map((i) => i.protected_until || 0));
      return until
        ? say(`刚恢复过，${clock(until)} 之前不会归档。`, `just restored, so protected until ${clock(until)}.`)
        : say(`刚恢复过，暂时不归档。`, `just restored, so left alone for now.`);
    }
    case "not_old": return say(`挑选之后又用过，没有动。`, `used since you picked it, so left alone.`);
    case "already_archived": return say(`已经归档过了。`, `already archived.`);
    case "not_here": return say(`不在这台电脑上。`, `not on this computer.`);
    case "not_found": return say(`找不到了。`, `can't be found any more.`);
    default: return say(`没能归档。`, `could not be archived.`);
  }
}

function archiveGroups(items, r, single) {
  const by = new Map();
  for (const i of items) {
    // Errors without a code of their own differ, so each kind is told apart.
    const id = i.code === "other" ? "other\n" + i.reason : i.code;
    if (!by.has(id)) by.set(id, []);
    by.get(id).push(i);
  }
  return [...by.values()].map((list) => {
    const code = list[0].code;
    const names = h("ul", {}, list.map((i) => h("li", {}, h("span", {}, i.title || untitled()), " ", h("span", { class: "mono" }, shortId(i.id)))));
    return h("div", { class: "why" },
      h("p", {}, archiveReason(code, single ? 0 : list.length, list, r), code === "other" && list[0].reason ? h("span", { class: "why-detail" }, list[0].reason) : null),
      list.length > 5 ? h("details", {}, h("summary", {}, L("看看是哪些", "Show which")), names) : names);
  });
}

/** What came of archiving: {tone, title, body}. For the card, and for the dialog about a single one. */
function archiveOutcome(j, req, single) {
  // Out of the compressed copies here, not out of a tool's folder.
  const moved = req && req.mode === "move";
  const r = j.result || {};
  const failed = r.failed || [];
  const skipped = [...(r.skipped_in_use || []), ...(r.skipped_grace || []), ...(r.skipped || [])];
  const count = (r.archived || []).length;
  const tone = j.error || (failed.length && !count) ? "err" : failed.length || r.sync_error ? "warn" : count ? "ok" : "info";
  const title = j.error
    ? L("归档没有完成", "Archiving didn't finish")
    : count
      ? (moved ? L(`已移走 ${n(count)} 个会话`, `Moved ${sessionsN(count)}`) : L(`已归档 ${n(count)} 个会话`, `Archived ${sessionsN(count)}`)) + (r.freed > 0 ? L(`，释放 ${bytes(r.freed)}`, `, ${bytes(r.freed)} freed`) : "")
      : failed.length
        ? L(`${n(failed.length)} 个会话都没能归档`, failed.length === 1 ? "The session could not be archived" : `None of the ${n(failed.length)} sessions could be archived`)
        : skipped.length
          ? L("没有归档任何会话", "Nothing was archived")
          : L("没有需要归档的旧会话", "No old sessions to archive");
  const body = [
    failed.length || skipped.length ? h("p", { class: "tally" }, L(`已归档 ${n(count)} · 跳过 ${n(skipped.length)} · 失败 ${n(failed.length)}`, `${n(count)} archived · ${n(skipped.length)} skipped · ${n(failed.length)} failed`)) : null,
    j.error ? h("p", { class: "selectable" }, j.error) : null,
    archiveGroups(failed, r, single),
    failed.length ? h("p", { class: "muted" }, single
      ? L("原文件还在原处。", "Its original file is still where it was.")
      : L("没归档成的会话，原文件都还在原处。", "Sessions that failed still have their original files where they were.")) : null,
    archiveGroups(skipped, r, single),
    // Moving out needs the sync; then the failures above say it already.
    r.sync_error && (count || r.mode !== "move")
      ? h("div", { class: "why" }, h("p", {},
          count
            ? L("归档已经完成，但没能同步到备份位置。下次同步会再试。", "Archiving worked, but syncing to the backup location didn't. The next sync tries again.")
            : L("另外，没能同步到备份位置。下次同步会再试。", "Syncing to the backup location didn't work either. The next sync tries again."),
          h("span", { class: "why-detail" }, r.sync_error)))
      : null,
  ].flat().filter(Boolean);
  return { tone, title, body, failed, skipped, count, sync: r.sync_error };
}

function retryButton(done, before) {
  const { j, req, single } = done;
  const failed = (j.result && j.result.failed) || [];
  const again = j.error ? req : failed.length ? { ...(req || { batch: true }), keys: failed.map((f) => f.key) } : null;
  if (!again) return null;
  return h("button", {
    type: "button",
    class: "btn",
    id: "archive-retry",
    disabled: working(),
    onclick: () => { if (before) before(); startArchive(again, single); },
  }, failed.length > 1 ? L(`重试这 ${n(failed.length)} 个`, `Retry these ${n(failed.length)}`) : L("重试", "Retry"));
}

async function startArchive(req, single) {
  if (working()) return;
  S.arc.starting = true;
  S.arc.done = null;
  S.arc.step = "";
  paintArchiveRun(true);
  try {
    await api("/api/archive", { body: req });
  } catch (e) {
    S.arc.starting = false;
    paintArchiveRun(true);
    if (e.code === KEY_UNSAVED) recoveryKeyDialog(() => startArchive(req, single));
    else {
      toast(L("没能开始归档：", "Couldn't start archiving: ") + e.message, "err");
      if (e.status === 409) pollJob();
    }
    return;
  }
  keepArchive({ req, single });
  S.job = { running: true, kind: "archive", steps: [], stage: "scan", done: 0, total: 0 };
  S.arc.starting = false;
  pollJob((j) => archiveDone(j, req, single));
}

function archiveDone(j, req, single) {
  if (j.code === KEY_UNSAVED && req) {
    recoveryKeyDialog(() => startArchive(req, single));
    return;
  }
  keepArchive({ req, single, over: true, seen: Boolean(single) });
  const res = j.result || {};
  for (const key of res.archived || []) markRows(key, { state: res.mode === "move" ? "moved" : "archived", is_put_away: true });
  if (S.woken && (res.archived || []).includes(S.woken.key)) S.woken = null;
  const out = archiveOutcome(j, req, single);
  if (single) {
    if (out.count && !out.sync) { toast(out.title, "ok"); return; }
    archiveProblem({ j, req, single }, out);
    return;
  }
  S.arc.done = { j, req, single };
  if (S.page === "home" || S.page === "settings") {
    announce(out.title);
    if (lastFocus) lastFocus = { id: "archive-result" }; // where to go on from, unless the focus is elsewhere by now
  }
  else toast(out.title + (out.tone === "err" || out.tone === "warn" ? L("。详情见概览。", ". Details are in Overview.") : ""), out.tone === "ok" ? "ok" : out.tone === "info" ? "info" : "err");
}

const toneIcon = (tone) => h("span", { class: "tone " + tone }, IC[tone]());

/** One session that wasn't archived, or not synced. */
function archiveProblem(done, out) {
  let ctl;
  const retry = retryButton(done, () => ctl.close(true));
  const okB = h("button", { type: "button", class: retry ? "btn ghost" : "btn", onclick: () => ctl.close(false) }, L("关闭", "Close"));
  ctl = openModal(h("div", { class: "dialog", role: "alertdialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
    h("h2", { id: "dlg-title", class: "with-ic" }, toneIcon(out.tone), out.title),
    h("div", { class: "outcome" }, out.body.filter((x) => !x.classList.contains("tally"))),
    h("div", { class: "actions" }, okB, retry)));
  // The page can't start anything until the job is over; this button can wait for that.
  if (retry) retry.disabled = false;
  (retry || okB).focus({ preventScroll: true });
}

/** Host for the running archive job and what came of it, on Overview and in Settings. */
function archiveRunHost() {
  return h("div", { id: "archive-run" }, archiveRunCard());
}
function paintArchiveRun(find) {
  const host = $("archive-run");
  if (host) host.replaceChildren(...[archiveRunCard()].filter(Boolean));
  for (const id of ["put-away-now", "archive-now", "move-out-now"]) if ($(id)) $(id).disabled = working();
  if (find && S.page === "find") paintFindResults();
}

function archiveRunCard() {
  const j = S.job;
  const running = S.arc.starting || (j && j.running && j.kind === "archive");
  if (running) {
    const steps = (!S.arc.starting && j && j.steps) || [];
    // Checking and removing go session by session, so they are one step on screen.
    const shown = steps.filter((s) => s !== "verify");
    const at = S.arc.step === "verify" ? "archive" : S.arc.step || "scan";
    const names = { scan: L("扫描", "Scan"), backup: L("备份", "Back up"), sync: L("同步", "Sync"), archive: L("校验并归档", "Verify and archive") };
    const now = shown.indexOf(at);
    const exact = j && !S.arc.starting && j.stage === S.arc.step && j.total > 1;
    const share = exact ? Math.min(1, j.done / j.total) : 0;
    const pct = shown.length ? Math.round(((Math.max(0, now) + share) / shown.length) * 100) : 0;
    return h("section", { class: "card run-card", "aria-label": L("正在归档", "Archiving") },
      h("div", { class: "run-head" }, h("span", { class: "spin" }), h("span", { class: "t" }, L("正在归档…", "Archiving…"))),
      shown.length ? h("ol", { class: "steps" }, shown.map((s, i) => h("li", { class: i < now ? "done" : i === now ? "now" : "", "aria-current": i === now ? "step" : null },
        names[s] || s, i === now && exact ? ` ${n(j.done)} / ${n(j.total)}` : ""))) : null,
      h("div", { class: "bar", role: "progressbar", "aria-label": L("归档进度", "Archiving progress"), "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(pct) }, h("span", { style: `width:${Math.max(3, pct)}%` })));
  }
  const done = S.arc.done;
  if (!done) return null;
  const out = archiveOutcome(done.j, done.req);
  return h("section", { class: "card run-card", id: "archive-result", "data-tone": out.tone, tabindex: "-1", "aria-label": L("归档结果", "Archiving result") },
    h("div", { class: "run-head" },
      toneIcon(out.tone),
      h("span", { class: "t" }, out.title),
      h("button", {
        type: "button",
        class: "icon-btn",
        "aria-label": L("关闭", "Dismiss"),
        onclick: () => { S.arc.done = null; keepArchive({ over: true, seen: true }); paintArchiveRun(); },
      }, IC.close())),
    out.body.length ? h("div", { class: "outcome" }, out.body) : null,
    out.failed.length || out.sync || done.j.error
      ? h("div", { class: "actions" },
          retryButton(done),
          out.sync ? h("button", { type: "button", class: "btn ghost", disabled: working(), onclick: () => runJob("/api/sync", {}, (x) => {
            const bad = x.error || syncErrors(x.result);
            if (!bad) done.j.result.sync_error = null;
            toast(bad || L("已同步", "Synced"), bad ? "err" : "ok");
          }) }, L("立即同步", "Sync now")) : null)
      : null);
}

/**
 * The review drawer: what would be archived, everything ticked, nothing done yet.
 * hibernated: sessions compressed on this computer, to move them to the backup location.
 */
function putAwayOldNow(hibernated) {
  if (working()) return;
  let ctl;
  const move = hibernated === true;
  const body = h("div", { class: "sheet-body" });
  const foot = h("div", { class: "sheet-foot" });
  const panel = h("div", { class: "dialog sheet", role: "dialog", "aria-modal": "true", "aria-labelledby": "sheet-title" },
    h("div", { class: "sheet-head" },
      h("h2", { id: "sheet-title" }, move ? L("移到备份位置", "Move to the backup location") : L("归档旧会话", "Archive old sessions")),
      h("button", { type: "button", class: "icon-btn", id: "sheet-close", "aria-label": L("关闭", "Close"), onclick: () => ctl.close(false) }, IC.close())),
    body, foot);
  ctl = openModal(panel);
  ctl.modal.classList.add("side-sheet");
  panel.querySelector("#sheet-close").focus({ preventScroll: true });
  const load = async () => {
    foot.replaceChildren();
    body.replaceChildren(h("div", { class: "loading" }, h("span", { class: "spin" }), L("正在查看有哪些会话…", "Looking through your sessions…")));
    try {
      fillReview(body, foot, await api("/api/archive/preview", { body: move ? { hibernated: true, mode: "move" } : {} }), move, ctl);
    } catch (e) {
      body.replaceChildren(h("div", { class: "empty" },
        h("span", { class: "ic bad" }, IC.warn()),
        h("span", { class: "h selectable" }, L("没能列出会话：", "Couldn't list the sessions: ") + e.message),
        h("button", { type: "button", class: "btn ghost sm", onclick: load }, L("重试", "Try again"))));
    }
  };
  load();
}

function fillReview(body, foot, p, move, ctl) {
  const picked = new Set(p.items.map((i) => i.key));
  const held = [...(p.skipped_in_use || []), ...(p.skipped_grace || []), ...(p.skipped || [])];
  // Freed space is known for all together; a part gets its share.
  const rate = p.raw > 0 ? p.freed / p.raw : 0;
  const boxes = [];
  const all = h("input", { type: "checkbox", id: "review-all", onchange: () => { for (const b of boxes) b.checked = all.checked; count(); } });
  const total = h("span", { class: "sheet-total", role: "status" });
  const go = h("button", {
    type: "button",
    class: "btn",
    id: "review-go",
    onclick: () => {
      const keys = p.items.map((i) => i.key).filter((k) => picked.has(k));
      if (!keys.length || working()) return;
      ctl.close(true);
      startArchive(move ? { keys, mode: "move" } : { keys, batch: true, older_than_days: p.older_than_days });
    },
  });
  const count = () => {
    picked.clear();
    let sum = 0;
    p.items.forEach((it, i) => { if (boxes[i].checked) { picked.add(it.key); sum += it.size || 0; } });
    const k = picked.size;
    all.checked = k === p.items.length;
    all.indeterminate = k > 0 && k < p.items.length;
    const frees = Math.round(sum * rate);
    total.textContent = k
      ? L(`已选 ${n(k)} / ${n(p.items.length)} 个，共 ${bytes(sum)}`, `${n(k)} of ${n(p.items.length)} selected, ${bytes(sum)}`) + (frees > 0 ? L(`，约可释放 ${bytes(frees)}`, `, frees about ${bytes(frees)}`) : "")
      : L("没有选中会话", "Nothing selected");
    go.disabled = !k;
    go.textContent = move ? L(`移动 ${n(k)} 个会话`, `Move ${sessionsN(k)}`) : L(`归档 ${n(k)} 个会话`, `Archive ${sessionsN(k)}`);
  };
  const row = (it) => {
    const box = h("input", { type: "checkbox", checked: true, value: it.key, onchange: count });
    boxes.push(box);
    return h("label", { class: "pick-row" },
      box,
      brandMark(it.agent, true),
      h("span", { class: "grow" },
        h("span", { class: "t" }, it.title || untitled()),
        h("span", { class: "sub" },
          h("span", { "data-tip": it.project || null }, it.project_name || L("无项目", "no project")),
          h("span", { class: "mono" }, it.short_id),
          h("span", {}, L(`修改于 ${fullTime(it.mtime)}`, `modified ${fullTime(it.mtime)}`)),
          h("span", {}, L((/^[\x21-\x7e]/.test(it.destination) ? "存到 " : "存到") + it.destination, `to ${it.destination.replace(/^This /, "this ")}`)))),
      h("span", { class: "size" }, bytes(it.size)));
  };
  const heldPart = held.length
    ? h("section", { class: "held" },
        h("h3", {}, L(`这次不动（${n(held.length)}）`, `Left alone this time (${n(held.length)})`)),
        h("ul", {}, held.map((i) => h("li", {},
          h("span", { class: "t" }, i.title || untitled(), " ", h("span", { class: "mono muted" }, shortId(i.id))),
          h("span", { class: "muted" }, i.code === "grace" && i.protected_until
            ? L(`刚恢复过，${clock(i.protected_until)} 之前不会归档`, `Just restored, protected until ${clock(i.protected_until)}`)
            : i.code === "in_use" ? L("正在使用", "In use") : i.reason)))))
    : null;

  if (!p.items.length) {
    body.replaceChildren(...[
      h("div", { class: "empty" },
        h("span", { class: "ic" }, IC.ok()),
        h("span", { class: "h" }, move ? L("没有可以移走的会话", "No sessions to move") : L("没有可以归档的旧会话", "No old sessions to archive")),
        move ? null : h("span", {}, L(`超过 ${p.older_than_days} 天未修改的会话会列在这里。`, `Sessions not modified for ${p.older_than_days}+ days are listed here. `), AGE_RULE())),
      heldPart].filter(Boolean));
    foot.replaceChildren(h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("关闭", "Close")));
    return;
  }
  body.replaceChildren(...[
    h("div", { class: "sheet-intro" },
      h("p", {}, move
        ? L(`这些会话已经压缩在本机。移走后只在「${p.destination}」保留加密副本，恢复时要能连上它。`, `These are compressed on this computer. After moving, the only encrypted copy is in “${p.destination}”, and restoring needs that location.`)
        : [L(`超过 ${p.older_than_days} 天未修改的会话。${AGE_RULE()}`, `Sessions not modified for ${p.older_than_days}+ days. ${AGE_RULE()} `), archivePlace(p)]),
      archiveWarnings(p)),
    h("label", { class: "pick-all" }, all, h("span", {}, L("全选", "Select all"))),
    h("div", { class: "pick-list" }, p.items.map(row)),
    heldPart].filter(Boolean));
  foot.replaceChildren(total, h("div", { class: "actions" },
    h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("取消", "Cancel")), go));
  count();
  all.focus({ preventScroll: true });
}

function jumpToFindWithQuery(raw) {
  const q = String(raw || "").trim();
  S.find.q = q;
  S.heroQ = "";
  if (findSearchInput.el) findSearchInput.el.value = q;
  go("find");
}

function heroMemoryCard(o) {
  const rawMem = o.memory || S.mem.status;
  const mv = deriveMemoryViewState(rawMem, S.job, o.sessions || 0);

  const badgeText = mv.downloading
    ? L("模型下载中", "Downloading model")
    : mv.modelReady
      ? L("语义 + 全文", "Semantic + Full-text")
      : L("全文检索", "Full-text");
  const badge = h("span", { class: "mem-pill" }, badgeText);

  let strip = null;
  if (mv.downloading) {
    const pct = mv.dlTotal > 0 ? Math.max(3, Math.round((mv.dlDone / mv.dlTotal) * 100)) : 0;
    const dlInfo = mv.dlTotal > 10000
      ? L(`正在下载本地语义模型（${bytes(mv.dlDone)} / ${bytes(mv.dlTotal)}）…`, `Downloading local semantic model (${bytes(mv.dlDone)} / ${bytes(mv.dlTotal)})…`)
      : L("正在下载本地语义模型…", "Downloading local semantic model…");
    strip = h("div", { class: "hero-strip" },
      h("div", { class: "hero-strip-row" }, h("span", {}, dlInfo)),
      h("div", { class: "bar" + (pct ? "" : " indet"), style: "margin-top:0" }, h("span", { style: pct ? `width:${pct}%` : "" })));
  } else if (rawMem && !mv.modelReady) {
    strip = h("div", { class: "hero-strip" },
      h("div", { class: "hero-strip-row" },
        h("span", {}, L("启用本地语义理解，按意思跨会话检索", "Enable local semantic search across sessions")),
        h("button", { type: "button", class: "btn ghost sm", disabled: mv.busy, onclick: enableMemoryModel },
          L("启用语义理解", "Enable"))));
  } else if (rawMem && (mv.embedding || mv.vectorPending > 0)) {
    const pct = mv.totalSess > 0 ? Math.max(3, Math.round((mv.embeddedSess / mv.totalSess) * 100)) : 0;
    const chunkPart = mv.chunks > 0 && mv.embChunks > 0
      ? L(` · ${n(mv.embChunks)} / ${n(mv.chunks)} 段`, ` · ${n(mv.embChunks)} / ${enPl(mv.chunks, "passage")}`)
      : "";
    const sessTotalEn = enPl(mv.totalSess, "session");
    strip = h("div", { class: "hero-strip" },
      h("div", { class: "hero-strip-row" },
        h("span", {}, mv.embedding
          ? L(`正在建立语义索引（${n(mv.embeddedSess)} / ${n(mv.totalSess)} 个会话${chunkPart}）…`, `Building semantic index (${n(mv.embeddedSess)} / ${sessTotalEn}${chunkPart})…`)
          : L(`语义索引待补齐（${n(mv.embeddedSess)} / ${n(mv.totalSess)} 个会话）`, `Semantic index pending (${n(mv.embeddedSess)} / ${sessTotalEn})`)),
        !mv.embedding ? h("button", { type: "button", class: "btn ghost sm", disabled: mv.busy, onclick: startMemoryBackfill }, L("立即索引", "Index now")) : null),
      h("div", { class: "bar" + (mv.embedding && !pct ? " indet" : ""), style: "margin-top:0" }, h("span", { style: pct ? `width:${pct}%` : "" })));
  }

  let composing = false;
  const fieldWrap = h("div", { class: "search-field" + (S.heroQ.trim() ? " has-val" : "") });
  const qInp = h("input", {
    type: "search",
    id: "hero-mem-q",
    value: S.heroQ,
    autocomplete: "off",
    spellcheck: "false",
    placeholder: SEARCH_PLACEHOLDER(),
    "aria-label": L("搜索历史对话", "Search session memory"),
    oncompositionstart: () => { composing = true; },
    oncompositionend: (e) => {
      composing = false;
      S.heroQ = e.target.value;
      fieldWrap.classList.toggle("has-val", Boolean(S.heroQ.trim()));
    },
    oninput: (e) => {
      S.heroQ = e.target.value;
      fieldWrap.classList.toggle("has-val", Boolean(S.heroQ.trim()));
    },
    onkeydown: (e) => {
      if (e.key === "Enter" && !composing && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        jumpToFindWithQuery(qInp.value);
      }
    },
  });
  fieldWrap.append(qInp, kbdHint());

  const shownSessions = mv.totalSess || mv.idxSess;

  return h("section", { class: "card hero-card", id: "hero-memory" },
    h("div", { class: "hero-head" },
      h("span", { class: "hero-label" }, IC.memory(), L("会话记忆", "Session Memory")),
      badge),
    h("div", { class: "hero-metric" },
      h("div", { class: "hero-figure" },
        h("span", { class: "hero-num" }, n(shownSessions)),
        h("span", { class: "hero-unit" }, L("个可检索会话", Number(shownSessions) === 1 ? "searchable session" : "searchable sessions"))),
      h("div", { class: "hero-sub" }, passagesN(mv.chunks)),
      h("div", { class: "hero-meta" }, L("跨 Claude Code、Codex、Antigravity，活跃与已归档混排直出", "Searches active and archived sessions together"))),
    strip,
    h("div", { class: "hero-search" },
      fieldWrap,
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
      h("span", { class: "hero-label" }, IC.chart(), L("本月用量", "Monthly Usage")),
      h("span", { class: "mem-pill" }, L("近 30 天", "Last 30d"))),
    h("div", { class: "hero-metric" },
      h("div", { class: "hero-figure" },
        h("span", { class: "hero-num" }, fmtTok(tok)),
        h("span", { class: "hero-unit" }, "Tokens")),
      h("div", { class: "hero-sub" }, usd === "—"
        ? L("暂无公开 API 牌价折算", "API list-price equiv. unavailable")
        : L(`${approxUsd(usd)} API 标价折算`, `${approxUsd(usd)} API list-price equiv.`)),
      h("div", { class: "hero-meta" }, mu.ready === false
        ? L("正在后台统计会话 Token 用量…", "Counting local token usage in background…")
        : L(`${n(mu.calls || 0)} 次模型请求 · 缓存命中率 ${hr}`, `${enPl(mu.calls || 0, "request")} · ${hr} cache hit rate`))),
    h("div", { class: "hero-foot" },
      h("button", { type: "button", class: "btn", id: "hero-share-card", onclick: () => openShareModal("30d") }, IC.card(), L("生成分享卡", "Share card")),
      h("button", { type: "button", class: "btn ghost", id: "hero-open-ledger", onclick: () => go("usage") }, L("查看用量", "View usage"))));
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
        h("span", { class: "t" }, L("正在首次扫描本地会话，找到后会陆续显示。", "Scanning local sessions for the first time — results appear as they are found.")),
        h("div", { class: "bar" + (t > 0 ? "" : " indet") }, h("span", { style: t > 0 ? `width:${Math.max(3, Math.round((o.scanning.done / t) * 100))}%` : "" }))))));
  }

  if (isOnboardingNeeded(o)) return [requestsBanner(), onboardingPage(o)];

  out.push(archiveRunHost());
  out.push(butlerReportCard(o));
  out.push(h("div", { class: "hero-grid" }, heroMemoryCard(o), heroLedgerCard(o)));

  if (Array.isArray(o.agents) && o.agents.length) {
    out.push(h("span", { class: "label" }, L("各工具会话", "Tools")));
    out.push(h("section", { class: "card" },
      o.agents.map((a) => {
        const onHand = a.here || 0;
        const putAway = a.archived || 0;
        const parts = [];
        if (onHand > 0) parts.push(L(`活跃 ${n(onHand)}（${bytes(a.here_bytes || 0)}）`, `${n(onHand)} active (${bytes(a.here_bytes || 0)})`));
        if (putAway > 0) parts.push(L(`已归档 ${n(putAway)}`, `${n(putAway)} archived`));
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
        brandMark(a.agent, false, false),
        h("span", { class: "grow" },
          h("span", { class: "t" }, a.name),
          h("span", { class: "sub" }, parts.join(" · "))),
        h("span", { class: "btn quiet sm" }, L("查看", "View"), chev()));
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
      h("button", { type: "button", class: "btn sm", disabled: working(), onclick: () => decide(r.id, "approve") }, L("同意", "Allow")),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => decide(r.id, "deny") }, L("拒绝", "Deny"))));
}

async function decide(id, action) {
  if (action === "deny") {
    try {
      await api(`/api/requests/${id}/deny`, { body: {} });
      toast(L("已拒绝", "Denied"), "info");
    } catch (e) { toast(L("没能拒绝：", "Couldn't deny it: ") + e.message, "err"); }
    refresh();
    return;
  }
  runJob(`/api/requests/${id}/approve`, {}, (j) =>
    toast(j.error ? L("失败：", "Failed: ") + j.error : (j.result && j.result.result) || L("已完成", "Done"), j.error ? "err" : "ok"));
}

// --------------------------------------------------------------- Unified Find (Recall + Sessions + 1-Step Restore + Isolated Delete)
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
    const syncWrap = () => {
      if (inp.parentElement && inp.parentElement.classList.contains("search-field")) {
        inp.parentElement.classList.toggle("has-val", Boolean(inp.value.trim()));
      }
    };
    inp.addEventListener("compositionstart", () => { inp.composing = true; });
    inp.addEventListener("compositionend", () => {
      inp.composing = false;
      S.find.q = inp.value;
      syncWrap();
      clearTimeout(inp.t);
      inp.t = setTimeout(() => triggerFindSearch(), 180);
    });
    inp.addEventListener("input", () => {
      S.find.q = inp.value;
      syncWrap();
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
  findSearchInput.el.placeholder = SEARCH_PLACEHOLDER();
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
    if (err) { toast(err.msg || L("启用语义模型失败", "Could not enable semantic model"), "err"); return; }
    toast(L("本地语义理解已就绪", "Local semantic search is ready"), "ok");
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
  const rawSt = S.mem.status || (S.ov && S.ov.memory);
  if (!rawSt) return [];
  const mv = deriveMemoryViewState(rawSt, S.job, S.ov && S.ov.sessions);

  // State D: All sessions semantically indexed and idle — keep Find completely quiet.
  if (mv.modelReady && !mv.downloading && !mv.embedding && mv.vectorPending === 0) {
    return [];
  }

  // State B: Downloading local semantic model — show byte progress, NEVER show "35 / 35"!
  if (mv.downloading) {
    const pct = mv.dlTotal > 0 ? Math.max(3, Math.round((mv.dlDone / mv.dlTotal) * 100)) : 0;
    const dlText = mv.dlTotal > 10000
      ? L(`正在下载本地语义模型（${bytes(mv.dlDone)} / ${bytes(mv.dlTotal)}）…`, `Downloading local semantic model (${bytes(mv.dlDone)} / ${bytes(mv.dlTotal)})…`)
      : L("正在下载本地语义模型…", "Downloading local semantic model…");
    return [h("section", { class: "card mem-status" },
      h("div", { class: "mem-status-row" },
        h("span", { class: "mem-pill" }, L("模型下载中", "Downloading")),
        h("span", { class: "mem-status-stats" }, dlText)),
      h("div", { class: "bar" + (pct ? "" : " indet") }, h("span", { style: pct ? `width:${pct}%` : "" })))];
  }

  // State A0: Initial full-text indexing still running before all sessions are chunked
  if (mv.fullTextIndexing) {
    const pct = mv.totalSess > 0 ? Math.max(3, Math.round((mv.idxSess / mv.totalSess) * 100)) : 0;
    return [h("section", { class: "card mem-status" },
      h("div", { class: "mem-status-row" },
        h("span", { class: "mem-pill" }, L("全文检索", "Full-text")),
        h("span", { class: "mem-status-stats" }, L(`正在建立全文索引（${n(mv.idxSess)} / ${n(mv.totalSess)} 个会话）…`, `Indexing full-text (${n(mv.idxSess)} / ${enPl(mv.totalSess, "session")})…`))),
      h("div", { class: "bar" + (pct ? "" : " indet") }, h("span", { style: pct ? `width:${pct}%` : "" })))];
  }

  // State A: Full-text ready, semantic model not yet enabled — NO progress bar!
  if (!mv.modelReady) {
    const stats = L(
      `全文检索已就绪（${n(mv.idxSess)} 个会话 · ${n(mv.chunks)} 段对话）`,
      `Full-text ready (${sessionsN(mv.idxSess)} · ${passagesN(mv.chunks)})`,
    );
    return [h("section", { class: "card mem-status" },
      h("div", { class: "mem-status-row" },
        h("span", { class: "mem-pill" }, L("全文检索", "Full-text")),
        h("span", { class: "mem-status-stats" }, stats),
        h("span", { class: "actions" },
          h("button", { type: "button", class: "btn ghost sm", id: "mem-enable-btn", disabled: mv.busy, onclick: enableMemoryModel },
            L("启用语义理解", "Enable semantic search")))))];
  }

  // State C: Computing semantic vectors (or pending vector backfill)
  const pct = mv.totalSess > 0 ? Math.max(3, Math.round((mv.embeddedSess / mv.totalSess) * 100)) : 0;
  const sessTotalEn = enPl(mv.totalSess, "session");
  const chunkPart = mv.chunks > 0 && mv.embChunks > 0
    ? L(` · ${n(mv.embChunks)} / ${n(mv.chunks)} 段`, ` · ${n(mv.embChunks)} / ${enPl(mv.chunks, "passage")}`)
    : (mv.chunks > 0 ? L(` · ${n(mv.chunks)} 段`, ` · ${enPl(mv.chunks, "passage")}`) : "");
  const stats = mv.embedding
    ? L(`正在建立语义索引（${n(mv.embeddedSess)} / ${n(mv.totalSess)} 个会话${chunkPart}）…`,
        `Building semantic index (${n(mv.embeddedSess)} / ${sessTotalEn}${chunkPart})…`)
    : L(`语义索引待补齐（${n(mv.embeddedSess)} / ${n(mv.totalSess)} 个会话）`,
        `Semantic index pending (${n(mv.embeddedSess)} / ${sessTotalEn})`);

  return [h("section", { class: "card mem-status" },
    h("div", { class: "mem-status-row" },
      h("span", { class: "mem-pill" }, L("语义 + 全文", "Semantic + Full-text")),
      h("span", { class: "mem-status-stats" }, stats),
      !mv.embedding
        ? h("span", { class: "actions" },
            h("button", { type: "button", class: "btn ghost sm", disabled: mv.busy, onclick: startMemoryBackfill },
              L("立即索引", "Index now")))
        : null),
    h("div", { class: "bar" + (mv.embedding && !pct ? " indet" : "") }, h("span", { style: pct ? `width:${pct}%` : "" })))];
}

/** The project folder of a session is gone: ask for the present one. dir, problem: what was tried before. */
function askPathGoneRecovery(oldPath, go, dir = "", problem = "") {
  let ctl;
  const err = h("p", { class: "dlg-err", id: "folder-err", role: "alert", hidden: !problem }, problem);
  const submit = () => {
    const to = inp.value.trim();
    if (!to) {
      err.textContent = L("先选择或填写一个文件夹。", "Choose or enter a folder first.");
      err.hidden = false;
      inp.focus({ preventScroll: true });
      return;
    }
    ctl.close(true);
    go(to);
  };
  const inp = h("input", {
    type: "text",
    class: "inp full",
    id: "project-dir",
    value: dir,
    placeholder: L("选择文件夹，或粘贴绝对路径", "Choose a folder, or paste an absolute path"),
    autocomplete: "off",
    "aria-label": L("现在的项目文件夹", "Current project folder"),
    "aria-describedby": "folder-err",
    onkeydown: (e) => { if (e.key === "Enter" && !e.isComposing) { e.preventDefault(); submit(); } },
  });
  const chooseBtn = h("button", {
    type: "button",
    class: "btn ghost",
    onclick: async () => {
      chooseBtn.disabled = true;
      try {
        const r = await api("/api/pick-folder", { body: { project: true } });
        if (r && r.path) inp.value = r.path;
      } catch (e) { toast(e.message, "err"); }
      chooseBtn.disabled = false;
      if (ctl.modal.isConnected) inp.focus({ preventScroll: true });
    },
  }, L("选择…", "Choose…"));
  const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
    h("h2", { id: "dlg-title" }, L("找不到原来的项目文件夹", "The project folder is gone")),
    h("p", {}, L(`这个会话属于 ${oldPath}，但它已经不在了。请选择项目现在所在的文件夹，恢复后会话会关联到那里。文件夹里的内容不会改动。`,
      `This session belongs to ${oldPath}, which no longer exists. Choose the folder the project is in now, and the restored session is linked to it. Nothing in that folder is changed.`)),
    h("div", { class: "pickrow" }, inp, chooseBtn),
    err,
    h("div", { class: "actions" },
      h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("取消", "Cancel")),
      h("button", { type: "button", class: "btn", "data-dlg-ok": "1", onclick: submit }, L("恢复到这里", "Restore here"))));
  ctl = openModal(dlg);
  inp.focus({ preventScroll: true });
}

/** Lists on screen, right away; the next load brings the rest. */
function markRows(key, patch) {
  const lists = [(S.find.res && S.find.res.hits) || [], rowsCache.items || []];
  for (const x of lists.flat()) if (x.key === key) Object.assign(x, patch);
}

/** The search and filters a receipt belongs to. */
const findContext = () => JSON.stringify([S.device, ...Object.entries(S.find).filter(([k, v]) => typeof v === "string" && k !== "error")]);

function surfaceWokenResult(item, res) {
  const key = res.key || item.key;
  const agent = res.agent || item.agent || "claude";
  S.woken = {
    ...res,
    key,
    agent,
    title: res.title || (item.meta && item.meta.title) || item.title || "",
    cmd: res.resume || null,
    context: findContext(),
  };
  if (!item.key || key === item.key) markRows(key, { state: "local", is_put_away: false, here: true, ...(res.resume ? { resume: res.resume } : {}) });
  const name = short(S.woken.title || untitled());
  const said = res.already_local
    ? L(`「${name}」就在这台电脑上`, `“${name}” is on this computer already`)
    : L(`已恢复「${name}」`, `Restored “${name}”`);
  if (S.page !== "find") { toast(said, "ok"); return; }
  paintFindResults();
  announce(said);
  const card = $("wake-banner");
  if (!card) return;
  card.scrollIntoView({ block: "nearest" });
  if (lastFocus) lastFocus = { id: "wake-banner" };
}

/** Restore one. If its project folder is gone, ask for the new one and go on. gone: that folder, once it was asked. */
function restoreJob(item, path, body, gone) {
  const retry = (old) => (dir) => restoreJob(item, path, { ...body, project_dir: dir }, old);
  runJob(path, body, (j) => {
    const err = jobError(j);
    if (err && err.pathGone) {
      askPathGoneRecovery(err.pathGone, retry(err.pathGone));
      return;
    }
    if (err && gone) {
      // A typo in the path shouldn't mean starting over.
      askPathGoneRecovery(gone, retry(gone), body.project_dir, err.msg);
      return;
    }
    if (err) {
      toast(L("没能恢复：", "Couldn't restore it: ") + err.msg, "err");
      return;
    }
    surfaceWokenResult(item, j.result || {});
  });
}

function wakeSession(item) {
  if (!item || !item.key) return;
  // Not /api/restore: this one also knows what to do if the session is here already.
  restoreJob(item, "/api/wake", { key: item.key });
}

/** What a dialog is about, so that nobody confirms the wrong one. */
function sessionFacts({ title, project, id, agent, size, mtime }) {
  return h("div", { class: "dlg-box facts" },
    h("span", { class: "t" }, title || untitled()),
    h("span", { class: "sub mono" }, project || L("无项目", "no project")),
    h("span", { class: "sub" }, [(AG[agent] || {}).name, `ID ${shortId(id)}`, bytes(size), mtime ? L(`修改于 ${fullTime(mtime)}`, `modified ${fullTime(mtime)}`) : null].filter(Boolean).join(" · ")));
}

async function putAwaySession(item) {
  if (!item || !item.key || working()) return;
  const req = { keys: [item.key] };
  let p;
  try {
    p = await api("/api/archive/preview", { body: req });
  } catch (e) {
    toast(L("没能查看这个会话：", "Couldn't check this session: ") + e.message, "err");
    return;
  }
  const it = p.items[0];
  if (!it) {
    const why = [...p.skipped_in_use, ...p.skipped_grace, ...p.skipped];
    toast(why.length ? archiveReason(why[0].code, 0, why, {}) : L("这个会话现在不能归档", "This session can't be archived now"), "info");
    refresh();
    return;
  }
  const yes = await ask({
    title: L("归档这个会话？", "Archive this session?"),
    extra: [
      sessionFacts({ ...it, id: it.id }),
      h("p", {}, L("先备份并校验，再移除原文件。", "It is backed up and checked, then the original is removed. "), archivePlace(p),
        p.freed > 0 ? L(`约可释放 ${bytes(p.freed)}。`, ` Frees about ${bytes(p.freed)}.`) : ""),
      archiveWarnings(p),
    ],
    ok: L("归档", "Archive"),
  });
  if (yes) startArchive(req, true);
}

// Mandatory Two-Step Permanent Delete Confirmation (isolated inside secondary ⋯ menu)
async function confirmPermanentDelete(r) {
  S.moreOpen = "";
  paintFindResults();
  const facts = () => sessionFacts({ ...(r.meta || {}), id: r.session_id, agent: r.agent, size: r.size, mtime: r.mtime });
  const tool = (AG[r.agent] || AG.claude).name;
  const gone = [
    r.state === "local" ? L(`${tool} 会话目录里的原文件（${n(r.files || 1)} 个）`, `The original in ${tool}'s session folder (${enPl(r.files || 1, "file")})`) : null,
    L("这台电脑上的压缩副本和所有历史版本", "Compressed copies and all earlier versions on this computer"),
    hasDest() ? L(`备份位置「${destName()}」里的加密副本（现在连不上的话，下次同步时删除）`, `Encrypted copies in “${destName()}” (at the next sync if it can't be reached now)`) : null,
    L("搜索索引里的内容", "What the search index has of it"),
  ].filter(Boolean);

  const step1 = await ask({
    title: L("永久删除这个会话？", "Permanently delete this session?"),
    extra: [
      facts(),
      h("div", {}, h("p", {}, L("会删除：", "This removes:")), h("ul", { class: "plain" }, gone.map((x) => h("li", {}, x)))),
      h("p", {}, L("删除后无法恢复。只是想腾出空间的话，归档就够了：仍能搜索，也能恢复。", "It can't be undone. If you only need space, archive it instead: it stays searchable and restorable.")),
    ],
    ok: L("继续删除…", "Continue to delete…"),
    ghostDanger: true,
  });
  if (!step1) return;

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
      h("h2", { id: "dlg-title-2" }, L("再确认一次", "Confirm once more")),
      facts(),
      h("label", { class: "check wrap" },
        arm,
        h("span", {}, L("我确认永久删除原文件和所有备份副本，不可恢复", "I understand the original and all backups will be permanently erased"))),
      h("div", { class: "actions" }, cancelBtn, finalBtn));
    ctl = openModal(dlg, (v) => resolve(Boolean(v)));
    arm.focus({ preventScroll: true });
  });
  if (!step2) return;

  runJob("/api/delete", { keys: [r.key] }, (j) => {
    const err = jobError(j);
    if (err) { toast(L("没能删除：", "Couldn't delete it: ") + (err.msg || ""), "err"); return; }
    const res = j.result || {};
    if (Array.isArray(res.skipped_in_use) && res.skipped_in_use.length) {
      toast(L("没有删除：这个会话正在使用，先关闭它再试", "Not deleted: this session is in use. Close it first, then try again"), "err");
      return;
    }
    if (Array.isArray(res.skipped_other) && res.skipped_other.length) {
      toast(L("没有删除：", "Not deleted: ") + res.skipped_other[0][1], "err");
      return;
    }
    if (S.open === r.key) S.open = "";
    if (S.woken && S.woken.key === r.key) S.woken = null;
    toast(
      res.freed > 0
        ? L(`已永久删除，释放 ${bytes(res.freed)}`, `Permanently deleted, freeing ${bytes(res.freed)}`)
        : L("已永久删除", "Permanently deleted"),
      "ok",
    );
  });
}

/** The receipt of a restore. It belongs to the search it was made in and goes with it. */
function wakeBannerCard() {
  const w = S.woken;
  if (!w) return null;
  if (w.context !== findContext()) { S.woken = null; return null; }
  const agName = (AG[w.agent] || AG.claude).name;
  const fact = (k, v) => [h("dt", {}, k), h("dd", {}, v)];
  const files = w.already_local
    ? L("就在这台电脑上，没有改动任何文件", "Already on this computer, nothing was written")
    : L(`${n(w.files)} 个文件，${bytes(w.bytes)}`, `${enPl(w.files, "file")}, ${bytes(w.bytes)}`)
      + (w.skipped_same ? L(`（另有 ${n(w.skipped_same)} 个本来就一样）`, ` (${n(w.skipped_same)} more ${w.skipped_same === 1 ? "was" : "were"} the same already)`) : "");
  return h("section", { class: "card wake-banner", id: "wake-banner", tabindex: "-1", "aria-label": L("恢复结果", "Restore receipt") },
    h("div", { class: "run-head" },
      toneIcon("ok"),
      h("span", { class: "t" }, w.already_local
        ? L(`「${w.title || untitled()}」就在这台电脑上`, `“${w.title || untitled()}” is on this computer`)
        : L(`已恢复「${w.title || untitled()}」`, `Restored “${w.title || untitled()}”`)),
      h("button", {
        type: "button",
        class: "icon-btn",
        "aria-label": L("关闭提示", "Dismiss"),
        onclick: () => { S.woken = null; paintFindResults(); },
      }, IC.close())),
    h("dl", { class: "receipt" },
      w.path ? fact(L("位置", "Path"), h("span", { class: "mono selectable" }, w.path)) : null,
      fact(L("文件", "Files"), files),
      fact(L("校验", "Check"), w.verified
        ? h("span", { class: "good", "data-tip": w.hash ? "BLAKE3 " + w.hash : null }, L("BLAKE3 校验通过，和备份一致", "BLAKE3 verified, matches the backup"))
        : L("没有和现在内容一致的备份可以核对", "No backup of the present content to check against")),
      w.protected_until ? fact(L("保护", "Protected"), L(`${clock(w.protected_until)} 之前不会被自动归档`, `Not auto-archived before ${clock(w.protected_until)}`)) : null,
      w.cmd ? fact(L("续聊", "Resume"), h("code", { class: "cmd", id: "wake-cmd-text" }, w.cmd)) : null),
    w.cmd ? null : h("p", { class: "muted" }, L(`打开 ${agName} 就能继续这个会话。`, `Open ${agName} to continue this session.`)),
    h("div", { class: "actions" },
      w.cmd ? h("button", { type: "button", class: "btn", id: "copy-resume", onclick: () => copy(w.cmd, L("续聊命令已复制", "Resume command copied")) }, L("复制续聊命令", "Copy resume command")) : null,
      h("button", { type: "button", class: "btn ghost", onclick: () => openTranscript({ key: w.key, title: w.title }) }, L("查看对话", "Open transcript"))));
}

function sessionRow(r) {
  const open = S.open === r.key;
  const putAway = isPutAway(r.state, r);
  const busy = working();

  const primaryBtn = putAway
    ? h("button", {
        type: "button",
        class: "btn sm",
        "data-f": `act:${r.key}`,
        disabled: busy,
        onclick: stop(() => wakeSession(r)),
      }, L("恢复", "Restore"))
    : (r.here !== false
        ? h("button", {
            type: "button",
            class: "btn ghost sm",
            "data-f": `act:${r.key}`,
            disabled: busy,
            onclick: stop(() => putAwaySession(r)),
          }, L("归档", "Archive"))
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
  brandMark(r.agent, true, true),
  h("span", { class: "grow" },
    h("span", { class: "t" }, (r.meta && r.meta.title) || L("(无标题)", "(untitled)")),
    h("span", { class: "sub" }, [projName(r.meta && r.meta.project) || L("无项目", "no project"), r.here === false ? r.device_label : null, ago(r.mtime)].filter(Boolean).join(" · "))),
  archivedPill(r.state, r),
  h("span", { class: "right size" }, bytes(r.size)),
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

  const storageWhere = {
    local: L("活跃 · 本地工具目录", "Active · Local tool folder"),
    archived: hasDest()
      ? L(`已归档 · 本地压缩（${tilde(S.ov && S.ov.store_dir)}）并加密同步至 ${destName()}`, `Archived · Compressed locally (${tilde(S.ov && S.ov.store_dir)}) & encrypted to ${destName()}`)
      : L(`已归档 · 本地压缩（${tilde(S.ov && S.ov.store_dir)}）`, `Archived · Compressed locally (${tilde(S.ov && S.ov.store_dir)})`),
    moved: L(`已归档 · 加密存放在 ${destName() || L("备份盘", "backup drive")}（不占本机空间）`, `Archived · Encrypted on ${destName() || "backup drive"} (0 B local)`),
    gone: L("已归档 · 原文件已清理，加密副本可随时恢复", "Archived · Original file removed, encrypted copy ready to restore"),
    remote: L(`已归档 · 来自 ${r.device_label || L("另一台电脑", "another Mac")} 的加密同步副本`, `Archived · Encrypted copy from ${r.device_label || "another Mac"}`),
  }[st] || stateLabel(st, r);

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

  const busy = working();
  const resumeCmd = (d && d.resume) || r.resume || (S.woken && S.woken.key === r.key ? S.woken.cmd : null);

  if (!putAway && resumeCmd) {
    box.append(h("div", { class: "okline" },
      L("继续对话命令：", "Resume command:"),
      h("code", { class: "cmd" }, resumeCmd)));
  }

  if (S.mode === "versions" && d && Array.isArray(d.versions)) {
    const vs = d.versions;
    if (!S.ver && vs.length) S.ver = vs[Math.min(1, vs.length - 1)].id;
    box.append(h("div", { class: "vers" }, vs.slice(0, 12).map((v) =>
      h("button", {
        type: "button",
        class: S.ver === v.id ? "on" : "",
        onclick: stop(() => { S.ver = v.id; paintFindResults(); }),
      }, `${when(v.created)} · ${v.turns || "?"} ${L("轮", v.turns === 1 ? "turn" : "turns")}` + (v.pinned ? L(" · 已固定", " · Pinned") : "")))));
    const asNew = r.agent !== "agy";
    box.append(h("span", { class: "muted small" },
      asNew
        ? L("将另存为新会话，当前会话不受影响。", "Saves as a new session without modifying the current one.")
        : L("Antigravity 将恢复为该历史版本（恢复前自动备份当前状态）。", "Restores this version (current state is backed up first).")));
    box.append(h("div", { class: "actions" },
      h("button", { type: "button", class: "btn", disabled: busy || !S.ver, onclick: stop(() => doVersion(r, asNew)) },
        asNew ? L("另存此版本", "Save version as new") : L("恢复此版本", "Restore version")),
      h("button", { type: "button", class: "btn ghost", onclick: stop(() => { S.mode = "idle"; paintFindResults(); }) }, L("取消", "Cancel"))));
    return box;
  }

  const canDelete = r.here !== false || st === "archived" || st === "moved" || st === "gone";
  const moreOpen = S.moreOpen === r.key;

  box.append(h("div", { class: "actions" },
    putAway
      ? h("button", { type: "button", class: "btn", "data-f": `act-open:${r.key}`, disabled: busy, onclick: stop(() => wakeSession(r)) }, L("恢复", "Restore"))
      : [
          resumeCmd ? h("button", { type: "button", class: "btn", onclick: stop(() => copy(resumeCmd, L("续聊命令已复制", "Resume command copied"))) }, L("复制续聊命令", "Copy resume command")) : null,
          r.here !== false ? h("button", { type: "button", class: "btn ghost", "data-f": `act-open:${r.key}`, disabled: busy, onclick: stop(() => putAwaySession(r)) }, L("归档", "Archive")) : null,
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
            "data-f": `more:${r.key}`,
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
                  "data-f": `more:${r.key}`,
                  disabled: busy,
                  onclick: stop(() => confirmPermanentDelete(r)),
                }, L("永久删除…", "Delete permanently…")))
            : null)
      : null));

  return box;
}

function doVersion(r, asNew) {
  const version = S.ver;
  S.mode = "idle";
  restoreJob(r, "/api/restore", { key: r.key, version, as_new: asNew, force: !asNew });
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
  const busy = working();

  return h("article", { class: "card mem-hit", "data-key": hitKey },
    h("div", { class: "mem-hit-head" },
      brandMark(agentKey, true, true),
      h("div", { class: "grow" },
        h("div", { class: "mem-hit-title-row" },
          h("span", { class: "t" }, hit.title || L("(无标题)", "(untitled)")),
          archivedPill(hit.state, hit),
          turns ? h("span", { class: "mem-pill turns" }, turns) : null),
        h("div", { class: "mem-prov" },
          h("span", {}, ag.name),
          hit.project ? ["·", h("span", { "data-tip": hit.project }, projName(hit.project))] : null,
          hit.ts ? ["·", h("span", { "data-tip": new Date(hit.ts).toLocaleString() }, fmtDay(hit.ts))] : null,
          shortId ? ["·", h("span", { class: "mono" }, shortId)] : null)),
      h("div", { class: "mem-hit-acts" },
        hit.key
          ? (putAway
              ? h("button", {
                  type: "button",
                  class: "btn sm",
                  "data-f": `act:${hitKey}`,
                  disabled: busy,
                  onclick: () => wakeSession(hit),
                }, L("恢复", "Restore"))
              : hit.resume
                ? h("button", {
                    type: "button",
                    class: "btn ghost sm",
                    onclick: () => copy(hit.resume, L("续聊命令已复制", "Resume command copied")),
                  }, L("复制续聊命令", "Copy resume command"))
                : null)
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
  queueMicrotask(refocus); // when all of it is painted
  host.replaceChildren();

  const wb = wakeBannerCard();
  if (wb) host.append(wb);

  // Mode A: Query entered -> Hybrid Session Memory Recall across Active + Archived
  if (q) {
    if (f.loading && !f.res) {
      host.append(h("section", { class: "card" }, h("div", { class: "loading" }, h("span", { class: "spin" }), L("正在跨全部会话搜索历史对话…", "Searching conversations across all sessions…"))));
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
        h("span", { class: "h" }, L("没有找到匹配的对话片段", "No matching conversation passages")),
        pending > 0 ? h("span", {}, L(`还有 ${n(pending)} 个会话尚未建立检索索引`, `${sessionsN(pending)} ${pending === 1 ? "has" : "have"} not been indexed yet`)) : null,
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
      ? L("语义 + 全文", "Semantic + Full-text")
      : L("全文检索", "Full-text");
    const elapsed = res.elapsed_ms ?? res.took_ms;
    const metaParts = [
      L(`找到 ${n(hits.length)} 段匹配对话`, enPl(hits.length, "matching passage")),
      modeText,
      elapsed != null ? `${elapsed} ms` : null,
    ].filter(Boolean);

    host.append(
      h("div", { class: "mem-meta-bar" }, h("span", {}, metaParts.join(" · ")), f.loading ? h("span", { class: "spin" }) : null),
      ...hits.map((hit, idx) => memoryHitCard(hit, idx)),
    );
    return;
  }

  // Mode B: Empty query -> 3 concise single-row quick-try chips + Unified session list
  const examples = [
    L("打包后页面白屏怎么修的", "Blank screen after production build"),
    L("本地登录加了哪些环境变量", "Env vars for local OAuth login"),
    L("为什么放弃 WebSocket 改用 SSE", "Why we dropped WebSockets for SSE"),
  ];
  host.append(h("div", { class: "mem-chips-bar" },
    h("span", {}, L("试着搜：", "Try:")),
    ...examples.map((ex) => h("button", {
      type: "button",
      class: "mem-chip",
      onclick: () => {
        f.q = ex;
        if (findSearchInput.el) {
          findSearchInput.el.value = ex;
          if (findSearchInput.el.parentElement) findSearchInput.el.parentElement.classList.add("has-val");
        }
        runRecall();
      },
    }, ex))));

  const card = h("section", { class: "card", id: "rows" });
  const items = rowsCache.items || [];
  const scanning = S.ov && S.ov.scanning && S.ov.scanning.running;

  if (rowsCache.loading || (!items.length && scanning && !f.agent && f.state === "all")) {
    card.append(h("div", { class: "loading" }, h("span", { class: "spin" }), rowsCache.loading ? L("加载中…", "Loading…") : L("正在扫描会话…", "Scanning sessions…")));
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
          h("span", { class: "h" }, L("暂无会话记录", "No sessions yet")),
          h("span", {}, L("使用 Claude Code、Codex 或 Antigravity 后，对话记录会自动同步至此。", "Use Claude Code, Codex, or Antigravity and your sessions will appear here automatically.")),
        ]));
  } else {
    for (const r of items) card.append(...sessionRow(r));
    if (rowsCache.total > items.length) {
      card.append(h("div", { class: "more" },
        L(`已显示 ${n(items.length)} / ${n(rowsCache.total)}`, `Showing ${n(items.length)} of ${n(rowsCache.total)}`),
        h("button", { type: "button", class: "btn quiet sm", onclick: () => { S.limit += 100; loadRows(); } }, L("加载更多", "Show more"))));
    }
  }

  host.append(card);
}

function findPage() {
  const f = S.find;
  const qEl = findSearchInput();
  const agentTabs = [
    ["", null, L("全部", "All")],
    ["claude", "claude", "Claude Code"],
    ["codex", "codex", "Codex"],
    ["agy", "agy", "Antigravity"],
  ];
  const stateTabs = [
    ["all", L("全部", "All")],
    ["on_hand", L("活跃", "Active")],
    ["put_away", L("已归档", "Archived")],
  ];

  const devSel = S.devices.length > 1
    ? h("select", {
        class: "pick",
        "aria-label": L("设备", "Computer"),
        onchange: (e) => { S.device = e.target.value; S.open = ""; loadRows(); },
      },
      h("option", { value: "" }, L("全部设备", "All Macs")),
      S.devices.map((d) => h("option", { value: d.id, selected: S.device === d.id }, d.me ? L(`本机 ${d.name}`, `This ${d.name}`) : d.name)))
    : null;

  const qWrap = h("div", { class: "search-field" + (f.q.trim() ? " has-val" : "") }, qEl, kbdHint());

  const searchCard = h("section", { class: "card mem-bar", id: "find-bar" },
    h("div", { class: "mem-search-row" },
      qWrap,
      f.q.trim()
        ? h("button", {
            type: "button",
            class: "btn ghost",
            onclick: () => {
              f.q = "";
              qEl.value = "";
              qWrap.classList.remove("has-val");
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
      h("div", { class: "seg segs", "data-seg": "find-agent", role: "group", "aria-label": L("工具筛选", "Filter by tool") },
        agentTabs.map(([id, iconKey, label]) => h("button", {
          type: "button",
          class: f.agent === id ? "on" : "",
          onclick: () => {
            f.agent = id;
            S.open = "";
            paint();
            if (f.q.trim()) runRecall(); else loadRows();
          },
        }, iconKey ? brandSvg(iconKey, 13) : null, label))),
      h("span", { class: "sp" }),
      h("div", { class: "seg segs", "data-seg": "find-state", role: "group", "aria-label": L("状态筛选", "Filter by state") },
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
        setTimeout(() => target.classList.remove("flash"), 2000);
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
  closeDrawer.timer = setTimeout(() => { dr.hidden = true; dr.classList.remove("closing"); }, 150);
}

// --------------------------------------------------------------- Settings
function settings() {
  const c = S.settings;
  if (!c) return [h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…"))];
  const out = [requestsBanner(), archiveRunHost()];
  const group = (label, rows) => [h("span", { class: "label" }, label), h("section", { class: "card" }, rows)];
  const row = (title, sub, right) => {
    // A switch or a list has no text of its own.
    if (right instanceof Element && right.matches(".switch, select") && typeof title === "string") right.setAttribute("aria-label", title);
    return h("div", { class: "row" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, title),
        sub ? (sub instanceof Node ? sub : h("span", { class: "sub wrap" }, sub)) : null),
      right);
  };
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

  // 1. Top Card: Auto-Archive
  const autoEnabled = !c.onboarding_needed && c.auto_archive_days != null && Number(c.auto_archive_days) > 0;
  const unopenedDays = String(c.auto_archive_days || c.old_after_days || 30);
  const policyMode = c.put_away_mode === "local" ? "local" : "auto";
  const inMove = c.effective_put_away_mode === "move";
  const policyDesc = policyMode === "local"
    ? L("归档后在本机保留加密的压缩副本，不连备份位置也能恢复。", "Archived sessions keep an encrypted, compressed copy on this computer, so they restore without a backup location.")
    : inMove
      ? L(`归档后只存到「${destName()}」，不占本机空间。恢复时要能连上它。`, `Archived sessions are stored only in “${destName()}” and take no space here. Restoring needs that location.`)
      : L("还没有备份位置，所以归档后在本机保留压缩副本。添加备份位置后，会改为只存到那里。", "There is no backup location yet, so archived sessions stay here compressed. Once you add one, they go there instead.");
  const m = S.ov ? overviewMetrics(S.ov) : { ready: 0, oldDays: 30 };
  const compressed = (S.ov && S.ov.archived) || 0;

  out.push(...group(L("归档", "Archiving"), [
    row(
      L("自动归档旧会话", "Auto-archive old sessions"),
      c.onboarding_needed
        ? L("还没有选择。选好之前不会自动归档。", "Not chosen yet. Nothing is archived automatically until you do.")
        : autoEnabled
          ? L(`超过 ${unopenedDays} 天未修改的会话会自动归档。归档后仍能搜索，随时可以恢复。`, `Sessions not modified for ${unopenedDays}+ days are archived automatically. They stay searchable, and you can restore them anytime.`)
          : L("已关闭，只在你手动操作时归档。", "Off. Sessions are archived only when you do it."),
      toggle("auto_archive_days", autoEnabled, false, () => setKey("auto_archive_days", autoEnabled ? null : Number(unopenedDays))),
    ),
    row(
      L("多久算旧", "What counts as old"),
      AGE_RULE() + L("正在使用的会话不会被动。", " Sessions in use are left alone."),
      select(
        autoEnabled ? "auto_archive_days" : "old_after_days",
        unopenedDays,
        [...new Set(["7", "14", "30", "90", unopenedDays])].sort((a, b) => a - b).map((d) => [d, L(`${d} 天未修改`, `${d} days`)]),
        true,
      ),
    ),
    row(
      L("归档旧会话", "Archive old sessions"),
      m.ready > 0
        ? L(`现在有 ${n(m.ready)} 个会话超过 ${m.oldDays} 天未修改。`, `${sessionsN(m.ready)} not modified for ${m.oldDays}+ days right now.`)
        : L(`现在没有超过 ${m.oldDays} 天未修改的会话。`, `No sessions have gone ${m.oldDays}+ days without changes.`),
      h("button", { type: "button", class: "btn ghost sm", id: "archive-now", disabled: working(), onclick: () => putAwayOldNow() }, L("挑选并归档…", "Review and archive…")),
    ),
    row(
      L("归档后存在哪里", "Where archived sessions go"),
      policyDesc + L("更改只影响之后归档的会话。", " Changing this only affects sessions archived from now on."),
      select("put_away_mode", policyMode, [
        ["auto", L("优先释放本机空间", "Free up this computer")],
        ["local", L("在本机保留压缩副本", "Keep a compressed copy here")],
      ]),
    ),
    inMove && compressed > 0
      ? row(
          L("之前归档在本机的会话", "Sessions archived on this computer earlier"),
          L(`${n(compressed)} 个仍压缩在本机。可以把它们也移到「${destName()}」。`, `${sessionsN(compressed)} still compressed here. You can move ${compressed === 1 ? "it" : "them"} to “${destName()}” too.`),
          h("button", { type: "button", class: "btn ghost sm", id: "move-out-now", disabled: working(), onclick: () => putAwayOldNow(true) }, L("挑选并移走…", "Review and move…")),
        )
      : null,
    schedulerRow(c, row),
  ]));

  // 2. Backup Destinations & Cross-Device Sync
  const dests = [];
  for (const d of c.destinations) {
    const st = (S.ov && S.ov.destinations && S.ov.destinations.find((x) => x.name === d.name)) || {};
    const where = d.type === "folder" ? tilde(d.path) : d.type === "webdav" ? d.endpoint : d.type === "s3" ? `${d.endpoint} / ${d.bucket}` : "Google Drive";
    dests.push(row(
      d.name,
      `${where} · ${st.error ? L("出错：", "Error: ") + st.error : st.last_sync ? L(`${ago(st.last_sync)}同步`, `synced ${ago(st.last_sync)}`) : L("尚未同步", "not synced yet")}`,
      h("span", { class: "actions" },
        h("button", {
          type: "button",
          class: "btn ghost sm",
          onclick: () => runJob("/api/sync", {}, (j) => {
            const most = (what) => Math.max(0, ...(j.result || []).map((r) => r[what] || 0));
            const damaged = most("damaged");
            const newer = most("newer");
            const err = j.error || syncErrors(j.result)
              || (damaged ? L(`已同步，但有 ${damaged} 个版本记录损坏。请再同步其他电脑自动修复`, `Synced, but ${damaged} version(s) need repair from your other Mac`) : "")
              || (newer ? L(`已同步，但有 ${newer} 个版本来自新版 hibernut，请先升级`, `Synced, but ${newer} version(s) require a newer hibernut`) : "");
            toast(err || L("已同步", "Synced"), err ? "err" : "ok");
          }),
        }, L("同步", "Sync")),
        h("button", { type: "button", class: "btn ghost sm", onclick: () => removeDest(d.name) }, L("移除", "Remove"))),
    ));
  }
  dests.push(row(
    c.destinations.length ? L("添加其他备份位置", "Add another backup location") : L("添加备份位置", "Add a backup location"),
    L("支持移动硬盘、NAS、同步目录、WebDAV 和对象存储（S3 / R2 / OSS / COS），全程本地加密。", "External drive, NAS, folder, WebDAV, or S3 / R2 / OSS / COS — encrypted locally before upload."),
    S.addDest ? null : h("button", {
      type: "button",
      class: c.destinations.length ? "btn ghost sm" : "btn sm",
      onclick: () => { S.addDest = "folder"; paint(); },
    }, L("添加", "Add")),
  ));
  if (S.addDest) dests.push(destForm());
  if (c.destinations.length || S.passSet) {
    dests.push(row(
      L("备份密码", "Backup passphrase"),
      S.passSet === false
        ? L("还没有设置。没有它，另一台电脑只能用恢复密钥打开这些备份。", "Not set. Without it, another computer can only open these backups with the recovery key.")
        : L("在另一台电脑上打开这些备份时要输入它。", "Another computer asks for it to open these backups."),
      h("button", { type: "button", class: "btn ghost sm", id: "change-passphrase", onclick: changePassphrase }, S.passSet === false ? L("设置…", "Set…") : L("更改…", "Change…")),
    ));
  }
  dests.push(row(
    L("自动加密备份与多端同步", "Automatic backup & sync"),
    c.destinations.length
      ? L(`每 ${c.backup_interval_min} 分钟自动增量备份并同步会话与检索索引`, `Syncs changed sessions and search index every ${c.backup_interval_min} minutes`)
      : L("添加备份位置后自动开启", "Starts automatically once a backup location is added"),
    autoToggle(c),
  ));
  if (S.devices.length > 1) {
    for (const d of S.devices) {
      dests.push(row(
        d.me ? L(`本机（${d.name}）`, `This Mac (${d.name})`) : d.name,
        `${d.os} · ${sessionsN(d.sessions)}` + (d.me ? "" : L(" · 仅同步会话与检索索引，账号凭证留在本地", " · sessions & index only, credentials stay local")),
        h("span", { class: "value" + (d.me ? " good" : "") }, d.me ? L("当前设备", "This device") : ago(d.updated)),
      ));
    }
  }
  out.push(...group(L("备份位置与跨设备同步", "Backup & Cross-Device Sync"), dests));

  out.push(...group(L("界面", "Display"), [
    row(
      L("界面语言", "Language"),
      null,
      select("language", /^zh/i.test(c.language) ? "zh" : /^en/i.test(c.language) ? "en" : "auto", [
        ["auto", L("跟随系统", "System")],
        ["zh", "简体中文"],
        ["en", "English"],
      ]),
    ),
  ]));

  // 3. Collapsible <details> Advanced & Manual Maintenance
  const roots = (c.roots || []).filter((x) => x.exists);
  const up = S.update || {};
  const upSub = up.available
    ? L(`当前 ${up.current}，新版本 ${up.latest} 可用`, `Current ${up.current}; ${up.latest} available`)
    : up.checked
      ? L(`${up.current || ""} · 已是最新 · ${ago(up.checked)}检查`, `${up.current || ""} · up to date · checked ${ago(up.checked)}`)
      : (up.current || "");
  const level = c.compression_level <= 3 ? "fast" : c.compression_level >= 15 ? "max" : "balanced";

  const keyRow = row(
    L("恢复密钥", "Recovery key"),
    c.recovery_key_saved
      ? L("能在任何电脑上打开你的加密备份，忘了备份密码也行。", "Opens your encrypted backups on any computer, even without the backup passphrase.")
      : L("还没有确认保存。保存之前不会归档任何会话。", "Not confirmed as saved yet. Nothing is archived before that."),
    h("button", { type: "button", class: c.recovery_key_saved ? "btn ghost sm" : "btn sm", id: "show-key", onclick: () => recoveryKeyDialog() }, c.recovery_key_saved ? L("查看", "Show") : L("保存…", "Save…")),
  );

  const rawMem = S.mem.status || (S.ov && S.ov.memory);
  const mv = deriveMemoryViewState(rawMem, S.job, S.ov && S.ov.sessions);
  const semModelShort = (() => {
    const id = String((rawMem && rawMem.model_id) || "");
    if (rawMem && rawMem.test_embedder) return L("离线测试向量器", "Offline test embedder");
    if (!id || id.includes("granite-embedding-107m")) return L("Granite 107M 多语言", "Granite 107M Multilingual");
    if (id.includes("bge-small-zh")) return "BGE Small ZH";
    if (id.includes("multilingual-e5-small")) return "Multilingual E5 Small";
    return (rawMem && rawMem.model_name) || id;
  })();
  const semModelSize = rawMem && rawMem.model_bytes > 0 ? bytes(rawMem.model_bytes) : "223 MB";
  const semModelRow = mv.downloading
    ? row(
        L("本地语义模型", "Local semantic model"),
        mv.dlTotal > 10000
          ? L(`正在下载（${bytes(mv.dlDone)} / ${bytes(mv.dlTotal)}）…`, `Downloading (${bytes(mv.dlDone)} / ${bytes(mv.dlTotal)})…`)
          : L("正在下载本地语义模型…", "Downloading local semantic model…"),
        h("span", { class: "value", id: "adv-semantic-status" }, L("下载中…", "Downloading…")),
      )
    : mv.modelReady
      ? row(
          L("本地语义模型", "Local semantic model"),
          rawMem && rawMem.test_embedder
            ? L("已就绪（离线测试向量器）", "Ready (offline test embedder)")
            : L(`已就绪（${semModelShort} · ${semModelSize}）`, `Ready (${semModelShort} · ${semModelSize})`),
          h("span", { class: "value good", id: "adv-semantic-status" }, L("已启用", "Active")),
        )
      : row(
          L("本地语义模型", "Local semantic model"),
          L(`未下载（${semModelShort} · ${semModelSize}，按需下载一次后纯本地运行）`, `Not downloaded (${semModelShort} · ${semModelSize}, runs 100% locally)`),
          h("button", { type: "button", class: "btn ghost sm", id: "adv-semantic-enable", disabled: mv.busy, onclick: enableMemoryModel }, L("启用", "Enable")),
        );

  const advDetails = h("details", {
    class: "card adv-details",
    id: "adv-details",
    open: S.adv,
    ontoggle: (e) => { S.adv = e.currentTarget.open; },
  },
  h("summary", { class: "row click adv-summary" },
    h("span", { class: "grow" },
      h("span", { class: "t" }, L("高级设置与维护", "Advanced & maintenance")),
      h("span", { class: "sub" }, L("本地语义模型、MCP 接入、恢复密钥、历史版本与完整性校验", "Local semantic model, MCP integration, recovery key, versions & verify"))),
    h("span", { class: "chev" }, IC.chev())),
  h("div", { class: "adv-body" }, [
    semModelRow,
    keyRow,
    row(
      L("接入 AI 工具（MCP）", "Connect AI tools (MCP)"),
      L("配置到 Claude Code 或 Codex，让 AI 调用 recall_memory 搜索历史对话中的技术决策与排障记录", "Configure hibernut MCP in Claude Code or Codex for recall_memory"),
      h("span", { class: "actions" },
        h("button", { type: "button", class: "btn ghost sm", onclick: () => mcpInstall(["claude"]) }, brandSvg("claude", 13), "Claude Code"),
        h("button", { type: "button", class: "btn ghost sm", onclick: () => mcpInstall(["codex"]) }, brandSvg("codex", 13), "Codex")),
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
      L("重建检索索引", "Rebuild search index"),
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
      L("强度越高越节省空间", "Higher compression saves more disk space"),
      select("compression", level, [["fast", L("快速", "Fast")], ["balanced", L("均衡", "Balanced")], ["max", L("最高", "Strongest")]]),
    ),
    row(
      L("清理过期历史快照", "Prune old snapshots"),
      L("按保留策略回收超出期限的历史版本空间", "Reclaim disk space from snapshots older than retention rules"),
      h("button", {
        type: "button",
        class: "btn ghost sm",
        onclick: () => runJob("/api/prune", {}, (j) => toast(
          j.error || ((j.result && j.result.bytes_freed > 0)
            ? L(`已回收 ${bytes(j.result.bytes_freed)}`, `Freed ${bytes(j.result.bytes_freed)}`)
            : L("没有可回收的过期快照", "No expired snapshots to prune")),
          j.error ? "err" : "ok",
        )),
      }, L("清理", "Prune")),
    ),
    row(
      L("完整加密校验", "Verify backups"),
      L("逐块解密核对所有会话归档与备份包完整性", "Decrypt and verify integrity of every backup chunk"),
      h("button", {
        type: "button",
        class: "btn ghost sm",
        onclick: () => runJob("/api/verify", {}, (j) => toast(
          j.error || (j.result.problems.length ? L(`发现 ${j.result.problems.length} 个问题`, `Found ${enPl(j.result.problems.length, "issue")}`) : L(`${j.result.snapshots} 个快照全部完好`, `All ${enPl(j.result.snapshots, "snapshot")} intact`)),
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
      L("数据文件夹", "Data folder"),
      h("span", { class: "sub mono", "data-tip": c.paths && c.paths.data }, tilde(c.paths && c.paths.data)),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => reveal("data") }, L("打开", "Open")),
    ),
  ]));

  out.push(advDetails);
  return out;
}

async function confirmMemoryRebuild() {
  const yes = await ask({
    title: L("重建检索索引？", "Rebuild search index?"),
    body: L("将重新切分所有会话并建立双语检索索引，原始会话与加密备份不受影响。", "Re-chunks and re-indexes all sessions for verbatim recall. Originals and backups stay untouched."),
    ok: L("重建", "Rebuild"),
  });
  if (!yes) return;
  runJob("/api/memory/rebuild", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(err.msg || L("重建失败", "Rebuild failed"), "err"); return; }
    toast(L("检索索引已重建", "Search index rebuilt"), "ok");
    loadMemoryStatus();
    if (S.find.q.trim()) runRecall();
  });
}

async function reveal(what) {
  try { await api("/api/reveal", { body: { what } }); } catch (e) { toast(e.message, "err"); }
}

/** What runs in the background, in words. */
function schedulerRow(c, row) {
  const sc = c.scheduler || {};
  const every = sc.configured_interval_min || c.backup_interval_min;
  const reason = sc.reason;
  const idle = c.auto_archive_days == null && !(c.auto_backup && c.destinations.length);
  let state, tone = "gray", act = null;
  if (!sc.running) {
    state = schedulerStart();
    if (!idle) tone = "orange";
  } else if (reason === "paused") {
    state = L("已暂停，不会自动备份或归档。", "Paused. Nothing is backed up or archived automatically.");
    act = h("button", { type: "button", class: "btn ghost sm", id: "sched-resume", onclick: () => setKey("paused", "off") }, L("继续运行", "Resume"));
  } else if (reason === "onboarding") {
    state = L("运行中。还没有选择旧会话怎么处理，所以不会自动归档。", "Running. Old sessions aren't archived automatically until you choose how to handle them.");
    act = h("button", { type: "button", class: "btn ghost sm", onclick: () => go("home") }, L("去选择", "Choose"));
  } else if (reason === KEY_UNSAVED) {
    state = L("运行中。保存恢复密钥后才会自动归档。", "Running. Auto-archive waits until you have saved your recovery key.");
    tone = "orange";
    act = h("button", { type: "button", class: "btn sm", id: "sched-key", onclick: () => recoveryKeyDialog() }, L("保存恢复密钥…", "Save recovery key…"));
  } else if (reason === "waiting_for_job") {
    state = L("运行中，正在等另一项任务结束。", "Running, waiting for another task to finish.");
    tone = "";
  } else if (sc.working) {
    state = L("运行中，正在检查。", "Running, checking now.");
    tone = "";
  } else {
    state = idle
      ? L("运行中。自动归档和自动备份都没有开启，所以没有要做的。", "Running. Auto-archive and automatic backup are both off, so there is nothing to do.")
      : L(`运行中，每 ${every} 分钟检查一次。`, `Running, checks every ${enPl(every, "minute")}.`)
        + (reason === "nothing_to_do" ? L("上次检查没有要备份或归档的。", " Nothing to back up or archive last time.") : "");
    tone = idle ? "gray" : "";
  }
  const times = [
    sc.last_success ? L(`上次成功 ${ago(sc.last_success)}`, `Last success ${ago(sc.last_success)}`) : L("还没有成功检查过", "No successful check yet"),
    sc.next_check ? L(`下次检查 ${clock(Math.max(sc.next_check, Date.now()))}`, `Next check ${clock(Math.max(sc.next_check, Date.now()))}`) : null,
  ].filter(Boolean).join(" · ");
  return row(
    h("span", { class: "with-dot" }, h("span", { class: "dot " + tone }), L("后台运行状态", "Background checks")),
    h("span", { class: "sub wrap", id: "sched-state" }, state,
      h("br"), times,
      sc.last_error ? [h("br"), h("span", { class: "danger-text selectable" }, L(`上次出错（${ago(sc.last_error_at)}）：`, `Last problem (${ago(sc.last_error_at)}): `), sc.last_error)] : null),
    act,
  );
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
  if (S.update && S.update.error) toast(L("检查更新失败：", "Could not check for updates: ") + S.update.error, "err");
  else if (S.update && !S.update.available) toast(L(`已是最新版本（${S.update.current}）`, `Up to date (${S.update.current})`), "ok");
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
  } catch (e) {
    toast(L("没能保存：", "Not saved: ") + e.message, "err");
    paint(); // or a list would go on showing what wasn't saved
  }
}

async function removeDest(name) {
  const yes = await ask({
    title: L(`移除备份位置「${name}」？`, `Remove backup location “${name}”?`),
    body: L("备份盘上已有的加密文件不会删除。若有仅存于该备份盘的已归档会话，建议先恢复到本地。", "Existing encrypted files on the destination will not be deleted. Restore any sessions stored only there first."),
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

/** Why a backup location couldn't be added, with what to do. */
function locationError(e) {
  if (e.code === "no_wrapped_key") {
    return L("这里已有用另一把密钥加密的备份，但缺少可用的密钥文件，备份密码打不开它们。可以在原来那台电脑的「设置 → 备份密码」里重新设一次；或者在这台电脑的终端运行 hibernut key recover，输入恢复密钥。然后再添加一次。",
      "There are backups here under another key, and the key file a passphrase would open is missing or damaged. Either set the backup passphrase again on the first computer (Settings, Backup passphrase), or run hibernut key recover in a terminal on this one and enter the recovery key. Then add this location again.");
  }
  if (e.code === "passphrase_short") return L("至少要 8 个字符。", "Use at least 8 characters.");
  return e.message;
}

/** Adds a backup location, asking for the backup passphrase if one is needed. Null: the user gave up. */
async function addLocation(body, place) {
  try {
    return await api("/api/destinations", { body });
  } catch (e) {
    if (!["passphrase_new", "passphrase_existing", "passphrase_wrong"].includes(e.code)) throw e;
    return passphraseDialog({ code: e.code, place, send: (passphrase) => api("/api/destinations", { body: { ...body, passphrase } }) });
  }
}

function locationAdded(r) {
  S.addDest = "";
  S.destDraft = {};
  S.destError = S.onb.error = "";
  S.passSet = true;
  refresh(); // so that it is listed while the first backup runs
  runJob("/api/backup", {}, (j) => backupDone(j, !r.joined), true);
  if (r.joined) {
    // Said in a dialog: a recovery key saved before is no longer the right one.
    ask({
      title: L(`已连接「${r.name}」里的备份`, `Connected to the backups in “${r.name}”`),
      body: L("正在读取那里的会话。这台电脑现在和它们共用同一把恢复密钥，之前这台电脑自己的那把不再使用。", "Reading the sessions there now. This computer now shares their recovery key, and the one it had before is no longer used."),
      ok: L("知道了", "Got it"),
      cancel: null,
    });
  } else toast(L(`已添加「${r.name}」，正在做第一次加密备份…`, `Added “${r.name}”. Making the first encrypted backup…`), "info");
}

async function changePassphrase() {
  const r = await passphraseDialog({
    change: S.passSet === false ? L("设置备份密码", "Set a backup passphrase") : L("更改备份密码", "Change the backup passphrase"),
    send: (passphrase) => api("/api/key/passphrase", { body: { passphrase } }),
  });
  if (!r) return;
  S.passSet = true;
  const list = r.destinations || [];
  await ask({
    title: r.ok ? L("备份密码已更新", "Backup passphrase updated") : L("备份密码已更新，但有的位置还没更新到", "Passphrase updated, but not everywhere yet"),
    extra: list.length
      ? h("ul", { class: "plain places" }, list.map((d) => h("li", {},
          toneIcon(d.error ? "warn" : "ok"),
          h("span", {}, h("strong", {}, d.destination), " ", d.error
            ? L(`还没更新，下次同步时会补上：${d.error}`, `not yet, the next sync will do it: ${d.error}`)
            : L("已更新", "updated")))))
      : h("p", {}, L("之后添加的备份位置会使用它。", "Backup locations you add later will use it.")),
    ok: L("完成", "Done"),
    cancel: null,
  });
  loadSettings();
}

/** A form field whose text survives a repaint of the page. */
function draftInput(k, attrs) {
  const id = "dest-" + k.replace(/_/g, "-");
  return h("input", { type: "text", autocomplete: "off", ...attrs, id, value: S.destDraft[k] || "", oninput: (e) => { S.destDraft[k] = e.target.value; } });
}

function folderField() {
  const path = draftInput("path", { placeholder: L("选择文件夹，或粘贴绝对路径", "Choose a folder, or paste an absolute path") });
  const fill = (p) => { path.value = p; S.destDraft.path = p; };
  const choose = h("button", {
    type: "button",
    class: "btn ghost",
    onclick: async () => {
      choose.disabled = true;
      try {
        const r = await api("/api/pick-folder", { body: {} });
        if (r.path) fill(r.path);
      } catch (e) { toast(e.message, "err"); }
      choose.disabled = false;
    },
  }, L("选择…", "Choose…"));
  ensureVolumesLoaded();
  const vols = S.volumes || [];
  return h("div", { class: "field full" },
    h("label", { for: "dest-path" }, L("文件夹", "Folder")),
    h("span", { class: "pickrow" }, path, choose),
    vols.length
      ? h("span", { class: "drives" }, h("span", { class: "muted" }, L("检测到：", "Detected: ")),
          vols.map((v) => h("button", { type: "button", class: "btn ghost sm", "data-tip": v.path, onclick: () => fill(v.path.replace(/\/+$/, "") + "/hibernut") }, IC.drive(), v.name)))
      : null);
}

function destForm() {
  const kinds = [
    ["folder", L("文件夹 / 移动硬盘 / NAS", "Folder / external drive / NAS")],
    ["webdav", "WebDAV"],
    ["s3", L("对象存储（S3 / R2 / OSS / COS）", "Object storage (S3 / R2 / OSS / COS)")],
  ];
  const input = (k, label, ph, type, full) => h("label", { class: "field" + (full ? " full" : "") }, label, draftInput(k, { type: type || "text", placeholder: ph || "" }));
  const opt = L("（可选）", " (optional)");
  const keys = {
    folder: ["path"],
    webdav: ["endpoint", "username", "password", "root"],
    s3: ["endpoint", "bucket", "region", "access_key_id", "secret_access_key", "root"],
  }[S.addDest];
  const fields = {
    folder: () => [folderField()],
    webdav: () => [
      input("endpoint", L("地址", "URL"), "https://dav.example.com/remote.php/dav/files/me/", "text", true),
      input("username", L("账号", "Username")),
      input("password", L("密码", "Password"), "", "password"),
      input("root", L("子目录", "Subfolder") + opt, "hibernut-store"),
    ],
    s3: () => [
      input("endpoint", "Endpoint", "https://<account>.r2.cloudflarestorage.com", "text", true),
      input("bucket", "Bucket"),
      input("region", "Region" + opt, "auto"),
      input("access_key_id", "Access Key ID"),
      input("secret_access_key", "Secret Access Key", "", "password"),
      input("root", L("子目录", "Subfolder") + opt, "hibernut-store"),
    ],
  }[S.addDest]();
  const kindSel = h("select", { class: "pick", id: "dest-kind", onchange: (e) => { S.addDest = e.target.value; S.destError = ""; paint(); } },
    kinds.map(([v, l]) => h("option", { value: v, selected: v === S.addDest }, l)));
  const err = h("p", { class: "full dlg-err", id: "dest-err", role: "alert", hidden: !S.destError }, S.destError);
  const okB = h("button", {
    type: "button",
    class: "btn",
    id: "dest-save",
    disabled: S.destBusy,
    onclick: async () => {
      const val = (k) => String(S.destDraft[k] || "").trim();
      const body = { type: S.addDest, name: val("name") || null };
      for (const k of keys) body[k] = val(k);
      // The server checks the rest; this is only what it can't word better.
      if (!val(keys[0])) {
        S.destError = S.addDest === "folder" ? L("先选择或填写一个文件夹。", "Choose or enter a folder first.") : L("先填写地址。", "Enter the address first.");
        paint();
        $("dest-" + keys[0]).focus({ preventScroll: true });
        return;
      }
      S.destError = S.onb.error = "";
      S.destBusy = true;
      paint();
      try {
        const r = await addLocation(body, body.name || (S.addDest === "folder" ? projName(body.path) : S.addDest === "webdav" ? "WebDAV" : body.bucket || "S3"));
        S.destBusy = false;
        if (r) locationAdded(r);
      } catch (e) {
        S.destBusy = false;
        S.destError = locationError(e);
      }
      paint();
      // It was switched off meanwhile, and a disabled button can't keep the focus.
      if ($("dest-save") && !S.dlg) $("dest-save").focus({ preventScroll: true });
    },
  }, S.destBusy ? L("正在测试…", "Testing…") : L("测试并添加", "Test and add"));
  return h("div", { class: "form" },
    h("label", { class: "field" }, L("类型", "Type"), kindSel),
    h("label", { class: "field" }, L("名称", "Name") + opt, draftInput("name", {})),
    fields,
    h("span", { class: "full muted small" },
      L("上传前先在本机加密，那边读不到内容。Google Drive 请在终端添加：", "Encrypted on this computer before upload, so nobody can read it there. Add Google Drive in a terminal: "),
      h("span", { class: "cmd" }, "hibernut dest add gdrive")),
    err,
    h("div", { class: "full actions end" },
      h("button", { type: "button", class: "btn ghost", onclick: () => { S.addDest = ""; S.destDraft = {}; S.destError = S.onb.error = ""; paint(); } }, L("取消", "Cancel")),
      okB));
}

// ------------------------------------------------------------------ Usage Ledger + Editorial Retina Canvas Share Card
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
    h("div", { class: "seg segs", "data-seg": "usage-range", role: "group", "aria-label": L("时间范围", "Time range") },
      ranges.map(([id, label]) => h("button", {
        type: "button",
        id: "usage-range-" + id,
        class: u.range === id ? "on" : "",
        "aria-pressed": String(u.range === id),
        onclick: () => pick({ range: id }),
      }, label))),
    h("span", { class: "sp" }),
    h("span", { class: "fsel" },
      h("select", { id: "usage-agent", class: "pick", "aria-label": L("工具", "Tool"), onchange: (e) => pick({ agent: e.target.value }) },
        h("option", { value: "" }, L("全部工具", "All tools")),
        Object.entries(AG).map(([k, a]) => h("option", { value: k, selected: u.agent === k }, a.name))),
      h("button", {
        type: "button",
        id: "open-share-card",
        class: "btn",
        onclick: () => openShareModal(shareRange),
      }, IC.card(), L("生成分享卡", "Share card"))))];

  if (u.session) {
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow t" }, L("仅查看会话：", "Filtered to session: "), u.session.title || L("(无标题)", "(untitled)")),
      h("button", { type: "button", class: "btn ghost", onclick: () => pick({ session: null }) }, L("查看全部会话", "All sessions")))));
  }
  if (!r && u.error) {
    return [...out, h("section", { class: "card" }, h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("读取用量出错：", "Could not load usage: ") + u.error),
      h("button", { type: "button", id: "usage-retry", class: "btn", onclick: () => loadUsage() }, L("重试", "Try again"))))];
  }
  if (!r) return [...out, h("section", { class: "card" }, h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")))];

  const sc = S.ov && S.ov.scanning;
  if (!r.ready) {
    const done = sc && sc.stage === "usage" && sc.total > 0 ? Math.round((sc.done / sc.total) * 100) : 0;
    out.push(h("section", { class: "card" }, h("div", { class: "free" }, h("span", { class: "spin" }),
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("正在首次统计所有会话的 Token 用量，数字会陆续更新。", "Counting tokens across all sessions for the first time — numbers update automatically.")),
        h("div", { class: "bar" + (done ? "" : " indet") }, h("span", { style: `width:${Math.max(3, done)}%` }))))));
  }
  const t = r.total;
  if (!t.calls) {
    if (r.ready) {
      out.push(h("section", { class: "card" }, h("div", { class: "empty" },
        h("span", { class: "ic" }, IC.chart()),
        h("span", { class: "h" }, L("该时间段内暂无 Token 记录", "No tokens recorded in this period")))));
    }
    return out;
  }

  const body = h("div", { class: "usage" + (u.stale ? " stale" : "") },
    h("section", { class: "card tiles four" },
      tile(fmtTok(t.input + t.output), "Tokens", L(`输入 ${fmtTok(t.input)} · 输出 ${fmtTok(t.output)}`, `${fmtTok(t.input)} in · ${fmtTok(t.output)} out`)),
      tile(fmtTok(t.cache_read), L("缓存读取", "Cache read"), L(`命中率 ${hitRate(t)}`, `${hitRate(t)} hit rate`)),
      tile(n(t.calls), L("请求次数", "Requests"), t.reasoning ? L(`思考 ${fmtTok(t.reasoning)}（含在输出）`, `${fmtTok(t.reasoning)} thinking, in output`) : L("去重后实际请求", "Deduplicated calls")),
      tile(fmtUsd(t), L("API 标价折算", "API list-price equiv."), t.unpriced_calls ? L(`${n(t.unpriced_calls)} 次无公开牌价`, `${requestsEn(t.unpriced_calls)} unpriced`) : L("折算参考，非实际账单", "Reference value, not a bill"))),
    usageChart(r),
    usageTable(r),
    h("p", { class: "note" }, L(
      "仅统计本机用量（含子代理与后台任务）。折算金额按各厂商公开 API 标价估算；会话归档或清理后，历史用量记录依然完整保留。",
      "Counts usage on this Mac (including sub-agents and background runs) at public API list prices. Usage totals persist even after sessions are archived.",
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
    const line = (key, v, l) => h("span", { class: "tl" }, key ? h("i", { class: key }) : null, h("b", {}, v), l);
    tipEl = h("div", { class: "chart-tip" },
      h("span", { class: "when" }, bucketLabel(b.start, r.unit)),
      line("out", fmtTok(b.output), L("输出", "output")),
      line("in", fmtTok(b.input), L("输入", "input")),
      line("", fmtTok(b.cache_read), L("缓存读取", "cache read")),
      b.calls ? line("", fmtUsd(b), L("标价折算", "list equiv.")) : null);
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
      h("span", { class: "legend" }, h("i", { class: "out" }), L("输出", "Output"), h("i", { class: "in" }), L("输入", "Input"))),
    h("div", { class: "chart-body" },
      h("div", { class: "yaxis", "aria-hidden": "true" }, [top, top / 2, 0].map((v) => h("span", {}, fmtTok(v).replace(".0", "")))),
      plot),
    h("div", { class: "xaxis", "aria-hidden": "true" }, bs.map((b, i) => h("span", {}, i % step === 0 ? h("em", {}, bucketLabel(b.start, r.unit, true)) : null))),
    live);
}

function usageTable(r) {
  const u = S.use;
  const time = { hour: L("小时", "Hour"), day: L("日期", "Day"), month: L("月份", "Month") }[r.unit];
  const tabs = [["model", L("模型", "Model")], ["tool", L("工具", "Tool")], ["time", time], ["request", L("请求明细", "Requests")]];
  const rows = u.by === "tool"
    ? r.agents.map((a) => ({ name: a.name, agentKey: a.agent, s: a }))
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
    h("div", { class: "seg", "data-seg": "usage-by", role: "group", "aria-label": L("分组", "Group by") },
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
      h("tbody", {}, rows.map(({ name, sub, agentKey, s }) => h("tr", {},
        h("th", { scope: "row" },
          agentKey
            ? h("div", { class: "nm-cell" }, brandMark(agentKey, true, false), h("div", { class: "nm-text" }, h("span", { class: "nm" }, name)))
            : [h("span", { class: "nm" }, name), sub ? h("span", { class: "sub" }, sub) : null]),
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
      [["newest", L("最新优先", "Newest first")], ["tokens", L("Token 最多", "Most tokens")], ["slowest", L("耗时最长", "Slowest")]]
        .map(([v, l]) => h("option", { value: v, selected: u.sort === v }, l)))));
  if (!u.reqs) return h("section", { class: "card" }, head, h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")));
  const { items, total } = u.reqs;
  if (!items.length) return h("section", { class: "card" }, head, h("div", { class: "empty" }, h("span", { class: "h" }, L("没有符合条件的请求", "No matching requests"))));
  const cols = [L("模型", "Model"), L("时间", "Time"), L("输入", "Input"), L("输出", "Output"), L("缓存读取", "Cache read"), L("耗时", "Duration"), L("标价折算", "List equiv.")];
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
        ? h("button", { type: "button", id: "usage-more", class: "btn ghost sm", onclick: () => pickUsage({ limit: Math.min(500, u.limit + 100), open: u.open }) }, L("加载更多", "Show more"))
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
    [L("发送上下文", "Context sent"), L(`${n(prompt)} tokens，${hitRate(q)} 来自缓存`, `${n(prompt)} tokens, ${hitRate(q)} from cache`)],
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
        class: "btn ghost sm",
        onclick: () => openTranscript({ key: q.session, title: q.title }),
      }, L("查看对话内容", "Open transcript")) : null,
      S.use.session ? null : h("button", {
        type: "button",
        class: "btn ghost sm",
        onclick: () => { pickUsage({ session: { key: q.session, title: q.title }, range: "all" }); $("pane").scrollTop = 0; },
      }, L("仅看此会话请求", "Filter to this session"))));
}

// ------------------------------------------------------------------ Editorial 2x Retina <canvas> Usage Share Card
/** Strictly sanitize model identifiers so no path/email/username can ever appear on a share card. */
function safeShareModelName(raw) {
  const s = String(raw || "").trim();
  if (!s) return L("未知模型", "Unknown model");
  if (s.includes("@") || s.startsWith("/") || s.startsWith("~") || /^[A-Za-z]:\\/.test(s)) {
    const tail = s.split(/[\\/@:]/).filter(Boolean).pop() || "";
    return tail.replace(/[^A-Za-z0-9._-]/g, "").slice(0, 28) || L("自定义模型", "Custom model");
  }
  const last = s.includes("/") ? s.split("/").pop() : s;
  const clean = last.replace(/[^A-Za-z0-9._ -]/g, "").trim();
  return (clean.length > 28 ? clean.slice(0, 27) + "…" : clean) || L("未知模型", "Unknown model");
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

function drawCanvasBrandMark(ctx, agentKey, x, y, boxSize, pal) {
  roundRectPath(ctx, x, y, boxSize, boxSize, 6);
  ctx.fillStyle = pal.tileBg;
  ctx.fill();
  ctx.strokeStyle = pal.hairline;
  ctx.lineWidth = 1;
  ctx.stroke();

  if (typeof Path2D !== "function") return;
  const iconPx = Math.round(boxSize * 0.62);
  const pad = (boxSize - iconPx) / 2;
  ctx.save();
  ctx.translate(x + pad, y + pad);
  ctx.scale(iconPx / 24, iconPx / 24);
  if (agentKey === "claude") {
    ctx.fillStyle = "#D97757";
    ctx.fill(new Path2D(BRAND_PATHS.claude));
  } else if (agentKey === "codex") {
    ctx.fillStyle = pal.fg1;
    ctx.fill(new Path2D(BRAND_PATHS.codex), "evenodd");
  } else {
    const p = new Path2D(BRAND_PATHS.agy);
    const g1 = ctx.createLinearGradient(5, 3, 17, 20);
    g1.addColorStop(0, "#FBBC04");
    g1.addColorStop(0.28, "#FC413D");
    g1.addColorStop(0.62, "#3186FF");
    g1.addColorStop(1, "#3186FF");
    ctx.fillStyle = g1;
    ctx.fill(p);
    const g2 = ctx.createRadialGradient(6, 9, 0.5, 6, 9, 8);
    g2.addColorStop(0, "rgba(0, 185, 92, 0.92)");
    g2.addColorStop(1, "rgba(0, 185, 92, 0)");
    ctx.fillStyle = g2;
    ctx.fill(p);
  }
  ctx.restore();
}

function drawShareCard(canvas, report, theme, range) {
  const W = 1200;
  const H = 675;
  const SCALE = 2; // 2x Retina (2400x1350 physical pixels)
  canvas.width = W * SCALE;
  canvas.height = H * SCALE;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.scale(SCALE, SCALE);

  const dark = theme !== "light";
  const pal = dark
    ? {
        ground: "#111113",
        surface: "#17171A",
        tileBg: "#1F1F24",
        hairline: "rgba(255, 255, 255, 0.09)",
        frameEdge: "rgba(255, 255, 255, 0.12)",
        fg1: "#F2F2F4",
        fg2: "#B4B4BC",
        fg3: "#868690",
        track: "rgba(255, 255, 255, 0.07)",
        pillBg: "#202026",
        pillFg: "#D0D0D8",
        accent: "#4B7BE5",
        bar2: "#6F7482",
        bar3: "#484C58",
        codexBar: "#9E9EA8",
        logoBg: "#F2F2F4",
        logoFg: "#17171A",
      }
    : {
        ground: "#F6F4EF",
        surface: "#FCFBF8",
        tileBg: "#F3F1EB",
        hairline: "rgba(24, 23, 20, 0.09)",
        frameEdge: "rgba(24, 23, 20, 0.12)",
        fg1: "#18181B",
        fg2: "#4A4944",
        fg3: "#72706A",
        track: "rgba(24, 23, 20, 0.07)",
        pillBg: "#EFECE4",
        pillFg: "#3D3C38",
        accent: "#2554C7",
        bar2: "#7E7D75",
        bar3: "#AEACA3",
        codexBar: "#3F3F46",
        logoBg: "#18181B",
        logoFg: "#FCFBF8",
      };

  const fontSans = '-apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", "Helvetica Neue", sans-serif';
  const fontMono = 'ui-monospace, "SF Mono", Menlo, Consolas, monospace';

  // Flat editorial stock ground + crisp inner archival sheet (zero radial glows, zero hue gradients)
  ctx.fillStyle = pal.ground;
  ctx.fillRect(0, 0, W, H);

  roundRectPath(ctx, 28, 28, W - 56, H - 56, 18);
  ctx.fillStyle = pal.surface;
  ctx.fill();
  ctx.strokeStyle = pal.frameEdge;
  ctx.lineWidth = 1;
  ctx.stroke();

  const hRule = (y) => {
    ctx.beginPath();
    ctx.moveTo(64, y + 0.5);
    ctx.lineTo(W - 64, y + 0.5);
    ctx.strokeStyle = pal.hairline;
    ctx.lineWidth = 1;
    ctx.stroke();
  };
  const vRule = (x, y1, y2) => {
    ctx.beginPath();
    ctx.moveTo(x + 0.5, y1);
    ctx.lineTo(x + 0.5, y2);
    ctx.strokeStyle = pal.hairline;
    ctx.lineWidth = 1;
    ctx.stroke();
  };

  // Header band (y = 56..108)
  roundRectPath(ctx, 64, 58, 34, 34, 8);
  ctx.fillStyle = pal.logoBg;
  ctx.fill();
  if (typeof Path2D === "function") {
    ctx.save();
    ctx.translate(64, 58);
    ctx.scale(34 / 28, 34 / 28);
    ctx.fillStyle = pal.logoFg;
    ctx.fill(new Path2D("M8 17c0-4 3-7 7-7 2.5 0 4.5 1.5 5 3.5-1.5-.8-3.2-.6-4.3.5-1.4 1.4-1.2 3.6.2 4.8-2.4 1.6-7.9 1.2-7.9-1.8z"));
    ctx.restore();
  }

  ctx.textBaseline = "middle";
  ctx.fillStyle = pal.fg1;
  ctx.font = `600 21px ${fontSans}`;
  ctx.fillText("hibernut", 110, 75);

  const brandW = ctx.measureText("hibernut").width;
  ctx.fillStyle = pal.fg3;
  ctx.font = `400 14.5px ${fontSans}`;
  ctx.fillText(L("·  本地 AI 编程记忆与 Token 用量", "·  Local AI Coding Memory & Token Usage"), 110 + brandW + 10, 75);

  const rangeLabel = {
    "30d": L("近 30 天", "Last 30 days"),
    "7d": L("近 7 天", "Last 7 days"),
    all: L("全部累计", "All time"),
  }[range] || L("近 30 天", "Last 30 days");

  ctx.font = `500 13.5px ${fontSans}`;
  const pillW = Math.ceil(ctx.measureText(rangeLabel).width) + 28;
  const pillX = W - 64 - pillW;
  roundRectPath(ctx, pillX, 60, pillW, 30, 7);
  ctx.fillStyle = pal.pillBg;
  ctx.fill();
  ctx.strokeStyle = pal.hairline;
  ctx.lineWidth = 1;
  ctx.stroke();
  ctx.fillStyle = pal.pillFg;
  ctx.textAlign = "center";
  ctx.fillText(rangeLabel, pillX + pillW / 2, 75);
  ctx.textAlign = "left";

  hRule(114);

  // Totals extraction (pure numbers only — zero private strings)
  const tot = (report && report.total) || { input: 0, output: 0, cache_read: 0, calls: 0, cost: 0, unpriced_calls: 0 };
  const freshTokens = (tot.input || 0) + (tot.output || 0);
  const promptSum = (tot.input || 0) + (tot.cache_read || 0);
  const cachePct = promptSum > 0 ? Math.round(((tot.cache_read || 0) / promptSum) * 100) + "%" : "0%";
  const costText = fmtUsd(tot) === "—" ? "$0.00" : fmtUsd(tot);

  // Upper KPI Band (3 hairline-divided editorial columns, y = 136..268)
  ctx.fillStyle = pal.fg3;
  ctx.font = `500 14px ${fontSans}`;
  ctx.fillText(L("累计消耗 Token（输入 + 输出）", "Total tokens (input + output)"), 64, 148);

  ctx.fillStyle = pal.fg1;
  ctx.font = `600 62px ${fontSans}`;
  ctx.fillText(fmtTok(freshTokens), 62, 202);

  ctx.fillStyle = pal.fg2;
  ctx.font = `400 14.5px ${fontMono}`;
  ctx.fillText(
    L(`输入 ${fmtTok(tot.input || 0)}  ·  输出 ${fmtTok(tot.output || 0)}  ·  缓存读取 ${fmtTok(tot.cache_read || 0)}`,
      `In ${fmtTok(tot.input || 0)}  ·  Out ${fmtTok(tot.output || 0)}  ·  Cache ${fmtTok(tot.cache_read || 0)}`),
    64,
    252,
  );

  vRule(624, 136, 268);

  // Column 2: API List-Price Equiv. (clean primary ink)
  ctx.fillStyle = pal.fg3;
  ctx.font = `500 14px ${fontSans}`;
  ctx.fillText(L("API 标价折算", "API list-price equiv."), 654, 148);

  ctx.fillStyle = pal.fg1;
  ctx.font = `600 36px ${fontSans}`;
  ctx.fillText(approxUsd(costText), 654, 202);

  ctx.fillStyle = pal.fg2;
  ctx.font = `400 14px ${fontSans}`;
  ctx.fillText(L(`${n(tot.calls || 0)} 次模型请求`, enPl(tot.calls || 0, "model request")), 654, 252);

  vRule(922, 136, 268);

  // Column 3: Cache Hit Rate (clean primary ink)
  ctx.fillStyle = pal.fg3;
  ctx.font = `500 14px ${fontSans}`;
  ctx.fillText(L("缓存命中率", "Cache hit rate"), 952, 148);

  ctx.fillStyle = pal.fg1;
  ctx.font = `600 36px ${fontSans}`;
  ctx.fillText(cachePct, 952, 202);

  ctx.fillStyle = pal.fg2;
  ctx.font = `400 14px ${fontSans}`;
  ctx.fillText(L("上下文缓存复用", "Prompt cache reuse"), 952, 252);

  hRule(290);

  // Lower Two-Column Breakdown (y = 314..554, split by vertical hairline at x = 584)
  vRule(584, 314, 554);

  // Left Column: Tool Breakdown with Official Vector Path2D Marks
  ctx.fillStyle = pal.fg3;
  ctx.font = `500 14px ${fontSans}`;
  ctx.fillText(L("工具构成", "By tool"), 64, 328);

  const rawAgents = Array.isArray(report && report.agents) ? report.agents : [];
  const toolOrder = ["claude", "codex", "agy"];
  const toolBarColors = { claude: "#D97757", codex: pal.codexBar, agy: pal.accent };
  const toolRows = toolOrder.map((key) => {
    const found = rawAgents.find((a) => a.agent === key);
    const tks = found ? ((found.input || 0) + (found.output || 0)) : 0;
    return { key, name: AG[key].name, tokens: tks, color: toolBarColors[key] };
  }).sort((a, b) => b.tokens - a.tokens);

  const toolSum = Math.max(toolRows.reduce((acc, x) => acc + x.tokens, 0), 1);

  const barX = 64;
  const barY = 352;
  const barW = 488;
  const barH = 10;
  roundRectPath(ctx, barX, barY, barW, barH, 5);
  ctx.fillStyle = pal.track;
  ctx.fill();

  const activeTools = toolRows.filter((t) => t.tokens > 0);
  if (activeTools.length) {
    ctx.save();
    roundRectPath(ctx, barX, barY, barW, barH, 5);
    ctx.clip();
    let curX = barX;
    activeTools.forEach((tr, idx) => {
      const segW = idx === activeTools.length - 1 ? (barX + barW - curX) : Math.max(6, Math.round((tr.tokens / toolSum) * barW));
      ctx.fillStyle = tr.color;
      ctx.fillRect(curX, barY, Math.max(0, segW - (idx < activeTools.length - 1 ? 2 : 0)), barH);
      curX += segW;
    });
    ctx.restore();
  }

  toolRows.forEach((tr, idx) => {
    const ry = 402 + idx * 56;
    drawCanvasBrandMark(ctx, tr.key, barX, ry - 14, 28, pal);

    ctx.fillStyle = pal.fg1;
    ctx.font = `500 16px ${fontSans}`;
    ctx.fillText(tr.name, barX + 40, ry);

    const pctNum = freshTokens > 0 ? Math.round((tr.tokens / toolSum) * 100) : 0;
    const pctStr = tr.tokens > 0 && pctNum === 0 ? "<1%" : `${pctNum}%`;
    ctx.textAlign = "right";
    ctx.fillStyle = pal.fg1;
    ctx.font = `500 15.5px ${fontMono}`;
    ctx.fillText(fmtTok(tr.tokens), barX + barW - 60, ry);
    ctx.fillStyle = pal.fg3;
    ctx.font = `400 14.5px ${fontMono}`;
    ctx.fillText(pctStr, barX + barW, ry);
    ctx.textAlign = "left";
  });

  // Right Column: Top 3 Models (single-hue hierarchy: accent on #1, neutral steps on #2 & #3)
  const mBarX = 616;
  const mBarW = 520;
  ctx.fillStyle = pal.fg3;
  ctx.font = `500 14px ${fontSans}`;
  ctx.fillText(L("主力模型", "Top models"), mBarX, 328);

  const models = (Array.isArray(report && report.models) ? report.models : []).slice(0, 3);
  const topModelTokens = Math.max(...models.map((m) => (m.input || 0) + (m.output || 0)), 1);

  if (!models.length) {
    ctx.fillStyle = pal.fg3;
    ctx.font = `400 15px ${fontSans}`;
    ctx.fillText(L("该周期暂无模型记录", "No model usage in this period"), mBarX, 434);
  } else {
    models.forEach((m, idx) => {
      const my = 374 + idx * 66;
      const mTok = (m.input || 0) + (m.output || 0);
      const pctNum = freshTokens > 0 ? Math.round((mTok / Math.max(freshTokens, 1)) * 100) : 0;
      const pctStr = mTok > 0 && pctNum === 0 ? "<1%" : `${pctNum}%`;

      ctx.fillStyle = pal.fg1;
      ctx.font = `500 15px ${fontMono}`;
      ctx.fillText(safeShareModelName(m.model), mBarX, my);

      ctx.textAlign = "right";
      ctx.fillStyle = pal.fg2;
      ctx.font = `400 14.5px ${fontMono}`;
      ctx.fillText(`${fmtTok(mTok)}  ${pctStr}`, mBarX + mBarW, my);
      ctx.textAlign = "left";

      roundRectPath(ctx, mBarX, my + 17, mBarW, 7, 3.5);
      ctx.fillStyle = pal.track;
      ctx.fill();

      const fillW = Math.max(8, Math.round((mTok / topModelTokens) * mBarW));
      roundRectPath(ctx, mBarX, my + 17, fillW, 7, 3.5);
      ctx.fillStyle = idx === 0 ? pal.accent : idx === 1 ? pal.bar2 : pal.bar3;
      ctx.fill();
    });
  }

  hRule(576);

  // Editorial Footer (zero private paths, hostnames, emails, titles, or "0 B freed")
  const o = S.ov || {};
  const mem = o.memory || S.mem.status || {};
  const remembered = Math.max(Number(o.sessions || 0), Number(mem.indexed_sessions || 0));
  const freedBytes = overviewMetrics(o).freed;
  const chunkCount = Number(mem.total_chunks ?? mem.indexed_chunks ?? 0);

  const footLeft = freedBytes > 0
    ? L(`已索引 ${n(remembered)} 个会话  ·  已释放 ${bytes(freedBytes)}`, `${sessionsN(remembered)} indexed  ·  ${bytes(freedBytes)} freed`)
    : chunkCount > 0
      ? L(`已索引 ${n(remembered)} 个会话  ·  ${n(chunkCount)} 段对话`, `${sessionsN(remembered)} indexed  ·  ${enPl(chunkCount, "passage")}`)
      : L(`已索引 ${n(remembered)} 个会话`, `${sessionsN(remembered)} indexed`);
  ctx.fillStyle = pal.fg2;
  ctx.font = `500 14px ${fontSans}`;
  ctx.fillText(footLeft, 64, 612);

  ctx.textAlign = "right";
  ctx.fillStyle = pal.fg3;
  ctx.font = `400 14px ${fontMono}`;
  ctx.fillText("100% local  ·  hibernut.com", W - 64, 612);
  ctx.textAlign = "left";
}

async function openShareModal(initialRange) {
  if (initialRange && ["7d", "30d", "all"].includes(initialRange)) {
    S.share.range = initialRange;
  }
  const canvas = h("canvas", { id: "share-canvas", width: "2400", height: "1350" });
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
        if (!blob) { toast(L("生成图片失败", "Could not generate PNG"), "err"); return; }
        if (navigator.clipboard && navigator.clipboard.write && typeof ClipboardItem !== "undefined") {
          navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]).then(
            () => toast(L("分享卡图片已复制到剪贴板", "Share card copied to clipboard"), "ok"),
            () => toast(L("当前环境限制剪贴板写入，请点击「下载 PNG」保存", "Clipboard blocked by browser — click Download PNG instead"), "info"),
          );
        } else {
          toast(L("当前环境不支持复制图片，请点击「下载 PNG」", "Image clipboard unavailable — click Download PNG"), "info");
        }
      }, "image/png");
    },
  }, L("复制图片", "Copy image"));

  let ctl;
  const rangeHost = h("div", { class: "seg", "data-seg": "share-range", role: "group", "aria-label": L("统计周期", "Time range") });
  const themeHost = h("div", { class: "seg", "data-seg": "share-theme", role: "group", "aria-label": L("卡片主题", "Card theme") });

  const syncDownloadHref = () => {
    try { dlLink.href = canvas.toDataURL("image/png"); } catch {}
  };

  const fallbackReportFromOverview = () => {
    const mu = (S.ov && S.ov.month_usage) || { input: 0, output: 0, cache_read: 0, calls: 0, cost: 0 };
    return { total: mu, agents: [], models: [] };
  };

  const repaintModal = () => {
    themeHost.replaceChildren(
      ...[["dark", L("深色黑曜", "Dark")], ["light", L("暖白纸感", "Paper")]].map(([id, label]) =>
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
    requestAnimationFrame(() => placeSegs(dlg));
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
        "仅绘制汇总数字与公开模型名，不包含项目路径、设备名、账号邮箱或会话标题。",
        "Draws aggregated counts and public model names only — never paths, hostnames, emails, or titles.",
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
  // A receipt belongs to the page it was shown on.
  if (S.page === "find" && normPage(page) !== "find") S.woken = null;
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

function focusFindInput() {
  closeDrawer();
  if (S.page !== "find") go("find");
  const focusNow = () => {
    const inp = $("find-q") || findSearchInput();
    if (inp) {
      inp.focus({ preventScroll: false });
      if (typeof inp.select === "function") inp.select();
    }
  };
  focusNow();
  requestAnimationFrame(focusNow);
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
  refocus();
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
    if (next.w === 0) continue;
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
    [S.settings, S.devices, S.mem.status, S.passSet] = await Promise.all([
      api("/api/settings"),
      api("/api/devices"),
      api("/api/memory/status").catch(() => S.mem.status),
      api("/api/key/passphrase").then((r) => r.set, () => S.passSet),
    ]);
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
    S.lost = true;
    paintChrome();
    $("run-dot").className = "dot red";
    $("run-text").textContent = L("未连接", "Not connected");
    $("page-tools").replaceChildren();
    $("main").replaceChildren(h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.plug()),
      h("span", { class: "h selectable" }, e.message),
      h("button", { type: "button", class: "btn ghost sm", id: "reconnect", onclick: () => refresh() }, L("重新连接", "Try again"))));
    return;
  }
  if (S.lost) {
    // Back again: see what became of the job that ran when it went away.
    S.lost = false;
    api("/api/job").then(resumeJob).catch(() => {});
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
  if (auto && S.page === "home" && document.activeElement && document.activeElement.tagName === "INPUT" && document.activeElement.type !== "radio") {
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
$("backup-now").addEventListener("click", () => runJob("/api/backup", {}, (j) => backupDone(j)));

window.addEventListener("hashchange", () => {
  const p = hashPage();
  if (p !== S.page) go(p);
});
window.addEventListener("resize", () => {
  placeSegs($("main"));
  if (S.dlg && S.dlg.el) placeSegs(S.dlg.el);
}, { passive: true });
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
      const focusables = [...S.dlg.el.querySelectorAll("button:not([disabled]), input:not([disabled]), select:not([disabled]), a[href], summary")].filter((x) => x.getClientRects().length);
      if (!focusables.length) return;
      const i = focusables.indexOf(document.activeElement);
      e.preventDefault();
      focusables[(i + (e.shiftKey ? focusables.length - 1 : 1) + focusables.length) % focusables.length].focus();
    }
    return;
  }

  // Global ⌘K / Ctrl+K shortcut to jump straight to Find search input
  if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
    e.preventDefault();
    focusFindInput();
    return;
  }

  // Global "/" shortcut when outside editable controls
  if (e.key === "/" && !e.metaKey && !e.ctrlKey && !e.altKey) {
    const a = document.activeElement;
    const inEditable = a && (["INPUT", "TEXTAREA", "SELECT"].includes(a.tagName) || a.isContentEditable);
    if (!inEditable) {
      e.preventDefault();
      focusFindInput();
      return;
    }
  }

  if (e.key === "Escape") {
    if (S.moreOpen) { S.moreOpen = ""; if (S.page === "find") paintFindResults(); return; }
    if (!$("drawer").hidden) { closeDrawer(); return; }
    const a = document.activeElement;
    if (a && a.tagName === "INPUT") a.blur();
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
  resumeJob(await api("/api/job").catch(() => null));
  setInterval(async () => {
    if (working() || document.visibilityState !== "visible") return;
    // The scheduler may have started something by itself.
    const j = await api("/api/job").catch(() => null);
    if (j && j.running && !working()) pollJob();
    else refresh(true);
  }, 60000);
})();
