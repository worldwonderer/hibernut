<div align="center">

<a href="https://hibernut.com"><img src="assets/logo.svg" width="88" alt="hibernut"></a>

# hibernut

### Recall every past decision. Track every token. Let old AI coding sessions hibernate.

**Verbatim cross‑tool memory, a deduplicated token ledger, and `age`‑encrypted backups**<br>
**for Claude Code, Codex and Antigravity — 100% local, freeing tens of GBs with one click.**

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=111111)](https://github.com/worldwonderer/hibernut/releases/latest) [![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE) ![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white) ![Windows](https://img.shields.io/badge/Windows-0078D4?logo=windows&logoColor=white) ![Linux](https://img.shields.io/badge/Linux_(CLI)-FCC624?logo=linux&logoColor=black)

**[Website](https://hibernut.com)** &nbsp;·&nbsp; **[Interactive Demo](docs/demo/index.html)** &nbsp;·&nbsp; **[Download](#quick-start)** &nbsp;·&nbsp; **[FAQ](#faq)** &nbsp;·&nbsp; **English** · [简体中文](README.zh-CN.md)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-en-dark.png">
  <img src="assets/readme/overview-en-light.png" width="860" alt="hibernut's overview: 721 sessions from Claude Code, Codex and Antigravity using 25.7 GB, backed up to a NAS, with 402 not opened for 7 days and the choice to Hibernate, Move out or Delete them">
</picture>

</div>

<br>

## Is hibernut for you?

AI coding sessions pile up quietly. Every conversation, tool output and screenshot stays on disk, and after a few months of daily use across Claude Code, Codex and Antigravity that's tens of gigabytes. Yet buried inside those old sessions are the exact reasons a module was designed a certain way, how an obscure race condition was fixed, and where hundreds of millions of tokens went — so `rm -rf` isn't an option either.

hibernut solves all three problems in one local app and CLI:

1. **Recall past decisions verbatim (`hibernut recall` + MCP `recall_memory`)** — Hybrid bilingual (English + Chinese + code identifiers) semantic + BM25 memory across Claude Code, Codex and Antigravity. Deterministic chunking with zero LLM summarization loss, zero API cost, double secret redaction, and exact provenance (`tool · project · date · session · turns`) — **even for sessions you've already hibernated or moved off your disk**.
2. **Usage & token ledger (`hibernut usage` + Usage tab)** — Accurate, request‑deduplicated token, cache hit rate and model breakdown across local and archived sessions, with offline list‑price cost estimates.
3. **Hibernate, move out & encrypted backup** — Back up to an external drive, NAS, WebDAV, S3‑compatible storage or Google Drive (`zstd`‑compressed, deduplicated and `age` X25519‑encrypted), free tens of GBs safely, wake any session back so `claude --resume` and `codex resume` just work, and sync encrypted memory packs alongside your backups so a new computer gets your memory immediately too.

Everything runs on your computer: no server, no account, no cloud API calls.

## Quick start

**1 · Install.**

| | |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg) (Apple silicon and Intel) |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe) (per user, no admin rights) |
| **Command line** (macOS / Linux) | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut isn't notarized by Apple yet. If macOS says it can't verify hibernut, open System Settings → Privacy & Security and click Open Anyway, once. The Windows installer also puts the `hibernut` command on your PATH. All files and checksums are on the [releases page](https://github.com/worldwonderer/hibernut/releases).</sub>

**2 · Add a backup location & enable local memory.** Open hibernut, go to **Settings → Add a backup location** to pick a folder on a drive or NAS (or WebDAV / S3), and open **Memory** to enable the local embedding model (keyword/BM25 recall already works immediately before downloading).

**3 · Recall, inspect usage, and clear old sessions.** Ask questions across all your tools, see where your tokens went, and move old sessions off your SSD without losing a single answer.

Or from the terminal:

```sh
# 1. Verbatim cross-tool memory & MCP for your AI agents
hibernut memory enable                                  # download local bilingual embedding model once
hibernut recall "Why did we pick SKIP LOCKED over Redis?"
hibernut recall "SQLITE_BUSY_SNAPSHOT 517" --agent agy  # filter by tool, --project, --since 30d
hibernut memory                                         # index status, chunk count and size
hibernut mcp install claude codex                       # give Claude Code & Codex recall_memory (also agy)

# 2. Token & cache ledger
hibernut usage                                          # tokens used in the last 30 days, by model
hibernut usage --by request                             # latest requests one by one, with model & time

# 3. Encrypted backup, hibernate, move out & wake
hibernut                                                # what's here and how much disk you can free
hibernut dest add folder /Volumes/Backup                # where backups go (also webdav, s3, gdrive)
hibernut archive                                        # hibernate sessions not opened for 7 days
hibernut archive --move                                 # …or move them off disk (memory stays searchable!)
hibernut archive --move --hibernated                    # move out what's already hibernating
hibernut restore 2c81                                   # wake one up (ids can be shortened)
hibernut search "payment callback"                      # search session titles & snippets
hibernut service install                                # back up & index gently in the background
hibernut update                                         # update to the latest version
```

`hibernut --help` lists the rest: `export`, `versions`, `delete`, `sync`, `verify`, `tui`.

## What it does

### 1 · Recall past decisions verbatim

LLM‑summarized memory drops exact error codes, flags and trade‑offs, and costs API tokens on every session. hibernut indexes your actual conversation turns deterministically on your own CPU:

- **Hybrid bilingual + code retrieval**: Combines `int8`‑quantized multilingual semantic vectors with CJK‑ and code‑identifier‑aware `FTS5` BM25, fused via Reciprocal Rank Fusion (RRF), exact‑phrase reranking and gentle recency boost. Ask in English, Chinese or paste a stack‑trace code, and find the exact turn across Claude Code, Codex and Antigravity.
- **Full provenance & surrounding turns**: Every hit tells you `tool · project · date · session id · turn range` and attaches `±1` neighboring chunks so you see both the question and the verified outcome — with one click (or `hibernut show <id>`) to read the whole conversation.
- **Works after sessions are moved off disk**: Memory chunks, CJK/code `FTS5` tokens and `int8` vectors live in a compact local SQLite index — typically **`<0.8%` of raw screenshot‑heavy session disk usage** (~85 MB index and ~20 MB `age`‑encrypted sync packs for ~12 GB / 28k chunks of raw sessions, with `int8` vectors taking just ~13 MB), querying in **~20–55 ms** on Apple silicon (~0.5 ms in BM25‑only mode). You can move 25 GB of old sessions onto a NAS and still recall every architectural decision offline.
- **Graceful zero‑bloat startup**: The binary stays **~14 MB** (pure Rust, zero bundled weights or C++ runtime dylibs). Sub‑millisecond keyword and exact‑identifier BM25 recall works immediately; running `hibernut memory enable` (or clicking Enable in the **Memory** tab) downloads `ibm-granite/granite-embedding-107m-multilingual` (~223 MB, Apache‑2.0) once and backfills on low‑priority efficiency cores so fans stay quiet.

### 2 · Let your AI remember across tools (MCP)

```sh
hibernut mcp install claude codex
```

Registers hibernut's local MCP server (`claude`, `codex`, or `agy`). Your AI assistant gets `recall_memory`, `search_sessions`, `read_session` and `session_stats` — all strictly read‑only and double‑redacted — so Codex can check why Claude Code changed a database constraint last month, or Antigravity can look up how Codex fixed a linker error. Anything that touches files on disk (`restore_session`, `archive_sessions`) creates a pending request that waits for your approval in hibernut.

### 3 · See where your tokens go

The **Usage** page (and `hibernut usage`) adds up tokens by model, tool and day: input, output, cache hit rate and requests, with the cost estimated at API list prices. The **Requests** tab (`hibernut usage --by request`) lists every single request: its model, effort, tokens, time taken, cost and the session it came from.

Numbers come straight from the session files on your computer. Each request is deduplicated and counted once — sub‑agents and `codex exec` runs included. Prices are built in, so nothing goes online. Your ledger stays intact even after sessions are hibernated, moved out or deleted.

### 4 · Three choices for old sessions

| | Where it lives | What it frees | Memory & coming back |
| :-- | :-- | :-- | :-- |
| **Hibernate** | Compressed, on this computer + backup | Some (sessions are mostly screenshots, so about 10–30%) | Recall works offline; wake with one click offline |
| **Move out** | Only in your backup location | **100% of raw session files** | **Recall still works locally**; wake with one click from backup |
| **Delete** | Nowhere, backups & memory cleared | All of it | Gone for good |

Originals are removed only after the backup copy has been read back and matched hash for hash. Sessions used in the last 30 minutes are skipped. When your disk is nearly full, work runs in small batches and stops before space runs out.

### 5 · Backups, waking and several computers

- **Backups that stay out of your way**: Sessions are split into content‑addressed chunks, deduplicated across every session, packed, compressed with `zstd` and encrypted with `age` before they are written to your backup location. When a tool rewrites or truncates a session, earlier versions are preserved (`hibernut versions <id>`).
- **Wake and keep going**: Waking puts every file back where the tool expects it — Claude Code's transcript with tool results and sub‑agents, Codex rollouts with spawned threads, Antigravity's conversation and its `brain` folder — and prints the exact resume command. If the project folder moved, hibernut asks where it went (`--map OLD=NEW`).
- **Several computers, shared memory**: Add the same backup location on another computer and hibernut picks up the `age` key stored there automatically. Encrypted memory packs sync alongside your session backups (`hibernut sync`), so your second computer can immediately run `hibernut recall` across all machines without downloading tens of gigabytes of raw screenshots first. Sign‑ins never leave the computer they belong to.

## Supported tools

| Tool | Sessions read from | Continue with |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex** (app, IDE and CLI) | `~/.codex/sessions`, `~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity** (app and `agy`) | `~/.gemini/antigravity`, `~/.gemini/antigravity-cli` | open it in Antigravity |

Only the conversations each tool lists count as sessions: `codex exec` runs and helper threads are left alone on disk (while still counted accurately in **Usage**).

## Privacy and safety

- **Read‑only access to tool folders**: Sessions are only read during scanning, usage counting and memory indexing. Hibernate and Move out remove originals only after a verified backup copy has been read back hash for hash.
- **Never touches credentials**: hibernut never reads, indexes or copies sign‑ins (`~/.codex/auth.json`, OAuth tokens, `~/.claude.json` account data).
- **On‑demand local embedding model**: When you enable semantic vector recall (`hibernut memory enable`), hibernut downloads the open `ibm-granite/granite-embedding-107m-multilingual` weights (~223 MB, Apache‑2.0; overridable via `HIBERNUT_MEMORY_MODEL`) once from Hugging Face (respecting `HF_ENDPOINT` and `HIBERNUT_MODEL_DIR`) into your local data folder and runs inference 100% locally on your CPU in pure Rust (`candle`). **Zero session text, embeddings or recall queries ever leave your machine.** Before downloading the model, keyword/BM25 recall works completely offline.
- **Double secret redaction**: Inline base64 blobs are stripped and secrets (`sk-ant-…`, `sk-…`, `ghp_…`, `github_pat_…`, `AKIA…`, `AGE-SECRET-KEY-…`, `Bearer …`, JWTs, private keys, URL credentials and `api_key`/`password`/`secret` assignments) are masked with `***` **before** any chunk text, FTS token or vector is stored in SQLite or synced — and masked **a second time** before `hibernut recall`, the web UI or MCP `recall_memory` returns any text.
- **`age` (X25519) encryption everywhere off‑device**: Both raw session packs and cross‑device synced memory packs are encrypted locally with `age` (X25519) before upload. The key is stored on your computer and next to your backups so your other computers can open them. Pick a backup location only you can read: your own drive or NAS, or a private bucket.
- **No hibernut server**: Nothing is sent anywhere except the backup locations you configure, the optional one‑time model weight download from Hugging Face, and a once‑a‑day GitHub release check (which sends nothing about you or your sessions and can be turned off in Settings). Updates are verified against SHA‑256 checksums before installing.

## FAQ

<details>
<summary><strong>Can I still recall decisions from sessions I moved off my disk?</strong></summary>

Yes. When hibernut backs up or moves a session out, its double‑redacted text chunks and quantized vectors stay in your compact local memory index (and sync encrypted to your backup location). `hibernut recall`, the **Memory** tab and MCP `recall_memory` search moved‑out sessions in milliseconds; you only need to **Wake** a session when you want to continue chatting in it.

</details>

<details>
<summary><strong>Does semantic memory slow down my laptop or bloat the installer?</strong></summary>

No. The binary stays ~14 MB and sub‑millisecond BM25 recall works immediately. When you opt into semantic recall (`hibernut memory enable`), the ~223 MB multilingual model is cached locally once, and backfill runs in small batches on a background‑priority thread (efficiency cores, pausable anytime) so the UI stays responsive and fans stay quiet.

</details>

<details>
<summary><strong>Why does Hibernate save less disk space than Move out?</strong></summary>

Compression is lossless. Text shrinks 3–5×, but most of a session's size is base64 screenshots, which barely shrink, so a whole session usually gets 1.1–1.5×. Overview estimates the saving from your own sessions before you commit. If you want all the gigabytes back while keeping full verbatim memory recall, use **Move out**.

</details>

<details>
<summary><strong>Will the first launch fill up my disk?</strong></summary>

No. hibernut doesn't back up anything until you add a backup location, and backups are written there, not to your computer.

</details>

<details>
<summary><strong>I got a new computer. How do I get my sessions and memory back?</strong></summary>

Install hibernut and add the same backup location. It picks up the key next to your backups, syncs your encrypted memory packs so `hibernut recall` works across your history right away, and lists every backed‑up session ready to wake on demand.

</details>

<details>
<summary><strong>How do I use Google Drive?</strong></summary>

Google requires your own OAuth client: create one ("Desktop app") in the [Google Cloud console](https://console.cloud.google.com/apis/credentials), enable the Drive API, then run `hibernut dest add gdrive --client-id … --client-secret …`. hibernut only asks for the `drive.file` scope.

</details>

<details>
<summary><strong>Where does hibernut keep its own data and local model?</strong></summary>

`~/Library/Application Support/hibernut` on macOS, `%LOCALAPPDATA%\hibernut` on Windows, `~/.config/hibernut` and `~/.local/share/hibernut` on Linux. Set `HIBERNUT_HOME` to use another data folder, or `HIBERNUT_MODEL_DIR` to share/relocate the downloaded local embedding model.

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
