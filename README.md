<div align="center">

<a href="https://hibernut.com"><img src="assets/logo.svg" width="76" alt="hibernut"></a>

# hibernut

**Archive old AI coding sessions, search all of them, and see your token usage**<br>
**for Claude Code, Codex, and Antigravity.**

Old sessions are encrypted and compressed, by hand or automatically. They stay searchable offline and can be restored to continue where you left off.<br>
Works on your computer alone: no external drive, account, or server needed.

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=18181B)](https://github.com/worldwonderer/hibernut/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-18181B)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-52525B)

**[Website](https://hibernut.com)** &nbsp;·&nbsp; **[Interactive Demo](https://hibernut.com/#app-preview)** &nbsp;·&nbsp; **[Quick Start](#quick-start)** &nbsp;·&nbsp; **[FAQ](#faq)** &nbsp;·&nbsp; **English** · [简体中文](README.zh-CN.md)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-en-dark.png">
  <img src="assets/readme/overview-en-light.png" width="880" alt="hibernut Overview: archived sessions and freed space, session memory, usage of the last 30 days, and sessions by tool">
</picture>

</div>

<br>

## Why hibernut?

AI coding tools keep every session on disk: the conversation, tool output, and pasted screenshots. With daily work in **Claude Code**, **Codex**, and **Antigravity** that grows to many gigabytes. The same files also hold answers you will need again: how you fixed a blank page after a production build, which environment variables made the local login work, or where your tokens went. And they don't stay forever: by default, Claude Code itself deletes sessions you haven't used for 30 days (`cleanupPeriodDays`).

In **hibernut**, every session is either **Active** or **Archived**:

- **Archive** old sessions yourself, or let hibernut archive those not modified for 30 days. You choose on the first screen, and nothing is archived before that.
- **Search** active and archived sessions together, offline, by keyword or by meaning.
- **Restore** a session to its original folder and continue it with `claude --resume`, `codex resume`, or `agy --resume`.
- **Usage** counts each request the tools log once, sub‑agents and `codex exec` runs included, and keeps the numbers after sessions are archived. You can export them as an image.

## How it works

1. **Choose what happens to old sessions.** Archive only by hand, or automatically once a session hasn't been modified for 30 days. A backup location (external drive, NAS, WebDAV, S3‑compatible storage, Google Drive) is optional.
2. **Review and archive.** hibernut lists the old sessions, you untick what should stay. Each one is backed up and checked before its original is removed.
3. **Find and read.** One search box (`⌘K` or `/`) covers all tools and both states; narrow it by tool, project, or time. A result opens the conversation at the matching message. There, `⌘F` / `Ctrl+F` searches the whole conversation, and **Questions** jumps to anything you asked. Pictures in Claude Code and Codex sessions are shown.
4. **Continue.** **Restore** puts the files back and shows a receipt: where they are, that they match the backup, and the command to continue. To go on in a different tool, **Copy for another tool** gives you a short version to paste.

## Quick start

**1 · Install**

| Platform | Download / Command |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg) (Apple silicon & Intel) |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe) (per‑user, no admin rights) |
| **CLI** (macOS / Linux) | `curl -fsSL https://hibernut.com/install.sh \| sh` |

Every release comes with SHA‑256 checksums: [SHA256SUMS.txt](https://github.com/worldwonderer/hibernut/releases/latest/download/SHA256SUMS.txt). To compare, run `shasum -a 256 hibernut-macos.dmg`, or `Get-FileHash hibernut-windows-setup.exe` in PowerShell.

> [!NOTE]
> **First start on macOS.** The app is not notarized by Apple, so macOS blocks it the first time. This is needed once:
> 1. Drag hibernut to Applications, open it, and close the warning.
> 2. Open **System Settings → Privacy & Security**, scroll down to Security, and click **Open Anyway** next to hibernut. The button is there for about an hour after you tried to open the app.
> 3. Confirm with **Open Anyway** (or **Open**) and your password.
>
> On macOS 11 and 12 the button is in **System Preferences → Security & Privacy → General**. The command‑line version doesn't need this.

The Windows installer also adds the `hibernut` command to your PATH. The macOS app doesn't: for the commands below, run the install line from the table as well.

**2 · First screen** — Pick **Manual archive only** or **Auto‑archive sessions not modified for 30+ days**, and add a backup location if you want one. Without one, archived sessions stay on this computer, encrypted and compressed. They restore offline, but there is no second copy elsewhere. If you use Claude Code, archive after fewer than 30 days or add a backup location, so that hibernut has a copy before Claude Code deletes a session; the first screen offers 14 days. Full‑text search works right away; **semantic search** is optional and downloads a 223 MB model once.

**3 · Command line**

```sh
# See what is there
hibernut status                              # sessions, space, usage of the last 30 days
hibernut sessions --can-archive              # what archiving would take now

# Archive
hibernut settings auto-archive off           # only by hand; or 30d, 14d, …
hibernut key export ~/hibernut-key.txt       # save the recovery key, then move it off this computer
hibernut archive --dry-run                   # show what would happen
hibernut archive                             # asks before it starts; --yes for scripts

# Search and restore
hibernut recall "blank page after production build"
hibernut recall "SameSite cookie" --agent codex --since 30d
hibernut search SameSite cookie              # list the sessions that contain all these words
hibernut show 4b9e1c2a                       # read a conversation
hibernut restore 4b9e1c2a                    # put it back; prints the command to continue
hibernut export 4b9e1c2a --brief             # a short version to paste into another tool

# Usage
hibernut usage                               # last 30 days by model
hibernut usage --range today --by request    # single requests

# Optional
hibernut dest add folder /Volumes/Backup     # backup location; asks for a backup passphrase
hibernut backup                              # back up now
hibernut memory enable                       # semantic search: download the model and index
hibernut mcp install claude codex            # let your AI tools search past sessions
hibernut service install                     # background backup and auto-archive, starts at login
```

`recall` finds passages, also those with only some of your words. `search` wants every word, in any order; for an exact phrase, put it in double quotes inside single ones: `hibernut search '"SameSite cookie"'`. `archive --query` picks sessions the same way.

`search` looks in titles and in what you and the AI wrote. `recall` also looks in tool calls and their output: of a long output, the first 300 and the last 600 characters are kept, as errors mostly stand at the end.

`show` prints only the beginning of messages over 2,000 characters and says so. `export` writes the whole conversation as Markdown.

`export --brief` and **Copy for another tool** give the first request and the latest messages, at most 16,000 characters, without tool calls and with secrets masked.

Automatic archiving needs hibernut running in the background (the desktop app, or `hibernut service install`) and starts once you have saved the recovery key. `hibernut init` lists your sessions and also counts as choosing auto‑archive after 30 days, unless you have set `auto-archive` before. `4b9e1c2a` stands for the start of a session id, as listed by `hibernut sessions`.

<details>
<summary><strong>In scripts</strong></summary>

`status`, `sessions`, `search`, `recall`, `archive`, `restore`, `backup`, `sync`, `devices`, `usage`, and `memory status` take `--json`. Progress and questions go to stderr.

```sh
hibernut sessions --can-archive --json | jq -r '.items[] | "\(.session_id)  \(.size)"'
hibernut archive --yes --json | jq '{archived: (.archived | length), failed: (.failed | length), freed}'
```

`archive`, `backup`, and `sync` exit with 1 if a session failed or a backup location could not be reached; the report is printed either way. `delete` exits with 1 if it left out a session you named. Until the recovery key is saved, `archive` refuses to run without a terminal, also with `--yes`: run `hibernut key export <file>` once before it. Set the backup passphrase with `HIBERNUT_PASSPHRASE`, or pipe it in with `--passphrase-stdin`.

</details>

Run `hibernut --help` for the rest, such as `export`, `versions`, `verify`, `prune`, and `tui`.

## Under the hood

### 1 · Session memory

hibernut indexes the conversations themselves, without an LLM summary, so error codes, flags, and reasons stay as they were written.

- **Full‑text and semantic**: SQLite `FTS5` that handles Chinese (Simplified and Traditional find each other), code identifiers, and names like `C++` and `.env`, plus `int8` vectors from a multilingual model if you enable it. Each result says which words matched, or that it was found by meaning.
- **Where it came from**: tool, project, date, session id, and message numbers, with the passages before and after.
- **Honest coverage**: while sessions are still being read, hibernut says how many of them are searchable.
- **Local**: the model (`ibm-granite/granite-embedding-107m-multilingual`, 223 MB, Apache‑2.0) runs on your CPU in low‑priority background threads. You can pause indexing. Searching doesn't use the network.

### 2 · For your AI tools (MCP)

```sh
hibernut mcp install claude codex
```

This registers hibernut's local MCP server with Claude Code and Codex. For Antigravity, add this to `~/.gemini/config/mcp_config.json`; `hibernut mcp install agy` prints it with the full path of your `hibernut`, and **Settings → Connect AI tools** has a copy button:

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

| Tool | |
| :-- | :-- |
| `recall_memory`, `search_sessions`, `read_session`, `session_stats`, `check_request` | Only read, answer directly |
| `restore_session`, `archive_sessions` | File a request. Nothing happens until you approve it: in the hibernut window, or with `hibernut approve` in a terminal |

`recall_memory` and `read_session` return about 8,000 tokens at most per call. `read_session` shortens messages over 4,000 characters and tells the AI how to read on in them. You can turn AI access off in Settings. The `hibernut` command then refuses AI tools as well, and it never lets them archive, delete, approve, or see the recovery key: that is for you to do. It recognises them by what Claude Code, Codex, and Antigravity set in the environment, which prevents accidents, not a program that wants to get around it.

**Agent skill.** The skill tells your AI tools when hibernut helps: to find an earlier fix or decision, to add up tokens, or to see what old sessions take. It leaves archiving and deleting to you. Install hibernut first, then the skill for Claude Code, Codex, and Antigravity (needs Node.js):

```sh
npx skills add worldwonderer/hibernut -g
```

Or for Claude Code alone, without Node.js:

```sh
claude plugin install hibernut --marketplace worldwonderer/hibernut
```

Use one of the two. In Codex, set up the MCP server above as well: its sandbox keeps the `hibernut` command from running until you allow it. `npx skills` isn't part of hibernut and reports installs anonymously; `DISABLE_TELEMETRY=1` in front of the command turns that off.

What your AI finds in old sessions becomes part of the conversation with it, so it goes to the provider of the tool that asked.

### 3 · Usage and share card

**Usage** and `hibernut usage` show input, output, cache reads, hit rate, and requests by model, tool, day, or single request, for today, 7 days, 30 days, or all time. Costs use a built‑in table of API list prices. They are an equivalent, not your bill. Models without a public price are counted as "unpriced" instead of $0. Claude Code doesn't log some of its background requests, so its own totals can be a few percent higher.

The **share card** is a 2400×1350 PNG of what you have filtered: period, tool, project, or session. It is drawn on your computer. It shows totals, tool names, and the model names you tick. A project or session name appears only if you filtered by it, and you can leave it off. Paths, host names, and e‑mail addresses in model names are cut.

### 4 · Archive, restore, sync

- **What happens to a session**: it is split into chunks, deduplicated, compressed with `zstd`, and encrypted with `age` (X25519). The stored copy is read back and compared by BLAKE3 hash. Only then is the original removed. If anything fails, the original stays and hibernut says why.
- **Where it goes**: with a backup location, archived sessions are stored only there and take no space here apart from the search index. Restoring one, or reading all of it, then needs that location. **Settings → Where archived sessions go** can keep a compressed copy on this computer too. Without a location, they stay here, encrypted and compressed.
- **What is left alone**: sessions modified in the last 30 minutes, and Claude Code sessions that are still open, however long ago you last typed. A restored session isn't archived automatically for 30 minutes. A Codex session that a newer fork continues stays until the fork is archived too, because the fork's own file only has what came after.
- **Restore** writes the conversation, tool output, sub‑agent files, and Antigravity's `brain` folder to where the tool expects them, and compares each file with the backup by BLAKE3. A Codex fork brings back the archived sessions it continues. If the project moved, use `--project-dir DIR` or `--map OLD=NEW`.
- **Several computers**: point them at the same backup location. They see each other's sessions and can search and restore them. Add the location before you archive or back up anything on the second computer: two separate sets of backups can't be merged.

### 5 · Backup passphrase and recovery key

Backups are encrypted with a key that is made on your computer. There are two ways to open them elsewhere:

| | Backup passphrase | Recovery key |
| :-- | :-- | :-- |
| What it is | You choose it when you add the first backup location, at least 8 characters | The key itself, `AGE-SECRET-KEY-…` |
| What it opens | Unlocks the copy of the key in the backup location, so another computer can join | Opens the backups without a passphrase |
| Where to use it | When you add the same location on the other computer | `hibernut key recover` on the other computer, then add the location |
| Change or show | `hibernut key passphrase` | `hibernut key show`, `hibernut key export <file>` |

The backup location never holds the key in readable form. hibernut asks you to save the recovery key before it removes the first original.

If you lose both, the computer that made the backups can still open them, and you can set a new passphrase there. If that computer is gone too, nobody can open them.

## Measured

Release build of 0.3.1 on an Apple M4, with an invented library: 600 sessions, 1.1 GB with pasted screenshots, 7,826 passages in English and Chinese.

| | Full‑text | Full‑text + semantic |
| :-- | :-- | :-- |
| Search in the app, already open (median) | about 14 ms | about 24 ms |
| `hibernut recall`, each time a new process (median) | about 23 ms | about 250 ms |
| First MCP call after an AI tool starts hibernut (median) | about 24 ms | about 240 ms |

A new process has to open the index, look for new sessions, and load the model if semantic search is on. The first full‑text index of this library took about 3 seconds. The command‑line program is 16 MB on Apple silicon; the semantic model is a separate 223 MB download.

## Supported tools

| Tool | Sessions read from | Restore & continue with |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex** (app, IDE & CLI) | `~/.codex/sessions`, `~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity** (app) | `~/.gemini/antigravity` | open in Antigravity |
| **Antigravity CLI** (`agy`) | `~/.gemini/antigravity-cli` | `agy --resume <id>` |

hibernut gives you the whole command, with the project folder where the tool needs it. On Windows it is for PowerShell, not `cmd.exe`. If your Claude Code or Codex folder is somewhere else, set it with `hibernut settings claude-dir DIR` or `codex-dir DIR`.

Old Antigravity conversations (`.pb` files) can be archived and restored like the others, but hibernut can't show or search their text.

Only conversations of your own are listed as sessions. Sub‑agent threads are archived together with the session that started them. Headless `codex exec` runs stay where they are. Both count in **Usage**.

Links inside a session are kept as links. A link to a file elsewhere is saved as a copy of that file. A folder elsewhere that a session links to is neither saved nor removed.

## Privacy and safety

- **Scanning only reads.** Listing, searching, and counting usage never change session files. Archiving removes an original only after the stored copy was verified.
- **Sign‑in files are not touched**: `~/.codex/auth.json`, `~/.claude.json`, and OAuth tokens are not read or backed up.
- **What is encrypted**: archived sessions and the memory packs that are synced, on this computer and in backup locations.
- **What is not**: the search index `index.db` on your computer. It holds the text of your sessions with secrets masked, and is readable only by your user account. So is `folders` next to it, which has the names of the files in your session folders. Use FileVault, BitLocker, or LUKS if the disk itself should be protected.
- **Masking**: passwords, API keys, tokens, private keys, and credentials in URLs are replaced with `***` before text goes into the index, and again before it is shown or given to an AI. It goes by names and known formats, so it can miss some, for example a password in a plain sentence ("my password is correcthorsebattery"). The archived sessions themselves are not masked: you get back exactly what you had.
- **Network**: hibernut talks to the backup locations you add, GitHub for a daily update check (can be turned off), and Hugging Face or its mirror when you enable semantic search. It uses the proxy in `HTTPS_PROXY`, or else the HTTPS proxy in the macOS or Windows settings; servers in your local network are reached directly. SOCKS proxies aren't supported. No telemetry. Updates are checked against the release's SHA‑256 checksums.

## FAQ

<details>
<summary><strong>Can I still search archived sessions?</strong></summary>

Yes. Their text stays in the search index on your computer, so **Find**, `hibernut recall`, and your AI tools search active and archived sessions together. You can also open one and read it, as long as the backup location it is stored in is connected. Restore one only to continue it in its tool.

</details>

<details>
<summary><strong>Do I need an external drive or NAS?</strong></summary>

No. Without a backup location, archived sessions stay on this computer, encrypted and compressed, and restore offline. How much space that frees depends on the content: text shrinks a lot, screenshots hardly. There is no second copy, so a broken disk takes them with it. You can add a location later in **Settings**.

</details>

<details>
<summary><strong>Can I change the 30 days or turn auto‑archive off?</strong></summary>

Yes, in **Settings → Archiving**: 7, 14, 30, or 90 days, or off. On the command line: `hibernut settings auto-archive 14d` or `off`. Age counts from when the session file was last modified. Viewing a session doesn't reset it.

</details>

<details>
<summary><strong>Doesn't Claude Code delete old sessions by itself?</strong></summary>

Yes. By default it deletes sessions that haven't been modified for 30 days, without a message. Those from the Claude desktop app are an exception. What hibernut has archived or backed up by then stays searchable and can be restored. To be on the safe side, do one of these; the first two need hibernut running in the background:

- Archive earlier: `hibernut settings auto-archive 14d`.
- Add a backup location, so that sessions are backed up while they are still active.
- Let Claude Code keep them longer: raise `cleanupPeriodDays` in `~/.claude/settings.json`.

hibernut warns you if your setup leaves a gap, and never changes Claude Code's settings. A restored session keeps its old date, so continue it soon. Its archived copy stays.

</details>

<details>
<summary><strong>Does semantic search make the app bigger or the laptop hot?</strong></summary>

The model is not part of the app. `hibernut memory enable` downloads it once (223 MB), and indexing runs in small batches at low priority. A large history can take a while; full‑text search works in the meantime.

</details>

<details>
<summary><strong>How do I move to a new computer?</strong></summary>

Install hibernut, add the same backup location before you archive anything there, and enter the backup passphrase. All sessions are listed and searchable after the first sync. Restore the ones you want to continue. If you forgot the passphrase, run `hibernut key recover` first and enter the recovery key.

</details>

<details>
<summary><strong>How do I set up Google Drive, and where is local data stored?</strong></summary>

For Google Drive, create a "Desktop app" OAuth client in the [Google Cloud Console](https://console.cloud.google.com/apis/credentials), enable the Drive API, and run `hibernut dest add gdrive --client-id … --client-secret …` in a terminal. hibernut only gets access to files it created (`drive.file`).

Local data is in `~/Library/Application Support/hibernut` (macOS), `%LOCALAPPDATA%\hibernut` (Windows), or `~/.config/hibernut` and `~/.local/share/hibernut` (Linux). `HIBERNUT_HOME` and `HIBERNUT_MODEL_DIR` change that.

</details>

## Building

```sh
cargo build --release                       # CLI, web UI, MCP, TUI
cargo build --release -p hibernut-desktop   # desktop app (macOS / Windows)
cargo test
```

## Acknowledgements

- Simplified and Traditional Chinese are matched with the character table of [OpenCC](https://github.com/BYVoid/OpenCC) (Apache‑2.0).
- Inspired by [huggingface/funes](https://github.com/huggingface/funes) (Apache‑2.0) for verbatim local agent memory recall.
- [LINUX DO](https://linux.do)

## License

[MIT](LICENSE)
