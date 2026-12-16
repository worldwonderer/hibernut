<h1 align="center">hibernut</h1>

<p align="center"><b>让旧的 AI 编程会话冬眠，随时唤醒。</b><br>
压缩、备份、归档 <b>Claude Code</b>、<b>Codex</b>、<b>Antigravity</b> 的会话。</p>

<p align="center"><a href="https://hibernut.com">hibernut.com</a> · <a href="README.md">English</a></p>

---

AI 编程会话越攒越多：几百份对话记录、工具输出、SQLite 文件，动辄几十 GB。
其中有些是「这段代码为什么这么写」的唯一记录。hibernut 帮你把它们都留好，
再把旧的从硬盘上挪走：

- **自动备份**：去重、压缩（一般 5–10 倍）、加密后再写到任何地方。
- **归档**：一周没打开的会话，先备份、逐字节校验，再从本机移走。**一键放回**
  原来的位置，`claude --resume` / `codex resume` 照常能用。
- **搜索和阅读**全部会话，包括已归档的：网页界面、终端界面、命令行都行。
- **历史版本**：会话文件被改写或截短时，上一个版本会自动保留。
- **多存几份**：文件夹（移动硬盘、NAS）、WebDAV（坚果云）、S3 兼容存储
  （R2、OSS、COS、MinIO）、Google Drive。
- **多台电脑**：在这台查看、接着聊另一台上的会话。只同步会话内容，
  登录信息不出本机，每台电脑各自登录各个工具。
- **让 AI 查你的历史会话**（MCP）：能搜、能读，密钥自动遮掉；放回、归档要你点同意。

全部在本机运行，没有 hibernut 服务器，也不用注册账号。

## 安装

**桌面版**（推荐）：有窗口可以浏览、放回会话，菜单栏 / 托盘常驻，后台自动备份。

- macOS 11+（Apple 芯片和 Intel 通用）：[hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)，把 hibernut 拖进“应用程序”。暂未公证，第一次打开请右键 hibernut →「打开」。
- Windows 10/11：[hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)，只装给当前用户，不需要管理员权限，同时会把 `hibernut` 命令加进 PATH。

**只要命令行**（macOS / Linux）：

```bash
curl -fsSL https://hibernut.com/install.sh | sh
```

也可以在 [Releases](https://github.com/worldwonderer/hibernut/releases) 下载全部版本，或 `cargo install --git https://github.com/worldwonderer/hibernut hibernut`。

## 上手

```bash
hibernut init              # 找到你的会话，显示恢复密钥
hibernut backup            # 备份一次
hibernut                   # 看看能释放多少空间
hibernut archive           # 归档 7 天没打开的会话
hibernut web               # 打开界面
hibernut service install   # 开机后在后台自动备份
```

## 常用命令

| | |
|---|---|
| `hibernut sessions [--agent claude] [--archived] [--can-archive] [-q 关键词]` | 列出会话 |
| `hibernut search <关键词>` | 全文搜索（含已归档） |
| `hibernut show <id>` / `hibernut export <id> -o file.md` | 阅读 / 导出 Markdown（密钥已遮） |
| `hibernut archive [id…] [--older-than 7d] [--dry-run]` | 备份、校验后释放空间 |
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

新电脑上运行 `hibernut init --recover`，输入恢复密钥，添加原来的备份位置，再
`hibernut sync`，所有会话都会出现。恢复密钥请存到密码管理器里：丢了它，
谁都解不开备份，包括我们。

## 安全说明

- 只读取会话，不改动。归档要等备份校验通过后才移走；放回写回原路径。
- 不读取、不复制任何登录凭据（`~/.codex/auth.json`、OAuth token、`~/.claude.json` 里的账号信息）。
- Antigravity 自己的会话列表数据库不动，归档的会话仍会出现在它的列表里，放回后就能打开。

## 许可证

[MIT](LICENSE)。
