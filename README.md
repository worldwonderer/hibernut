<div align="center">

<a href="https://hibernut.com"><img src="assets/logo.svg" width="76" alt="hibernut"></a>

# hibernut

**Local session archiver, verbatim recall index, and deduplicated token ledger**<br>
**for Claude Code, Codex, and Antigravity.**

Auto‑archive 30‑day inactive sessions (`age`‑encrypted, freeing tens of GBs), search every past fix offline, and restore any conversation in one click.

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=18181B)](https://github.com/worldwonderer/hibernut/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-18181B)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-52525B)

**[Website](https://hibernut.com)** &nbsp;·&nbsp; **[Interactive Demo](docs/demo/index.html)** &nbsp;·&nbsp; **[Quick Start](#quick-start)** &nbsp;·&nbsp; **[FAQ](#faq)** &nbsp;·&nbsp; **English** · [简体中文](README.zh-CN.md)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-en-dark.png">
  <img src="assets/readme/overview-en-light.png" width="880" alt="hibernut Overview: auto-archive summary, verbatim memory index, monthly deduplicated token ledger, and sessions across Claude Code, Codex, and Antigravity">
</picture>

</div>

<br>

## Why hibernut?

AI coding sessions pile up quietly. Every transcript, tool output, and inline base64 screenshot stays on disk — across **Claude Code**, **Codex**, and **Antigravity**, a few months of daily work easily reaches 20–30 GB. Yet inside those sessions are the exact fixes you need next week: how you resolved a blank screen after a production build, which environment variables made local OAuth work, or where hundreds of millions of tokens actually went.

In **hibernut**, every session is either **Active** or **Archived**:

- **30‑day auto‑archive** compresses and `age`‑encrypts inactive sessions automatically, freeing tens of gigabytes without asking you to babysit storage tiers.
- **Verbatim cross‑tool memory** keeps every turn searchable offline in milliseconds — even after the raw session files have been archived and removed locally.
- **Deduplicated token ledger** audits input, output, cache reads, and offline API list‑price equivalents across tools and sub‑agents, with a 1‑click `2×` Retina **Usage Share Card** PNG export.
- **1‑click Restore** (`hibernut restore` / clicking **Restore & resume**) puts the full transcript and sub‑agent history back in place so `claude --resume` and `codex resume` work immediately.

Everything runs locally on your machine: no server, no account, and zero cloud LLM API calls.

## How it works

1. **Install & configure once** — Run purely locally out of the box, or optionally point hibernut at a backup folder on an external drive, NAS, WebDAV, S3‑compatible bucket, or Google Drive. Sessions unopened for **30 days** are automatically archived:
   > *"Archived 402 inactive sessions, freeing 18.2 GB. Restore anytime in one click."*
2. **See memory & monthly ledger** — Open **Overview** to two numbers at a glance:
   - **Verbatim Memory** — deterministic local full‑text and multilingual semantic search across Claude Code, Codex, and Antigravity (zero LLM summarization loss, zero API cost).
   - **Monthly Usage Ledger** — request‑deduplicated tokens, cache hit rate, and offline list‑price equivalent, plus an editorial **Usage Share Card** PNG rendered locally on `<canvas>` (zero paths, hostnames, or session titles).
3. **Find & Restore** — One unified search bar (`⌘K` / `/`) ranks **Active** and **Archived** sessions together. Search a bug you fixed, an env var that worked, or a forgotten command, and click **Restore & resume** whenever you want to pick up the thread.

## Quick start

**1 · Install**

| Platform | Download / Command |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg) (Apple silicon & Intel) |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe) (per‑user, no admin rights) |
| **CLI** (macOS / Linux) | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut is not notarized by Apple yet. If macOS says it cannot verify hibernut, open System Settings → Privacy & Security and click Open Anyway once. The Windows installer also adds `hibernut` to your PATH. Checksums are published on [Releases](https://github.com/worldwonderer/hibernut/releases).</sub>

**2 · Optional backup location (or skip in one click)** — On first launch, select a folder on an external drive/NAS to reclaim 100% of archived raw session space and sync across machines, or click **Skip (local store)** to start immediately. Full‑text search works right away; clicking **Enable semantic search** downloads the local multilingual embedding model once in the background.

**3 · CLI workflow**

```sh
# 1. Configure optional encrypted archive location & background service
hibernut                                                # overview: active, archived, freed GB & 30d token ledger
hibernut dest add folder /Volumes/Backup                # optional: offload & age-encrypt to drive/NAS/webdav/s3/gdrive
hibernut memory enable                                  # download local bilingual embedding model once (223.1 MB)
hibernut mcp install claude codex                       # register read-only recall_memory MCP for Claude Code & Codex
hibernut service install                                # run 30-day auto-archive & background indexing automatically
hibernut archive --yes                                  # batch archive immediately (--yes / -y for scripts & CI; --dry-run to preview)

# 2. Inspect memory index & deduplicated token ledger
hibernut memory                                         # searchable sessions, verbatim passages & compact index size
hibernut usage                                          # 30-day tokens, cache hit rate & list-price equiv. by model
hibernut usage --by request                             # audit individual requests with model, duration & session

# 3. Unified recall across Active + Archived sessions & 1-step Restore
hibernut recall "How did we fix the blank screen after production build?"
hibernut recall "CORS SameSite cookie" --agent agy      # filter by --agent, --project, --since 30d
hibernut restore 4b9e                                   # 1-step restore -> puts transcript back & prints resume command
```

Custom archive schedule? Adjust the inactivity window (`7`, `14`, `30`, or `90` days) or toggle auto‑archive anytime in **Settings → Auto‑Archive** (`hibernut settings auto-archive off`). Run `hibernut --help` for `search`, `show`, `sync`, `export`, `versions`, `verify`, `tui`, and `update`.

## Under the hood

### 1 · Verbatim cross‑tool memory (even after archiving)

LLM‑summarized memory tools smooth over exact error codes, config flags, and trade‑offs while burning extra API tokens. hibernut indexes your actual conversation turns deterministically on your own CPU:

- **Semantic + Full‑text retrieval**: Combines `int8`‑quantized multilingual vectors with CJK‑ and code‑identifier‑aware SQLite `FTS5` ranking, fused via Reciprocal Rank Fusion (RRF), exact‑phrase reranking, and gentle recency weighting. Search in English, Chinese, or paste an error code across Claude Code, Codex, and Antigravity.
- **Exact provenance & `±1` surrounding turns**: Every hit includes `tool · project · date · session id · turn range` plus neighboring turns so you see both the original symptom and the verified fix — whether the session is **Active** or **Archived**.
- **`< 0.8%` disk footprint**: Inline base64 screenshots are stripped before indexing, keeping double‑redacted text, `FTS5` postings, and `int8` vectors in a compact SQLite index (`~86 MB` full SQLite index and `12.7 MB` `int8` vector table for `11.74 GB` / `27,827` chunks of raw sessions). Queries complete in **`18–56 ms` `p50`** on Apple silicon (**`0.5 ms` `p50`** in full‑text mode).
- **5.2 MB macOS DMG (~14 MB CLI binary), quiet fans**: Pure Rust with zero bundled weights or external C++ runtime dylibs. Full‑text search works instantly; `hibernut memory enable` downloads `ibm-granite/granite-embedding-107m-multilingual` (`223.1 MB`, Apache‑2.0) once and embeds on `PRIO_DARWIN_BG` efficiency cores without blocking queries.

### 2 · Cross‑tool memory for your AI agents (MCP)

```sh
hibernut mcp install claude codex
```

Registers hibernut's local MCP server (`claude`, `codex`, or `agy`), exposing read‑only, double‑redacted `recall_memory`, `search_sessions`, `read_session`, and `session_stats` tools so Codex can check how Claude Code configured OAuth last month, or Antigravity can pull up the exact Dockerfile diff from an archived session. Any file‑changing MCP request requires explicit user confirmation inside hibernut.

### 3 · Deduplicated usage ledger & Editorial Usage Share Card

The **Usage** tab (and `hibernut usage`) aggregates input, output, cache reads, cache hit rate, and request counts by model, tool, day, or individual request (`hibernut usage --by request`), using built‑in offline API list prices. Every request is deduplicated and counted once — sub‑agents and `codex exec` runs included — and remains intact after sessions are archived.

Click **Usage Share Card** on **Overview** or **Usage** to export a `1200×675` (`2×` Retina) PNG in **Dark Obsidian** or **Warm Paper** (`7d` / `30d` / `All`), rendered locally on `<canvas>` with **zero directory paths, hostnames, emails, or session titles**.

### 4 · 30‑day auto‑archive, 1‑step restore & multi‑computer sync

- **Automatic 30‑day archive policy**:
  - **With a backup destination**: Inactive sessions are split into content‑addressed chunks, deduplicated across sessions, `zstd`‑compressed, `age` (X25519)‑encrypted, verified hash‑for‑hash on readback, and removed locally — **freeing 100% of raw session files** while keeping local recall and usage stats instant offline.
  - **Local store mode (no external drive required)**: Losslessly compresses older sessions in place so auto‑archive works out of the box and restores offline.
  - **Safe by design**: Sessions modified in the last 30 minutes are skipped. Permanent deletion never appears on main cards or lists — it is isolated behind the transcript detail `⋯` menu with mandatory two‑step confirmation.
- **1‑step Restore (`hibernut restore <id>`)**: Restores transcripts, tool outputs, sub‑agent rollouts, and Antigravity `brain` directories to the exact path each tool expects (supporting `--map OLD=NEW` if a project moved) and prints the ready `claude --resume <id>` or `codex resume <id>` command.
- **Multi‑computer memory & archive sync**: Point a second machine at the same backup folder and hibernut adopts the `age` key stored there and syncs encrypted memory packs (`hibernut sync`), enabling full `hibernut recall` across workstations without downloading gigabytes of raw screenshots first.

## Benchmarks

Empirical measurements on **Apple M4 Pro** across a real‑world `11.74 GB` multi‑tool corpus (`280` sessions, `51,136` turns, `27,827` chunks across Claude Code, Codex, and Antigravity) using `ibm-granite/granite-embedding-107m-multilingual` (`384d` `int8`‑quantized, pure‑Rust `candle` CPU inference):

| Metric | Measured on M4 Pro (`11.74 GB` / `27,827` chunks) |
| :-- | :-- |
| **App & model footprint** | `5.2 MB` macOS `.dmg` (`~14 MB` CLI binary); `223.1 MB` neural model downloaded once on demand |
| **Initial full‑text index (`FTS5`)** | **`3.2 s`** cold build (`280` sessions immediately searchable) |
| **Background neural vector backfill** | **`~9–10 chunks/s`** on `PRIO_DARWIN_BG` efficiency cores (non‑blocking, pausable anytime) |
| **Vector & total index overhead** | **`12.7 MB`** `int8` vector table (**`0.11%`** of raw) · **`~86 MB`** total SQLite index (**`< 0.8%`** of raw) |
| **Query latency (`p50`)** | **`18–56 ms`** hybrid (`Semantic + Full-text`) · **`0.5 ms`** `Full-text` only |
| **Recall accuracy (`Hit@3`)** | **`10 / 10`** across bilingual (EN + 简体中文) conceptual queries and exact error/code identifiers |

## Supported tools

| Tool | Sessions read from | Restore & continue with |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex** (app, IDE & CLI) | `~/.codex/sessions`, `~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity** (app & `agy`) | `~/.gemini/antigravity`, `~/.gemini/antigravity-cli` | open in Antigravity |

Only user‑facing conversations are listed as sessions: headless `codex exec` runs and helper threads stay untouched on disk while still being counted accurately in **Usage**.

## Privacy and safety

- **Read‑only on active tool directories**: Scanning, usage accounting, and memory indexing never mutate live session files. Archiving removes originals only after the compressed or encrypted backup copy is read back and verified hash‑for‑hash.
- **Never touches credentials**: hibernut never reads, indexes, or copies sign‑in files (`~/.codex/auth.json`, OAuth tokens, `~/.claude.json` account fields).
- **100% local embedding inference**: `hibernut memory enable` downloads `ibm-granite/granite-embedding-107m-multilingual` (~223 MB, Apache‑2.0; configurable via `HIBERNUT_MEMORY_MODEL`, `HF_ENDPOINT`, and `HIBERNUT_MODEL_DIR`) once and runs CPU inference locally in pure Rust (`candle`). **Zero session text, vectors, or queries ever leave your computer.**
- **Double secret redaction**: Inline base64 blobs are stripped and credentials (`sk-ant-…`, `sk-…`, `ghp_…`, `github_pat_…`, `AKIA…`, `AGE-SECRET-KEY-…`, `Bearer …`, JWTs, PEM private keys, URL credentials, and `api_key`/`password`/`secret` assignments) are masked with `***` **before** writing to SQLite or sync packs — and verified a **second time** before `hibernut recall`, the UI, or MCP `recall_memory` returns text.
- **`age` (X25519) encryption off‑device**: Both archived session packs and synced memory packs are encrypted locally with `age` (X25519) before upload.
- **Zero servers & privacy‑clean Share Cards**: Usage Share Cards render locally on `<canvas>` with zero directory paths, hostnames, emails, or session titles. Optional daily GitHub release checks send no personal data and verify SHA‑256 checksums.

## FAQ

<details>
<summary><strong>Can I still search fixes and decisions inside archived sessions?</strong></summary>

Yes. Archiving a session removes the bulky raw files while keeping its double‑redacted text passages and quantized vectors in your compact local recall index (and encrypted sync packs). **Find**, `hibernut recall`, and MCP `recall_memory` search **Active** and **Archived** sessions together in milliseconds. You only need to **Restore** a session when you want to continue chatting in it.

</details>

<details>
<summary><strong>Do I need an external drive or NAS to use hibernut?</strong></summary>

No. Skipping the backup folder runs hibernut in local store mode: sessions unopened for 30 days are losslessly compressed in place on your machine and restore offline in one click. Whenever you want to reclaim 100% of raw disk space (often 15–30 GB of screenshot‑heavy transcripts) or sync across computers, add a folder, NAS, WebDAV, S3 bucket, or Google Drive in **Settings**.

</details>

<details>
<summary><strong>Can I customize the 30‑day auto‑archive window or disable it?</strong></summary>

Yes. Open **Settings → Auto‑Archive** to select `7`, `14`, `30`, or `90` inactive days, choose your storage policy (**Free local space** vs. **Keep local offline copy**), or turn auto‑archive off (`hibernut settings auto-archive off`).

</details>

<details>
<summary><strong>Does semantic search bloat the installer or spin up laptop fans?</strong></summary>

No. The binary stays ~14 MB and sub‑millisecond full‑text search works immediately. Opting into semantic search (`hibernut memory enable`) caches the ~223 MB multilingual model once and embeds in small batches on low‑priority efficiency cores (pausable anytime).

</details>

<details>
<summary><strong>How do I restore my sessions and memory on a new computer?</strong></summary>

Install hibernut and point it at the same backup destination. It automatically adopts the `age` key stored next to your archives, syncs your encrypted memory packs so `hibernut recall` searches your entire history immediately, and lists every archived session ready to restore on demand.

</details>

<details>
<summary><strong>How do I configure Google Drive, and where is local data stored?</strong></summary>

For Google Drive, create a "Desktop app" OAuth client in the [Google Cloud Console](https://console.cloud.google.com/apis/credentials), enable the Drive API, and run `hibernut dest add gdrive --client-id … --client-secret …` (`drive.file` scope only). Local index data and model weights live in `~/Library/Application Support/hibernut` (macOS), `%LOCALAPPDATA%\hibernut` (Windows), or `~/.config/hibernut` and `~/.local/share/hibernut` (Linux), overridable via `HIBERNUT_HOME` and `HIBERNUT_MODEL_DIR`.

</details>

## Building

```sh
cargo build --release                       # CLI, web UI, MCP, TUI
cargo build --release -p hibernut-desktop   # desktop app (macOS / Windows)
cargo test
```

## Acknowledgements

- Inspired by [huggingface/funes](https://github.com/huggingface/funes) (Apache‑2.0) for verbatim local agent memory recall.
- [LINUX DO](https://linux.do)

## License

[MIT](LICENSE)
