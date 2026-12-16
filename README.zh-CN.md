<p align="center">
  <img src="assets/logo.svg" width="72" alt="">
</p>

<h1 align="center">hibernut</h1>

<p align="center"><b>让旧的 AI 编程会话冬眠，随时唤醒。</b></p>

<p align="center"><a href="https://hibernut.com/zh.html">hibernut.com</a> · <a href="README.md">English</a></p>

---

hibernut 把 **Claude Code**、**Codex**、**Antigravity** 的会话备份到你选的移动硬盘、
NAS 或网盘，再把旧的从硬盘上清走。想用哪个，点一下就回来。

- **备份**到移动硬盘、NAS、WebDAV、S3 兼容存储或 Google Drive。去重、压缩、加密，
  不占本机空间。
- **旧会话**（一周没打开）三种处理：
  - **收起**：压缩后留在本机，工具里先看不到，随时放回。
  - **移走**：只存在备份位置，本机空间全部腾出来。
  - **删除**：原文件和备份都删掉，找不回来。
- **放回**到工具原来的位置，`claude --resume`、`codex resume` 照常能用。
- **搜索、阅读**全部会话，包括已收起的。
- **多台电脑**：添加同一个备份位置，就能看到每台电脑的会话。只同步对话，不同步登录信息。
- **MCP**：让 AI 搜你过去的会话，密钥自动遮掉。

全部在本机运行，没有服务器，也不用注册。支持简体中文和英文。

## 安装

- **macOS 11+**：[hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)。
  暂未经过 Apple 公证，第一次打开请到「系统设置 → 隐私与安全性」点「仍要打开」。
- **Windows 10/11**：[hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)。
  只装给当前用户，同时把 `hibernut` 命令加进 PATH。
- **只要命令行**（macOS / Linux）：

  ```bash
  curl -fsSL https://hibernut.com/install.sh | sh
  ```

## 命令行

```bash
hibernut                                   # 有多少会话、能腾出多少空间
hibernut dest add folder /Volumes/备份盘    # 备份存到哪（也可以 webdav、s3、gdrive）
hibernut backup                            # 立刻备份
hibernut archive                           # 收起 7 天没打开的会话
hibernut archive --move                    # ……或者移走
hibernut restore <id>                      # 放回一个会话
hibernut web                               # 打开界面
hibernut service install                   # 在后台自动备份
```

其余命令（搜索、导出、历史版本、删除、同步、校验、mcp、tui）见 `hibernut --help`。
会话 id 只输前几位就行。

## 工作原理

```
~/.claude   ~/.codex   ~/.gemini/antigravity*
      └─────────┬──────────┘
   按内容切块（FastCDC），跨会话去重
                │
   打包 · zstd · age（X25519）
                │
   文件夹 / WebDAV / S3 / Google Drive
```

- 副本读回来、逐个核对 BLAKE3 哈希无误，才删原文件。30 分钟内用过的会话不动。
- 无损压缩，但压不了多少：文字能压 3–5 倍，截图几乎压不动，整个会话通常只有
  1.1–1.5 倍。要腾空间，用「移走」。
- 密钥存在本机，也和备份放在一起，换电脑时自动用上，不用输入。请选只有你能访问的备份位置。
- 不读取、不复制任何登录凭据（`~/.codex/auth.json`、OAuth token、`~/.claude.json` 里的账号信息）。
- Antigravity 自己的会话列表不动，收起的会话仍会出现在里面，放回后再打开。

**Google Drive** 需要你自己的 OAuth 客户端（类型选「桌面应用」，开启 Drive API）：
`hibernut dest add gdrive --client-id … --client-secret …`。只申请 `drive.file` 权限。

**数据**存在 `~/Library/Application Support/hibernut`（macOS）、`%LOCALAPPDATA%\hibernut`
（Windows）或 `~/.config` + `~/.local/share`（Linux）。设置 `HIBERNUT_HOME` 可以换位置。

## 构建

```bash
cargo build --release                       # 命令行、网页界面、MCP、终端界面
cargo build --release -p hibernut-desktop   # 桌面版
cargo test
```

## 许可证

[MIT](LICENSE)
