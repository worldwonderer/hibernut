//! Times and sizes as the page writes them, run with Node. The command line
//! says the same: `how_long_ago` and `bytes` in src/util.rs.

use std::process::Command;

/// A function or a one-line constant of the page.
fn part<'a>(js: &'a str, name: &str) -> &'a str {
    let (start, end) = match js.find(&format!("\nfunction {name}(")) {
        Some(i) => (i, "\n}\n"),
        None => (js.find(&format!("\nconst {name} = ")).unwrap_or_else(|| panic!("no {name}")), ";\n"),
    };
    &js[start..start + js[start..].find(end).unwrap() + end.len()]
}

const CHECK: &str = r#"
const eq = (got, want, what) => { if (JSON.stringify(got) !== JSON.stringify(want)) { console.log(what, "is", got, "not", want); process.exitCode = 1; } };
const at = (y, m, d, h = 0, min = 0) => new Real(y, m - 1, d, h, min).getTime();
const both = (f) => ["zh", "en"].map((l) => { S.lang = l; return f(); });

NOW = at(2027, 3, 10, 0, 30);
for (const [ms, ...want] of [
  [NOW, "刚刚", "just now"],
  [NOW - 59999, "刚刚", "just now"],
  [NOW - 60000, "1 分钟前", "1m ago"],
  [at(2027, 3, 9, 23, 31), "59 分钟前", "59m ago"],
  [at(2027, 3, 9, 23, 30), "昨天", "yesterday"],
  [at(2027, 3, 9), "昨天", "yesterday"],
  [at(2027, 3, 8, 23, 59), "2 天前", "2d ago"],
  [at(2027, 2, 8, 12), "30 天前", "30d ago"],
  [at(2027, 2, 7, 23, 59), "2月7日", "Feb 7"],
  [at(2027, 1, 1), "1月1日", "Jan 1"],
  [at(2026, 12, 31, 23, 59), "2026年12月31日", "Dec 31, 2026"],
  [NOW + 5000, "刚刚", "just now"],
  [at(2027, 3, 10, 9), "刚刚", "just now"],
  [at(2027, 3, 11), "3月11日", "Mar 11"],
  [at(2028, 1, 2), "2028年1月2日", "Jan 2, 2028"],
  [0, "从未", "never"],
]) eq(both(() => ago(ms)), want, "ago");

eq([when(at(2027, 1, 2, 3, 4)), when(at(2026, 12, 3, 14, 5)), fullTime(at(2027, 1, 2, 3, 4)), fullTime(0)], ["01-02 03:04", "2026-12-03 14:05", "2027-01-02 03:04", "—"], "when");
eq(both(() => clock(at(2027, 3, 10, 9))), ["09:00", "09:00"], "clock today");
eq(both(() => clock(at(2027, 3, 11, 9))), ["明天 09:00", "tomorrow 09:00"], "clock tomorrow");
eq(both(() => clock(at(2027, 3, 12, 9))), ["03-12 09:00", "03-12 09:00"], "clock later");
eq(both(() => reqTime(at(2027, 3, 10, 0, 1))), ["00:01:00", "00:01:00"], "reqTime today");
eq(both(() => reqTime(at(2027, 3, 9, 23, 1))), ["3月9日 23:01:00", "Mar 9 23:01:00"], "reqTime");
eq(both(() => reqTime(at(2026, 3, 9, 23, 1))), ["2026年3月9日 23:01:00", "Mar 9, 2026 23:01:00"], "reqTime last year");

NOW = at(2027, 12, 31, 23, 59);
eq([clock(at(2028, 1, 1, 0, 5)), ago(at(2027, 12, 31)), ago(at(2027, 12, 30, 23, 59))], ["tomorrow 00:05", "23h ago", "yesterday"], "new year");
NOW = at(2027, 1, 2, 12);
eq(ago(at(2026, 12, 20, 12)), "13d ago", "ago over new year");

const KB = 1e3, units = ["KB", "MB", "GB", "TB"];
eq([bytes(0), bytes(-5), bytes(null), bytes(1), bytes(999), bytes(1000), bytes(1250)], ["0 B", "0 B", "0 B", "1 B", "999 B", "1.0 KB", "1.3 KB"], "bytes");
for (let i = 0; i < 3; i++) {
  const k = KB ** (i + 1), u = units[i], next = units[i + 1];
  eq([999.4, 999.5, 999.95, 1000, 99.94, 99.95].map((x) => bytes(Math.round(x * k))), [`999 ${u}`, `1.0 ${next}`, `1.0 ${next}`, `1.0 ${next}`, `99.9 ${u}`, `100 ${u}`], u);
}
eq([bytes(KB ** 4 - 1), bytes(999.5 * KB ** 4)], ["1.0 TB", "1000 TB"], "the last unit");
"#;

#[test]
fn times_and_sizes() {
    // Git may check it out with CRLF on Windows.
    let js = &include_str!("../ui/app.js").replace("\r\n", "\n");
    let names = ["bytes", "otherYear", "dayText", "daysPast", "ago", "when", "fullTime", "clock", "reqTime"];
    let code = format!(
        "let NOW = 0; const Real = Date; globalThis.Date = class extends Real {{ constructor(...a) {{ super(...(a.length ? a : [NOW])); }} static now() {{ return NOW; }} }};
         const S = {{ lang: \"en\" }}; const L = (zh, en) => (S.lang === \"zh\" ? zh : en);\n{}\n{CHECK}",
        names.map(|n| part(js, n)).concat()
    );
    for tz in ["UTC", "America/New_York", "Asia/Shanghai"] {
        let out = Command::new("node").args(["-e", &code]).env("TZ", tz).output().expect("these tests need Node");
        assert!(out.status.success(), "{tz}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
}
