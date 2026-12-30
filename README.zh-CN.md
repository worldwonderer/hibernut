<div align="center">

<a href="https://hibernut.com/zh.html"><img src="assets/logo.svg" width="88" alt="hibernut"></a>

# hibernut

### 你的 AI 编程会话本地管家。

**替你收好每次决策、算清每笔 Token，30 天没打开的旧会话自动收起腾空间。**<br>
**跨 Claude Code、Codex、Antigravity —— 100% 本地运行、`age` 加密，随时一键唤醒接着聊。**

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=111111)](https://github.com/worldwonderer/hibernut/releases/latest) [![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE) ![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white) ![Windows](https://img.shields.io/badge/Windows-0078D4?logo=windows&logoColor=white) ![Linux](https://img.shields.io/badge/Linux_(CLI)-FCC624?logo=linux&logoColor=black)

**[官网](https://hibernut.com/zh.html)** &nbsp;·&nbsp; **[在线交互演示](docs/demo/index.html)** &nbsp;·&nbsp; **[下载](#快速开始)** &nbsp;·&nbsp; **[常见问题](#常见问题)** &nbsp;·&nbsp; [English](README.md) · **简体中文**

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-zh-dark.png">
  <img src="assets/readme/overview-zh-light.png" width="860" alt="hibernut 管家概览：跨 Claude Code、Codex 与 Antigravity 的原文记忆、本月 Token 账本与分享卡，以及 30 天旧会话自动收起报告">
</picture>

</div>

<br>

## 为什么是「会话管家」，而不是文件清理器？

AI 编程会话会不知不觉吃掉硬盘。每天交替使用 **Claude Code**、**Codex** 和 **Antigravity**，所有对话、工具输出和 base64 截图都堆在本地目录里，几个月就是二三十 GB。可这些旧会话里藏着「这段代码当初为什么这么设计」「上次那个诡异报错是怎么修好的」，以及几亿 Token 到底花在了哪——直接 `rm -rf` 肯定不行，但也没人想天天伺候一个追问你「该休眠、移走还是删除」的文件管理器。

在 **hibernut** 里，每一段编程会话都是一颗值得攒下来的松果（**`nut`**）：松鼠把过冬口粮和记忆收进树洞，平时不占地方、也不劳你操心。旧会话被自动收起后，它的**原文决策记忆**和 **Token 账本**依然留在手边毫秒级可查；哪天想接着聊，点一下**唤醒**，完整对话、子代理记录和 `claude --resume` / `codex resume` 状态一起原样归位。

全部在本机运行，没有服务器，不用注册，也不调任何云端大模型 API。

## 三步管家流，零存储术语

1. **装上，设一次** —— 开箱即可纯本机运行，也可按需选一个备份位置（移动硬盘、NAS、WebDAV、S3 兼容存储或 Google Drive）。**超过 30 天未打开**的会话会自动收起，hibernut 只用大白话向你汇报结果：
   > *「已收起 402 个会话，腾出 18.2 GB，随时可唤醒。」*
2. **看** —— 打开应用直接看清两个核心数字：
   - **原文记忆**：跨 Claude Code、Codex、Antigravity 可检索的历史决策与排障原话（本机确定性切块，无大模型摘要失真，零 API 费用）。
   - **本月用量账本**：按单次请求严格去重的 Token、缓存命中率与离线 API 牌价折算，支持一键导出高清 **用量分享卡（PNG）**（绝不含目录路径或密钥）。
3. **找** —— **一个统一搜索框**，把 **`在手边`** 和 **`收起来了`** 的会话按相关度无缝混排。本地双语语义向量 + BM25 混合检索毫秒级命中原话，点一下 **`唤醒`**（或运行 `hibernut wake`）就能一步还原并给出 `claude --resume` / `codex resume` 继续对话命令。

## 快速开始

**1 · 安装。**

| | |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)（Apple 芯片和 Intel 通用） |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)（只装给当前用户，不用管理员权限） |
| **命令行**（macOS / Linux） | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut 还没经过 Apple 公证。如果 macOS 提示无法验证，打开「系统设置 → 隐私与安全性」点「仍要打开」，只需一次。Windows 安装包会顺便把 `hibernut` 命令加进 PATH。全部文件和校验和在 [Releases](https://github.com/worldwonderer/hibernut/releases) 页面。</sub>

**2 · 选一个备份文件夹（或一键跳过，直接只用本机）。** 首次打开只需一步选择（≤ 3 次点击）：挂上移动硬盘/NAS 即可彻底腾空本机旧会话并跨电脑同步，或者点「先只用本机（跳过）」开箱即用。30 天自动管家默认就绪；关键词/BM25 原文检索即刻可用，点一下启用即可按需下载本地双语向量模型。

**3 · 看账本、查过往决策、随时一步唤醒。** 在概览和账本页查看本月 Token 去向并生成分享卡；在「查找」里随时搜任意历史方案，不管会话是 `在手边` 还是 `收起来了`，点「唤醒」就能原地接着聊。

也可以直接用命令行：

```sh
# 1. 装上，设一次（可选备份位置 + 后台自动管家）
hibernut                                                # 管家总览：在手边 / 收起来了、已腾出空间、记忆与本月用量
hibernut dest add folder /Volumes/备份盘                 # 可选：加密备份并腾空至硬盘/NAS/webdav/s3/gdrive
hibernut memory enable                                  # 按需下载一次本地双语向量模型（约 223 MB，纯离线运行）
hibernut mcp install claude codex                       # 给 Claude Code 和 Codex 接入只读 recall_memory（也支持 agy）
hibernut service install                                # 开机后台自动执行 30 天收起策略与低优增量建索引

# 2. 看：记忆索引状态与去重 Token 账本
hibernut memory                                         # 查看可回忆会话数、原文切片数与紧凑索引体积
hibernut usage                                          # 最近 30 天去重 Token、缓存命中率与 API 牌价折算
hibernut usage --by request                             # 逐笔列出每次请求的模型、耗时、会话与牌价折算

# 3. 找 & 一步唤醒：跨「在手边 + 收起来了」统一找回原话
hibernut recall "为什么订单队列放弃 Redis 改用 SKIP LOCKED？"
hibernut recall "SQLITE_BUSY_SNAPSHOT 517" --agent agy  # 支持 --agent、--project、--since 30d 筛选
hibernut wake 2c81                                      # 一步唤醒（短 ID 即可）并直接输出 claude --resume / codex resume
```

想调整自动策略？随时可在「设置 → 自动管家」里切换天数或开关（命令行支持 `hibernut settings auto-archive off` 或编辑 `config.toml`）。更多命令（`search`、`show`、`sync`、`export`、`versions`、`verify`、`tui`、`update`）见 `hibernut --help`。

## 核心能力细节

### 1 · 跨工具原文找回每次决策（会话收起后照样秒查）

靠大模型做会话摘要既容易弄丢关键报错码、SQL 写法和取舍原因，每次还要额外烧 API 钱。hibernut 直接在本机 CPU 上对原始对话轮次做确定性切块与混合索引：

- **中英双语 + 代码标识符混合检索**：将 `int8` 量化的多语言语义向量与针对中文双字切分及代码/报错标识符优化的 SQLite `FTS5` BM25 结合，经 RRF 融合、精确短语重排与时间衰减加权。用中文问架构取舍、用英文搜思路、或直接贴报错码，都能跨 Claude Code、Codex、Antigravity 命中当时的原话。
- **精确出处与前后上下文**：每条命中都标明 `工具 · 项目 · 日期 · 会话 id · 第几轮` 以及状态标签（`在手边` / `收起来了`），自动附带前后相邻切片（`±1`），一眼看清当时的提问背景和最终验证结果。
- **不到原会话 `0.8%` 的超小索引**：建索引前自动剥离内联 base64 截图，脱敏文本、分词与 `int8` 向量全在紧凑的本地 SQLite 库中（实测 ~12 GB / 2.8 万个切片的会话库，完整记忆索引仅 ~85 MB，其中 `int8` 向量表仅 ~13 MB，加密同步包仅 ~20 MB；Apple 芯片上混合检索约 **20–55 ms**，纯 BM25 仅 **~0.5 ms**）。哪怕把几十 GB 旧会话全部收起到 NAS，本机断网照样秒查所有历史决策。
- **安装包依旧约 14 MB，后台建索引不吵风扇**：纯 Rust 实现，无外部 C++ 动态库；按需执行 `hibernut memory enable` 只下载一次 `ibm-granite/granite-embedding-107m-multilingual`（约 223 MB，Apache‑2.0），回填跑在系统能效核后台低优线程，分批推进、随时可暂停。

### 2 · 让 AI 跨工具共享你的历史记忆（MCP）

```sh
hibernut mcp install claude codex
```

一键把 hibernut 的本地 MCP 服务注册到 `claude`、`codex`（或 `agy`）。AI 助手直接获得 `recall_memory`、`search_sessions`、`read_session` 和 `session_stats` 等只读工具（返回内容经双重密钥脱敏）——正在干活的 Codex 能自己查出上个月 Claude Code 为什么改了某张表约束，Antigravity 也能直接调出 Codex 修通交叉编译报错的原话。任何会改动文件的操作都必须由你在 hibernut 里点同意才会执行。

### 3 · 去重 Token 账本与高清「用量分享卡」

「账本」页（以及 `hibernut usage`）按模型、工具、日期或单次请求（`hibernut usage --by request`）汇总输入、输出、缓存读取、缓存命中率与请求数，并按内置离线 API 牌价折算费用。所有请求严格去重（子代理与 `codex exec` 均准确计入），旧会话收起后历史账本依然完整保留。

在「概览」或「账本」页点击 **`生成分享卡`**，即可在本地 `<canvas>` 一键生成 `2×` Retina 高清 PNG 卡片（支持深色黑曜 / 浅色纸感主题切换与 7 天 / 30 天 / 全部时间范围，一键复制图片或下载 PNG），直观展示总 Token、牌价折算、缓存命中率、三工具占比、主力模型与已腾出空间——**卡片上绝不绘制任何项目文件夹路径、机器名、邮箱或会话标题**。

### 4 · 30 天自动收起、一步唤醒与多电脑记忆同步

- **省心的默认 30 天自动管家**：
  - **已配置备份位置时**：超过 30 天未打开的会话按内容切块、跨会话去重、`zstd` 压缩并用 `age`（X25519）加密写入备份位置，读回逐块核对哈希无误后自动腾空本地原文件——**100% 释放几十 GB 原始占盘**，同时本地记忆检索与账本毫发无损。
  - **未配备份盘（纯本机模式）时**：开箱自动采用本地无损压缩收起旧会话，绝不报错打扰，断网也能随时唤醒。
  - **防误删隔离设计**：30 分钟内刚用过的会话自动跳过；危险的「永久删除」从所有主列表和卡片中彻底移除，仅在会话详情二级 `⋯` 菜单内提供，并受**强制二次确认**保护。
- **一步唤醒（`hibernut wake <id>` / 界面「唤醒」）**：把对话记录、工具输出、子代理线程和 Antigravity `brain` 目录精准还原到工具期待的位置（若项目目录搬迁支持 `--map 旧路径=新路径` 映射），直接给出可复制的 `claude --resume <id>` 或 `codex resume <id>` 命令；对已在手边的会话执行同样幂等成功。
- **多台电脑自动同步记忆**：另一台电脑挂上同一个备份位置，自动识别 `age` 密钥并同步加密记忆包（`hibernut sync`），不用先把几十 GB 原始截图拉下来，新电脑立刻就能 `hibernut recall` 检索所有电脑上的历史经验。

## 支持的工具

| 工具 | 会话位置 | 唤醒后继续对话 |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex**（桌面版、IDE、命令行） | `~/.codex/sessions`、`~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity**（桌面版和 `agy`） | `~/.gemini/antigravity`、`~/.gemini/antigravity-cli` | 在 Antigravity 里打开 |

只管理各工具列出的正式对话：磁盘上的 `codex exec` 记录和辅助线程保持不动（但它们的 Token 消耗会准确计入「账本」）。

## 隐私和安全

- **对活跃工具目录严格只读**：扫描、统计 Token 和建立记忆索引时只读取文件；自动或手动收起必须等压缩包或备份副本读回并逐块校验哈希通过后，才会清理原文件。
- **绝不触碰登录凭据**：不读取、不索引、不复制任何账号凭据（`~/.codex/auth.json`、OAuth token、`~/.claude.json` 里的账号信息），登录态永远不出本机。
- **按需下载、100% 本地推理的向量模型**：启用语义向量检索（`hibernut memory enable`）时，仅从 Hugging Face 按需下载一次开源多语言模型 `ibm-granite/granite-embedding-107m-multilingual` 权重（约 223 MB，Apache‑2.0；支持 `HF_ENDPOINT` 镜像、`HIBERNUT_MODEL_DIR` 自定义目录及 `HIBERNUT_MEMORY_MODEL`），由纯 Rust（`candle`）在本地 CPU 离线运行。**没有任何一句会话文本、向量或查询词会发往外网。**
- **双重密钥脱敏（落盘前 + 输出前）**：内联 base64 大块二进制先被剥离，各类 API 密钥、Token、私钥与口令（`sk-ant-…`、`sk-…`、`ghp_…`、`github_pat_…`、`AKIA…`、`AGE-SECRET-KEY-…`、`Bearer …`、JWT、PEM 私钥、带账密的 URL 及 `api_key`/`password`/`secret` 赋值）在**写入 SQLite 记忆表、分词与计算向量前**先遮盖为 `***`，在 **`hibernut recall`、界面或 MCP `recall_memory` 输出前**还会执行第二次脱敏校验。
- **离机数据全程 `age`（X25519）加密**：原始会话包与跨设备同步记忆包在离开本机前均用 `age`（X25519）完成本地加密。请选用你自己掌控的备份位置（移动硬盘、NAS 或私有存储桶）。
- **无服务器 & 零路径泄露分享卡**：没有任何 hibernut 服务器；「用量分享卡」在本地 `<canvas>` 绘制，绝不包含项目路径、主机名、邮箱或会话标题。可选的每日一次 GitHub 版本检查不携带任何个人信息，更新安装前严格校验 SHA‑256。

## 常见问题

<details>
<summary><strong>会话被自动「收起」腾空磁盘后，还能搜到里面的技术决策吗？</strong></summary>

能。收起会话时，经过双重脱敏的文本切片和量化向量仍保留在本机紧凑的记忆索引里（并加密同步到备份位置）。统一的「查找」页、`hibernut recall` 和 MCP `recall_memory` 会把 **`在手边`** 与 **`收起来了`** 的会话放在一起毫秒级混排检索；只有当你想在原工具里接着往下聊时，才需要点「唤醒」。

</details>

<details>
<summary><strong>如果不挂移动硬盘或 NAS，能直接用吗？</strong></summary>

完全可以。跳过备份位置即可开箱纯本机使用：超过 30 天没打开的旧会话会在本机自动无损压缩收起，断网也能一键唤醒。等你哪天想把含大量截图的二三十 GB 空间 100% 腾空、或者在多台电脑间同步记忆时，随时到「设置」添加文件夹、NAS、WebDAV、S3 或 Google Drive，管家就会自动切换为加密腾空模式。

</details>

<details>
<summary><strong>能修改 30 天自动收起的时间，或者关掉自动收起吗？</strong></summary>

可以。在「设置 → 自动管家」里可以自由选择 `7 / 14 / 30 / 90 天` 未打开自动收起、指定收起存储策略（自动推荐 / 仅本机压缩 / 存至备份盘释放本机空间），也可以随时一键关闭自动收起（或运行 `hibernut settings auto-archive off`）。

</details>

<details>
<summary><strong>语义记忆会让安装包变大，或者把电脑风扇跑满吗？</strong></summary>

不会。安装包依然只有约 14 MB，不下载模型也能直接用亚毫秒级 BM25 检索。按需运行 `hibernut memory enable` 后，约 223 MB 的多语言模型只缓存一次；历史回填在系统能效核后台低优线程里小批量慢慢推进（随时可暂停），不卡界面也不抢编译资源。

</details>

<details>
<summary><strong>换了新电脑，怎么找回会话和历史记忆？</strong></summary>

装好 hibernut，挂上同一个备份位置。它会自动读取存在那里的 `age` 密钥并同步加密记忆包，让你立刻就能用 `hibernut recall` 检索所有历史经验；全部已收起会话也会一并列出，想接着聊哪个随时点「唤醒」。

</details>

<details>
<summary><strong>怎么配置 Google Drive？hibernut 的本地数据和模型存在哪？</strong></summary>

Google Drive 需在 [Google Cloud 控制台](https://console.cloud.google.com/apis/credentials) 创建「桌面应用」OAuth 客户端并开启 Drive API，然后运行 `hibernut dest add gdrive --client-id … --client-secret …`（仅申请 `drive.file` 权限）。本地索引与向量模型默认存放在 `~/Library/Application Support/hibernut`（macOS）、`%LOCALAPPDATA%\hibernut`（Windows）或 `~/.config/hibernut` 与 `~/.local/share/hibernut`（Linux），可通过 `HIBERNUT_HOME` 与 `HIBERNUT_MODEL_DIR` 自定义。

</details>

## 构建

```sh
cargo build --release                       # 命令行、网页界面、MCP、终端界面
cargo build --release -p hibernut-desktop   # 桌面版（macOS / Windows）
cargo test
```

## 致谢

- 本地原文记忆检索受 [huggingface/funes](https://github.com/huggingface/funes)（Apache-2.0）启发。
- [LINUX DO](https://linux.do)

## 许可证

[MIT](LICENSE)
