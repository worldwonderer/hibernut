<div align="center">

<a href="https://hibernut.com"><img src="assets/logo.svg" width="88" alt="hibernut"></a>

# hibernut

### The local butler for your AI coding sessions.

**Stash every past decision. Audit every token. Let 30‑day‑old sessions put themselves away.**<br>
**For Claude Code, Codex and Antigravity — 100% local, `age`‑encrypted, freeing tens of GBs effortlessly.**

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=111111)](https://github.com/worldwonderer/hibernut/releases/latest) [![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE) ![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white) ![Windows](https://img.shields.io/badge/Windows-0078D4?logo=windows&logoColor=white) ![Linux](https://img.shields.io/badge/Linux_(CLI)-FCC624?logo=linux&logoColor=black)

**[Website](https://hibernut.com)** &nbsp;·&nbsp; **[Interactive Demo](docs/demo/index.html)** &nbsp;·&nbsp; **[Download](#quick-start)** &nbsp;·&nbsp; **[FAQ](#faq)** &nbsp;·&nbsp; **English** · [简体中文](README.zh-CN.md)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-en-dark.png">
  <img src="assets/readme/overview-en-light.png" width="860" alt="hibernut butler overview: verbatim cross-tool memory, monthly token ledger with share card, and automatic 30-day session put-away across Claude Code, Codex and Antigravity">
</picture>

</div>

<br>

## Why a session butler?

AI coding sessions pile up quietly. Every transcript, tool output and base64 screenshot stays on disk — after a few months across **Claude Code**, **Codex** and **Antigravity**, that is easily 20–30 GB. Yet buried inside those sessions are the exact reasons a module was designed a certain way, how an obscure race condition was fixed, and where hundreds of millions of tokens went. Deleting folders isn't an option, and babysitting another file manager shouldn't be your job either.

In **hibernut**, every coding session is a **`nut`** — a compact asset worth stashing for winter. Like a quiet butler, hibernut tucks older sessions away automatically while keeping their **verbatim memory** and **token ledger** right on hand. When you wake a session, its full transcript, sub‑agent history and `claude --resume` / `codex resume` state come straight back together.

Everything runs on your computer: no server, no account, no cloud LLM API calls.

## Three simple actions. Zero storage jargon.

1. **Install & set once** — Use hibernut purely locally out of the box, or optionally point it at a folder on an external drive, NAS, WebDAV, S3‑compatible bucket or Google Drive. Sessions unopened for **30 days** are automatically **put away**, and hibernut simply reports the result:
   > *"Put away 402 sessions, freeing 18.2 GB. Ready to wake anytime."*
2. **See** — Open hibernut to two headline numbers at a glance:
   - **Verbatim Memory** — searchable architectural decisions and bug fixes across Claude Code, Codex and Antigravity (deterministic local indexing, zero LLM summarization loss, zero API cost).
   - **Monthly Usage Ledger** — request‑deduplicated tokens, cache hit rate and offline API list‑price equivalent, with a 1‑click **Usage Share Card** Retina PNG export (zero folder paths or secrets).
3. **Find & Wake** — One unified search box mixing **`On hand`** and **`Put away`** sessions seamlessly by relevance. Hybrid local multilingual vector + BM25 recall finds the exact conversation turn in milliseconds, and **1‑step Wake** (`hibernut wake` or clicking **Wake**) puts everything back so `claude --resume` and `codex resume` work immediately.

## Quick start

**1 · Install.**

| | |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg) (Apple silicon and Intel) |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe) (per user, no admin rights) |
| **Command line** (macOS / Linux) | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut isn't notarized by Apple yet. If macOS says it can't verify hibernut, open System Settings → Privacy & Security and click Open Anyway, once. The Windows installer also puts the `hibernut` command on your PATH. All files and checksums are on the [releases page](https://github.com/worldwonderer/hibernut/releases).</sub>

**2 · Pick an optional backup folder (or skip in one click).** On first launch, choose a folder on a drive/NAS (or skip to run locally out of the box). The 30‑day automatic butler policy is ready immediately — keyword/BM25 recall works right away, and clicking **Enable** downloads the local multilingual semantic model once in the background.

**3 · See your numbers, find any past decision, wake on demand.** Check your monthly token ledger (or export a Share Card), search across every session whether it is `On hand` or `Put away`, and wake old threads in one click whenever you want to keep chatting.

Or from the terminal:

```sh
# 1. Install & set once (optional backup location + background service)
hibernut                                                # butler summary: on hand, put away, freed GB & 30d usage
hibernut dest add folder /Volumes/Backup                # optional: offload & age-encrypt to drive/NAS/webdav/s3/gdrive
hibernut memory enable                                  # download local bilingual embedding model once (~223 MB)
hibernut mcp install claude codex                       # give Claude Code & Codex read-only recall_memory (also agy)
hibernut service install                                # run automatic 30-day put-away & gentle indexing in background

# 2. See: memory index & deduplicated token ledger
hibernut memory                                         # recallable sessions, verbatim chunks & compact index size
hibernut usage                                          # 30-day tokens, cache hit rate & list-price equiv. by model
hibernut usage --by request                             # audit individual requests with model, duration & session

# 3. Find & Wake: unified recall across On hand + Put away sessions
hibernut recall "Why did we pick SKIP LOCKED over Redis?"
hibernut recall "SQLITE_BUSY_SNAPSHOT 517" --agent agy  # filter by --agent, --project, --since 30d
hibernut wake 2c81                                      # 1-step wake -> prints ready `claude --resume` / `codex resume`
```

Need custom policy control? Toggle or tune automatic put‑away anytime in **Settings → Automatic Butler** (or via `hibernut settings auto-archive off` and `config.toml`). `hibernut --help` lists all commands, including `search`, `show`, `sync`, `export`, `versions`, `verify`, `tui`, and `update`.

## Under the hood

### 1 · Verbatim cross‑tool memory (even after sessions are put away)

LLM‑summarized memory tools smooth over exact error codes, SQL flags and trade‑offs while burning extra API tokens. hibernut indexes your actual conversation turns deterministically on your own CPU:

- **Hybrid bilingual + code retrieval**: Combines `int8`‑quantized multilingual semantic vectors with CJK‑ and code‑identifier‑aware SQLite `FTS5` BM25, fused via Reciprocal Rank Fusion (RRF), exact‑phrase reranking and gentle recency boost. Ask in English, Chinese or paste a stack‑trace identifier, and get the exact turn across Claude Code, Codex and Antigravity.
- **Full provenance & surrounding turns**: Every hit shows `tool · project · date · session id · turn range` plus `±1` neighboring chunks so you see both the original problem and the verified fix — whether the session is **`On hand`** or **`Put away`**.
- **`<0.8%` disk footprint**: Inline base64 screenshots are stripped before indexing, keeping chunks, `FTS5` tokens and `int8` vectors in a compact SQLite index (~85 MB index and ~20 MB `age`‑encrypted sync packs for ~12 GB / 28k chunks of raw sessions, with `int8` vectors taking ~13 MB). Hybrid queries finish in **~20–55 ms** on Apple silicon (~0.5 ms in BM25‑only mode).
- **~14 MB binary, quiet fans**: Pure Rust with zero bundled weights or C++ runtime dylibs. Sub‑millisecond BM25 recall works out of the box; `hibernut memory enable` downloads `ibm-granite/granite-embedding-107m-multilingual` (~223 MB, Apache‑2.0) once and backfills on low‑priority efficiency cores.

### 2 · Cross‑tool memory for your AI agents (MCP)

```sh
hibernut mcp install claude codex
```

Registers hibernut's local MCP server (`claude`, `codex`, or `agy`). Your AI assistant gets `recall_memory`, `search_sessions`, `read_session` and `session_stats` — strictly read‑only and double‑redacted — so Codex can verify why Claude Code changed a schema constraint last month, or Antigravity can check how Codex resolved a linker error. Any file‑changing MCP request waits for your explicit approval in hibernut.

### 3 · Deduplicated usage ledger & Usage Share Card

The **Usage** tab (and `hibernut usage`) tallies input, output, cache reads, cache hit rate and request counts by model, tool, day or single request (`hibernut usage --by request`), with built‑in offline API list‑price estimates. Every request is deduplicated and counted once — sub‑agents and `codex exec` runs included — and your ledger stays intact even after old sessions are put away.

Click **Share Card** (`生成分享卡`) on **Overview** or **Usage** to render a crisp `2×` Retina PNG card (dark or light theme, 7‑day / 30‑day / all‑time range) showing your token total, cache hit rate, tool split, top models and freed disk space — rendered locally on HTML5 `<canvas>` with **zero project paths, hostnames or session titles**.

### 4 · Automatic 30‑day put‑away, 1‑step wake & multi‑computer sync

- **Smart automatic policy (`30 days` by default)**:
  - **With a backup location configured**: Sessions unopened for 30 days are split into content‑addressed chunks, deduplicated across sessions, `zstd`‑compressed, `age` (X25519)‑encrypted, verified hash‑for‑hash on readback, and removed locally — **freeing 100% of raw session files** while keeping local verbatim recall and usage stats instant offline.
  - **Pure local mode (no backup drive required)**: Compresses older sessions locally in place out of the box so automatic put‑away always works safely without failing or nagging.
  - **Safe by design**: Sessions touched in the last 30 minutes are always skipped. Permanent deletion is never offered on primary cards or rows — it is isolated behind a secondary `⋯` menu with mandatory two‑step confirmation.
- **1‑step Wake (`hibernut wake <id>`)**: Restores every transcript, tool output, sub‑agent rollout and Antigravity `brain` folder right where the CLI or app expects it (prompting cleanly with `--map OLD=NEW` if a project folder moved) and prints the ready `claude --resume <id>` or `codex resume <id>` command. Calling `wake` on an already‑local session succeeds idempotently.
- **Multi‑computer memory & backup sync**: Point a second computer at the same backup folder and hibernut automatically adopts the `age` key stored there and syncs encrypted memory packs (`hibernut sync`) — giving your new machine full `hibernut recall` across all devices without downloading tens of gigabytes of raw screenshots first.

## Supported tools

| Tool | Sessions read from | Wake & continue with |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex** (app, IDE and CLI) | `~/.codex/sessions`, `~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity** (app and `agy`) | `~/.gemini/antigravity`, `~/.gemini/antigravity-cli` | open in Antigravity |

Only user‑facing conversations count as sessions: `codex exec` runs and helper threads are left untouched on disk while still counted accurately in **Usage**.

## Privacy and safety

- **Read‑only on live tool folders**: Scanning, usage accounting and memory indexing only read session files. Putting sessions away removes originals only after the compressed or backed‑up copy has been read back and verified hash for hash.
- **Never touches credentials**: hibernut never reads, indexes or copies sign‑ins (`~/.codex/auth.json`, OAuth tokens, `~/.claude.json` account data). Sign‑ins never leave the computer they belong to.
- **100% local embedding inference**: Enabling semantic recall (`hibernut memory enable`) downloads the open `ibm-granite/granite-embedding-107m-multilingual` weights (~223 MB, Apache‑2.0; overridable via `HIBERNUT_MEMORY_MODEL`, `HF_ENDPOINT` and `HIBERNUT_MODEL_DIR`) once from Hugging Face and runs inference locally on your CPU in pure Rust (`candle`). **Zero session text, embeddings or queries ever leave your machine.**
- **Double secret redaction**: Inline base64 blobs are stripped and secrets (`sk-ant-…`, `sk-…`, `ghp_…`, `github_pat_…`, `AKIA…`, `AGE-SECRET-KEY-…`, `Bearer …`, JWTs, PEM private keys, URL credentials and `api_key`/`password`/`secret` assignments) are masked with `***` **before** any chunk text, FTS token or vector is written to SQLite or synced — and masked **a second time** before `hibernut recall`, the UI or MCP `recall_memory` returns any text.
- **`age` (X25519) encryption everywhere off‑device**: Both raw session packs and cross‑device memory packs are encrypted locally with `age` (X25519) before upload. Choose a private backup destination you control (your own drive, NAS or private bucket).
- **Zero servers & privacy‑safe Share Cards**: Nothing is sent to any hibernut server. Usage Share Cards are rendered locally in `<canvas>` and never include folder paths, hostnames, emails or session titles. Optional once‑a‑day GitHub release checks send no personal data and verify updates against SHA‑256 checksums.

## FAQ

<details>
<summary><strong>Can I still search and recall decisions from sessions that were put away?</strong></summary>

Yes. When hibernut puts a session away, its double‑redacted text chunks and quantized vectors remain in your compact local memory index (and sync encrypted to your backup location). Both the unified **Find** tab, `hibernut recall`, and MCP `recall_memory` search **`On hand`** and **`Put away`** sessions together in milliseconds. You only need to **Wake** a session when you want to resume chatting in it.

</details>

<details>
<summary><strong>What happens if I don't add a backup drive or NAS?</strong></summary>

hibernut works out of the box in pure local mode: sessions unopened for 30 days are losslessly compressed in place on your computer, and you can wake them offline with one click. Whenever you want to reclaim 100% of those gigabytes (typically 15–30 GB of screenshot‑heavy transcripts) or sync memory across computers, add a backup folder, NAS, WebDAV, S3 bucket or Google Drive in **Settings**, and hibernut will offload `age`‑encrypted packs there automatically.

</details>

<details>
<summary><strong>Can I change the 30‑day automatic policy or turn it off?</strong></summary>

Yes. Open **Settings → Automatic Butler** to pick `7`, `14`, `30` or `90` unopened days, choose between automatic, local‑only compression or backup offload (`put_away_mode`), or toggle automatic put‑away off (`hibernut settings auto-archive off`).

</details>

<details>
<summary><strong>Does semantic memory slow down my laptop or bloat the app?</strong></summary>

No. The installer stays ~14 MB and sub‑millisecond keyword/BM25 recall works immediately. When you opt into semantic recall (`hibernut memory enable`), the ~223 MB multilingual model is cached locally once, and backfill runs in small batches on a background‑priority thread (efficiency cores, pausable anytime) so fans stay quiet.

</details>

<details>
<summary><strong>I got a new computer. How do I get my sessions and memory back?</strong></summary>

Install hibernut and point it at the same backup location. It picks up the `age` key next to your backups, syncs your encrypted memory packs so `hibernut recall` searches your entire history right away, and lists every put‑away session ready to wake on demand.

</details>

<details>
<summary><strong>How do I use Google Drive, and where does hibernut store local data?</strong></summary>

For Google Drive, create a "Desktop app" OAuth client in the [Google Cloud console](https://console.cloud.google.com/apis/credentials), enable the Drive API, and run `hibernut dest add gdrive --client-id … --client-secret …` (`drive.file` scope only). Local index data and downloaded model weights live in `~/Library/Application Support/hibernut` (macOS), `%LOCALAPPDATA%\hibernut` (Windows), or `~/.config/hibernut` & `~/.local/share/hibernut` (Linux), overridable via `HIBERNUT_HOME` and `HIBERNUT_MODEL_DIR`.

</details>

## Building

```sh
cargo build --release                       # CLI, web UI, MCP, TUI
cargo build --release -p hibernut-desktop   # desktop app (macOS / Windows)
cargo test
```

## Acknowledgements

- Inspired by [huggingface/funes](https://github.com/huggingface/funes) (Apache-2.0) for verbatim local agent memory recall.
- [LINUX DO](https://linux.do)

## License

[MIT](LICENSE)
