<p align="center">
  <img src="assets/logo.svg" width="72" alt="">
</p>

<h1 align="center">hibernut</h1>

<p align="center"><b>Let old AI coding sessions hibernate. Wake them anytime.</b><br>
Compress, back up and archive your <b>Claude Code</b>, <b>Codex</b> and <b>Antigravity</b> sessions.</p>

<p align="center"><a href="https://hibernut.com">hibernut.com</a> · <a href="README.zh-CN.md">简体中文</a></p>

---

Your AI coding sessions pile up fast: hundreds of transcripts, tool outputs and
SQLite files, often tens of gigabytes. Some of them hold the only record of why
a piece of code looks the way it does. hibernut keeps every one of them safe and
gets the old ones off your disk:

- **Back up** every session automatically: deduplicated, compressed (typically
  5–10×) and encrypted before it's written anywhere.
- **Archive** sessions you haven't opened in a week: backed up, verified byte
  by byte, then removed from disk. **One click puts them back** exactly where the
  tool expects them, so `claude --resume` / `codex resume` just work.
- **Search and read** everything, archived sessions included, in a local web UI,
  a TUI or the CLI.
- **History versions**: if a session file gets rewritten or truncated, the
  previous version is kept and pinned.
- **More than one copy**: a folder (external disk, NAS), WebDAV, any
  S3‑compatible storage (R2, B2, OSS, COS, MinIO) or Google Drive.
- **Several computers**: see and continue sessions from your other machines.
  Only session content is synced. Credentials never leave the machine they were
  created on, and each machine logs in to each tool on its own.
- **Let your AI read your history** through MCP: search and read past sessions,
  with secrets masked. Restoring or archiving needs your approval.

Everything runs locally. There is no hibernut server and no account.

## Install

**Desktop app** (recommended): a window for browsing and restoring sessions, a
menu bar / tray icon, and automatic backups in the background.

- macOS 11+ (Apple silicon and Intel): [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)
  — drag hibernut into Applications. This build isn't notarized yet, so the
  first time, right-click hibernut → **Open**.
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
hibernut init              # finds your sessions, shows your recovery key
hibernut backup            # first backup
hibernut                   # status: how much space you can free
hibernut archive           # archive sessions not opened for 7 days
hibernut web               # open the UI
hibernut service install   # back up automatically in the background
```

```text
hibernut · MacBook Pro

  918 个会话   原始 24.1 GB   备份 4.2 GB（压缩 5.7x）   可释放 9.5 GB

  C Claude Code   432 个   10.0 GB  344 个超过 7 天没打开
  > Codex         201 个    5.4 GB   79 个超过 7 天没打开
  A Antigravity   285 个    8.7 GB  189 个超过 7 天没打开
```

(The UI is in Simplified Chinese for now; English is next.)

## Commands

| | |
|---|---|
| `hibernut sessions [--agent claude] [--archived] [--can-archive] [-q text]` | list sessions |
| `hibernut search <words>` | full‑text search, archived sessions included |
| `hibernut show <id>` / `hibernut export <id> -o file.md` | read / export as Markdown (secrets masked) |
| `hibernut archive [ids…] [--older-than 7d] [--dry-run]` | back up, verify, then free the space |
| `hibernut restore <id> [--version N] [--as-new] [--map old=new]` | put a session back (or an older version, as a new session) |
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
        local store ──► folder / WebDAV / S3 / Google Drive
```

- A **snapshot** records every file of one session (Claude's `.jsonl` plus its
  tool-results and sub-agent folders; Codex rollouts; Antigravity's
  conversation database, brain folder and annotations) with a BLAKE3 hash per
  file and per chunk.
- **Archive** only deletes a file after its snapshot has been read back from the
  store and matched hash for hash. Sessions touched in the last 30 minutes are
  never archived.
- The **store** is the same format everywhere, encrypted with a key that only
  exists on your computers. The cloud only ever sees encrypted packs.
- The local **index** (SQLite + FTS5) can always be rebuilt from the store:
  `hibernut reindex`.

On a new computer: `hibernut init --recover`, enter your recovery key, add the
same destination and run `hibernut sync`.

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

- Sessions are read, never modified. Archive moves them out only after a
  verified backup; restore writes them back to the same path.
- hibernut never reads or copies credentials (`~/.codex/auth.json`, OAuth
  tokens, `~/.claude.json` account data).
- Antigravity's own conversation list (`conversation_summaries.db`) is left
  untouched, so an archived conversation still shows up there; open it after
  restoring.
- Keep your recovery key somewhere safe. Without it, backups cannot be decrypted
  by anyone, including us.

## Building

```bash
cargo build --release                       # CLI, web UI, MCP, TUI
cargo build --release -p hibernut-desktop   # desktop app (macOS / Windows)
packaging/macos/bundle.sh target/release/hibernut-desktop target/release/hibernut 0.1.0 dist   # .app + .dmg
cargo test
```

## License

[MIT](LICENSE).
