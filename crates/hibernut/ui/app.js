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
  if (p === "sessions") return "find";
  return PAGES.has(p) ? p : "home";
}
function hashPage() {
  const raw = location.hash.slice(1);
  const p = normPage(raw);
  if (raw === "sessions") {
    history.replaceState(null, "", "#find");
  }
  return p;
}

const S = {
  page: hashPage(),
  lang: (navigator.language || "").toLowerCase().startsWith("zh") ? "zh" : "en",
  ov: null,
  volumes: null,
  onb: { choice: "", days: null, busy: false, adding: false, error: "" }, // first screen
  arc: { starting: false, step: "", done: null }, // archiving: the step it is at, and { j, req, single } when over
  limit: 80,
  device: "",
  open: "",
  moreOpen: "", // the menu that is open, see moreMenu()
  mode: "idle",
  detail: null,
  ver: "",
  doing: null, // what the running job does, if it is about one session: { key, what }, what: "restore" or "archive"
  woken: null, // what a restore answered, with title, cmd, the search it belongs to and the row it was asked for in
  settings: null,
  devices: [],
  requests: [],
  folds: {}, // what is unfolded in Settings, see fold()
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
    project: "", // a folder from /api/projects
    days: "", // only the last so many
    neighbors: 1,
    limit: 24,
    res: null,
    loading: false,
    error: "",
    ctxOpen: {}, // what is unfolded on the result cards
    asked: "", // the query `res` is for, or will be
  },
  semantic: {
    status: null, // see fetchSemantic()
    seen: null,
  },
  projects: [],
  projectLabels: null,
  mcp: null,
  use: {
    range: "30d",
    agent: "",
    session: null,
    project: "",
    projects: [],
    by: "model",
    data: null,
    stale: false,
    order: { model: { key: "tokens", dir: "desc" }, tool: { key: "tokens", dir: "desc" }, project: { key: "tokens", dir: "desc" }, time: { key: "name", dir: "desc" } },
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

const SEARCH_PLACEHOLDER = () => L(
  "搜索报错、命令，或描述你记得的内容…",
  "Search an error, a command, or describe what you remember…",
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

/** Turns on from where the one before it was, however often the page is painted. */
const spin = () => h("span", { class: "spin", style: `animation-delay:-${Math.round(performance.now()) % 1600}ms` });

/** What stands where something is being loaded. app.css shows it after a moment, counted from when the waiting began. */
function waiting(text, after = 180) {
  const now = performance.now();
  if (!(waiting.el && document.contains(waiting.el))) waiting.since = now;
  return (waiting.el = h("div", { class: "loading", style: `animation-delay:${Math.round(after - now + waiting.since)}ms` }, spin(), text));
}

/**
 * Brings what is on the page up to what `kids` say without replacing it: a bar moves on, a
 * spinner goes on turning, the focus stays. Listeners stay too, so they mustn't depend on
 * what was true when they were made.
 */
function update(host, kids) {
  const was = [...host.childNodes];
  kids.forEach((now, i) => {
    const old = was[i];
    if (!old) return host.append(now);
    if (old.nodeName !== now.nodeName || (old.dataset && old.dataset.f !== now.dataset.f)) return old.replaceWith(now);
    if (old.nodeType === Node.TEXT_NODE) { if (old.data !== now.data) old.data = now.data; return; }
    for (const a of [...old.attributes]) if (!now.hasAttribute(a.name)) old.removeAttribute(a.name);
    for (const a of [...now.attributes]) {
      if (old.getAttribute(a.name) !== a.value && !a.value.startsWith("animation-delay")) old.setAttribute(a.name, a.value);
    }
    update(old, [...now.childNodes]);
  });
  for (const x of was.slice(kids.length)) x.remove();
}

/** Puts new content in place; its progress bars go on from where they were. */
function swap(host, kids) {
  const was = [...host.querySelectorAll(".bar > span")].map((x) => [x.parentElement.dataset.bar, x.offsetWidth / (x.parentElement.offsetWidth || 1)]);
  host.replaceChildren(...kids);
  for (const [id, part] of was) {
    const x = host.querySelector(`.bar[data-bar="${id}"] > span`);
    if (!x) continue;
    const to = x.style.width;
    x.style.width = part * 100 + "%";
    void x.offsetWidth;
    x.style.width = to;
  }
}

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
  let r, t;
  try {
    r = await fetch(path, {
      method: opts.method || (hasBody ? "POST" : "GET"),
      headers: hasBody ? { "content-type": "application/json" } : {},
      body: hasBody ? JSON.stringify(opts.body) : undefined,
      credentials: "same-origin",
    });
    t = await r.text();
  } catch {
    // The browser only says "Failed to fetch", in English.
    throw new Error(L("连不上 hibernut，请确认它正在运行", "hibernut can't be reached. Check that it is running"));
  }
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

/** The same as `human_bytes` in util.rs. */
function bytes(v) {
  let val = Math.max(0, Number(v) || 0);
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  // What is rounded up to 1000 is 1 of the next unit.
  while (Math.round(val) >= 1000 && i < u.length - 1) { val /= 1000; i++; }
  const tenths = Math.round(val * 10) / 10;
  return (i > 0 && tenths < 100 ? tenths.toFixed(1) : Math.round(val)) + " " + u[i];
}

function fmtTok(v) {
  const num = Number(v || 0);
  if (!num) return "0";
  if (num < 1e4) return n(num);
  const [d, u] = num < 999950 ? [1e3, "K"] : num < 999950000 ? [1e6, "M"] : num < 999950000000 ? [1e9, "B"] : [1e12, "T"];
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
const unpricedText = () => L("未计价", "Unpriced");
const noPriceTip = () => L("没有已知的公开标价", "No known public price");
const roundingTip = () => L("每行单独四舍五入，相加可能与总计相差几分钱。", "Rows are rounded one by one, so they may not add up to the total to the cent.");
const costTip = (s) => (s && s.unpriced_calls > 0
  ? L(`${n(s.unpriced_calls)} 次请求没有已知的公开标价，没有计入金额。`, `${noPriceTip()} for ${enPl(s.unpriced_calls, "request")}, left out of the amount.`)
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
  const year = withYear || twoYears || otherYear(b);
  if (p.start_date === p.end_date) return dayText(b, year);
  // The year stands first in Chinese, last in English.
  return S.lang === "zh" ? `${dayText(a, year)} – ${dayText(b, twoYears)}` : `${dayText(a, twoYears)} – ${dayText(b, year)}`;
}
const otherYear = (d) => d.getFullYear() !== new Date().getFullYear();
/** "Dec 3" */
const dayText = (d, year) => d.toLocaleDateString(S.lang === "zh" ? "zh-CN" : "en-US", { ...(year ? { year: "numeric" } : {}), month: "short", day: "numeric" });
/** How many days on the calendar a time is in the past. Not every day has 24 hours. */
const daysPast = (d, now = new Date()) => Math.round((new Date(now).setHours(0, 0, 0, 0) - new Date(d).setHours(0, 0, 0, 0)) / 864e5);

/** The same as `ago` in util.rs. Later than 30 days it's the date. */
function ago(ms) {
  if (!ms) return L("从未", "never");
  const at = new Date(ms);
  const days = daysPast(at);
  const min = Math.floor((Date.now() - ms) / 6e4);
  // Another computer's clock may be a little ahead.
  if (min < 1 && (days === 0 || min > -10)) return L("刚刚", "just now");
  if (min >= 1 && min < 60) return L(`${min} 分钟前`, `${min}m ago`);
  if (days === 0) return L(`${Math.floor(min / 60)} 小时前`, `${Math.floor(min / 60)}h ago`);
  if (days === 1) return L("昨天", "yesterday");
  if (days > 1 && days <= 30) return L(`${days} 天前`, `${days}d ago`);
  return dayText(at, otherYear(at));
}

/** "12-03 14:05", with the year if it isn't this one. */
function when(ms, year = otherYear(new Date(ms))) {
  const d = new Date(ms);
  const p = (x) => String(x).padStart(2, "0");
  return `${year ? d.getFullYear() + "-" : ""}${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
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
  card: () => svg(16, [["rect", { x: 2, y: 3, width: 12, height: 10, rx: 1.75 }], ["path", { d: "M5 7h2.5M5 9.8h6M10.5 6.2h.5" }]]),
  drive: () => svg(15, [["rect", { x: 2, y: 3.5, width: 11, height: 8, rx: 1.5 }], ["path", { d: "M2 8.5h11M10.5 10h.01" }]], "0 0 15 15"),
  folder: () => svg(16, [["path", { d: "M2.25 4.5A1.25 1.25 0 0 1 3.5 3.25h2.9l1.4 1.6h4.7a1.25 1.25 0 0 1 1.25 1.25v5.9a1.25 1.25 0 0 1-1.25 1.25h-9a1.25 1.25 0 0 1-1.25-1.25V4.5Z" }]]),
  dots: () => svg(16, [["circle", { cx: 3.5, cy: 8, r: 1, fill: "currentColor", stroke: "none" }], ["circle", { cx: 8, cy: 8, r: 1, fill: "currentColor", stroke: "none" }], ["circle", { cx: 12.5, cy: 8, r: 1, fill: "currentColor", stroke: "none" }]]),
  close: () => svg(15, [["path", { d: "M4 4l7 7M11 4l-7 7" }]], "0 0 15 15"),
  sort: () => svg(9, [["path", { d: "M4.5 1.5v6M2 5l2.5 2.5L7 5" }]], "0 0 9 9"),
};
const chev = () => { const c = IC.chev(); c.classList.add("ch"); return c; };
const stop = (f) => (e) => { e.stopPropagation(); f(e); };

/**
 * A button with a menu of what is done less often. Items: { id, label, run } or
 * { id, label, href }, with tip, danger and job (it starts one, so it waits for
 * the one that runs); null is a line between them.
 * `id` is in S.moreOpen while the menu is open, so that it stays open when the
 * page around it is painted anew. An item's own id keeps the focus on it when
 * others come in before it.
 */
function moreMenu(id, items) {
  const label = L("更多操作", "More actions");
  const list = () => h("div", { class: "more-menu" + (moreMenu.up ? " up" : ""), role: "menu", "aria-label": label }, items.map((x) => (x
    ? h(x.href ? "a" : "button", {
        ...(x.href ? { href: x.href, download: true } : { type: "button", ...(x.job ? jobWaits() : {}) }),
        role: "menuitem",
        tabindex: "-1",
        class: "more-item" + (x.danger ? " danger" : ""),
        "data-f": `${id}:${x.id}`,
        ...(x.tip ? { "data-tip": x.tip } : {}),
        // A link that is gone by then may not be followed.
        onclick: () => { if (x.href) setTimeout(() => close(true)); else { close(true); x.run(); } },
      }, x.label)
    : h("div", { class: "more-sep", role: "separator" }))));
  const close = (back) => {
    closeMore();
    if (back && btn.isConnected) btn.focus({ preventScroll: true });
  };
  const open = (last) => {
    closeMore();
    S.moreOpen = id;
    moreMenu.up = false;
    btn.setAttribute("aria-expanded", "true");
    const menu = wrap.appendChild(list());
    moreMenu.up = menu.getBoundingClientRect().bottom > innerHeight - 8;
    menu.classList.toggle("up", moreMenu.up);
    const all = menu.querySelectorAll(".more-item");
    if (all.length) all[last ? all.length - 1 : 0].focus({ preventScroll: true });
  };
  const btn = h("button", {
    type: "button",
    class: "icon-btn more-btn",
    "data-f": id,
    "aria-label": label,
    "aria-haspopup": "menu",
    "aria-expanded": String(S.moreOpen === id),
    "data-tip": label,
    onclick: () => (S.moreOpen === id ? close(true) : open()),
  }, IC.dots());
  const wrap = h("div", {
    class: "more-wrap",
    onclick: (e) => e.stopPropagation(),
    onkeydown: (e) => {
      if (S.moreOpen !== id) {
        if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); open(e.key === "ArrowUp"); }
        return;
      }
      if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(true); return; }
      // On to what comes after the button.
      if (e.key === "Tab") { close(true); return; }
      const all = [...wrap.querySelectorAll(".more-item")];
      const i = all.indexOf(document.activeElement);
      // A link only knows Enter.
      if (e.key === " " && i >= 0) { e.preventDefault(); all[i].click(); return; }
      const to = { ArrowDown: i + 1, ArrowUp: i < 0 ? all.length - 1 : i - 1, Home: 0, End: all.length - 1 }[e.key];
      if (to === undefined || !all.length) return;
      e.preventDefault();
      all[(to + all.length) % all.length].focus({ preventScroll: true });
    },
  }, btn, S.moreOpen === id ? list() : null);
  return wrap;
}

/** Closes the menu that is open, without painting anything anew. */
function closeMore() {
  S.moreOpen = "";
  const menu = document.querySelector(".more-menu");
  if (!menu) return;
  menu.parentElement.querySelector(".more-btn").setAttribute("aria-expanded", "false");
  menu.remove();
}

/** The two ways to take a conversation somewhere else, for a menu. */
const takeItems = (key) => [
  { id: "copy", label: L("复制给其他工具", "Copy for another tool"), tip: L("最早的提问加上最近的消息，长度适合贴到别的工具里", "The first request and the latest messages, short enough to paste"), run: () => copyBrief({ key }) },
  { id: "export", label: L("导出 Markdown", "Export Markdown"), href: "/api/session/" + encodeURIComponent(key) + "/export" },
];

/** What was said about these is over. */
function unsay(...topics) {
  for (const t of [...$("toasts").children]) if (topics.some((x) => t.topics.includes(x))) dropToast(t);
}

/** Takes a message away, now or fading. If it had the focus, that goes back to where it came from. */
function dropToast(t, fade) {
  const had = t.contains(document.activeElement);
  clearTimeout(t.timer);
  if (fade) {
    t.classList.add("out");
    setTimeout(() => t.remove(), 150);
  } else t.remove();
  if (!had) return;
  const { from } = dropToast;
  if (S.dlg) (S.dlg.el.contains(from) ? from : S.dlg.el.querySelector("button:not([disabled])")).focus({ preventScroll: true });
  else if (from && from.isConnected) from.focus({ preventScroll: true });
  else {
    document.activeElement.blur();
    refocus();
  }
}

/**
 * A message in the corner. kind: "ok", "info" or "err". An error stays until it
 * is closed, and with it up to two more; any other goes by itself, or when the
 * next one comes. topics: what it is about. It takes the place of what was said
 * about the same before, so an error goes once the thing has worked.
 */
function toast(msg, kind, ...topics) {
  const host = $("toasts");
  const text = String(msg);
  unsay(...topics);
  const errors = [];
  for (const t of [...host.children]) {
    if (t.kind !== "err" || t.text === text) dropToast(t);
    else if (!t.classList.contains("out")) errors.push(t);
  }
  if (kind === "err") errors.slice(0, -2).forEach((t) => dropToast(t));
  const t = h("div", { class: "toast " + kind, role: kind === "err" ? "alert" : "status" }, IC[kind](), h("span", {}, text),
    kind === "err" ? h("button", { type: "button", class: "icon-btn", "aria-label": L("关闭", "Close"), onclick: () => dropToast(t, true) }, IC.close()) : null);
  Object.assign(t, { kind, text, topics, at: Date.now() });
  host.append(t);
  if (kind === "err") return;
  // Not while someone reads it or takes something from it.
  const rest = () => clearTimeout(t.timer);
  const go = () => { rest(); t.timer = setTimeout(() => dropToast(t, true), 4500); };
  t.addEventListener("mouseenter", rest);
  t.addEventListener("mouseleave", go);
  go();
}
$("toasts").addEventListener("focusin", (e) => {
  if (e.relatedTarget && !$("toasts").contains(e.relatedTarget)) dropToast.from = e.relatedTarget;
});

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
  if (!lastFocus || S.dlg || !$("drawer").hidden || (a && a !== document.body && !a.disabled)) return;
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
    if (!S.dlg) $("toasts").classList.remove("up");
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
  // At the bottom, a message would lie on the buttons of a dialog.
  $("toasts").classList.add("up");
  return { modal, close };
}

/**
 * A question with two answers. With danger or ghostDanger, Cancel has the focus
 * and Enter never stands for the other button.
 */
function ask({ title, body, extra = null, ok, cancel = L("取消", "Cancel"), danger = false, ghostDanger = false }) {
  return new Promise((resolve) => {
    let ctl;
    const careful = danger || ghostDanger;
    const okCls = "btn" + (danger ? " danger" : ghostDanger ? " ghost danger" : "");
    const okB = h("button", { type: "button", class: okCls, "data-dlg-ok": careful ? null : "1", onclick: () => ctl.close(true) }, ok);
    const noB = cancel === null ? null : h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, cancel);
    const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
      h("h2", { id: "dlg-title" }, title),
      body ? h("p", {}, body) : null,
      extra,
      h("div", { class: "actions" }, noB, okB));
    ctl = openModal(dlg, (v) => resolve(Boolean(v)));
    (careful ? noB : okB).focus({ preventScroll: true });
  });
}

function copy(text, msg) {
  if (!text) return;
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(text).then(
      () => toast(msg || L("已复制到剪贴板", "Copied to clipboard"), "ok", "copy"),
      () => toast(L("复制失败，请选中文字手动复制", "Couldn’t copy it. Select the text and copy it by hand"), "err", "copy"),
    );
  } else {
    toast(L("这里不能直接复制，请选中文字手动复制", "Copying isn’t possible here. Select the text and copy it by hand"), "err", "copy");
  }
}

/** On Windows the resume command is one for PowerShell and does nothing in cmd.exe. */
const onPowerShell = () => Boolean(S.ov && S.ov.powershell);
const pasteIntoPS = () => L("粘贴到 PowerShell", "Paste into PowerShell");
const resumeCopied = () => L("续聊命令已复制", "Resume command copied") + (onPowerShell() ? L("，", ". ") + pasteIntoPS() : "");

function projName(p) {
  if (!p) return "";
  const parts = String(p).split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || p;
}
const tilde = (p) => String(p || "").replace(/^(\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)/, "~");
const hasDest = () => !!(S.ov && S.ov.destinations && S.ov.destinations.length);
/** Names as text: “NAS”, “Samsung T7” and “Studio”. */
const quoted = (list, and) => list.map((x, i) => (i ? L("、", i === list.length - 1 ? ` ${and} ` : ", ") : "") + L(`「${x}」`, `“${x}”`)).join("");
/** Backup locations the last sync couldn't get to. With one of them, nothing is archived that is to be kept only there. */
const failing = () => ((S.ov && S.ov.destinations) || []).filter((d) => d.error).map((d) => d.name);
const destNames = () => (hasDest() ? S.ov.destinations.map((d) => d.name) : []);

// -------------------------------------------------------------- job runner
const KEY_UNSAVED = "recovery_key_unconfirmed";
const working = () => !!(S.arc.starting || runJob.sending || (S.job && S.job.running));
/** What is being done to this session right now, or "". */
const doing = (key) => (S.doing && S.doing.key === key && working() ? S.doing.what : "");

/**
 * For a button that starts a job: while one runs it can't be used, and says why
 * when pointed at. Not `disabled`, which would lose the focus and the tooltip;
 * the listener below is what stops the click.
 */
const jobWaits = () => (working() ? { "aria-disabled": "true", "data-tip": L("等当前任务结束", "Waiting for the current task") } : {});
document.addEventListener("click", (e) => {
  if (!(e.target.closest && e.target.closest("[aria-disabled=true]"))) return;
  e.preventDefault();
  e.stopPropagation();
}, true);

/** The same for what is done to one session. Its button goes on saying what is happening. */
function jobButton(key, what, cls, f, label, run) {
  const mine = doing(key) === what;
  return h("button", {
    type: "button",
    class: "btn" + (cls && " " + cls) + (mine ? " working" : ""),
    "data-f": f,
    ...jobWaits(),
    ...(mine ? { "aria-busy": "true", "data-tip": null } : {}),
    onclick: stop(run),
  }, mine ? [spin(), what === "restore" ? L("正在恢复…", "Restoring…") : L("正在归档…", "Archiving…")] : label);
}

/**
 * Starts a job. Resolves to whether that worked; if not, it says so until it
 * does. failed: what that message begins with. about: its topic, the same as of
 * what comes of the job. wait: if something else is running, start when that is
 * over instead of giving up.
 */
async function runJob(path, body, onDone, { failed, about, wait }) {
  if (runJob.sending) return false; // a double click
  const again = () => runJob(path, body, onDone, { failed, about, wait });
  runJob.sending = true;
  try {
    await api(path, { body: body || {} });
    unsay("start:" + about);
    S.job = { running: true, kind: "", stage: "", done: 0, total: 0 };
  } catch (e) {
    runJob.sending = false;
    if (e.code === KEY_UNSAVED) { recoveryKeyDialog(again); return false; }
    if (e.status === 409 && wait) pollJob.next = again;
    // Also if something else was running: that ends, but this won't start by itself.
    else toast(failed + e.message, "err", about, "start:" + about);
    // Show what is running, so there is a reason to wait.
    if (e.status === 409) pollJob();
    return false;
  }
  runJob.sending = false;
  pollJob((j) => {
    if (j.code === KEY_UNSAVED) recoveryKeyDialog(again);
    else if (onDone) onDone(j);
  });
  return true;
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
      if (typeof j.kind === "string" && j.kind.startsWith("semantic-")) {
        await loadSemantic();
      }
    }
    if (S.page === "find") loadSemantic();
    await new Promise((r) => setTimeout(r, 550));
  }
  if (pollJob.on === me) pollJob.on = null;
  if (!working()) S.doing = null;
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
      error: note.req.mode === "move"
        ? L("移动时 hibernut 停止了。已经移动的会话不受影响，其余会话的加密副本仍在本机。", "hibernut stopped while moving sessions. Those already moved are fine, and the encrypted copies of the others are still on this computer.")
        : L("归档时 hibernut 停止了。已经归档的会话不受影响，其余会话的原文件没有移除。", "hibernut stopped while archiving. Sessions already archived are fine, and the originals of the others were not removed."),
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
      ? (x) => {
          const err = jobError(x);
          // The detail of these jobs is the key of the session.
          if (err) toast(err.pathGone ? L("恢复失败：找不到原来的项目文件夹", "Couldn’t restore: the project folder is gone") : L("恢复失败：", "Couldn’t restore: ") + err.msg, "err", "restore:" + x.detail);
          else surfaceWokenResult({}, x.result || {});
        }
      : null;
  if (j.running) {
    S.job = j;
    if (kept && kept.single) S.doing = { key: kept.req.keys[0], what: "archive" };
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

/** Versions in a backup location that this computer can't use, as text. "" if there are none. */
function unusable(reps) {
  const most = (what) => Math.max(0, ...(reps || []).map((r) => r[what] || 0));
  const damaged = most("damaged");
  const newer = most("newer");
  return damaged ? L(`已同步，但有 ${damaged} 个版本记录损坏。请再同步其他电脑自动修复`, `Synced, but ${enPl(damaged, "version")} need repair from your other computer`)
    : newer ? L(`已同步，但有 ${newer} 个版本来自新版 hibernut，请先升级`, `Synced, but ${enPl(newer, "version")} require a newer hibernut`) : "";
}

/** Messages that are over once every backup location is synced: that it failed, and that copies are still to be deleted there. */
const untilSynced = () => [...$("toasts").children].filter((t) => t.topics.some((x) => x === "sync" || x.startsWith("copies:")));

/** Every backup location was synced. Versions that can't be used are another matter: only a report without any ends that message. */
function synced(reps) {
  for (const t of untilSynced()) dropToast(t);
  if (reps && reps.length && !unusable(reps)) unsay("versions");
}

const backupFailed = () => ({ failed: L("备份失败：", "Couldn’t back up: "), about: "backup" });

function backupDone(j, first) {
  if (j.error) return toast(L("备份失败：", "Couldn’t back up: ") + j.error, "err", "backup");
  const { backup: b = {}, sync } = j.result || {};
  const failed = b.failed || [];
  const bad = syncErrors(sync);
  if (failed.length) toast(L(`${n(failed.length)} 个会话备份失败：${failed[0][1]}`, `Couldn’t back up ${sessionsN(failed.length)}: ${failed[0][1]}`), "err", "backup");
  else unsay("backup");
  if (bad) return toast(L("已在本机备份，但同步失败：", "Backed up on this computer, but couldn’t sync: ") + bad, "err", "sync");
  synced(sync);
  if (failed.length) return;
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
    [k, S.passSet] = await Promise.all([api("/api/key"), api("/api/key/passphrase").then((r) => r.set, () => S.passSet)]);
  } catch (e) {
    toast(L("读取恢复密钥失败：", "Couldn’t get the recovery key: ") + e.message, "err", "key");
    return;
  }
  unsay("key");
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
    h("h2", { id: "dlg-title" }, then ? L("先保存恢复密钥", "Save your recovery key first") : unsaved ? L("保存恢复密钥", "Save your recovery key") : L("恢复密钥", "Recovery key")),
    h("p", {}, then
      ? [!hasDest()
          // A key is no help when the copies are gone as well.
          ? L("归档会移除原文件，只留加密副本，这把密钥能打开它们。现在没有设置备份位置：如果这台电脑损坏或丢失，副本也会一起丢失。",
              "Archiving removes the originals and keeps encrypted copies, which this key opens. No backup location is set up: if this computer breaks or is lost, the copies are lost with it.")
          : S.passSet
            ? L("归档会移除原文件，只留加密副本。如果这台电脑损坏或丢失，需要这把密钥或备份密码才能打开它们。",
                "Archiving removes the originals and keeps encrypted copies. If this computer breaks or is lost, you need this key or your backup passphrase to open them.")
            : L("归档会移除原文件，只留加密副本。如果这台电脑损坏或丢失，需要这把密钥才能打开它们。",
                "Archiving removes the originals and keeps encrypted copies. If this computer breaks or is lost, you need this key to open them."),
        L("请把密钥存到别处，比如密码管理器。", " Keep the key somewhere else, such as a password manager.")]
      : [L("有了它，就能在任何电脑上打开你的加密备份。请存到这台电脑以外的地方，也不要给别人看。",
          "It opens your encrypted backups on any computer. Keep it somewhere other than this computer, and don’t share it."),
        unsaved ? L("确认保存之前，不会归档任何会话。", " Nothing is archived until you confirm that it is saved.") : null]),
    h("div", { class: "keybox", id: "key-text" }, k.key),
    h("div", { class: "actions start" },
      copyB,
      h("a", { class: "btn ghost", id: "key-file", href: "/api/key/file", download: "hibernut-recovery-key.txt" }, L("存为文件", "Save to a file"))),
    unsaved ? h("label", { class: "check wrap" }, tick, h("span", {}, L("我已把密钥保存到这台电脑以外的地方", "I’ve saved this key somewhere other than this computer"))) : null,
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
    const enter = (e) => { if (e.key === "Enter" && !e.isComposing && e.keyCode !== 229) { e.preventDefault(); submit(); } };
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

// ------------------------------------------------------------------ What can be searched
// Every number about indexing, on any page, comes from the `coverage` the server
// sent last (S.semantic.status), and every page says it with the words of semanticParts().

/** Ask how much is searchable. Answers may overtake each other: an older one never replaces a newer one. */
async function fetchSemantic() {
  const seq = (fetchSemantic.seq = (fetchSemantic.seq || 0) + 1);
  const st = await api("/api/semantic/status");
  if (seq > (fetchSemantic.shown || 0)) {
    fetchSemantic.shown = seq;
    const lacked = S.semantic.status && (S.semantic.status.unembedded_sessions > 0 || !S.semantic.status.model_ready);
    S.semantic.status = st;
    coverageChanged(st.coverage);
    // What was found by text alone may be found by meaning now.
    const r = S.find.res;
    if (lacked && st.model_ready && !st.unembedded_sessions && S.page === "find" && S.find.q.trim() && r
      && (r.mode !== "hybrid" || r.searched_embedded_sessions < r.searched_sessions)) runRecall();
  }
  return S.semantic.status;
}

/** What was worked out from a library that wasn't completely read yet is asked for again once it is. */
function coverageChanged(c) {
  const now = c.complete ? `${c.discovered_sessions}/${c.fts_indexed_sessions}` : "";
  const before = S.semantic.seen;
  S.semantic.seen = now;
  if (!now || now === before) return;
  if (before !== null) loadProjects();
  if (S.page === "find" && S.find.q.trim() && S.find.res && !S.find.res.coverage.complete) runRecall();
}

/** One of: empty, download, text-running, text-paused, text-waiting, no-model, vectors-running, vectors-paused, vectors-waiting, done. */
function semanticView() {
  const st = S.semantic.status;
  if (!st) return null;
  const c = st.coverage;
  const j = S.job;
  const mine = Boolean(j && String(j.kind || "").startsWith("semantic-"));
  const jobOn = mine && j.running;
  const working = jobOn || st.backfill_running;
  const how = st.paused && !jobOn ? "paused" : working ? "running" : "waiting";
  const downloading = jobOn && j.kind === "semantic-enable" && !st.model_ready;
  const kind = downloading
    ? "download"
    : c.discovered_sessions === 0
      ? "empty"
      : !c.complete
        ? "text-" + how
        : !st.model_ready
          ? "no-model"
          : st.unembedded_sessions > 0
            ? "vectors-" + how
            : "done";
  return {
    kind,
    jobOn,
    total: c.discovered_sessions,
    // One that couldn't be read counts as indexed, but there is nothing of it to find.
    searchable: c.fts_indexed_sessions - c.unreadable_sessions,
    pending: c.pending_sessions,
    embedded: c.embedded_sessions,
    embeddedChunks: Math.min(st.embedded_chunks, st.total_chunks),
    unreadable: c.unreadable_sessions,
    chunks: st.total_chunks,
    modelReady: st.model_ready,
    modelSize: st.model_bytes > 0 ? bytes(st.model_bytes) : "",
    done: downloading && j.stage === "download" ? j.done || 0 : 0,
    goal: downloading && j.stage === "download" ? j.total || 0 : 0,
    // The last thing tried didn't work, and there still is something to do.
    failed: mine && !j.running && j.error && kind !== "done" ? j.error : "",
    failedDownload: mine && !j.running && j.kind === "semantic-enable" && !st.model_ready,
  };
}


/** The state in words: {text, note, warn, pct (null: no telling how far), button: [label, action]}. */
function semanticParts(v) {
  const of = `${n(v.searchable)} / ${n(v.total)}`;
  const all = v.searchable === v.total;
  // In passages: a session may have thousands of them, and would seem stuck.
  const vec = `${n(v.embeddedChunks)} / ${n(v.chunks)}`;
  const byText = L(`${n(v.embedded)} / ${n(v.total)} 个会话已支持语义搜索，其余目前按全文搜索`, `Semantic search covers ${n(v.embedded)} of ${enPl(v.total, "session")} so far. The rest are searched by full text`);
  const p = {};
  const pct = (a, b) => (b > 0 ? Math.min(100, (a / b) * 100) : null);
  const resume = [L("继续", "Resume"), resumeIndexing];
  if (v.kind === "empty") {
    p.text = L("还没有会话。用过 Claude Code、Codex 或 Antigravity 后，这里就能搜索。", "No sessions yet. Use Claude Code, Codex or Antigravity, then search here.");
  } else if (v.kind === "download") {
    p.text = v.goal > 0
      ? L(`正在下载语义模型：${bytes(v.done)} / ${bytes(v.goal)}`, `Downloading the semantic model: ${bytes(v.done)} of ${bytes(v.goal)}`)
      : L("正在准备下载语义模型…", "Getting ready to download the semantic model…");
    p.note = L("下载期间全文搜索照常可用。", "Full-text search keeps working meanwhile.");
    p.pct = v.goal > 0 ? pct(v.done, v.goal) : null;
  } else if (v.kind === "text-running") {
    p.text = L(`正在读取会话内容，已有 ${of} 个会话可以搜索`, `Reading your sessions: ${of} can be searched so far`);
    p.pct = pct(v.searchable, v.total);
  } else if (v.kind === "text-paused") {
    p.text = L(`索引已暂停，${of} 个会话可以搜索，还有 ${n(v.pending)} 个没读取`, `Indexing is paused: ${of} sessions can be searched, ${n(v.pending)} not read yet`);
    p.button = resume;
  } else if (v.kind === "text-waiting") {
    p.text = L(`${of} 个会话可以搜索，还有 ${n(v.pending)} 个没读取`, `${of} sessions can be searched, ${n(v.pending)} not read yet`);
    p.button = [L("立即读取", "Read them now"), startBackfill];
  } else if (v.kind === "no-model") {
    p.text = all
      ? L(`${n(v.total)} 个会话都可以全文搜索`, `Full-text search covers ${v.total === 1 ? "your session" : `all ${n(v.total)} sessions`}`)
      : L(`${of} 个会话可以全文搜索`, `Full-text search covers ${of} sessions`);
    p.note = L(
      "启用语义搜索后，换个说法或中英文混着问也能找到。模型只下载一次，连不上 Hugging Face 时自动改用镜像 hf-mirror.com，之后搜索无需联网。",
      "Semantic search also finds things you describe in other words or another language. The model is downloaded once, from Hugging Face or its mirror hf-mirror.com. After that, searching works offline.",
    );
    p.button = [enableLabel(v), enableSemantic];
  } else if (v.kind === "vectors-running") {
    p.text = L(`正在建立语义索引，已完成 ${vec} 段内容`, `Building the semantic index: ${vec} passages done`);
    p.note = byText + L("。", ".");
    p.pct = pct(v.embeddedChunks, v.chunks);
  } else if (v.kind === "vectors-paused") {
    p.text = L(`语义索引已暂停，已完成 ${vec} 段内容`, `The semantic index is paused: ${vec} passages done`);
    p.note = byText + L("。", ".");
    p.button = resume;
  } else if (v.kind === "vectors-waiting") {
    p.text = L(`语义索引已完成 ${vec} 段内容`, `The semantic index covers ${vec} passages`);
    p.note = byText + L("，稍后会自动补上。", " and will be added later.");
    p.button = [L("现在补上", "Add them now"), startBackfill];
  } else {
    p.text = all
      ? L(`${n(v.total)} 个会话都可以全文搜索和语义搜索`, `Full-text and semantic search cover ${v.total === 1 ? "your session" : `all ${n(v.total)} sessions`}`)
      : L(`${of} 个会话可以全文搜索和语义搜索`, `Full-text and semantic search cover ${of} sessions`);
  }
  if (v.unreadable > 0) {
    p.warn = L(
      `有 ${n(v.unreadable)} 个会话的内容读不出来，暂时搜不到，几小时后会自动再试。`,
      `${enPl(v.unreadable, "session")} couldn't be read and can't be searched. hibernut tries again in a few hours.`,
    );
  }
  if (v.failed) {
    p.warn = (v.failedDownload ? L("下载语义模型失败：", "Couldn’t download the semantic model: ") : L("上次建立索引失败：", "Couldn’t finish indexing last time: ")) + v.failed;
    p.bad = true;
    if (p.button) p.button = [v.failedDownload ? L("重新下载", "Try the download again") : L("重试", "Try again"), p.button[1]];
  }
  return p;
}

const enableLabel = (v) => (v.modelSize ? L(`下载约 ${v.modelSize} 并启用`, `Download ~${v.modelSize} & enable`) : L("下载并启用", "Download & enable"));

function semanticProgress(p) {
  if (p.pct === undefined) return null;
  const known = p.pct !== null;
  return h("div", {
    class: "bar" + (known ? "" : " indet"),
    "data-bar": "semantic",
    role: "progressbar",
    "aria-label": p.text,
    "aria-valuemin": known ? "0" : null,
    "aria-valuemax": known ? "100" : null,
    "aria-valuenow": known ? String(Math.round(p.pct)) : null,
  }, h("span", { style: known ? `width:${Math.max(2, p.pct)}%` : "" }));
}

const semanticButton = (p, cls) => (p.button ? h("button", { type: "button", class: cls, "data-f": "semantic-act", onclick: () => { const { button } = semanticParts(semanticView()); if (button) semanticAct(button[1]); } }, p.button[0]) : null);

/** A double click asks once. Not by disabling the button: it would lose the focus. */
async function semanticAct(f) {
  if (semanticAct.busy) return;
  semanticAct.busy = true;
  try { await f(); } finally { semanticAct.busy = false; }
}

/** The same block on Overview and Find. */
function semanticBlock(p) {
  return [
    h("div", { class: "semantic-status-row" },
      h("span", { class: "semantic-status-stats" }, p.text),
      semanticButton(p, "btn ghost sm")),
    semanticProgress(p),
    p.note ? h("p", { class: "recall-note" }, p.note) : null,
    p.warn ? h("p", { class: "recall-note" + (p.bad ? " bad" : "") }, p.warn) : null,
  ];
}

/** Bring what the page shows about indexing up to date, and nothing else of it: typing goes on undisturbed. */
function paintSemantic() {
  const v = semanticView();
  const sig = JSON.stringify([S.lang, v, Boolean(S.find.q.trim())]);
  for (const [id, make] of [["semantic-status-host", findSemantic], ["hero-semantic", heroSemantic], ["settings-search", searchRows]]) {
    const host = $(id);
    if (!host || host.dataset.sig === sig) continue;
    const f = host.contains(document.activeElement) ? document.activeElement.dataset.f : null;
    host.dataset.sig = sig;
    update(host, make().flat(Infinity).filter(Boolean));
    if (host.contains(document.activeElement)) continue;
    const again = f && host.querySelector(`[data-f="${f}"]`);
    if (again) again.focus({ preventScroll: true });
  }
}

// ------------------------------------------------------------------ chrome
function paintChrome() {
  document.documentElement.lang = S.lang === "zh" ? "zh-CN" : "en";
  const names = {
    home: L("概览", "Overview"),
    find: L("搜索", "Search"),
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
    if (ROOT.classList.contains("native")) {
      const key = (x) => (IS_MAC ? "⌘" : "Ctrl+") + x;
      b.dataset.tip = key([...PAGES].indexOf(tab) + 1) + (tab === "settings" ? " · " + key(",") : "");
    }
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

  $("drawer-close").setAttribute("aria-label", L("关闭", "Close"));

  const tools = $("page-tools");
  if (tools.firstChild) tools.replaceChildren();
}

/** The buttons move when the sidebar turns into a bar and back. */
function placeNavMark() {
  const on = $("tabs").querySelector("button.on");
  if (on) $("tabs").querySelector(".nav-ind").style.setProperty("--y", on.offsetTop + "px");
}

/** The status line: a name, which may be cut off, and a figure, which never is. Changed in place, so that it can be clicked meanwhile. */
function setRun(tone, label, num = "", tip = "") {
  $("run-dot").className = "dot " + tone;
  const [l, f] = $("run-text").children;
  l.textContent = label;
  f.textContent = num;
  if (tip) $("run-line").dataset.tip = tip;
  else delete $("run-line").dataset.tip;
}

function paintRun() {
  trHead(openTranscript.now);
  const j = S.job;
  const o = S.ov;
  const of = (x) => (x.total > 0 ? `${n(x.done)} / ${n(x.total)}` : "");
  const percent = (x) => (x.total > 0 ? Math.round((x.done / x.total) * 100) + "%" : "");
  const indexing = L("建立语义索引", "Semantic index");
  const reading = L("读取会话", "Reading sessions");
  const counting = L("统计用量", "Counting usage");
  const scanning = L("扫描会话", "Scanning sessions");
  if (j && j.running) {
    if (j.kind === "update") return setRun("orange", L("正在下载更新", "Downloading update"), percent(j));
    if (j.stage === "download" || j.stage === "model" || (j.kind === "semantic-enable" && !(S.semantic.status && S.semantic.status.model_ready) && j.stage !== "embed")) {
      return setRun("orange", L("正在下载语义模型", "Downloading model"), j.total > 10000 ? percent(j) : "");
    }
    const names = {
      backup: L("正在备份", "Backing up"),
      archive: L("正在归档", "Archiving"),
      wake: L("正在恢复", "Restoring"),
      restore: L("正在恢复", "Restoring"),
      sync: L("正在同步", "Syncing"),
      prune: L("正在清理", "Cleaning up"),
      verify: L("正在校验", "Verifying"),
      request: L("正在执行", "Working"),
      scan: scanning,
      usage: counting,
      upload: L("正在上传", "Uploading"),
      download: L("正在下载", "Downloading"),
      delete: L("正在删除", "Deleting"),
      embed: indexing,
      index: reading,
      "semantic-enable": indexing,
      "semantic-backfill": reading,
      "semantic-rebuild": L("重建索引", "Rebuilding index"),
      backfill: reading,
    };
    return setRun("orange", (["delete", "restore", "wake"].includes(j.kind) ? names[j.kind] : names[j.stage] || names[j.kind]) || L("正在处理", "Working"), of(j));
  }
  if (o && o.scanning && o.scanning.running) return setRun("orange", o.scanning.stage === "usage" ? counting : scanning, of(o.scanning));
  const v = semanticView();
  if (v && /-running$/.test(v.kind)) {
    return v.kind === "text-running"
      ? setRun("orange", reading, `${n(v.searchable)} / ${n(v.total)}`)
      : setRun("orange", indexing, `${n(v.embeddedChunks)} / ${n(v.chunks)}`);
  }
  if (!o) return;
  if (o.paused) return setRun("gray", L("自动备份和归档已暂停", "Backup and archiving paused"));
  if (o.destinations && o.destinations.length) {
    const err = o.destinations.find((d) => d.error);
    if (err) {
      const failed = L(`同步到「${err.name}」失败`, `Couldn’t sync to “${err.name}”`);
      return setRun("red", failed, "", failed + L("：", ": ") + err.error);
    }
    return o.last_backup ? setRun(backsUp(o) ? "" : "gray", L("已备份", "Backed up"), ago(o.last_backup)) : setRun("gray", L("还没有备份", "Not backed up yet"));
  }
  const { autoOn, needsKey } = overviewMetrics(o);
  if (isOnboardingNeeded(o)) return setRun("gray", L("等待设置", "Setup not finished"));
  if (!autoOn) return setRun("gray", L("自动归档已关闭", "Auto-archive off"));
  if (needsKey) return setRun("orange", L("自动归档：等待保存恢复密钥", "Auto-archive: waiting for recovery key"));
  if (!(o.scheduler && o.scheduler.running)) return setRun("orange", L("自动归档未运行", "Auto-archive not running"));
  return setRun("", L("自动归档已开启", "Auto-archive on"));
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
      unsay("save");
      paint();
      refresh();
    } catch (e) { toast(L("保存失败：", "Couldn’t save: ") + e.message, "err", "save"); }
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
    w.error = L("备份位置还没有添加。请先点「测试并添加」，或者取消它。", "The backup location hasn’t been added yet. Click “Test and add” first, or cancel it.");
    paint();
    return;
  }
  w.busy = true;
  w.error = "";
  paint();
  try {
    await api("/api/settings", { body: { key: "auto_archive_days", value: w.choice === "auto" ? w.days : null } });
    if (S.ov) S.ov.onboarding_needed = false;
    S.addDest = "";
    S.destDraft = {};
  } catch (e) {
    w.error = L("保存失败：", "Couldn’t save your choice: ") + e.message;
  }
  w.busy = false;
  await refresh();
  // Archiving waits for the key, so that comes next. "Not now" is an answer too: Overview goes on asking.
  if (!w.error && w.choice === "auto" && S.ov && S.ov.recovery_key_saved === false) recoveryKeyDialog();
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

/** Claude Code deletes old sessions by itself. sooner: a button for an earlier archiving age. */
function cleanupNotice(c, sooner) {
  const what = L(
    `Claude Code 会自己删除超过 ${n(c.days)} 天未修改的会话，而那时 hibernut 可能还没有副本。`,
    `Claude Code itself deletes sessions not modified for ${enPl(c.days, "day")}, maybe before hibernut has a copy. `);
  // Set up early enough, but nothing happens until this is over.
  if (c.held_by) {
    const paused = c.held_by === "paused";
    return h("div", { class: "notice", id: "claude-cleanup" }, IC.warn(),
      h("span", {}, what, paused
        ? L("hibernut 已暂停，不会自动备份或归档。", "hibernut is paused, so nothing is backed up or archived automatically.")
        : L("自动归档要等你保存恢复密钥后才会开始。", "Auto-archive starts once you have saved your recovery key.")),
      paused
        ? h("button", { type: "button", class: "btn ghost sm", id: "cleanup-resume", onclick: () => setKey("paused", "off") }, L("继续运行", "Resume"))
        : h("button", { type: "button", class: "btn ghost sm", id: "cleanup-key", onclick: () => recoveryKeyDialog() }, L("保存恢复密钥…", "Save recovery key…")));
  }
  return h("div", { class: "notice", id: "claude-cleanup" }, IC.warn(),
    h("span", {}, what, L(
      `可以${sooner ? "提早归档、" : ""}${hasDest() ? "开启自动备份" : "添加备份位置"}，或在 Claude Code 的设置里调大 `,
      `You can ${sooner ? "archive sooner, " : ""}${hasDest() ? "turn on automatic backup" : "add a backup location"}, or raise `),
      h("code", { class: "cmd", "data-tip": tilde(c.settings) }, "cleanupPeriodDays"),
      L("。", " in Claude Code’s settings.")),
    sooner);
}

/** The same on Overview and in Settings, where the earlier age is one click away. */
const cleanupGap = (c) => (c && c.gap
  ? cleanupNotice(c, c.archive_days
    ? h("button", { type: "button", class: "btn ghost sm", id: "archive-sooner", onclick: () => setKey("auto_archive_days", c.archive_days) }, L(`${c.archive_days} 天就自动归档`, `Auto-archive after ${enPl(c.archive_days, "day")}`))
    : null)
  : null);

const unreadNotices = (list) => (list || []).map((u) => h("div", { class: "notice" }, IC.warn(),
  h("span", { class: "selectable" }, L(
    `${(AG[u.agent] || AG.claude).name}：无法读取文件夹（${u.error || "没有读取权限"}）：${tilde(u.path)}。它的会话仍按上次读到的显示。`,
    `${(AG[u.agent] || AG.claude).name}: folder can't be read (${u.error || "permission denied"}): ${tilde(u.path)}. Its sessions are shown as they were last seen.`))));

const verifyWhere = () => L("在「设置 → 高级」里校验备份", "run Verify backups in Settings, under Advanced");

const REBUILT_SEEN = "hibernut.rebuilt";
/** Said for a day after the search index had to be made again, or until it is dismissed. */
function rebuiltNotice(o) {
  const r = o.index_rebuilt;
  if (!r || Date.now() - r.at > 864e5 || S.rebuiltSeen === r.at) return null;
  try { if (localStorage.getItem(REBUILT_SEEN) === String(r.at)) return null; } catch {}
  const what = r.damaged ? L("搜索索引已损坏，现已重建。", "The search index was damaged and has been rebuilt.") : L("搜索索引不见了，现已重建。", "The search index was missing and has been rebuilt.");
  const bad = r.unreadable > 0
    ? L(`但有 ${n(r.unreadable)} 个已保存的版本读不出来，请${verifyWhere()}。`, ` But ${enPl(r.unreadable, "saved version")} can’t be read: ${verifyWhere()}.`)
    : r.stored && !r.unchecked ? L("已归档的会话都完好。", " Your archived sessions are intact.") : "";
  const away = r.unchecked > 0
    ? L(`有 ${n(r.unchecked)} 个已归档的会话无法检查，因为有备份位置没有连接。`, ` ${enPl(r.unchecked, "archived session")} couldn’t be checked, because a backup location isn’t connected.`)
    : "";
  return h("div", { class: "notice", id: "index-rebuilt" }, r.unreadable > 0 ? IC.warn() : IC.info(),
    h("span", {}, what + bad + away),
    h("button", { type: "button", class: "icon-btn", "aria-label": L("关闭提示", "Dismiss"), onclick: () => { S.rebuiltSeen = r.at; try { localStorage.setItem(REBUILT_SEEN, r.at); } catch {} paint(); } }, IC.close()));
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

  // Claude Code deletes old sessions itself: where 30 days is too late, offer an
  // earlier age. Once, so that the offer doesn't change while someone reads it.
  const cl = o.claude_cleanup;
  w.days ??= (cl && cl.gap && cl.days <= 30 && cl.archive_days) || 30;
  const inTime = cl && w.days < cl.days;
  const lost = cl && cl.gap ? h("span", { class: "sub risk" }, IC.warn(), h("span", {}, L(
    `Claude Code 会自己删除超过 ${n(cl.days)} 天未修改的会话。那之前没有归档或备份的，以后就恢复不了。`,
    `Claude Code itself deletes sessions not modified for ${enPl(cl.days, "day")}. Any you haven’t archived or backed up by then can’t be restored.`))) : null;
  const option = (id, title, ...lines) => h("label", { class: "choice" + (w.choice === id ? " on" : "") },
    h("input", {
      type: "radio",
      name: "old-sessions",
      id: "choose-" + id,
      value: id,
      checked: w.choice === id,
      disabled: w.busy,
      onchange: () => { w.choice = id; w.error = ""; paint(); },
    }),
    h("span", { class: "grow" }, h("span", { class: "t" }, title), lines.map((x) => (typeof x === "string" ? h("span", { class: "sub" }, x) : x))));

  const dests = o.destinations || [];
  const moves = o.effective_put_away_mode === "move";
  const bad = failing();
  const each = dests.length > 1;
  const places = [
    dests.map((d) => h("p", { class: "place" + (d.error ? " bad" : "") }, d.error ? IC.warn() : IC.ok(),
      h("span", {}, L(`已添加「${d.name}」。`, `Added “${d.name}”. `), d.error ? L("同步失败：", "Couldn’t sync: ") + d.error : ""))),
    // Once for all of them: each one gets its own copy.
    h("p", { class: "onboard-note" }, moves
      ? L(`归档的会话会先在本机加密，然后${each ? "存到每个备份位置" : "只存到那里"}，本机不保留。`, `Archived sessions are encrypted here first, then kept ${each ? "in each of these locations" : "only there"}, with no copy on this computer.`)
      : L(`归档的会话会先在本机加密，再存到${each ? "每个备份位置" : "那里"}，本机也保留一份。`, `Archived sessions are encrypted here first, then stored ${each ? "in each of these locations" : "there"} as well as on this computer.`),
      moves && bad.length ? L(`${quoted(bad, "and")}能够同步之前，不会归档任何会话。`, ` Nothing is archived until ${quoted(bad, "and")} can be synced.`) : ""),
  ];
  const keyNext = w.choice === "auto" && o.recovery_key_saved === false;

  return h("section", { class: "card onboard-card", id: "onboarding-card", "aria-labelledby": "onboard-title" },
    h("div", { class: "onboard-top" },
      h("h2", { id: "onboard-title" }, L("开始使用 hibernut", "Set up hibernut")),
      languageSeg("onboard-lang")),
    h("p", { class: "onboard-text" }, found, L("在你选好之前，不会归档任何会话。", "Nothing is archived until you choose.")),
    h("div", { class: "onboard-part", role: "radiogroup", "aria-labelledby": "onboard-q1" },
      h("h3", { id: "onboard-q1" }, L("旧会话怎么处理？", "What should happen to old sessions?")),
      option("manual", L("仅手动归档", "Manual archive only"),
        L("由你挑选会话，hibernut 不会自动归档。", "You pick the sessions. hibernut never archives by itself."),
        lost),
      option("auto", L(`自动归档超过 ${w.days} 天未修改的会话`, `Auto-archive sessions not modified for ${w.days}+ days`),
        L("每个会话先备份并校验，再移除原文件。归档后仍可搜索和恢复。", "Each one is backed up and checked before its original is removed. You can still search and restore it."),
        inTime
          ? L(`Claude Code 会自己删除超过 ${n(cl.days)} 天未修改的会话，hibernut 会在那之前归档。`, `Claude Code itself deletes sessions not modified for ${enPl(cl.days, "day")}. hibernut archives them before that.`)
          : lost && lost.cloneNode(true),
        AGE_RULE())),
    h("div", { class: "onboard-part" },
      h("h3", {}, L("备份位置（可选）", "Backup location (optional)")),
      dests.length ? places : h("p", { class: "onboard-note" },
        L("可以先跳过。归档的会话会加密保存在这台电脑上，但如果电脑损坏或丢失，它们也就没有了。", "You can skip this. Archived sessions are then kept encrypted on this computer only. If it breaks or is lost, so are they.")),
      S.addDest
        ? destForm()
        : h("div", { class: "onboard-acts" },
            (dests.length ? [] : S.volumes || []).map((v) => h("button", {
              type: "button",
              class: "btn ghost",
              "data-f": "volume:" + v.path,
              "data-tip": v.path,
              disabled: busy,
              onclick: () => addFolder(v.path.replace(/\/+$/, "") + "/hibernut", v.name),
            }, IC.drive(), L(`使用「${v.name}」`, `Use “${v.name}”`))),
            h("button", { type: "button", class: "btn ghost", id: "onboarding-pick", disabled: busy, onclick: pickLocation }, L("选择文件夹…", "Choose folder…")),
            h("button", { type: "button", class: "btn quiet", id: "onboarding-other", disabled: busy, onclick: () => { S.addDest = "webdav"; paint(); } }, L("WebDAV / 对象存储…", "WebDAV / object storage…")),
            w.adding ? h("span", { class: "spin", role: "status", "aria-label": L("正在添加…", "Adding…") }) : null)),
    h("div", { class: "onboard-foot" },
      h("button", { type: "button", class: S.addDest ? "btn ghost lg" : "btn lg", id: "onboarding-done", disabled: !w.choice || busy, onclick: finishOnboarding }, L("开始使用", "Get started")),
      h("span", { class: w.error ? "onboard-note bad" : "onboard-note", role: w.error ? "alert" : null },
        w.error || (!w.choice ? L("请先选择旧会话的处理方式。", "First choose what happens to old sessions.")
          : keyNext ? L("下一步保存恢复密钥，保存之前不会归档。", "Next you save your recovery key. Nothing is archived before that.")
            : L("以后可以在设置里更改。", "You can change this later in Settings.")))));
}

/** What "old" means. The same sentence wherever an age decides. */
const AGE_RULE = () => L("天数从会话文件最后一次修改算起，只是查看不会重新计时。", "Age counts from when the session file was last modified. Viewing a session doesn’t reset it.");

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
    held: o.archivable_held ?? 0,
    onHand: o.here ?? 0,
  };
}

/** Old sessions there are, but none to archive now. */
const heldWhy = () => L("暂时不会归档：刚刚恢复过、还在工具里打开着，或有较新的分叉会话还要用到。", "Left alone for now: just restored, still open in its tool, or needed by a newer fork.");

/** Sync every backup location, and say what came of it. */
const syncNow = (then) => {
  const failed = L("同步失败：", "Couldn’t sync: ");
  return runJob("/api/sync", {}, (j) => {
    const bad = j.error || syncErrors(j.result);
    if (bad) { toast(failed + bad, "err", "sync"); return; }
    if (then) then();
    synced(j.result);
    const left = unusable(j.result);
    if (left) toast(left, "err", "versions");
    else toast(L("已同步", "Synced"), "ok", "sync");
  }, { failed, about: "sync" });
};

/** To the form for a backup location, which is further down in Settings. */
async function openDestForm() {
  try { S.settings ||= await api("/api/settings"); } catch (e) { return toast(e.message, "err", "load"); }
  go("settings", { addDest: "folder" });
  const field = $("dest-path");
  field.focus({ preventScroll: true });
  field.scrollIntoView({ block: "center" });
}

/** Whether new copies are made without being asked. A green dot says no less. */
const backsUp = (o) => Boolean(o.auto_backup && o.scheduler && o.scheduler.running && !o.paused);

/** Where copies are and how recent, with the button to make them so. A location that failed has a notice of its own. */
function backupLine(o) {
  const all = o.destinations || [];
  const good = all.filter((d) => !d.error);
  const never = good.filter((d) => !d.last_sync);
  const names = (list) => list.map((d) => L(`「${d.name}」`, `“${d.name}”`)).join(L("、", ", "));
  const live = good.length && !never.length && backsUp(o);
  const since = ago(Math.min(...good.map((d) => d.last_sync)));
  return h("div", { class: "butler-where" },
    h("span", { class: live ? "dot" : "dot gray" }),
    h("span", {}, !all.length
      ? L("没有备份位置，会话只保存在这台电脑上", "No backup location. Your sessions are only on this computer")
      : !good.length
        ? (o.last_backup ? L(`上次在本机备份：${ago(o.last_backup)}`, `Last backed up on this computer ${ago(o.last_backup)}`) : L("还没有备份", "Not backed up yet"))
        : never.length
          ? L(`还没有同步到${names(never)}`, `Not synced to ${names(never)} yet`)
          : L(`${since}同步到${names(good)}`, `Last synced to ${names(good)} ${since}`)),
    all.length
      ? h("button", { type: "button", class: "btn quiet sm", id: "backup-now", ...jobWaits(), onclick: () => runJob("/api/backup", {}, (j) => backupDone(j), backupFailed()) }, L("立即备份", "Back up now"))
      : h("button", { type: "button", class: "btn quiet sm", id: "add-location", onclick: openDestForm }, L("添加…", "Add…")));
}

const syncProblems = (o) => (o.destinations || []).filter((d) => d.error).map((d) => h("div", { class: "notice" }, IC.warn(),
  h("span", {},
    L(`同步到「${d.name}」失败。`, `Couldn’t sync to “${d.name}”. `),
    d.last_sync ? L(`上次成功同步：${ago(d.last_sync)}。`, `Last synced ${ago(d.last_sync)}.`) : L("还没有同步成功过。", "Never synced."),
    h("span", { class: "why-detail selectable" }, d.error)),
  h("button", { type: "button", class: "btn ghost sm sync-retry", "data-f": "sync:" + d.name, ...jobWaits(), onclick: () => syncNow() }, L("重试", "Try again"))));

function butlerReportCard(o) {
  const m = overviewMetrics(o);
  const sc = o.scheduler || {};
  const scanning = o.scanning && o.scanning.running;
  const size = bytes(o.local_bytes || 0);

  const headline = m.putAway > 0
    ? L(`已归档 ${n(m.putAway)} 个会话`, `${sessionsN(m.putAway)} archived`) + (m.freed > 0 ? L(`，释放 ${bytes(m.freed)}`, `, ${bytes(m.freed)} freed`) : "")
    : m.onHand > 0
      ? L("还没有归档会话", "Nothing archived yet")
      : scanning ? L("正在查找会话…", "Looking for sessions…") : L("这台电脑上还没有会话", "No sessions on this computer yet");
  const subline = m.onHand > 0
    ? L(`本机还有 ${n(m.onHand)} 个活跃会话，占用 ${size}`, `${enPl(m.onHand, "active session")} on this computer, ${size}`)
    : m.putAway > 0
      ? L("本机没有活跃会话", "No active sessions on this computer")
      : L("用过 Claude Code、Codex 或 Antigravity 之后会自动出现", "They show up once you use Claude Code, Codex, or Antigravity");

  const stopped = o.paused || !sc.running || m.needsKey;
  const policy = h("button", { type: "button", class: "policy-pill", id: "policy", onclick: () => go("settings") },
    h("span", { class: m.autoOn && !stopped ? "dot" : m.autoOn ? "dot orange" : "dot gray" }),
    !m.autoOn
      ? L("自动归档：已关闭", "Auto-archive: off")
      : o.paused
        ? L("自动归档：已暂停", "Auto-archive: paused")
        : m.needsKey
          ? L("自动归档：等待保存恢复密钥", "Auto-archive: waiting for recovery key")
          : stopped
            ? L("自动归档：未运行", "Auto-archive: not running")
            : L(`自动归档：超过 ${m.autoDays} 天`, `Auto-archive: after ${m.autoDays} days`),
    chev());

  const ready = m.ready > 0 || m.held > 0
    ? h("div", { class: "butler-ready" },
        h("span", { class: "butler-ready-info" },
          L(`${n(m.ready || m.held)} 个会话超过 ${m.oldDays} 天未修改`, `${sessionsN(m.ready || m.held)} not modified for ${m.oldDays}+ days`),
          m.ready > 0
            ? m.readyFreed > 0 ? h("span", { class: "sub" }, L(`归档约可释放 ${bytes(m.readyFreed)}`, `Archiving frees about ${bytes(m.readyFreed)}`)) : null
            : h("span", { class: "sub" }, heldWhy())),
        h("button", { type: "button", class: m.ready > 0 && !canRetry(S.arc.done) ? "btn" : "btn ghost", id: "put-away-now", "data-ready": String(m.ready > 0), ...jobWaits(), onclick: () => putAwayOldNow() },
          L("挑选并归档…", "Review and archive…")))
    : m.onHand > 0
      ? h("p", { class: "butler-note" }, L(`没有超过 ${m.oldDays} 天未修改的会话。`, `No sessions have gone ${m.oldDays}+ days without changes.`))
      : null;

  return h("section", { class: "card butler-card", id: "butler-report" },
    h("div", { class: "butler-top" },
      h("div", { class: "grow" },
        h("h2", { class: "butler-headline" }, headline),
        h("div", { class: "butler-sub" }, subline),
        backupLine(o)),
      policy),
    syncProblems(o),
    schedulerNotices(o),
    cleanupGap(o.claude_cleanup),
    unreadNotices(o.unread),
    ready);
}

/** What went wrong in the last check, without what a location says for itself or what a sync since then has put right. */
function checkProblem(o) {
  const sc = o.scheduler || {};
  const settled = (o.destinations || []).filter((d) => d.error || d.last_sync > (sc.last_error_at || 0));
  return (sc.last_problems || []).filter((x) => !settled.some((d) => x.startsWith(d.name + ": "))).join(L("；", "; "));
}

/** What keeps automatic work from happening, with the way out. */
function schedulerNotices(o) {
  const sc = o.scheduler || {};
  const m = overviewMetrics(o);
  const cleanup = o.claude_cleanup;
  // That notice says it too.
  const said = cleanup && cleanup.gap && cleanup.held_by;
  const wanted = m.autoOn || (hasDest() && !o.onboarding_needed);
  if (wanted && o.paused) {
    return said ? null : h("div", { class: "notice" }, IC.warn(),
      h("span", {}, L("hibernut 已暂停，不会自动备份或归档。", "hibernut is paused, so nothing is backed up or archived automatically.")),
      h("button", { type: "button", class: "btn ghost sm", id: "resume", onclick: () => setKey("paused", "off") }, L("继续运行", "Resume")));
  }
  // Backups don't wait for the key, so what stops those is said as well.
  const out = [];
  if (m.autoOn && m.needsKey && !said) {
    out.push(h("div", { class: "notice" }, IC.warn(),
      h("span", {}, L("自动归档要等你保存恢复密钥后才会开始。", "Auto-archive starts once you have saved your recovery key.")),
      h("button", { type: "button", class: "btn ghost sm", id: "save-key-now", onclick: () => recoveryKeyDialog() }, L("保存恢复密钥…", "Save recovery key…"))));
  }
  const problem = checkProblem(o);
  if (wanted && !sc.running) {
    out.push(h("div", { class: "notice" }, IC.warn(), h("span", {}, schedulerStart())));
  } else if (problem) {
    out.push(h("div", { class: "notice" }, IC.warn(),
      h("span", { class: "selectable" }, L(`上次后台检查（${ago(sc.last_error_at)}）有问题：`, `The last background check (${ago(sc.last_error_at)}) had a problem: `), problem),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => go("settings") }, L("去设置", "Settings"))));
  }
  return out;
}

const schedulerStart = () => [
  L("hibernut 没有在后台运行，不会自动备份或归档。请打开桌面应用，或在终端运行 ", "hibernut isn’t running in the background, so nothing is backed up or archived automatically. Open the desktop app, or run "),
  h("code", { class: "cmd" }, "hibernut service install"),
  L("。", " in a terminal."),
];

// ------------------------------------------------------------- archiving
/** With the year: these are old. */
function fullTime(ms) {
  return ms ? when(ms, true) : "—";
}
/** A time to come: with the day, unless it is today. */
function clock(ms) {
  const time = when(ms, false).slice(6);
  const days = -daysPast(ms);
  return days === 0 ? time : days === 1 ? L(`明天 ${time}`, `tomorrow ${time}`) : when(ms);
}
const untitled = () => L("(无标题)", "(untitled)");
const shortId = (id) => String(id || "").slice(0, 8);
/** A session in a message. Two without a title are told apart by their ID. */
const nameOf = (x) => short((x.meta && x.meta.title) || x.title) || `${untitled()} ${shortId(x.session_id || x.id)}`.trim();

const ARCHIVE_NOTE = "hibernut.archive";
/** What was asked for, so that a reload can still offer to retry it. */
function keepArchive(v) {
  try { sessionStorage.setItem(ARCHIVE_NOTE, JSON.stringify(v)); } catch {}
}
function keptArchive() {
  try { return JSON.parse(sessionStorage.getItem(ARCHIVE_NOTE)); } catch { return null; }
}

/** Where archived sessions will be, from an archive preview. It is what the decision rests on, so it is all this says. */
function archivePlace(p, one) {
  const names = destNames();
  const many = names.length > 1;
  const at = quoted(names, "and");
  if (p.effective_mode === "move") {
    return many
      ? L(`归档后加密保存在${at}，每处一份，本机不再保留副本。恢复时需要连接其中一个。`, `Archiving moves ${one ? "it" : "them"} to ${at}, encrypted, one copy in each. No copy stays on this computer, and restoring needs one of these locations.`)
      : L(`归档后加密保存在${at}，本机不再保留副本。恢复时需要连接它。`, `Archiving moves ${one ? "it" : "them"} to ${at}, encrypted. No copy stays on this computer, and restoring needs that location.`);
  }
  return hasDest()
    ? L(`加密保存在本机，并同步到${at}。`, `Encrypted on this computer and synced to ${at}.`)
    : L("加密保存在本机。没有设置备份位置，如果这台电脑损坏或丢失，归档的会话也会一起丢失。", `Encrypted on this computer only. No backup location is set up: if this computer breaks or is lost, ${one ? "the session is lost with it" : "the sessions are lost with it"}.`);
}

/** The same for sessions archived on this computer, to be moved from it. */
function movePlace() {
  const names = destNames();
  const at = quoted(names, "and");
  return names.length > 1
    ? L(`移动后加密保存在${at}，每处一份，本机不再保留副本。恢复时需要连接其中一个。`, `This moves them to ${at}, encrypted, one copy in each. No copy stays on this computer, and restoring needs one of these locations.`)
    : L(`移动后加密保存在${at}，本机不再保留副本。恢复时需要连接它。`, `This moves them to ${at}, encrypted. No copy stays on this computer, and restoring needs that location.`);
}

/** Why it may not work, or not do all it says, seen before it starts. */
function archiveWarnings(p) {
  const out = [];
  const largest = Math.max(0, ...p.items.map((i) => i.size || 0));
  const off = p.not_connected || [];
  const behind = failing();
  if (off.length) {
    const names = quoted(off, "and");
    out.push(L(`连不上${names}。请先接好硬盘或检查网络，否则这次会失败，什么都不会移除。`, `Can’t reach ${names}. Connect the drive or check the network first, or this fails and nothing is removed.`));
  } else if (p.effective_mode !== "move" && behind.length) {
    const names = quoted(behind, "and");
    out.push(L(`上次同步${names}失败。现在也能归档，但同步成功之前，那里可能没有副本。`, `The last sync with ${names} failed. You can archive now, but until a sync works there may be no copy there.`));
  }
  if (p.free_bytes != null && p.free_bytes < largest + 68e6) {
    out.push(L(`这台电脑只剩 ${bytes(p.free_bytes)} 可用。归档要先写好副本才会移除原文件，空间可能不够，请先清理一些。`,
      `This computer has only ${bytes(p.free_bytes)} free. Archiving writes a copy before it removes an original, so clear some space first.`));
  }
  return out.map((t) => h("div", { class: "notice" }, IC.warn(), h("span", {}, t)));
}

/**
 * Codes of ArchiveItem in words: what happened, what about the session, what to
 * do. With a count it heads all those with that code; without one it is about a
 * single session, and what stands above it says that this wasn't archived.
 * moving: from the compressed copies here.
 */
function archiveReason(code, count, items, r, moving) {
  const say = (zh, en) => (count ? L(`${n(count)} 个会话：${zh}`, `${sessionsN(count)}: ${en}`) : L(zh, en));
  const many = count > 1;
  const it = many ? "them" : "it";
  const so = !count ? "" : moving ? L("，未移动", ", so not moved") : L("，未归档", ", so not archived");
  const subject = count ? "" : "会话";
  // Only said where it is known: one that changed may have been removed by its tool.
  const kept = moving
    ? L("本机的加密副本没有移除。", many ? "The encrypted copies on this computer were not removed." : "The encrypted copy on this computer was not removed.")
    : L("原文件仍在原处。", many ? "The original files are still in place." : "The original file is still in place.");
  const fails = (c) => (r.sync || []).filter((s) => s.code === c).map((s) => s.destination);
  const full = quoted(fails("disk_full"), "and");
  const left = S.ov && S.ov.free_bytes ? bytes(S.ov.free_bytes) : "";
  switch (code) {
    case "disk_full": return full
      ? say(`备份位置${full}空间不足${so}。${kept}请在那里清出空间，再重试。`, `No space left in ${full}${so}. ${kept} Free up space there, then try again.`)
      : say(`这台电脑的磁盘空间不足${left && `（只剩 ${left}）`}${so}。${kept}归档要先写好副本，请清理一些空间，再重试。`,
          `Not enough space on this computer${left && ` (${left} left)`}${so}. ${kept} Archiving writes a copy first, so free up some space, then try again.`);
    case "destination_unreachable": {
      const off = fails("destination_unreachable");
      const where = quoted(off.length ? off : destNames(), "and");
      return say(`连不上${where}${so}。${kept}请接好硬盘或检查网络，再重试。`, `Can’t reach ${where}${so}. ${kept} Connect the drive or check the network, then try again.`);
    }
    case "verify_failed": return say(`备份校验未通过${so}。${kept}请重试；仍然失败的话，${verifyWhere()}。`, `The backup didn’t pass its check${so}. ${kept} Try again, and if it still fails, ${verifyWhere()}.`);
    case "changed_meanwhile": return say(`${subject}在这期间有变化${so}。可以重试。`, `Changed in the meantime${so}. You can try again.`);
    case "in_use": return say(`${subject}正在使用${so}。请在工具里关闭它，最后一次修改满半小时后再归档。`, `In use${so}. Close ${it} in ${many ? "their" : "its"} tool and archive ${it} half an hour after ${many ? "their" : "its"} last change.`);
    case "grace": {
      const until = Math.max(0, ...items.map((i) => i.protected_until || 0));
      return until
        ? say(`刚恢复过${so}。${clock(until)} 之前，自动归档和批量归档都会跳过它。`, `Just restored${so}. Automatic and bulk archiving skip ${it} until ${clock(until)}.`)
        : say(`刚恢复过${so}。请稍后再试。`, `Just restored${so}. Try again later.`);
    }
    case "needed_by_fork": return say(`有较新的分叉会话还要用到它${so}。请先归档那个分叉会话。`, `A newer fork still needs ${it}${so}. Archive the fork first.`);
    case "not_old": return say(`挑选之后又有修改${so}。`, `Changed since you picked ${it}${so}.`);
    case "already_archived": return say("之前已经归档。", "Already archived.");
    case "not_here": return say(`不在这台电脑上${so}。`, `Not on this computer${so}.`);
    case "not_found": return say(count ? "已经找不到，未归档。" : "找不到这个会话。", `Can’t be found any more${so}.`);
    // Stopped halfway before: its files may be under another name, or on a drive
    // that is away, so nothing is said of them. The reason says what to do.
    case "unfinished": return say(items[0].reason, items[0].reason);
    // Anything at all: maybe the file can't be found, but it wasn't hibernut that removed it.
    default: {
      const safe = moving ? kept : L("hibernut 没有移除原文件。", many ? "hibernut didn’t remove the original files." : "hibernut didn’t remove the original file.");
      return say((count ? (moving ? "未移动。" : "未归档。") : "") + safe, (count ? (moving ? "Not moved. " : "Not archived. ") : "") + safe);
    }
  }
}

/** alone: there is only one, so it isn't counted. named: what stands above says which. */
function archiveGroups(items, r, { alone, named, moving }) {
  const by = new Map();
  for (const i of items) {
    // The reasons of these differ, so each kind is told apart.
    const id = ["other", "unfinished"].includes(i.code) ? i.code + "\n" + i.reason : i.code;
    if (!by.has(id)) by.set(id, []);
    by.get(id).push(i);
  }
  return [...by.values()].map((list) => {
    const code = list[0].code;
    const names = h("ul", {}, list.map((i) => h("li", {}, h("span", {}, i.title || untitled()), " ", h("span", { class: "mono" }, shortId(i.id)))));
    return h("div", { class: "why" },
      h("p", {}, archiveReason(code, alone ? 0 : list.length, list, r, moving), code === "other" && list[0].reason ? h("span", { class: "why-detail" }, list[0].reason) : null),
      named ? null : list.length > 5 ? h("details", {}, h("summary", {}, L("显示是哪些", "Show which")), names) : names);
  });
}

/**
 * What came of archiving: {tone, title, body}. For the card, and for the dialog
 * about a single one, of which `single` is the name. The title stands alone in a
 * message on other pages, so it says first what failed.
 */
function archiveOutcome(j, req, single) {
  // Out of the compressed copies here, not out of a tool's folder.
  const moved = req && req.mode === "move";
  const r = j.result || {};
  const failed = r.failed || [];
  const skipped = [...(r.skipped_in_use || []), ...(r.skipped_grace || []), ...(r.skipped || [])];
  const count = (r.archived || []).length;
  const alone = Boolean(single) || count + failed.length + skipped.length === 1;
  const tone = j.error || (failed.length && !count) ? "err" : failed.length || r.sync_error ? "warn" : count ? "ok" : "info";
  const did = moved ? L("已移动", "Moved") : L("已归档", "Archived");
  const freed = count && r.freed > 0 ? bytes(r.freed) : "";
  const goesWell = !j.error && !failed.length && !r.sync_error;
  const headline = () => {
    if (j.error) {
      return j.unstarted
        ? (moved ? L("移动没有开始", "Moving didn’t start") : L("归档没有开始", "Archiving didn’t start"))
        : single ? L(`归档「${single}」未完成`, `Archiving “${single}” didn’t finish`)
          : moved ? L("移动未完成", "Moving didn’t finish") : L("归档未完成", "Archiving didn’t finish");
    }
    if (failed.length) {
      const [zh, en] = moved ? ["移动", "move"] : ["归档", "archive"];
      return count ? L(`${n(failed.length)} 个会话${zh}失败，${did} ${n(count)} 个`, `Couldn’t ${en} ${n(failed.length)} of ${sessionsN(failed.length + count)}`)
        : single ? L(`${zh}「${single}」失败`, `Couldn’t ${en} “${single}”`)
          : failed.length === 1 ? L(`1 个会话${zh}失败`, `Couldn’t ${en} ${alone ? "the" : "1"} session`)
            : L(`${n(failed.length)} 个会话${zh}失败`, `Couldn’t ${en} any of the ${n(failed.length)} sessions`);
    }
    const what = count
      ? did + (single ? L(`「${single}」`, ` “${single}”`) : L(` ${n(count)} 个会话`, ` ${sessionsN(count)}`))
      : single ? L(`「${single}」没有归档`, `“${single}” wasn’t archived`)
        : skipped.length
          ? (moved ? L("没有移动任何会话", "Nothing was moved") : L("没有归档任何会话", "Nothing was archived"))
          : L("没有需要归档的旧会话", "No old sessions to archive");
    return what + (r.sync_error ? (count ? L("，但同步失败", ", but couldn’t sync") : L("，同步也失败了", ", and the sync failed")) : freed && L(`，释放 ${freed}`, `, ${freed} freed`));
  };
  const unsynced = quoted((r.sync || []).filter((s) => s.error).map((s) => s.destination), "and") || L("备份位置", "the backup location");
  const tally = [
    ...(alone || !(failed.length || skipped.length) ? [] : [
      `${did} ${n(count)}`, L(`跳过 ${n(skipped.length)}`, `Skipped ${n(skipped.length)}`), L(`失败 ${n(failed.length)}`, `Failed ${n(failed.length)}`)]),
    freed && !goesWell ? L(`释放 ${freed}`, `Freed ${freed}`) : "",
  ].filter(Boolean).join(" · ");
  const groups = { alone, named: Boolean(single), moving: moved };
  const body = [
    tally ? h("p", { class: "tally" }, tally) : null,
    j.error ? h("p", { class: "selectable" }, j.error) : null,
    // Stopped as a whole, so which were done isn't known here. That is when people fear for their files the most.
    j.error && !j.result && !j.unstarted ? h("p", {}, moved
      ? L("在备份位置确认有完整副本之前，本机的加密副本不会移除。", "An encrypted copy here is only removed once the backup location is known to have a complete one.")
      : L("副本通过校验之前，不会移除任何原文件。", "No original is removed before its copy has passed the check.")) : null,
    archiveGroups(failed, r, groups),
    archiveGroups(skipped, r, groups),
    // Moving out needs the sync; then the failures above say it already.
    r.sync_error && (count || !failed.length || r.mode !== "move")
      ? h("div", { class: "why" }, h("p", {},
          count
            ? r.mode === "move"
              ? L(`归档已完成，但之后同步到${unsynced}失败。下次同步会再试。`, `Archiving worked, but a later sync with ${unsynced} failed. The next sync tries again.`)
              : L(`归档已完成，副本保存在本机，但同步到${unsynced}失败。下次同步会再试。`, `Archived, with a copy on this computer, but couldn’t sync to ${unsynced}. The next sync tries again.`)
            : failed.length
              ? L(`同步到${unsynced}也失败了。下次同步会再试。`, `Couldn’t sync to ${unsynced} either. The next sync tries again.`)
              : L(`同步到${unsynced}失败。下次同步会再试。`, `Couldn’t sync to ${unsynced}. The next sync tries again.`),
          h("span", { class: "why-detail" }, r.sync_error)))
      : null,
  ].flat().filter(Boolean);
  return { tone, title: headline(), body, failed, skipped, count, sync: r.sync_error };
}

/** What to send to try again what failed, or null. */
function canRetry(done) {
  if (!done) return null;
  const { j, req } = done;
  const failed = (j.result && j.result.failed) || [];
  return j.error ? req : failed.length ? { ...(req || { batch: true }), keys: failed.map((f) => f.key) } : null;
}

function retryButton(done, before) {
  const { single } = done;
  const again = canRetry(done);
  if (!again) return null;
  return h("button", {
    type: "button",
    class: "btn",
    id: "archive-retry",
    ...jobWaits(),
    onclick: () => { if (before) before(); startArchive(again, single); },
  }, L("重试", "Try again"));
}

/** single: the name of the session, if it is about one and not about a selection. */
async function startArchive(req, single) {
  // Not if something else runs: this was confirmed, so the server's refusal has to be heard.
  if (S.arc.starting || runJob.sending) return;
  const about = single ? "archive:" + req.keys[0] : "archive";
  const was = working() ? S.doing : null;
  unsay(about);
  S.doing = single ? { key: req.keys[0], what: "archive" } : was;
  S.arc.starting = true;
  if (!single) S.arc.done = null;
  S.arc.step = "";
  paintArchiveRun(true);
  try {
    await api("/api/archive", { body: req });
  } catch (e) {
    S.arc.starting = false;
    S.doing = was;
    if (e.code === KEY_UNSAVED) recoveryKeyDialog(() => startArchive(req, single));
    else if (single) toast(L(`归档「${single}」失败：`, `Couldn’t archive “${single}”: `) + e.message, "err", about);
    // The card keeps what was ticked, to try it again. Without an answer, it isn't known whether it started.
    else archiveDone({ error: e.message, unstarted: Boolean(e.status) }, req);
    paintArchiveRun(true);
    if (e.status === 409) pollJob();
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
  if (!j.unstarted) keepArchive({ req, single, over: true, seen: Boolean(single) });
  const res = j.result || {};
  for (const key of res.archived || []) markRows(key, { state: res.mode === "move" ? "moved" : "archived", is_put_away: true });
  if (S.woken && (res.archived || []).includes(S.woken.key)) S.woken = null;
  const out = archiveOutcome(j, req, single);
  if ((res.sync || []).length && !out.sync) synced(res.sync);
  if (single) {
    if (out.count && !out.sync) { toast(out.title, "ok", "archive:" + req.keys[0]); return; }
    archiveProblem({ j, req, single }, out);
    return;
  }
  S.arc.done = { j, req, single };
  if (S.page === "home" || S.page === "settings") {
    announce(out.title);
    if (lastFocus) lastFocus = { id: "archive-result" }; // where to go on from, unless the focus is elsewhere by now
  }
  else toast(out.title + (out.tone === "err" || out.tone === "warn" ? L("。详情见概览。", ". Details are in Overview.") : ""), out.tone === "ok" ? "ok" : out.tone === "info" ? "info" : "err", "archive");
}

const toneIcon = (tone) => h("span", { class: "tone " + tone }, IC[tone]());

/** One session that wasn't archived, or not synced. */
function archiveProblem(done, out) {
  let ctl;
  const retry = retryButton(done, () => ctl.close(true));
  const okB = h("button", { type: "button", class: retry ? "btn ghost" : "btn", onclick: () => ctl.close(false) }, L("关闭", "Close"));
  ctl = openModal(h("div", { class: "dialog", role: "alertdialog", "aria-modal": "true", "aria-labelledby": "dlg-title" },
    h("h2", { id: "dlg-title", class: "with-ic" }, toneIcon(out.tone), out.title),
    h("div", { class: "outcome" }, out.body),
    h("div", { class: "actions" }, okB, retry)));
  // The page can't start anything until the job is over; this button can wait for that.
  if (retry) for (const a of ["aria-disabled", "data-tip"]) retry.removeAttribute(a);
  (retry || okB).focus({ preventScroll: true });
}

/** Host for the running archive job and what came of it, on Overview and in Settings. */
function archiveRunHost() {
  return h("div", { id: "archive-run" }, archiveRunCard());
}
function paintArchiveRun(find) {
  const host = $("archive-run");
  const card = archiveRunCard();
  const at = $("archive-progress");
  if (host && at && card && card.id === at.id) update(host, [card]);
  else if (host) host.replaceChildren(...[card].filter(Boolean));
  // Trying again comes first, and a page has one blue button.
  const review = $("put-away-now");
  if (review) review.classList.toggle("ghost", review.dataset.ready !== "true" || Boolean(canRetry(S.arc.done)));
  for (const b of document.querySelectorAll("#put-away-now, #archive-now, #move-out-now, #backup-now, .sync-retry")) {
    for (const a of ["aria-disabled", "data-tip"]) b.removeAttribute(a);
    for (const [k, v] of Object.entries(jobWaits())) b.setAttribute(k, v);
  }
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
    return h("section", { class: "card run-card", id: "archive-progress", "aria-label": L("正在归档", "Archiving") },
      h("div", { class: "run-head" }, spin(), h("span", { class: "t" }, L("正在归档…", "Archiving…"))),
      shown.length ? h("ol", { class: "steps" }, shown.map((s, i) => h("li", { class: i < now ? "done" : i === now ? "now" : "", "aria-current": i === now ? "step" : null },
        names[s] || s, i === now && exact ? ` ${n(j.done)} / ${n(j.total)}` : ""))) : null,
      h("div", { class: "bar", "data-bar": "archive", role: "progressbar", "aria-label": L("归档进度", "Archiving progress"), "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(pct) }, h("span", { style: `width:${Math.max(3, pct)}%` })));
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
          out.sync ? h("button", { type: "button", class: "btn ghost", "data-f": "archive-sync", ...jobWaits(), onclick: () => syncNow(() => { done.j.result.sync_error = null; }) }, L("立即同步", "Sync now")) : null)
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
      h("h2", { id: "sheet-title" }, move ? L("移动到备份位置", "Move to the backup location") : L("归档旧会话", "Archive old sessions")),
      h("button", { type: "button", class: "icon-btn", id: "sheet-close", "aria-label": L("关闭", "Close"), onclick: () => ctl.close(false) }, IC.close())),
    body, foot);
  ctl = openModal(panel);
  ctl.modal.classList.add("side-sheet");
  panel.querySelector("#sheet-close").focus({ preventScroll: true });
  const load = async () => {
    foot.replaceChildren();
    body.replaceChildren(waiting(L("正在查看有哪些会话…", "Looking through your sessions…")));
    try {
      fillReview(body, foot, await api("/api/archive/preview", { body: move ? { hibernated: true, mode: "move" } : {} }), move, ctl);
    } catch (e) {
      body.replaceChildren(h("div", { class: "empty" },
        h("span", { class: "ic bad" }, IC.warn()),
        h("span", { class: "h selectable" }, L("读取会话失败：", "Couldn’t list the sessions: ") + e.message),
        h("button", { type: "button", class: "btn ghost sm", onclick: load }, L("重试", "Try again"))));
    }
  };
  load();
}

function fillReview(body, foot, p, move, ctl) {
  const picked = new Set(p.items.map((i) => i.key));
  const held = [...(p.skipped_in_use || []), ...(p.skipped_grace || []), ...(p.skipped || [])];
  // Freed space is known for all together; a part gets its share. More than
  // the sessions themselves: copies kept here of restored ones go too.
  const rate = p.raw > 0 ? Math.min(1, p.freed / p.raw) : 0;
  const extra = Math.max(0, p.freed - p.raw);
  const boxes = [];
  const all = h("input", { type: "checkbox", id: "review-all", onchange: () => { for (const b of boxes) { b.checked = all.checked; b.closest(".pick-row").classList.toggle("off", !b.checked); } count(); } });
  const total = h("span", { class: "sheet-total", role: "status" });
  const go = h("button", {
    type: "button",
    class: "btn",
    id: "review-go",
    onclick: () => {
      const keys = p.items.map((i) => i.key).filter((k) => picked.has(k));
      if (!keys.length) return;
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
    const frees = Math.round(sum * rate) + extra;
    total.textContent = k
      ? L(`已选 ${n(k)} / ${n(p.items.length)} 个`, `${n(k)} of ${n(p.items.length)} selected`)
        // The same figure twice says nothing.
        + (bytes(sum) === bytes(frees) ? "" : L(`，共 ${bytes(sum)}`, `, ${bytes(sum)}`)) + (frees > 0 ? L(`，约可释放 ${bytes(frees)}`, `, frees about ${bytes(frees)}`) : "")
        + (extra > 0 ? L("（包括本机不再需要的旧副本）", " (including old copies no longer needed here)") : "")
      : L("没有选中会话", "Nothing selected");
    go.disabled = !k;
    go.textContent = !k ? (move ? L("移动", "Move") : L("归档", "Archive")) : move ? L(`移动 ${n(k)} 个会话`, `Move ${sessionsN(k)}`) : L(`归档 ${n(k)} 个会话`, `Archive ${sessionsN(k)}`);
  };
  // The first question and the last answer tell a session better than its name.
  const peek = async (it, host) => {
    host.replaceChildren(h("span", { class: "muted late" }, spin(), L("加载中…", "Loading…")));
    try {
      const { meta: m } = await api("/api/session/" + encodeURIComponent(it.key));
      host.replaceChildren(quoteOf(m) || h("span", { class: "muted" }, L("这个会话里没有可以预览的文字。", "There is no text in this session to preview.")));
      host.dataset.done = "1";
    } catch (e) {
      host.replaceChildren(h("span", { class: "dlg-err" }, L("读取失败：", "Couldn’t read it: ") + e.message));
    }
  };
  const row = (it, i) => {
    const box = h("input", { type: "checkbox", checked: true, value: it.key, onchange: () => { mark(); count(); } });
    const mark = () => line.classList.toggle("off", !box.checked);
    boxes.push(box);
    const title = it.title || untitled();
    const more = h("div", { class: "pick-more", id: `pick-${i}`, hidden: true });
    const view = h("button", { type: "button", class: "btn quiet sm", "aria-expanded": "false", "aria-controls": `pick-${i}`, onclick: () => {
      more.hidden = !more.hidden;
      view.setAttribute("aria-expanded", String(!more.hidden));
      name();
      if (!more.hidden && !more.dataset.done) peek(it, more);
    } });
    const name = () => {
      view.textContent = more.hidden ? L("查看", "View") : L("收起", "Hide");
      view.setAttribute("aria-label", `${view.textContent} ${title}`);
    };
    name();
    const line = h("div", { class: "pick-row" },
      h("div", { class: "pick-line" },
        h("label", {},
          box,
          brandMark(it.agent, true),
          h("span", { class: "grow" },
            h("span", { class: "t", "data-tip": `ID ${it.short_id}` }, title),
            h("span", { class: "sub" },
              h("span", { "data-tip": it.project || null }, it.project_name || L("无项目", "no project")),
              " · ", L(`修改于 ${fullTime(it.mtime)}`, `modified ${fullTime(it.mtime)}`),
              // Nothing else tells these apart.
              it.title ? null : [" · ", h("span", { class: "mono" }, it.short_id)])),
          h("span", { class: "size" }, bytes(it.size))),
        view),
      more);
    return line;
  };
  const until = (i) => (i.code === "grace" ? i.protected_until : 0);
  const heldPart = held.length
    ? h("section", { class: "held" },
        h("h3", {}, L(`这次不动（${n(held.length)}）`, `Left alone this time (${n(held.length)})`)),
        held.some(until) ? h("p", { class: "fine" }, L("刚恢复过的会话，到所示时间之前不会自动归档或批量归档。", "Automatic and bulk archiving skip a session that was just restored until the time shown.")) : null,
        h("ul", {}, held.map((i) => h("li", { class: until(i) ? "until" : null },
          h("span", { class: "t" }, i.title || untitled(), " ", h("span", { class: "mono muted" }, shortId(i.id))),
          h("span", { class: "muted" }, until(i) ? L(`到 ${clock(until(i))}`, `Until ${clock(until(i))}`) : i.reason)))))
    : null;

  if (!p.items.length) {
    body.replaceChildren(...[
      h("div", { class: "empty" },
        h("span", { class: "ic" }, IC.ok()),
        h("span", { class: "h" }, move ? L("没有可以移动的会话", "No sessions to move") : L("没有可以归档的旧会话", "No old sessions to archive")),
        move ? null : h("span", {}, L(`超过 ${p.older_than_days} 天未修改的会话会列在这里。`, `Sessions not modified for ${p.older_than_days}+ days are listed here. `), AGE_RULE())),
      heldPart].filter(Boolean));
    foot.replaceChildren(h("div", { class: "actions" }, h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("关闭", "Close"))));
    return;
  }
  body.replaceChildren(...[
    h("div", { class: "sheet-intro" },
      h("p", { class: "place-line" }, move ? movePlace() : archivePlace(p)),
      h("p", { class: "fine" }, move
        ? L("这些会话现在加密保存在本机。", "They are now stored encrypted on this computer.")
        : L(`超过 ${p.older_than_days} 天未修改的会话。${AGE_RULE()}`, `Sessions not modified for ${p.older_than_days}+ days. ${AGE_RULE()}`)),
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
  // Asked from Overview it is about everything, whatever was filtered before.
  resetFilters();
  const f = S.find;
  f.q = q;
  // The page just opened must not start with the answer to another question, or with an old failure.
  if (f.resFor !== q + filterKey()) f.res = null;
  f.error = "";
  f.slow = false;
  S.heroQ = "";
  if (findSearchInput.el) findSearchInput.el.value = q;
  go("find");
  // It looks like the same field, so go on typing in it.
  findSearchInput().focus({ preventScroll: true });
}

/** On Overview, only while indexing is going on or didn't work. */
function heroSemantic() {
  const v = semanticView();
  if (!v || v.kind === "empty" || v.kind === "no-model" || (v.kind === "done" && !v.unreadable)) return [];
  return [h("div", { class: "card semantic-status" }, semanticBlock(semanticParts(v)))];
}

/** Empties a search field from inside it; Esc does the same. */
const fieldClear = (clear) => h("button", { type: "button", class: "field-clear", "aria-label": L("清除搜索", "Clear search"), "data-tip": L("清除 Esc", "Clear Esc"), onclick: clear }, IC.close());
const clearOnEsc = (inp, clear) => inp.addEventListener("keydown", (e) => {
  // In an empty field Esc leaves it, and while composing it belongs to the input method.
  if (e.key !== "Escape" || !inp.value || e.isComposing || e.keyCode === 229) return;
  e.preventDefault();
  e.stopPropagation();
  clear();
});

/** Kept between repaints, so that a repaint doesn't interrupt typing. */
function heroSearchInput() {
  const clear = () => { const inp = heroSearchInput.el; S.heroQ = inp.value = ""; heroSearchInput.wrap.classList.remove("has-val"); inp.focus({ preventScroll: true }); };
  if (!heroSearchInput.el || heroSearchInput.lang !== S.lang) {
    const inp = h("input", { type: "search", id: "hero-q", autocomplete: "off", spellcheck: "false", enterkeyhint: "search" });
    const wrap = h("div", { class: "search-field" });
    const keep = () => { S.heroQ = inp.value; wrap.classList.toggle("has-val", Boolean(inp.value.trim())); };
    inp.addEventListener("input", keep);
    inp.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" || e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      jumpToFindWithQuery(inp.value);
    });
    clearOnEsc(inp, clear);
    wrap.append(inp, kbdHint(), fieldClear(clear));
    heroSearchInput.el = inp;
    heroSearchInput.lang = S.lang;
    heroSearchInput.wrap = wrap;
  }
  const inp = heroSearchInput.el;
  if (inp.value !== S.heroQ && document.activeElement !== inp) inp.value = S.heroQ;
  inp.placeholder = SEARCH_PLACEHOLDER();
  inp.setAttribute("aria-label", L("搜索会话", "Search sessions"));
  heroSearchInput.wrap.classList.toggle("has-val", Boolean(inp.value.trim()));
  return heroSearchInput.wrap;
}

function heroLedgerCard(o) {
  const mu = o.month_usage || {};
  const counting = mu.ready === false;
  const cost = tile(costAmount(mu), L("API 估算费用", "Est. API cost"), unpricedNote(mu) || L("估算值，不是账单", "An estimate, not a bill"));
  if (costTip(mu)) cost.dataset.tip = costTip(mu);

  return h("section", { class: "card", id: "hero-ledger", "aria-labelledby": "ledger-title" },
    h("div", { class: "usage-head" },
      h("h2", { id: "ledger-title" }, L("近 30 天用量", "Last 30 days")),
      h("span", { class: "dates" }, periodText(mu)),
      mu.calls && !counting ? h("button", { type: "button", class: "btn quiet sm muted", id: "hero-share-card", onclick: () => openShareModal({ range: "30d" }) }, L("生成分享卡…", "Share card…")) : null,
      h("button", { type: "button", class: "btn quiet sm", id: "hero-open-ledger", onclick: () => go("usage") }, L("查看用量", "View usage"), chev())),
    counting
      ? h("p", { class: "usage-none" }, spin(), L("正在统计用量…", "Counting usage…"))
      : mu.calls
        ? h("div", { class: "tiles four" },
            tile(fmtTok(mu.tokens), L("Token", "Tokens"), L(`输入 ${fmtTok(mu.input)} · 输出 ${fmtTok(mu.output)}`, `${fmtTok(mu.input)} in · ${fmtTok(mu.output)} out`)),
            cost,
            tile(n(mu.calls), L("请求", "Requests")),
            tile(hitRate(mu), L("缓存命中率", "Cache hit rate"), L(`缓存读取 ${fmtTok(mu.cache_read)}`, `${fmtTok(mu.cache_read)} cache read`)))
        : h("p", { class: "usage-none" }, L("这段时间没有请求", "No requests in this period")));
}

/** One tool: its numbers stand in columns, so that they can be compared. */
function toolRow(a) {
  const here = n(a.here);
  const away = n(a.archived);
  const size = bytes(a.here_bytes);
  const open = () => {
    resetFilters();
    S.find.agent = a.agent;
    S.find.q = "";
    if (findSearchInput.el) findSearchInput.el.value = "";
    go("find");
  };
  return h("div", {
    class: "row click tool-row",
    role: "button",
    tabindex: "0",
    "data-f": "tool:" + a.agent,
    "aria-label": L(`查看 ${a.name} 的会话：${here} 个活跃，占用 ${size}，${away} 个已归档`, `Show ${a.name} sessions: ${here} active, ${size}, ${away} archived`),
    onclick: open,
    onkeydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); open(); } },
  },
  brandMark(a.agent, false, false),
  h("span", { class: "t" }, a.name),
  h("span", { class: "tool-nums" }, a.here || a.archived
    ? [h("span", {}, h("b", {}, here), L(" 活跃", " active")),
       h("span", {}, h("b", {}, away), L(" 已归档", " archived")),
       h("span", {}, size)]
    // Listed because another computer has some.
    : h("span", { class: "none" }, L("这台电脑上没有会话", "None on this computer"))),
  chev());
}

function home() {
  const o = S.ov;
  if (!o) {
    const sk = () => h("div", { class: "tile" }, h("span", { class: "sk v" }), h("span", { class: "sk l" }), h("span", { class: "sk s" }));
    return [h("section", { class: "card tiles", "aria-busy": "true", "aria-label": L("加载中…", "Loading…") }, sk(), sk(), sk())];
  }
  const out = [requestsBanner(), rebuiltNotice(o)];
  const scanning = o.scanning && o.scanning.running;
  if (o.sessions === 0 && scanning) {
    const t = o.scanning.total;
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      spin(),
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("正在首次扫描本地会话，找到后会陆续显示。", "Scanning local sessions for the first time — results appear as they are found.")),
        h("div", { class: "bar" + (t > 0 ? "" : " indet"), "data-bar": "scan" }, h("span", { style: t > 0 ? `width:${Math.max(3, Math.round((o.scanning.done / t) * 100))}%` : "" }))))));
  }

  if (isOnboardingNeeded(o)) return [requestsBanner(), rebuiltNotice(o), onboardingPage(o)];

  // Its state is next to it, not in it: typing goes on while that changes.
  out.push(h("section", { class: "home-search", id: "hero-search" }, heroSearchInput(), h("div", { id: "hero-semantic" }, heroSemantic())));
  out.push(archiveRunHost());
  out.push(butlerReportCard(o));
  out.push(heroLedgerCard(o));

  if (Array.isArray(o.agents) && o.agents.length) {
    out.push(h("span", { class: "label" }, L("按工具", "By tool")));
    out.push(h("section", { class: "card" }, o.agents.map(toolRow)));
  }

  return out;
}

function requestsBanner() {
  const pending = (S.requests || []).filter((r) => r.status === "pending");
  if (!pending.length) return null;
  return pending.map((r) =>
    h("div", { class: "req" }, IC.warn(),
      h("span", {}, h("strong", {}, L("AI 请求：", "AI request: ")), r.summary),
      h("button", { type: "button", class: "btn sm", ...jobWaits(), onclick: () => decide(r.id, "approve") }, L("允许", "Allow")),
      h("button", { type: "button", class: "btn ghost sm", disabled: Boolean(S.job && S.job.running && S.job.kind === "request"), onclick: () => decide(r.id, "deny") }, L("拒绝", "Deny"))));
}

async function decide(id, action) {
  if (action === "deny") {
    try {
      await api(`/api/requests/${id}/deny`, { body: {} });
      toast(L("已拒绝", "Denied"), "info", "request:" + id);
    } catch (e) { toast(L("拒绝失败：", "Couldn’t deny it: ") + e.message, "err", "request:" + id); }
    refresh();
    return;
  }
  const failed = L("执行失败：", "Couldn’t do it: ");
  const about = "request:" + id;
  runJob(`/api/requests/${id}/approve`, {}, (j) =>
    toast(j.error ? failed + j.error : (j.result && j.result.result) || L("已完成", "Done"), j.error ? "err" : "ok", about), { failed, about });
}

// --------------------------------------------------------------- Unified Find (Recall + Sessions + 1-Step Restore + Isolated Delete)
let rowsCache = { items: [], total: 0, loading: true, error: "", for: "" };

/** Which question an answer belongs to: what was found with other filters must not be shown as the result of these. */
const filterKey = () => JSON.stringify([S.find.agent, S.find.state, S.find.project, S.find.days, S.device]);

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
      enterkeyhint: "search",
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
      if (!inp.value.trim()) { stopSearching(); return; }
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
    clearOnEsc(inp, clearFind);
    findSearchInput.el = inp;
  }
  findSearchInput.el.placeholder = SEARCH_PLACEHOLDER();
  findSearchInput.el.setAttribute("aria-label", L("搜索会话", "Search sessions"));
  return findSearchInput.el;
}

function triggerFindSearch() {
  if (S.find.q.trim()) runRecall();
  else stopSearching();
}

/** Back to the list of sessions. An answer still on its way is dropped. */
function stopSearching() {
  const f = S.find;
  runRecall.seq = (runRecall.seq || 0) + 1;
  f.res = null;
  f.error = "";
  f.loading = false;
  loadRows();
  paintFindResults();
  $("pane").scrollTop = 0;
}

function clearFind() {
  const inp = findSearchInput();
  clearTimeout(inp.t);
  S.find.q = inp.value = "";
  inp.parentElement.classList.remove("has-val");
  stopSearching();
  inp.focus({ preventScroll: true });
}

const daysText = (d) => (d ? L(`最近 ${d} 天`, `Last ${d} days`) : L("全部时间", "Any time"));

/** Which filters are on, as shown on screen. They all count for searching and for the list. */
function filterWords() {
  const f = S.find;
  const dev = S.device && (S.devices.find((d) => d.id === S.device) || { name: S.device });
  return [
    f.agent ? (AG[f.agent] || {}).name || f.agent : null,
    f.state === "on_hand" ? L("活跃", "Active") : f.state === "put_away" ? L("已归档", "Archived") : null,
    f.project ? projLabel(f.project) : null,
    f.days ? daysText(f.days) : null,
    dev ? (dev.me ? L("本机", "This computer") : dev.name) : null,
  ].filter(Boolean);
}
const filterText = () => L(`筛选条件：${filterWords().join("、")}`, `Filters: ${filterWords().join(", ")}`);

function resetFilters() {
  S.find.agent = "";
  S.find.state = "all";
  S.find.project = "";
  S.find.days = "";
  S.device = "";
  S.open = "";
}

/** A filter changed: show it, then the results for it. */
function applyFilters() {
  S.open = "";
  S.limit = 80;
  paint();
  $("pane").scrollTop = 0;
  if (S.find.q.trim()) runRecall();
  else loadRows();
}

/** A project's name that narrows Find to it. */
function projectLink(project, cls, text) {
  const f = S.find;
  if (f.project === project) return h("span", { class: cls, "data-tip": tilde(project) }, text);
  return h("button", {
    type: "button",
    class: `link proj ${cls}`,
    "data-tip": L(`只看这个项目：${tilde(project)}`, `Only this project: ${tilde(project)}`),
    "aria-label": L(`只看项目 ${projLabel(project)}`, `Show only the project ${projLabel(project)}`),
    onclick: stop(() => { hideTip(); f.project = project; applyFilters(); $("find-project").focus({ preventScroll: true }); }),
  }, text);
}

const clearFiltersButton = (cls) => h("button", {
  type: "button",
  class: cls,
  "data-f": "clear-filters",
  onclick: () => { resetFilters(); applyFilters(); findSearchInput().focus({ preventScroll: true }); },
}, L("清除筛选", "Clear filters"));

async function loadProjects() {
  try {
    const r = await api("/api/projects");
    S.projects = r.projects;
    S.projectLabels = projectLabels(r.projects);
  } catch (e) {
    toast(L("读取项目列表失败：", "Couldn’t load the list of projects: ") + e.message, "err", "projects");
    return;
  }
  unsay("projects");
  const sel = $("find-project");
  if (sel && document.activeElement !== sel) sel.replaceWith(projectSelect());
}

/** Short names; where two folders have the same one, with as much of the path in front as tells them apart. */
function projectLabels(list) {
  const out = new Map();
  const same = new Map();
  for (const p of list) {
    const parts = p.project.split(/[\\/]/).filter(Boolean);
    const name = p.name || parts[parts.length - 1] || p.project;
    if (!same.has(name)) same.set(name, []);
    same.get(name).push({ path: p.project, parts });
  }
  for (const [name, group] of same) {
    for (const g of group) {
      let label = name;
      if (group.length > 1) {
        const tail = (x, k) => x.parts.slice(-1 - k, -1).join("/");
        let k = 1;
        while (k < g.parts.length - 1 && group.some((o) => o !== g && tail(o, k) === tail(g, k))) k++;
        const unique = !group.some((o) => o !== g && tail(o, k) === tail(g, k));
        const where = unique && tail(g, k) ? tail(g, k) : tilde(g.path);
        label = L(`${name}（${where}）`, `${name} (${where})`);
      }
      out.set(g.path, label);
    }
  }
  return out;
}
const projLabel = (p) => (S.projectLabels && S.projectLabels.get(p)) || projName(p);

function projectSelect() {
  const f = S.find;
  const list = S.projects.some((p) => p.project === f.project) || !f.project ? S.projects : [{ project: f.project, sessions: 0 }, ...S.projects];
  return h("select", {
    class: "pick project-pick",
    id: "find-project",
    "aria-label": L("按项目筛选", "Filter by project"),
    "data-tip": f.project ? tilde(f.project) : null,
    onchange: (e) => { f.project = e.target.value; applyFilters(); },
  },
  h("option", { value: "" }, L("全部项目", "All projects")),
  list.map((p) => h("option", { value: p.project, selected: f.project === p.project },
    p.sessions ? L(`${projLabel(p.project)} · ${n(p.sessions)} 个会话`, `${projLabel(p.project)} · ${enPl(p.sessions, "session")}`) : projLabel(p.project))));
}

async function loadRows() {
  const f = S.find;
  const p = new URLSearchParams();
  if (f.agent) p.set("agent", f.agent);
  if (S.device) p.set("device", S.device);
  if (f.project) p.set("project", f.project);
  if (f.days) p.set("since_days", f.days);
  if (f.state === "on_hand") p.set("state", "on_hand");
  else if (f.state === "put_away") p.set("state", "put_away");
  p.set("limit", String(S.limit));

  const key = filterKey();
  const seq = (loadRows.seq = (loadRows.seq || 0) + 1);
  try {
    const res = await api("/api/sessions?" + p);
    if (seq !== loadRows.seq) return;
    rowsCache = { items: Array.isArray(res.items) ? res.items : [], total: res.total || 0, loading: false, error: "", for: key };
  } catch (e) {
    if (seq !== loadRows.seq) return;
    rowsCache = { items: [], total: 0, loading: false, error: e.message, for: key };
  }
  if (S.open) loadDetail(S.open);
  if (S.page === "find" && !S.find.q.trim()) paintFindResults();
}

/** A failure to ask leaves the last answer on screen; the footer says when hibernut can't be reached at all. */
async function loadSemantic() {
  try { await fetchSemantic(); } catch { return; }
  paintRun();
  paintSemantic();
}

/** Vectors may take hours, and change nothing but their own numbers: ask only for those, also while a job holds them up. */
function followVectors() {
  const kind = () => (semanticView() || {}).kind || "";
  const text = () => kind().startsWith("text-");
  if (followVectors.timer || !(/^vectors-(running|waiting)$/.test(kind()) || (text() && working()))) return;
  followVectors.timer = setTimeout(async () => {
    // A job for the index is followed by pollJob.
    const mine = working() && String((S.job || {}).kind || "").startsWith("semantic-");
    if (document.visibilityState === "visible" && !mine) await loadSemantic();
    followVectors.timer = null;
    if (text() && !working()) refresh(true);
    else followVectors();
  }, 2500);
}

async function runRecall(more) {
  const f = S.find;
  const q = f.q.trim();
  if (!q) {
    f.res = null;
    f.error = "";
    f.loading = false;
    paintFindResults();
    return;
  }
  if (more) f.limit = 50;
  else if (q !== f.asked) f.limit = 24;
  if (q !== f.asked) f.ctxOpen = {};
  f.asked = q;
  const key = q + filterKey();
  const seq = (runRecall.seq = (runRecall.seq || 0) + 1);
  f.loading = true;
  f.stale = key !== f.resFor;
  // The page changes once: to the answer, or to "Searching…" if that takes a moment.
  f.slow = false;
  let fresh = f.stale;
  const show = () => {
    if (S.page !== "find") return;
    paintFindResults();
    if (fresh) $("pane").scrollTop = 0;
    fresh = false;
  };
  setTimeout(() => { if (seq === runRecall.seq && f.loading) { f.slow = true; f.error = ""; show(); } }, 180);

  const p = new URLSearchParams({
    query: q,
    limit: String(f.limit),
    neighbors: String(f.neighbors),
  });
  if (f.agent) p.set("agent", f.agent);
  if (f.project) p.set("project", f.project);
  if (f.days) p.set("since_days", f.days);
  if (S.device) p.set("device", S.device);
  if (f.state === "on_hand" || f.state === "put_away") p.set("state", f.state);

  try {
    const res = await api("/api/recall?" + p);
    if (seq !== runRecall.seq) return;
    f.res = res;
    f.resFor = key;
    f.error = "";
    // The library moved on since the page last asked.
    if (S.semantic.status && JSON.stringify(res.coverage) !== JSON.stringify(S.semantic.status.coverage)) loadSemantic();
  } catch (e) {
    if (seq !== runRecall.seq) return;
    f.error = e.message;
  }
  f.loading = false;
  show();
  if (S.page === "find") {
    announce(f.error ? L("搜索失败", "The search didn’t work") : !f.res.hits.length ? L("没有找到", "Nothing found") : onlyAlike(f.res.hits) ? noExactText(f.res.query) : foundText(f.res.hits, f.limit));
  }
}

function enableSemantic() {
  return runJob("/api/semantic/enable", {}, (j) => {
    const err = jobError(j);
    if (err) {
      toast(j.stage && j.stage !== "download" ? L("语义模型已下载，但建立索引失败", "The semantic model is downloaded, but indexing didn’t finish") : L("下载语义模型失败", "Couldn’t download the semantic model"), "err", "semantic");
      return;
    }
    indexingDone(j.result && j.result.backfill, L("语义搜索已启用", "Semantic search is on"));
  }, { failed: L("下载语义模型失败：", "Couldn’t download the semantic model: "), about: "semantic" });
}

function startBackfill() {
  const failed = L("建立索引失败：", "Couldn’t finish indexing: ");
  return runJob("/api/semantic/backfill", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(failed + (err.msg || ""), "err", "semantic"); return; }
    indexingDone(j.result, L("索引已是最新", "The index is up to date"));
  }, { failed, about: "semantic" });
}

/** What an indexing job really got done. */
function indexingDone(r, ok) {
  if (r && r.paused) toast(L("hibernut 已暂停，索引没有继续。点「继续」可以取消暂停。", "hibernut is paused, so indexing stopped. Press Resume to go on."), "info", "semantic");
  else {
    const failed = r && r.failed ? r.failed.length : 0;
    const but = failed ? L(`，但有 ${n(failed)} 个会话处理失败`, `, but ${enPl(failed, "session")} couldn’t be processed`) : "";
    const more = r && r.remaining_sessions > 0 ? L("。语义索引会在后台继续建立", ". The semantic index is being built in the background") : "";
    toast((more ? L("会话已读取", "Sessions are read") : ok) + but + more, failed ? "info" : "ok", "semantic");
  }
  if (S.find.q.trim()) runRecall();
}

/** Indexing can be paused by itself or together with everything else. */
async function resumeIndexing() {
  const everything = Boolean(S.ov && S.ov.paused);
  if (everything) {
    const yes = await ask({
      title: L("让 hibernut 继续运行？", "Resume hibernut?"),
      body: L("hibernut 现在整体暂停。继续运行后，除了建立索引，自动备份和自动归档也会按你的设置恢复。", "All of hibernut is paused. Resuming it continues indexing, and also automatic backup and archiving as you have set them."),
      ok: L("继续运行", "Resume"),
      cancel: L("保持暂停", "Stay paused"),
    });
    if (!yes) return;
  }
  try {
    if (everything) await api("/api/settings", { body: { key: "paused", value: false } });
    await api("/api/semantic/pause", { body: { paused: false } });
  } catch (e) {
    toast(L("继续运行失败：", "Couldn’t resume: ") + e.message, "err", "semantic");
    return;
  }
  await startBackfill();
}

/** On Find, only while there is something to say. */
function findSemantic() {
  const v = semanticView();
  if (!v || v.kind === "empty" || (v.kind === "done" && !v.unreadable)) return [];
  const p = semanticParts(v);
  // With results below, they matter more than what could be had in addition.
  if (v.kind === "no-model" && S.find.q.trim()) p.note = "";
  return [h("section", { class: "card semantic-status", "aria-label": L("搜索范围", "What can be searched") }, semanticBlock(p))];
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
    onkeydown: (e) => { if (e.key === "Enter" && !e.isComposing && e.keyCode !== 229) { e.preventDefault(); submit(); } },
  });
  const chooseBtn = h("button", {
    type: "button",
    class: "btn ghost",
    onclick: async () => {
      chooseBtn.disabled = true;
      try {
        const r = await api("/api/pick-folder", { body: { project: true } });
        unsay("folder");
        if (r && r.path) inp.value = r.path;
      } catch (e) { toast(e.message, "err", "folder"); }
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
    // Under this row or card, and where that was, in case it leaves the list.
    from: item.key || key,
    spot: rowsCache.items.findIndex((r) => r.key === item.key),
  };
  const now = { state: "local", is_put_away: false, here: true, ...(res.resume ? { resume: res.resume } : {}) };
  for (const a of res.also_restored || []) markRows(a.key, { state: "local", is_put_away: false, here: true });
  if (!item.key || key === item.key) markRows(key, now);
  const name = nameOf({ title: S.woken.title, id: item.session_id });
  const said = res.already_local
    ? L(`「${name}」就在这台电脑上`, `“${name}” is on this computer already`)
    : L(`已恢复「${name}」`, `Restored “${name}”`);
  const t = openTranscript.now;
  // The button that was used is replaced by another one; go on from the receipt.
  const a = document.activeElement;
  const used = !t && a && (a.getAttribute("aria-busy") === "true" || (a === document.body && lastFocus));
  if (S.page === "find") paintFindResults();
  if (t) {
    if (key === t.key) trWoken(t, now);
    toast(said, "ok", "restore:" + key);
    return;
  }
  if (S.page !== "find") { toast(said, "ok", "restore:" + key); return; }
  const card = $("wake-banner");
  if (!card) return;
  if (used) {
    card.focus({ preventScroll: true });
    lastFocus = { id: "wake-banner" };
  } else announce(said);
  card.scrollIntoView({ block: "nearest" });
}

/** Restore one. If its project folder is gone, ask for the new one and go on. gone: that folder, once it was asked. */
async function restoreJob(item, path, body, gone) {
  const retry = (old) => (dir) => restoreJob(item, path, { ...body, project_dir: dir }, old);
  const was = working() ? S.doing : null;
  const name = nameOf(item);
  const failed = L(`恢复「${name}」失败：`, `Couldn’t restore “${name}”: `);
  const about = "restore:" + item.key;
  S.doing = { key: item.key, what: "restore" };
  unsay(about);
  const t = openTranscript.now;
  if (t) t.problem = "";
  const sent = runJob(path, body, (j) => {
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
      // In a conversation it says so until the next try.
      if (t && t === openTranscript.now && t.key === item.key) { t.problem = err.msg; trInfo(t); }
      else toast(failed + err.msg, "err", about);
      return;
    }
    surfaceWokenResult(item, j.result || {});
  }, { failed, about });
  // It is sending now, and then it runs, or couldn't be started.
  if (t) trInfo(t);
  trHead(t);
  // Refused: whatever else is running goes on.
  if (!(await sent)) S.doing = was;
  trHead(openTranscript.now);
}

function wakeSession(item) {
  if (!item || !item.key || working()) return;
  // Not /api/restore: this one also knows what to do if the session is here already.
  restoreJob(item, "/api/wake", { key: item.key });
}

/** What a dialog is about, so that nobody confirms the wrong one. */
function sessionFacts({ title, project, id, agent, size, mtime }) {
  return h("div", { class: "dlg-box facts" },
    h("span", { class: "t" }, title || untitled()),
    h("span", { class: "sub mono" }, project || L("无项目", "no project")),
    h("span", { class: "sub" }, [(AG[agent] || {}).name, `ID ${shortId(id)}`, bytes(size), mtime ? L(`修改于 ${fullTime(mtime)}`, `modified ${fullTime(mtime)}`) : null]
      .filter(Boolean).map((x, i) => [i ? " · " : null, h("span", { class: "nb" }, x)])));
}

async function putAwaySession(item) {
  if (!item || !item.key || working()) return;
  const req = { keys: [item.key] };
  const name = nameOf(item);
  const about = "archive:" + item.key;
  const fail = (why) => toast(L(`归档「${name}」失败：`, `Couldn’t archive “${name}”: `) + why, "err", about);
  unsay(about);
  let p;
  try {
    p = await api("/api/archive/preview", { body: req });
  } catch (e) {
    fail(e.message);
    return;
  }
  const it = p.items[0];
  if (!it) {
    const why = [...p.skipped_in_use, ...p.skipped_grace, ...p.skipped];
    fail(why.length ? archiveReason(why[0].code, 0, why, {}) : L("请稍后再试。", "Try again later."));
    refresh();
    return;
  }
  const yes = await ask({
    title: L("归档这个会话？", "Archive this session?"),
    extra: [
      sessionFacts({ ...it, id: it.id }),
      h("p", { class: "place-line" }, archivePlace(p, true)),
      h("p", { class: "fine" }, L("先备份并校验，再移除原文件。", "It is backed up and checked first, and only then is the original removed."),
        p.freed > 0 ? L(`约可释放 ${bytes(p.freed)}。`, ` Frees about ${bytes(p.freed)}.`) : ""),
      archiveWarnings(p),
    ],
    ok: L("归档", "Archive"),
  });
  if (yes) startArchive(req, name);
}

/** What goes with a session that is deleted, in the order of how near it is. */
function deletedParts(r) {
  const tool = (AG[r.agent] || AG.claude).name;
  const late = failing();
  const places = destNames();
  return [
    r.state === "local" ? L(`${tool} 会话目录里的原文件（${n(r.files || 1)} 个）`, `The original in ${tool}’s session folder (${enPl(r.files || 1, "file")})`) : null,
    r.state === "archived"
      ? L("本机的归档副本和所有历史版本", "The archived copy and every version on this computer")
      // There may be none, and this page can't tell.
      : L("本机保存的历史版本（如果有）", "Any versions kept on this computer"),
    places.length ? L(`备份位置${quoted(places, "and")}里的加密副本`, `The encrypted copies in ${quoted(places, "and")}`)
      + (late.length
        ? L(`（上次同步${quoted(late, "and")}失败，那里的副本会在下次同步成功时删除）`, ` (the last sync with ${quoted(late, "and")} failed, so the copies there are deleted at the next successful sync)`)
        : places.length > 1
          ? L("（现在连不上的，在下次同步成功时删除）", " (any that can’t be reached now: at the next successful sync)")
          : L("（现在连不上的话，在下次同步成功时删除）", " (at the next successful sync if it can’t be reached now)")) : null,
    L("搜索索引中的内容", "Its entry in the search index"),
  ].filter(Boolean);
}

/** Two steps, and in neither does Enter delete anything unless the red button has the focus. */
async function confirmPermanentDelete(r) {
  const facts = () => sessionFacts({ ...(r.meta || {}), id: r.session_id, agent: r.agent, size: r.size, mtime: r.mtime });
  const final = () => h("p", { class: "final" }, L("删除后无法恢复。", "This can’t be undone."));
  // What other computers backed up of it isn't this one's to delete.
  const others = S.devices.length > 1;

  const step1 = await ask({
    title: L("永久删除这个会话？", "Permanently delete this session?"),
    extra: [
      facts(),
      h("div", {}, h("p", {}, L("将永久删除：", "This permanently deletes:")), h("ul", { class: "plain" }, deletedParts(r).map((x) => h("li", {}, x)))),
      final(),
      others ? h("p", {}, L("如果在其他电脑上也用过这个会话，那些电脑备份的版本不会删除。", "If this session was used on another computer too, the versions backed up there are not deleted.")) : null,
      r.state === "local" ? h("p", {}, L("如果只想腾出空间，可以改为归档：会话仍能搜索，也能恢复。", "If you only need the space, archive it instead: it can still be searched and restored.")) : null,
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
      onclick: () => { if (arm.checked) ctl.close(true); },
    }, L("永久删除", "Delete permanently"));
    arm.addEventListener("change", () => { finalBtn.disabled = !arm.checked; });
    const cancelBtn = h("button", { type: "button", class: "btn ghost", onclick: () => ctl.close(false) }, L("取消", "Cancel"));

    const dlg = h("div", { class: "dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title-2" },
      h("h2", { id: "dlg-title-2" }, others
        ? L("永久删除这个会话和本机备份的所有副本？", "Delete this session and every copy this computer made?")
        : L("永久删除这个会话和所有副本？", "Delete this session and every copy?")),
      facts(),
      final(),
      h("label", { class: "check wrap" },
        arm,
        h("span", {}, others
          ? L("我了解本机备份的所有副本都会删除，无法恢复", "I understand that every copy this computer made is deleted and can’t be recovered")
          : L("我了解 hibernut 不会再保留任何副本，也无法恢复", "I understand that hibernut keeps no copy and can’t recover it"))),
      h("div", { class: "actions" }, cancelBtn, finalBtn));
    ctl = openModal(dlg, (v) => resolve(Boolean(v)));
    cancelBtn.focus({ preventScroll: true });
  });
  if (!step2) return;

  const name = nameOf(r);
  const about = "delete:" + r.key;
  const failed = L(`删除「${name}」失败：`, `Couldn’t delete “${name}”: `);
  unsay(about);
  runJob("/api/delete", { keys: [r.key] }, (j) => {
    const fail = (why) => toast(failed + why, "err", about);
    const err = jobError(j);
    // Stopped on the way, so part of it may be gone.
    if (err) return toast(L(`删除「${name}」未完成：`, `Deleting “${name}” didn’t finish: `) + (err.msg || ""), "err", about);
    const res = j.result || {};
    if ((res.skipped_in_use || []).length) return fail(L("会话正在使用，什么都没有删除。请在工具里关闭它，最后一次修改满半小时后再删除。", "it is in use, so nothing was deleted. Close it in its tool and delete it half an hour after its last change."));
    if ((res.skipped_other || []).length) return fail(res.skipped_other[0][1]);
    if (S.open === r.key) S.open = "";
    if (S.woken && S.woken.key === r.key) S.woken = null;
    const late = res.not_synced || [];
    // By itself, because it stays until a sync works or someone closes it.
    if (late.length) {
      toast(L(`同步${quoted(late, "and")}失败，「${name}」在那里的副本会在下次同步成功时删除。`, `Couldn’t sync with ${quoted(late, "and")}, so the copies of “${name}” there are deleted at the next successful sync.`), "err", "copies:" + r.key);
    } else if (hasDest()) synced();
    toast(res.freed > 0
      ? L(`已永久删除，释放 ${bytes(res.freed)}`, `Permanently deleted, freeing ${bytes(res.freed)}`)
      : L("已永久删除", "Permanently deleted"), "ok", about);
  }, { failed, about });
}

/** What has to be known about a session that was restored: how long it stays, and what couldn't be told. */
const wokenNotes = (w) => [
  w.cmd ? null : L(`打开 ${(AG[w.agent] || AG.claude).name} 就能继续这个会话。`, `Open ${(AG[w.agent] || AG.claude).name} to continue this session.`),
  w.cleanup_days ? L(`请尽快继续：Claude Code 会删除超过 ${n(w.cleanup_days)} 天未修改的会话。已归档的副本会保留。`, `Continue it soon: Claude Code deletes sessions not modified for ${n(w.cleanup_days)}+ days. The archived copy stays.`) : null,
  w.protected_until ? L(`${clock(w.protected_until)} 之前不会自动归档。`, `Not auto-archived before ${clock(w.protected_until)}.`) : null,
  (w.also_restored || []).length ? L(
    `它接着${w.also_restored.map((a) => `「${short(a.title) || untitled()}」`).join("")}往下聊，所以也一起恢复了。`,
    `${quoted(w.also_restored.map((a) => short(a.title) || untitled()), "and")} ${w.also_restored.length === 1 ? "was" : "were"} restored too, because this session continues from there.`) : null,
  w.verified ? null : L("没有和现在内容一致的备份可以核对。", "There is no backup of the present content to check it against."),
].filter(Boolean);

/**
 * The receipt of a restore, where it was asked for. It belongs to the search it
 * was made in and goes with it. inside: under a row or in a card that has the title.
 */
function wakeBannerCard(inside) {
  const w = S.woken;
  if (!w) return null;
  const fact = (k, v) => [h("dt", {}, k), h("dd", {}, v)];
  const name = short(w.title || untitled());
  const other = w.key !== w.from; // an earlier version, as a session of its own
  // A page has one blue button: that of the row opened since, or of the version picker.
  const second = S.open && !S.find.q.trim() && (S.open !== w.from || S.mode === "versions");
  const title = w.already_local
    ? (inside ? L("已在这台电脑上，没有改动任何文件", "Already on this computer. Nothing was changed") : L(`「${name}」已在这台电脑上，没有改动任何文件`, `“${name}” is already on this computer. Nothing was changed`))
    : other ? L("已另存为新会话", "Saved as a new session")
      : inside ? L("已恢复到这台电脑", "Restored to this computer") : L(`已恢复「${name}」`, `Restored “${name}”`);
  const files = L(`${n(w.files)} 个，${bytes(w.bytes)}`, `${enPl(w.files, "file")}, ${bytes(w.bytes)}`)
    + (w.skipped_same ? L(`（另有 ${n(w.skipped_same)} 个本来就一样）`, ` (${n(w.skipped_same)} more ${w.skipped_same === 1 ? "was" : "were"} the same already)`) : "");
  const proof = [
    w.path ? fact(L("位置", "Path"), h("span", { class: "mono selectable" }, w.path)) : null,
    w.already_local ? null : fact(L("文件", "Files"), files),
    w.verified ? fact(L("校验", "Check"), [h("span", { class: "good" }, L("和备份一致", "Matches the backup")), w.hash ? h("span", { class: "mono selectable hash" }, "BLAKE3 " + w.hash) : null]) : null,
  ].flat().filter(Boolean);
  return h("section", { class: "wake-banner", id: "wake-banner", tabindex: "-1", "aria-label": L("恢复结果", "Restore receipt") },
    h("div", { class: "run-head" },
      toneIcon("ok"),
      h("span", { class: "t" }, title),
      h("button", {
        type: "button",
        class: "icon-btn",
        "data-f": "woken-close",
        "aria-label": L("关闭提示", "Dismiss"),
        onclick: () => {
          S.woken = null;
          paintFindResults();
          // Back to the row or card it was in.
          const at = [...$("find-results").querySelectorAll("[data-key]")].find((x) => x.dataset.key === w.from);
          const to = at && (at.matches(".row") ? at : at.querySelector(".t"));
          if (to) to.focus({ preventScroll: true });
        },
      }, IC.close())),
    w.cmd ? h("div", { class: "woken-go" },
      onPowerShell() ? h("span", { class: "muted" }, pasteIntoPS()) : null,
      h("code", { class: "cmd selectable", id: "wake-cmd-text" }, w.cmd),
      h("button", { type: "button", class: second ? "btn ghost" : "btn", id: "copy-resume", "data-f": "woken-copy", onclick: () => copy(w.cmd, resumeCopied()) }, L("复制续聊命令", "Copy resume command")),
      // Its own row or card has this button too.
      inside && !other ? null : h("button", { type: "button", class: "btn ghost", "data-f": "woken-open", onclick: () => openTranscript({ key: w.key, title: w.title }) }, L("查看对话", "Open conversation"))) : null,
    h("div", { class: "woken-notes" }, wokenNotes(w).map((x) => h("p", {}, x))),
    proof.length ? h("details", { class: "proof", open: Boolean(w.open), ontoggle: (e) => { w.open = e.target.open; } },
      h("summary", { "data-f": "woken-proof" }, L("文件与校验", "Files and check")),
      h("dl", { class: "receipt" }, proof)) : null);
}

/** Whether the receipt of a restore goes with this row or card. */
const wokenAt = (key) => Boolean(S.woken && S.woken.from === key);
/** Whether that receipt has the resume command of this session, and the button for it. */
const wokenTells = (key) => Boolean(wokenAt(key) && S.woken.key === key && S.woken.cmd);

function sessionRow(r) {
  const open = S.open === r.key;
  const putAway = isPutAway(r.state, r);
  // Archiving is among the actions of an open row.
  const act = putAway
    ? jobButton(r.key, "restore", "ghost sm", `act:${r.key}`, L("恢复", "Restore"), () => wakeSession(r))
    : doing(r.key) ? jobButton(r.key, doing(r.key), "ghost sm", `act:${r.key}`)
    : r.resume && !wokenTells(r.key)
      ? h("button", { type: "button", class: "btn ghost sm", "data-f": `act:${r.key}`, onclick: stop(() => copy(r.resume, resumeCopied())) }, L("复制续聊命令", "Copy resume command"))
      : null;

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
    h("span", { class: "sub" }, [(r.meta && r.meta.project && projLabel(r.meta.project)) || L("无项目", "no project"), r.here === false ? r.device_label : null, bytes(r.size)].filter(Boolean).join(" · "))),
  archivedPill(r.state, r),
  h("span", { class: "row-end" + (act ? " has-act" : "") + (doing(r.key) ? " busy" : "") }, h("span", { class: "when", "data-tip": fullTime(r.mtime) }, ago(r.mtime)), act));

  return [row, open ? detail(r) : wokenAt(r.key) ? wakeBannerCard(true) : null].filter(Boolean);
}

/** The rest of what an open row shows. */
async function loadDetail(key) {
  let d;
  try { d = await api("/api/session/" + encodeURIComponent(key)); } catch { d = { key, failed: true }; }
  const old = S.detail && S.detail.key === key ? S.detail : null;
  // What was there before is better than nothing, unless it is of before an
  // archiving or a restore: then it would read "…" as if it was still coming.
  const row = rowsCache.items.find((r) => r.key === key);
  const fits = old && !old.failed && (!row || old.state === row.state);
  if (S.open !== key || (d.failed && fits) || JSON.stringify(d) === JSON.stringify(old)) return;
  S.detail = d;
  paintFindResults();
}

function toggleRow(r) {
  closeMore();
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
  loadDetail(r.key);
}

/**
 * Where a session is kept. People delete things and pull out drives going by
 * this, so it only says what is known, and never "the only copy": another
 * computer or a location since removed may have one. c: `Copies` in engine.rs.
 */
function storedText(r, c) {
  if (!isPutAway(r.state, r)) return L("在本机", "On this computer");
  const lead = r.state === "remote"
    ? (r.device_label ? L(`来自「${r.device_label}」：`, `From ${r.device_label}: `) : L("来自另一台电脑：", "From another computer: "))
    // hibernut didn't remove the original of these: their tool did, or someone else.
    : r.state === "gone" ? L("原文件已经不在：", "Original is gone: ") : L("已归档：", "Archived: ");
  if (!c) return lead + L("查不到加密副本在哪里", "couldn’t check where the encrypted copy is");
  const at = quoted(c.confirmed, "and");
  // It was there, but the last sync with these failed.
  const was = quoted(c.last_seen, "and");
  const rest = quoted(c.unconfirmed, "or");
  const noPlace = L("，也没有设置备份位置", ", and no backup location is set up");
  if (!c.complete) {
    return lead + L("没有找到完整的加密副本", "no complete encrypted copy found")
      + (rest ? L(`，请检查备份位置${rest}`, `; check ${quoted(c.unconfirmed, "and")}`) : noPlace);
  }
  const wasToo = was ? L(`，上次同步时${was}里也有`, `, last seen in ${was} too`) : "";
  // Only an archived session keeps its copy here. That of others is left over,
  // and goes once it is in every location.
  if (c.here && (r.state === "archived" || !at)) {
    return lead + (at ? L(`本机有一份加密副本，并同步到${at}`, `an encrypted copy here, synced to ${at}`) : L("加密副本在本机", "an encrypted copy here")) + wasToo
      + (rest ? L(`，还没确认${rest}里也有`, `, not yet confirmed in ${rest}`) : at || was ? "" : L("，没有设置备份位置", ", with no backup location set up"));
  }
  if (!at && !was) return lead + L("本机没有完整的加密副本", "no complete encrypted copy here") + (rest ? L(`，也还没确认${rest}里有`, `, and none confirmed in ${rest} yet`) : noPlace);
  return lead + (at ? L(`加密副本在${at}里`, `encrypted copy in ${at}`) + wasToo : L(`加密副本上次同步时在${was}里`, `encrypted copy last seen in ${was}`)) + (c.here ? "" : L("，不在本机", ", not on this computer"))
    + (rest ? L(`，还没确认${rest}里也有`, `; not yet confirmed in ${rest}`) : "");
}

/** What an open row says about a session. Every line is there from the start, so nothing moves when the rest comes in. */
function sessionData(r, d, resumeCmd) {
  const project = r.meta && r.meta.project;
  const u = d && d.usage && d.usage.total && d.usage.total.calls ? d.usage : null;
  const models = u ? u.models.map((m) => modelLabel(m.model) + (u.models.length > 1 ? L(`（${n(m.calls)} 次）`, ` (${n(m.calls)})`) : "")).join(L("、", ", ")) : (r.meta && r.meta.model) || "";
  const wait = d ? null : "…";
  // Just archived or restored: what is known is from before.
  const moved = d && !d.failed && d.state !== r.state;
  const fact = (k, v) => [h("dt", {}, k), h("dd", {}, v)];
  return h("dl", { class: "about" },
    fact(L("项目", "Project"), project ? projectLink(project, "", project) : L("无项目", "No project")),
    fact(L("存放位置", "Stored"), (wait || moved) && isPutAway(r.state, r) ? "…" : storedText(r, d && d.copies)),
    fact(L("模型", "Model"), models || L("未知模型", "Unknown model")),
    fact(L("用量", "Usage"), wait || (d.failed ? L("加载失败", "Couldn’t load") : !u ? L("没有用量记录", "None recorded") : [
      `${L("Token：", "Tokens: ")}${L("输入", "in")} ${fmtTok(u.total.input)} · ${L("输出", "out")} ${fmtTok(u.total.output)} · ${L("缓存读取", "cache")} ${fmtTok(u.total.cache_read)} · `,
      h("span", { "data-tip": costTip(u.total) }, L(`估算费用 ${costText(u.total)}`, `est. cost ${costText(u.total)}`)),
      " · ",
      h("button", {
        type: "button",
        class: "link",
        "data-f": `requests:${r.key}`,
        onclick: () => showRequests({ key: r.key, title: r.meta && r.meta.title }),
      }, L(`查看 ${n(u.total.calls)} 次请求`, `See ${requestsEn(u.total.calls)}`)),
    ])),
    resumeCmd ? fact(onPowerShell() ? L("续聊命令（PowerShell）", "Resume command (PowerShell)") : L("续聊命令", "Resume command"), h("code", { class: "cmd" }, resumeCmd)) : null);
}

/** Earlier versions of a session, to look at or go back to. */
function versionPicker(r, vs) {
  if (!S.ver) S.ver = vs[Math.min(1, vs.length - 1)].id;
  const asNew = r.agent !== "agy";
  return h("div", { class: "versions" },
    h("div", { class: "vers", role: "group", "aria-label": L("历史版本", "Versions") }, vs.slice(0, 12).map((v) =>
      h("button", {
        type: "button",
        class: S.ver === v.id ? "on" : "",
        "aria-pressed": String(S.ver === v.id),
        "data-f": `ver:${v.id}`,
        onclick: () => { S.ver = v.id; paintFindResults(); },
      }, `${when(v.created)} · ${v.turns || "?"} ${L("轮", v.turns === 1 ? "turn" : "turns")}` + (v.pinned ? L(" · 已固定", " · Pinned") : "")))),
    h("span", { class: "muted small" },
      asNew
        ? L("将另存为新会话，当前会话不受影响。", "Saves as a new session without modifying the current one.")
        : L("Antigravity 将恢复为该历史版本（恢复前自动备份当前状态）。", "Restores this version (current state is backed up first).")),
    h("div", { class: "actions" },
      h("button", { type: "button", class: "btn", "data-f": `ver-save:${r.key}`, ...jobWaits(), onclick: () => doVersion(r, asNew) },
        asNew ? L("另存此版本", "Save version as new") : L("恢复此版本", "Restore version")),
      h("button", { type: "button", class: "btn ghost", "data-f": `version:${r.key}`, onclick: () => {
        const v = vs.find((x) => x.id === S.ver);
        openTranscript(r, { version: S.ver, note: v ? L(`这是 ${when(v.created)} 的版本。`, `This is the version of ${when(v.created)}.`) : "" });
      } }, L("查看此版本", "View this version")),
      h("button", { type: "button", class: "btn ghost", onclick: () => { S.mode = "idle"; paintFindResults(); focusIn("find-results", `more:${r.key}`); } }, L("取消", "Cancel"))));
}

/** How a conversation began and how it ended, to tell which one it is. */
function quoteOf(m) {
  const says = (role, text) => (text ? h("span", {}, h("span", { class: "who" }, roleName(role)), plainMd(text)) : null);
  const { first_user: asked, last_reply: answer } = m || {};
  return asked || answer ? h("div", { class: "quote" }, says("user", asked), says("assistant", answer)) : null;
}

/** The focus to an element painted just now, by its data-f. */
function focusIn(host, f) {
  const e = [...$(host).querySelectorAll("[data-f]")].find((x) => x.dataset.f === f);
  if (e) e.focus({ preventScroll: true });
}

function detail(r) {
  const d = S.detail && S.detail.key === r.key ? S.detail : null;
  const putAway = isPutAway(r.state, r);
  const receipt = wokenAt(r.key) ? wakeBannerCard(true) : null;
  const resumeCmd = putAway || wokenTells(r.key) ? null : (d && d.resume) || r.resume;
  // The blue button is that of the receipt, if it has one.
  const main = receipt && S.woken.cmd ? "ghost" : "";
  const versions = (d && d.versions) || [];

  return h("div", { class: "detail" },
    quoteOf(r.meta),
    receipt,
    S.mode === "versions" && versions.length
      ? versionPicker(r, versions)
      : h("div", { class: "actions" },
          putAway
            ? jobButton(r.key, "restore", main, `act-open:${r.key}`, L("恢复", "Restore"), () => wakeSession(r))
            : resumeCmd ? h("button", { type: "button", class: main ? "btn ghost" : "btn", "data-f": `act-open:${r.key}`, onclick: () => copy(resumeCmd, resumeCopied()) }, L("复制续聊命令", "Copy resume command")) : null,
          h("button", { type: "button", class: "btn ghost", "data-f": `transcript:${r.key}`, onclick: () => openTranscript(r) }, L("查看对话", "Open conversation")),
          !putAway && r.here !== false ? jobButton(r.key, "archive", "ghost", `archive:${r.key}`, L("归档…", "Archive…"), () => putAwaySession(r)) : null,
          moreMenu(`more:${r.key}`, [
            ...takeItems(r.key),
            ...(versions.length > 1 ? [{ id: "versions", label: L("历史版本…", "Versions…"), run: () => { S.mode = "versions"; S.ver = ""; paintFindResults(); focusIn("find-results", `ver:${S.ver}`); } }] : []),
            // One of another computer's can only be deleted there.
            ...(r.state === "remote" ? [] : [null, { id: "delete", label: L("永久删除…", "Delete permanently…"), danger: true, job: true, run: () => confirmPermanentDelete(r) }]),
          ])),
    sessionData(r, d, resumeCmd));
}

async function copyBrief(r) {
  const got = api("/api/session/" + encodeURIComponent(r.key) + "/brief");
  // WebKit (the macOS app) only lets a page write to the clipboard during the
  // click, so the text is promised then.
  const can = navigator.clipboard && navigator.clipboard.write && typeof ClipboardItem !== "undefined";
  const put = can
    ? navigator.clipboard.write([new ClipboardItem({ "text/plain": got.then((b) => new Blob([b.text], { type: "text/plain" })) })])
    : got.then((b) => navigator.clipboard.writeText(b.text));
  put.catch(() => {});
  let b;
  try { b = await got; } catch (e) {
    toast(L("复制失败：", "Couldn’t copy it: ") + e.message, "err", "copy");
    return;
  }
  try { await put; } catch {
    toast(L("复制失败，剪贴板不可用", "Couldn’t copy it: the clipboard isn’t available"), "err", "copy");
    return;
  }
  toast(L(`已复制 ${n(b.included)} / ${n(b.total)} 条消息。密码和密钥已遮盖，粘贴前请再检查一遍`, `Copied ${n(b.included)} of ${enPl(b.total, "message")}. Passwords and keys are masked, but check the text before you paste it`), "ok", "copy");
}

function doVersion(r, asNew) {
  const version = S.ver;
  S.mode = "idle";
  restoreJob(r, "/api/restore", { key: r.key, version, as_new: asNew, force: !asNew });
}

const roleName = (role) => (role === "auto" ? L("自动消息", "Automatic") : role === "user" ? L("你", "You") : role === "assistant" ? L("助手", "Assistant") : L("工具", "Tool"));
const roleBadge = (role) => h("span", { class: "role " + role }, roleName(role));
const segBadge = (seg) => roleBadge(seg.automatic ? "auto" : seg.role);

/** Messages are counted from 0 in the API and from 1 on screen. Turns (轮) are something else: a question and all that follows it. */
function messageText(first, last) {
  const a = first + 1;
  const b = (last ?? first) + 1;
  return a === b ? L(`第 ${n(a)} 条消息`, `Message ${n(a)}`) : L(`第 ${n(a)}–${n(b)} 条消息`, `Messages ${n(a)}–${n(b)}`);
}

// ---- Marking what matched
// `match.exact` are words of the query the text has as such, `match.partial`
// those it only has in another form or as part of a longer word, `match.forms`
// how it writes them then (`shrank` for `shrink`, `備份` for `备份`).

/** `image`, `images` and `imaging` come to the same (recall.rs knows more of them: see `match.forms`). */
function wordStem(w) {
  if (w.length < 4 || !/^[a-z]+$/.test(w)) return w;
  const cut = (end, min) => (w.endsWith(end) && w.length - end.length >= min ? w.slice(0, -end.length) : "");
  const t = (!w.endsWith("ss") && (cut("ing", 4) || cut("ed", 4) || cut("s", 3))) || w;
  return t.endsWith("e") && t.length > 3 ? t.slice(0, -1) : t;
}

/** `readPackIndex` → read, Pack, Index. */
const camelParts = (w) => w.match(/\p{Lu}+(?!\p{Ll})|\p{Lu}?\p{Ll}+|\p{N}+/gu) || [w];

/** A function that says where a text has the words of a query: [{a, b, strong}], in order. */
function matcher(match) {
  const exact = (match && match.exact) || [];
  const partial = (match && match.partial) || [];
  const forms = new Set((match && match.forms) || []);
  if (!exact.length && !partial.length) return () => [];
  const esc = (t) => t.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&");
  const spaced = (t) => /[\p{Lu}\p{Ll}\p{N}]/u.test(t);
  // Chinese has no word boundaries; elsewhere `web` isn't in `WebP`.
  const any = (list) => (list.length ? new RegExp(list.sort((x, y) => y.length - x.length).map(esc).join("|"), "giu") : null);
  // `备份` is written `備份` in some texts.
  const other = [...forms].filter((t) => !spaced(t));
  const strongRes = [...exact, ...other].sort((x, y) => y.length - x.length).map((t) => new RegExp(esc(t), "giu"));
  const wordChar = /[\p{Lu}\p{Ll}\p{N}_]/u;
  // Checked by hand: the system browser of macOS 11 and 12 can't look behind in a pattern.
  const whole = (text, a, b) => !spaced(text.slice(a, b)) || !((a > 0 && wordChar.test(text[a - 1])) || (b < text.length && wordChar.test(text[b])));
  const weakRe = any(partial.filter((t) => !spaced(t) || !/^\p{L}+$/u.test(t)));
  const stems = new Set([...exact, ...partial].map((t) => wordStem(t.toLowerCase())));
  for (const t of partial) for (const w of t.split(/[^\p{L}\p{N}]+/u)) for (const p of camelParts(w)) if (p.length > 2) stems.add(wordStem(p.toLowerCase()));

  return (text) => {
    const found = [];
    const add = (a, b, strong) => { if (b > a) found.push({ a, b, strong }); };
    for (const re of strongRes) for (const m of text.matchAll(re)) if (whole(text, m.index, m.index + m[0].length)) add(m.index, m.index + m[0].length, true);
    if (weakRe) for (const m of text.matchAll(weakRe)) add(m.index, m.index + m[0].length, false);
    for (const m of text.matchAll(/[\p{Lu}\p{Ll}\p{N}]+/gu)) {
      if (forms.has(m[0].toLowerCase()) || stems.has(wordStem(m[0].toLowerCase()))) { add(m.index, m.index + m[0].length, false); continue; }
      const parts = camelParts(m[0]);
      if (parts.length < 2) continue;
      let at = m.index;
      for (const p of parts) {
        at = text.indexOf(p, at);
        if (stems.has(wordStem(p.toLowerCase()))) add(at, at + p.length, false);
        at += p.length;
      }
    }
    // Where two overlap, the whole word wins.
    found.sort((x, y) => y.strong - x.strong || x.a - y.a);
    const out = [];
    for (const r of found) if (!out.some((o) => r.a < o.b && o.a < r.b)) out.push(r);
    return out.sort((x, y) => x.a - y.a);
  };
}

/** Mark the matches in text that is on the page already. Only text nodes are split, so nothing is ever parsed as HTML. */
function markIn(root, find) {
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const nodes = [];
  while (walk.nextNode()) nodes.push(walk.currentNode);
  for (const node of nodes) {
    const text = node.data;
    const at = find(text);
    if (!at.length) continue;
    const out = [];
    let from = 0;
    for (const { a, b, strong } of at) {
      if (a > from) out.push(text.slice(from, a));
      out.push(h("mark", { class: strong ? "hit" : "hit part" }, text.slice(a, b)));
      from = b;
    }
    if (from < text.length) out.push(text.slice(from));
    node.replaceWith(...out);
  }
  return root;
}

/** Where to look first: the spot with the most different words of the query close together, whole words before others. */
function bestSpot(text, find, span) {
  const all = find(text);
  const at = all.some((r) => r.strong) ? all.filter((r) => r.strong) : all;
  let best = null;
  let most = 0;
  for (let i = 0; i < at.length; i++) {
    const seen = new Set();
    for (let k = i; k < at.length && at[k].a < at[i].a + span; k++) seen.add(text.slice(at[k].a, at[k].b).toLowerCase());
    if (seen.size > most) { most = seen.size; best = at[i]; }
  }
  return best;
}

/** The part of a message around its best spot, short enough for a result: {text, cut (whether something was left out)}. */
function excerpt(seg, find) {
  const MAX = 240;
  const LINES = 4;
  // Blank lines would take the place of what can be read.
  const text = (seg.tool ? toolLine(seg.text) : seg.text).replace(/\n\s*\n/g, "\n").trim();
  if (text.length <= MAX * 1.25 && text.split("\n").length <= LINES + 1) return { text, cut: false };
  const spot = bestSpot(text, find, MAX - 120);
  let from = 0;
  if (spot && spot.a > 120) {
    const line = text.lastIndexOf("\n", spot.a - 1) + 1;
    // From the start of the line if that is near, else from a word or clause.
    from = spot.a - line <= 120 ? line : spot.a - 80 + Math.max(0, text.slice(spot.a - 80, spot.a).search(/[\s，。；：！？、]/) + 1);
  }
  let to = Math.min(text.length, from + MAX);
  for (let i = from, k = 0; (i = text.indexOf("\n", i)) >= 0 && i < to; i++) if (++k === LINES) { to = i; break; }
  if (spot) to = Math.max(to, spot.b);
  if (to < text.length && text[to] !== "\n") {
    const more = text.slice(to, to + 60).search(/[\s，。；：！？、]/);
    to += more < 0 ? 0 : more;
  }
  // Not in the middle of a character.
  if (/[\uDC00-\uDFFF]/.test(text[from] || "")) from--;
  if (/[\uDC00-\uDFFF]/.test(text[to] || "")) to++;
  let part = text.slice(from, to).replace(/^\n+|\s+$/g, "");
  if (seg.tool) return { text: (from ? "…" : "") + part + (to < text.length ? "…" : ""), cut: true };
  const fences = (t) => t.split("```").length - 1;
  const inCode = fences(text.slice(0, from)) % 2 === 1;
  // A code block that only just begins shows nothing of itself.
  if ((fences(part) + inCode) % 2 === 1) part = part.replace(/\n?```[\w+-]*$/, "");
  if (from) part = inCode ? "```\n…" + part : /^```[\w+-]*\n/.test(part) ? part.replace(/^```[\w+-]*\n/, "```\n…") : "…" + part.replace(/^\s*(?:[-*]|#{1,6}) /, "");
  return { text: part + (to < text.length ? "…" : ""), cut: true };
}

const toolLine = (t) => t.replace(/^(?:调用|call) (\S+)/, "$1").replace(/^→ /, "");

const msgNo = (first, last = first) => h("span", { class: "msg-no" },
  h("span", { class: "sr" }, messageText(first, last)),
  h("span", { "aria-hidden": "true" }, "#" + n(first + 1) + (last > first ? "–" + n(last + 1) : "")));

/** One line of a text, beginning near what matched. */
function oneLine(text, find, tool) {
  // A command stays as it was: its `|`, `__init__` and backticks aren't Markdown.
  const flat = tool ? toolLine(text).replace(/\s+/g, " ").trim() : plainMd(text);
  const spot = bestSpot(flat, find, 120);
  // A phone shows some 20 characters of the line.
  const lead = innerWidth > 720 ? 24 : 6;
  const from = spot && spot.a > lead * 2 ? spot.a - lead + Math.max(0, flat.slice(spot.a - lead, spot.a).search(/[\s，。；：！？、]/) + 1) : 0;
  return markIn(h("span", { class: "msg-text" }, (from ? "…" : "") + flat.slice(from, from + 320)), find);
}

const segBody = (seg, find, text) => markIn(seg.tool
  ? h("div", { class: "recall-rich msg-body" }, h("pre", {}, text ?? toolLine(seg.text)))
  : h("div", { class: "recall-rich msg-body" }, richText(text ?? seg.text)), find);

/** A line that opens and closes what is below it. */
function foldLine(id, open, ...kids) {
  return h("button", {
    type: "button",
    class: "msg-line" + (open ? " open" : ""),
    "aria-expanded": String(open),
    "data-f": id,
    onclick: () => { S.find.ctxOpen[id] = !open; paintFindResults(); },
  }, ...kids, chev());
}

/** The messages of a passage. Those in `full` (without it, all that isn't tool output) are shown, the others take one line each until opened. */
function segmentRows(segs, id, find, full) {
  const out = [];
  for (let i = 0; i < segs.length; i++) {
    const seg = segs[i];
    const key = `${id}:${seg.message_index}:${i}`;
    if (seg.tool) {
      const run = [seg];
      while (segs[i + 1] && segs[i + 1].tool) run.push(segs[++i]);
      const best = full && run.find((s) => full.has(s));
      const main = best || run.find((s) => find(toolLine(s.text)).length) || run[0];
      const open = S.find.ctxOpen[key] ?? Boolean(best);
      const many = run.length > 1;
      out.push(h("div", { class: "msg tool" },
        foldLine(key, open,
          roleBadge("tool"),
          msgNo(run[0].message_index, run[run.length - 1].message_index),
          open ? h("span", { class: "msg-text" }) : oneLine(main.text, find, true)),
        open
          ? run.map((s) => [many ? msgNo(s.message_index) : null, segBody(s, find)])
          : null));
      continue;
    }
    if (full && !full.has(seg)) {
      const open = !!S.find.ctxOpen[key];
      out.push(h("div", { class: "msg" },
        foldLine(key, open,
          segBadge(seg),
          msgNo(seg.message_index),
          open ? h("span", { class: "msg-text" }) : oneLine(seg.text, find)),
        open ? segBody(seg, find) : null));
      continue;
    }
    out.push(h("div", { class: "msg hit-line" }, segBadge(seg), segBody(seg, find), msgNo(seg.message_index)));
  }
  return out;
}

/** What comes before or after the passage. */
function neighborRow(nb, dir, id, find, full) {
  const open = S.find.ctxOpen[id] ?? nb.segments.some((s) => full.has(s));
  const said = nb.segments.find((s) => find(s.text).length) || nb.segments.find((s) => !s.tool) || nb.segments[0];
  return h("div", { class: "msg near" },
    foldLine(id, open,
      h("span", { class: "msg-dir" }, dir === "before" ? L("上文", "Before") : L("下文", "After")),
      msgNo(nb.message_start, nb.message_end),
      open || !said ? h("span", { class: "msg-text" }) : oneLine(said.text, find, said.tool)),
    open
      ? h("div", { class: "msg-inner" }, segmentRows(nb.segments, id, find))
      : null);
}

/** How the words asked for are in a hit: "" as such, "similar" in another form, "title" or "around" only there, "meaning" not at all. */
function hitReason(hit, find) {
  const at = hit.segments.flatMap((s) => find(s.text));
  if (at.some((r) => r.strong)) return "";
  if (at.length) return "similar";
  if (find(hit.title || "").length) return "title";
  if ([...hit.before, ...hit.after].some((nb) => nb.segments.some((s) => find(s.text).length))) return "around";
  return hit.semantic_score == null ? "" : "meaning";
}
const onlyAlike = (hits) => hits.every((x) => hitReason(x, matcher(x.match)) === "meaning");

/**
 * What a card shows at first, two messages at most: the one that matched and, if
 * you wrote it, the answer. Where those don't have the words, another one that
 * does takes the second place, as a single line (`brief`).
 */
function hitLines(hit, find) {
  const segs = hit.segments;
  const has = (s) => find(s.text).length > 0;
  const main = segs.find((s) => s.message_index === hit.message_index) || segs.find((s) => !s.tool) || segs[0];
  let out = [main];
  let brief = null;
  if (main.role === "user" && !main.automatic) {
    const answer = [...segs.slice(segs.indexOf(main) + 1), ...hit.after.flatMap((nb) => nb.segments)].find((s) => s.role === "assistant");
    // Often it is the title, which cuts off what is long.
    const bare = (t) => plainMd(t).replace(/\s+/g, "");
    const title = bare(hit.title);
    const whole = bare(main.text);
    const said = title === whole || (title.endsWith("…") && whole.length < title.length + 10 && whole.startsWith(title.slice(0, -1)));
    if (answer) out = said ? [answer] : [main, answer];
  }
  if (!out.some(has)) {
    const inTitle = find(hit.title || "").length > 0;
    brief = segs.find((s) => !out.includes(s) && !(s === main && inTitle) && has(s)) || null;
    if (brief) out = [out[0], brief].sort((a, b) => a.message_index - b.message_index);
  }
  return { lines: out, brief };
}

const hitNote = {
  similar: () => L("没有完全相同的词，已标出相近的写法", "No exact match. Similar words are marked"),
  around: () => L("你搜的词在前后的消息里", "Your words are in the messages around it"),
  meaning: () => L("意思相近，不含你搜的词", "Similar in meaning, without your words"),
};

/** One session: its best match, and below it where else the words are. alike: the page says already that nothing has them. */
function hitCard(group, idx, alike) {
  const hit = group[0];
  const more = group.slice(1);
  const agentKey = AG[hit.agent] ? hit.agent : "claude";
  const hitKey = `${hit.key}:${hit.chunk_idx}`;
  const find = matcher(hit.match);
  const reason = hitReason(hit, find);
  const title = hit.title || untitled();
  const { lines, brief } = hitLines(hit, find);
  const parts = lines.map((s) => excerpt(s, find));
  const cut = Boolean(brief) || parts.some((p) => p.cut);
  // What was shown stays so when the rest appears around it.
  const full = new Set(lines.filter((s) => s !== brief));
  const near = [...hit.before, ...hit.after];
  const shown = new Set(lines.map((s) => s.message_index));
  const rest = new Set([...hit.segments, ...near.flatMap((nb) => nb.segments)].map((s) => s.message_index).filter((i) => !shown.has(i))).size;
  const ctx = hitKey + ":ctx";
  const others = hitKey + ":more";
  const open = Boolean(S.find.ctxOpen[ctx]);
  const moreOpen = Boolean(S.find.ctxOpen[others]);
  const openAt = (x, seg, at) => openTranscript({ key: x.key, meta: { title } }, { at, tools: Boolean(seg && seg.tool), match: x.match, passage: seg && seg.text });
  const show = () => openAt(hit, hit.segments.find((s) => s.message_index === hit.message_index), hit.message_index);
  const fold = (id, on, text) => h("button", { type: "button", class: "btn quiet sm muted", "aria-expanded": String(on), "data-f": id, onclick: () => foldHit(id, on) }, text);

  return h("article", { class: "card recall-hit", "data-key": hit.key, "aria-labelledby": `hit-${idx}` },
    h("div", { class: "recall-hit-head" },
      brandMark(agentKey, true, true),
      h("div", { class: "grow" },
        h("div", { class: "recall-hit-title-row" },
          markIn(h("button", { type: "button", class: "t", id: `hit-${idx}`, "data-f": `title:${hitKey}`, "data-tip": L(`会话 ${hit.short_id || shortId(hit.session_id)}`, `Session ${hit.short_id || shortId(hit.session_id)}`), onclick: show }, h("span", { class: "clamp" }, title)), find),
          archivedPill(hit.state, hit)),
        h("div", { class: "recall-prov" },
          hit.project ? projectLink(hit.project, "", projLabel(hit.project)) : L("无项目", "no project"),
          hit.ts ? [" · ", h("span", { "data-tip": fullTime(hit.ts) }, ago(hit.ts))] : null)),
      h("div", { class: "recall-hit-acts" },
        isPutAway(hit.state, hit)
          ? jobButton(hit.key, "restore", "ghost sm", `act:${hitKey}`, L("恢复", "Restore"), () => wakeSession(hit))
          : hit.resume && !wokenTells(hit.key)
            ? h("button", { type: "button", class: "btn quiet sm muted", "data-f": `act:${hitKey}`, onclick: () => copy(hit.resume, resumeCopied()) }, L("复制续聊命令", "Copy resume command"))
            : null,
        h("button", { type: "button", class: "btn ghost sm", "data-f": `open:${hitKey}`, onclick: show }, L("查看对话", "Open conversation")))),
    // Right below the button, however much was found.
    wokenAt(hit.key) ? wakeBannerCard(true) : null,
    h("div", { class: "recall-hit-body" },
      hitNote[reason] && !alike ? h("p", { class: "recall-note" }, hitNote[reason]()) : null,
      open
        ? [
            hit.before.map((nb, i) => neighborRow(nb, "before", `${hitKey}:b${i}`, find, full)),
            segmentRows(hit.segments, hitKey, find, full),
            hit.after.map((nb, i) => neighborRow(nb, "after", `${hitKey}:a${i}`, find, full)),
          ]
        : lines.map((s, i) => h("div", { class: "hit-line" }, segBadge(s), s === brief ? oneLine(s.text, find, s.tool) : segBody(s, find, parts[i].text))),
      near.length || rest || more.length || cut
        ? h("div", { class: "hit-foot" },
            open ? fold(ctx, true, L("收起", "Show less"))
              : rest ? fold(ctx, false, L(`显示前后 ${n(rest)} 条消息`, `Show ${enPl(rest, "message")} around it`))
                // A very long message goes on in the passages beside this one.
                : near.length ? fold(ctx, false, L("显示更多内容", "Show more of it"))
                  : cut ? fold(ctx, false, L("显示完整内容", "Show all of it")) : null,
            more.length ? fold(others, moreOpen, (moreOpen ? L(`收起另外 ${n(more.length)} 处`, `Hide ${n(more.length)} more`) : L(`再看这个会话里的 ${n(more.length)} 处`, `Show ${n(more.length)} more from this session`))
              + (!moreOpen && !alike && onlyAlike(more) ? L("，只是意思相近", ", similar in meaning") : "")) : null)
        : null,
      moreOpen
        ? more.map((x) => {
            const at = matcher(x.match);
            const l = hitLines(x, at).lines;
            const s = l.find((y) => at(y.text).length) || l[0];
            return h("button", { type: "button", class: "msg-line" + (s.tool ? " tool" : ""), "data-f": `hit:${x.key}:${x.chunk_idx}`, onclick: () => openAt(x, s, s.message_index) },
              segBadge(s),
              h("span", { class: "msg-no" }, hitReason(x, at) === "meaning" && !alike ? L("意思相近 · ", "similar in meaning · ") : null, msgNo(s.message_index)),
              oneLine(s.text, at, s.tool),
              chev());
          })
        : null));
}

/** Folding away what stands above the button leaves the button where it is. */
function foldHit(id, on) {
  const top = () => { const b = [...$("find-results").querySelectorAll("[data-f]")].find((x) => x.dataset.f === id); return b ? b.getBoundingClientRect().top : 0; };
  const was = top();
  S.find.ctxOpen[id] = !on;
  paintFindResults();
  if (on) $("pane").scrollTop += top() - was;
}

const foundText = (hits, limit) => {
  const k = hits.length;
  const s = new Set(hits.map((x) => x.key)).size;
  const alike = hits.filter((x) => hitReason(x, matcher(x.match)) === "meaning").length;
  // No more than three are sent for a session, so this isn't how many there are.
  return (k >= limit
    ? L(`最相关的 ${n(k)} 处，来自 ${n(s)} 个会话`, `Top ${n(k)} matches in ${enPl(s, "session")}`)
    : L(`找到 ${n(s)} 个会话，显示 ${n(k)} 处相关内容`, `Showing ${enPl(k, "match", "matches")} in ${enPl(s, "session")}`))
    + (alike ? L(`，其中 ${n(alike)} 处只是意思相近`, `, ${n(alike)} only similar in meaning`) : "");
};
const noExactText = (q) => {
  // Nothing in it that could be looked up.
  if (!/\p{Lo}|\p{N}|[^\P{L}a-zA-Z]|[a-z][.:_-]*[a-z]|[a-z](\+\+|#)(?![a-z_+#])|(^|[^\w.:)\]}-])\.[a-z]/iu.test(q)) return L("这些符号不能按原文搜索", "These characters can’t be searched for exactly");
  const short = q.length > 80 ? q.slice(0, 80) + "…" : q;
  return L(`没有找到包含「${short}」的内容`, `No exact matches for “${short}”`);
};

/** Paint the results again, with the focus where it was. */
function paintFindResults(hostEl) {
  const host = hostEl || $("find-results");
  if (!host) return;
  const ae = document.activeElement;
  const f = ae && host.contains(ae) ? ae.dataset.f : null;
  const row = ae && host.contains(ae) ? ae.dataset.key : null;
  const id = ae && host.contains(ae) ? ae.id : "";
  const at = ae && host.contains(ae) ? findStops().indexOf(ae) : -1;
  if (S.woken && S.woken.context !== findContext()) S.woken = null;
  const found = (S.find.q.trim() ? recallResults() : sessionList()).flat(Infinity).filter(Boolean);
  const shown = found.some((x) => x.matches("#wake-banner") || x.querySelector("#wake-banner"));
  // What it belongs to isn't in the list.
  host.replaceChildren(...(shown ? [] : [wakeBannerCard()].filter(Boolean)), ...found);
  paintSemantic();
  host.setAttribute("aria-busy", String(Boolean(S.find.q.trim() && S.find.loading && S.find.slow)));
  const again = f
    ? [...host.querySelectorAll("[data-f]")].find((x) => x.dataset.f === f)
    : row
      ? [...host.querySelectorAll(".row[data-key]")].find((x) => x.dataset.key === row)
      : id ? $(id) : null;
  // What the arrow keys were at is gone: go on at what took its place.
  const next = again || (at < 0 ? null : [...findStops().slice(0, at + 1)].pop() || findSearchInput());
  if (next) next.focus({ preventScroll: true });
}

/** What the arrow keys go to on Find, from top to bottom. */
const findStops = () => [...($("find-results") || $("main")).querySelectorAll('#rows > .row, .recall-hit-title-row button.t, .msg-line[data-f^="hit:"], [data-f=more]')];

/** ↑ and ↓ between the search field and what is below it. Fields and lists to choose from keep them. */
function findArrow(e) {
  const a = document.activeElement;
  const field = findSearchInput.el;
  const host = $("find-results");
  const down = e.key === "ArrowDown";
  if (S.page !== "find" || !host || S.moreOpen || openTranscript.now || e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
  if (a !== field && (!host.contains(a) || /^(INPUT|SELECT|TEXTAREA)$/.test(a.tagName))) return;
  if (a === field && !down) return;
  const all = findStops();
  // From a button inside a result it goes up to that result, and down to the next one.
  const i = all.filter((x) => x === a || x.compareDocumentPosition(a) & Node.DOCUMENT_POSITION_FOLLOWING).length - 1;
  const to = a === field ? 0 : down ? i + 1 : all[i] === a ? i - 1 : i;
  if (to >= all.length) return;
  e.preventDefault();
  if (to < 0) return focusFindField();
  all[to].focus({ preventScroll: true });
  if (!to) $("pane").scrollTop = 0;
  // As much of the result as there is room for, and its title in any case.
  (all[to].closest(".recall-hit") || all[to]).scrollIntoView({ block: "nearest" });
  all[to].scrollIntoView({ block: "nearest" });
}

/** Back to the search field, with what is in it as it is. */
function focusFindField() {
  const field = findSearchInput();
  field.focus({ preventScroll: true });
  field.scrollIntoView({ block: "nearest" });
}

/** "Show more", and then on to the first one it brought: the button is further down by then, or gone. */
async function goOnAfter(b, load) {
  const name = (x) => (x.closest("[data-key]") || x).dataset.key;
  const had = new Set(findStops().map(name));
  setTimeout(() => { if (b.isConnected && !b.querySelector(".spin")) b.prepend(spin()); }, 180);
  await load();
  const a = document.activeElement;
  const next = findStops().find((x) => !had.has(name(x)));
  if (next && (a === document.body || a.dataset.f === "more")) next.focus({ preventScroll: true });
}

const emptyCard = (icon, title, ...rest) => h("section", { class: "card" }, h("div", { class: "empty" }, icon, h("span", { class: "h selectable" }, title), ...rest));

/** What was found for the words in the search field. */
function recallResults() {
  const f = S.find;
  if (f.error) {
    return [emptyCard(h("span", { class: "ic bad" }, IC.warn()), L("搜索失败：", "Couldn’t search: ") + f.error,
      h("button", { type: "button", class: "btn ghost sm", "data-f": "retry", onclick: () => runRecall() }, L("重试", "Try again")))];
  }
  const res = f.res;
  // An empty answer to the last question says nothing about this one.
  const slow = f.loading && f.slow;
  const stale = slow && f.stale;
  // What is shown may still be the answer to the last one, which had other filters.
  const current = f.resFor === f.asked + filterKey();
  if (!res || (!current && !res.hits.length)) return [h("section", { class: "card" }, waiting(L("正在搜索…", "Searching…"), slow ? 0 : 180))];
  const c = res.coverage;
  const filtered = current && filterWords().length > 0;
  const paused = Boolean(S.semantic.status && S.semantic.status.paused);
  // Said wherever there may be more than is shown.
  const missing = c.complete ? "" : paused
    ? L(`还有 ${n(c.pending_sessions)} 个会话没读取（索引已暂停），结果可能不全。`, `${enPl(c.pending_sessions, "session")} not read yet (indexing is paused), so there may be more.`)
    : L(`还有 ${n(c.pending_sessions)} 个会话没读取，读完会自动再搜一次。`, `${enPl(c.pending_sessions, "session")} not read yet. The search runs again when they are.`);

  if (!res.hits.length) {
    return [emptyCard(h("span", { class: "ic" }, IC.search()),
      res.searched_sessions === 0 && filtered && c.discovered_sessions > 0
        ? L("没有符合筛选条件的会话", "No sessions match these filters")
        : filtered ? L("当前筛选下没有相关内容", "Nothing found with these filters") : L("没有找到相关内容", "Nothing found"),
      filtered ? h("span", {}, filterText()) : null,
      missing
        ? h("span", {}, missing)
        : res.searched_sessions > 0 ? h("span", {}, L("换个说法，或者试试报错信息、文件名、命令。", "Try other words, an error message, a file name, or a command.")) : null,
      filtered ? clearFiltersButton("btn ghost sm") : null)];
  }

  const partly = res.mode === "hybrid" && res.searched_embedded_sessions < res.searched_sessions;
  const more = res.hits.length >= f.limit;
  const alike = onlyAlike(res.hits);
  const groups = new Map();
  for (const x of res.hits) groups.set(x.key, [...(groups.get(x.key) || []), x]);
  const searching = L("正在搜索…", "Searching…");
  return [
    alike
      ? h("div", { class: "recall-none" },
          h("p", { class: "h selectable" }, noExactText(res.query), slow ? spin() : null),
          h("p", {}, stale ? searching : [
            L("以下会话意思相近，可能并不相关。", "These sessions are close in meaning and may be unrelated."),
            missing,
            filtered ? filterText() : null,
          ].filter(Boolean).join(L("", " "))))
      : h("div", { class: "recall-meta-bar" },
          h("span", {}, stale ? searching : [
            foundText(res.hits, f.limit),
            res.mode === "hybrid" ? null : L("仅全文搜索", "Full-text only"),
            partly ? L(`其中 ${n(res.searched_embedded_sessions)} / ${n(res.searched_sessions)} 个会话按语义搜索`, `semantic for ${n(res.searched_embedded_sessions)} of ${n(res.searched_sessions)} sessions`) : null,
            filtered ? filterText() : null,
          ].filter(Boolean).join(" · ")),
          slow ? spin() : null,
          missing && !stale ? h("span", { class: "recall-missing" }, missing) : null),
    ...[...groups.values()].map((g, idx) => hitCard(g, idx, alike)),
    more && f.limit < 50 ? h("div", { class: "recall-more" }, h("button", { type: "button", class: "btn ghost sm", "data-f": "more", onclick: (e) => { if (!f.loading) goOnAfter(e.currentTarget, () => runRecall(true)); } }, slow && !stale ? spin() : null, L("显示更多", "Show more"))) : null,
  ];
}

/** Nothing typed: all sessions. */
function sessionList() {
  const f = S.find;
  const filtered = filterWords().length > 0;
  const card = h("section", { class: "card", id: "rows" });
  const items = rowsCache.items || [];
  const stale = rowsCache.for !== filterKey();
  const scanning = S.ov && S.ov.scanning && S.ov.scanning.running;
  if (rowsCache.error && !stale) {
    card.append(h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("读取会话失败：", "Couldn’t load the sessions: ") + rowsCache.error),
      h("button", { type: "button", class: "btn ghost sm", "data-f": "retry", onclick: () => loadRows() }, L("重试", "Try again"))));
  } else if (rowsCache.loading || (!items.length && (stale || (scanning && !filtered)))) {
    card.append(waiting(rowsCache.loading || stale ? L("加载中…", "Loading…") : L("正在扫描会话…", "Scanning sessions…")));
  } else if (!items.length) {
    card.append(h("div", { class: "empty" }, filtered
      ? [
          h("span", { class: "ic" }, IC.search()),
          h("span", { class: "h" }, L("没有符合筛选条件的会话", "No sessions match these filters")),
          h("span", {}, filterText()),
          clearFiltersButton("btn ghost sm"),
        ]
      : [
          h("span", { class: "ic" }, IC.list()),
          h("span", { class: "h" }, L("还没有会话", "No sessions yet")),
          h("span", {}, L("用过 Claude Code、Codex 或 Antigravity 后，会话会自动出现在这里。", "Use Claude Code, Codex or Antigravity and your sessions will appear here.")),
        ]));
  } else {
    card.setAttribute("aria-busy", String(stale));
    if (filtered) card.append(h("div", { class: "rows-count" }, stale ? h("span", { class: "late" }, L("加载中…", "Loading…")) : `${sessionsN(rowsCache.total)} · ${filterText()}`));
    // With a filter, what was restored may be gone from the list. Its receipt stays where it was.
    const spot = S.woken && !items.some((r) => wokenAt(r.key)) ? S.woken.spot : -1;
    items.forEach((r, i) => {
      if (i === spot) card.append(wakeBannerCard());
      card.append(...sessionRow(r));
    });
    if (spot >= items.length) card.append(wakeBannerCard());
    if (rowsCache.total > items.length) {
      card.append(h("div", { class: "more" },
        L(`已显示 ${n(items.length)} / ${n(rowsCache.total)}`, `Showing ${n(items.length)} of ${n(rowsCache.total)}`),
        h("button", { type: "button", class: "btn quiet sm", "data-f": "more", onclick: (e) => goOnAfter(e.currentTarget, () => { S.limit = items.length + 100; return loadRows(); }) }, L("加载更多", "Show more"))));
    }
  }
  return [card];
}

function findPage() {
  const f = S.find;
  const qEl = findSearchInput();
  const agentTabs = [
    ["", null, L("全部工具", "All tools")],
    ["claude", "claude", "Claude Code"],
    ["codex", "codex", "Codex"],
    ["agy", "agy", "Antigravity"],
  ];

  const stateSel = h("select", {
    class: "pick",
    id: "find-state",
    "aria-label": L("按状态筛选", "Filter by state"),
    onchange: (e) => { f.state = e.target.value; applyFilters(); },
  }, [
    ["all", L("全部状态", "Any state")],
    ["on_hand", L("活跃", "Active")],
    ["put_away", L("已归档", "Archived")],
  ].map(([id, label]) => h("option", { value: id, selected: f.state === id }, label)));

  const devSel = S.devices.length > 1
    ? h("select", {
        class: "pick",
        id: "find-device",
        "aria-label": L("按电脑筛选", "Filter by computer"),
        onchange: (e) => { S.device = e.target.value; applyFilters(); },
      },
      h("option", { value: "" }, L("所有电脑", "All computers")),
      S.devices.map((d) => h("option", { value: d.id, selected: S.device === d.id }, d.me ? L(`本机（${d.name}）`, `This computer (${d.name})`) : d.name)))
    : null;

  const daysSel = h("select", {
    class: "pick",
    id: "find-days",
    "aria-label": L("按时间筛选", "Filter by time"),
    "data-tip": L("搜索时按消息时间筛选，浏览时按会话最后修改时间筛选", "Searching filters by the time of the message, browsing by when the session last changed"),
    onchange: (e) => { f.days = e.target.value; applyFilters(); },
  }, ["", "7", "30", "90"].map((d) => h("option", { value: d, selected: f.days === d }, daysText(d))));

  const qWrap = h("div", { class: "search-field" + (f.q.trim() ? " has-val" : "") }, qEl, kbdHint(), fieldClear(clearFind));

  const searchBar = h("div", { class: "filters find-bar", id: "find-bar", role: "search" },
    h("div", { class: "recall-search-row" }, qWrap),
    h("div", { class: "recall-filter-row" },
      h("div", { class: "seg segs", "data-seg": "find-agent", role: "group", "aria-label": L("按工具筛选", "Filter by tool") },
        agentTabs.map(([id, iconKey, label]) => h("button", {
          type: "button",
          id: `find-agent-${id || "all"}`,
          class: f.agent === id ? "on" : "",
          "aria-pressed": String(f.agent === id),
          onclick: () => { f.agent = id; applyFilters(); },
        }, iconKey ? brandSvg(iconKey, 13) : null, label))),
      h("div", { class: "find-sel" },
        stateSel,
        projectSelect(),
        daysSel,
        devSel,
        filterWords().length ? clearFiltersButton("btn quiet sm") : null)));

  const statusHost = h("div", { id: "semantic-status-host", style: "display:contents" }, findSemantic());
  const resultsHost = h("div", { id: "find-results", class: "recall-results" });
  paintFindResults(resultsHost);

  return [requestsBanner(), searchBar, statusHost, resultsHost];
}

// --------------------------------------------------------------- Transcript & Markdown Helpers
// `KEY=***` twice in a line isn't bold text between the two.
const BOLD_OR_MASK = /\*{3,}|\*\*([^*\n]+(?:\*{3}[^*\n]+)*(?:\*{3})?)\*\*(?!\*)/g;

function plainMd(text) {
  return String(text || "")
    .replace(/```[\w+-]*/g, " ")
    .replace(/(^|\s)#{1,6}\s+/g, "$1")
    .replace(/(^|\s)[-*+]\s+(?=\S)/g, "$1")
    .replace(/\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?/g, " ")
    .replace(BOLD_OR_MASK, (all, bold) => bold ?? all)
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
  const parts = String(text || "").split(/```/);
  parts.forEach((part, i) => {
    if (i % 2) {
      const code = part.replace(/^[\w+-]*\n/, "").replace(/\n$/, "");
      out.push(h("pre", { class: "mono" }, code));
      return;
    }
    // The margins of a code block stand in for the blank lines around it.
    if (i > 0) part = part.replace(/^\n+/, "");
    if (i < parts.length - 1) part = part.replace(/\n+$/, "");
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
  for (const bit of part.split(/(^#{1,6} [^\n]*$|\*{3,}|\*\*[^*\n]+(?:\*{3}[^*\n]+)*(?:\*{3})?\*\*(?!\*)|`[^`\n]+`)/m)) {
    if (!bit) continue;
    if (/^#{1,6} /.test(bit)) { out.push(h("strong", {}, bit.replace(/^#+ /, ""))); continue; }
    if (bit.startsWith("**") && bit.endsWith("**") && bit.length > 4) out.push(h("strong", {}, bit.slice(2, -2)));
    else if (bit.startsWith("`") && bit.endsWith("`") && bit.length > 2) out.push(h("code", {}, bit.slice(1, -1)));
    else out.push(bit);
  }
  return out;
}

// ---- The transcript drawer
// Long conversations have thousands of messages, so only a stretch of them is
// on the page; more are added as one scrolls, and dropped at the other end.
const TR_STEP = 60; // messages added at a time…
const TR_STEP_CHARS = 120000; // …or this much text
const TR_KEEP = 200; // at most this many on the page

/**
 * Show a conversation. Options:
 * at: message to go to, counted from 0 as in the API's `message_index`;
 * tools: start with tool messages shown (needed if that message is one);
 * note: a line to show at the top;
 * match, passage: from a search hit, to mark the words in that message;
 * version: a snapshot's id.
 */
function openTranscript(r, opts = {}) {
  const dr = $("drawer");
  const body = $("drawer-body");
  clearTimeout(closeDrawer.timer);
  trEnd(openTranscript.now);
  if (dr.hidden) openTranscript.back = document.activeElement;
  dr.classList.remove("closing");
  dr.hidden = false;
  closeMore();
  $("drawer-panel").setAttribute("role", "dialog");
  $("drawer-panel").setAttribute("aria-modal", "true");
  $("drawer-panel").setAttribute("aria-labelledby", "drawer-title");
  body.tabIndex = 0;
  body.setAttribute("aria-label", L("对话内容", "Conversation"));
  $("drawer-info").replaceChildren();
  const t = {
    key: r.key,
    title: (r.meta && r.meta.title) || r.title || "",
    info: null, // the session's details, once they are here
    problem: "", // why it couldn't be restored
    version: opts.version || "",
    at: Number.isInteger(opts.at) && opts.at >= 0 ? opts.at : null,
    notes: [opts.note].filter(Boolean),
    find: matcher(opts.match),
    passage: opts.passage || "",
    data: null,
    lo: 0,
    hi: 0,
    q: "", // looked for in the conversation, see trFind()
    found: null,
    cur: -1,
    pics: new Map(), // pictures asked for: { url } or { error }
    line: Promise.resolve(),
  };
  t.near = new IntersectionObserver((seen) => {
    for (const e of seen) {
      if (!e.isIntersecting) continue;
      t.near.unobserve(e.target);
      // One at a time: the server reads the session anew for each.
      t.line = t.line.then(() => trPictureLoad(t, e.target));
    }
  }, { root: body, rootMargin: "400px 0px" });
  openTranscript.now = t;
  body.replaceChildren(waiting(L("加载中…", "Loading…")));
  body.onscroll = () => trScroll(t);
  trHead(t);
  trDetails(t);
  trLoad(t, Boolean(opts.tools), null);
  setTimeout(() => $("drawer-close").focus({ preventScroll: true }), 0);
}

const trUrl = (t, more, what = "transcript") => `/api/session/${encodeURIComponent(t.key)}/${what}?${new URLSearchParams({ ...(t.version ? { version: t.version } : {}), ...more })}`;

/** What the bar at the top shows besides the title. Without it one can still read. */
async function trDetails(t) {
  let info;
  try { info = await api("/api/session/" + encodeURIComponent(t.key)); } catch { return; }
  if (openTranscript.now !== t) return;
  t.info = info;
  trHead(t);
}

/** The bar at the top: what this is, and what can be done with it. Painted only if something changed: a job calls this all the time. */
function trHead(t) {
  if (!t || openTranscript.now !== t) return;
  const r = t.info;
  const title = t.title || (r && r.meta.title) || untitled();
  const away = Boolean(r) && isPutAway(r.state, r);
  // An earlier version is only for reading.
  const act = !r || t.version ? "" : away ? "restore" : r.resume ? "resume" : "";
  const off = act === "restore" && working();
  const sub = r ? [(r.meta.project && projLabel(r.meta.project)) || L("无项目", "No project"), ...(t.version ? [] : [ago(r.mtime), away ? L("已归档", "Archived") : null].filter(Boolean))] : null;
  const sig = JSON.stringify([S.lang, t.key, title, sub, act, off, doing(t.key), t.version]);
  if (trHead.sig === sig) return;
  trHead.sig = sig;
  $("drawer-title").textContent = title;
  $("drawer-mark").replaceChildren(brandMark(r ? r.agent : t.key.startsWith("agy") ? "agy" : t.key.split(":")[0], true, true));
  $("drawer-sub").replaceChildren(...(sub ? [
    h("span", { class: "name", "data-tip": r.meta.project ? tilde(r.meta.project) : null }, sub[0]),
    sub[1] ? h("span", { class: "rest", "data-tip": fullTime(r.mtime) }, sub.slice(1).map((x) => " · " + x).join("")) : null,
  ].filter(Boolean) : []));
  const acts = $("drawer-acts");
  const f = acts.contains(document.activeElement) ? document.activeElement.dataset.f : null;
  acts.replaceChildren(...[
    act === "restore"
      ? jobButton(t.key, "restore", "", "drawer-act", L("恢复", "Restore"), () => wakeSession({ ...r, key: t.key }))
      : act === "resume"
        ? h("button", { type: "button", class: "btn ghost", "data-f": "drawer-act", onclick: () => copy(r.resume, resumeCopied()) }, L("复制续聊命令", "Copy resume command"))
        : null,
    r && !t.version ? moreMenu("drawer-more", takeItems(t.key)) : null,
  ].filter(Boolean));
  if (!f) return;
  focusIn("drawer-acts", f);
  if (!acts.contains(document.activeElement)) focusIn("drawer-acts", "drawer-more");
}

/** It was restored from here: go on with what can be done now. */
function trWoken(t, now) {
  if (!t.version) t.notes = [...t.notes, ...wokenNotes(S.woken)];
  if (t.info) Object.assign(t.info, now);
  trHead(t);
  trInfo(t);
  trDetails(t);
  // What couldn't be read from the copy can be now.
  if (t.failed) trLoad(t, Boolean(t.tools), null);
}

/** Another conversation is opened, or none. */
function trEnd(t) {
  for (const id of ["drawer-find", "drawer-asked"]) {
    $(id).hidden = true;
    $(id).replaceChildren();
  }
  if (!t) return;
  t.near.disconnect();
  for (const p of t.pics.values()) if (p.url) URL.revokeObjectURL(p.url);
}

/** Get the messages and show them: at `place` if there is one, else at the message asked for, else from the start. */
async function trLoad(t, tools, place) {
  const seq = (t.seq = (t.seq || 0) + 1);
  const body = $("drawer-body");
  body.setAttribute("aria-busy", "true");
  t.failed = false;
  let data;
  let switched = false;
  try {
    data = await api(trUrl(t, { tools }));
    // The message asked for is a tool message: then they have to be shown.
    if (!place && t.at !== null && !tools && t.at < data.messages_total && !data.turns.some((x) => x.index === t.at)) {
      tools = switched = true;
      data = await api(trUrl(t, { tools }));
    }
  } catch (e) {
    if (seq !== t.seq || openTranscript.now !== t) return;
    body.removeAttribute("aria-busy");
    if (t.data) {
      trInfo(t);
      toast(L("切换失败：", "Couldn’t switch tool messages: ") + e.message, "err", "tools");
      return;
    }
    t.failed = true;
    if (!$("drawer-find").hidden) trFindClose(t);
    // It is all there, and trying again wouldn't help.
    if (e.code === "old_format") {
      body.replaceChildren(h("div", { class: "empty" }, h("span", { class: "ic" }, IC.list()), h("span", { class: "h selectable" }, e.message)));
      return;
    }
    body.replaceChildren(h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("加载失败：", "Couldn’t load the conversation: ") + e.message),
      h("button", { type: "button", class: "btn ghost sm", onclick: () => trLoad(t, tools, null) }, L("重试", "Try again"))));
    return;
  }
  if (seq !== t.seq || openTranscript.now !== t) return;
  // What was opened in full stays so.
  const full = new Map(t.data ? t.data.turns.filter((x) => x.full).map((x) => [x.index, x]) : []);
  data.turns = data.turns.map((x) => full.get(x.index) || x);
  unsay("tools");
  t.data = data;
  t.tools = tools;
  t.switched = switched;
  if (t.at !== null && t.at >= data.messages_total && !t.missing) {
    t.missing = true;
    t.notes.push(L(`会话里没有第 ${n(t.at + 1)} 条消息，它可能已经变了。`, `There is no message ${n(t.at + 1)}. The conversation may have changed.`));
  }
  if (!place && t.at !== null) await trWholeTarget(t);
  if (seq !== t.seq || openTranscript.now !== t) return;
  body.removeAttribute("aria-busy");
  if (!$("drawer-asked").hidden) trAskedClose();
  if (!$("drawer-find").hidden) trFind(t, Boolean(place));
  if (!data.turns.length) {
    trInfo(t);
    body.replaceChildren(h("div", { class: "empty" }, h("span", { class: "ic" }, IC.list()),
      h("span", { class: "h" }, data.messages_total ? L("这个会话只有工具消息", "This conversation only has tool messages") : L("没有对话内容", "Nothing to show"))));
    return;
  }
  if (place) trShow(t, place.index, place.top);
  else if (t.at !== null && !t.missing) trShow(t, t.at, null);
  else trShow(t, 0, "start");
}

/** The words found may be further into the message than what comes with the conversation. */
async function trWholeTarget(t) {
  const x = t.data.turns.find((m) => m.index === t.at);
  const line = trNeedle(t);
  if (!x || !x.clipped || !line || x.text.includes(line)) return;
  try { await trWhole(t, x); } catch {
    t.notes.push(L("匹配的内容在这条长消息的后面，完整内容没有加载出来。可以在消息末尾点「显示全部」重试。", "The match is further down in this long message, which couldn't be loaded in full. Use “Show all of it” at its end to try again."));
  }
}

async function trWhole(t, x) {
  const r = await api(trUrl(t, { message: x.index }));
  if (r.turns[0]) Object.assign(x, r.turns[0], { full: true });
}

/** The line of the passage that has the match, to find the passage again in the message. */
function trNeedle(t) {
  const spot = bestSpot(t.passage, t.find, 300);
  const at = spot ? spot.a : 0;
  const line = t.passage.slice(t.passage.lastIndexOf("\n", at - 1) + 1).split("\n")[0].trim();
  return line.length > 200 ? line.slice(0, 200) : line;
}

/** Where in the list message `index` is; if it isn't shown, the one before it. */
function trPos(t, index) {
  const all = t.data.turns;
  let lo = 0;
  let hi = all.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (all[mid].index <= index) lo = mid; else hi = mid - 1;
  }
  return lo;
}

/** How far a step from `i` goes: so many messages, or so much text. */
function trStep(t, i, dir) {
  const all = t.data.turns;
  let chars = 0;
  let k = i;
  for (let c = 0; c < TR_STEP && k >= 0 && k < all.length && chars < TR_STEP_CHARS; c++, k += dir) chars += all[k].text.length;
  return k;
}

function trNode(t, i) {
  const x = t.data.turns[i];
  const target = x.index === t.at;
  const auto = x.role === "user" && notAsked(x.text);
  // The pictures themselves take the place of what stands for them.
  const marks = x.pictures && x.role === "user" ? x.text.match(PICTURE_MARK) || [] : [];
  const text = marks.length && marks.length <= x.pictures ? x.text.replace(PICTURE_MARK, "").trim() : x.text;
  const body = h("div", { class: "body" }, x.role === "tool" ? toolLine(text) : richText(text));
  if (target) markIn(body, t.find);
  if (x.pictures) body.append(h("div", { class: "pics" }, Array.from({ length: x.pictures }, (_, k) => trPicture(t, x.index, k))));
  const node = h("div", { class: "turn " + x.role + (target ? " at" : ""), "data-i": String(x.index) },
    h("div", { class: "who" }, roleBadge(auto ? "auto" : x.role), msgNo(x.index)),
    body,
    x.clipped
      ? h("div", { class: "turn-cut" },
          h("span", {}, x.full ? L("这条消息太长，后面的内容没有显示。", "This message is too long to show all of it.") : L("这条消息很长，这里只有开头。", "This message is long. This is only its beginning.")),
          x.full ? null : h("button", {
            type: "button",
            class: "btn quiet sm",
            onclick: async (e) => {
              const b = e.currentTarget;
              b.disabled = true;
              try {
                await trWhole(t, x);
                unsay("whole");
                if (node.isConnected) node.replaceWith(trNode(t, trPos(t, x.index)));
              } catch (err) {
                b.disabled = false;
                toast(L("读取完整内容失败：", "Couldn’t load all of it: ") + err.message, "err", "whole");
              }
            },
          }, L("显示全部", "Show all of it")))
      : null);
  trMark(t, node);
  return node;
}

// ---- Pictures
const PICTURE_MARK = /^(?:\[图片\]|\[image\])$/gm;

const pictureProblem = (code) => ({
  destination_unreachable: L("备份位置没有连接，暂时看不了", "Its backup location isn't connected"),
  too_large: L("图片超过 10 MB，不在这里显示", "Larger than 10 MB, so it isn't shown"),
  unsupported: L("不支持这种图片格式", "This kind of picture can't be shown"),
}[code] || L("图片没有加载出来", "The picture couldn't be loaded"));

/** A place for picture `k` of a message, asked for once it comes near. */
function trPicture(t, index, k) {
  const box = h("div", { class: "pic" });
  box.dataset.pic = `${index}/${k}`;
  box.name = L(`第 ${n(index + 1)} 条消息的图片 ${k + 1}`, `Picture ${k + 1} of message ${n(index + 1)}`);
  trPicturePaint(t, box);
  if (!t.pics.has(box.dataset.pic)) t.near.observe(box);
  return box;
}

function trPicturePaint(t, box) {
  const p = t.pics.get(box.dataset.pic);
  box.classList.toggle("off", !(p && p.url));
  if (!p) box.replaceChildren(h("span", { class: "late" }, spin(), L("图片加载中…", "Loading the picture…")));
  else if (p.url) {
    box.replaceChildren(h("button", {
      type: "button",
      "aria-label": L(`放大${box.name}`, `Enlarge ${box.name}`),
      onclick: () => showPicture(p.url, box.name),
    }, h("img", { src: p.url, alt: "", width: p.width, height: p.height })));
  } else {
    box.replaceChildren(h("span", {}, `${L("[图片]", "[image]")} ${pictureProblem(p.error)}`),
      ["too_large", "unsupported"].includes(p.error) ? "" : h("button", {
        type: "button",
        class: "btn quiet sm",
        "aria-label": L(`重新加载${box.name}`, `Load ${box.name} again`),
        onclick: () => {
          t.pics.delete(box.dataset.pic);
          trPicturePaint(t, box);
          $("drawer-body").focus({ preventScroll: true });
          t.line = t.line.then(() => trPictureLoad(t, box));
        },
      }, L("重试", "Try again")));
  }
}

async function trPictureLoad(t, box) {
  const id = box.dataset.pic;
  // Scrolled out and dropped again by now: it is asked for when it comes back.
  if (openTranscript.now !== t || !box.isConnected) return;
  if (!t.pics.has(id)) {
    let p;
    try {
      const r = await fetch(trUrl(t, {}, `picture/${id}`), { credentials: "same-origin" });
      if (r.ok) {
        const url = URL.createObjectURL(await r.blob());
        const img = new Image();
        img.src = url;
        await new Promise((ok) => { img.onload = img.onerror = ok; });
        if (img.naturalWidth) p = { url, width: img.naturalWidth, height: img.naturalHeight };
        else { URL.revokeObjectURL(url); p = { error: "unsupported" }; }
      } else p = { error: (await r.json()).code };
    } catch { p = { error: "other" }; }
    if (openTranscript.now !== t) { if (p.url) URL.revokeObjectURL(p.url); return; }
    t.pics.set(id, p);
  }
  // What is being read stays where it is when the picture comes in above it.
  const body = $("drawer-body");
  const above = box.getBoundingClientRect().bottom < body.getBoundingClientRect().top;
  const before = body.scrollHeight;
  trPicturePaint(t, box);
  if (above) body.scrollTop += body.scrollHeight - before;
}

function showPicture(url, name) {
  let ctl;
  const close = h("button", { type: "button", class: "btn ghost", "data-dlg-ok": "1", onclick: () => ctl.close(true) }, L("关闭", "Close"));
  ctl = openModal(h("div", { class: "dialog pic-dlg", role: "dialog", "aria-modal": "true", "aria-label": name },
    h("img", { src: url, alt: name }),
    h("div", { class: "actions" }, close)));
  close.focus({ preventScroll: true });
}

// ---- Finding words in the conversation
// The server looks through all of it, the page only has a stretch.

/** ⌘F, from the keyboard or the app's menu. */
function findCommand() {
  if (S.dlg) return;
  if ($("drawer").hidden || !openTranscript.now) focusFindInput();
  else trFindOpen(openTranscript.now);
}

/** ⌘, from the keyboard or the app's menu. */
function settingsCommand() {
  if (!S.dlg) go("settings");
}

/** A text as it is searched (`plain` in transcript.rs), and where in `text` each part of it is. */
function trPlain(text) {
  let out = "";
  const at = [];
  for (let i = 0; i < text.length;) {
    const c = String.fromCodePoint(text.codePointAt(i));
    if (c <= " " || (c > "\u007f" && /\s/.test(c))) {
      if (!out.endsWith(" ")) { out += " "; at.push(i); }
    } else if (c !== "*" && c !== "`" && c !== "•") {
      const low = c.toLowerCase();
      out += low;
      for (let k = 0; k < low.length; k++) at.push(i);
    }
    i += c.length;
  }
  return { text: out, at };
}

/** Mark what was found in one message on the page, instead of what was marked before. */
function trMark(t, node) {
  const body = node.querySelector(".body");
  const old = body.querySelectorAll("mark.found");
  if (old.length) {
    for (const m of old) m.replaceWith(...m.childNodes);
    body.normalize();
  }
  const cur = t.found && t.found.list[t.cur];
  if (!cur) return;
  const index = Number(node.dataset.i);
  if (!t.found.has.has(index)) return;
  const walk = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
  const nodes = [];
  let all = "";
  let block;
  while (walk.nextNode()) {
    const x = walk.currentNode;
    // Lines of their own don't run into each other.
    const own = x.parentElement.closest("pre, .li");
    if (own !== block && all) all += "\n";
    block = own;
    nodes.push({ x, a: all.length, to: [] });
    all += x.data;
  }
  const p = trPlain(all);
  const q = t.found.q;
  for (let i = p.text.indexOf(q), k = 0; i >= 0; i = p.text.indexOf(q, i + q.length), k++) {
    const a = p.at[i];
    const last = p.at[i + q.length - 1];
    const b = last + String.fromCodePoint(all.codePointAt(last)).length;
    for (const o of nodes) {
      const from = Math.max(a, o.a);
      const to = Math.min(b, o.a + o.x.data.length);
      if (from < to) o.to.push({ a: from - o.a, b: to - o.a, k });
    }
  }
  for (const { x, to } of nodes) {
    if (!to.length) continue;
    const out = [];
    let from = 0;
    for (const { a, b, k } of to) {
      out.push(x.data.slice(from, a), h("mark", { class: "found" + (index === cur.index && k === cur.k ? " now" : ""), "data-k": String(k) }, x.data.slice(a, b)));
      from = b;
    }
    out.push(x.data.slice(from));
    x.replaceWith(...out.filter((o) => o !== ""));
  }
}

const trMarkAll = (t) => { for (const x of $("drawer-body").querySelectorAll(".turn")) trMark(t, x); };

function trFindOpen(t) {
  // There is no text to look through.
  if (t.failed) return;
  const bar = $("drawer-find");
  trAskedClose();
  if (bar.hidden) {
    const typed = (e) => {
      if (e.isComposing) return;
      t.q = e.target.value;
      clearTimeout(t.typed);
      t.typed = setTimeout(() => trFind(t), 180);
    };
    const step = (d, icon, label) => h("button", { type: "button", class: "icon-btn", id: d < 0 ? "drawer-prev" : "drawer-next", "aria-label": label, "data-tip": label, onclick: () => trFindGo(t, t.cur + d) }, icon);
    const up = IC.chev();
    up.style.transform = "rotate(-90deg)";
    const down = IC.chev();
    down.style.transform = "rotate(90deg)";
    const label = L("在对话中查找", "Find in this conversation");
    bar.setAttribute("aria-label", label);
    bar.replaceChildren(
      h("div", { class: "drawer-find-row" },
        h("input", {
          type: "search",
          id: "drawer-q",
          autocomplete: "off",
          spellcheck: "false",
          value: t.q,
          placeholder: label,
          "aria-label": label,
          oninput: typed,
          oncompositionend: (e) => { t.q = e.target.value; clearTimeout(t.typed); trFind(t); },
          onkeydown: (e) => {
            if (e.key !== "Enter" || e.isComposing || e.keyCode === 229) return;
            e.preventDefault();
            // Typed and not looked for yet: that comes first.
            clearTimeout(t.typed);
            if (t.found && t.found.typed === t.q) trFindGo(t, t.cur + (e.shiftKey ? -1 : 1));
            else trFind(t);
          },
        }),
        h("span", { id: "drawer-count", class: "drawer-count", role: "status" }),
        step(-1, up, L("上一处", "Previous match")),
        step(1, down, L("下一处", "Next match")),
        h("button", { type: "button", class: "icon-btn", "aria-label": L("关闭查找", "Close find"), "data-tip": L("关闭查找", "Close find"), onclick: () => trFindClose(t) }, IC.close())),
      h("div", { id: "drawer-find-notes" }));
    bar.hidden = false;
    trFind(t);
  }
  $("drawer-q").focus({ preventScroll: true });
  $("drawer-q").select();
}

function trFindClose(t) {
  clearTimeout(t.typed);
  t.looking = (t.looking || 0) + 1;
  t.found = null;
  t.error = "";
  trMarkAll(t);
  $("drawer-find").hidden = true;
  $("drawer-find").replaceChildren();
  $("drawer-body").focus({ preventScroll: true });
}

/** Look for what is typed. `stay`: the messages changed, not the words, so don't go anywhere. */
async function trFind(t, stay) {
  const seq = (t.looking = (t.looking || 0) + 1);
  const typed = t.q;
  const q = trPlain(typed).text;
  t.error = "";
  if (!q.trim()) {
    t.found = null;
    trMarkAll(t);
    trFindInfo(t);
    return;
  }
  // Still loading: trLoad comes back to this.
  if (!t.data) return;
  let r;
  try { r = await api(trUrl(t, { q: typed, tools: t.tools }, "find")); } catch (e) {
    if (seq !== t.looking || openTranscript.now !== t) return;
    t.found = null;
    t.error = e.message;
    trMarkAll(t);
    trFindInfo(t);
    return;
  }
  if (seq !== t.looking || openTranscript.now !== t) return;
  const list = r.matches.flatMap((m) => m.at.map((at, k) => ({ index: m.index, at, k })));
  // The match one was at if it still is one, else the next from there.
  const from = t.spot || { index: (trPlace(t) || { index: 0 }).index, at: 0 };
  const cur = list.findIndex((x) => x.index > from.index || (x.index === from.index && x.at >= from.at));
  const was = Boolean(t.found && t.found.list.length);
  t.found = { ...r, list, q, typed, has: new Set(r.matches.map((m) => m.index)) };
  t.cur = list.length ? Math.max(0, cur) : -1;
  trMarkAll(t);
  trFindInfo(t);
  if (list.length && !(stay && was)) trFindGo(t, t.cur);
}

/** Go to a match, round and round. */
async function trFindGo(t, i) {
  const len = t.found ? t.found.list.length : 0;
  if (!len) return;
  t.cur = (i + len) % len;
  const m = (t.spot = t.found.list[t.cur]);
  trFindInfo(t);
  const body = $("drawer-body");
  const node = () => body.querySelector(`.turn[data-i="${m.index}"]`);
  const hit = () => node().querySelector(`mark.found[data-k="${m.k}"]`);
  if (!node()) trShow(t, m.index, "start");
  if (!node()) return;
  const x = t.data.turns[trPos(t, m.index)];
  if (!hit() && x.clipped && !x.full) {
    // Further into a long message than what came with the conversation.
    try { await trWhole(t, x); unsay("whole"); } catch (e) { toast(L("读取完整内容失败：", "Couldn’t load all of it: ") + e.message, "err", "whole"); }
    if (openTranscript.now !== t || !t.found || t.found.list[t.cur] !== m) return;
    if (!node()) trShow(t, m.index, "start");
    node().replaceWith(trNode(t, trPos(t, m.index)));
  }
  for (const e of body.querySelectorAll("mark.now")) e.classList.remove("now");
  for (const e of node().querySelectorAll(`mark.found[data-k="${m.k}"]`)) e.classList.add("now");
  // Markdown can hide a place from view, like the address of a link: then the message will do.
  const to = hit() || node();
  const y = to.getBoundingClientRect().top - body.getBoundingClientRect().top;
  const room = body.clientHeight;
  if (y < 32 || y > room - 72) body.scrollTop += y - (to === node() ? 16 : room * 0.35);
}

function trFindInfo(t) {
  if ($("drawer-find").hidden) return;
  const f = t.found;
  const none = !f || !f.list.length;
  $("drawer-count").textContent = t.error ? L("查找失败", "Couldn’t search") : !f ? "" : none ? L("没有找到", "No matches") : `${n(t.cur + 1)} / ${n(f.total)}`;
  $("drawer-prev").disabled = $("drawer-next").disabled = none;
  $("drawer-find-notes").replaceChildren(...[
    t.error ? h("p", { class: "drawer-note" }, t.error) : null,
    f && f.hidden
      ? h("p", { class: "drawer-note" }, L(`没有显示的工具消息里有 ${n(f.hidden)} 处。`, `${n(f.hidden)} in tool messages that aren't shown.`),
          h("button", { type: "button", class: "btn quiet sm", onclick: () => { trLoad(t, true, trPlace(t)); $("drawer-q").focus({ preventScroll: true }); } }, L("显示工具消息", "Show tool messages")))
      : null,
    f && f.cut ? h("p", { class: "drawer-note quiet" }, L(`有 ${n(f.cut)} 条消息太长，只查找了开头的部分。`, `${enPl(f.cut, "message")} too long to keep in full: only the beginning was searched.`)) : null,
  ].filter(Boolean));
}

// ---- What the user asked, to go there
function trAskedClose() {
  $("drawer-asked").hidden = true;
  $("drawer-asked").replaceChildren();
  const b = $("drawer-asked-open");
  if (b) b.setAttribute("aria-expanded", "false");
}

/** Messages in the user's place that a tool wrote. `is_automatic` in transcript.rs goes by the same. */
const notAsked = (text) => /^\s*(?:<task-notification>|This session is being continued from a previous conversation|<codex_internal_context)/.test(text);

function trAsked(t) {
  const box = $("drawer-asked");
  if (!box.hidden) { trAskedClose(); return; }
  if (!$("drawer-find").hidden) trFindClose(t);
  const asked = t.data.turns.filter((x) => x.role === "user" && !notAsked(x.text));
  const at = (trPlace(t) || { index: 0 }).index;
  const here = asked.filter((x) => x.index <= at).pop();
  box.setAttribute("aria-label", L("提问列表", "Your questions"));
  box.replaceChildren(asked.length
    ? h("ol", {}, asked.map((x) => h("li", {}, h("button", {
        type: "button",
        "aria-current": x === here ? "true" : null,
        onclick: () => { trAskedClose(); trShow(t, x.index, "start"); $("drawer-body").focus({ preventScroll: true }); },
        onkeydown: (e) => {
          const li = e.key === "ArrowDown" ? e.currentTarget.parentElement.nextElementSibling : e.key === "ArrowUp" ? e.currentTarget.parentElement.previousElementSibling : null;
          if (li) { e.preventDefault(); li.firstElementChild.focus(); }
        },
      }, h("span", { class: "no", "aria-hidden": "true" }, n(x.turn)), h("span", { class: "msg-text" }, plainMd(x.text.slice(0, 600)).slice(0, 200))))))
    : h("p", { class: "drawer-note" }, L("这个对话里没有你的提问。", "You asked nothing in this conversation.")));
  box.hidden = false;
  $("drawer-asked-open").setAttribute("aria-expanded", "true");
  const go = box.querySelector("[aria-current]") || box.querySelector("button");
  if (go) { go.focus({ preventScroll: true }); box.scrollTop = go.offsetTop - box.clientHeight / 3; }
}

/** Show the stretch around a message: with its top `top` px below the edge, from its "start", or (null) where the match is easy to read. */
function trShow(t, index, top) {
  const body = $("drawer-body");
  const i = trPos(t, index);
  t.lo = Math.max(0, trStep(t, i - 1, -1) + 1);
  t.hi = trStep(t, i, 1);
  const nodes = [];
  for (let k = t.lo; k < t.hi; k++) nodes.push(trNode(t, k));
  body.replaceChildren(...nodes);
  const node = nodes[i - t.lo];
  const y = (el) => el.getBoundingClientRect().top - body.getBoundingClientRect().top;
  if (typeof top === "number") {
    body.scrollTop += y(node) - top;
  } else {
    const marks = top === null ? [...node.querySelectorAll("mark")] : [];
    let first = null;
    if (marks.length) {
      const text = t.data.turns[i].text;
      const pos = Math.max(0, text.indexOf(trNeedle(t)));
      const spot = bestSpot(t.passage, t.find, 300);
      const line = spot ? spot.a - (t.passage.lastIndexOf("\n", spot.a - 1) + 1) : 0;
      first = marks[Math.min(marks.length - 1, t.find(text.slice(0, pos + line)).length)];
    }
    // The start of the message, unless the match would then be out of sight.
    const room = body.clientHeight;
    if (first && y(first) - y(node) > room * 0.6) body.scrollTop += y(first) - room * 0.35;
    else if (i === 0) body.scrollTop = 0;
    else body.scrollTop += y(node) - 16;
  }
  trScroll(t);
  trInfo(t);
}

/** What is at the top now, to come back to after a change: the message asked for if it is in view. */
function trPlace(t) {
  if (!t.data) return null;
  const body = $("drawer-body");
  const edge = body.getBoundingClientRect();
  const nodes = [...body.querySelectorAll(".turn")];
  const inView = (x) => { const b = x.getBoundingClientRect(); return b.bottom > edge.top + 8 && b.top < edge.bottom - 8; };
  const node = nodes.find((x) => Number(x.dataset.i) === t.at && inView(x)) || nodes.find(inView);
  return node ? { index: Number(node.dataset.i), top: node.getBoundingClientRect().top - edge.top } : null;
}

/** Near an end of the stretch: add more there. What is in view doesn't move. */
function trScroll(t) {
  if (openTranscript.now !== t || !t.data) return;
  const body = $("drawer-body");
  const NEAR = 800;
  const change = (keep, f) => {
    const y = keep.getBoundingClientRect().top;
    f();
    body.scrollTop += keep.getBoundingClientRect().top - y;
  };
  for (let guard = 0; guard < 20; guard++) {
    if (t.lo > 0 && body.scrollTop < NEAR) {
      const lo = Math.max(0, trStep(t, t.lo - 1, -1) + 1);
      const nodes = [];
      for (let k = lo; k < t.lo; k++) nodes.push(trNode(t, k));
      change(body.firstElementChild, () => body.prepend(...nodes));
      t.lo = lo;
      while (t.hi - t.lo > TR_KEEP && body.lastElementChild.getBoundingClientRect().top > body.getBoundingClientRect().bottom + 2 * NEAR) { body.lastElementChild.remove(); t.hi--; }
    } else if (t.hi < t.data.turns.length && body.scrollHeight - body.scrollTop - body.clientHeight < NEAR) {
      const hi = trStep(t, t.hi, 1);
      const nodes = [];
      for (let k = t.hi; k < hi; k++) nodes.push(trNode(t, k));
      body.append(...nodes);
      t.hi = hi;
      const top = body.getBoundingClientRect().top;
      const drop = [];
      for (const x of body.children) if (t.hi - t.lo - drop.length > TR_KEEP && x.getBoundingClientRect().bottom < top - 2 * NEAR) drop.push(x); else break;
      if (drop.length) change(body.children[drop.length], () => drop.forEach((x) => x.remove()));
      t.lo += drop.length;
    } else break;
  }
}

/** The lines above the conversation: how long it is, what isn't shown, where to go. */
function trInfo(t) {
  const d = t.data;
  const info = $("drawer-info");
  const f = info.contains(document.activeElement) ? document.activeElement.dataset.f : null;
  const note = (...kids) => h("p", { class: "drawer-note" }, kids);
  const problem = t.problem ? h("p", { class: "drawer-note bad", role: "alert" }, L("恢复失败：", "Couldn’t restore: "), t.problem) : null;
  const notes = t.notes.map((x) => note(x));
  if (!d) { info.replaceChildren(...[problem, ...notes].filter(Boolean)); return; }
  const toolsN = t.tools ? d.turns.filter((x) => x.role === "tool").length : d.messages_total - d.turns.length;
  const button = (id, label, attrs) => h("button", { type: "button", class: "btn quiet sm", "data-f": id, ...attrs }, label);
  const jump = (id, label, go) => button(id, label, { onclick: () => { go(); $("drawer-body").focus({ preventScroll: true }); } });
  const last = d.turns.length ? d.turns[d.turns.length - 1].index : 0;
  const long = d.turns.length > TR_STEP;
  const toEnd = () => { trShow(t, last, "start"); const b = $("drawer-body"); b.scrollTop = b.scrollHeight; };
  const goto = t.at !== null && !t.missing;
  const targetHidden = goto && !d.turns.some((x) => x.index === t.at);
  info.replaceChildren(...[
    h("div", { class: "drawer-facts" },
      h("span", {}, [
        L(`${n(d.messages_total)} 条消息`, enPl(d.messages_total, "message")),
        L(`${n(d.turns_total)} 轮`, enPl(d.turns_total, "turn")),
      ].join(" · ")),
      h("div", { class: "drawer-go" },
        goto && !targetHidden ? jump("drawer-back", L(`回到 #${n(t.at + 1)}`, `Back to #${n(t.at + 1)}`), () => trShow(t, t.at, null)) : null,
        long ? jump("drawer-start", L("开头", "Start"), () => trShow(t, 0, "start")) : null,
        long ? jump("drawer-end", L("末尾", "End"), toEnd) : null,
        toolsN ? h("label", { class: "check" }, h("input", { type: "checkbox", id: "drawer-tools", "data-f": "drawer-tools", checked: t.tools, onchange: (e) => trLoad(t, e.target.checked, trPlace(t)) }), L(`显示工具消息（${n(toolsN)}）`, `Tool messages (${n(toolsN)})`)) : null,
        button("drawer-find-open", L("查找", "Find"), { onclick: () => trFindOpen(t) }),
        button("drawer-asked-open", L("提问列表", "Your questions"), { id: "drawer-asked-open", "aria-expanded": String(!$("drawer-asked").hidden), "aria-controls": "drawer-asked", onclick: () => trAsked(t) }))),
    problem,
    t.switched ? note(L("定位到的是一条工具消息，已打开「显示工具消息」。", "This is a tool message, so “Tool messages” was turned on.")) : null,
    d.continues_from
      ? note(L("前面的内容在另一个会话里，这里接着往下聊：", "Continues from "), jump("drawer-from", d.continues_from.title || untitled(), () => openTranscript(d.continues_from)))
      : null,
    ...notes,
    targetHidden
      ? note(L(`定位的第 ${n(t.at + 1)} 条是工具消息，现在没有显示。`, `Message ${n(t.at + 1)} is a tool message and hidden now.`),
          jump("drawer-show-it", L("显示它", "Show it"), () => trLoad(t, true, null)))
      : null,
    d.masked && d.turns.some((x) => x.text.includes("***")) ? h("p", { class: "drawer-note quiet" }, L("密码和密钥已用 *** 遮盖。", "Passwords and keys are shown as ***.")) : null,
  ].filter(Boolean));
  if (f) focusIn("drawer-info", f);
}

function closeDrawer() {
  const dr = $("drawer");
  if (dr.hidden || dr.classList.contains("closing")) return;
  dr.classList.add("closing");
  closeMore();
  trEnd(openTranscript.now);
  openTranscript.now = null;
  closeDrawer.timer = setTimeout(() => { dr.hidden = true; dr.classList.remove("closing"); $("drawer-body").replaceChildren(); }, 150);
  // Back to the button it was opened with, which may have been painted anew.
  const back = openTranscript.back;
  const f = back && back.dataset && back.dataset.f;
  const again = back && document.contains(back) ? back : f && [...document.querySelectorAll("[data-f]")].find((x) => x.dataset.f === f);
  if (again) again.focus({ preventScroll: true });
}

/** Tab stays in the drawer while it is open. */
function drawerTab(e) {
  if (e.key !== "Tab" || S.dlg) return;
  const all = [...$("drawer-panel").querySelectorAll("button:not([disabled]), input:not([disabled]), a[href], [tabindex='0']")].filter((x) => x.offsetParent);
  const i = all.indexOf(document.activeElement);
  if (!all.length || (i > 0 && i < all.length - 1) || (i === 0 && !e.shiftKey) || (i === all.length - 1 && e.shiftKey && i > 0)) return;
  e.preventDefault();
  all[e.shiftKey ? all.length - 1 : 0].focus();
}

// --------------------------------------------------------------- Settings
function settings() {
  const c = S.settings;
  if (!c) return [waiting(L("加载中…", "Loading…"))];
  const group = (label, rows) => [h("span", { class: "label" }, label), h("section", { class: "card" }, rows)];
  return [
    requestsBanner(),
    archiveRunHost(),
    unreadNotices(c.unread),
    cleanupGap(c.claude_cleanup),
    group(L("归档", "Archiving"), archivingRows(c)),
    group(L("备份与同步", "Backup and sync"), backupRows(c)),
    searchSection(),
    h("span", { class: "label" }, L("AI 工具（MCP）", "AI tools (MCP)")),
    mcpCard(),
    group(L("通用", "General"), generalRows(c)),
    h("section", { class: "card" }, fold("adv", L("高级", "Advanced"), L("历史版本、压缩、校验和文件夹", "Versions, compression, verification, and folders"), advancedRows(c))),
  ].flat();
}

/** A line of Settings. A switch or a list on the right has no text of its own, so it gets the title. */
function settingsRow(title, sub, right) {
  if (right instanceof Element && right.matches(".switch, select") && typeof title === "string") right.setAttribute("aria-label", title);
  return h("div", { class: "row" },
    h("span", { class: "grow" },
      h("span", { class: "t" }, title),
      sub ? (sub instanceof Node ? sub : h("span", { class: "sub wrap" }, sub)) : null),
    right);
}

/** With ids: the focus stays where it was when the page is painted again. */
const settingsSwitch = (key, on, attrs) => h("button", {
  type: "button",
  role: "switch",
  id: `set-${key}`,
  "aria-checked": String(Boolean(on)),
  class: "switch" + (on ? " on" : ""),
  onclick: () => setKey(key, on ? "off" : "on"),
  ...attrs,
}, h("span"));

const settingsPick = (id, key, value, options, asNumber) => h("select", {
  class: "pick",
  id: `pick-${id}`,
  onchange: (e) => setKey(key, asNumber ? Number(e.target.value) : e.target.value),
}, options.map(([v, l]) => h("option", { value: v, selected: String(v) === String(value) }, l)));

/** A part of Settings that is folded away. What is open is in S.folds: the page is painted anew now and then. */
const fold = (key, title, sub, body) => h("details", { class: "fold", open: S.folds[key], ontoggle: (e) => { S.folds[key] = e.currentTarget.open; } },
  h("summary", { class: "row click", id: `fold-${key}` },
    h("span", { class: "grow" },
      h("span", { class: "t" }, title),
      h("span", { class: "sub wrap" }, sub)),
    chev()),
  h("div", { class: "fold-body" }, body));

/** A title with a dot before it: something is waiting for the user, or how it is going. */
const dotted = (tone, title) => h("span", { class: "with-dot" }, h("span", { class: "dot " + tone }), title);

function archivingRows(c) {
  const on = !c.onboarding_needed && Number(c.auto_archive_days) > 0;
  const oldDays = String(c.auto_archive_days || c.old_after_days || 30);
  const names = c.destinations.map((d) => d.name);
  const moves = c.effective_put_away_mode === "move";
  const keep = moves
    ? names.length > 1
      ? L(`副本都加密保存在${quoted(names, "and")}，本机不保留。恢复时需要连接其中一个。`, `The only copies are in ${quoted(names, "and")}, encrypted. None stays on this computer, and restoring needs one of these locations.`)
      : L(`唯一的副本加密保存在${quoted(names, "and")}，本机不保留。恢复时需要连接它。`, `The only copy is in ${quoted(names, "and")}, encrypted. None stays on this computer, and restoring needs that location.`)
    : c.put_away_mode !== "local"
      ? L("还没有备份位置，归档的会话留在本机。添加之后，新归档的会话只保存到那里。", "No backup location yet, so archived sessions stay here. Once you add one, newly archived ones are kept only there.")
      : names.length
        ? L("本机保留一份加密的压缩副本，不连接备份位置也能恢复。", "An encrypted, compressed copy stays here, so you can restore without the backup location.")
        : L("还没有备份位置，归档的会话只有本机这一份加密的压缩副本。", "No backup location yet, so the only copy is the encrypted, compressed one here.");
  const earlier = (S.ov && S.ov.archived) || 0;
  // All it still waits for. "Are archived automatically" would be untrue until then.
  const runs = c.scheduler && c.scheduler.running;
  const bad = moves ? failing() : [];
  const waits = [
    c.recovery_key_saved ? "" : L("保存恢复密钥", "your recovery key is saved"),
    c.paused
      ? runs ? L("让 hibernut 继续运行", "hibernut is resumed") : L("让 hibernut 在后台继续运行", "hibernut is resumed and running in the background")
      : runs ? "" : L("让 hibernut 在后台运行", "hibernut is running in the background"),
    bad.length ? L(`让${quoted(bad, "and")}能够同步`, `${quoted(bad, "and")} can be synced`) : "",
  ].filter(Boolean);
  const auto = waits.length
    ? L(`要先${waits.join("、")}，超过 ${oldDays} 天未修改的会话才会自动归档。归档后仍可搜索和恢复。`, `Once ${waits.length > 2 ? `${waits.slice(0, -1).join(", ")}, and ${waits[waits.length - 1]}` : waits.join(" and ")}, sessions not modified for ${oldDays}+ days are archived automatically. You can still search and restore them.`)
    : L(`超过 ${oldDays} 天未修改的会话会自动归档，归档后仍可搜索和恢复。`, `Sessions not modified for ${oldDays}+ days are archived automatically. You can still search and restore them.`);
  return [
    settingsRow(
      L("自动归档旧会话", "Auto-archive old sessions"),
      c.onboarding_needed
        ? L("还没有选择。选好之前不会自动归档。", "Not chosen yet. Nothing is archived automatically until you do.")
        : !on
          ? L("已关闭，只在你手动操作时归档。", "Off. Sessions are archived only when you do it.")
          : auto,
      settingsSwitch("auto_archive_days", on, { onclick: () => setKey("auto_archive_days", on ? null : Number(oldDays)) }),
    ),
    settingsRow(
      L("多久算旧", "What counts as old"),
      AGE_RULE() + L("刚修改过的会话，以及在 Claude Code 里打开着的会话，不会归档。", " Sessions modified just now, or open in Claude Code, are not archived."),
      settingsPick("age", on ? "auto_archive_days" : "old_after_days", oldDays,
        [...new Set(["7", "14", "30", "90", oldDays])].sort((a, b) => a - b).map((d) => [d, L(`${d} 天未修改`, `${d} days`)]), true),
    ),
    settingsRow(
      L("归档保存在", "Keep archived sessions"),
      keep + L("更改只影响之后归档的会话。", " Changing this only affects sessions archived from now on."),
      settingsPick("keep", "put_away_mode", c.put_away_mode === "local" ? "local" : "auto", [
        ["auto", L("仅备份位置", "Only in the backup location")],
        ["local", L("本机也保留一份", "Also on this computer")],
      ]),
    ),
    moves && earlier > 0
      ? settingsRow(
          L("之前归档在本机的会话", "Sessions archived here earlier"),
          L(`还有 ${n(earlier)} 个压缩在本机。可以把它们也移动到${quoted(names, "and")}。`, `${sessionsN(earlier)} ${earlier === 1 ? "is" : "are"} still compressed on this computer. You can move ${earlier === 1 ? "it" : "them"} to ${quoted(names, "and")} too.`),
          h("button", { type: "button", class: "btn ghost sm", id: "move-out-now", ...jobWaits(), onclick: () => putAwayOldNow(true) }, L("挑选并移动…", "Review and move…")),
        )
      : null,
    schedulerRow(c),
  ];
}

/** What automatic backup does right now. "Every ten minutes" would be untrue while it can't. */
function autoBackupText(c) {
  const every = Math.max(1, Number(c.backup_interval_min));
  if (!c.destinations.length) {
    return c.auto_backup && !c.paused
      ? L("添加备份位置后自动开启。", "Turns on once you add a backup location.")
      : L("需要先添加备份位置。", "Needs a backup location first.");
  }
  if (c.paused) return L("hibernut 已暂停。打开这里会继续运行。", "hibernut is paused. Turning this on resumes it.");
  if (!c.auto_backup) return L("已关闭，可以在概览里手动备份。", "Off. You can back up by hand from Overview.");
  if (!(c.scheduler && c.scheduler.running)) return L("已开启，但要等 hibernut 在后台运行时才会备份。", "On, but only while hibernut runs in the background, and it isn’t running now.");
  return L(`每 ${n(every)} 分钟备份有变化的会话，并同步到备份位置。`, `Every ${every === 1 ? "minute" : `${n(every)} minutes`}, backs up sessions that changed and syncs them.`);
}

function backupRows(c) {
  const any = c.destinations.length > 0;
  const unsaved = !c.recovery_key_saved;
  const places = c.destinations.map((d) => {
    const st = (S.ov && S.ov.destinations && S.ov.destinations.find((x) => x.name === d.name)) || {};
    const where = d.type === "folder" ? tilde(d.path) : d.type === "webdav" ? d.endpoint : d.type === "s3" ? `${d.endpoint} / ${d.bucket}` : "Google Drive";
    const last = st.last_sync ? L(`上次同步：${ago(st.last_sync)}`, `Last synced ${ago(st.last_sync)}`) : L("还没有同步过。", "Not synced yet.");
    return settingsRow(
      st.error ? dotted("orange", d.name) : d.name,
      h("span", { class: "sub wrap" }, where, h("br"), last,
        st.error ? [h("br"), h("span", { class: "danger-text selectable" }, L("同步失败：", "Couldn’t sync: "), st.error)] : null),
      h("span", { class: "actions" },
        h("button", { type: "button", class: "btn ghost sm", "data-f": "sync:" + d.name, ...jobWaits(), onclick: () => syncNow() }, st.error ? L("重试", "Try again") : L("同步", "Sync")),
        h("button", { type: "button", class: "btn ghost sm", "data-f": "remove:" + d.name, onclick: () => removeDest(d.name) }, L("移除…", "Remove…"))),
    );
  });
  return [
    places,
    settingsRow(
      any ? L("添加其他备份位置", "Add another backup location") : L("添加备份位置", "Add a backup location"),
      L("移动硬盘、NAS、文件夹、WebDAV 或对象存储（S3 / R2 / OSS / COS）。", "An external drive, NAS, folder, WebDAV, or S3-compatible storage.")
        // The form says it itself.
        + (S.addDest ? "" : L("会话先在本机加密，再存过去。", " Sessions are encrypted here before anything is sent.")),
      // The one blue button of the page is for the key, as long as that isn't saved.
      S.addDest ? null : h("button", { type: "button", class: any || unsaved ? "btn ghost sm" : "btn sm", id: "add-dest", onclick: () => { S.addDest = "folder"; paint(); } }, L("添加…", "Add…")),
    ),
    S.addDest ? destForm() : null,
    settingsRow(
      L("自动备份", "Automatic backup"),
      autoBackupText(c),
      autoToggle(c),
    ),
    any || S.passSet
      ? settingsRow(
          L("备份密码", "Backup passphrase"),
          S.passSet === false
            ? L("还没有设置。没有它，在其他电脑上只能用恢复密钥打开这些备份。", "Not set. Without it, only the recovery key opens these backups on another computer.")
            : any
              ? L("在其他电脑上打开这些备份时，输入它就可以。", "Enter it on another computer to open these backups there.")
              : L("之后添加的备份位置会使用它。", "Backup locations you add later will use it."),
          h("button", { type: "button", class: "btn ghost sm", id: "change-passphrase", onclick: changePassphrase }, S.passSet === false ? L("设置…", "Set…") : L("更改…", "Change…")),
        )
      : null,
    settingsRow(
      unsaved ? dotted("orange", L("恢复密钥", "Recovery key")) : L("恢复密钥", "Recovery key"),
      unsaved
        ? L("还没有确认保存。保存之前不会归档任何会话。", "Not confirmed as saved yet. Nothing is archived before that.")
        : L("能在任何电脑上打开你的加密备份，忘了备份密码也行。", "Opens your encrypted backups on any computer, even without the backup passphrase."),
      h("button", { type: "button", class: unsaved && !S.addDest ? "btn sm" : "btn ghost sm", id: "show-key", onclick: () => recoveryKeyDialog() }, unsaved ? L("保存…", "Save…") : L("查看…", "Show…")),
    ),
    S.devices.length > 1 ? computersRow() : null,
  ];
}

/** Who else uses these backups, and what they get to see. */
function computersRow() {
  const os = { macos: "macOS", windows: "Windows", linux: "Linux" };
  return h("div", { class: "row stack" },
    h("span", { class: "grow" },
      h("span", { class: "t" }, L("共用这些备份的电脑", "Computers that share these backups")),
      h("span", { class: "sub wrap" }, L("会话、搜索索引和电脑名称会在它们之间同步。AI 工具的登录信息和设置不会。", "Sessions, the search index, and the computers’ names are synced between them. Sign-ins and settings of your AI tools are not."))),
    h("dl", { class: "about" }, S.devices.map((d) => [
      h("dt", {}, d.me ? L(`${d.name}（本机）`, `${d.name} (this computer)`) : d.name),
      h("dd", {}, [os[d.os] || d.os, sessionsN(d.sessions), L(`上次备份：${ago(d.updated)}`, `Last backed up ${ago(d.updated)}`)].filter(Boolean).join(" · "))])));
}

function generalRows(c) {
  const up = S.update || {};
  return [
    settingsRow(
      L("界面语言", "Language"),
      null,
      settingsPick("language", "language", /^zh/i.test(c.language) ? "zh" : /^en/i.test(c.language) ? "en" : "auto", [
        ["auto", L("跟随系统", "System")],
        ["zh", "简体中文"],
        ["en", "English"],
      ]),
    ),
    h("div", { class: "row stack" },
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("管理哪些工具的会话", "Tools whose sessions are managed")),
        h("span", { class: "sub wrap" }, L("关闭后，不再查找和备份这个工具的新内容。已经备份或归档的内容会保留。", "When one is off, hibernut stops looking for its sessions and backing them up. What is backed up or archived already stays."))),
      h("div", { class: "tool-switches" }, Object.keys(AG).map((id) => h("span", { class: "tool-switch" },
        brandSvg(id, 15), AG[id].name, settingsSwitch(`agent.${id}`, c.agents[id], { "aria-label": L(`管理 ${AG[id].name} 的会话`, `Manage ${AG[id].name} sessions`) }))))),
    settingsRow(
      L("自动检查更新", "Check for updates"),
      L("每天向 GitHub 查询一次新版本，不会发送会话内容。", "Asks GitHub once a day for a new version. Nothing about your sessions is sent."),
      settingsSwitch("check-updates", c.check_updates !== false),
    ),
    settingsRow(
      L("当前版本", "Version"),
      h("span", { class: "sub wrap" },
        up.available
          ? L(`当前是 ${up.current}，可以更新到 ${up.latest}。`, `This is ${up.current}. ${up.latest} is available.`)
          : up.checked
            ? L(`${up.current} 是最新版本，${ago(up.checked)}检查过。`, `${up.current} is the latest version. Checked ${ago(up.checked)}.`)
            : up.current || "",
        up.available && up.url ? [" ", h("a", { class: "link", style: "padding:0", href: up.url, target: "_blank" }, L("更新日志", "Release notes"))] : null),
      up.available
        ? h("button", { type: "button", class: "btn ghost sm", id: "update-now", disabled: !!(S.job && S.job.running), onclick: openUpdate }, L(`更新到 ${up.latest}…`, `Update to ${up.latest}…`))
        : h("button", { type: "button", class: "btn ghost sm", id: "update-check", disabled: !!S.checkingUpdate, onclick: checkUpdate }, S.checkingUpdate ? L("检查中…", "Checking…") : L("检查更新", "Check now")),
    ),
  ];
}

function advancedRows(c) {
  const roots = (c.roots || []).filter((x) => x.exists);
  const level = c.compression_level <= 3 ? "fast" : c.compression_level >= 15 ? "max" : "balanced";
  const { daily, weekly, monthly } = c.retention;
  const kept = `${daily},${weekly},${monthly}`;
  const plans = [["7,4,3", L("约 3 个月", "About 3 months")], ["7,4,12", L("约 1 年", "About a year")], ["14,8,24", L("约 2 年", "About 2 years")]];
  return [
    settingsRow(
      L("历史版本保留多久", "How long versions are kept"),
      L(`每个会话至少保留近 ${n(daily)} 天每天、近 ${n(weekly)} 周每周、近 ${n(monthly)} 个月每月最新的一份。当前的版本始终保留。`,
        `Each session keeps at least the newest version of each day for ${enPl(daily, "day")}, of each week for ${enPl(weekly, "week")}, and of each month for ${enPl(monthly, "month")}. The current version always stays.`),
      settingsPick("retention", "retention", kept, plans.some(([v]) => v === kept) ? plans : [...plans, [kept, L("自定义", "Custom")]]),
    ),
    settingsRow(
      L("清理历史版本", "Clean up versions"),
      L("立即删除上面的规则不要求保留的版本，包括今天较早的版本，腾出空间。删除后不能恢复。", "Deletes the versions that the rule above doesn’t keep, including earlier ones from today, to free up space. This can’t be undone."),
      h("button", {
        type: "button",
        class: "btn ghost sm",
        id: "prune-now",
        onclick: () => runJob("/api/prune", {}, (j) => {
          // Versions can go without freeing anything yet: others may use the same data.
          const { versions_removed: gone = 0, bytes_freed: freed = 0 } = j.result || {};
          toast(j.error ? L("清理失败：", "Couldn’t clean up: ") + j.error : [
            gone ? L(`已删除 ${n(gone)} 个历史版本`, `Deleted ${enPl(gone, "version")}`) : "",
            freed ? L(`${gone ? "" : "已"}腾出 ${bytes(freed)}`, `${gone ? "freed" : "Freed"} ${bytes(freed)}`) : "",
          ].filter(Boolean).join(L("，", ", ")) || L("没有可以清理的历史版本", "No versions to clean up"), j.error ? "err" : "ok", "prune");
        }, { failed: L("清理失败：", "Couldn’t clean up: "), about: "prune" }),
      }, L("清理", "Clean up")),
    ),
    settingsRow(
      L("压缩强度", "Compression"),
      L("越高越省空间，备份也越慢。只影响之后的备份。", "Higher saves more space and takes longer. Only affects backups made from now on."),
      settingsPick("compression", "compression", level, [["fast", L("快速", "Fast")], ["balanced", L("均衡", "Balanced")], ["max", L("最高", "Strongest")]]),
    ),
    settingsRow(
      L("校验备份", "Verify backups"),
      L("把保存的每个版本解密一遍，确认内容完好。", "Decrypts every saved version to make sure its content is intact."),
      h("button", { type: "button", class: "btn ghost sm", id: "verify-now", onclick: () => runJob("/api/verify", {}, verified, { failed: L("校验失败：", "Couldn’t verify: "), about: "verify" }) }, L("校验", "Verify")),
    ),
    settingsRow(
      L("会话文件夹", "Session folders"),
      roots.length
        ? h("div", { class: "paths" }, roots.flatMap((x) => [h("span", { class: "k" }, rootLabel(x)), h("span", { class: "p mono", "data-tip": x.path }, tilde(x.path))]))
        : L("还没有找到 AI 工具的会话文件夹。", "No session folders of AI tools found yet."),
      null,
    ),
    settingsRow(
      L("数据文件夹", "Data folder"),
      h("span", { class: "sub mono", "data-tip": c.paths && c.paths.data }, tilde(c.paths && c.paths.data)),
      h("button", { type: "button", class: "btn ghost sm", id: "open-data", onclick: () => reveal("data") }, L("打开", "Open")),
    ),
  ];
}

// ---- Settings: search, and AI tools (MCP)
/** Sentences end with a period here; the same words stand alone elsewhere. */
const sentence = (t) => (t && !/[。.!?…]$/.test(t) ? t + L("。", ".") : t);

/** The rows of "Search"; painted again by paintSemantic() while something goes on. */
function searchRows() {
  const v = semanticView();
  if (!v) return [waiting(L("加载中…", "Loading…"))];
  const p = semanticParts(v);
  const st = S.semantic.status;
  // Getting the model has a row of its own.
  const model = v.kind === "download" || v.kind === "no-model";
  const id = String(st.model_id || "");
  const name = st.test_embedder ? L("测试用模型", "Test model")
    : !id || id.includes("granite-embedding-107m") ? L("Granite 107M 多语言", "Granite 107M multilingual")
      : id.includes("bge-small-zh") ? "BGE Small ZH"
        : id.includes("multilingual-e5-small") ? "Multilingual E5 Small"
          : st.model_name || id;
  const stack = (title, parts, right) => h("div", { class: "row" },
    h("span", { class: "grow" },
      h("span", { class: "t" }, title),
      h("span", { class: "sub wrap" }, sentence(parts.text)),
      semanticProgress(parts),
      parts.note ? h("span", { class: "sub wrap" }, parts.note) : null,
      parts.warn ? h("span", { class: "sub wrap" + (parts.bad ? " bad" : "") }, sentence(parts.warn)) : null),
    right);
  const textOnly = v.kind === "download"
    ? { text: semanticParts({ ...v, kind: "no-model" }).text }
    : { text: p.text, warn: v.failedDownload ? "" : p.warn, bad: p.bad };
  return [
    stack(L("可以搜索的会话", "What can be searched"), model ? textOnly : p, model ? null : semanticButton(p, "btn ghost sm")),
    model
      ? stack(L("语义搜索", "Semantic search"),
          v.kind === "download" ? p : { text: L("还没启用，全文搜索不需要它就能用。", "Not enabled. Full-text search works without it."), note: p.note, warn: v.failedDownload ? p.warn : "", bad: p.bad },
          semanticButton(p, "btn ghost sm"))
      : settingsRow(L("语义搜索", "Semantic search"),
          v.modelReady
            ? L(`模型已在这台电脑上（${[name, v.modelSize].filter(Boolean).join("，")}），搜索时不联网。`, `The model is on this computer (${[name, v.modelSize].filter(Boolean).join(", ")}). Searching works offline.`)
            : L("所有会话读取完后可以启用。", "Can be enabled once all sessions are read."),
          v.modelReady ? h("span", { class: "value good" }, L("已启用", "On")) : null),
    settingsRow(
      L("重建搜索索引", "Rebuild the search index"),
      L("重新读取所有会话。会话和备份不受影响，但完成之前会搜不全。", "Reads every conversation again. Sessions and backups stay as they are, but searches are incomplete until it is done."),
      h("button", { type: "button", class: "btn ghost sm", "data-f": "rebuild", disabled: v.jobOn, onclick: confirmRebuild }, L("重建…", "Rebuild…")),
    ),
  ];
}

function searchSection() {
  return [h("span", { class: "label" }, L("搜索", "Search")), h("section", { class: "card", id: "settings-search" }, searchRows())];
}

async function loadMcpInfo() {
  S.mcp = { loading: true };
  try { S.mcp = await api("/api/mcp/info"); } catch (e) { S.mcp = { error: e.message }; }
  if (!$("settings-mcp")) return;
  $("settings-mcp").replaceWith(mcpCard());
  refocus();
}

/** What each MCP tool does, in the order the server lists them. One it doesn't know is shown by name. */
const MCP_TOOLS = () => ({
  recall_sessions: L("按问题或关键词找出对话片段", "Finds passages by question or keyword"),
  search_sessions: L("按关键词列出会话", "Lists sessions by keyword"),
  read_session: L("读一个会话的对话", "Reads one conversation"),
  session_stats: L("看会话数量、占用空间和备份情况", "Shows session counts, disk use and backups"),
  restore_session: L("恢复一个会话", "Restores a session"),
  archive_sessions: L("归档旧会话或指定的会话", "Archives old or chosen sessions"),
  check_request: L("看你是否允许了请求", "Checks whether you allowed a request"),
});

function mcpCard() {
  if (!S.mcp) loadMcpInfo();
  const i = S.mcp;
  const ai = S.settings.ai || {};
  const add = (id) => h("button", {
    type: "button",
    class: "btn ghost sm",
    "data-f": "mcp:" + id,
    onclick: async (e) => {
      const b = e.currentTarget;
      b.disabled = true;
      await mcpInstall([id]);
      b.disabled = false;
      refocus();
    },
  }, brandSvg(id, 13), AG[id].name);
  const list = (asks) => h("dl", { class: "mcp-tools" }, i.tools.filter((t) => t.asks_first === asks).map((t) => [h("dt", { class: "mono" }, t.name), h("dd", {}, MCP_TOOLS()[t.name] || "")]));
  const text = (...kids) => h("p", { class: "fold-text" }, kids);
  // Both folds show what the server says of itself.
  const loaded = (make) => (i.loading
    ? waiting(L("加载中…", "Loading…"))
    : i.error
      ? [text(L("加载失败：", "Couldn’t load this: "), i.error), h("button", { type: "button", class: "btn ghost sm", "data-f": "mcp-again", onclick: loadMcpInfo }, L("重试", "Try again"))]
      : make());
  return h("section", { class: "card", id: "settings-mcp" },
    settingsRow(
      L("允许 AI 工具使用 hibernut", "Let AI tools use hibernut"),
      L("关闭后，拒绝 AI 工具的所有请求。", "When off, every request from an AI tool is refused."),
      settingsSwitch("ai", ai.enabled)),
    settingsRow(
      L("遮盖密码和密钥", "Mask passwords and keys"),
      L("在这里查看对话，或 AI 工具读取会话时，用 *** 代替认出的密码、API Key 和私钥。搜索结果始终会遮盖。", "Shows *** for the passwords, API keys, and private keys it recognizes when you open a conversation here or an AI tool reads one. Search results are always masked."),
      settingsSwitch("ai-mask", ai.mask_secrets)),
    settingsRow(
      L("添加到 Claude Code 或 Codex", "Add to Claude Code or Codex"),
      L("自动写入配置。之后新开的会话里，AI 就能搜索你以前的对话。", "Writes the configuration for you. In new sessions, the AI can then search your past conversations."),
      h("span", { class: "actions" }, add("claude"), add("codex"))),
    fold("agy", L("添加到 Antigravity", "Add to Antigravity"), L("需要把一段内容粘贴到它的配置文件里。", "You paste a short entry into its configuration file."), loaded(() => [
      text(L("把这段内容放进 ", "Put this in "), h("code", { class: "selectable" }, tilde(i.antigravity.file)),
        L("。如果文件里已经有别的服务，只把 hibernut 这一项加到 mcpServers 里。", ". If the file already lists other servers, only add the hibernut entry to mcpServers.")),
      h("pre", { class: "mcp-json mono selectable", id: "mcp-json", tabindex: "0", "aria-label": L("Antigravity 的 MCP 配置", "MCP configuration for Antigravity") }, i.antigravity.json),
      h("button", { type: "button", class: "btn ghost sm", "data-f": "mcp-copy", onclick: () => copy(i.antigravity.json, L("已复制配置", "Configuration copied")) }, L("复制配置", "Copy configuration")),
      text(L("在 Antigravity 里也能找到这个文件。应用：Plugins → Installed，点 MCP Servers 旁的 Copy Config File Path。IDE：智能体面板顶部「…」→ MCP Servers → Manage MCP Servers → View raw config。", "You can also get to this file from Antigravity. In the app: Plugins → Installed, then Copy Config File Path next to MCP Servers. In the IDE: … at the top of the agent side panel → MCP Servers → Manage MCP Servers → View raw config.")),
    ])),
    fold("tools", L("AI 工具可以做什么", "What AI tools can do"), L("可以搜索和读取会话。归档和恢复要你允许后才执行。", "They can search and read sessions. Archiving and restoring wait until you allow it."), loaded(() => [
      text(L("只读，直接可用：", "These only read, and answer right away:")),
      list(false),
      text(L("会改动会话，先在 hibernut 里问你：", "These change sessions, so hibernut asks you first:")),
      list(true),
    ])));
}

async function confirmRebuild() {
  const yes = await ask({
    title: L("重建搜索索引？", "Rebuild the search index?"),
    body: L("所有会话会重新读取一遍，完成之前会搜不全。会话和备份不受影响。", "Every conversation is read again, and searches are incomplete until that is done. Sessions and backups stay as they are."),
    ok: L("重建", "Rebuild"),
  });
  if (!yes) return;
  const failed = L("重建索引失败：", "Couldn’t rebuild the index: ");
  runJob("/api/semantic/rebuild", {}, (j) => {
    const err = jobError(j);
    if (err) { toast(failed + (err.msg || ""), "err", "semantic"); return; }
    indexingDone(j.result, L("搜索索引已重建", "The search index has been rebuilt"));
  }, { failed, about: "semantic" });
}

async function reveal(what) {
  try { await api("/api/reveal", { body: { what } }); unsay("reveal"); } catch (e) { toast(e.message, "err", "reveal"); }
}

/** What runs in the background, in words. */
function schedulerRow(c) {
  const sc = c.scheduler || {};
  const every = sc.configured_interval_min || c.backup_interval_min;
  const reason = sc.reason;
  const idle = c.auto_archive_days == null && !(c.auto_backup && c.destinations.length);
  // What a location says for itself is in its own row.
  const problem = sc.last_error ? (S.ov ? checkProblem({ ...S.ov, scheduler: sc }) : sc.last_error) : "";
  let state, tone = "gray", act = null;
  if (!sc.running) {
    state = schedulerStart();
    if (!idle) tone = "orange";
  } else if (reason === "paused") {
    state = L("已暂停，不会自动备份或归档。", "Paused. Nothing is backed up or archived automatically.");
    act = h("button", { type: "button", class: "btn ghost sm", id: "sched-resume", onclick: () => setKey("paused", "off") }, L("继续运行", "Resume"));
  } else if (reason === "onboarding") {
    state = L("运行中。还没有选择旧会话怎么处理，所以不会自动归档。", "Running. Old sessions aren’t archived automatically until you choose how to handle them.");
    act = h("button", { type: "button", class: "btn ghost sm", id: "sched-choose", onclick: () => go("home") }, L("去选择", "Choose"));
  } else if (reason === KEY_UNSAVED) {
    state = L("运行中。保存恢复密钥后才会自动归档。", "Running. Auto-archive waits until you have saved your recovery key.");
    tone = "orange";
  } else if (reason === "waiting_for_job") {
    state = L("运行中，正在等另一项任务结束。", "Running, waiting for another task to finish.");
    tone = "";
  } else if (sc.working) {
    state = L("运行中，正在检查。", "Running, checking now.");
    tone = "";
  } else {
    state = idle
      ? L("运行中。自动归档和自动备份都没有开启，所以没有要做的。", "Running. Auto-archive and automatic backup are both off, so there is nothing to do.")
      : L(`运行中，每 ${n(every)} 分钟检查一次。`, `Running, checks every ${enPl(every, "minute")}.`)
        + (reason === "nothing_to_do" ? L("上次检查没有要备份或归档的。", " Nothing to back up or archive last time.") : "");
    tone = idle ? "gray" : problem ? "orange" : "";
  }
  const last = Math.max(sc.last_success || 0, sc.last_error_at || 0);
  const times = idle ? "" : [
    last ? L(`上次检查：${ago(last)}`, `Last checked ${ago(last)}`) : "",
    sc.next_check ? L(`下次：${clock(Math.max(sc.next_check, Date.now()))}`, `Next: ${clock(Math.max(sc.next_check, Date.now()))}`) : "",
  ].filter(Boolean).join(" · ");
  return settingsRow(
    dotted(tone, L("后台运行", "Background")),
    h("span", { class: "sub wrap", id: "sched-state" }, state,
      times ? [h("br"), times] : null,
      problem ? [h("br"), h("span", { class: "danger-text selectable" }, L("上次检查有问题：", "The last check had a problem: "), problem)] : null),
    act,
  );
}

function autoToggle(c) {
  const has = c.destinations.length > 0;
  const on = has && c.auto_backup && !c.paused;
  return settingsSwitch("auto-backup", on, {
    disabled: !has,
    onclick: async () => {
      if (on) return setKey("auto-backup", "off");
      try { if (c.paused) await api("/api/settings", { body: { key: "paused", value: "off" } }); } catch (e) { return toast(L("保存失败：", "Couldn’t save: ") + e.message, "err", "save"); }
      setKey("auto-backup", "on");
    },
  });
}

/** What the full check found. Problems are listed: a mere number leaves people with nothing to go on. */
function verified(j) {
  const bad = (j.result && j.result.problems) || [];
  if (j.error || !bad.length) {
    toast(j.error ? L("校验失败：", "Couldn’t verify: ") + j.error : L(`${n(j.result.snapshots)} 个版本全部完好`, `All ${enPl(j.result.snapshots, "version")} intact`), j.error ? "err" : "ok", "verify");
    return;
  }
  unsay("verify");
  ask({
    title: L(`发现 ${n(bad.length)} 个问题`, `Found ${enPl(bad.length, "problem")}`),
    extra: [
      h("p", {}, L("连不上的备份位置也会算作问题。如果有，先接好它，再校验一次。", "Backup locations that can’t be reached count as problems too. If there is one, connect it and verify again.")),
      h("ul", { class: "plain selectable" }, bad.slice(0, 10).map((x) => h("li", {}, x))),
      bad.length > 10 ? h("p", { class: "muted" }, L(`还有 ${n(bad.length - 10)} 个`, `and ${n(bad.length - 10)} more`)) : null,
    ],
    ok: L("知道了", "Got it"),
    cancel: null,
  });
}

async function checkUpdate() {
  S.checkingUpdate = true;
  paint();
  let bad = "";
  try { S.update = await api("/api/update/check", { body: {} }); } catch (e) { bad = e.message; }
  S.checkingUpdate = false;
  bad ||= (S.update && S.update.error) || "";
  unsay("update");
  if (bad) toast(L("检查更新失败：", "Couldn’t check for updates: ") + bad, "err", "update");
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
  const failed = L("更新失败：", "Couldn’t update: ");
  runJob("/api/update/install", {}, (j) => {
    if (j.error) return toast(failed + j.error, "err", "update");
    const r = j.result || {};
    if (r.kind !== "cli") { S.restarting = r.version; waitForRestart(); }
    else toast(L(`已更新到 ${r.version}，重启后生效`, `Updated to ${r.version}. Restart hibernut to use it.`), "ok", "update");
  }, { failed, about: "update" });
}

async function waitForRestart() {
  if (S.waiting) return;
  S.waiting = true;
  document.body.append(h("div", { class: "restarting" }, spin(), L(`正在打开 hibernut ${S.restarting}…`, `Opening hibernut ${S.restarting}…`)));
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
    unsay("save");
    await refresh();
  } catch (e) {
    toast(L("保存失败：", "Couldn’t save: ") + e.message, "err", "save");
    paint(); // or a list would go on showing what wasn't saved
  }
}

async function removeDest(name) {
  const yes = await ask({
    title: L(`移除备份位置「${name}」？`, `Remove backup location “${name}”?`),
    body: L("备份位置里已有的加密文件不会删除。如果有已归档的会话只存在那里，要先恢复或删除它们才能移除。", "The encrypted files already there are not deleted. If archived sessions exist only there, you have to restore or delete them before you can remove it."),
    ok: L("移除", "Remove"),
    danger: true,
  });
  if (!yes) return;
  try {
    await api("/api/destinations/" + encodeURIComponent(name), { method: "DELETE" });
    unsay("remove:" + name);
  } catch (e) {
    toast(L(`移除「${name}」失败：`, `Couldn’t remove “${name}”: `) + e.message, "err", "remove:" + name);
    refresh();
    return;
  }
  // At once, for when refreshing fails.
  if (S.ov && S.ov.destinations) S.ov.destinations = S.ov.destinations.filter((d) => d.name !== name);
  await refresh();
  // No sync will reach what is there any more, so that is over. What waits for another location isn't.
  if (!failing().length) synced();
}

async function mcpInstall(targets) {
  let r;
  try {
    r = await api("/api/mcp/install", { body: { targets } });
  } catch (e) {
    toast(L("添加失败：", "Couldn’t add it: ") + e.message, "err", "mcp");
    return;
  }
  unsay("mcp");
  const bad = r.results.find((x) => !x.ok);
  if (!bad) {
    toast(r.results.map((x) => x.text).join(L("；", "; ")), "ok", "mcp");
    return;
  }
  const yes = await ask({
    title: L("自动添加失败", "Couldn’t add it automatically"),
    body: bad.text,
    extra: bad.command ? h("pre", { class: "mcp-json mono selectable" }, bad.command) : null,
    ok: bad.command ? L("复制命令", "Copy command") : L("好", "OK"),
    cancel: L("关闭", "Close"),
  });
  if (yes && bad.command) copy(bad.command);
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
  runJob("/api/backup", {}, (j) => backupDone(j, !r.joined), { ...backupFailed(), wait: true });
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
        unsay("folder");
        if (r.path) fill(r.path);
      } catch (e) { toast(e.message, "err", "folder"); }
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
      L("会话先在本机加密，再存过去，那边读不到内容。Google Drive 请在终端添加：", "Sessions are encrypted on this computer before they are stored there, so nobody can read them there. Add Google Drive in a terminal: "),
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
    s ? h("span", { class: "s" }, s) : null);
}

const requestsEn = (v) => `${n(v)} request${v === 1 ? "" : "s"}`;
const hitRate = (s) => (s.input + s.cache_read ? Math.round((s.cache_read / (s.input + s.cache_read)) * 100) + "%" : "—");
const modelLabel = (m) => m || L("未知模型", "Unknown model");
const NO_MODEL = "?";
const short = (t) => {
  const s = String(t || "");
  return s.length > 28 ? s.slice(0, 27) + "…" : s;
};

function bucketLabel(ms, unit, isShort, withYear) {
  const lang = S.lang === "zh" ? "zh-CN" : "en-US";
  const d = new Date(ms);
  if (unit === "hour") {
    const p = (x) => String(x).padStart(2, "0");
    return isShort ? `${p(d.getHours())}:00` : `${p(d.getHours())}:00 – ${p(d.getHours())}:59`;
  }
  if (unit === "month") return d.toLocaleDateString(lang, isShort ? { ...(withYear ? { year: "numeric" } : {}), month: "short" } : { year: "numeric", month: "long" });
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

/** Shows only what was clicked in a table. The list that now names it, and can take it off again, gets the focus. */
function pickOnly(patch, listId) {
  hideTip();
  // The whole page is about something else now: go to its totals. A model narrows only the requests, right here.
  if (!patch.by) $("pane").scrollTop = 0;
  pickUsage(patch);
  if ($(listId)) $(listId).focus({ preventScroll: true });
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
    unsay("usage");
    // Drawing again would close a list someone has open. One that only has the focus, as after
    // a click on a name in a table, isn't open.
    const ae = document.activeElement;
    if (auto && ae && ae.tagName === "SELECT" && ae === lastUsed && $("main").contains(ae) && $("main").querySelector(".usage")) {
      loadUsage.shown = "";
      return;
    }
  } catch (e) {
    if (seq !== loadUsage.seq) return;
    if (u.stale || !u.data) Object.assign(u, { data: null, reqs: null, error: e.message });
    else toast(e.message, "err", "usage");
  }
  u.stale = false;
  if (S.page === "usage") paintUsage(firstNew);
}

function usageProjectSelect() {
  const u = S.use;
  const names = usageProjectNames();
  if (!names.size) return null;
  return h("select", { id: "usage-project", class: "pick", "aria-label": L("项目", "Project"), "data-tip": u.project ? tilde(u.project) : null, onchange: (e) => pickUsage({ project: e.target.value }) },
    h("option", { value: "" }, L("全部项目", "All projects")),
    [...names].map(([p, name]) => h("option", { value: p, selected: u.project === p }, name)));
}

/** Path → name of every project here, and of the chosen one even if nothing of it is. */
function usageProjectNames() {
  const u = S.use;
  const all = u.projects.map((x) => x.project).filter(Boolean);
  if (u.project && !all.includes(u.project)) all.push(u.project);
  return projectLabels(all.map((project) => ({ project })));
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
      usageProjectSelect()),
    h("button", {
      type: "button",
      id: "open-share-card",
      class: "btn ghost",
      onclick: () => openShareModal(usageScope()),
    }, IC.card(), L("生成分享卡…", "Share card…")))];

  if (u.session) {
    out.push(h("section", { class: "card" }, h("div", { class: "free" },
      h("span", { class: "grow" }, h("span", { class: "t clamp" }, L("仅查看会话：", "Filtered to session: "), u.session.title || L("(无标题)", "(untitled)"))),
      h("button", { type: "button", class: "btn ghost", onclick: () => pick({ session: null }) }, L("查看全部会话", "All sessions")))));
  }
  if (!r && u.error) {
    return [...out, h("section", { class: "card" }, h("div", { class: "empty" },
      h("span", { class: "ic bad" }, IC.warn()),
      h("span", { class: "h selectable" }, L("读取用量失败：", "Couldn’t load usage: ") + u.error),
      h("button", { type: "button", id: "usage-retry", class: "btn", onclick: () => pickUsage({ limit: u.limit }) }, L("重试", "Try again"))))];
  }
  if (!r) return [...out, h("section", { class: "card" }, waiting(L("加载中…", "Loading…")))];

  const sc = S.ov && S.ov.scanning;
  if (!r.ready) {
    const done = sc && sc.stage === "usage" && sc.total > 0 ? Math.round((sc.done / sc.total) * 100) : 0;
    out.push(h("section", { class: "card" }, h("div", { class: "free" }, spin(),
      h("span", { class: "grow" },
        h("span", { class: "t" }, L("正在首次统计所有会话的 Token 用量，数字会陆续更新。", "Counting tokens across all sessions for the first time — numbers update automatically.")),
        h("div", { class: "bar" + (done ? "" : " indet"), "data-bar": "usage" }, h("span", { style: `width:${Math.max(3, done)}%` }))))));
  }
  const t = r.total;
  if (!t.calls) {
    if (r.ready) {
      const filtered = u.agent || u.project || u.session;
      out.push(h("section", { class: "card" }, h("div", { class: "empty" },
        h("span", { class: "ic" }, IC.chart()),
        h("span", { class: "h" }, filtered
          ? L("这段时间里，当前筛选下没有请求", "No requests match these filters in this period")
          : u.range === "all" ? L("还没有请求", "No requests yet") : L("这段时间没有请求", "No requests in this period")),
        filtered
          ? h("button", { type: "button", id: "usage-clear", class: "btn ghost sm", onclick: () => pick({ agent: "", project: "", session: null }) }, L("清除筛选", "Clear filters"))
          : null)));
    }
    return out;
  }

  const costTile = tile(costAmount(t), L("API 估算费用", "Est. API cost"), unpricedNote(t) || L("估算值，不是账单", "An estimate, not a bill"));
  costTile.dataset.tip = [costTip(t), roundingTip()].filter(Boolean).join(L("", " "));
  const tokenTile = tile(fmtTok(t.input + t.output), L("Token", "Tokens"), L(`输入 ${fmtTok(t.input)} · 输出 ${fmtTok(t.output)}`, `${fmtTok(t.input)} in · ${fmtTok(t.output)} out`));
  // Not every tool and version says how much of it was thinking.
  if (t.reasoning) tokenTile.dataset.tip = L(`输出中至少有 ${n(t.reasoning)} 是思考`, `At least ${n(t.reasoning)} of the output is thinking`);
  // Only Codex records background runs, and they belong to no other session and no known project.
  const counted = r.agents.some((a) => a.agent === "codex") && !u.session && !u.project
    ? L("包括子代理和后台任务", "Sub-agents and background runs included")
    : L("包括子代理", "Sub-agents included");
  const body = h("div", { class: "usage" + (u.stale ? " stale" : "") },
    h("section", { class: "card tiles four" },
      tokenTile,
      costTile,
      tile(n(t.calls), L("请求", "Requests"), counted),
      tile(fmtTok(t.cache_read), L("缓存读取", "Cache read"), L(`命中率 ${hitRate(t)}`, `${hitRate(t)} hit rate`))),
    usageChart(r),
    usageTable(r),
    h("p", { class: "note", id: "usage-note" }, L(
      "统计本机会话里的请求；会话归档或删除后，用量仍会保留。费用按公开的 API 标价估算，不是账单；未计价的请求没有已知的公开标价，不计入费用。",
      "Counts the requests in sessions on this computer. Usage stays after sessions are archived or deleted. Costs are estimated from public API prices and are not a bill. Unpriced requests have no known public price and are left out of the cost.",
    )));
  out.push(body);
  return out;
}

/** The top of the axis. Half of it is marked too, so it is even: there are no half tokens. */
function niceMax(v) {
  const p = 10 ** Math.floor(Math.log10(Math.max(v, 1)));
  return [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10, 20].map((m) => m * p).find((x) => x >= v && x % 2 === 0);
}
/** In the unit of the top, and never rounded: “0.75M” below “1.5M”. */
function axisLabel(v, top) {
  const [d, unit] = top < 1e4 ? [1, ""] : top < 1e6 ? [1e3, "K"] : top < 1e9 ? [1e6, "M"] : top < 1e12 ? [1e9, "B"] : [1e12, "T"];
  return v ? n(v / d) + unit : "0";
}

function usageChart(r) {
  const bs = r.buckets;
  const top = niceMax(Math.max(...bs.map((b) => b.input + b.output), 1));
  const pct = (v) => (v / top) * 100;
  const title = { hour: L("每小时 Token", "Tokens by hour"), day: L("每日 Token", "Tokens by day"), month: L("每月 Token", "Tokens by month") }[r.unit];
  const mainEl = $("main");
  const wHint = (mainEl && mainEl.clientWidth) ? mainEl.clientWidth : 780;
  const fewest = Math.ceil(bs.length / Math.max(2, Math.min(7, Math.floor((wHint - 110) / 76))));
  // Hours count from midnight, days and months back from now.
  const hours = r.unit === "hour";
  const step = hours ? [1, 2, 3, 4, 6, 8, 12].find((x) => x >= fewest) : fewest;
  const from = hours ? 0 : (bs.length - 1) % step;
  const year = (i) => bs[i] && new Date(bs[i].start).getFullYear();
  const dates = bs.map((b, i) => (i % step === from
    ? h("em", {}, bucketLabel(b.start, r.unit, true, i >= step && year(i) !== year(i - step)))
    : null));
  const peak = bs.reduce((a, b, i) => (b.input + b.output > bs[a].input + bs[a].output ? i : a), 0);
  let at = -1;
  const back = Math.min(S.use.at, bs.length - 1);
  let tipEl = null;

  const cols = bs.map((b, i) => h("div", { class: "col", onpointerenter: () => show(i) },
    h("div", { class: "stack" },
      i === peak && b.input + b.output ? h("span", { class: "peak", "aria-hidden": "true", style: `bottom:${pct(b.input + b.output)}%` }, fmtTok(b.input + b.output)) : null,
      // Too thin to be told from the input; on its own it still shows.
      pct(b.output) >= 0.6 || b.output && !b.input ? h("span", { class: "out", style: `height:${pct(b.output)}%` }) : null,
      b.input ? h("span", { class: "in", style: `height:${pct(b.input)}%` }) : null)));

  const plot = h("div", {
    class: "plot",
    id: "usage-plot",
    tabindex: "0",
    role: "group",
    "aria-label": L(`${title}，用左右方向键查看`, `${title}. Use arrow keys to inspect.`),
    onpointerleave: () => hide(),
    onblur: () => { hide(); S.use.at = -1; },
    onfocus: () => {
      // By keyboard there is something to read at once: the latest one with requests.
      const i = back < 0 && "kbd" in ROOT.dataset ? bs.map((b) => b.calls > 0).lastIndexOf(true) : back;
      if (i >= 0 && at < 0) { S.use.at = i; show(i); }
    },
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
    const line = (key, label, v) => h("span", { class: "tl" }, h("i", { class: key }), h("span", {}, label), " ", h("b", {}, v));
    tipEl = h("div", { class: "chart-tip" },
      h("span", { class: "when" }, bucketLabel(b.start, r.unit)),
      b.calls ? [
        line("", L("Token", "Tokens"), fmtTok(b.input + b.output)),
        line("out", L("输出", "Output"), fmtTok(b.output)),
        line("in", L("输入", "Input"), fmtTok(b.input)),
        line("", L("缓存读取", "Cache read"), fmtTok(b.cache_read)),
        line("", L("请求", "Requests"), n(b.calls)),
        line("", L("估算费用", "Est. cost"), b.cost_state === "unpriced" ? unpricedText() : costAmount(b)),
        b.cost_state === "partial" ? line("", unpricedText(), n(b.unpriced_calls)) : null,
      ] : h("span", {}, L("没有请求", "No requests")));
    plot.append(tipEl);
    const c = cols[i];
    const w = tipEl.offsetWidth;
    const right = c.offsetLeft + c.offsetWidth + 8;
    tipEl.style.left = (right + w > plot.clientWidth ? Math.max(0, c.offsetLeft - w - 8) : right) + "px";
    live.textContent = document.activeElement === plot ? [...tipEl.children].map((x) => x.textContent).join(L("，", ", ")) : "";
  }

  return h("section", { class: "card chart" },
    h("div", { class: "chart-head" },
      h("span", { class: "t" }, title, h("span", { class: "dates" }, periodText(r))),
      h("span", { class: "legend" }, h("i", { class: "out" }), L("输出", "Output"), h("i", { class: "in" }), L("输入", "Input"))),
    h("div", { class: "chart-body" },
      h("div", { class: "yaxis", "aria-hidden": "true" }, [top, top / 2, 0].map((v) => h("span", {}, axisLabel(v, top)))),
      plot),
    h("div", { class: "xaxis", "aria-hidden": "true" },
      // The last one stays below the plot where its column is narrower than it.
      dates.map((d, i) => h("span", { class: i === bs.length - 1 && (wHint - 110) / bs.length < 56 ? "end" : null }, d))),
    live);
}

/** Part of all tokens, as the tables and the share card write it. */
function tokenShare(part, all) {
  const p = (part / Math.max(all, 1)) * 100;
  return p > 0 && p < 1 ? "<1%" : p > 99 && p < 100 ? ">99%" : Math.round(p) + "%";
}

function costCell(s) {
  const none = s.cost_state === "unpriced";
  const note = none ? "" : unpricedNote(s);
  return h("td", { class: "cost" }, h("span", { class: none ? "unpriced" : null, "data-tip": costTip(s) },
    none ? unpricedText() : costAmount(s),
    note ? [h("span", { class: "sr" }, " · "), h("span", { class: "sub" }, note)] : null));
}

function usageTable(r) {
  const u = S.use;
  const time = { hour: L("小时", "Hour"), day: L("日期", "Day"), month: L("月份", "Month") }[r.unit];
  const tabs = [["model", L("模型", "Model")], ["tool", L("工具", "Tool")], ["project", L("项目", "Project")], ["time", time], ["request", L("请求明细", "Requests")]];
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

  // `pick`: what a click on the name narrows the page to, unless it already is.
  const rows = {
    model: () => r.models.map((m) => ({
      name: modelLabel(m.model),
      sub: m.agents.map((a) => (AG[a] && AG[a].name) || a).join(L("、", ", ")),
      pick: () => pickOnly({ by: "request", model: m.model || NO_MODEL, unpriced: false }, "req-model"),
      id: m.model || NO_MODEL,
      tip: L("查看这个模型的请求", "See this model’s requests"),
      s: m,
    })),
    tool: () => r.agents.map((a) => ({
      name: a.name,
      agentKey: a.agent,
      id: a.agent,
      pick: u.agent ? null : () => pickOnly({ agent: a.agent }, "usage-agent"),
      tip: L(`只看 ${a.name}`, `Only ${a.name}`),
      s: a,
    })),
    project: () => projectRows(),
    time: () => r.buckets.filter((b) => b.calls).map((b) => ({ name: bucketLabel(b.start, r.unit), at: b.start, s: b })),
  }[u.by]();
  const tokens = (x) => x.s.tokens ?? x.s.input + x.s.output;
  const cols = [
    ["name", tabs.find((x) => x[0] === u.by)[1], (x) => x.at ?? x.name],
    ["tokens", L("占比", "Share"), tokens],
    ...(u.by === "project" ? [
      ["total", L("Token", "Tokens"), tokens],
      ["calls", L("请求", "Requests"), (x) => x.s.calls],
    ] : [
      ["input", L("输入", "Input"), (x) => x.s.input],
      ["output", L("输出", "Output"), (x) => x.s.output],
      ["cache", L("缓存读取", "Cache read"), (x) => x.s.cache_read],
      ["hit", L("命中率", "Hit rate"), (x) => (x.s.input + x.s.cache_read ? x.s.cache_read / (x.s.input + x.s.cache_read) : null)],
      ["calls", L("请求", "Requests"), (x) => x.s.calls],
      ["cost", L("估算费用", "Est. cost"), (x) => (x.s.cost_state === "unpriced" ? null : x.s.cost)],
    ]),
  ];
  const order = u.order[u.by];
  const value = cols.find((c) => c[0] === order.key)[2];
  const up = order.dir === "asc" ? 1 : -1;
  rows.sort((a, b) => {
    if (a.last || b.last) return a.last ? 1 : -1;
    const x = value(a);
    const y = value(b);
    // What isn't known goes last, whichever way the rest is sorted.
    if (x == null || y == null) return (x == null) - (y == null);
    return up * (typeof x === "string" ? x.localeCompare(y) : x - y);
  });
  const max = Math.max(...rows.map(tokens), 1);
  // The projects were counted a moment apart from the rest: they are parts of their own sum.
  const all = u.by === "project" ? rows.reduce((sum, x) => sum + tokens(x), 0) : r.total.input + r.total.output;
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
    h("div", { class: "table-wrap" }, h("table", { class: "utable" + (u.by === "project" ? " projects" : "") },
      h("thead", {}, h("tr", {}, cols.map(sortHead))),
      h("tbody", {}, rows.map((x) => h("tr", {},
        h("th", { scope: "row" }, rowName(x)),
        h("td", { class: "share" }, h("span", { class: "meter" }, h("span", { style: `width:${(tokens(x) / max) * 100}%` })), h("span", { class: "pc" }, tokenShare(tokens(x), all))),
        u.by === "project" ? [
          h("td", {}, fmtTok(tokens(x))),
          h("td", {}, n(x.s.calls)),
        ] : [
          h("td", {}, fmtTok(x.s.input)),
          h("td", {}, fmtTok(x.s.output)),
          h("td", {}, fmtTok(x.s.cache_read)),
          h("td", {}, hitRate(x.s)),
          h("td", {}, n(x.s.calls)),
          costCell(x.s),
        ]))))));
}

/** The list has every project, also while the page is about one: then it is that one's row. */
function projectRows() {
  const u = S.use;
  const names = usageProjectNames();
  return u.projects.filter((p) => !u.project || p.project === u.project).map((p) => (p.project
    ? {
        name: names.get(p.project),
        id: p.project,
        pick: u.project ? null : () => pickOnly({ project: p.project }, "usage-project"),
        tip: u.project ? tilde(p.project) : L(`只看这个项目：${tilde(p.project)}`, `Only this project: ${tilde(p.project)}`),
        s: p,
      }
    : { name: L("未知项目", "Unknown project"), sub: L("会话不在列表里，或没有记录项目", "Session not in the list, or no project recorded"), last: true, s: p }));
}

function rowName({ id, name, sub, agentKey, pick, tip: about }) {
  const label = pick
    // By name, not by place: the focus stays on it when the order changes.
    ? h("button", { type: "button", id: "usage-only-" + id, class: "nm", "data-tip": about, "aria-label": `${name}${L("，", ", ")}${about}`, onclick: pick }, name)
    : h("span", { class: "nm", "data-tip": agentKey ? null : about }, name);
  const text = [label, sub ? h("span", { class: "sub" }, sub) : null];
  return agentKey ? h("div", { class: "nm-cell" }, brandMark(agentKey, true, false), h("div", { class: "nm-text" }, text)) : text;
}

const KIND = {
  subagent: () => L("子代理", "Sub-agent"),
  background: () => L("后台任务", "Background run"),
  compact: () => L("压缩上下文", "Compaction"),
};
/** One request's cost is small: four decimals. */
const reqCost = (q) => (q.cost_state === "unpriced"
  ? h("span", { class: "unpriced", "data-tip": noPriceTip() }, unpricedText())
  : h("span", {}, costAmount(q, 4)));
function reqTime(ms) {
  const d = new Date(ms);
  const time = d.toLocaleTimeString("en-GB");
  return daysPast(d) === 0 ? time : `${dayText(d, otherYear(d))} ${time}`;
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
    ["cost:desc", L("估算费用最高", "Highest est. cost")],
    ["cost:asc", L("估算费用最低", "Lowest est. cost")],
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
  if (!u.reqs) return h("section", { class: "card" }, head, waiting(L("加载中…", "Loading…")));
  const { items, total } = u.reqs;
  if (!items.length) {
    return h("section", { class: "card" }, head, h("div", { class: "empty" },
      h("span", { class: "h" }, u.unpriced && !u.model
        ? L("这里的请求都有公开标价", "Every request here has a public price")
        : L("没有符合条件的请求", "No matching requests")),
      h("button", { type: "button", id: "req-clear", class: "btn ghost sm", onclick: () => pickUsage({ model: "", unpriced: false }) }, L("显示全部请求", "Show all requests"))));
  }
  const cols = [L("模型", "Model"), L("时间", "Time"), L("输入", "Input"), L("输出", "Output"), L("缓存读取", "Cache read"), L("耗时", "Duration"), L("估算费用", "Est. cost")];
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
    [L("发送上下文", "Context sent"), L(`${n(prompt)} Token，${hitRate(q)} 来自缓存`, `${n(prompt)} tokens, ${hitRate(q)} from cache`)],
    [L("新输入", "New input"), n(q.input - q.cache_write)],
    [L("缓存写入", "Cache write"), q.cache_write ? n(q.cache_write) + (q.cache_write_1h ? L(`（${n(q.cache_write_1h)} 保留 1 小时）`, ` (${n(q.cache_write_1h)} 1h)`) : "") : ""],
    [L("缓存读取", "Cache read"), n(q.cache_read)],
    [L("输出", "Output"), n(q.output) + (q.reasoning ? L(`（思考 ${n(q.reasoning)}）`, ` (${n(q.reasoning)} thinking)`) : "")],
    [L("耗时", "Duration"), q.ms == null ? "" : took(q.ms)],
    [L("估算费用", "Est. cost"), reqCost(q)],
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
    write(L("API 估算费用", "Est. API cost"), 502, 190, label);
    figure(costAmount(tot), 502, 240, 34, 222);
    write(unpricedNote(tot) || L("估算值，不是账单", "An estimate, not a bill"), 502, 286, { max: 222 });

    vRule(738, 180, 296);
    write(L("请求", "Requests"), 764, 190, label);
    figure(n(tot.calls), 764, 240, 34, 160);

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
  const cov = o.coverage || (S.semantic.status && S.semantic.status.coverage);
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
    t.calls ? `${fmtTok(t.input + t.output)} ${L("Token", "tokens")}` : L("没有请求", "No requests"),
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

  const copyImage = () => {
    const instead = L("无法复制图片，请改用「下载 PNG」", "Couldn’t copy the image. Use “Download PNG” instead");
    if (!(navigator.clipboard && navigator.clipboard.write && typeof ClipboardItem !== "undefined")) { toast(instead, "err", "image"); return; }
    // The picture is still being made when it is handed over: WebKit only lets a
    // page write to the clipboard during the click, not once the picture is done.
    const png = new Promise((ok, no) => canvas.toBlob((blob) => (blob ? ok(blob) : no(new Error("no image"))), "image/png"));
    navigator.clipboard.write([new ClipboardItem({ "image/png": png })]).then(
      () => toast(L("图片已复制", "Image copied"), "ok", "image"),
      () => toast(instead, "err", "image"),
    );
  };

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
            h("span", { class: "h selectable" }, L("读取用量失败：", "Couldn’t load usage: ") + sh.error),
            h("button", { type: "button", id: "share-retry", class: "btn", onclick: load }, L("重试", "Try again")))
        : waiting(counting ? L("正在统计…", "Counting…") : L("加载中…", "Loading…")));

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
                toast(L("生成图片失败，请再试一次", "Couldn’t make the image. Try again"), "err", "image");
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
  // A receipt belongs to the page it was shown on.
  if (S.page === "find" && normPage(page) !== "find") S.woken = null;
  S.page = normPage(page);
  // Said in full there.
  if (S.page === "home" || S.page === "settings") unsay("archive");
  history.replaceState(null, "", "#" + S.page);
  S.moreOpen = "";
  if (!patch || patch.open === undefined) S.open = "";
  paint();
  if (S.page === "find") openedFind();
  if (S.page === "settings") loadSettings();
  if (S.page === "usage") loadUsage();
}

function openedFind() {
  loadSemantic();
  loadProjects();
  if (S.find.q.trim()) runRecall();
  else loadRows();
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
  swap(main, view.flat().filter(Boolean));
  placeSegs(main);
  roomForFilters();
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

/** What the focus goes to isn't under the filters that stay at the top. */
function roomForFilters() {
  const f = $("main").querySelector(".filters");
  $("pane").style.scrollPaddingTop = f && getComputedStyle(f).position === "sticky" ? f.offsetHeight + 4 + "px" : "";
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
    [S.settings, S.devices, S.semantic.status, S.passSet] = await Promise.all([
      api("/api/settings"),
      api("/api/devices"),
      fetchSemantic().catch(() => S.semantic.status),
      api("/api/key/passphrase").then((r) => r.set, () => S.passSet),
    ]);
    unsay("load");
  } catch (e) {
    // With nothing to show, the page says so instead of loading for ever.
    if (!S.settings && S.page === "settings") return refresh();
    toast(e.message, "err", "load");
  }
  if (S.page === "settings") paint();
}

async function refresh(auto) {
  try {
    [S.ov, S.requests, S.devices, S.settings, S.update, S.semantic.status] = await Promise.all([
      api("/api/overview"),
      api("/api/requests"),
      api("/api/devices"),
      S.page === "settings"
        ? api("/api/settings").catch((e) => { if (!S.settings) toast(e.message, "err", "load"); return S.settings; })
        : S.settings,
      api("/api/update").catch(() => S.update),
      fetchSemantic().catch(() => S.semantic.status),
    ]);
  } catch (e) {
    if (S.restarting) return waitForRestart();
    paintChrome();
    setRun("red", L("未连接", "Not connected"));
    $("page-tools").replaceChildren();
    if (!S.lost) {
      S.lost = true;
      $("main").replaceChildren(h("div", { class: "empty" },
        h("span", { class: "ic bad" }, IC.plug()),
        h("span", { class: "h selectable" }, L("读取页面失败：", "Couldn’t load the page: ") + e.message),
        h("button", { type: "button", class: "btn ghost sm", onclick: () => refresh() }, L("重试", "Try again"))));
    }
    S.scanTimer ||= setTimeout(() => { S.scanTimer = null; refresh(true); }, 3000);
    return;
  }
  // Nothing of the page is left to bring up to date: show it anew.
  const back = S.lost;
  S.lost = false;
  if (S.settings) unsay("load");
  // A sync that failed may have been made up for in the background.
  const places = S.ov.destinations || [];
  for (const t of untilSynced()) {
    if (places.length && places.every((d) => !d.error && d.last_sync > t.at)) dropToast(t);
  }
  if (S.ov.lang) S.lang = S.ov.lang;
  if (S.ov.scanning && S.ov.scanning.running && !S.scanTimer) {
    S.scanTimer = setTimeout(() => { S.scanTimer = null; refresh(true); }, 1500);
  } else if (semanticView() && /^text-(running|waiting)$/.test(semanticView().kind) && !S.scanTimer) {
    S.scanTimer = setTimeout(() => { S.scanTimer = null; refresh(true); }, 2500);
  }
  followVectors();

  if (back) {
    paint();
    // See what became of the job that ran when it went away.
    api("/api/job").then(resumeJob).catch(() => {});
    if (S.page === "find") openedFind();
    else if (S.page === "usage") loadUsage();
    else if (S.page === "settings") loadSettings();
    return;
  }
  if (S.page === "find") {
    paintChrome();
    paintRun();
    paintSemantic();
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
    paintSemantic();
    return;
  }
  paint();
}

// ------------------------------------------------------- Event Listeners & Desktop Shell
$("tabs").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b) go(b.dataset.tab);
});
$("run-line").addEventListener("click", () => { go("home"); $("pane").scrollTop = 0; });

window.addEventListener("hashchange", () => {
  const p = hashPage();
  if (p !== S.page) go(p);
});
let paneW = $("pane").clientWidth;
let chartTimer = 0;
window.addEventListener("resize", () => {
  placeSegs($("main"));
  placeNavMark();
  roomForFilters();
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
$("drawer").addEventListener("keydown", drawerTab);
$("pane").addEventListener("scroll", () => {
  const f = $("main").querySelector(".filters");
  if (f) f.classList.toggle("stuck", $("pane").scrollTop > 12);
}, { passive: true });
$("drawer").addEventListener("click", (e) => { if (e.target.id === "drawer") closeDrawer(); });
document.addEventListener("click", (e) => {
  if (S.moreOpen && !(e.target.closest && e.target.closest(".more-wrap"))) closeMore();
}, true);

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
/** What was last clicked or typed into. A shortcut, such as the one to another app, isn't typing. */
let lastUsed = null;
document.addEventListener("pointerdown", (e) => { lastUsed = e.target; }, true);
document.addEventListener("keydown", (e) => { if (!e.metaKey && !e.ctrlKey && !/^(Alt|Shift)$/.test(e.key)) lastUsed = e.target; }, true);

const setActive = () => { if (document.hasFocus()) ROOT.dataset.active = ""; else delete ROOT.dataset.active; };
window.addEventListener("focus", setActive);
window.addEventListener("blur", setActive);
setActive();

document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener("drop", (e) => e.preventDefault());

document.addEventListener("keydown", (e) => {
  // These belong to the input method.
  if (e.isComposing || e.keyCode === 229) return;
  if (S.dlg) {
    if (e.key === "Escape") {
      e.preventDefault();
      S.dlg.cancel();
    } else if (e.key === "Enter") {
      const a = document.activeElement;
      if (a && a.tagName === "INPUT" && a.type !== "checkbox") return;
      // Its own button, or that of a message beside the dialog.
      if (a && (a.tagName === "BUTTON" || a.tagName === "A" || a.tagName === "SUMMARY") && (S.dlg.el.contains(a) || $("toasts").contains(a))) return;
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

  // In a browser ⌘F stays the browser's, except in a conversation: most of a long one isn't on the page.
  if ((IS_MAC ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "f" && (!$("drawer").hidden || ROOT.classList.contains("native"))) {
    e.preventDefault();
    findCommand();
    return;
  }

  // In a browser these switch its own tabs.
  if (ROOT.classList.contains("native") && (IS_MAC ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) && !e.altKey && !e.shiftKey) {
    // By place as well: a French keyboard has digits only with Shift.
    const k = "1234".includes(e.key) ? Number(e.key) : /^Digit[1-4]$/.test(e.code) ? Number(e.code.slice(5)) : 0;
    const to = k ? [...PAGES][k - 1] : /^[,，]$/.test(e.key) ? "settings" : "";
    if (to) {
      e.preventDefault();
      if (to === "find") focusFindInput();
      else if (to === "settings") settingsCommand();
      else go(to);
      return;
    }
  }

  if (e.key === "ArrowDown" || e.key === "ArrowUp") { findArrow(e); return; }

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
    if (S.moreOpen) { closeMore(); return; }
    if (!$("drawer").hidden) {
      if (!$("drawer-find").hidden) trFindClose(openTranscript.now);
      else if (!$("drawer-asked").hidden) { trAskedClose(); $("drawer-asked-open").focus({ preventScroll: true }); }
      else closeDrawer();
      return;
    }
    const a = document.activeElement;
    if (S.page === "find" && $("find-results").contains(a)) focusFindField();
    else if (a && a.tagName === "INPUT") a.blur();
  }
});

// ---- Tooltips: half a second after the mouse or, used with the keyboard, the focus came to rest
const tip = { el: null, timer: 0, at: null, text: "", focus: null };
const hideTip = () => {
  clearTimeout(tip.timer);
  if (tip.el) tip.el.remove();
  Object.assign(tip, { el: null, at: null, text: "", focus: null });
};

/** Whether its text is cut off. Parts of messages are meant to be. */
function isCut(x) {
  if (x.matches(".msg-text, .quote > span, input, select")) return false;
  const s = getComputedStyle(x);
  return (s.textOverflow === "ellipsis" && x.scrollWidth > x.clientWidth) || (Number(s.webkitLineClamp) > 0 && x.scrollHeight > x.clientHeight + 1);
}
/** What there is to say about an element: all of a title or path that is cut off, and its own tip or that of the button it is in. */
function tipText(x) {
  const whole = isCut(x) ? x.textContent.trim().slice(0, 400) : "";
  const from = whole ? x.closest("[data-tip]") : x;
  const said = (from && from.dataset && from.dataset.tip) || "";
  return whole && !said.includes(whole) ? [whole, said].filter(Boolean).join("\n") : said;
}

/** focus: what has the focus, if that is why. */
function armTip(at, text, focus = null) {
  // Painted anew with the focus on it: the tip stays.
  if (focus && tip.focus && tip.text === text) { Object.assign(tip, { at, focus }); return; }
  hideTip();
  Object.assign(tip, { at, text, focus, timer: setTimeout(showTip, 500) });
}

function showTip() {
  const t = tip.at;
  // Not on top of the menu of the button itself.
  if (!document.contains(t) || (t.getAttribute("aria-expanded") === "true" && t.matches(".more-btn"))) return;
  const node = h("div", { class: "tip", role: "tooltip" }, tip.text);
  document.body.append(node);
  const r = t.getBoundingClientRect();
  const w = node.offsetWidth;
  const ht = node.offsetHeight;
  const inRow = !!t.closest(".row, .recall-hit-title-row");
  // Beside the sidebar, not on the next page's button.
  const beside = !!t.closest(".nav") && innerWidth > 720;
  let x = beside ? r.right + 8 : inRow ? r.left - 4 : r.left + r.width / 2 - w / 2;
  let y = beside ? r.top + (r.height - ht) / 2 : inRow ? r.top - ht - 6 : r.bottom + 6;
  x = Math.max(8, Math.min(x, innerWidth - w - 8));
  if (inRow && y < 8) y = r.bottom + 6;
  if (!inRow && y + ht > innerHeight - 8) y = r.top - ht - 6;
  node.style.left = x + "px";
  node.style.top = y + "px";
  tip.el = node;
}

/** The mouse came to rest on something, or went on from it. */
function pointAt(t) {
  for (let x = t; x && x !== document.body && x.matches; x = x.parentElement) {
    const text = tipText(x);
    if (!text) continue;
    if (x !== tip.at || tip.focus) armTip(x, text);
    return;
  }
  hideTip();
}
let mouseAt = "";
// Something else came under the mouse while it rested: it counts from the next move on.
let cameUnder = false;
document.addEventListener("mousemove", (e) => {
  const at = `${e.screenX},${e.screenY}`;
  if (at === mouseAt) return;
  mouseAt = at;
  if (!cameUnder) return;
  cameUnder = false;
  pointAt(e.target);
}, { capture: true, passive: true });
document.addEventListener("mouseover", (e) => {
  // The page moved under the mouse, not the mouse.
  cameUnder = mouseAt === `${e.screenX},${e.screenY}`;
  if (!cameUnder) pointAt(e.target);
  else if (tip.at && !document.contains(tip.at)) hideTip();
});
document.addEventListener("focusin", (e) => {
  const t = e.target;
  if (ROOT.dataset.kbd === undefined || !t.matches) return;
  // A row or a button has the focus, the title in it is what is cut off.
  const cut = t.matches("button, a, summary, [role=button]") && [...t.querySelectorAll("*")].find((x) => x instanceof HTMLElement && isCut(x));
  const at = cut || t;
  const text = tipText(at);
  if (text) armTip(at, text, t);
  else hideTip();
});
document.addEventListener("focusout", () => setTimeout(() => { if (tip.focus && tip.focus !== document.activeElement) hideTip(); }));
document.addEventListener("keydown", (e) => {
  if (/^(Shift|Control|Alt|Meta)$/.test(e.key)) return;
  // Esc takes one thing away at a time where there is something below the tip to lose.
  if (e.key === "Escape" && tip.el && tip.focus && (S.dlg || S.moreOpen || openTranscript.now)) {
    e.preventDefault();
    e.stopPropagation();
  }
  hideTip();
}, true);
document.addEventListener("mousedown", hideTip, true);
// Going to a row scrolls, too: that doesn't count before its tip is there.
document.addEventListener("scroll", () => { if (tip.el || !tip.focus) hideTip(); }, true);

(async () => {
  paint();
  await refresh();
  if (S.page === "find") {
    openedFind();
  } else if (S.page === "usage") {
    loadUsage();
  } else if (S.page === "settings") {
    loadSettings();
  }
  const j = await api("/api/job").catch(() => null);
  resumeJob(j);
  // A semantic search job that failed before this page was opened: say so and offer it again.
  if (j && !j.running && j.error && !S.job && String(j.kind).startsWith("semantic-")) { S.job = j; paintSemantic(); }
  setInterval(async () => {
    if (working() || document.visibilityState !== "visible") return;
    // The scheduler may have started something by itself.
    const j = await api("/api/job").catch(() => null);
    if (j && j.running && !working()) pollJob();
    else refresh(true);
  }, 60000);
})();
