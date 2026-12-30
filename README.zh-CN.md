<div align="center">

<a href="https://hibernut.com/zh.html"><img src="assets/logo.svg" width="76" alt="hibernut"></a>

# hibernut

**面向 Claude Code、Codex 与 Antigravity 的本地会话归档、会话记忆与 Token 用量统计工具。**

30 天未打开的旧会话自动加密归档释放几十 GB 空间，历史对话中的技术决策与排障方案毫秒级离线检索，需要时一键恢复继续对话。

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=18181B)](https://github.com/worldwonderer/hibernut/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-18181B)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-52525B)

**[官网](https://hibernut.com/zh.html)** &nbsp;·&nbsp; **[在线交互演示](docs/demo/index.html)** &nbsp;·&nbsp; **[快速开始](#快速开始)** &nbsp;·&nbsp; **[常见问题](#常见问题)** &nbsp;·&nbsp; [English](README.md) · **简体中文**

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-zh-dark.png">
  <img src="assets/readme/overview-zh-light.png" width="880" alt="hibernut 概览：旧会话自动归档报告、跨工具会话记忆、本月去重 Token 用量以及 Claude Code、Codex 与 Antigravity 会话分布">
</picture>

</div>

<br>

## 为什么需要 hibernut？

日常交替使用 **Claude Code**、**Codex** 和 **Antigravity** 写代码，所有完整对话、工具输出与内联 base64 截图都会一直堆在本地目录里，几个月下来轻松占掉二三十 GB。但这些历史会话里偏偏藏着下周还会遇到的实战答案——上次打包后页面白屏是怎么修好的、本地联调登录配了哪几个环境变量、跨域带不上 Cookie 改了哪行配置，以及几亿 Token 到底消耗在了哪里。

**hibernut** 把会话管理收敛为清晰的 **`活跃` / `已归档`** 双状态：

- **30 天自动归档**：超过 30 天未打开的旧会话自动压缩并用 `age` 加密归档，彻底省去手动挑选存储方式的琐碎操作。
- **跨工具会话记忆**：旧会话归档腾空磁盘后，经过双重密钥脱敏的原始对话片段依然保留在紧凑的本地索引中，断网也能毫秒级检索。
- **请求级去重 Token 用量**：按模型、工具、日期与单次请求精确汇总输入、输出、缓存命中率与离线 API 牌价折算，支持一键导出 `2×` Retina **用量分享卡（PNG）**。
- **一键恢复继续对话**：点一下 **恢复并继续**（或运行 `hibernut restore`），完整上下文、工具记录与子代理目录原样归位，直接衔接 `claude --resume` 与 `codex resume`。

全程 100% 在本机运行：无服务器、免注册登录、零云端大模型 API 调用。

## 核心工作流

1. **安装并配置一次** —— 开箱即可纯本机存储运行，也可按需挂载移动硬盘、NAS、WebDAV、S3 兼容存储或 Google Drive。**超过 30 天未打开**的会话自动完成归档：
   > *「已自动归档 402 个旧会话，释放 18.2 GB 空间，随时可一键恢复。」*
2. **看会话记忆与本月用量** —— 打开「概览」直接掌握两项核心数据：
   - **会话记忆**：跨 Claude Code、Codex、Antigravity 搜索历史对话中的技术决策、报错修复与配置记录（无大模型摘要失真，零 API 费用）。
   - **本月用量**：按单次请求严格去重的 Token 用量、缓存命中率与离线牌价折算，支持本地 `<canvas>` 生成深色黑曜 / 浅色纸感 **用量分享卡**（不含任何目录路径、机器名或会话标题）。
3. **统一查找与一键恢复** —— 一个统一搜索框（支持 `⌘K` / `/` 快捷键），将 **`活跃`** 与 **`已归档`** 会话按相关度无缝混排。直接搜上次修好的报错、配通的环境变量或忘掉的命令，点击 **`恢复并继续`** 即可原地接着聊。

## 快速开始

**1 · 安装**

| 平台 | 下载 / 安装命令 |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)（Apple 芯片与 Intel 通用） |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)（当前用户安装，无需管理员权限） |
| **命令行**（macOS / Linux） | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut 尚未进行 Apple 公证。若 macOS 提示无法验证，打开「系统设置 → 隐私与安全性」点击一次「仍要打开」即可。Windows 安装包会自动将 `hibernut` 加入 PATH。完整安装包与 SHA‑256 校验和见 [Releases](https://github.com/worldwonderer/hibernut/releases)。</sub>

**2 · 可选归档备份目录（或一键跳过使用本地存储）** —— 首次启动只需一步：选择移动硬盘/NAS 文件夹即可在归档时 100% 释放本地原会话空间并支持多机同步；或点击「跳过（使用本地存储）」开箱即用。全文检索默认即刻就绪，点击「启用语义理解」可按需后台下载一次本地多语言向量模型。

**3 · 命令行工作流**

```sh
# 1. 配置可选加密归档位置与后台服务
hibernut                                                # 总览：活跃 / 已归档会话、已释放空间与近 30 天用量
hibernut dest add folder /Volumes/Backup                # 可选：加密归档并释放本地空间至硬盘/NAS/webdav/s3/gdrive
hibernut memory enable                                  # 按需下载一次本地双语语义模型（223.1 MB，纯离线推理）
hibernut mcp install claude codex                       # 为 Claude Code 与 Codex 注册只读 recall_memory MCP（也支持 agy）
hibernut service install                                # 后台自动执行 30 天归档与低优增量建索引
hibernut archive --yes                                  # 立即批量归档旧会话（脚本/CI 非交互环境传 --yes / -y；预览传 --dry-run）

# 2. 查看记忆索引状态与去重 Token 用量
hibernut memory                                         # 查看可检索会话数、对话片段数与紧凑索引体积
hibernut usage                                          # 近 30 天去重 Token 用量、缓存命中率与 API 牌价折算
hibernut usage --by request                             # 逐笔查看单次请求的模型、耗时、会话与牌价折算

# 3. 跨「活跃 + 已归档」统一搜索历史对话 & 一键恢复
hibernut recall "打包后页面白屏怎么修的"
hibernut recall "CORS 跨域带不上 Cookie" --agent agy     # 支持 --agent、--project、--since 30d 筛选
hibernut restore 4b9e                                   # 一键恢复（兼容 hibernut wake）并输出继续对话命令
```

需要调整自动归档周期？随时可在「设置 → 自动归档」中切换 `7 / 14 / 30 / 90 天` 未打开策略或关闭自动归档（命令行支持 `hibernut settings auto-archive off` 及编辑 `config.toml`）。更多子命令（`search`、`show`、`sync`、`export`、`versions`、`verify`、`tui`、`update`）详见 `hibernut --help`。

## 技术细节

### 1 · 跨工具会话记忆（归档后依然毫秒级检索）

依赖大模型生成会话摘要既容易丢失关键报错码、配置项与取舍细节，又会额外消耗 API 额度。hibernut 直接在本机 CPU 上对原始对话轮次做确定性切块与混合检索：

- **语义 + 全文混合检索**：将 `int8` 量化的多语言语义向量与针对中文分词及代码标识符优化的 SQLite `FTS5` 检索相结合，经 RRF 融合、精确短语重排与时间权重排序。无论搜中文排障思路、英文配置项还是报错码，都能跨三款工具直达当时的对话片段。
- **精确出处与 `±1` 前后上下文**：每条命中均附带 `工具 · 项目 · 日期 · 会话 ID · 轮次范围` 与相邻前后轮次，一眼看清当时的报错现象与最终验证过的修复代码——无论该会话处于 **`活跃`** 还是 **`已归档`** 状态。
- **不到原会话 `0.8%` 的紧凑索引**：入库前自动剥离内联 base64 截图，脱敏文本、倒排索引与 `int8` 向量均保存在紧凑的本地 SQLite 库中（实测 `11.74 GB` / `27,827` 段对话的会话库，完整 SQLite 记忆索引约 `86 MB`，其中 `int8` 向量表仅 `12.7 MB`；Apple 芯片上混合检索 `p50` 仅 **`18–56 ms`**，全文检索 `p50` 仅 **`0.5 ms`**）。
- **5.2 MB macOS 安装包（约 14 MB 命令行二进制），后台静默运行**：纯 Rust 构建，不捆绑模型权重或外部 C++ 动态库；全文检索开箱即用，执行 `hibernut memory enable` 仅按需下载一次 `ibm-granite/granite-embedding-107m-multilingual`（`223.1 MB`，Apache‑2.0），向量回填运行在 `PRIO_DARWIN_BG` 系统能效核后台低优线程，不阻塞检索、随时可暂停。

### 2 · 让 AI 跨工具共享你的历史记忆（MCP）

```sh
hibernut mcp install claude codex
```

将 hibernut 的本地 MCP 服务一键注册到 `claude`、`codex` 或 `agy`。AI 助手直接获得经过双重密钥脱敏的只读工具（`recall_memory`、`search_sessions`、`read_session`、`session_stats`）——正在工作的 Codex 可以自己查出上个月 Claude Code 联调登录配了哪几个环境变量，Antigravity 也能直接调出已归档会话里的 Dockerfile 瘦身改法。任何涉及修改文件的操作都必须经过你在 hibernut 内显式确认。

### 3 · 请求级去重 Token 用量与高清「用量分享卡」

「用量」页（及 `hibernut usage`）按模型、工具、日期或单次请求（`hibernut usage --by request`）汇总输入、输出、缓存读取、缓存命中率与请求数，并按内置离线牌价表折算 API 等价成本。所有请求严格按请求级去重（子代理与 `codex exec` 均准确计入），旧会话归档后历史用量数据完整保留。

在「概览」或「用量」页点击 **`生成分享卡`**，即可在本地 `<canvas>` 一键渲染 `1200×675`（`2×` Retina）高清 PNG 卡片（支持深色黑曜 / 浅色纸感主题切换与近 7 天 / 近 30 天 / 全部范围，一键复制图片或下载 PNG）——**卡片上绝不绘制任何目录路径、机器名、邮箱或会话标题**。

### 4 · 30 天自动归档、一键恢复与多设备同步

- **省心的默认 30 天自动归档**：
  - **已配置归档备份目录时**：超过 30 天未打开的会话按内容寻址切块、跨会话去重、`zstd` 压缩并用 `age`（X25519）加密写入备份目录，读回逐块核对哈希无误后自动释放本地原文件——**100% 腾出几十 GB 原始占盘**，同时本地检索与历史用量毫发无损。
  - **纯本地存储模式（未挂备份盘）时**：自动在本地无损压缩归档旧会话，断网也能一键恢复。
  - **防误删隔离设计**：最近 30 分钟内活跃的会话自动跳过；不可逆的「永久删除」从所有主界面卡片与列表中彻底移除，仅在会话详情抽屉二级 `⋯` 菜单中提供，并受**强制两步确认**保护。
- **一键恢复（`hibernut restore <id>` / 界面「恢复并继续」）**：将完整对话、工具输出、子代理记录与 Antigravity `brain` 目录精准还原至原工具目录（项目迁移时支持 `--map 旧路径=新路径`），并直接给出可复制的 `claude --resume <id>` 或 `codex resume <id>` 命令。
- **多台电脑同步记忆与归档**：另一台开发机指向同一个归档备份目录，即可自动识别 `age` 密钥并同步加密记忆包（`hibernut sync`），无需先拉取几十 GB 原始截图即可跨设备检索全部历史经验。

## 实测性能与索引体积

基于 **Apple M4 Pro** 对真实多工具会话语料库（`11.74 GB` 原始文件 · `280` 个会话 · `51,136` 轮对话 · `27,827` 个切块，涵盖 Claude Code、Codex 与 Antigravity）及本地 `ibm-granite/granite-embedding-107m-multilingual`（`384d` `int8` 量化 · 纯 Rust `candle` CPU 推理）的实测数据：

| 指标 | Apple M4 Pro 实测结果（`11.74 GB` / `27,827` 段对话） |
| :-- | :-- |
| **安装包与模型体积** | macOS `.dmg` 仅 **`5.2 MB`**（CLI 二进制约 `14 MB`）；`223.1 MB` 多语言向量模型仅按需下载一次 |
| **首次全文检索建库（`FTS5`）** | **`3.2 s`** 冷启动完成全部 `280` 个会话全文索引（立即可查） |
| **后台语义向量回填速度** | **`~9–10 chunks/s`**（运行于 `PRIO_DARWIN_BG` 能效核后台线程，期间不阻塞检索且风扇安静） |
| **向量与总索引空间占比** | `int8` 向量表 **`12.7 MB`**（占原会话 **`0.11%`**） · 完整 SQLite 索引 **`~86 MB`**（**`< 0.8%`**） |
| **检索延迟（`p50`）** | `语义 + 全文` 混合检索 **`18–56 ms`** · 仅全文检索 **`0.5 ms`** |
| **跨语种与代码命中率（`Hit@3`）** | **`10 / 10`**（覆盖中英双语语义提问与精确报错码 / 代码标识符检索） |

## 支持的工具

| 工具 | 会话目录 | 恢复后继续对话 |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex**（桌面版、IDE、命令行） | `~/.codex/sessions`、`~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity**（桌面版与 `agy`） | `~/.gemini/antigravity`、`~/.gemini/antigravity-cli` | 在 Antigravity 中打开 |

仅将面向用户的正式对话列为会话：后台 `codex exec` 与辅助线程文件保持原位不动，同时其 Token 消耗会准确计入「用量」。

## 隐私与安全

- **对活跃工具目录严格只读**：扫描、统计用量与建立检索索引时从不改动原文件；归档操作必须等压缩或加密副本读回并逐块校验 SHA‑256 通过后才会清理本地原文件。
- **绝不触碰登录凭据**：不读取、不索引、不复制任何账号登录态文件（`~/.codex/auth.json`、OAuth Token、`~/.claude.json` 账号信息）。
- **100% 本地向量推理**：执行 `hibernut memory enable` 仅按需下载一次开源模型 `ibm-granite/granite-embedding-107m-multilingual`（约 223 MB，Apache‑2.0；支持 `HF_ENDPOINT`、`HIBERNUT_MODEL_DIR` 与 `HIBERNUT_MEMORY_MODEL`），由纯 Rust（`candle`）在本地 CPU 离线推理。**没有任何会话文本、向量或查询词会发往外网。**
- **双重密钥脱敏（入库前 + 输出前）**：内联 base64 二进制块先被剥离，各类 API Key、Token、私钥与口令（`sk-ant-…`、`sk-…`、`ghp_…`、`github_pat_…`、`AKIA…`、`AGE-SECRET-KEY-…`、`Bearer …`、JWT、PEM 私钥、带凭据的 URL 及 `api_key`/`password`/`secret` 赋值）在**写入 SQLite 与同步包前**先遮盖为 `***`，在 **`hibernut recall`、界面与 MCP `recall_memory` 返回前**再次执行脱敏校验。
- **离机数据全程 `age`（X25519）加密**：归档会话包与跨设备记忆同步包在离开本机前均经 `age`（X25519）本地加密。
- **零服务器 & 隐私安全的分享卡**：「用量分享卡」在本地 `<canvas>` 绘制，绝不包含目录路径、主机名、邮箱或会话标题。可选的每日一次 GitHub 更新检查不携带任何个人信息，并严格校验安装包 SHA‑256。

## 常见问题

<details>
<summary><strong>会话被自动「归档」释放磁盘后，还能搜到里面的排障代码和决策吗？</strong></summary>

能。归档会话时，经过双重脱敏的原始对话片段与量化向量仍保留在本机紧凑索引中（并加密同步至备份目录）。「查找」页、`hibernut recall` 与 MCP `recall_memory` 会将 **`活跃`** 与 **`已归档`** 会话放在一起毫秒级检索；只有当你想在原工具里接着往下聊时，才需要点「恢复并继续」。

</details>

<details>
<summary><strong>不挂移动硬盘或 NAS，可以直接用吗？</strong></summary>

完全可以。首次启动跳过备份目录即运行在本地存储模式：超过 30 天未打开的旧会话会在本机自动无损压缩归档，断网也能一键恢复。之后随时可在「设置」中添加本地硬盘、NAS、WebDAV、S3 或 Google Drive，即可自动切换为加密归档并 100% 释放本地原会话占盘。

</details>

<details>
<summary><strong>可以调整 30 天自动归档周期，或者关闭自动归档吗？</strong></summary>

可以。在「设置 → 自动归档」中可选择 `7 / 14 / 30 / 90 天` 未打开自动归档、切换归档存储方式（自动推荐 / 仅本地压缩 / 归档至备份盘释放本地空间），也可随时关闭自动归档（或执行 `hibernut settings auto-archive off`）。

</details>

<details>
<summary><strong>开启语义理解会让安装包变大，或者占满 CPU 风扇吗？</strong></summary>

不会。安装包保持约 14 MB，不下载模型即可直接使用亚毫秒级全文检索。按需运行 `hibernut memory enable` 后，约 223 MB 的多语言模型只缓存一次；历史向量回填运行在系统能效核后台低优线程中分批推进（随时可暂停），不卡界面也不抢编译资源。

</details>

<details>
<summary><strong>换了新电脑，怎么恢复历史记忆与归档会话？</strong></summary>

安装 hibernut 后指向同一个归档备份目录，它会自动读取存放在那里的 `age` 密钥并同步加密记忆包，让你立刻就能用 `hibernut recall` 检索所有历史会话；全部已归档会话也会一并列出，随时按需一键恢复。

</details>

<details>
<summary><strong>如何配置 Google Drive？本地索引与模型存放在哪里？</strong></summary>

Google Drive 需在 [Google Cloud 控制台](https://console.cloud.google.com/apis/credentials) 创建「桌面应用」OAuth 客户端并启用 Drive API，随后运行 `hibernut dest add gdrive --client-id … --client-secret …`（仅申请 `drive.file` 权限）。本地索引与向量模型默认位于 `~/Library/Application Support/hibernut`（macOS）、`%LOCALAPPDATA%\hibernut`（Windows）或 `~/.config/hibernut` 与 `~/.local/share/hibernut`（Linux），可通过 `HIBERNUT_HOME` 与 `HIBERNUT_MODEL_DIR` 自定义。

</details>

## 构建

```sh
cargo build --release                       # 命令行、网页界面、MCP、终端界面
cargo build --release -p hibernut-desktop   # 桌面版（macOS / Windows）
cargo test
```

## 致谢

- 本地会话记忆检索受 [huggingface/funes](https://github.com/huggingface/funes)（Apache‑2.0）启发。
- [LINUX DO](https://linux.do)

## 许可证

[MIT](LICENSE)
