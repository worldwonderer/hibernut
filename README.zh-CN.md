<div align="center">

<a href="https://hibernut.com/zh.html"><img src="assets/logo.svg" width="88" alt="hibernut"></a>

# hibernut

### 让旧的 AI 编程会话冬眠，随时唤醒。

**把 Claude Code、Codex、Antigravity 的会话备份到你自己的硬盘，**<br>
**把旧的从电脑上清走，想用哪个，点一下就回来。**

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=111111)](https://github.com/worldwonderer/hibernut/releases/latest) [![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE) ![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white) ![Windows](https://img.shields.io/badge/Windows-0078D4?logo=windows&logoColor=white) ![Linux](https://img.shields.io/badge/Linux_(CLI)-FCC624?logo=linux&logoColor=black)

**[官网](https://hibernut.com/zh.html)** &nbsp;·&nbsp; **[下载](#快速开始)** &nbsp;·&nbsp; **[常见问题](#常见问题)** &nbsp;·&nbsp; [English](README.md) · **简体中文**

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-zh-dark.png">
  <img src="assets/readme/overview-zh-light.png" width="860" alt="hibernut 概览：本机 721 个会话来自 Claude Code、Codex 和 Antigravity，占 25.7 GB，已备份到 NAS；其中 402 个超过 7 天没打开，可以收起、移走或删除">
</picture>

</div>

<br>

## 适合你吗？

AI 编程会话会悄悄堆起来。每一段对话、每一次工具输出、每一张截图都留在硬盘上，天天用几个月，就是几十 GB。可其中有些会话是「这段代码为什么这么写」的唯一记录，整个文件夹删掉也不行。

hibernut 把每个会话都安全地存到你选的地方，再把旧的从硬盘上清走：

- **备份**到移动硬盘、NAS、WebDAV、S3 兼容存储或 Google Drive。去重、压缩、加密，备份不占本机空间。
- **清理旧会话**有三种方式，每种都说清楚会话会去哪、能腾出多少。
- **放回**到工具原来的位置，`claude --resume`、`codex resume` 照常能用。
- **搜索、阅读**全部会话，包括已收起的。

如果你每天都在用 Claude Code、Codex 或 Antigravity，硬盘越来越满，或者舍不得丢掉旧对话，它就适合你。全部在本机运行，没有服务器，也不用注册。

## 快速开始

**1 · 安装。**

| | |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)（Apple 芯片和 Intel 通用） |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)（只装给当前用户，不用管理员权限） |
| **命令行**（macOS / Linux） | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut 还没经过 Apple 公证。如果 macOS 提示无法验证，打开「系统设置 → 隐私与安全性」点「仍要打开」，只需一次。Windows 安装包会顺便把 `hibernut` 命令加进 PATH。全部文件和校验和在 [Releases](https://github.com/worldwonderer/hibernut/releases) 页面。</sub>

**2 · 添加备份位置。** 打开 hibernut，进「设置 → 添加备份位置」，选移动硬盘或 NAS 上的一个文件夹（也可以 WebDAV、S3）。要设置的就这一项。

**3 · 清理旧会话。** 概览页会告诉你有多少会话一周没打开，每种处理方式能腾出多少。选一个就行。

也可以用命令行：

```sh
hibernut                                   # 有多少会话、能腾出多少空间
hibernut dest add folder /Volumes/备份盘    # 备份存到哪（也可以 webdav、s3、gdrive）
hibernut archive                           # 收起 7 天没打开的会话
hibernut archive --move                    # ……或者移走
hibernut archive --move --hibernated       # 把已收起的也移走
hibernut restore 2c81                      # 放回一个会话（id 只输前几位）
hibernut search "支付回调"                  # 搜索全部会话
hibernut usage                             # 最近 30 天用了多少 token，按模型分
hibernut usage --by request                # 最近的每个请求，用了哪个模型
hibernut service install                   # 在后台自动备份
hibernut update                            # 更新到最新版本
```

其余命令（导出、历史版本、删除、同步、校验、mcp、tui）见 `hibernut --help`。

## 能做什么

### 旧会话的三种处理

| | 存在哪 | 能腾出多少 | 怎么回来 |
| :-- | :-- | :-- | :-- |
| **收起** | 压缩后留在本机 | 一部分（会话里多是截图，约 10–30%） | 点一下，断网也行 |
| **移走** | 只在备份位置 | 全部 | 点一下，从备份位置取回 |
| **删除** | 哪都没有，备份也删 | 全部 | 找不回来 |

收起的会话压缩后放在 hibernut 的数据文件夹里（设置里能看到位置），备份位置也会存一份。之后可以改主意：已收起的可以再移走，把空间也腾出来。

副本读回来、逐个核对哈希无误，才删原文件。30 分钟内用过的会话会跳过。磁盘快满时分批处理，空间不够就先停下。

### 备份不打扰你

会话按内容切块，跨会话去重，打包后用 zstd 压缩、age 加密，再写到你的备份位置，本机不留东西。工具改写或截短了会话，之前的版本也会保留，随时能找回。

### 放回就能接着聊

放回会把每个文件放到工具原来的位置：Claude Code 的对话连同工具输出和子代理，Codex 的对话连同它派生的子线程，Antigravity 的对话和 brain 文件夹。继续对话的命令已经准备好，复制就能用。项目目录搬走了，hibernut 会问你现在在哪。

### 多台电脑

在另一台电脑上添加同一个备份位置，hibernut 会用上存在那里的密钥，不用输入任何东西。每台电脑的会话都能看到，想在这台接着聊就复制过来。只同步对话，登录信息不出本机。

### 看 token 花在哪

「用量」页按模型、工具和日期统计 token：输入、输出、缓存命中率、请求数，再按各家 API 牌价估算费用。「请求」一栏逐个列出每次请求：用的哪个模型、思考强度、输入输出、耗时、费用、来自哪个会话。数字直接从本机的会话文件里读，同一次请求只算一次，子代理和 `codex exec` 也算在内。价格表内置在程序里，不联网。会话收起、移走或删除后，数字还在。

### 让 AI 查你的历史

`hibernut mcp install claude codex` 让你的 AI 工具能搜索、阅读过去的会话，密钥自动遮掉。从那里放回或收起任何东西，都要你点同意。

## 支持的工具

| 工具 | 会话位置 | 继续对话 |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex**（桌面版、IDE、命令行） | `~/.codex/sessions`、`~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity**（桌面版和 `agy`） | `~/.gemini/antigravity`、`~/.gemini/antigravity-cli` | 在 Antigravity 里打开 |

只算各工具自己列出来的对话：`codex exec` 跑出来的记录和辅助线程不动。

## 隐私和安全

- 只读取会话。收起、移走都要等副本校验通过才删原文件。
- 不读取、不复制任何登录凭据（`~/.codex/auth.json`、OAuth token、`~/.claude.json` 里的账号信息）。
- 备份用 age（X25519）加密。密钥存在本机，也和备份放在一起，新电脑才能打开。请选只有你能访问的备份位置：自己的硬盘、NAS 或私有存储桶。
- 没有 hibernut 服务器。除了你添加的备份位置，只会每天向 GitHub 查一次有没有新版本（不带任何关于你或会话的信息，可以在设置里关掉）。更新安装前会核对发布页的 SHA-256 校验值。

## 常见问题

<details>
<summary><strong>收起为什么省得这么少？</strong></summary>

压缩是无损的。文字能压 3–5 倍，但会话的大头是 base64 截图，几乎压不动，整个会话通常只有 1.1–1.5 倍。概览会先用你自己的会话估算能省多少。想把空间全部腾出来，用「移走」。

</details>

<details>
<summary><strong>第一次打开会把硬盘写满吗？</strong></summary>

不会。没添加备份位置之前，hibernut 什么都不备份；添加之后，备份也是写到那里，不写本机。

</details>

<details>
<summary><strong>换了新电脑，怎么找回会话？</strong></summary>

装好 hibernut，添加原来的备份位置。它会在那里找到密钥，列出你备份过的全部会话，想用哪个就放回哪个。

</details>

<details>
<summary><strong>收起之后还能看吗？</strong></summary>

能。随时在 hibernut 里搜索、阅读；想在工具里接着聊，再放回。Antigravity 自己的会话列表里仍会显示收起的对话，放回后再打开。

</details>

<details>
<summary><strong>怎么用 Google Drive？</strong></summary>

Google 要求每个应用用自己的 OAuth 客户端：在 [Google Cloud 控制台](https://console.cloud.google.com/apis/credentials) 建一个（类型选「桌面应用」），开启 Drive API，然后运行 `hibernut dest add gdrive --client-id … --client-secret …`。只申请 `drive.file` 权限。

</details>

<details>
<summary><strong>hibernut 自己的数据存在哪？</strong></summary>

macOS 在 `~/Library/Application Support/hibernut`，Windows 在 `%LOCALAPPDATA%\hibernut`，Linux 在 `~/.config/hibernut` 和 `~/.local/share/hibernut`。设置 `HIBERNUT_HOME` 可以换位置。

</details>

## 构建

```sh
cargo build --release                       # 命令行、网页界面、MCP、终端界面
cargo build --release -p hibernut-desktop   # 桌面版（macOS / Windows）
cargo test
```

## 致谢

[LINUX DO](https://linux.do)

## 许可证

[MIT](LICENSE)
