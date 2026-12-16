<p align="center">
  <img src="assets/logo.svg" width="72" alt="">
</p>

<h1 align="center">hibernut</h1>

<p align="center"><b>Let old AI coding sessions hibernate. Wake them anytime.</b><br>
Back up, hibernate and clean up your <b>Claude Code</b>, <b>Codex</b> and <b>Antigravity</b> sessions.</p>

<p align="center"><a href="https://hibernut.com">hibernut.com</a> · <a href="README.zh-CN.md">简体中文</a></p>

---

Your AI coding sessions pile up fast: hundreds of transcripts, tool outputs and
SQLite files, often tens of gigabytes. Some of them hold the only record of why
a piece of code looks the way it does. hibernut keeps every one of them safe and
gets the old ones off your disk:

- **Back up** every session to a place you choose: an external drive, a NAS,
  WebDAV or S3‑compatible storage. Deduplicated, compressed and encrypted
  before it leaves your computer. Backups never take space on the computer
  itself.
- **Old sessions** (not opened for a week) get three clear choices:
  - **Hibernate**: compressed and kept on this computer, hidden from the tool
    until you wake it.
  - **Move out**: kept only in your backup location; nothing is left here.
  - **Delete**: gone for good, files and backups.

  Originals are only removed after the copy has been read back and matched
  byte for byte. **One click wakes a session** exactly where the tool expects
  it, so `claude --resume` / `codex resume` just work.
- **Search and read** everything, hibernated sessions included, in a local web
  UI, a TUI or the CLI.
- **History versions**: if a session file gets rewritten or truncated, the
  previous version is kept and pinned.
- **More than one copy**: a folder (external disk, NAS), WebDAV, any
  S3‑compatible storage (R2, B2, OSS, COS, MinIO) or Google Drive.
- **Several computers**: see and continue sessions from your other machines.
  Only session content is synced. Credentials never leave the machine they were
  created on, and each machine logs in to each tool on its own.
- **Let your AI read your history** through MCP: search and read past sessions,
  with secrets masked. Waking or hibernating needs your approval.

Everything runs locally. There is no hibernut server and no account.

## Install

**Desktop app** (recommended): a window for browsing and restoring sessions, a
menu bar / tray icon, and automatic backups in the background.

- macOS 11+ (Apple silicon and Intel): [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)
  — drag hibernut into Applications. This build isn't notarized yet: if macOS
  says it can't verify hibernut, open **System Settings → Privacy & Security**
  and click **Open Anyway** (once; on macOS 14 and earlier, right-click → **Open**
  also works).
- Windows 10/11: [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)
  — installs for your user only, no admin rights needed. It also puts the
  `hibernut` command on your PATH.

**Command line only** (macOS / Linux):

```bash
curl -fsSL https://hibernut.com/install.sh | sh

# or build from source
cargo install --git https://github.com/worldwonderer/hibernut hibernut
```

All downloads are on the [releases page](https://github.com/worldwonderer/hibernut/releases).
The macOS app also contains the CLI at `/Applications/hibernut.app/Contents/MacOS/hibernut`.

## Quick start

```bash
hibernut init                              # finds your sessions
hibernut dest add folder /Volumes/Backup   # where backups go (or webdav, s3, gdrive)
hibernut backup                            # first backup
hibernut                                   # status: how much space you can free
hibernut archive                           # hibernate sessions not opened for 7 days
hibernut web                               # open the UI
hibernut service install                   # back up automatically in the background
```

```text
hibernut · MacBook Pro

  918 个会话   原始 24.1 GB   备份 4.2 GB（压缩 5.7x）   可释放 9.5 GB

  C Claude Code   432 个   10.0 GB  344 个超过 7 天没打开
  > Codex         201 个    5.4 GB   79 个超过 7 天没打开
  A Antigravity   285 个    8.7 GB  189 个超过 7 天没打开
```

The app, CLI and UI speak English and Simplified Chinese, following your
system language (change it in Settings, or `hibernut settings language en`).

## Commands

| | |
|---|---|
| `hibernut sessions [--agent claude] [--archived] [--can-archive] [-q text]` | list sessions |
| `hibernut search <words>` | full‑text search, hibernated sessions included |
| `hibernut show <id>` / `hibernut export <id> -o file.md` | read / export as Markdown (secrets masked) |
| `hibernut archive [ids…] [--older-than 7d] [--dry-run]` | hibernate: compress, verify, then free the space |
| `hibernut archive --move [ids…]` | move out: keep only in the backup location |
| `hibernut delete <ids…>` | delete for good, originals and backups |
| `hibernut restore <id> [--version N] [--as-new] [--map old=new]` | wake a session (or an older version, as a new session) |
| `hibernut versions <id>` | history of one session |
| `hibernut dest add folder /Volumes/Backup` | add a backup destination (`webdav`, `s3`, `gdrive` too) |
| `hibernut sync` | push to / pull from every destination |
| `hibernut prune` · `hibernut verify --deep` | thin out old versions · check every byte |
| `hibernut key show` | your recovery key |
| `hibernut mcp install claude codex` | let your AI tools search your sessions |
| `hibernut tui` | terminal UI |

Session ids can be shortened to their first few characters.

## How it works

```
~/.claude/projects   ~/.codex/sessions   ~/.gemini/antigravity*
        │                    │                     │
        └──────────── scan (size + mtime) ─────────┘
                             │ changed sessions
                 content-defined chunks (FastCDC)
                 deduplicated across all sessions
                             │
            32 MB packs · zstd (long window) · age (X25519)
                             │
             folder / WebDAV / S3 / Google Drive
   (only hibernated sessions keep a compressed copy locally)
```

- A **snapshot** records every file of one session (Claude's `.jsonl` plus its
  tool-results and sub-agent folders; Codex rollouts; Antigravity's
  conversation database, brain folder and annotations) with a BLAKE3 hash per
  file and per chunk.
- **Hibernate** and **move out** only delete a file after its snapshot has been
  read back (from the backup location, when moving out) and matched hash for
  hash. Sessions touched in the last 30 minutes are never touched. If the disk
  is nearly full, work is done in batches and stops before space runs out.
- **Compression** is lossless. Text compresses 3–5×, but many sessions are
  mostly base64 screenshots, which barely shrink, so whole sessions often
  only get 1.1–1.5×. Moving out frees the full size.
- The **store** is the same format everywhere, encrypted with age (X25519).
  The key is kept on your computer and next to your backups (`hibernut-key`),
  so a new computer can open them with nothing to type. Anyone who can read
  your backup location can read your backups, so pick one only you control.
- The local **index** (SQLite + FTS5) can always be rebuilt from the store:
  `hibernut reindex`.

On a new computer, add the same backup location. hibernut finds the key next to
the backups, uses it, and your sessions show up; wake any of them to continue.
(`hibernut init --recover` is still there for typing a key by hand.)

## Google Drive

Google requires each app to have its own OAuth client. Create one ("Desktop
app") in the [Google Cloud console](https://console.cloud.google.com/apis/credentials),
enable the Drive API, then:

```bash
hibernut dest add gdrive --client-id … --client-secret …
```

hibernut asks only for the `drive.file` scope: it can see the files it created
and nothing else in your Drive.

## Safety notes

- Sessions are read, never modified. Hibernate and move out remove them only
  after a verified copy exists; waking writes them back to the same path.
- hibernut never reads or copies credentials (`~/.codex/auth.json`, OAuth
  tokens, `~/.claude.json` account data).
- Antigravity's own conversation list (`conversation_summaries.db`) is left
  untouched, so a hibernated conversation still shows up there; open it after
  waking it.
- The key travels with your backups. Use a backup location only you can
  read (your own drive or NAS, or a private bucket).

## Where hibernut keeps its data

- macOS: `~/Library/Application Support/hibernut`
- Windows: `%LOCALAPPDATA%\hibernut`
- Linux: `~/.config/hibernut` (settings) and `~/.local/share/hibernut` (data)

Set `HIBERNUT_HOME` to use another folder.

## Building

```bash
cargo build --release                       # CLI, web UI, MCP, TUI
cargo build --release -p hibernut-desktop   # desktop app (macOS / Windows)
packaging/macos/bundle.sh target/release/hibernut-desktop target/release/hibernut 0.1.0 dist   # .app + .dmg
cargo test
```

## License

[MIT](LICENSE).
