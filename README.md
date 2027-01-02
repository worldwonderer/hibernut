<div align="center">

<a href="https://hibernut.com"><img src="assets/logo.svg" width="76" alt="hibernut"></a>

# hibernut

**Encrypted archive, verbatim offline search, MCP recall, and token analytics**<br>
**for Claude Code, Codex, and Antigravity.**

Reclaim gigabytes of disk space without losing a single past fix or architectural decision.<br>
Runs 100% locally on your machine — no account, cloud server, or external drive required.

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=18181B)](https://github.com/worldwonderer/hibernut/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-18181B)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-52525B)

**[Website](https://hibernut.com)** &nbsp;·&nbsp; **[Interactive Preview](https://hibernut.com/#app-preview)** &nbsp;·&nbsp; **[Quick Start](#quick-start)** &nbsp;·&nbsp; **[AI Tools & MCP](#2--ai-tool-integration-mcp--agent-skill)** &nbsp;·&nbsp; **[FAQ](#faq)** &nbsp;·&nbsp; **English** · [简体中文](README.zh-CN.md)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-en-dark.png">
  <img src="assets/readme/overview-en-light.png" width="880" alt="hibernut Overview showing archived sessions, reclaimed disk space, searchable sessions, and 30-day token usage across Claude Code, Codex, and Antigravity">
</picture>

</div>

<br>

## Why hibernut?

AI coding agents write every turn, tool output, sub-agent transcript, and pasted screenshot to local disk. Across daily work in **Claude Code**, **Codex**, and **Antigravity**, session folders quickly grow to tens of gigabytes — while Claude Code silently purges sessions untouched for 30 days by default (`cleanupPeriodDays`).

Those transcripts are also your engineering logbook: how you tracked down a blank page after a production Vite build, why you chose a specific migration constraint, and where billions of tokens went.

**hibernut** manages your entire AI coding history around two clean states — **Active** and **Archived**:

- **Verified encrypted archiving**: Compress, deduplicate, and encrypt old sessions with `zstd` and `age`, manually or automatically after an inactivity window you choose. Originals are deleted only after the stored archive is read back and verified by `BLAKE3` hash.
- **Unified offline search**: Search active and archived sessions together across all three tools in milliseconds — verbatim via SQLite `FTS5` or semantically via an optional local multilingual embedding model.
- **Byte-exact restore & cross-tool handoff**: Restore any archived session to its original path with a ready-to-run resume command (`claude --resume`, `codex resume`, `agy --resume`), or export a secret-redacted brief to continue the work in a different AI tool.
- **MCP recall & Agent Skill**: Let Claude Code, Codex, and Antigravity query your past fixes and usage directly, while keeping archiving, deletion, and request approval strictly under human control.
- **Deduplicated token analytics**: Track input, output, cache reads, cache hit rate, and estimated API cost across tools, models, and projects — preserved even after sessions are archived — and export high-resolution PNG share cards locally.

## How it works

1. **Set your archiving policy.** On first launch, choose **Manual archive only** or **Auto-archive** sessions not modified for 30+ days, or sooner (usually 14+) if Claude Code would otherwise delete them first (configurable to 7, 14, 30, or 90 days in Settings). Nothing is touched until you choose. Optionally attach a backup destination — local folder, external drive, NAS, WebDAV, S3-compatible object storage, or Google Drive.
2. **Review and archive safely.** Inspect eligible sessions and uncheck any you want to keep active. hibernut chunks, compresses, encrypts, writes, and re-verifies every session by `BLAKE3` checksum before removing the original files.
3. **Search and inspect transcripts.** Press `⌘K` (or `/`) to search across every tool and both session states, filtered by agent, project, or time range. Jump straight to the matching turn, use `⌘F` / `Ctrl+F` across the full transcript, browse your prompt outline via **Your questions**, and view embedded images from Claude Code and Codex sessions.
4. **Resume or hand off.** Click **Restore** to put every session file back in place with byte-level verification and copy the exact CLI resume command. Switching agents? **Copy for another tool** generates a compact, secret-masked context summary ready to paste.

## Quick start

### 1 · Install

| Platform | Download / Install Command |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg) (Universal: Apple silicon & Intel) |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe) (Per-user installer, no admin rights required) |
| **CLI** (macOS / Linux) | `curl -fsSL https://hibernut.com/install.sh \| sh` |

Every release publishes SHA-256 checksums in [SHA256SUMS.txt](https://github.com/worldwonderer/hibernut/releases/latest/download/SHA256SUMS.txt). Verify downloads with `shasum -a 256 hibernut-macos.dmg` on macOS/Linux or `Get-FileHash hibernut-windows-setup.exe` in PowerShell.

> [!NOTE]
> **First launch on macOS.** Because the desktop app is not Apple-notarized yet, macOS Gatekeeper prompts once on first launch:
> 1. Drag **hibernut** into **Applications**, open it once, and dismiss the warning dialog.
> 2. Open **System Settings → Privacy & Security**, scroll to **Security**, and click **Open Anyway** next to hibernut (available for ~1 hour after the blocked launch).
> 3. Confirm with your macOS login password.
>
> *(On macOS 11–12, use **System Preferences → Security & Privacy → General**. The CLI binary installed via `install.sh` does not trigger Gatekeeper.)*

The Windows installer adds `hibernut` to your user `PATH` automatically. On macOS, the `.app` bundle does not modify shell `PATH`; run the `curl` installer above if you also want the `hibernut` CLI in your terminal.

### 2 · First-run setup

Choose **Manual archive only** or **Auto-archive inactive sessions**, and optionally add a backup destination. Without an external destination, archived packs remain encrypted and compressed on your local disk for offline restore (freeing space without creating a second physical copy).

If you use **Claude Code**, choose **Auto-archive** on the welcome screen, which then suggests **14 days**, or add a backup destination so sessions are captured before Claude Code's default 30-day cleanup removes them. Full-text search works immediately; optional **semantic search** downloads a one-time 223 MB local model.

### 3 · Command-line workflow

```sh
# Inspect sessions and disk usage
hibernut status                              # active/archived counts, disk usage, 30-day tokens
hibernut sessions --can-archive              # list sessions currently eligible for archiving

# Configure policy and archive
hibernut settings auto-archive off           # manual only; or 7d, 14d, 30d, 90d
hibernut key export ~/hibernut-key.txt       # export your recovery key, then store it off-machine
hibernut archive --dry-run                   # preview which sessions would be archived
hibernut archive                             # interactive confirmation; add --yes in user scripts

# Search, read, and restore
hibernut recall "blank page after production build"
hibernut recall "SameSite cookie" --agent codex --since 30d
hibernut search SameSite cookie              # list sessions containing all terms
hibernut show 4b9e1c2a                       # read a transcript in the terminal
hibernut restore 4b9e1c2a                    # restore files and print the exact resume command
hibernut export 4b9e1c2a --brief             # compact, redacted summary to paste into another tool

# Token usage analytics
hibernut usage                               # 30-day breakdown by model
hibernut usage --range today --by request    # inspect individual logged requests

# Optional: backup targets, semantic search, AI tool integration, background daemon
hibernut dest add folder /Volumes/Backup     # add a backup target (prompts for backup passphrase)
hibernut backup                              # run an incremental backup immediately
hibernut semantic enable                     # download the 223 MB model and build vector index
hibernut mcp install claude codex            # register the local MCP server with your AI tools
hibernut service install                     # run scheduled backup and auto-archive at login
```

- **`recall` vs. `search`**: `recall` ranks specific conversation passages (including partial keyword matches and tool call/output snippets — preserving the first 300 and last 600 characters of long outputs where error traces appear). `search` matches whole sessions containing every query term in titles or user/assistant messages; wrap exact phrases in nested quotes (`hibernut search '"SameSite cookie"'`). `archive --query` uses the same matching rules as `search`.
- **Reading & exporting**: `show` truncates individual messages over 2,000 characters with a notice; `export` writes the complete conversation as Markdown. `export --brief` (and **Copy for another tool** in the UI) extracts the initial prompt plus recent turns (up to 16,000 characters, omitting raw tool outputs and masking secrets).
- **Session IDs & background service**: Commands accept unique session ID prefixes (such as `4b9e1c2a` from `hibernut sessions`). Automatic archiving runs while the desktop app is open (including in the menu bar / system tray) or via `hibernut service install`, and activates only after you save your recovery key. Running `hibernut init` scans your library and enables the 30-day auto-archive default unless `auto-archive` was already configured.

<details>
<summary><strong>Scripting & JSON output</strong></summary>

`status`, `sessions`, `search`, `recall`, `archive`, `restore`, `backup`, `sync`, `devices`, `usage`, and `semantic status` all support `--json`, emitting a single JSON document on `stdout` (even on error) while routing progress and interactive prompts to `stderr`:

```sh
hibernut sessions --can-archive --json | jq -r '.items[] | "\(.session_id)  \(.size)"'
hibernut archive --yes --json | jq '{archived: (.archived | length), failed: (.failed | length), freed}'
```

- `archive`, `backup`, and `sync` exit with status `1` if any session fails or any backup destination is unreachable, while still printing the structured report. `delete` exits with `1` if any specified session was skipped.
- Until the recovery key has been saved, `archive` refuses non-interactive execution even with `--yes`; run `hibernut key export <file>` once beforehand.
- Supply the backup passphrase non-interactively via `HIBERNUT_PASSPHRASE` or `--passphrase-stdin`.

</details>

Run `hibernut --help` for additional commands including `versions`, `verify`, `prune`, `web`, and `tui`.

## Architecture & capabilities

### 1 · Verbatim session search

hibernut indexes raw transcripts directly rather than relying on lossy LLM summaries, preserving exact error codes, compiler flags, file paths, and rationale.

- **Hybrid FTS5 + local vectors**: Custom SQLite `FTS5` tokenization handles Simplified↔Traditional Chinese equivalence, camelCase/snake_case identifiers, and punctuation-heavy tokens (`C++`, `C#`, `.env`). Enabling semantic search layers `int8` vector embeddings on top, labeling each hit by exact term match or semantic similarity.
- ** traceable provenance**: Every result includes tool, project path, timestamp, session ID, message numbers, and neighboring turns before and after the match.
- **Transparent indexing progress**: While background indexing is underway, hibernut always reports exact searchable session coverage.
- **Zero-network search**: The multilingual embedding model (`ibm-granite/granite-embedding-107m-multilingual`, 223 MB, Apache-2.0) runs locally on CPU at low thread priority and can be paused anytime. Queries never leave your machine.

### 2 · AI tool integration (MCP & Agent Skill)

Register hibernut's local stdio MCP server with Claude Code and Codex in one command:

```sh
hibernut mcp install claude codex
```

For **Antigravity**, add the server entry to `~/.gemini/config/mcp_config.json` (`hibernut mcp install agy` prints the snippet with your exact binary path, or copy it from **Settings → AI tools (MCP) → Add to Antigravity**):

```json
{
  "mcpServers": {
    "hibernut": {
      "command": "/Users/you/.local/bin/hibernut",
      "args": ["mcp"]
    }
  }
}
```

| MCP Tools | Permission Model |
| :-- | :-- |
| `recall_sessions`, `search_sessions`, `read_session`, `session_stats`, `check_request` | **Read-only** — execute immediately with secret masking applied |
| `restore_session`, `archive_sessions` | **Approval-gated** — queue a pending request; nothing changes on disk until you approve it in the hibernut window or run `hibernut approve` in your own terminal |

`recall_sessions` and `read_session` cap output at ~8,000 tokens per call; messages over 4,000 characters are truncated with offset hints so the agent can paginate cleanly.

**Human-only safety boundary**: Disabling **AI access** in Settings blocks AI tools across both MCP and the `hibernut` CLI. Even when AI access is enabled, the CLI rejects `archive`, `delete`, `prune`, `approve`, `key`, `settings`, and `init` whenever invoked from an AI agent environment (`CLAUDECODE`, `CODEX_THREAD_ID`, `ANTIGRAVITY_CONVERSATION_ID`, `AI_AGENT`). This guardrail prevents accidental agent actions (not a malicious local binary running under your OS user).

**Agent Skill**: Teach Claude Code, Codex, and Antigravity *when* to consult hibernut — for past bug fixes, prior design decisions, monthly token spend, or session disk cleanup — while leaving destructive actions to you. Install hibernut first, then install the skill globally (requires Node.js):

```sh
npx skills add worldwonderer/hibernut -g
```

Or install directly as a **Claude Code plugin** (no Node.js required):

```sh
claude plugin install hibernut --marketplace worldwonderer/hibernut
```

*(Install either one, not both. For Codex, also configure the MCP server above so lookups work inside Codex's default sandbox without extra shell approvals. Note: `npx skills` is a third-party installer that records anonymous install counts; prefix with `DISABLE_TELEMETRY=1` to opt out. Any session snippet an AI tool reads becomes part of your active prompt context with that tool's model provider.)*

### 3 · Token usage & local share cards

The **Usage** view and `hibernut usage` aggregate input tokens, output tokens, cache reads, cache hit rates, and request counts by model, tool, day, or individual request across **Today**, **7 days**, **30 days**, or **All time**.

- **Honest cost estimation**: The estimated API cost is calculated from a built-in table of public API prices for reference (not your subscription invoice). Models without a known public price are flagged explicitly as **unpriced** rather than counted as `$0`. *(Claude Code omits certain internal background calls from local logs, so its own billing dashboard may read a few percent higher.)*
- **Private 2400×1350 PNG share cards**: Rendered locally in dark or light theme for your active filter scope. Project or session titles appear only when you explicitly filter by one (and can be toggled off), and custom model strings automatically strip file paths, hostnames, and email addresses.

### 4 · Archiving, verification, restore & multi-device sync

- **Verify-before-delete pipeline**: Sessions are split with content-defined chunking (FastCDC), deduplicated, compressed with `zstd`, and encrypted with `age` (X25519). hibernut reads back the written pack and verifies its `BLAKE3` digest before deleting any original file. On any I/O or verification error, originals remain untouched.
- **Flexible storage**: With a backup destination configured, archived packs are offloaded there by default so local disk space is reclaimed immediately (you can optionally retain a local compressed copy with **Settings → Keep archived sessions → Also on this computer**). Without a backup destination, encrypted packs live locally on your machine.
- **Active-work protections**: hibernut automatically skips sessions modified in the last 30 minutes, open Claude Code sessions (even if idle for days), sessions restored within the last 30 minutes, and base Codex sessions still referenced by a newer unarchived fork.
- **Complete restore**: Restoring reconstructs conversation logs, tool outputs, sub-agent transcripts, Codex fork chains, and Antigravity `brain` artifacts at their expected paths, verifying every restored file by `BLAKE3`. If a project directory moved, remap it via `--project-dir DIR` or `--map OLD=NEW`.
- **Multi-computer sync**: Point multiple machines at the same backup destination to search and restore sessions across devices. Always connect the existing destination *before* archiving on a second machine — two independently initialized backup repositories cannot be merged.

### 5 · Encryption keys & recovery

Every backup pack is encrypted with a locally generated `age` key. A second machine can unlock that repository in two ways:

| Credential | Backup Passphrase | Recovery Key |
| :-- | :-- | :-- |
| **Format** | User-chosen passphrase (minimum 8 characters), set when adding your first backup destination | Raw secret key (`AGE-SECRET-KEY-…`) generated on your machine |
| **Purpose** | Decrypts the wrapped key file stored in the backup destination so another computer can join | Unlocks all encrypted archives directly if you forget the passphrase |
| **How to use on a new machine** | Enter when attaching the existing backup destination | Run `hibernut key recover` first, then attach the backup destination |
| **Manage via CLI** | `hibernut key passphrase` | `hibernut key show`, `hibernut key export <file>` |

The raw encryption key is never stored in plaintext in any backup destination, and hibernut requires you to save the recovery key before removing original files for the first time. If you lose both credentials, the original machine that created the archive can still unlock it and set a new passphrase; if that machine is also lost, the encrypted backups cannot be decrypted by anyone.

## Performance benchmarks

Measured on an **Apple M4** using a `0.3.1` release build against a synthetic corpus of **600 sessions** (**1.1 GB** including embedded screenshots, **7,826 bilingual English & Chinese passages**). Latencies are medians:

| Operation | Full-Text (`FTS5`) | Full-Text + Semantic |
| :-- | :-- | :-- |
| In-app search (warm process) | ~14 ms | ~24 ms |
| `hibernut recall` (cold CLI process per run) | ~23 ms | ~250 ms |
| First MCP query after agent spawns `hibernut` | ~24 ms | ~240 ms |

Cold CLI and initial MCP runs include opening SQLite, checking for newly modified session files, and loading the local embedding model when semantic search is enabled. Initial full-text indexing of all 600 sessions completed in **~3 seconds** (subsequent scans index deltas only). The Apple silicon CLI binary is **16 MB**; the optional semantic model is a separate **223 MB** download.

## Supported AI coding tools

| Tool | Session Directories Indexed | Resume Action After Restore |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex** (App, IDE & CLI) | `~/.codex/sessions`, `~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity** (Desktop App) | `~/.gemini/antigravity` | Open directly in Antigravity |
| **Antigravity CLI** (`agy`) | `~/.gemini/antigravity-cli` | `agy --resume <id>` |

- hibernut prints the complete resume command (including `cd <project>` when required; formatted for PowerShell on Windows). Custom Claude Code or Codex paths can be configured via `hibernut settings claude-dir DIR` and `hibernut settings codex-dir DIR`.
- Legacy Antigravity `.pb` transcripts are archived and restored intact, though their binary payload is not text-indexed.
- Only primary user conversations appear in the session list: sub-agent threads archive alongside their parent session, while headless `codex exec` runs remain in place (both are counted in **Usage**).
- Symlinks inside session folders remain symlinks. External files referenced via symlink are snapshotted by value; symlinked external directories are neither copied nor removed.

## Privacy & security

- **Read-only scanning**: Listing sessions, searching transcripts, and computing token usage never modify your session directories. Originals are removed only during archiving after `BLAKE3` read-back verification succeeds.
- **Auth files untouched**: `~/.codex/auth.json`, `~/.claude.json`, and OAuth credentials are never read or backed up.
- **Encrypted at rest**: All archived session packs and synced search index packs are encrypted with `age` (X25519), both locally and in remote backup destinations.
- **Local search index (`index.db`)**: Stored unencrypted on your local disk so offline search stays instantaneous, restricted to your OS user account (`0600`/`0700`) alongside the `folders` file-name cache. Enable full-disk encryption (FileVault, BitLocker, or LUKS) to protect against physical device theft.
- **Multi-pass secret redaction**: Known API keys, tokens, private keys, recovery keys, URL credentials, and paired login/password lines are masked to `***` before indexing and again before UI rendering or MCP output. Because pattern matching cannot catch arbitrary secrets written in plain prose (e.g. `"my password is correcthorsebattery"`), treat the local index accordingly. Archived packs themselves are never modified, ensuring byte-identical restores.
- **Minimal network footprint**: Zero telemetry. Network requests occur only when syncing to backup destinations you configure, checking GitHub Releases once per day for SHA-256-verified updates (can be disabled), or downloading the optional semantic model from Hugging Face (or its mirror). Respects `HTTPS_PROXY` and macOS/Windows system HTTPS proxy settings while connecting directly to LAN hosts (SOCKS proxies are not supported).

## FAQ

<details>
<summary><strong>Are archived sessions still searchable?</strong></summary>

Yes. Transcript text remains indexed locally in `index.db`, so **Search**, `hibernut recall`, and connected AI tools search active and archived sessions together offline. You can read full archived conversations directly inside hibernut whenever their storage location is reachable; you only need **Restore** when you want to continue chatting inside the original AI tool.

</details>

<details>
<summary><strong>Do I need an external drive, NAS, or cloud bucket?</strong></summary>

No. Without a backup destination, hibernut stores encrypted, compressed archives right on your computer and restores them completely offline. Text transcripts compress heavily (embedded screenshots compress much less). Because local-only archiving keeps a single copy on the same drive, you can add an external or cloud backup destination anytime in **Settings** for hardware redundancy.

</details>

<details>
<summary><strong>Can I change the 30-day window or disable auto-archiving?</strong></summary>

Yes. Choose **7**, **14**, **30**, or **90 days** — or turn auto-archiving **Off** — in **Settings → Archiving**, or run `hibernut settings auto-archive 14d` / `off`. Inactivity is measured from the session file's last modification timestamp; reading a session in hibernut does not reset its age.

</details>

<details>
<summary><strong>How does hibernut interact with Claude Code's 30-day auto-cleanup?</strong></summary>

By default, Claude Code silently deletes CLI sessions untouched for 30 days (`cleanupPeriodDays`; sessions started in the Claude desktop app are exempt). Any session hibernut has already archived or backed up remains searchable and restorable. To ensure every Claude Code session is captured in time, pick one of three options (the first two require hibernut running in the menu bar/tray or via `hibernut service install`):

- Archive earlier than 30 days: `hibernut settings auto-archive 14d`
- Configure a backup destination so active sessions are backed up continuously before archiving
- Increase `cleanupPeriodDays` in `~/.claude/settings.json`

hibernut alerts you if your current settings leave a cleanup gap and never edits Claude Code's configuration behind your back. Because restored files retain their original modification timestamps, resume a restored Claude Code session promptly (its archived backup copy always remains safe).

</details>

<details>
<summary><strong>Does semantic search bloat the installer or drain battery?</strong></summary>

Neither. The embedding model is omitted from the app bundle; running `hibernut semantic enable` downloads it once (223 MB) and indexes transcripts in small, low-priority background batches that can be paused anytime. Full-text search works throughout.

</details>

<details>
<summary><strong>How do I migrate or sync across computers?</strong></summary>

Install hibernut on the second machine, attach the existing backup destination *before* archiving anything locally, and enter your backup passphrase (or run `hibernut key recover` with your recovery key if you forgot the passphrase). After the initial sync, all sessions from every linked machine are searchable and restorable.

</details>

<details>
<summary><strong>How do I connect Google Drive, and where does hibernut store local data?</strong></summary>

Create a **Desktop app** OAuth client in the [Google Cloud Console](https://console.cloud.google.com/apis/credentials), enable the Google Drive API, and run `hibernut dest add gdrive --client-id … --client-secret …`. hibernut requests only the `drive.file` scope (access restricted to files it creates).

Local configuration and index files live in:
- **macOS**: `~/Library/Application Support/hibernut`
- **Windows**: `%LOCALAPPDATA%\hibernut`
- **Linux**: `~/.config/hibernut` and `~/.local/share/hibernut`

Override these paths with `HIBERNUT_HOME` and `HIBERNUT_MODEL_DIR`.

</details>

## Build from source

```sh
cargo build --release                       # CLI, local web UI, MCP server, TUI
cargo build --release -p hibernut-desktop   # native desktop tray app (macOS / Windows)
cargo test
```

## Acknowledgements

- Simplified↔Traditional Chinese character folding uses tables from [OpenCC](https://github.com/BYVoid/OpenCC) (Apache-2.0).
- Verbatim local recall of past sessions inspired by [huggingface/funes](https://github.com/huggingface/funes) (Apache-2.0).
- Community support from [LINUX DO](https://linux.do).

## License

[MIT](LICENSE)
