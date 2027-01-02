<div align="center">

<a href="https://hibernut.com/zh"><img src="assets/logo.svg" width="76" alt="hibernut"></a>

# hibernut

**面向 Claude Code、Codex 与 Antigravity 的本地会话加密归档、原文搜索、MCP 接入与 Token 用量统计工具**

释放数十 GB 历史会话占用的磁盘空间，完整留存每一次排障过程与架构决策。<br>
100% 本机离线可查，无需注册账号、云端服务或外置硬盘。

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=18181B)](https://github.com/worldwonderer/hibernut/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-18181B)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-52525B)

**[官方网站](https://hibernut.com/zh)** &nbsp;·&nbsp; **[在线交互预览](https://hibernut.com/zh#app-preview)** &nbsp;·&nbsp; **[快速开始](#快速开始)** &nbsp;·&nbsp; **[接入 AI 工具 (MCP & Skill)](#2--接入-ai-工具mcp-与-agent-skill)** &nbsp;·&nbsp; **[常见问题](#常见问题)** &nbsp;·&nbsp; [English](README.md) · **简体中文**

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-zh-dark.png">
  <img src="assets/readme/overview-zh-light.png" width="880" alt="hibernut 概览界面：展示已归档会话数与释放空间、跨工具会话搜索、近 30 天 Token 用量及各工具会话分布">
</picture>

</div>

<br>

## 为什么需要 hibernut？

日常使用 **Claude Code**、**Codex** 和 **Antigravity** 开发时，完整对话、工具调用输出、子代理记录以及粘贴的截图都会持续写入本地磁盘，很快就会累积数十 GB；与此同时，Claude Code 默认会在后台静默清理超过 30 天未修改的历史会话（`cleanupPeriodDays`）。

但这些历史会话恰恰沉淀着最关键的工程经验：某次构建白屏如何定位、本地鉴权依赖哪些环境变量、某个模块为何放弃旧方案，以及上亿 Token 具体消耗在哪些项目与模型上。

**hibernut** 将所有会话统一收敛为 **活跃** 与 **已归档** 两种状态，兼顾空间清理与历史回溯：

- **先校验后清理的加密归档**：支持手动勾选或按闲置天数（默认 30 天）自动将旧会话切块去重、`zstd` 压缩并以 `age` 加密存储；归档副本完整读回并通过 `BLAKE3` 哈希校验后，才会清理原文件。
- **跨工具毫秒级离线搜索**：把三款工具的活跃与已归档会话纳入同一套本地索引，既支持 SQLite `FTS5` 精确全文搜索，也支持可选本地多语言模型的语义搜索。
- **逐字节无损恢复与跨工具续接**：一键将会话还原回原工具目录并生成续聊命令（`claude --resume`、`codex resume`、`agy --resume`），或导出脱敏精简摘要直接粘贴到另一款 AI 工具继续推进。
- **MCP 接入与人机权限隔离**：通过本地 MCP 服务与 Agent Skill 让 AI 编程工具主动搜索过往排障方案和 Token 开销；归档、删除、密钥与审批操作严格限制由用户本人执行。
- **去重 Token 统计与本地分享卡**：对主会话、子代理与 `codex exec` 的每次模型请求精确去重计数，归档后历史统计依然保留，并可在本机渲染 2400×1350 高清 PNG 用量分享卡。

## 工作流程

1. **设定归档策略**：首次启动时明确选择 **仅手动归档** 或 **自动归档超过 30 天未修改的会话**（如果 Claude Code 会抢先删除会话，则会提早，通常是 14 天；可在设置里改为 7 / 14 / 30 / 90 天）。在你做出选择前不会改动任何文件；也可按需绑定移动硬盘、NAS、WebDAV、S3 兼容对象存储或 Google Drive 作为备份位置。
2. **预览并安全归档**：hibernut 列出待归档会话，取消勾选即可保留在原处。其余会话经压缩加密写入目标位置、读回并完成 `BLAKE3` 校验后，才移除原始文件。
3. **统一搜索与阅读**：按 `⌘K`（或 `/`）即可跨工具、跨状态搜索，支持按工具、项目路径与时间段过滤。点开结果直达匹配消息，对话内支持 `⌘F` / `Ctrl+F` 全文查找与 **提问列表** 快速跳转，并直接渲染 Claude Code 与 Codex 会话中的内嵌图片。
4. **原地恢复或跨工具接力**：点击 **恢复** 将全部会话文件还原至原目录，展示逐字节校验回执与完整续聊命令；若想切换到其他 AI 工具继续开发，点击 **复制给其他工具** 即可获取自动遮盖密钥的上下文摘要。

## 快速开始

### 1 · 下载与安装

| 平台 | 安装包 / 命令行安装 |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)（Apple 芯片与 Intel 通用） |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)（当前用户安装，无需管理员权限） |
| **命令行版**（macOS / Linux） | `curl -fsSL https://hibernut.com/install.sh \| sh` |

每次发布均提供 SHA-256 校验文件 [SHA256SUMS.txt](https://github.com/worldwonderer/hibernut/releases/latest/download/SHA256SUMS.txt)：macOS / Linux 可运行 `shasum -a 256 hibernut-macos.dmg` 核对，Windows 可在 PowerShell 中运行 `Get-FileHash hibernut-windows-setup.exe` 核对。

> [!NOTE]
> **macOS 首次启动说明**：桌面版暂未申请 Apple 公证，首次打开时需在系统设置中放行一次：
> 1. 将 **hibernut** 拖入「应用程序」并尝试打开一次，关闭弹出的提示框。
> 2. 打开 **系统设置 → 隐私与安全性**，滑至底部「安全性」区域，点击 hibernut 旁的 **仍要打开**（该按钮在尝试启动后约 1 小时内有效）。
> 3. 在确认弹窗中再次点击 **仍要打开**（或 **打开**）并输入系统登录密码。
>
> *（macOS 11 / 12 路径为 **系统偏好设置 → 安全性与隐私 → 通用**；通过 `install.sh` 安装的命令行程序不受此限制。）*

Windows 安装包会自动将 `hibernut` 加入当前用户的 `PATH`；macOS 桌面应用不会修改终端环境变量，如需在终端使用 `hibernut` 命令，请额外执行一次上表中的 `curl` 安装命令。

### 2 · 首次配置

在引导页选择 **仅手动归档** 或 **自动归档闲置会话**，并可按需添加备份位置。未配置外部备份位置时，归档包会加密压缩保存在本机磁盘，断网也可随时恢复（仅省出磁盘空间，无异地冗余副本）。

如果你重度使用 **Claude Code**，建议在引导页选择 **自动归档**（此时默认为 14 天）或添加备份位置，确保在 Claude Code 默认 30 天自动清理前留好加密副本。全文搜索安装即用；可选的 **语义搜索** 仅需一次性下载 223 MB 本地向量模型。

### 3 · 命令行常用操作

```sh
# 查看全局状态与待归档会话
hibernut status                              # 活跃/归档会话数、磁盘占用与近 30 天 Token 概览
hibernut sessions --can-archive              # 列出当前符合归档条件的会话

# 配置策略与执行归档
hibernut settings auto-archive off           # 仅手动归档；或设为 7d、14d、30d、90d
hibernut key export ~/hibernut-key.txt       # 导出恢复密钥，请妥善转移至本机以外保存
hibernut archive --dry-run                   # 预览本次归档将处理的会话与预计释放空间
hibernut archive                             # 交互式确认后归档；个人脚本可加 --yes

# 搜索、阅读与恢复
hibernut recall "打包后页面白屏怎么修的"
hibernut recall "跨域带不上 Cookie" --agent codex --since 30d
hibernut search 跨域 Cookie                  # 列出同时包含全部关键词的会话
hibernut show 4b9e1c2a                       # 在终端阅读会话原文
hibernut restore 4b9e1c2a                    # 还原会话文件并输出续聊命令
hibernut export 4b9e1c2a --brief             # 导出脱敏精简版上下文，便于粘贴到其他工具

# Token 用量分析
hibernut usage                               # 近 30 天按模型汇总用量与 API 估算费用
hibernut usage --range today --by request    # 按单次请求查看今日明细

# 可选扩展：备份存储、语义搜索、AI 工具连接与后台服务
hibernut dest add folder /Volumes/Backup     # 添加备份位置（首次添加将引导设置备份密码）
hibernut backup                              # 立即执行一次增量备份
hibernut semantic enable                     # 下载 223 MB 向量模型并建立本地语义索引
hibernut mcp install claude codex            # 将本地 MCP 服务注册至 Claude Code 与 Codex
hibernut service install                     # 安装登录自启服务，后台执行备份与自动归档
```

- **`recall` 与 `search` 的区别**：`recall` 面向具体段落召回（支持部分词命中与语义相似匹配，搜索范围涵盖对话正文以及工具调用和输出——长输出保留开头 300 字符与末尾报错集中的 600 字符）。`search` 面向整篇会话筛选，要求所有关键词同时出现在标题或你与 AI 的对话中；如需精确匹配短语，请在单引号内嵌套英文双引号：`hibernut search '"跨域带不上 Cookie"'`。`archive --query` 沿用与 `search` 相同的匹配规则。
- **阅读与导出**：单条消息超过 2,000 字符时，`show` 仅打印开头并提示截断；`export` 可导出完整 Markdown 对话记录。`export --brief` 与界面中的 **复制给其他工具** 输出一致：提取首轮提问与近期对话（上限 16,000 字符，剔除工具原始输出并自动遮盖密钥）。
- **会话 ID 与后台常驻**：所有接受会话 ID 的命令均支持唯一前缀（如 `hibernut sessions` 列出的 `4b9e1c2a`）。自动归档需桌面端保持运行（含驻留菜单栏 / 托盘）或通过 `hibernut service install` 启动后台服务，并在你确认保存恢复密钥后才会生效。首次运行 `hibernut init` 会在列出会话的同时启用 30 天自动归档（若此前已显式配置过 `auto-archive` 则保持原设置）。

<details>
<summary><strong>自动化脚本与 JSON 输出</strong></summary>

`status`、`sessions`、`search`、`recall`、`archive`、`restore`、`backup`、`sync`、`devices`、`usage` 与 `semantic status` 均支持 `--json`：标准输出始终返回单一 JSON 对象（包括报错场景），进度与交互提示统一输出至 `stderr`：

```sh
hibernut sessions --can-archive --json | jq -r '.items[] | "\(.session_id)  \(.size)"'
hibernut archive --yes --json | jq '{archived: (.archived | length), failed: (.failed | length), freed}'
```

- 若存在失败会话或备份位置不可达，`archive`、`backup`、`sync` 会在输出完整 JSON 报告后以退出码 `1` 结束；`delete` 在任一指定会话未能删除时同样返回 `1`。
- 在首次确认保存恢复密钥前，`archive` 拒绝在无交互终端下执行（即使传入 `--yes`），请先在终端执行一次 `hibernut key export <文件路径>`。
- 非交互脚本可通过环境变量 `HIBERNUT_PASSPHRASE` 或 `--passphrase-stdin` 传入备份密码。

</details>

更多子命令（`versions`、`verify`、`prune`、`web`、`tui` 等）请运行 `hibernut --help` 查看。

## 核心机制与架构设计

### 1 · 原文级会话搜索

hibernut 直接对原始对话建索引，不依赖大模型二次摘要，确保报错码、命令行参数、文件路径与当时的取舍依据原样保留。

- **全文 + 语义混合搜索**：基于自定义分词的 SQLite `FTS5` 引擎原生支持简繁中文互搜、代码标识符切分及 `C++`、`C#`、`.env` 等带符号词元；开启语义搜索后叠加 `int8` 多语言向量搜索，每条结果清晰标注命中关键词或语义匹配得分。
- **精确溯源**：每条搜索结果均附带所属工具、项目路径、日期、会话 ID、消息序号及上下文相邻段落。
- **透明索引进度**：后台建索引期间，界面与命令输出始终如实展示已可搜索的会话比例。
- **纯本机推理**：多语言向量模型（`ibm-granite/granite-embedding-107m-multilingual`，223 MB，Apache-2.0）在本地 CPU 低优先级线程运行，支持随时暂停；搜索过程零网络请求。

### 2 · 接入 AI 工具（MCP 与 Agent Skill）

一行命令即可将 hibernut 本地 MCP 服务注册到 Claude Code 和 Codex：

```sh
hibernut mcp install claude codex
```

**Antigravity** 用户请将以下配置写入 `~/.gemini/config/mcp_config.json`（运行 `hibernut mcp install agy` 可直接输出填好本机绝对路径的配置，也可在 **设置 → AI 工具（MCP）→ 添加到 Antigravity** 中一键复制）：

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

| MCP 工具名称 | 权限与执行机制 |
| :-- | :-- |
| `recall_sessions`、`search_sessions`、`read_session`、`session_stats`、`check_request` | **只读直查** —— 立即返回脱敏后的搜索或统计结果 |
| `restore_session`、`archive_sessions` | **人工审批** —— 仅登记待办请求，必须由你在 hibernut 窗口或个人终端运行 `hibernut approve` 批准后才真正执行 |

`recall_sessions` 与 `read_session` 单次调用上限约为 8,000 Token；超过 4,000 字符的长消息会自动分段并提示 AI 按偏移量续读。

**人机权限隔离**：在设置中关闭 **AI 访问** 后，MCP 服务与命令行都会同时拒绝 AI 工具调用。即使开启了 AI 访问，只要检测到命令由 Claude Code、Codex 或 Antigravity 等 AI 环境发起（基于 `CLAUDECODE`、`CODEX_THREAD_ID`、`ANTIGRAVITY_CONVERSATION_ID`、`AI_AGENT` 环境变量识别），`archive`、`delete`、`prune`、`approve`、`key`、`settings` 与 `init` 等涉及清理、配置与密钥的操作都会直接拒绝执行，从源头杜绝 AI 误删或越权自批（该机制用于防范代理误操作，不针对同系统用户下的恶意程序绕过）。

**安装 Agent Skill**：为 Claude Code、Codex 与 Antigravity 装上配套 Skill 后，当你问及「上次类似报错怎么解决的」「为什么当时选了这个方案」「这个月烧了多少 Token」或「历史会话占了多少空间」时，AI 会自动调用 hibernut 搜索，同时把归档和清理留给你本人决策。先安装 hibernut，再全局安装 Skill（需 Node.js）：

```sh
npx skills add worldwonderer/hibernut -g
```

若只使用 **Claude Code** 且未安装 Node.js，可直接通过内置插件市场安装：

```sh
claude plugin install hibernut --marketplace worldwonderer/hibernut
```

*（两种方式二选一即可。Codex 用户请同时配置上方的 MCP 服务，避免默认沙箱拦截 `hibernut` 命令行调用。`npx skills` 为第三方安装器，默认匿名统计安装次数，可在命令前加 `DISABLE_TELEMETRY=1` 关闭。请注意：AI 工具从历史会话中读取的片段会进入当前对话上下文，并随之发送给该工具对应的模型服务商。）*

### 3 · Token 用量与本地分享卡

**用量** 页面与 `hibernut usage` 支持按模型、工具、日期或单次请求查看 **今天 / 近 7 天 / 近 30 天 / 全部时间** 的输入、输出、缓存读取、缓存命中率与请求次数。

- **透明的费用估算**：API 估算费用按内置的公开 API 标价表计算，供横向参考，不代表订阅账单实际扣费；没有已知公开标价的模型明确标记为 **未计价**，绝不混算为 `$0`。（Claude Code 部分内部后台请求不落本地日志，因此其官方后台总额可能略高几个百分点。）
- **本机绘制高清分享卡**：按当前筛选的时间、工具、项目或会话在本机生成 2400×1350 PNG 图片（支持深色与浅色主题）。仅当你主动按项目或单条会话筛选时卡片才会展示对应名称（且可手动隐藏），自定义模型名中的路径、主机名与邮箱会自动剥离。

### 4 · 归档、恢复与多设备同步

- **先校验后移除**：会话文件经内容定义切块（FastCDC）与去重后，使用 `zstd` 压缩并以 `age`（X25519）加密写入目标存储，随后读回全文核对 `BLAKE3` 哈希，确认无误后才删除原文件；任一环节异常均保留原文件不动并报告原因。
- **灵活存储策略**：配置备份位置后，已归档数据默认仅保存在备份位置以彻底释放本机空间（恢复或阅读全文时需连接该存储；也可将 **设置 → 归档保存在** 改为 **本机也保留一份**）。未配置备份位置时，加密压缩包保存在本机。
- **活跃会话保护**：最近 30 分钟内有修改的会话、仍处于打开状态的 Claude Code 会话（无论空闲多久）、刚恢复未满 30 分钟的会话，以及仍被较新未归档分叉（fork）引用的 Codex 基础会话均自动跳过，绝不打断正在进行的工作。
- **完整还原**：恢复操作会将对话正文、工具输出、子代理文件、Codex 分叉依赖链以及 Antigravity 的 `brain` 目录按原结构写回对应位置，并逐文件核对 `BLAKE3` 哈希。若项目目录已迁移，可通过 `--project-dir 目录` 或 `--map 旧路径=新路径` 重新映射。
- **多台电脑协同**：将多台电脑连接到同一个备份位置，即可跨设备搜索和恢复彼此的会话。第二台电脑必须在首次本地归档或备份**之前**先接入该备份位置——两套独立初始化的备份库无法事后合并。

### 5 · 备份密码与恢复密钥

所有备份包均使用本机生成的 `age` 私钥加密。在其他电脑上接入并解锁备份库共有两种凭证：

| 对比维度 | 备份密码（Passphrase） | 恢复密钥（Recovery Key） |
| :-- | :-- | :-- |
| **凭证形态** | 首次添加备份位置时由你设定（至少 8 个字符） | 本机生成的原始加密私钥（`AGE-SECRET-KEY-…`） |
| **作用机制** | 解密存放在备份位置中的加密密钥副本，使新电脑得以接入同一备份库 | 无需备份密码即可直接解锁全部加密备份 |
| **新电脑接入方式** | 在新电脑添加同一备份位置时按提示输入 | 在新电脑先运行 `hibernut key recover` 导入恢复密钥，再添加备份位置 |
| **日常管理命令** | `hibernut key passphrase` | `hibernut key show`、`hibernut key export <文件>` |

备份位置中永不存放明文密钥；在首次移除任何原始会话文件前，hibernut 都会要求你先保存恢复密钥。若同时遗失备份密码与恢复密钥，创建该备份的原电脑仍可正常解锁并重设备份密码；若原电脑也已丢失，任何人（包括开发者）都无法解密备份数据。

## 性能实测

基于 **Apple M4** 运行 `0.3.1` 正式构建，测试集为包含 **600 个会话**（含内嵌截图共 **1.1 GB**、**7,826 个中英文对话片段**）的合成基准测试库，耗时取中位数：

| 测试场景 | 全文搜索（`FTS5`） | 全文 + 语义混合搜索 |
| :-- | :-- | :-- |
| 桌面应用已打开时站内搜索 | 约 14 ms | 约 24 ms |
| 终端运行 `hibernut recall`（每次冷启动独立进程） | 约 23 ms | 约 250 ms |
| AI 工具拉起 `hibernut` 后的首次 MCP 查询 | 约 24 ms | 约 240 ms |

冷启动进程包含打开 SQLite 索引、增量扫描新变动会话以及（开启语义搜索时）加载本地向量模型的完整耗时。该 600 会话测试库首次全量建立全文索引仅耗时 **约 3 秒**，后续仅增量处理变动文件。Apple 芯片命令行程序体积为 **16 MB**；可选语义模型为独立按需下载（**223 MB**）。

## 支持的 AI 编程工具

| 工具名称 | 扫描会话目录 | 恢复后继续对话方式 |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex**（桌面版、IDE 插件、CLI） | `~/.codex/sessions`、`~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity**（桌面应用） | `~/.gemini/antigravity` | 直接在 Antigravity 中打开 |
| **Antigravity CLI**（`agy`） | `~/.gemini/antigravity-cli` | `agy --resume <id>` |

- hibernut 恢复会话后会输出带项目路径切换的完整续聊命令（Windows 下针对 PowerShell 生成语法）。若 Claude Code 或 Codex 使用了自定义存储路径，可通过 `hibernut settings claude-dir 目录` 或 `hibernut settings codex-dir 目录` 指定。
- 旧版 Antigravity 的二进制 `.pb` 会话文件同样支持加密归档与原样恢复，但无法解析文本供预览或搜索。
- 会话列表仅展示你发起的主会话：子代理线程随父会话一并归档，非交互式 `codex exec` 记录保留在原目录，二者的 Token 消耗均完整计入 **用量**。
- 会话目录内的符号链接按原样保留；指向外部单文件的符号链接会保存目标文件副本，指向外部文件夹的符号链接既不复制也不删除外部目录内容。

## 隐私与安全边界

- **扫描全程只读**：列出会话、搜索内容与统计 Token 用量绝不修改原始会话文件；仅在执行归档且新副本通过 `BLAKE3` 校验后才移除原文件。
- **隔离登录凭据**：绝不读取或备份 `~/.codex/auth.json`、`~/.claude.json` 及任何 OAuth 登录令牌。
- **静态加密范围**：所有已归档会话包与跨设备同步的搜索索引包（无论存放在本机还是远程备份位置）均采用 `age`（X25519）加密。
- **本机明文索引（`index.db`）**：为保证毫秒级离线搜索，本机搜索索引 `index.db` 与文件名缓存 `folders` 未加密，文件权限严格限制为当前系统账户可读（`0600`/`0700`）。如需防范整机或硬盘物理遗失风险，请开启系统级全盘加密（FileVault、BitLocker 或 LUKS）。
- **多层敏感信息遮盖**：常见密码、API Key、访问令牌、私钥、恢复密钥、URL 内嵌凭据及账号密码配对行在写入索引前统一替换为 `***`，并在界面展示与 MCP 返回前再次脱敏。由于规则匹配无法穷举自然语言句子中的口令（如 `"my password is correcthorsebattery"`），请知悉本地索引边界；加密归档包本身不做篡改，确保恢复后与原始文件逐字节一致。
- **最小化联网**：无任何遥测上报。程序仅在访问你配置的备份存储、每日检查一次 GitHub 版本更新（可关闭，更新包强制核对 SHA-256 校验和）以及启用语义搜索下载 Hugging Face（或镜像站）模型时发起网络连接。自动遵循 `HTTPS_PROXY` 环境变量或 macOS / Windows 系统 HTTPS 代理（局域网地址直连，暂不支持 SOCKS 代理）。

## 常见问题

<details>
<summary><strong>会话归档之后还能搜索和阅读吗？</strong></summary>

可以。脱敏后的对话文本保留在本机搜索索引中，「搜索」页、`hibernut recall` 以及接入了 MCP / Skill 的 AI 工具都会同时搜索活跃与已归档会话。只要存放归档包的备份位置处于连接状态，还可以在 hibernut 内直接展开阅读完整对话；只有需要回到原工具继续追问时才需执行 **恢复**。

</details>

<details>
<summary><strong>必须准备移动硬盘、NAS 或云存储吗？</strong></summary>

不需要。未添加外部备份位置时，归档会话经加密压缩后保存在本机磁盘，完全离线即可随时恢复。纯文本对话压缩率极高，内嵌大量截图的会话压缩空间有限。由于单机模式没有第二份物理副本，日后若需防硬盘故障，可随时在 **设置** 中补充备份位置。

</details>

<details>
<summary><strong>30 天自动归档周期可以修改或关闭吗？</strong></summary>

可以。在 **设置 → 归档** 中可切换为 **7 天 / 14 天 / 30 天 / 90 天** 或直接关闭自动归档，命令行对应 `hibernut settings auto-archive 14d` 或 `off`。闲置时长按会话文件最后一次修改时间计算，在 hibernut 中查阅历史对话不会重置计时。

</details>

<details>
<summary><strong>Claude Code 默认 30 天自动删会话，怎样防止丢数据？</strong></summary>

Claude Code 默认会在无提示情况下删除超过 30 天未修改的命令行会话（通过 Claude 桌面端发起的会话除外）。在此之前已被 hibernut 归档或备份的会话不受影响，依然可搜可恢复。为避免时间窗口重叠导致漏存，任选以下一种配置即可（前两项需保持 hibernut 桌面版驻留或执行过 `hibernut service install`）：

- 将自动归档周期设短于 30 天：`hibernut settings auto-archive 14d`
- 添加备份位置，使活跃会话在日常增量备份中提前留存副本
- 在 `~/.claude/settings.json` 中调大 `cleanupPeriodDays`

若当前配置存在被提前清理的风险窗口，hibernut 会在界面中主动提醒，但绝不擅自改动 Claude Code 的配置文件。由于恢复后的会话保留原始修改时间戳，恢复后请尽快继续对话（已归档副本仍会安全保留）。

</details>

<details>
<summary><strong>开启语义搜索会让安装包变大或导致电脑发烫吗？</strong></summary>

安装包内置不含模型文件，运行 `hibernut semantic enable` 时才按需下载一次（223 MB）。向量化索引按小批次在后台低优先级 CPU 线程运行，支持随时暂停；建索引期间全文搜索全程可用。

</details>

<details>
<summary><strong>更换新电脑或多台电脑共用时如何接入？</strong></summary>

在新电脑安装 hibernut 后，**在执行任何本地归档之前**先添加同一个备份位置并输入备份密码（若忘记密码，可先运行 `hibernut key recover` 输入恢复密钥）。首次同步完成后即可搜索所有设备上的历史会话，并按需恢复继续工作。

</details>

<details>
<summary><strong>如何配置 Google Drive？本机数据存放在哪里？</strong></summary>

前往 [Google Cloud 控制台](https://console.cloud.google.com/apis/credentials) 创建「桌面应用」类型的 OAuth 客户端并启用 Google Drive API，随后在终端运行 `hibernut dest add gdrive --client-id … --client-secret …`。hibernut 仅申请 `drive.file` 权限，只能访问由它自己创建的备份文件。

本机配置与索引目录：
- **macOS**：`~/Library/Application Support/hibernut`
- **Windows**：`%LOCALAPPDATA%\hibernut`
- **Linux**：`~/.config/hibernut` 与 `~/.local/share/hibernut`

可通过环境变量 `HIBERNUT_HOME` 与 `HIBERNUT_MODEL_DIR` 自定义存储路径。

</details>

## 从源码构建

```sh
cargo build --release                       # 命令行、本地网页界面、MCP 服务与终端 TUI
cargo build --release -p hibernut-desktop   # 原生桌面托盘应用（macOS / Windows）
cargo test
```

## 致谢

- 简繁中文等价检索字表来自 [OpenCC](https://github.com/BYVoid/OpenCC)（Apache-2.0）。
- 本地会话原文搜索的设计受 [huggingface/funes](https://github.com/huggingface/funes)（Apache-2.0）启发。
- 感谢 [LINUX DO](https://linux.do) 社区支持。

## 许可证

[MIT](LICENSE)
