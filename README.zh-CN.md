<div align="center">

<a href="https://hibernut.com/zh"><img src="assets/logo.svg" width="76" alt="hibernut"></a>

# hibernut

**归档旧的 AI 编程会话，搜索全部历史对话，查看 Token 用量。**<br>
**支持 Claude Code、Codex 与 Antigravity。**

旧会话由你手动归档，或者到期自动归档，归档后加密压缩保存。归档了照样能离线搜索，需要时恢复，接着往下聊。<br>
只用这台电脑就行，不需要外置盘、账号或服务器。

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=18181B)](https://github.com/worldwonderer/hibernut/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-18181B)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-52525B)

**[官网](https://hibernut.com/zh)** &nbsp;·&nbsp; **[在线交互演示](https://hibernut.com/zh#app-preview)** &nbsp;·&nbsp; **[快速开始](#快速开始)** &nbsp;·&nbsp; **[常见问题](#常见问题)** &nbsp;·&nbsp; [English](README.md) · **简体中文**

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-zh-dark.png">
  <img src="assets/readme/overview-zh-light.png" width="880" alt="hibernut 概览：已归档会话与释放的空间、会话记忆、近 30 天用量，以及各工具的会话分布">
</picture>

</div>

<br>

## 为什么需要 hibernut？

AI 编程工具会把每个会话都留在硬盘上：完整对话、工具输出、粘贴进去的截图。每天用 **Claude Code**、**Codex** 和 **Antigravity** 写代码，慢慢就会占掉很多 GB。这些文件里又有以后还用得上的答案：上次打包后页面白屏是怎么修好的，本地登录配了哪几个环境变量，Token 都花在了哪里。而且它们不会一直都在：Claude Code 默认会自己删掉 30 天没用过的会话（`cleanupPeriodDays`）。

在 **hibernut** 里，会话只有两种状态：**活跃** 和 **已归档**。

- **归档**：手动挑选旧会话归档，或者让 hibernut 自动归档超过 30 天未修改的会话。第一次打开时由你选，选好之前不会归档任何东西。
- **搜索**：活跃和已归档的会话一起搜，不用联网，可以按关键词，也可以按意思。
- **恢复**：把会话放回原来的目录，用 `claude --resume`、`codex resume` 或 `agy --resume` 继续。
- **用量**：工具记录下来的每个请求都只算一次，子代理和 `codex exec` 也算在内，会话归档后数据还在，可以导出成图片。

## 怎么用

1. **选择旧会话怎么处理。** 只手动归档，或者超过 30 天未修改就自动归档。备份位置（移动硬盘、NAS、WebDAV、S3 兼容存储、Google Drive）可加可不加。
2. **挑选并归档。** hibernut 列出旧会话，不想归档的取消勾选。每个会话都先备份、校验，然后才移除原文件。
3. **查找和阅读。** 一个搜索框（`⌘K` 或 `/`）搜遍三款工具、两种状态，还可以按工具、项目和时间筛选。点开结果会直接定位到匹配的那条消息。在对话里按 `⌘F` / `Ctrl+F` 可以查找整段对话，点 **提问列表** 能跳到你问过的任何一句。Claude Code 和 Codex 会话里的图片也会显示出来。
4. **接着聊。** **恢复** 之后会显示一张回执：文件放在哪里、和备份是否一致、用什么命令继续。想换个工具接着做，点 **复制给其他工具**，会得到一份可以直接粘贴的精简版。

## 快速开始

**1 · 安装**

| 平台 | 下载 / 安装命令 |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)（Apple 芯片与 Intel 通用） |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)（当前用户安装，无需管理员权限） |
| **命令行**（macOS / Linux） | `curl -fsSL https://hibernut.com/install.sh \| sh` |

每个版本都附带 SHA‑256 校验和：[SHA256SUMS.txt](https://github.com/worldwonderer/hibernut/releases/latest/download/SHA256SUMS.txt)。想核对的话，运行 `shasum -a 256 hibernut-macos.dmg`，Windows 在 PowerShell 里运行 `Get-FileHash hibernut-windows-setup.exe`。

> [!NOTE]
> **在 macOS 上第一次打开。** hibernut 没有经过 Apple 公证，第一次打开会被 macOS 拦下。放行一次就行：
> 1. 把 hibernut 拖进「应用程序」并打开，然后关掉提示。
> 2. 打开 **系统设置 → 隐私与安全性**，往下滚动到「安全性」，点 hibernut 旁边的 **仍要打开**。这个按钮在你尝试打开应用后的大约一小时内有效。
> 3. 再次确认 **仍要打开**（或 **打开**），并输入登录密码。
>
> macOS 11 和 12 在 **系统偏好设置 → 安全性与隐私 → 通用** 里。命令行版不需要这一步。

Windows 安装包会自动把 `hibernut` 命令加入 PATH。macOS 桌面版不会，想用下面的命令，还要运行一次表格里的安装命令。

**2 · 第一个界面** —— 选 **只手动归档**，或者 **自动归档超过 30 天未修改的会话**；需要的话再加一个备份位置。不加的话，归档的会话加密压缩后留在这台电脑上，断网也能恢复，但没有异地副本。如果你用 Claude Code，请把归档天数设得比 30 天短，或者加一个备份位置，这样在 Claude Code 删掉会话之前，hibernut 已经有了副本；第一个界面上可以直接选 14 天。全文搜索马上可用；**语义搜索** 是可选的，需要下载一次 223 MB 的模型。

**3 · 命令行**

```sh
# 看看现状
hibernut status                              # 会话数、占用空间、近 30 天用量
hibernut sessions --can-archive              # 现在归档会处理哪些会话

# 归档
hibernut settings auto-archive off           # 只手动归档；也可以是 30d、14d 等
hibernut key export ~/hibernut-key.txt       # 保存恢复密钥，之后请移到别的地方
hibernut archive --dry-run                   # 先看看会做什么
hibernut archive                             # 开始前会先问你；脚本里加 --yes

# 搜索和恢复
hibernut recall "打包后页面白屏怎么修的"
hibernut recall "跨域带不上 Cookie" --agent codex --since 30d
hibernut search 跨域 Cookie                  # 列出同时包含这些词的会话
hibernut show 4b9e1c2a                       # 查看一个会话
hibernut restore 4b9e1c2a                    # 恢复会话，并给出继续对话的命令
hibernut export 4b9e1c2a --brief             # 精简版，可以贴到别的工具里

# 用量
hibernut usage                               # 近 30 天，按模型
hibernut usage --range today --by request    # 逐个请求

# 可选
hibernut dest add folder /Volumes/Backup     # 添加备份位置，会让你设置备份密码
hibernut backup                              # 立刻备份一次
hibernut memory enable                       # 启用语义搜索：下载模型并建索引
hibernut mcp install claude codex            # 让 AI 工具也能搜历史会话
hibernut service install                     # 在后台自动备份和归档，登录时启动
```

`recall` 找的是对话片段，只对上一部分词也会列出来。`search` 要求每个词都出现，先后不限；要按原文找一整句，就在单引号里再加一层双引号：`hibernut search '"跨域带不上 Cookie"'`。`archive --query` 也按这个规则挑选会话。

`search` 搜的是标题，以及你和 AI 说过的话。`recall` 还会搜工具调用和工具输出：输出太长时只留开头 300 个和结尾 600 个字符，因为报错多半在结尾。

超过 2,000 个字符的消息，`show` 只显示开头，并会注明。`export` 把整个对话写成 Markdown。

`export --brief` 和 **复制给其他工具** 给出的内容一样：最早的提问加上最近的消息，最多 16,000 个字符，不含工具调用，密钥已遮盖。

自动归档需要 hibernut 在后台运行（打开桌面版，或者运行 `hibernut service install`），并且在你保存恢复密钥之后才会开始。`hibernut init` 会列出你的会话，同时也等于选择了 30 天自动归档，除非你之前设置过 `auto-archive`。`4b9e1c2a` 代表会话 ID 的开头几位，用 `hibernut sessions` 可以查到。

<details>
<summary><strong>在脚本里使用</strong></summary>

`status`、`sessions`、`search`、`recall`、`archive`、`restore`、`backup`、`sync`、`devices`、`usage` 和 `memory status` 支持 `--json`。进度和提问输出到 stderr。

```sh
hibernut sessions --can-archive --json | jq -r '.items[] | "\(.session_id)  \(.size)"'
hibernut archive --yes --json | jq '{archived: (.archived | length), failed: (.failed | length), freed}'
```

只要有会话失败，或者备份位置连不上，`archive`、`backup` 和 `sync` 就以 1 退出，报告照样输出。你指定的会话只要有一个没删掉，`delete` 也以 1 退出。恢复密钥还没保存时，没有终端就不能归档，加了 `--yes` 也一样：请先运行一次 `hibernut key export <文件>`。备份密码用环境变量 `HIBERNUT_PASSPHRASE` 传入，或者用 `--passphrase-stdin` 从标准输入读取。

</details>

其余命令见 `hibernut --help`，例如 `export`、`versions`、`verify`、`prune` 和 `tui`。

## 技术细节

### 1 · 会话记忆

hibernut 直接索引对话原文，不用大模型写摘要，所以报错码、参数和当时的理由都是原样。

- **全文和语义**：SQLite `FTS5` 全文索引，能处理中文（简体和繁体可以互相搜到）、代码标识符，以及 `C++`、`.env` 这类带符号的名称；启用语义搜索后再加上多语言模型的 `int8` 向量。每条结果都会标明匹配了哪些词，或者是按意思找到的。
- **出处**：工具、项目、日期、会话 ID、消息编号，以及前后的片段。
- **覆盖范围**：还没读完所有会话时，hibernut 会告诉你目前能搜到多少个。
- **在本机运行**：模型（`ibm-granite/granite-embedding-107m-multilingual`，223 MB，Apache‑2.0）在你的 CPU 上运行，建索引用低优先级后台线程，可以暂停。搜索不需要联网。

### 2 · 给 AI 工具用（MCP）

```sh
hibernut mcp install claude codex
```

这条命令把 hibernut 的本地 MCP 服务注册到 Claude Code 和 Codex。Antigravity 需要把下面这段加进 `~/.gemini/config/mcp_config.json`；`hibernut mcp install agy` 会输出它，并填好 `hibernut` 的完整路径，**设置 → 连接 AI 工具** 里也有复制按钮：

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

| 工具 | |
| :-- | :-- |
| `recall_memory`、`search_sessions`、`read_session`、`session_stats`、`check_request` | 只读，直接返回结果 |
| `restore_session`、`archive_sessions` | 只提交请求，你批准之后才会执行：在 hibernut 窗口里，或在终端里运行 `hibernut approve` |

`recall_memory` 和 `read_session` 每次最多返回约 8,000 个 Token。超过 4,000 个字符的消息，`read_session` 会先缩短，并告诉 AI 怎样接着往下读。设置里可以关掉 AI 访问，关掉后 AI 工具也不能用 `hibernut` 命令。归档、删除、批准请求和查看恢复密钥，任何时候都只能由你本人来做。hibernut 靠 Claude Code、Codex 和 Antigravity 设置的环境变量认出它们：能防止误操作，但防不住存心绕过的程序。

**Agent Skill**：这个 skill 让 AI 工具知道什么时候该用 hibernut：找以前的修复办法和决定、统计 Token、看旧会话占了多少空间。归档和删除仍然由你自己来做。先装好 hibernut，再给 Claude Code、Codex 和 Antigravity 装上 skill（需要 Node.js）：

```sh
npx skills add worldwonderer/hibernut -g
```

只用 Claude Code、没有 Node.js 的话：

```sh
claude plugin install hibernut --marketplace worldwonderer/hibernut
```

两种选一种就行。用 Codex 的话，请把上面的 MCP 服务也装上：Codex 的沙箱会拦住 `hibernut` 命令，要你允许才能运行。`npx skills` 不是 hibernut 的一部分，它会匿名上报安装次数；在命令前加上 `DISABLE_TELEMETRY=1` 可以关掉。

AI 在旧会话里查到的内容会成为当前对话的一部分，也就会发给这个 AI 工具的服务商。

### 3 · 用量和分享卡

**用量** 页和 `hibernut usage` 按模型、工具、日期或单个请求显示输入、输出、缓存读取、命中率和请求数，范围可以是今天、7 天、30 天或全部。费用按内置的 API 标价表折算，只是等价金额，不是你的账单。没有公开价格的模型标为「未计价」，不会算成 $0。Claude Code 有些后台请求不写进记录，所以它自己统计的总数可能高出百分之几。

**分享卡** 是一张 2400×1350 的 PNG，内容就是你当前筛选的时间、工具、项目或会话，在本机绘制。卡片上有总数、工具名和你勾选的模型名。只有按项目或会话筛选时，才会出现项目名或会话标题，也可以去掉。模型名里的路径、主机名和邮箱会被截掉。

### 4 · 归档、恢复和同步

- **归档时做什么**：会话先切块、去重，用 `zstd` 压缩，再用 `age`（X25519）加密。存好的副本会读回来，用 BLAKE3 哈希比对，一致之后才移除原文件。中途出错的话，原文件保留，hibernut 会说明原因。
- **存在哪里**：有备份位置时，归档的会话只存在那里，这台电脑上除了搜索索引不再占空间。这时要恢复会话或者查看完整对话，得能连上那个位置。在 **设置 → 归档后存在哪里** 可以改成本机也留一份压缩副本。没有备份位置时，加密压缩后留在这台电脑上。
- **哪些不动**：最近 30 分钟内改动过的会话不归档；还开着的 Claude Code 会话也不归档，不管多久没输入；刚恢复的会话 30 分钟内也不会自动归档。Codex 会话如果有较新的分叉还接着它，会等分叉也归档了才能归档，因为分叉自己的文件里只有分叉之后的内容。
- **恢复**：对话、工具输出、子代理文件和 Antigravity 的 `brain` 目录都放回工具原来读取的位置，每个文件都用 BLAKE3 和备份比对。恢复 Codex 分叉时，它所接续的已归档会话会一起恢复。项目挪了位置，可以用 `--project-dir 目录` 或 `--map 旧路径=新路径`。
- **多台电脑**：都指向同一个备份位置，就能互相看到、搜索和恢复会话。第二台电脑要先添加这个位置，再归档或备份：两套各自独立的备份不能合并。

### 5 · 备份密码和恢复密钥

备份用一把密钥加密，密钥在你的电脑上生成。在别的电脑上打开备份有两种办法：

| | 备份密码 | 恢复密钥 |
| :-- | :-- | :-- |
| 是什么 | 添加第一个备份位置时由你设置，至少 8 个字符 | 密钥本身，形如 `AGE-SECRET-KEY-…` |
| 能打开什么 | 解开备份位置里存着的那份密钥，让另一台电脑接入 | 不用密码，直接打开备份 |
| 在哪里用 | 在另一台电脑上添加同一个备份位置时输入 | 在另一台电脑上先运行 `hibernut key recover`，再添加备份位置 |
| 修改或查看 | `hibernut key passphrase` | `hibernut key show`、`hibernut key export <文件>` |

备份位置里的密钥始终是加密的。第一次移除原文件之前，hibernut 会让你先保存恢复密钥。

两样都丢了，原来做备份的那台电脑仍然能打开，也可以在上面重新设置密码。如果那台电脑也没了，就没有人能打开这些备份。

## 实测

0.3.1 正式构建，Apple M4，虚构的会话库：600 个会话，连同截图共 1.1 GB，7,826 个中英文片段。

| | 全文 | 全文 + 语义 |
| :-- | :-- | :-- |
| 应用已打开时搜索（中位数） | 约 14 ms | 约 24 ms |
| `hibernut recall`，每次都是新进程（中位数） | 约 23 ms | 约 250 ms |
| AI 工具启动 hibernut 后的第一次 MCP 调用（中位数） | 约 24 ms | 约 240 ms |

新进程要先打开索引、检查有没有新会话，启用语义搜索时还要加载模型。这个会话库第一次建全文索引大约用了 3 秒。命令行程序在 Apple 芯片上是 16 MB；语义模型 223 MB，另外下载。

## 支持的工具

| 工具 | 会话目录 | 恢复后继续对话 |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex**（桌面版、IDE、命令行） | `~/.codex/sessions`、`~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity**（桌面版） | `~/.gemini/antigravity` | 在 Antigravity 中打开 |
| **Antigravity 命令行**（`agy`） | `~/.gemini/antigravity-cli` | `agy --resume <id>` |

hibernut 会给出完整的命令，需要先进入项目目录的也会带上。在 Windows 上，这条命令要粘贴到 PowerShell，不能用于 `cmd.exe`。Claude Code 或 Codex 的目录不在默认位置时，用 `hibernut settings claude-dir 目录` 或 `codex-dir 目录` 指定。

旧版 Antigravity 的对话（`.pb` 文件）同样可以归档和恢复，但 hibernut 读不出里面的文字，不能查看，也搜不到内容。

只有你自己的对话会列为会话。子代理线程跟着启动它的会话一起归档。后台 `codex exec` 的文件留在原处。两者的用量都计入「用量」。

会话里的链接会原样保留。链接指向别处的文件时，会把那个文件的内容一起存下来；指向别处的文件夹时，文件夹里的内容既不会保存，也不会移除。

## 隐私与安全

- **扫描只读不写。** 列出、搜索会话和统计用量都不会改动会话文件。归档时，存好的副本校验通过之后才移除原文件。
- **不碰登录文件**：不读取也不备份 `~/.codex/auth.json`、`~/.claude.json` 和 OAuth Token。
- **哪些是加密的**：归档的会话和用于同步的记忆包，不论在本机还是在备份位置。
- **哪些没有加密**：本机的搜索索引 `index.db`。里面是遮盖过密钥的会话文字，只有你的系统账户能读；旁边的 `folders` 记着会话文件夹里的文件名，也一样。如果要防硬盘被人拿走，请开启 FileVault、BitLocker 或 LUKS。
- **密钥遮盖**：密码、API Key、Token、私钥和 URL 里的凭据在写入索引之前替换为 `***`，显示或交给 AI 之前再处理一遍。它靠名称和已知格式识别，会有漏网的，比如写在普通句子里的密码（“my password is correcthorsebattery”）。归档的会话本身不遮盖，恢复出来和原来一模一样。
- **联网**：只连接你添加的备份位置、GitHub（每天检查一次更新，可以关掉），以及启用语义搜索时的 Hugging Face 或其镜像。代理优先用环境变量 `HTTPS_PROXY`，没有设置时用 macOS 或 Windows 系统设置里的 HTTPS 代理；局域网里的服务器直接连接。不支持 SOCKS 代理。没有遥测。更新包会核对该版本的 SHA‑256 校验和。

## 常见问题

<details>
<summary><strong>归档之后还能搜到吗？</strong></summary>

能。会话文字留在本机的搜索索引里，「查找」页、`hibernut recall` 和 AI 工具都会把活跃和已归档的会话放在一起搜，也可以直接打开看，前提是能连上存放它的备份位置。想在原来的工具里接着聊，才需要恢复。

</details>

<details>
<summary><strong>一定要有移动硬盘或 NAS 吗？</strong></summary>

不用。没有备份位置时，归档的会话加密压缩后留在这台电脑上，断网也能恢复。能省多少空间看内容：文字能压得很小，截图几乎压不动。这种方式没有第二份副本，硬盘坏了就一起没了。以后可以在「设置」里随时添加备份位置。

</details>

<details>
<summary><strong>30 天能改吗？能关掉自动归档吗？</strong></summary>

都可以，在 **设置 → 归档** 里选 7、14、30、90 天，或者关闭。命令行是 `hibernut settings auto-archive 14d` 或 `off`。天数从会话文件最后一次修改算起，只是查看不会重新计时。

</details>

<details>
<summary><strong>Claude Code 不是会自己删除旧会话吗？</strong></summary>

会。它默认删除超过 30 天未修改的会话，而且不会提示；从 Claude 桌面版发起的会话除外。在那之前已经由 hibernut 归档或备份的，照样能搜到，也能恢复。保险起见，下面三个办法任选一个，前两个需要 hibernut 在后台运行：

- 提早归档：`hibernut settings auto-archive 14d`。
- 添加备份位置，会话还没归档时就会自动备份。
- 让 Claude Code 留久一点：在 `~/.claude/settings.json` 里调大 `cleanupPeriodDays`。

如果你的设置可能来不及留副本，hibernut 会提醒你，但不会去改 Claude Code 的设置。恢复出来的会话保留原来的日期，所以请尽快继续；已归档的副本会保留。

</details>

<details>
<summary><strong>语义搜索会让安装包变大，或者让电脑发烫吗？</strong></summary>

模型不在安装包里，运行 `hibernut memory enable` 时下载一次（223 MB）。建索引分成小批，以低优先级运行。历史会话多的话要花一些时间，期间可以照常用全文搜索。

</details>

<details>
<summary><strong>换新电脑怎么办？</strong></summary>

安装 hibernut，在新电脑上归档之前先添加同一个备份位置，输入备份密码。第一次同步完成后，所有会话都会列出来，也都能搜到，想继续哪个就恢复哪个。忘了密码的话，先运行 `hibernut key recover` 输入恢复密钥。

</details>

<details>
<summary><strong>Google Drive 怎么配置？本地数据在哪里？</strong></summary>

在 [Google Cloud 控制台](https://console.cloud.google.com/apis/credentials) 创建「桌面应用」OAuth 客户端并启用 Drive API，然后在终端运行 `hibernut dest add gdrive --client-id … --client-secret …`。hibernut 只能访问它自己创建的文件（`drive.file`）。

本地数据在 `~/Library/Application Support/hibernut`（macOS）、`%LOCALAPPDATA%\hibernut`（Windows）或 `~/.config/hibernut` 与 `~/.local/share/hibernut`（Linux），可以用 `HIBERNUT_HOME` 和 `HIBERNUT_MODEL_DIR` 改。

</details>

## 构建

```sh
cargo build --release                       # 命令行、网页界面、MCP、终端界面
cargo build --release -p hibernut-desktop   # 桌面版（macOS / Windows）
cargo test
```

## 致谢

- 简繁对应用的是 [OpenCC](https://github.com/BYVoid/OpenCC)（Apache‑2.0）的字表。
- 本地会话记忆检索受 [huggingface/funes](https://github.com/huggingface/funes)（Apache‑2.0）启发。
- [LINUX DO](https://linux.do)

## 许可证

[MIT](LICENSE)
