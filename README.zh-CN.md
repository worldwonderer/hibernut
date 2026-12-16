<h1 align="center">hibernut</h1>

<p align="center"><b>让旧的 AI 编程会话冬眠，随时唤醒。</b><br>
备份、收起、清理 <b>Claude Code</b>、<b>Codex</b>、<b>Antigravity</b> 的会话。</p>

<p align="center"><a href="https://hibernut.com">hibernut.com</a> · <a href="README.md">English</a></p>

---

AI 编程会话越攒越多：几百份对话记录、工具输出、SQLite 文件，动辄几十 GB。
其中有些是「这段代码为什么这么写」的唯一记录。hibernut 帮你把它们都留好，
再把旧的从硬盘上挪走：

- **自动备份**到你选的地方：移动硬盘、NAS、WebDAV、S3 兼容存储。去重、压缩、
  加密后才离开本机，备份不占这台电脑的空间。
- **旧会话**（一周没打开）三种处理，一眼看懂：
  - **收起**：压缩后存在这台电脑，工具里暂时看不到，随时放回。
  - **移走**：只存在备份位置，这台电脑不留。
  - **删除**：彻底删除，原文件和备份都不留。

  都要等副本读回来逐字节核对无误，才删原文件。**一键放回**原来的位置，
  `claude --resume` / `codex resume` 照常能用。
- **搜索和阅读**全部会话，包括已收起的：网页界面、终端界面、命令行都行。
- **历史版本**：会话文件被改写或截短时，上一个版本会自动保留。
- **多存几份**：文件夹（移动硬盘、NAS）、WebDAV、S3 兼容存储
  （R2、OSS、COS、MinIO）、Google Drive。
- **多台电脑**：在这台查看、接着聊另一台上的会话。只同步会话内容，
  登录信息不出本机，每台电脑各自登录各个工具。
- **让 AI 查你的历史会话**（MCP）：能搜、能读，密钥自动遮掉；放回、收起要你点同意。

全部在本机运行，没有 hibernut 服务器，也不用注册账号。

## 安装

**桌面版**（推荐）：有窗口可以浏览、放回会话，菜单栏 / 托盘常驻，后台自动备份。

- macOS 11+（Apple 芯片和 Intel 通用）：[hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)，把 hibernut 拖进“应用程序”。暂未经过 Apple 公证：如果 macOS 提示无法验证，打开「系统设置 → 隐私与安全性」，点「仍要打开」，只需一次（macOS 14 及更早也可以右键 →「打开」）。
- Windows 10/11：[hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)，只装给当前用户，不需要管理员权限，同时会把 `hibernut` 命令加进 PATH。

**只要命令行**（macOS / Linux）：

```bash
curl -fsSL https://hibernut.com/install.sh | sh
```

也可以在 [Releases](https://github.com/worldwonderer/hibernut/releases) 下载全部版本，或 `cargo install --git https://github.com/worldwonderer/hibernut hibernut`。

## 上手

```bash
hibernut init                              # 找到你的会话
hibernut dest add folder /Volumes/备份盘    # 备份存到哪（也可以 webdav、s3、gdrive）
hibernut backup                            # 备份一次
hibernut                                   # 看看能释放多少空间
hibernut archive                           # 收起 7 天没打开的会话
hibernut web                               # 打开界面
hibernut service install                   # 开机后在后台自动备份
```

桌面版、命令行和界面都支持简体中文和英文，默认跟随系统语言（可在设置里改，或
`hibernut settings language zh`）。

## 常用命令

| | |
|---|---|
| `hibernut sessions [--agent claude] [--archived] [--can-archive] [-q 关键词]` | 列出会话 |
| `hibernut search <关键词>` | 全文搜索（含已收起） |
| `hibernut show <id>` / `hibernut export <id> -o file.md` | 阅读 / 导出 Markdown（密钥已遮） |
| `hibernut archive [id…] [--older-than 7d] [--dry-run]` | 收起：压缩、校验后释放空间 |
| `hibernut archive --move [id…]` | 移走：只留在备份位置 |
| `hibernut delete <id…>` | 彻底删除，原文件和备份都不留 |
| `hibernut restore <id> [--version N] [--as-new] [--map 旧路径=新路径]` | 放回会话（或把旧版本另存为新会话） |
| `hibernut versions <id>` | 一个会话的历史版本 |
| `hibernut dest add folder /Volumes/备份盘` | 添加备份位置（也支持 `webdav`、`s3`、`gdrive`） |
| `hibernut sync` | 和所有备份位置同步 |
| `hibernut prune` · `hibernut verify --deep` | 清理旧版本 · 逐块校验 |
| `hibernut key show` | 查看恢复密钥 |
| `hibernut mcp install claude codex` | 接入 AI 工具 |
| `hibernut tui` | 终端界面 |

会话 id 只输前几位就行。

## 换电脑

新电脑上添加原来的备份位置就行。hibernut 会在那里找到密钥并自动用上，
所有会话随之出现，想接着聊哪个就放回哪个。不用输入任何东西。
（想手动输入密钥，还可以用 `hibernut init --recover`。）

## 压缩率

无损压缩。纯文字能压 3–5 倍，但很多会话大半是 base64 截图，几乎压不动，
整体常常只有 1.1–1.5 倍。想彻底腾出空间，用「移走」。

## 数据存在哪

- macOS：`~/Library/Application Support/hibernut`
- Windows：`%LOCALAPPDATA%\hibernut`
- Linux：`~/.config/hibernut`（设置）和 `~/.local/share/hibernut`（数据）

设置 `HIBERNUT_HOME` 可以换个位置。

## 安全说明

- 只读取会话，不改动。收起、移走都要等副本校验通过才删原文件；放回写回原路径。
- 磁盘快满时分批处理，空间不够就先停下，不会把磁盘写满。
- 不读取、不复制任何登录凭据（`~/.codex/auth.json`、OAuth token、`~/.claude.json` 里的账号信息）。
- Antigravity 自己的会话列表数据库不动，收起的会话仍会出现在它的列表里，放回后就能打开。
- 备份用 age（X25519）加密，密钥存在本机，也和备份放在一起（`hibernut-key`），
  所以能读到备份位置的人也能读到备份。请选只有你能访问的地方：自己的硬盘、NAS 或私有存储桶。

## 许可证

[MIT](LICENSE)。
