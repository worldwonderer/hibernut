<p align="center">
  <img src="assets/logo.svg" width="72" alt="">
</p>

<h1 align="center">hibernut</h1>

<p align="center"><b>Let old AI coding sessions hibernate. Wake them anytime.</b></p>

<p align="center"><a href="https://hibernut.com">hibernut.com</a> · <a href="README.zh-CN.md">简体中文</a></p>

---

hibernut backs up your **Claude Code**, **Codex** and **Antigravity** sessions to
a drive, NAS or cloud folder you choose, and clears the old ones off your disk.
Any of them comes back with one click.

- **Back up** to an external drive, NAS, WebDAV, S3‑compatible storage or Google
  Drive. Deduplicated, compressed and encrypted; backups take no space on your
  computer.
- **Old sessions** (not opened for a week) get three choices:
  - **Hibernate**: compressed and kept here, out of the tool's list until you wake it.
  - **Move out**: kept only in your backup location, freeing all the space.
  - **Delete**: gone for good, backups included.
- **Wake** puts a session back where the tool expects it, so `claude --resume`
  and `codex resume` just work.
- **Search and read** everything, hibernated sessions included.
- **Several computers**: add the same backup location and see every machine's
  sessions. Only conversations sync, never sign‑ins.
- **MCP**: let your AI search past sessions, with secrets masked.

Runs entirely on your computer: no server, no account. English and 简体中文.

## Install

- **macOS 11+**: [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg).
  It isn't notarized yet, so the first time go to **System Settings → Privacy &
  Security** and click **Open Anyway**.
- **Windows 10/11**: [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe).
  Installs for your user only and adds `hibernut` to your PATH.
- **Command line only** (macOS / Linux):

  ```bash
  curl -fsSL https://hibernut.com/install.sh | sh
  ```

## Command line

```bash
hibernut                                   # what's here and what you can free
hibernut dest add folder /Volumes/Backup   # where backups go (also webdav, s3, gdrive)
hibernut backup                            # back up now
hibernut archive                           # hibernate sessions not opened for 7 days
hibernut archive --move                    # …or move them out
hibernut restore <id>                      # wake one up
hibernut web                               # open the UI
hibernut service install                   # back up in the background
```

`hibernut --help` covers the rest: search, export, versions, delete, sync,
verify, mcp, tui. Session ids can be shortened to their first few characters.

## How it works

```
~/.claude   ~/.codex   ~/.gemini/antigravity*
      └─────────┬──────────┘
   chunks (FastCDC), deduplicated across sessions
                │
   packs · zstd · age (X25519)
                │
   folder / WebDAV / S3 / Google Drive
```

- Originals are deleted only after the copy has been read back and matched by
  BLAKE3 hash. Sessions used in the last 30 minutes are left alone.
- Compression is lossless but modest: text shrinks 3–5×, screenshots barely, so
  a typical session gets 1.1–1.5×. Move out when you need the space.
- The key is kept on your computer and next to your backups, so a new computer
  opens them with nothing to type. Use a backup location only you can read.
- Credentials are never read or copied (`~/.codex/auth.json`, OAuth tokens,
  `~/.claude.json` account data).
- Antigravity's own conversation list isn't touched, so a hibernated
  conversation still shows up there; wake it before opening it.

**Google Drive** needs your own OAuth client ("Desktop app", Drive API on):
`hibernut dest add gdrive --client-id … --client-secret …`. Only the
`drive.file` scope is requested.

**Data** lives in `~/Library/Application Support/hibernut` (macOS),
`%LOCALAPPDATA%\hibernut` (Windows) or `~/.config` + `~/.local/share` (Linux).
Set `HIBERNUT_HOME` to move it.

## Build

```bash
cargo build --release                       # CLI, web UI, MCP, TUI
cargo build --release -p hibernut-desktop   # desktop app
cargo test
```

## License

[MIT](LICENSE)
