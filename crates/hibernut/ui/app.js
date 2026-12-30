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
    project: "",
    projects: [],
    by: "model",
    data: null,
    stale: false,
    order: { model: { key: "tokens", dir: "desc" }, tool: { key: "tokens", dir: "desc" }, time: { key: "name", dir: "desc" } },
    model: "",
    unpriced: false,
    sort: "newest:desc",
    limit: 50,
    reqs: null,
    open: "",
    at: -1,
    error: "",
  },
  share: {
    theme: typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark",
    scope: { range: "30d", agent: "", session: null, project: "" },
    named: true, // write the project's or session's name on the card
    hidden: new Set(), // models that count as "other"
    report: null,
    loading: false,
    error: "",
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
  const r = await fetch(path, {
    method: opts.method || (hasBody ? "POST" : "GET"),
    headers: hasBody ? { "content-type": "application/json" } : {},
    body: hasBody ? JSON.stringify(opts.body) : undefined,
    credentials: "same-origin",
  });
  const t = await r.text();
  let j;
  try { j = JSON.parse(t); } catch { j = t; }
  if (!r.ok) {
    const err = new Error((j && j.error) || t || r.statusText);
    // "passphrase_new" and the like: what the page can act on.
    err.code = (j && j.code) || "";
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

/** A cost on its own, worded like Rust's Sum::cost_amount: an unknown price never reads as $0.00. */
function costAmount(s, decimals = 2) {
  const cost = Number((s && s.cost) || 0);
  const usd = (v) => {
    // toFixed rounds like Rust does; toLocaleString would round some amounts the other way.
    const [whole, part] = v.toFixed(decimals).split(".");
    return `$${whole.replace(/\B(?=(\d{3})+$)/g, ",")}.${part}`;
  };
  const least = 10 ** -decimals;
  const tiny = cost > 0 && cost < least;
  if (s && s.cost_state === "partial") return tiny ? `>${usd(0)}` : `≥${usd(cost)}`;
  if (s && s.cost_state === "priced") return tiny ? `<${usd(least)}` : cost === 0 ? usd(0) : `≈ ${usd(cost)}`;
  return "—";
}
const unpricedNote = (s) => (s && s.unpriced_calls > 0 ? L(`${n(s.unpriced_calls)} 次未计价`, `${n(s.unpriced_calls)} unpriced`) : "");
/** With what it leaves out: "≥$1.67 · 3 unpriced". */
const costText = (s) => [costAmount(s), unpricedNote(s)].filter(Boolean).join(" · ");
const noPriceTip = () => L("暂无公开牌价", "No public API pricing");
const roundingTip = () => L("每行单独四舍五入，相加可能与总计相差几分钱。", "Rows are rounded one by one, so they may not add up to the total to the cent.");
const costTip = (s) => (s && s.unpriced_calls > 0
  ? L(`${noPriceTip()}：${n(s.unpriced_calls)} 次请求未计入金额。`, `${noPriceTip()} for ${enPl(s.unpriced_calls, "request")}, not included in the amount.`)
  : null);

const localDay = (s) => {
  const [y, m, d] = String(s || "").split("-").map(Number);
  return y ? new Date(y, m - 1, d) : null;
};
/** A report's first and last day: "Dec 1 – Dec 30". The year is there when asked for or when it isn't this one. */
function periodText(p, withYear) {
  const a = localDay(p && p.start_date);
  const b = localDay(p && p.end_date);
  if (!a || !b) return "";
  const twoYears = a.getFullYear() !== b.getFullYear();
  const year = withYear || twoYears || b.getFullYear() !== new Date().getFullYear();
  const day = (d, y) => d.toLocaleDateString(S.lang === "zh" ? "zh-CN" : "en-US", { ...(y ? { year: "numeric" } : {}), month: "short", day: "numeric" });
  if (p.start_date === p.end_date) return day(b, year);
  // The year stands first in Chinese, last in English.
  return S.lang === "zh" ? `${day(a, year)} – ${day(b, twoYears)}` : `${day(a, twoYears)} – ${day(b, year)}`;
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
  sort: () => svg(9, [["path", { d: "M4.5 1.5v6M2 5l2.5 2.5L7 5" }]], "0 0 9 9"),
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
    if (S.page === "home" || S.page === "settings") {
      if (S.page === "home") paintFreeProgress();
      if (typeof j.kind === "string" && j.kind.startsWith("memory-")) {
        await api("/api/memory/status").then((st) => { S.mem.status = st; }).catch(() => {});
        paint();
      }
    }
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
    placeNavMark();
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

/** The buttons move when the sidebar turns into a bar and back. */
function placeNavMark() {
  const on = $("tabs").querySelector("button.on");
  if (on) $("tabs").querySelector(".nav-ind").style.setProperty("--y", on.offsetTop + "px");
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
    const label = (["archive", "delete", "restore", "wake"].includes(j.kind) ? names[j.kind] : names[j.stage] || names[j.kind]) || L("正在处理", "Working");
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
    const autoOn = o.auto_put_away_enabled != null ? o.auto_put_away_enabled : true;
    dot.className = autoOn ? "dot" : "dot gray";
    txt.textContent = autoOn
      ? L("自动归档已开启 · 本地存储", "Auto-archive on · Local store")
      : L("手动模式 · 本地存储", "Manual · Local store");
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
        : L("已保存备份位置，正在首次加密备份…", "Backup location saved. Running first encrypted backup…"),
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
      h("button", { type: "button", class: "btn quiet sm muted", onclick: () => { go("settings", { addDest: "webdav" }); } }, "NAS / S3 / WebDAV…"));
  }

  return h("section", { class: "card onboard-card", id: "onboarding-card" },
    h("div", { class: "onboard-head" },
      h("div", { class: "onboard-ic" }, IC.folder()),
      h("div", { class: "grow" },
        h("span", { class: "t" }, L("配置加密备份位置（可选）", "Configure an encrypted backup location (optional)")),
        h("span", { class: "sub" }, L(
          "Hibernut 默认自动归档 30 天未打开的旧会话。连接移动硬盘、NAS 或同步目录可跨 Mac 加密同步并释放本地空间；跳过即可直接在本地压缩归档。",
          "Hibernut automatically archives sessions inactive for 30 days. Add an external drive, NAS, or folder for encrypted cross-Mac sync and full disk offload, or skip to compress locally.",
        )))),
    h("div", { class: "onboard-acts" },
      ...vols.map((v) => h("button", {
        type: "button",
        class: "btn ghost sm",
        "data-tip": v.path,
        onclick: () => completeOnboardingFolder(v.path.replace(/\/+$/, "") + "/hibernut", v.name),
      }, IC.drive(), v.name)),
      h("button", { type: "button", class: "btn ghost", id: "onboarding-pick", onclick: pickFolder }, L("选择文件夹…", "Choose folder…")),
      h("button", { type: "button", class: "btn", id: "onboarding-skip", onclick: skipOnboarding }, L("仅在本地使用（跳过）", "Use locally (skip)"))),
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
      toast(err.msg || L("归档未完成", "Archive did not finish"), "err");
      return;
    }
    const r = j.result || {};
    const doneCount = Array.isArray(r.archived) ? r.archived.length : 0;
    const skipped = Array.isArray(r.skipped_in_use) ? r.skipped_in_use.length : 0;
    const failed = r.failed || [];
    if (failed.length) {
      toast(L(`已归档 ${n(doneCount)} 个，${n(failed.length)} 个没有归档：${failed[0].reason}`, `Archived ${n(doneCount)}; ${n(failed.length)} not archived: ${failed[0].reason}`), "err");
      return;
    }
    if (doneCount > 0) {
      toast(
        r.freed > 0
          ? L(`已归档 ${n(doneCount)} 个旧会话，释放 ${bytes(r.freed)}`, `Archived ${sessionsN(doneCount)}, freeing ${bytes(r.freed)}`)
          : L(`已归档 ${n(doneCount)} 个旧会话（已校验并归档）`, `Archived ${sessionsN(doneCount)} (verified & stored)`),
        "ok",
      );
    } else if (skipped > 0) {
      toast(L(`${n(skipped)} 个会话正在使用中，已自动跳过`, `Skipped ${n(skipped)} active session${skipped === 1 ? "" : "s"}`), "info");
    } else {
      toast(L("没有需要归档的旧会话", "No inactive sessions need archiving"), "ok");
    }
  });
  paint();
}

function butlerReportCard(o) {
  const m = overviewMetrics(o);
  const j = S.job;
  const archiving = !!(j && j.running && j.kind === "archive");

  const headline = m.putAway > 0
    ? (m.freed > 0
        ? L(`已自动归档 ${n(m.putAway)} 个旧会话，释放 ${bytes(m.freed)} 空间，随时可一键恢复。`,
            `Archived ${sessionsN(m.putAway)}, freeing ${bytes(m.freed)}. Restore anytime in one click.`)
        : L(`已归档 ${n(m.putAway)} 个会话，随时可一键恢复。`,
            `Archived ${sessionsN(m.putAway)}. Restore anytime in one click.`))
    : m.onHand > 0
      ? L(`当前 ${n(m.onHand)} 个活跃会话（占 ${bytes(o.local_bytes || 0)}），全文检索已就绪。`,
          `${sessionsN(m.onHand)} active (${bytes(o.local_bytes || 0)}), indexed and ready to search.`)
      : L("暂无会话记录，超过未打开天数的旧会话将自动归档。",
          "No sessions yet. Inactive sessions are archived automatically.");

  const subline = m.putAway > 0 && m.onHand > 0
    ? L(`另有 ${n(m.onHand)} 个活跃会话（占 ${bytes(o.local_bytes || 0)}）` + (hasDest() ? ` · 已加密同步至 ${destName()}` : ""),
        `${sessionsN(m.onHand)} active (${bytes(o.local_bytes || 0)})` + (hasDest() ? ` · synced encrypted to ${destName()}` : ""))
    : hasDest()
      ? L(`备份位置：${destName()}（本地加密后同步）`, `Backup destination: ${destName()} (encrypted locally)`)
      : L("归档后的会话依然支持全文与语义检索，点击即可恢复继续对话。", "Archived sessions remain searchable verbatim and restore in one click.");

  const policyBtn = h("button", {
    type: "button",
    class: "policy-pill",
    onclick: () => go("settings"),
  },
  h("span", { class: m.autoOn ? "dot" : "dot gray" }),
  m.autoOn
    ? L(`自动归档已开启 · ${m.autoDays} 天未打开`, `Auto-archive on · ${m.autoDays}d inactive`)
    : L("自动归档已关闭 · 去设置", "Auto-archive off · Settings"));

  let readyStrip = null;
  if (archiving) {
    const pct = j && j.total > 0 ? Math.max(5, Math.round((j.done / j.total) * 100)) : 12;
    readyStrip = h("div", { class: "butler-ready" },
      h("span", { class: "grow" },
        h("span", { class: "butler-ready-info" }, L("正在归档旧会话并校验完整性…", "Archiving inactive sessions and verifying integrity…")),
        h("div", { class: "bar" }, h("span", { id: "free-bar", style: `width:${pct}%` }))));
  } else if (m.ready > 0) {
    const btnText = m.readyFreed > 0
      ? L(`立即归档 ${n(m.ready)} 个旧会话（预计释放 ${bytes(m.readyFreed)}）`,
          `Archive ${n(m.ready)} inactive session${m.ready === 1 ? "" : "s"} (free ~${bytes(m.readyFreed)})`)
      : L(`立即归档 ${n(m.ready)} 个旧会话`,
          `Archive ${n(m.ready)} inactive session${m.ready === 1 ? "" : "s"}`);
    readyStrip = h("div", { class: "butler-ready" },
      h("span", { class: "butler-ready-info" },
        L(`${sessionsN(m.ready)}超过 ${m.autoDays} 天未打开`, `${sessionsN(m.ready)} inactive for ${m.autoDays}+ days`)),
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
  const mu = o.month_usage || {};
  const dates = periodText(mu);
  const cost = mu.calls
    ? h("div", { class: "hero-sub" }, h("span", { "data-tip": costTip(mu) }, L(`API 标价折算 ${costText(mu)}`, `API list-price equiv. ${costText(mu)}`)))
    // While counting, nobody knows yet.
    : mu.ready ? h("div", { class: "hero-sub" }, L("这段时间没有请求", "No requests in this period")) : null;

  return h("section", { class: "card hero-card", id: "hero-ledger" },
    h("div", { class: "hero-head" },
      h("span", { class: "hero-label" }, IC.chart(), L("近 30 天用量", "Last 30 days usage")),
      dates ? h("span", { class: "mem-pill" }, dates) : null),
    h("div", { class: "hero-metric" },
      h("div", { class: "hero-figure" },
        h("span", { class: "hero-num" }, fmtTok(mu.tokens)),
        h("span", { class: "hero-unit" }, "Tokens")),
      cost,
      h("div", { class: "hero-meta" }, mu.ready === false
        ? L("正在后台统计会话 Token 用量…", "Counting local token usage in background…")
        : L(`${n(mu.calls)} 次模型请求 · 缓存命中率 ${hitRate(mu)}`, `${enPl(mu.calls || 0, "request")} · ${hitRate(mu)} cache hit rate`))),
    h("div", { class: "hero-foot" },
      h("button", { type: "button", class: "btn", id: "hero-share-card", onclick: () => openShareModal({ range: "30d" }) }, IC.card(), L("生成分享卡", "Share card")),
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

  const ob = onboardingCard(o);
  if (ob) out.push(ob);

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

// 1-Step Restore with seamless path_gone folder recovery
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
  }, L("关联并恢复", "Link & restore"));
  const noB = h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("取消", "Cancel"));

  const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
    h("h2", { id: "dlg-title" }, L("原项目目录已移动或重命名", "Original project folder moved")),
    h("p", {}, L(`找不到原目录 ${oldPath}。请选择该会话现在对应的文件夹（仅用于关联会话，不会修改目录内文件）：`,
      `Could not find ${oldPath}. Choose the folder to link this session to (no project files will be modified):`)),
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
        () => toast(alreadyLocal ? L(`已复制继续命令：${cmd}`, `Copied resume command: ${cmd}`) : L(`已恢复并复制命令：${cmd}`, `Restored & copied: ${cmd}`), "ok"),
        () => toast(alreadyLocal ? L(`继续命令：${cmd}`, `Resume with: ${cmd}`) : L(`已恢复：${cmd}`, `Restored — resume with: ${cmd}`), "ok"),
      );
    } else {
      toast(L(`已恢复：${cmd}`, `Restored — resume with: ${cmd}`), "ok");
    }
  } else {
    const agName = (AG[agent] && AG[agent].name) || "AI Tool";
    toast(L(`已恢复至 ${agName}，打开应用即可继续对话`, `Restored to ${agName} — open the app to continue`), "ok");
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
      toast(err.msg || L("恢复失败", "Restore failed"), "err");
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
    if (err) { toast(err.msg || L("归档失败", "Archive failed"), "err"); return; }
    const res = j.result || {};
    if (Array.isArray(res.skipped_in_use) && res.skipped_in_use.length) {
      toast(L("该会话正在使用中，请关闭后再归档", "This session is currently open. Close it first."), "info");
      return;
    }
    const why = [...(res.failed || []), ...(res.skipped || [])][0];
    if (why) {
      toast(why.reason, "err");
      return;
    }
    if (S.woken && S.woken.key === item.key) S.woken = null;
    toast(res.freed ? L(`已归档，释放 ${bytes(res.freed)}`, `Archived, freeing ${bytes(res.freed)}`) : L("已归档，随时可一键恢复", "Archived — ready to restore anytime"), "ok");
    loadRows();
  });
}

// Mandatory Two-Step Permanent Delete Confirmation (isolated inside secondary ⋯ menu)
async function confirmPermanentDelete(r) {
  S.moreOpen = "";
  paintFindResults();
  const title = (r.meta && r.meta.title) || r.title || r.session_id || L("(无标题)", "(untitled)");

  const step1 = await ask({
    title: L(`永久删除「${short(title)}」？`, `Permanently delete “${short(title)}”?`),
    body: L(
      "平时只需「归档」即可释放本地磁盘空间，且以后仍可搜索历史对话并一键恢复。永久删除会同时抹除本地原文件、检索索引与所有加密备份，无法恢复。",
      "Archiving frees local disk space while keeping the session searchable and restorable. Permanent deletion erases the local file, search index, and all encrypted backups forever.",
    ),
    ok: L("继续删除…", "Continue to delete…"),
    cancel: L("取消", "Cancel"),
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
      h("h2", { id: "dlg-title-2" }, L("二次确认：抹除全部副本", "Final confirmation: erase all copies")),
      h("p", {}, L(`即将彻底抹除会话「${title}」（${bytes(r.size || 0)}）。此操作不可撤销。`,
        `About to permanently erase “${title}” (${bytes(r.size || 0)}). This cannot be undone.`)),
      h("div", { class: "dlg-box" },
        h("label", { class: "check wrap" },
          arm,
          h("span", {}, L("我确认永久删除本地原文件与所有备份副本，不可恢复", "I understand local files and all backups will be permanently erased")))),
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
      toast(L("该会话正在使用中，请先关闭工具后再试", "This session is currently in use. Close it first."), "err");
      return;
    }
    if (Array.isArray(res.skipped_other) && res.skipped_other.length) {
      toast(res.skipped_other[0][1], "err");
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
          ? L(`会话已就绪「${short(w.title || agName)}」`, `Session ready: “${short(w.title || agName)}”`)
          : L(`会话已恢复「${short(w.title || agName)}」`, `Session restored: “${short(w.title || agName)}”`)),
      w.cmd
        ? h("div", { class: "wake-cmd-row" },
            h("code", { class: "cmd", id: "wake-cmd-text" }, w.cmd),
            h("button", { type: "button", class: "btn sm", onclick: () => copy(w.cmd) }, L("复制命令", "Copy command")),
            h("button", { type: "button", class: "btn ghost sm", onclick: () => openTranscript({ key: w.key, title: w.title }) }, L("查看对话", "Open transcript")))
        : h("span", { class: "sub" }, L(`已恢复至 ${agName} 本地会话目录，打开应用即可继续对话。`, `Restored to ${agName} — open the app to continue.`))),
    h("button", {
      type: "button",
      class: "icon-btn",
      "aria-label": L("关闭提示", "Dismiss"),
      onclick: () => { S.woken = null; paintFindResults(); },
    }, IC.close()));
}

function sessionRow(r) {
  const open = S.open === r.key;
  const putAway = isPutAway(r.state, r);
  const busy = !!(S.job && S.job.running);

  const primaryBtn = putAway
    ? h("button", {
        type: "button",
        class: "btn sm",
        disabled: busy,
        onclick: stop(() => wakeSession(r)),
      }, L("恢复", "Restore"))
    : (r.here !== false
        ? h("button", {
            type: "button",
            class: "btn ghost sm",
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
  const models = u.models.map((m) => modelLabel(m.model) + (u.models.length > 1 ? L(`（${n(m.calls)} 次）`, ` (${n(m.calls)})`) : ""));
  return [[
    models.length ? L("模型：", "Model: ") + models.join(L("、", ", ")) : null,
    `${L("Token：", "Tokens: ")}${L("输入", "in")} ${fmtTok(t.input)}`,
    `${L("输出", "out")} ${fmtTok(t.output)}`,
    `${L("缓存读取", "cache")} ${fmtTok(t.cache_read)}`,
  ].filter(Boolean).join(" · "), " · ", h("span", { "data-tip": costTip(t) }, L(`标价折算 ${costText(t)}`, `list equiv. ${costText(t)}`))];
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

  const busy = !!(S.job && S.job.running);
  const resumeCmd = (d && d.resume) || r.resume || (S.woken && S.woken.key === r.key ? S.woken.cmd : null);

  if (!putAway && resumeCmd) {
    box.append(h("div", { class: "okline" },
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
      ? h("button", { type: "button", class: "btn", disabled: busy, onclick: stop(() => wakeSession(r)) }, L("恢复", "Restore"))
      : [
          resumeCmd ? h("button", { type: "button", class: "btn", onclick: stop(() => copy(resumeCmd)) }, L("继续对话", "Resume")) : null,
          r.here !== false ? h("button", { type: "button", class: "btn ghost", disabled: busy, onclick: stop(() => putAwaySession(r)) }, L("归档", "Archive")) : null,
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
      toast(err.pathGone ? L("原项目目录已移动，请先恢复会话指定新目录", "Project folder moved — restore the session first to re-link") : err.msg, "err");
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
                  disabled: busy,
                  onclick: () => wakeSession(hit),
                }, L("恢复并继续", "Restore & resume"))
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
  const fk = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.key : null;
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

  // 1. Top Card: Auto-Archive
  const autoEnabled = c.auto_archive_days != null && Number(c.auto_archive_days) > 0;
  const unopenedDays = String(c.auto_archive_days || c.old_after_days || 30);
  const policyMode = c.put_away_mode === "local" ? "local" : "auto";
  const policyDesc = policyMode === "local"
    ? L(
        "始终在本机保留 zstd 离线压缩副本（已配备份位置时仍同步加密副本），断网或未插备份盘也能一键恢复",
        "Always keep an offline compressed copy on this computer (while still syncing encrypted to backup) so sessions restore offline anytime",
      )
    : hasDest()
      ? L(
          `加密存至 ${destName()} 并 100% 释放本机空间；选「保留本机离线压缩副本」则断网或未插备份盘时也能离线恢复`,
          `Encrypts to ${destName()} to free 100% of local session space; pick “Keep local offline copy” to restore offline without the drive`,
        )
      : L(
          "已配备份位置时仅加密存至备份盘以释放 100% 本机空间（当前未配备份位置，自动在本机无损压缩）",
          "Offloads encrypted to your backup location to free 100% of local space (compresses locally until a backup location is added)",
        );

  out.push(...group(L("自动归档", "Auto-Archive"), [
    row(
      L("自动归档旧会话", "Auto-archive inactive sessions"),
      L("自动整理长期未打开的会话；归档后依然支持搜索历史对话并一键恢复", "Automatically archives inactive sessions while keeping them searchable and restorable"),
      toggle("auto_archive_days", autoEnabled, false, () => setKey("auto_archive_days", autoEnabled ? 0 : Number(unopenedDays))),
    ),
    row(
      L("未打开天数", "Inactive threshold"),
      L("超过该时长未打开的会话才会自动归档（正在使用的会话绝不触碰）", "Only sessions unopened for this long are archived; active sessions are never touched"),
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
        ["auto", L("优先释放本机空间（推荐）", "Free local space (recommended)")],
        ["local", L("保留本机离线压缩副本", "Keep local offline copy")],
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
      `${where} · ${st.error ? L("出错：", "Error: ") + st.error.slice(0, 60) : st.last_sync ? L(`${ago(st.last_sync)}同步`, `synced ${ago(st.last_sync)}`) : L("尚未同步", "not synced yet")}`,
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
    c.destinations.length ? L("添加其他备份位置", "Add another backup location") : L("添加备份位置", "Add a backup location"),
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

  // 3. Collapsible <details> Advanced & Manual Maintenance
  const roots = (c.roots || []).filter((x) => x.exists);
  const up = S.update || {};
  const upSub = up.available
    ? L(`当前 ${up.current}，新版本 ${up.latest} 可用`, `Current ${up.current}; ${up.latest} available`)
    : up.checked
      ? L(`${up.current || ""} · 已是最新 · ${ago(up.checked)}检查`, `${up.current || ""} · up to date · checked ${ago(up.checked)}`)
      : (up.current || "");
  const level = c.compression_level <= 3 ? "fast" : c.compression_level >= 15 ? "max" : "balanced";
  const readyCount = S.ov ? overviewMetrics(S.ov).ready : 0;

  const keyRow = S.keyShown && S.keyShown !== "load"
    ? h("div", { class: "row stack" },
        h("span", { class: "t" }, L("恢复密钥", "Recovery key")),
        h("span", { class: "sub wrap" }, L("已与加密备份存放在一起。新设备连接同一备份位置即可自动识别。", "Stored alongside your backups; picked up automatically when connecting another Mac.")),
        h("div", { class: "keybox mono" }, S.keyShown),
        h("div", { class: "actions" },
          h("button", { type: "button", class: "btn ghost", onclick: () => copy(S.keyShown.replace(/\s+/g, "")) }, L("复制", "Copy")),
          h("button", { type: "button", class: "btn ghost", onclick: () => { S.keyShown = null; paint(); } }, L("隐藏", "Hide"))))
    : row(
        L("恢复密钥", "Recovery key"),
        L("用于在新设备上离线解密恢复备份", "Used to decrypt and recover backups on another computer"),
        h("button", { type: "button", class: "btn ghost sm", onclick: showKey }, L("查看", "Show")),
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
      h("span", { class: "sub" }, L("语言、本地语义模型、MCP 接入、恢复密钥、手动批量归档与完整性校验", "Language, local semantic model, MCP integration, recovery key, manual batch archive & verify"))),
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
      L("手动批量归档", "Manual batch archive"),
      readyCount > 0
        ? L(`立即按当前存储策略归档 ${n(readyCount)} 个到期旧会话`, `Archive ${enPl(readyCount, "inactive session")} using your active policy`)
        : L("按当前存储策略立即检查并归档到期旧会话", "Run archive pass immediately using your active storage policy"),
      h("button", { type: "button", class: "btn ghost sm", disabled: !!(S.job && S.job.running), onclick: putAwayOldNow }, L("立即归档", "Archive now")),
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
      L("本地数据目录", "Local store folder"),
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
  } catch (e) { toast(e.message, "err"); }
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

function folderField(f) {
  f.path = h("input", { type: "text", placeholder: L("选择文件夹，或粘贴绝对路径", "Choose a folder, or paste an absolute path"), autocomplete: "off" });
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
      }, IC.drive(), v.name)),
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
      L("上传前已在本地完成 age 加密，远端无法读取明文。Google Drive 可在终端运行：", "Encrypted locally with age before upload. For Google Drive, run: "),
      h("span", { class: "cmd" }, "hibernut dest add gdrive")),
    h("div", { class: "full actions end" },
      h("button", { type: "button", class: "btn ghost", onclick: () => { S.addDest = ""; S.pickedPath = ""; paint(); } }, L("取消", "Cancel")),
      h("button", { type: "button", class: "btn", onclick: save }, L("测试并添加", "Test and add"))));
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

const usageRanges = () => [["today", L("今天", "Today")], ["7d", L("7 天", "7 days")], ["30d", L("30 天", "30 days")], ["all", L("全部", "All")]];
/** What the Usage page is showing: also what a share card made there shows. */
const usageScope = () => ({ range: S.use.range, agent: S.use.agent, session: S.use.session, project: S.use.project });
function scopeParams(scope) {
  const p = new URLSearchParams({ range: scope.range });
  if (scope.agent) p.set("agent", scope.agent);
  if (scope.session) p.set("session", scope.session.key);
  if (scope.project) p.set("project", scope.project);
  return p;
}

function pickUsage(patch) {
  // A conversation still being looked up belongs to what was shown before.
  openRequest.seq = (openRequest.seq || 0) + 1;
  Object.assign(S.use, { limit: 50, open: "", at: -1, error: "" }, patch, { stale: true });
  paintUsage();
  loadUsage();
}

/** Draws the page again. If the button that had the focus is gone, `next` or the chosen period gets it. */
function paintUsage(next) {
  const main = $("main");
  const had = main.contains(document.activeElement);
  paint();
  if (!had || main.contains(document.activeElement)) return;
  const to = (next && $(next)) || $("usage-range-" + S.use.range);
  if (to) to.focus({ preventScroll: true });
}

function showRequests(session) {
  Object.assign(S.use, { range: "all", agent: "", session, project: "", by: "request", model: "", unpriced: false, sort: "newest:desc", limit: 50, open: "", data: null, reqs: null, at: -1, error: "" });
  go("usage");
}

function took(ms) {
  if (ms == null) return "—";
  if (ms < 59950) return L(`${(ms / 1000).toFixed(1)} 秒`, `${(ms / 1000).toFixed(1)}s`);
  const s = Math.round(ms / 1000);
  return L(`${Math.floor(s / 60)} 分 ${s % 60} 秒`, `${Math.floor(s / 60)}m ${s % 60}s`);
}

/** The first `want` requests that match. The server hands out 500 at a time. */
async function loadRequests(q, want) {
  const items = new Map();
  let total = 0;
  for (let offset = 0; offset < want; offset += 500) {
    q.set("limit", String(Math.min(500, want - offset)));
    q.set("offset", String(offset));
    const page = await api("/api/usage/requests?" + q);
    total = page.total;
    // By id: a request that arrives in between pushes others onto the next page once more.
    for (const x of page.items) items.set(x.id, x);
    if (!page.items.length || offset + page.items.length >= total) break;
  }
  return { items: [...items.values()], total };
}

async function loadUsage() {
  const u = S.use;
  const seq = (loadUsage.seq = (loadUsage.seq || 0) + 1);
  const p = scopeParams(u);
  let firstNew = "";
  try {
    const q = new URLSearchParams(p);
    if (u.model) q.set("model", u.model === NO_MODEL ? "" : u.model);
    if (u.unpriced) q.set("unpriced", "true");
    const [sort, dir] = u.sort.split(":");
    q.set("sort", sort);
    q.set("dir", dir);
    const inProject = new URLSearchParams(p);
    inProject.delete("project");
    const [data, projects, reqs] = await Promise.all([
      api("/api/usage?" + p),
      api("/api/usage/projects?" + inProject),
      u.by === "request" ? loadRequests(q, u.limit) : null,
    ]);
    if (seq !== loadUsage.seq) return;
    const shown = JSON.stringify([data, projects, reqs]);
    const auto = !u.stale;
    const same = data.ready && !u.stale && !u.error && shown === loadUsage.shown && $("main").querySelector(".usage");
    loadUsage.shown = shown;
    if (same) return;
    u.data = data;
    u.projects = projects.items;
    if (reqs) {
      // After the last "Show more" its button is gone: go on at the first request it brought.
      const x = u.reqs && u.limit > 50 && reqs.items[u.reqs.items.length];
      firstNew = x ? "req-" + x.id : "";
      u.reqs = reqs;
    }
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
  if (S.page === "usage") paintUsage(firstNew);
}

function projectSelect() {
  const u = S.use;
  const all = u.projects.map((x) => x.project);
  if (u.project && !all.includes(u.project)) all.push(u.project);
  if (!all.length) return null;
  const parts = all.map((p) => p.split(/[\\/]/).filter(Boolean));
  // Two folders of the same name: with as much of the path before it as tells them apart.
  const label = (p, i) => {
    for (let k = 1; k <= parts[i].length; k++) {
      const end = parts[i].slice(-k).join("/");
      if (parts.filter((x) => x.slice(-k).join("/") === end).length === 1) return end;
    }
    return p;
  };
  return h("select", { id: "usage-project", class: "pick", "aria-label": L("项目", "Project"), onchange: (e) => pickUsage({ project: e.target.value }) },
    h("option", { value: "" }, L("全部项目", "All projects")),
    all.map((p, i) => h("option", { value: p, selected: u.project === p }, label(p, i))));
}

function usagePage() {
  const u = S.use;
  const r = u.data;
  const pick = pickUsage;
  // A table scrolled sideways stays where it is when it is drawn again.
  const wrap = $("main").querySelector(".table-wrap");
  const x = wrap ? wrap.scrollLeft : 0;
  if (x) queueMicrotask(() => { const w = $("main").querySelector(".table-wrap"); if (w) w.scrollLeft = x; });

  const out = [h("div", { class: "filters" },
    h("div", { class: "seg segs", "data-seg": "usage-range", role: "group", "aria-label": L("时间范围", "Time range") },
      usageRanges().map(([id, label]) => h("button", {
        type: "button",
        id: "usage-range-" + id,
        class: u.range === id ? "on" : "",
        "aria-pressed": String(u.range === id),
        onclick: () => pick({ range: id }),
      }, label))),
    h("span", { class: "fsel" },
      h("select", { id: "usage-agent", class: "pick", "aria-label": L("工具", "Tool"), onchange: (e) => pick({ agent: e.target.value }) },
        h("option", { value: "" }, L("全部工具", "All tools")),
        Object.entries(AG).map(([k, a]) => h("option", { value: k, selected: u.agent === k }, a.name))),
      projectSelect()),
    h("button", {
      type: "button",
      id: "open-share-card",
      class: "btn",
      onclick: () => openShareModal(usageScope()),
    }, IC.card(), L("生成分享卡", "Share card")))];

  if (u.session) {
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow t" }, L("仅查看会话：", "Filtered to session: "), u.session.title || L("(无标题)", "(untitled)")),
      h("button", { type: "button", class: "btn ghost", onclick: () => pick({ session: null }) }, L("查看全部会话", "All sessions")))));
  }
  if (!r && u.error) {
    return [...out, h("section", { class: "card" }, h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("读取用量出错：", "Could not load usage: ") + u.error),
      h("button", { type: "button", id: "usage-retry", class: "btn", onclick: () => pickUsage({ limit: u.limit }) }, L("重试", "Try again"))))];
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
      const filtered = u.agent || u.project || u.session;
      out.push(h("section", { class: "card" }, h("div", { class: "empty" },
        h("span", { class: "ic" }, IC.chart()),
        h("span", { class: "h" }, filtered
          ? L("这段时间里，当前筛选下没有请求", "No requests match these filters in this period")
          : L("该时间段内暂无 Token 记录", "No tokens recorded in this period")),
        filtered
          ? h("button", { type: "button", id: "usage-clear", class: "btn ghost sm", onclick: () => pick({ agent: "", project: "", session: null }) }, L("清除筛选", "Clear filters"))
          : null)));
    }
    return out;
  }

  const costTile = tile(costAmount(t), L("API 标价折算", "API list-price equiv."), unpricedNote(t) || L("折算参考，非实际账单", "Reference value, not a bill"));
  costTile.dataset.tip = [costTip(t), roundingTip()].filter(Boolean).join(L("", " "));
  const body = h("div", { class: "usage" + (u.stale ? " stale" : "") },
    h("section", { class: "card tiles four" },
      tile(fmtTok(t.input + t.output), "Tokens", L(`输入 ${fmtTok(t.input)} · 输出 ${fmtTok(t.output)}`, `${fmtTok(t.input)} in · ${fmtTok(t.output)} out`)),
      tile(fmtTok(t.cache_read), L("缓存读取", "Cache read"), L(`命中率 ${hitRate(t)}`, `${hitRate(t)} hit rate`)),
      tile(n(t.calls), L("请求次数", "Requests"), requestsNote(t)),
      costTile),
    usageChart(r),
    usageTable(r),
    h("p", { class: "note", id: "usage-note" }, L(
      "仅统计本机用量（含子代理与后台任务），会话归档或清理后仍保留。金额按各厂商公开 API 标价折算，不是账单；“未计价”表示暂无公开牌价。每行单独四舍五入，相加可能与总计相差几分钱。",
      "Counts usage on this computer, including sub-agents and background runs; it stays after sessions are archived. Amounts use public API list prices and are not a bill. “Unpriced” means no public API pricing. Rows are rounded one by one, so they may not add up to the total to the cent.",
    )));
  out.push(body);
  return out;
}

const requestsNote = (t) => (t.reasoning ? L(`思考 ${fmtTok(t.reasoning)}（含在输出）`, `${fmtTok(t.reasoning)} thinking, in output`) : L("去重后实际请求", "Deduplicated calls"));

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
      b.calls ? line("", costAmount(b), [L("标价折算", "list equiv."), unpricedNote(b)].filter(Boolean).join(" · ")) : null);
    plot.append(tipEl);
    const c = cols[i];
    const w = tipEl.offsetWidth;
    const right = c.offsetLeft + c.offsetWidth + 8;
    tipEl.style.left = (right + w > plot.clientWidth ? Math.max(0, c.offsetLeft - w - 8) : right) + "px";
    live.textContent = document.activeElement === plot ? tipEl.textContent.replace(/\s+/g, " ") : "";
  }

  return h("section", { class: "card chart" },
    h("div", { class: "chart-head" },
      h("span", { class: "t" }, title, " ", h("span", { class: "dates" }, periodText(r))),
      h("span", { class: "legend" }, h("i", { class: "out" }), L("输出", "Output"), h("i", { class: "in" }), L("输入", "Input"))),
    h("div", { class: "chart-body" },
      h("div", { class: "yaxis", "aria-hidden": "true" }, [top, top / 2, 0].map((v) => h("span", {}, fmtTok(v).replace(".0", "")))),
      plot),
    h("div", { class: "xaxis", "aria-hidden": "true" }, bs.map((b, i) => h("span", {}, i % step === 0 ? h("em", {}, bucketLabel(b.start, r.unit, true)) : null))),
    live);
}

/** Part of all tokens, as the tables and the share card write it. */
function tokenShare(part, all) {
  const p = (part / Math.max(all, 1)) * 100;
  return p > 0 && p < 1 ? "<1%" : Math.round(p) + "%";
}

function costCell(s) {
  const note = unpricedNote(s);
  return h("td", { class: "cost" }, h("span", { "data-tip": costTip(s) },
    costAmount(s),
    note ? [h("span", { class: "sr" }, " · "), h("span", { class: "sub" }, note)] : null));
}

function usageTable(r) {
  const u = S.use;
  const time = { hour: L("小时", "Hour"), day: L("日期", "Day"), month: L("月份", "Month") }[r.unit];
  const tabs = [["model", L("模型", "Model")], ["tool", L("工具", "Tool")], ["time", time], ["request", L("请求明细", "Requests")]];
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

  const rows = u.by === "tool"
    ? r.agents.map((a) => ({ name: a.name, agentKey: a.agent, s: a }))
    : u.by === "time"
      ? r.buckets.filter((b) => b.calls).map((b) => ({ name: bucketLabel(b.start, r.unit), at: b.start, s: b }))
      : r.models.map((m) => ({ name: modelLabel(m.model), sub: m.agents.map((a) => (AG[a] && AG[a].name) || a).join(L("、", ", ")), s: m }));
  const cols = [
    ["name", tabs.find((x) => x[0] === u.by)[1], (x) => x.at ?? x.name],
    ["tokens", L("占比", "Share"), (x) => x.s.input + x.s.output],
    ["input", L("输入", "Input"), (x) => x.s.input],
    ["output", L("输出", "Output"), (x) => x.s.output],
    ["cache", L("缓存读取", "Cache read"), (x) => x.s.cache_read],
    ["hit", L("命中率", "Hit rate"), (x) => (x.s.input + x.s.cache_read ? x.s.cache_read / (x.s.input + x.s.cache_read) : null)],
    ["calls", L("请求", "Requests"), (x) => x.s.calls],
    ["cost", L("标价折算", "List equiv."), (x) => (x.s.cost_state === "unpriced" ? null : x.s.cost)],
  ];
  const order = u.order[u.by];
  const value = cols.find((c) => c[0] === order.key)[2];
  const up = order.dir === "asc" ? 1 : -1;
  rows.sort((a, b) => {
    const x = value(a);
    const y = value(b);
    // What isn't known goes last, whichever way the rest is sorted.
    if (x == null || y == null) return (x == null) - (y == null);
    return up * (typeof x === "string" ? x.localeCompare(y) : x - y);
  });
  const max = Math.max(...rows.map((x) => x.s.input + x.s.output), 1);
  const all = r.total.input + r.total.output;
  const sortHead = ([key, label]) => {
    const on = order.key === key;
    const first = key === "name" && u.by !== "time" ? "asc" : "desc";
    return h("th", { scope: "col", "aria-sort": on ? (order.dir === "asc" ? "ascending" : "descending") : "none" },
      h("button", {
        type: "button",
        id: "usage-sort-" + key,
        class: "sort" + (on ? " on " + order.dir : ""),
        "data-tip": key === "cost" ? roundingTip() : null,
        "aria-describedby": key === "cost" ? "usage-note" : null,
        onclick: () => {
          u.order[u.by] = { key, dir: on ? (order.dir === "asc" ? "desc" : "asc") : first };
          paint();
        },
      }, label, IC.sort()));
  };
  return h("section", { class: "card" }, head,
    h("div", { class: "table-wrap" }, h("table", { class: "utable" },
      h("thead", {}, h("tr", {}, cols.map(sortHead))),
      h("tbody", {}, rows.map(({ name, sub, agentKey, s }) => h("tr", {},
        h("th", { scope: "row" },
          agentKey
            ? h("div", { class: "nm-cell" }, brandMark(agentKey, true, false), h("div", { class: "nm-text" }, h("span", { class: "nm" }, name)))
            : [h("span", { class: "nm" }, name), sub ? h("span", { class: "sub" }, sub) : null]),
        h("td", { class: "share" }, h("span", { class: "meter" }, h("span", { style: `width:${((s.input + s.output) / max) * 100}%` })), h("span", { class: "pc" }, tokenShare(s.input + s.output, all))),
        h("td", {}, fmtTok(s.input)),
        h("td", {}, fmtTok(s.output)),
        h("td", {}, fmtTok(s.cache_read)),
        h("td", {}, hitRate(s)),
        h("td", {}, n(s.calls)),
        costCell(s)))))));
}

const KIND = {
  subagent: () => L("子代理", "Sub-agent"),
  background: () => L("后台任务", "Background run"),
  compact: () => L("压缩上下文", "Compaction"),
};
/** One request's cost is small: four decimals, and "—" says all there is to say. */
const reqCost = (q) => h("span", { "data-tip": q.cost_state === "unpriced" ? noPriceTip() : null }, costAmount(q, 4));
function reqTime(ms) {
  const d = new Date(ms);
  const time = d.toLocaleTimeString("en-GB");
  return d.toDateString() === new Date().toDateString()
    ? time
    : `${d.toLocaleDateString(S.lang === "zh" ? "zh-CN" : "en-US", { month: "short", day: "numeric" })} ${time}`;
}

/** The conversation a request belongs to, at the message it wrote. */
async function openRequest(q, rowEl) {
  const seq = (openRequest.seq = (openRequest.seq || 0) + 1);
  const only = L("仅定位到所属会话", "Only the conversation could be located");
  let found = { message_index: null, exact: false, role: null };
  if (rowEl) rowEl.classList.add("busy");
  try {
    found = await api(`/api/session/${encodeURIComponent(q.session)}/locate?ts=${q.ts}`);
  } catch {
    // The transcript itself may still open; if it can't, the drawer says why.
  }
  if (rowEl) rowEl.classList.remove("busy");
  if (seq !== openRequest.seq || S.page !== "usage" || S.dlg) return;
  const at = found.message_index;
  openTranscript({ key: q.session, agent: q.agent, title: q.title || L("(无标题)", "(untitled)") }, {
    at,
    tools: found.role === "tool",
    note: found.exact ? null : at == null ? only : only + L("，这里是最接近的一条消息", ". This is the closest message"),
  });
}

function requestTable(r, head) {
  const u = S.use;
  const sorts = [
    ["newest:desc", L("最新优先", "Newest first")],
    ["newest:asc", L("最早优先", "Oldest first")],
    ["tokens:desc", L("Token 最多", "Most tokens")],
    ["cost:desc", L("金额最高", "Highest cost")],
    ["cost:asc", L("金额最低", "Lowest cost")],
    ["slowest:desc", L("耗时最长", "Slowest")],
  ];
  head.append(h("span", { class: "fsel" },
    h("label", { class: "check" },
      h("input", { type: "checkbox", id: "req-unpriced", checked: u.unpriced, onchange: (e) => pickUsage({ unpriced: e.target.checked }) }),
      L("仅未计价", "Unpriced only")),
    h("select", { id: "req-model", class: "pick", "aria-label": L("模型", "Model"), onchange: (e) => pickUsage({ model: e.target.value }) },
      h("option", { value: "" }, L("全部模型", "All models")),
      [...new Set([...r.models.map((m) => m.model || NO_MODEL), ...(u.model ? [u.model] : [])])].map((m) =>
        h("option", { value: m, selected: u.model === m }, m === NO_MODEL ? modelLabel("") : m))),
    h("select", { id: "req-sort", class: "pick", "aria-label": L("排序", "Sort"), onchange: (e) => pickUsage({ sort: e.target.value }) },
      sorts.map(([v, l]) => h("option", { value: v, selected: u.sort === v }, l)))));
  if (!u.reqs) return h("section", { class: "card" }, head, h("div", { class: "loading" }, h("span", { class: "spin" }), L("加载中…", "Loading…")));
  const { items, total } = u.reqs;
  if (!items.length) {
    return h("section", { class: "card" }, head, h("div", { class: "empty" },
      h("span", { class: "h" }, u.unpriced && !u.model
        ? L("这里的请求都有公开牌价", "Every request here has a public price")
        : L("没有符合条件的请求", "No matching requests")),
      h("button", { type: "button", id: "req-clear", class: "btn ghost sm", onclick: () => pickUsage({ model: "", unpriced: false }) }, L("显示全部请求", "Show all requests"))));
  }
  const cols = [L("模型", "Model"), L("时间", "Time"), L("输入", "Input"), L("输出", "Output"), L("缓存读取", "Cache read"), L("耗时", "Duration"), L("标价折算", "List equiv.")];
  const rows = items.flatMap((q) => {
    const open = u.open === q.id;
    const flip = () => { u.open = open ? "" : q.id; paint(); };
    const show = () => (q.session ? openRequest(q, row) : flip());
    const row = h("tr", { class: "rq" + (open ? " open" : ""), onclick: () => { if (!String(getSelection())) show(); } },
      h("th", { scope: "row" }, h("div", { class: "rq-name" },
        h("button", {
          type: "button",
          id: "req-more-" + q.id,
          class: "icon-btn rq-more",
          "aria-expanded": String(open),
          "aria-label": L("请求详情", "Request details"),
          "data-tip": L("请求详情", "Request details"),
          onclick: stop(flip),
        }, IC.chev()),
        h("div", { class: "nm-text" },
          h("button", { type: "button", id: "req-" + q.id, class: "nm", "aria-label": L(`${modelLabel(q.model)}，在对话中查看`, `${modelLabel(q.model)}, show in conversation`), onclick: stop(show) }, modelLabel(q.model)),
          h("span", { class: "sub" }, [(AG[q.agent] && AG[q.agent].name) || q.agent, q.effort, KIND[q.kind] && KIND[q.kind](), q.title].filter(Boolean).join(" · "))))),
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
      items.length < total
        ? h("button", { type: "button", id: "usage-more", class: "btn ghost sm", onclick: () => pickUsage({ limit: u.limit + 100, open: u.open }) }, L("加载更多", "Show more"))
        : null));
}

function requestDetail(q) {
  const lang = S.lang === "zh" ? "zh-CN" : "en-US";
  const prompt = q.input + q.cache_read;
  const pairs = [
    [L("模型", "Model"), modelLabel(q.model) + (q.raw_model && q.raw_model !== q.model ? L(`（原始值 ${q.raw_model}）`, ` (raw ${q.raw_model})`) : "")],
    [L("时间", "Time"), new Date(q.ts).toLocaleString(lang)],
    [L("会话", "Session"), q.title],
    [L("项目", "Project"), q.project ? tilde(q.project) : ""],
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
        onclick: () => openRequest(q),
      }, L("在对话中查看", "Show in conversation")) : null,
      S.use.session ? null : h("button", {
        type: "button",
        class: "btn ghost sm",
        onclick: () => { pickUsage({ session: { key: q.session, title: q.title }, range: "all" }); $("pane").scrollTop = 0; },
      }, L("仅看此会话请求", "Filter to this session"))));
}

// ------------------------------------------------------------------ Editorial 2x Retina <canvas> Usage Share Card
/** `text`, shortened until it is at most `max` wide. A model's name keeps its end, where versions and sizes stand. */
function fitText(ctx, text, max, middle) {
  if (ctx.measureText(text).width <= max) return text;
  const chars = Array.from(text);
  const cut = (keep) => {
    const tail = middle ? Math.floor(keep * 0.4) : 0;
    return chars.slice(0, keep - tail).join("").trimEnd() + "…" + (tail ? chars.slice(-tail).join("") : "");
  };
  let lo = 0;
  let hi = chars.length - 1;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (ctx.measureText(cut(mid)).width <= max) lo = mid;
    else hi = mid - 1;
  }
  return cut(lo);
}

const rangeName = (range) => ({
  today: L("今天", "Today"),
  "7d": L("近 7 天", "Last 7 days"),
  "30d": L("近 30 天", "Last 30 days"),
  all: L("全部时间", "All time"),
}[range] || range);

/** The card's rows: the biggest models by name, everything else (and what the user hides) as one. They add up to the total. */
function shareModels(report, hidden, room) {
  const byName = new Map();
  let tokens = 0;
  let count = 0;
  for (const m of report.models || []) {
    if (hidden.has(m.model)) {
      tokens += m.input + m.output;
      count += 1;
      continue;
    }
    // Two paths can end in the same name.
    const name = m.label || modelLabel("");
    const x = byName.get(name) || { name, tokens: 0, count: 0 };
    x.tokens += m.input + m.output;
    x.count += 1;
    byName.set(name, x);
  }
  const rows = [...byName.values()].sort((a, b) => b.tokens - a.tokens);
  if (rows.length + (count ? 1 : 0) > room) {
    for (const x of rows.splice(room - 1)) {
      tokens += x.tokens;
      count += x.count;
    }
  }
  if (count) {
    const name = rows.length ? L(`其他 ${count} 个模型`, `${count} other ${count === 1 ? "model" : "models"}`) : L(`${count} 个模型`, enPl(count, "model"));
    rows.push({ name, tokens, other: true });
  }
  return rows;
}

/** What the card is about besides tool and time, or "" if that is everything. */
function shareSubject(scope, named) {
  const parts = [];
  if (scope.project) parts.push(named ? L("项目：", "Project: ") + projName(scope.project) : L("单个项目", "One project"));
  if (scope.session) parts.push(named ? L("会话：", "Session: ") + (scope.session.title || L("(无标题)", "(untitled)")) : L("单个会话", "One session"));
  return parts.join("  ·  ");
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

/** 1200×675, drawn at twice that. Nothing is written on it that the dialog doesn't show too. */
function drawShareCard(canvas, report, { theme, scope, named, hidden }) {
  const W = 1200;
  const H = 675;
  const SCALE = 2;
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

  const rootStyle = getComputedStyle(document.documentElement);
  const fontSans = rootStyle.getPropertyValue("--font").trim() || "sans-serif";
  const fontMono = rootStyle.getPropertyValue("--mono").trim() || "monospace";
  const write = (text, x, y, { size = 14, weight = 400, color = pal.fg2, mono = false, max = 0, middle = false, right = false } = {}) => {
    ctx.font = `${weight} ${size}px ${mono ? fontMono : fontSans}`;
    ctx.fillStyle = color;
    ctx.textAlign = right ? "right" : "left";
    const shown = max ? fitText(ctx, text, max, middle) : text;
    ctx.fillText(shown, x, y);
    ctx.textAlign = "left";
    return ctx.measureText(shown).width;
  };
  /** A figure is never cut: a long one is written smaller. */
  const figure = (text, x, y, size, max) => {
    let px = size;
    do { ctx.font = `600 ${px}px ${fontSans}`; } while (ctx.measureText(text).width > max && --px > 12);
    write(text, x, y, { size: px, weight: 600, color: pal.fg1 });
  };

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
  const brandW = write("hibernut", 110, 75, { size: 21, weight: 600, color: pal.fg1 });

  // Which days this is about
  const when = [rangeName(scope.range), periodText(report, true)].filter(Boolean).join("  ·  ");
  ctx.font = `500 14px ${fontSans}`;
  const pillW = Math.ceil(ctx.measureText(when).width) + 28;
  const pillX = W - 64 - pillW;
  roundRectPath(ctx, pillX, 60, pillW, 30, 7);
  ctx.fillStyle = pal.pillBg;
  ctx.fill();
  ctx.strokeStyle = pal.hairline;
  ctx.lineWidth = 1;
  ctx.stroke();
  write(when, pillX + 14, 75, { weight: 500, color: pal.pillFg });
  write(L("·  AI 编程 Token 用量", "·  AI coding token usage"), 110 + brandW + 10, 75, { size: 14.5, color: pal.fg3, max: pillX - 140 - brandW });

  hRule(110);

  // Which tools, and which project or session if it is only one
  const tot = report.total;
  const tokensOf = (x) => x.input + x.output;
  const tools = scope.agent
    ? [scope.agent]
    : (report.agents || []).filter((a) => a.calls > 0).map((a) => a.agent);
  let bx = 64;
  for (const key of tools.filter((k) => AG[k])) {
    ctx.font = `500 14px ${fontSans}`;
    const w = Math.ceil(ctx.measureText(AG[key].name).width) + 46;
    roundRectPath(ctx, bx, 124, w, 30, 8);
    ctx.fillStyle = pal.pillBg;
    ctx.fill();
    ctx.strokeStyle = pal.hairline;
    ctx.lineWidth = 1;
    ctx.stroke();
    drawCanvasBrandMark(ctx, key, bx + 4, 128, 22, pal);
    write(AG[key].name, bx + 33, 139, { weight: 500, color: pal.fg1 });
    bx += w + 8;
  }
  const subject = shareSubject(scope, named);
  if (subject) write(subject, tools.length ? bx + 8 : bx, 139, { size: 14.5, max: W - 72 - bx });

  if (!tot.calls) {
    write(L("这段时间没有请求", "No requests in this period"), 64, 344, { size: 30, weight: 600, color: pal.fg1 });
  } else {
    // Four figures, the same as on the Usage page
    const label = { weight: 500, color: pal.fg3 };
    write(L("Token（输入 + 输出）", "Tokens (input + output)"), 64, 190, label);
    figure(fmtTok(tokensOf(tot)), 62, 240, 60, 390);
    write(L(`输入 ${fmtTok(tot.input)}  ·  输出 ${fmtTok(tot.output)}`, `${fmtTok(tot.input)} in  ·  ${fmtTok(tot.output)} out`), 64, 286, { max: 390 });

    vRule(476, 180, 296);
    write(L("API 标价折算", "API list-price equiv."), 502, 190, label);
    figure(costAmount(tot), 502, 240, 34, 222);
    write(unpricedNote(tot) || L("折算参考，非实际账单", "Reference value, not a bill"), 502, 286, { max: 222 });

    vRule(738, 180, 296);
    write(L("请求次数", "Requests"), 764, 190, label);
    figure(n(tot.calls), 764, 240, 34, 160);
    if (tot.reasoning) write(requestsNote(tot), 764, 286, { max: 166 });

    vRule(944, 180, 296);
    write(L("缓存命中率", "Cache hit rate"), 970, 190, label);
    figure(hitRate(tot), 970, 240, 34, 160);
    write(L(`缓存读取 ${fmtTok(tot.cache_read)}`, `${fmtTok(tot.cache_read)} cache read`), 970, 286, { max: 166 });

    hRule(316);

    const all = tokensOf(tot);
    const toolRows = (report.agents || []).filter((a) => a.calls > 0 && AG[a.agent]);
    // With one tool its badge says it all, and the models get the whole width.
    const wide = toolRows.length < 2;
    if (!wide) {
      vRule(584, 340, 556);
      write(L("工具构成", "By tool"), 64, 350, label);
      const barColors = { claude: "#D97757", codex: pal.codexBar, agy: pal.accent };
      const [barX, barY, barW] = [64, 374, 488];
      ctx.save();
      roundRectPath(ctx, barX, barY, barW, 10, 5);
      ctx.clip();
      ctx.fillStyle = pal.track;
      ctx.fillRect(barX, barY, barW, 10);
      let x = barX;
      toolRows.forEach((a, i) => {
        const w = (tokensOf(a) / Math.max(all, 1)) * barW;
        ctx.fillStyle = barColors[a.agent];
        ctx.fillRect(x, barY, i < toolRows.length - 1 ? Math.max(w - 2, 1) : barX + barW - x, 10);
        x += w;
      });
      ctx.restore();
      toolRows.forEach((a, i) => {
        const y = 422 + i * 50;
        drawCanvasBrandMark(ctx, a.agent, barX, y - 14, 28, pal);
        write(AG[a.agent].name, barX + 40, y, { size: 16, weight: 500, color: pal.fg1 });
        write(fmtTok(tokensOf(a)), barX + barW - 60, y, { size: 15.5, weight: 500, color: pal.fg1, mono: true, right: true });
        write(tokenShare(tokensOf(a), all), barX + barW, y, { size: 14.5, color: pal.fg3, mono: true, right: true });
      });
    }

    const mx = wide ? 64 : 616;
    const mw = W - 64 - mx;
    write(L("模型", "Models"), mx, 350, label);
    const models = shareModels(report, hidden, 4);
    const most = Math.max(...models.map((m) => m.tokens), 1);
    models.forEach((m, i) => {
      const y = 386 + i * 48;
      const right = `${fmtTok(m.tokens)}  ${tokenShare(m.tokens, all).padStart(4)}`;
      const w = write(right, mx + mw, y, { size: 14.5, mono: true, right: true });
      write(m.name, mx, y, { size: 15, weight: 500, color: m.other ? pal.fg2 : pal.fg1, mono: !m.other, max: mw - w - 24, middle: !m.other });
      roundRectPath(ctx, mx, y + 14, mw, 7, 3.5);
      ctx.fillStyle = pal.track;
      ctx.fill();
      if (m.tokens > 0) {
        roundRectPath(ctx, mx, y + 14, Math.max(8, (m.tokens / most) * mw), 7, 3.5);
        ctx.fillStyle = m.other ? pal.bar3 : i === 0 ? pal.accent : pal.bar2;
        ctx.fill();
      }
    });
  }

  hRule(580);

  // About the whole library, not just what the card counts
  const o = S.ov || {};
  const cov = o.coverage || (S.mem.status && S.mem.status.coverage);
  const freed = overviewMetrics(o).freed;
  const foot = [];
  if (cov && cov.discovered_sessions > 0) {
    foot.push(cov.complete
      ? L(`hibernut 已索引 ${n(cov.fts_indexed_sessions)} 个会话`, `${enPl(cov.fts_indexed_sessions, "session")} indexed in hibernut`)
      : L(`hibernut 已索引 ${n(cov.fts_indexed_sessions)} / ${n(cov.discovered_sessions)} 个会话`, `${n(cov.fts_indexed_sessions)} of ${enPl(cov.discovered_sessions, "session")} indexed in hibernut`));
  }
  if (freed > 0) foot.push(L(`已释放 ${bytes(freed)}`, `${bytes(freed)} freed`));
  write(foot.join("  ·  "), 64, 613, { weight: 500 });
  write(L("在本机统计  ·  hibernut.com", "Counted on this computer  ·  hibernut.com"), W - 64, 613, { color: pal.fg3, right: true });
}

/** What the card says, for those who can't see it. */
function shareCardText(report, { scope, named }) {
  const t = report.total;
  return [
    L("分享卡", "Share card"),
    rangeName(scope.range),
    periodText(report, true),
    scope.agent ? AG[scope.agent].name : L("全部工具", "All tools"),
    shareSubject(scope, named),
    t.calls ? `${fmtTok(t.input + t.output)} Tokens` : L("没有请求", "No requests"),
    t.calls ? L(`${n(t.calls)} 次请求`, requestsEn(t.calls)) : "",
    t.calls ? costText(t) : "",
  ].filter(Boolean).join(L("，", ", "));
}

/** A share card of what `scope` covers: { range, agent, session, project }, as on the Usage page. */
function openShareModal(scope) {
  const sh = S.share;
  sh.scope = { range: "30d", agent: "", session: null, project: "", ...scope };
  Object.assign(sh, { named: true, report: null, error: "", loading: false });
  let ctl;
  let timer = 0;
  const canvas = h("canvas", { id: "share-canvas", role: "img" });
  const rangeHost = h("div", { class: "seg", "data-seg": "share-range", role: "group", "aria-label": L("时间范围", "Time range") });
  const themeHost = h("div", { class: "seg", "data-seg": "share-theme", role: "group", "aria-label": L("卡片主题", "Card theme") });
  const filterHost = h("div", { class: "share-filters" });
  const stage = h("div", { class: "share-stage" });
  const status = h("p", { class: "share-status", role: "status" });
  const modelHost = h("div", { class: "share-models" });
  const actions = h("div", { class: "actions tight" });
  const isOpen = () => S.dlg && dlg.isConnected && !dlg.closest(".closing");

  const load = async () => {
    const seq = (openShareModal.seq = (openShareModal.seq || 0) + 1);
    clearTimeout(timer);
    sh.loading = true;
    sh.error = "";
    draw();
    let report = null;
    let error = "";
    try { report = await api("/api/usage?" + scopeParams(sh.scope)); } catch (e) { error = e.message; }
    if (seq !== openShareModal.seq || !isOpen()) return;
    Object.assign(sh, { report, error, loading: false });
    draw();
    // Still being counted: look again until it is done.
    if (report && !report.ready) timer = setTimeout(() => { if (isOpen()) load(); }, 2000);
  };
  const pick = (patch) => { Object.assign(sh.scope, patch); load(); };

  const copyImage = () => canvas.toBlob((blob) => {
    if (!blob) { toast(L("生成图片失败，请再试一次", "Could not make the image. Try again"), "err"); return; }
    const instead = L("无法复制图片，请改用“下载 PNG”", "Could not copy the image. Use Download PNG instead");
    if (!(navigator.clipboard && navigator.clipboard.write && typeof ClipboardItem !== "undefined")) { toast(instead, "err"); return; }
    navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]).then(
      () => toast(L("图片已复制", "Image copied"), "ok"),
      () => toast(instead, "err"),
    );
  }, "image/png");

  const drawFilters = () => {
    const chip = (id, label, icon, patch) => h("span", { class: "fchip" }, icon, h("span", { class: "fchip-t" }, label),
      h("button", { type: "button", id, class: "icon-btn", "aria-label": L(`移除筛选“${label}”`, `Remove filter “${label}”`), onclick: () => pick(patch) }, IC.close()));
    const { agent, project, session } = sh.scope;
    filterHost.replaceChildren(...[
      agent ? chip("share-no-agent", AG[agent].name, brandSvg(agent, 13), { agent: "" }) : null,
      project ? chip("share-no-project", L("项目：", "Project: ") + projName(project), null, { project: "" }) : null,
      session ? chip("share-no-session", L("会话：", "Session: ") + (session.title || L("(无标题)", "(untitled)")), null, { session: null }) : null,
      project || session
        ? h("label", { class: "check" },
            h("input", { type: "checkbox", id: "share-named", checked: sh.named, onchange: (e) => { sh.named = e.target.checked; draw(); } }),
            project && session ? L("图上显示项目名和会话标题", "Show project and session names on the image")
              : project ? L("图上显示项目名", "Show the project name on the image") : L("图上显示会话标题", "Show the session title on the image"))
        : null,
    ].filter(Boolean));
    filterHost.hidden = !filterHost.childElementCount;
  };

  const drawModels = () => {
    const models = (sh.report && sh.report.models) || [];
    const y = modelHost.lastElementChild ? modelHost.lastElementChild.scrollTop : 0;
    modelHost.hidden = !models.length;
    modelHost.replaceChildren(
      h("div", { class: "share-models-head", id: "share-models-label" }, L("可以写在图上的模型名（只写用量最大的几个）", "Model names allowed on the image (only the biggest are named)")),
      h("div", { class: "share-model-list", role: "group", "aria-labelledby": "share-models-label" }, models.map((m, i) => h("label", { class: "check" },
        h("input", {
          type: "checkbox",
          id: "share-model-" + i,
          checked: !sh.hidden.has(m.model),
          onchange: (e) => { if (e.target.checked) sh.hidden.delete(m.model); else sh.hidden.add(m.model); draw(); },
        }),
        h("span", { class: "nm" }, m.label || modelLabel("")),
        h("span", { class: "muted" }, fmtTok(m.input + m.output))))));
    modelHost.lastElementChild.scrollTop = y;
  };

  const draw = () => {
    const fid = dlg.contains(document.activeElement) ? document.activeElement.id : "";
    // Still counting and nothing found yet: that is not "no requests".
    const r = sh.report && (sh.report.ready || sh.report.total.calls) ? sh.report : null;
    const counting = sh.report && !sh.report.ready;
    const seg = (host, id, list, now, set) => host.replaceChildren(...list.map(([v, label]) => h("button", {
      type: "button",
      id: `share-${id}-${v}`,
      class: v === now ? "on" : "",
      "aria-pressed": String(v === now),
      onclick: () => set(v),
    }, label)));
    seg(rangeHost, "range", usageRanges(), sh.scope.range, (range) => pick({ range }));
    seg(themeHost, "theme", [["dark", L("深色", "Dark")], ["light", L("浅色", "Light")]], sh.theme, (theme) => { sh.theme = theme; draw(); });
    requestAnimationFrame(() => placeSegs(dlg));
    drawFilters();
    drawModels();

    if (r) {
      drawShareCard(canvas, r, sh);
      canvas.setAttribute("aria-label", shareCardText(r, sh));
    }
    stage.setAttribute("aria-busy", String(sh.loading));
    stage.replaceChildren(r
      ? h("button", { type: "button", id: "share-zoom", class: "share-shot", "aria-label": L("放大预览", "Enlarge preview"), onclick: zoom }, canvas)
      : sh.error
        ? h("div", { class: "empty" },
            h("span", { class: "h selectable" }, L("读取用量出错：", "Could not load usage: ") + sh.error),
            h("button", { type: "button", id: "share-retry", class: "btn", onclick: load }, L("重试", "Try again")))
        : h("div", { class: "loading" }, h("span", { class: "spin" }), counting ? L("正在统计…", "Counting…") : L("加载中…", "Loading…")));

    const { project, session } = sh.scope;
    const named = [
      L("总数", "totals"),
      L("工具名", "tool names"),
      project && sh.named ? L("项目名", "the project name") : null,
      session && sh.named ? L("会话标题", "the session title") : null,
    ].filter(Boolean);
    const empty = r && r.ready && !r.total.calls;
    status.textContent = sh.error ? "" : empty
      ? L("这个范围内没有请求，没有可以分享的数字。换个时间，或去掉筛选。", "There are no requests in this range, so nothing to share. Pick another period or remove a filter.")
      : counting
        ? L("还在统计用量，数完就能导出。", "Still counting usage. You can export once it is done.")
        : L(`图上只有${named.join("、")}和勾选的模型名。没勾选的模型算进“其他”，总数不变。`, `The image shows ${named.join(", ")} and the ticked model names. Models you untick count as “other”; totals stay the same.`);
    const off = !r || !r.ready || !r.total.calls || sh.loading;
    const file = r ? ["hibernut-usage", sh.scope.agent, r.start_date, r.end_date !== r.start_date ? r.end_date : ""].filter(Boolean).join("-") + ".png" : "";
    actions.replaceChildren(
      off
        ? h("button", { type: "button", id: "share-download-link", class: "btn ghost", disabled: true }, L("下载 PNG", "Download PNG"))
        : h("a", {
            id: "share-download-link",
            class: "btn ghost",
            href: "#",
            download: file,
            onclick: (e) => {
              try { e.currentTarget.href = canvas.toDataURL("image/png"); } catch {
                e.preventDefault();
                toast(L("生成图片失败，请再试一次", "Could not make the image. Try again"), "err");
              }
            },
          }, L("下载 PNG", "Download PNG")),
      h("button", { type: "button", id: "share-copy-btn", class: "btn", "data-dlg-ok": "1", disabled: off, onclick: copyImage }, L("复制图片", "Copy image")));

    if (fid && document.activeElement !== $(fid)) {
      const back = $(fid) || rangeHost.querySelector(".on");
      if (back && !back.disabled) back.focus({ preventScroll: true });
      else rangeHost.querySelector(".on").focus({ preventScroll: true });
    }
  };

  /** The whole card at a size one can read; on a phone it is wider than the screen and scrolls. */
  const zoom = () => {
    const big = h("canvas", { width: String(canvas.width), height: String(canvas.height), role: "img", "aria-label": canvas.getAttribute("aria-label") });
    big.getContext("2d").drawImage(canvas, 0, 0);
    const dialog = S.dlg;
    const was = { ...dialog };
    const close = () => {
      Object.assign(dialog, was);
      view.remove();
      if ($("share-zoom")) $("share-zoom").focus({ preventScroll: true });
    };
    const view = h("div", { class: "share-view", role: "dialog", "aria-modal": "true", "aria-label": L("分享卡预览", "Share card preview"), onclick: close },
      h("div", { class: "share-view-scroll" }, big),
      h("button", { type: "button", class: "icon-btn", "aria-label": L("关闭预览", "Close preview"), onclick: stop(close) }, IC.close()));
    // Esc, Enter and Tab belong to the preview while it is there.
    Object.assign(dialog, { el: view, cancel: close, ok: close, close: (v) => { close(); was.close(v); } });
    was.el.append(view);
    view.querySelector("button").focus({ preventScroll: true });
  };

  const dlg = h("div", { class: "dialog share-dlg", role: "dialog", "aria-modal": "true", "aria-labelledby": "share-dlg-title" },
    h("div", { class: "share-head" },
      h("h2", { id: "share-dlg-title" }, L("用量分享卡", "Usage share card")),
      h("button", { type: "button", id: "share-close", class: "icon-btn", "aria-label": L("关闭", "Close"), onclick: () => ctl.close(false) }, IC.close())),
    h("div", { class: "share-controls" }, rangeHost, themeHost),
    filterHost,
    stage,
    modelHost,
    h("div", { class: "share-foot" }, status, actions));

  ctl = openModal(dlg, () => clearTimeout(timer));
  $("share-close").focus({ preventScroll: true });
  // From the Usage page: start with the very numbers that are on it.
  const u = S.use;
  if (S.page === "usage" && u.data && u.data.ready && !u.stale && String(scopeParams(sh.scope)) === String(scopeParams(u))) {
    sh.report = u.data;
    draw();
  } else load();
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
    [S.settings, S.devices, S.mem.status] = await Promise.all([
      api("/api/settings"),
      api("/api/devices"),
      api("/api/memory/status").catch(() => S.mem.status),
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
    paintChrome();
    $("run-dot").className = "dot red";
    $("run-text").textContent = L("未连接", "Not connected");
    $("page-tools").replaceChildren();
    $("main").replaceChildren(h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.plug()),
      h("span", { class: "h selectable" }, L("无法连接 hibernut（请确认后台服务正在运行）：", "Cannot reach hibernut (is it running?): ") + e.message)));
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
    ? (b.new_bytes > 0
        ? L(`已备份 ${n(b.snapshots)} 个有更新的会话，新增 ${bytes(b.new_bytes)}`, `Backed up ${enPl(b.snapshots, "changed session")} (${bytes(b.new_bytes)} new)`)
        : L(`已备份 ${n(b.snapshots)} 个有更新的会话`, `Backed up ${enPl(b.snapshots, "changed session")}`))
    : L("所有备份均已是最新", "Everything is up to date"));
}));
window.addEventListener("hashchange", () => {
  const p = hashPage();
  if (p !== S.page) go(p);
});
let paneW = $("pane").clientWidth;
let chartTimer = 0;
window.addEventListener("resize", () => {
  placeSegs($("main"));
  placeNavMark();
  // The chart has as many dates under it as fit; draw it again once the width stays put.
  clearTimeout(chartTimer);
  if (S.page === "usage" && S.use.data) {
    chartTimer = setTimeout(() => {
      if ($("pane").clientWidth === paneW) return;
      paneW = $("pane").clientWidth;
      if (S.page === "usage") paint();
    }, 150);
  }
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
      const focusables = [...S.dlg.el.querySelectorAll("button:not([disabled]), input:not([disabled]), select:not([disabled]), a[href]")];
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
  const j = await api("/api/job").catch(() => null);
  if (j && j.running) pollJob();
  setInterval(() => {
    if (!(S.job && S.job.running) && document.visibilityState === "visible") refresh(true);
  }, 60000);
})();
