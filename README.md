<div align="center">

<a href="https://hibernut.com"><img src="assets/logo.svg" width="88" alt="hibernut"></a>

# hibernut

### Let old AI coding sessions hibernate. Wake them anytime.

**Back up your Claude Code, Codex and Antigravity sessions to a drive you own,**<br>
**clear the old ones off your disk, and bring any of them back with one click.**

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=111111)](https://github.com/worldwonderer/hibernut/releases/latest) [![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE) ![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white) ![Windows](https://img.shields.io/badge/Windows-0078D4?logo=windows&logoColor=white) ![Linux](https://img.shields.io/badge/Linux_(CLI)-FCC624?logo=linux&logoColor=black)

**[Website](https://hibernut.com)** &nbsp;·&nbsp; **[Download](#quick-start)** &nbsp;·&nbsp; **[FAQ](#faq)** &nbsp;·&nbsp; **English** · [简体中文](README.zh-CN.md)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-en-dark.png">
  <img src="assets/readme/overview-en-light.png" width="860" alt="hibernut's overview: 721 sessions from Claude Code, Codex and Antigravity using 25.7 GB, backed up to a NAS, with 402 not opened for 7 days and the choice to Hibernate, Move out or Delete them">
</picture>

</div>

<br>

## Is hibernut for you?

AI coding sessions pile up quietly. Every conversation, tool output and screenshot stays on disk, and after a few months of daily use that's tens of gigabytes. Some of those sessions are the only record of why a piece of code looks the way it does, so deleting the folder isn't an option either.

hibernut keeps every session safe in a place you choose and gets the old ones off your disk:

- **Back up** to an external drive, a NAS, WebDAV, S3‑compatible storage or Google Drive. Deduplicated, compressed and encrypted, and the backups take no space on your computer.
- **Clear old sessions** in three ways, each one saying where the session ends up and how much it frees.
- **Wake** any session back into its tool, so `claude --resume` and `codex resume` just work.
- **Search and read** everything, hibernated sessions included.

It's for you if you use Claude Code, Codex or Antigravity every day and your disk keeps filling up, or if you'd hate to lose an old conversation. Everything runs on your computer: no server, no account.

## Quick start

**1 · Install.**

| | |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg) (Apple silicon and Intel) |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe) (per user, no admin rights) |
| **Command line** (macOS / Linux) | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut isn't notarized by Apple yet. If macOS says it can't verify hibernut, open System Settings → Privacy & Security and click Open Anyway, once. The Windows installer also puts the `hibernut` command on your PATH. All files and checksums are on the [releases page](https://github.com/worldwonderer/hibernut/releases).</sub>

**2 · Add a backup location.** Open hibernut, go to **Settings → Add a backup location**, and pick a folder on a drive or NAS (or WebDAV / S3). That's the only setup.

**3 · Clear old sessions.** The overview shows how many sessions haven't been opened for a week and what each choice would free. Pick one.

Or from the terminal:

```sh
hibernut                                   # what's here and what you can free
hibernut dest add folder /Volumes/Backup   # where backups go (also webdav, s3, gdrive)
hibernut archive                           # hibernate sessions not opened for 7 days
hibernut archive --move                    # …or move them out
hibernut archive --move --hibernated       # move out what's already hibernating
hibernut restore 2c81                      # wake one up (ids can be shortened)
hibernut search "payment callback"         # search everything
hibernut usage                             # tokens used in the last 30 days, by model
hibernut usage --by request                # the latest requests, one by one, with their models
hibernut service install                   # back up in the background
hibernut update                            # update to the latest version
```

`hibernut --help` lists the rest: export, versions, delete, sync, verify, mcp, tui.

## What it does

### Three choices for old sessions

| | Where it lives | What it frees | Coming back |
| :-- | :-- | :-- | :-- |
| **Hibernate** | Compressed, on this computer | Some (sessions are mostly screenshots, so about 10–30%) | One click, works offline |
| **Move out** | Only in your backup location | All of it | One click, from the backup location |
| **Delete** | Nowhere, backups included | All of it | Gone for good |

Hibernated sessions sit compressed in hibernut's data folder (Settings shows where), and a copy goes to your backup location too. You can change your mind later and move a hibernating session out to free its space too.

Originals are removed only after the copy has been read back and matched hash for hash. Sessions used in the last 30 minutes are skipped. When the disk is nearly full, the work runs in batches and stops before space runs out.

### Backups that stay out of your way

Sessions are split into chunks, deduplicated across every session, packed, compressed with zstd and encrypted with age before they're written to your backup location. Nothing piles up on your computer. When a tool rewrites or truncates a session, the earlier version is kept, so you can go back to it.

### Wake and keep going

Waking puts every file back where the tool expects it: Claude Code's transcript with its tool results and sub‑agents, Codex rollouts with the threads they spawned, Antigravity's conversation and its brain folder. The resume command is shown, ready to copy. If the project folder has moved, hibernut asks where it went.

### Several computers

Add the same backup location on another computer and hibernut picks up the key stored there, so there's nothing to type. You see every computer's sessions and can copy one over to continue it. Only conversations sync; sign‑ins never leave the computer they belong to.

### See where your tokens go

The Usage page adds up tokens by model, tool and day: input, output, cache hit rate and requests, with the cost estimated at API list prices. The Requests tab lists every single request: its model, effort, tokens, time taken, cost and the session it came from. The numbers come straight from the session files on your computer. Each request counts once, and sub‑agents and `codex exec` runs are included. Prices are built in, so nothing goes online. The numbers stay after a session is hibernated, moved out or deleted.

### Let your AI read your history

`hibernut mcp install claude codex` lets your AI tools search and read past sessions, with secrets masked. Waking or hibernating anything from there needs your approval.

## Supported tools

| Tool | Sessions read from | Continue with |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex** (app, IDE and CLI) | `~/.codex/sessions`, `~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity** (app and `agy`) | `~/.gemini/antigravity`, `~/.gemini/antigravity-cli` | open it in Antigravity |

Only the conversations each tool lists count as sessions: `codex exec` runs and helper threads are left alone.

## Privacy and safety

- Sessions are only read. Hibernate and move out remove files only after a verified copy exists.
- hibernut never reads or copies credentials (`~/.codex/auth.json`, OAuth tokens, `~/.claude.json` account data).
- Backups are encrypted with age (X25519). The key is stored on your computer and next to your backups, so a new computer can open them. Pick a backup location only you can read: your own drive or NAS, or a private bucket.
- There is no hibernut server. Nothing is sent anywhere except the backup locations you add, plus a once-a-day check with GitHub for a new version (it sends nothing about you or your sessions, and you can turn it off in Settings). Updates are checked against the release's SHA-256 checksums before they install.

## FAQ

<details>
<summary><strong>Why does Hibernate save so little?</strong></summary>

Compression is lossless. Text shrinks 3–5×, but most of a session's size is base64 screenshots, which barely shrink, so a whole session usually gets 1.1–1.5×. The overview estimates the saving from your own sessions before you commit. If you need the space back, use **Move out**.

</details>

<details>
<summary><strong>Will the first launch fill up my disk?</strong></summary>

No. hibernut doesn't back up anything until you add a backup location, and backups are written there, not to your computer.

</details>

<details>
<summary><strong>I got a new computer. How do I get my sessions back?</strong></summary>

Install hibernut and add the same backup location. It finds the key next to the backups and lists every session you backed up. Wake the ones you need.

</details>

<details>
<summary><strong>Can I still see a hibernated session?</strong></summary>

Yes. Search and read it in hibernut at any time; wake it when you want to continue it in the tool. Antigravity's own conversation list still shows hibernated conversations; wake them before opening.

</details>

<details>
<summary><strong>How do I use Google Drive?</strong></summary>

Google requires your own OAuth client: create one ("Desktop app") in the [Google Cloud console](https://console.cloud.google.com/apis/credentials), enable the Drive API, then run `hibernut dest add gdrive --client-id … --client-secret …`. hibernut only asks for the `drive.file` scope.

</details>

<details>
<summary><strong>Where does hibernut keep its own data?</strong></summary>

`~/Library/Application Support/hibernut` on macOS, `%LOCALAPPDATA%\hibernut` on Windows, `~/.config/hibernut` and `~/.local/share/hibernut` on Linux. Set `HIBERNUT_HOME` to use another folder.

</details>

## Building

```sh
cargo build --release                       # CLI, web UI, MCP, TUI
cargo build --release -p hibernut-desktop   # desktop app (macOS / Windows)
cargo test
```

## Acknowledgements

[LINUX DO](https://linux.do)

## License

[MIT](LICENSE)
