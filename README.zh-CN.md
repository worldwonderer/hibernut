<div align="center">

<a href="https://hibernut.com/zh.html"><img src="assets/logo.svg" width="88" alt="hibernut"></a>

# hibernut

### 原文找回每次决策，算清每笔 Token，让旧的 AI 编程会话安心冬眠。

**跨 Claude Code、Codex、Antigravity 的本地原文记忆、去重 Token 账本与 `age` 加密备份——**<br>
**把几十 GB 旧会话从硬盘清走，记忆照样秒查，想接着聊点一下就放回。**

[![Release](https://img.shields.io/github/v/release/worldwonderer/hibernut?label=release&color=111111)](https://github.com/worldwonderer/hibernut/releases/latest) [![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE) ![macOS](https://img.shields.io/badge/macOS-000000?logo=apple&logoColor=white) ![Windows](https://img.shields.io/badge/Windows-0078D4?logo=windows&logoColor=white) ![Linux](https://img.shields.io/badge/Linux_(CLI)-FCC624?logo=linux&logoColor=black)

**[官网](https://hibernut.com/zh.html)** &nbsp;·&nbsp; **[在线交互演示](docs/demo/index.html)** &nbsp;·&nbsp; **[下载](#快速开始)** &nbsp;·&nbsp; **[常见问题](#常见问题)** &nbsp;·&nbsp; [English](README.md) · **简体中文**

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/readme/overview-zh-dark.png">
  <img src="assets/readme/overview-zh-light.png" width="860" alt="hibernut 概览：本机 721 个会话来自 Claude Code、Codex 和 Antigravity，占 25.7 GB，已备份到 NAS；其中 402 个超过 7 天没打开，可以收起、移走或删除">
</picture>

</div>

<br>

## 适合你吗？

AI 编程会话会悄悄堆起来。每一段对话、每一次工具输出、每一张截图都留在硬盘上，每天交替使用 Claude Code、Codex 和 Antigravity，几个月就是几十 GB。可这些旧会话里藏着「这段代码当初为什么这么设计」「上次那个诡异报错是怎么修好的」，以及几亿 Token 到底花在了哪——直接删目录肯定不行。

hibernut 在一个纯本地应用与命令行里同时解决这三件事：

1. **跨工具原文记忆找回（`hibernut recall` + MCP `recall_memory`）** —— 跨 Claude Code、Codex、Antigravity 的中英双语 + 代码标识符混合检索（语义向量 + BM25）。确定性切块，没有大模型摘要丢细节，零 API 费用，双重密钥脱敏，精确给出 `工具 · 项目 · 日期 · 会话 · 轮次` 与前后上下文——**就算原会话已经收起或彻底移出本机，照样毫秒级回忆**。
2. **去重 Token 与费用账本（`hibernut usage` +「用量」页）** —— 按模型、工具、日期乃至单次请求去重统计输入输出、缓存命中率与离线牌价估算（含子代理与 `codex exec`），会话移走后账本依然保留。
3. **冬眠、移走与 `age` 加密备份** —— 备份到移动硬盘、NAS、WebDAV、S3 兼容存储或 Google Drive（跨会话去重、`zstd` 压缩、`age` X25519 加密），安全腾出几十 GB 空间；想接着聊时一键放回，`claude --resume`、`codex resume` 照常可用；加密记忆包还会随备份同步，换新电脑也能立刻查到全部历史记忆。

全部在本机运行，没有服务器，不用注册，也不调任何云端大模型 API。

## 快速开始

**1 · 安装。**

| | |
| :-- | :-- |
| **macOS 11+** | [hibernut-macos.dmg](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-macos.dmg)（Apple 芯片和 Intel 通用） |
| **Windows 10/11** | [hibernut-windows-setup.exe](https://github.com/worldwonderer/hibernut/releases/latest/download/hibernut-windows-setup.exe)（只装给当前用户，不用管理员权限） |
| **命令行**（macOS / Linux） | `curl -fsSL https://hibernut.com/install.sh \| sh` |

<sub>hibernut 还没经过 Apple 公证。如果 macOS 提示无法验证，打开「系统设置 → 隐私与安全性」点「仍要打开」，只需一次。Windows 安装包会顺便把 `hibernut` 命令加进 PATH。全部文件和校验和在 [Releases](https://github.com/worldwonderer/hibernut/releases) 页面。</sub>

**2 · 添加备份位置并开启本地语义记忆。** 打开 hibernut，在「设置 → 添加备份位置」选移动硬盘或 NAS 上的文件夹（也支持 WebDAV、S3），再进「记忆」页一键启用本地向量模型（未下载模型前，关键词/BM25 原文检索开箱即用）。

**3 · 查过去决策、看 Token 账本、腾出磁盘空间。** 随时跨工具提问回忆历史方案，概览页里一键把超过一周没打开的旧会话收起或移走。

也可以直接用命令行：

```sh
# 1. 跨工具原文记忆 & 给 AI 接入 MCP 记忆工具
hibernut memory enable                                  # 按需下载一次本地双语向量模型（纯离线运行）
hibernut recall "为什么订单队列放弃 Redis 改用 SKIP LOCKED？"
hibernut recall "SQLITE_BUSY_SNAPSHOT 517" --agent agy  # 支持 --agent、--project、--since 30d 筛选
hibernut memory                                         # 查看记忆索引状态、切片数与占用体积
hibernut mcp install claude codex                       # 给 Claude Code 和 Codex 注册 recall_memory（也支持 agy）

# 2. Token 与缓存命中率账本
hibernut usage                                          # 最近 30 天用了多少 token，按模型分
hibernut usage --by request                             # 逐笔列出最近的请求、模型、耗时与牌价估算

# 3. 加密备份、收起、移走腾空间与一键放回
hibernut                                                # 本机有多少会话、能腾出多少空间
hibernut dest add folder /Volumes/备份盘                 # 备份存到哪（也可以 webdav、s3、gdrive）
hibernut archive                                        # 收起 7 天没打开的会话
hibernut archive --move                                 # ……或者彻底移走腾出全部空间（记忆仍可本地秒查！）
hibernut archive --move --hibernated                    # 把已收起的也移走
hibernut restore 2c81                                   # 放回一个会话接着聊（id 只输前几位）
hibernut search "支付回调"                               # 按关键词搜索会话标题与片段
hibernut service install                                # 开机后台自动备份与低优增量建索引
hibernut update                                         # 更新到最新版本
```

其余命令（`export`、`versions`、`delete`、`sync`、`verify`、`tui`）见 `hibernut --help`。

## 能做什么

### 1 · 跨工具原文找回过去的每次决策

靠大模型做会话摘要既容易弄丢关键报错码、配置开关和取舍细节，每次还要额外烧 API 钱。hibernut 直接在本机 CPU 上对原始对话轮次做确定性切块与混合索引：

- **中英双语 + 代码标识符混合检索**：将 `int8` 量化的多语言语义向量与针对中文双字切分及代码/报错标识符优化的 `FTS5` BM25 结合，经 RRF 融合、精确短语重排与时间衰减加权。不管用中文问架构原因、用英文搜方案，还是直接贴报错码，都能跨 Claude Code、Codex、Antigravity 命中当时的原话。
- **精确出处与前后上下文**：每条命中都标明 `工具 · 项目 · 日期 · 会话 id · 第几轮`，并自动附带前后相邻切片（`±1`），让你一眼看清当时的提问背景和最终验证结果；点「打开原会话」（或 `hibernut show <id>`）就能展开完整对话。
- **旧会话移出硬盘后照常能查**：脱敏后的原文切片、分词索引与 `int8` 量化向量全部存在紧凑的本地 SQLite 索引里——总占用通常**不到含大量截图原会话体积的 `0.8%`**（实测 ~12 GB / 2.8 万个切片的会话库，完整记忆索引仅约 85 MB，其中 `int8` 向量表仅 ~13 MB，加密同步包仅约 20 MB；Apple 芯片上混合语义检索约 **20–55 ms**，纯 BM25 仅 **~0.5 ms**）。把几十 GB 旧会话全部移到 NAS 后，本机断网照样能秒查所有历史决策。
- **程序依旧约 14 MB，后台建索引不吵风扇**：纯 Rust 实现，不捆绑臃肿权重或外部 C++ 动态库，毫秒内的关键词/BM25 检索开箱即用；运行 `hibernut memory enable`（或在「记忆」页点击启用）按需下载一次 `ibm-granite/granite-embedding-107m-multilingual`（约 223 MB，Apache‑2.0），回填索引跑在系统后台能效核低优线程上，分批推进、随时可暂停，不卡界面。

### 2 · 让 AI 跨工具查你的历史记忆（MCP）

```sh
hibernut mcp install claude codex
```

一键把 hibernut 的本地 MCP 服务注册到 `claude`、`codex`（或 `agy`）。AI 助手直接获得 `recall_memory`、`search_sessions`、`read_session` 和 `session_stats` 等只读工具（返回内容经过双重密钥脱敏）——正在跑的 Codex 可以自己查出上个月 Claude Code 为什么改了某张表的约束，Antigravity 也能直接调出 Codex 修通某个交叉编译报错的原话。凡是会改动文件的操作（`restore_session`、`archive_sessions`），都只会生成待确认请求，必须由你在 hibernut 里点同意才会执行。

### 3 · 看清 Token 花在哪

「用量」页（以及 `hibernut usage`）按模型、工具和日期汇总输入、输出、缓存读取、缓存命中率与请求数，并按各家 API 牌价估算费用。「请求」一栏（`hibernut usage --by request`）逐笔列出每次请求的模型、思考强度、输入输出、耗时、费用以及所属会话。

所有数字直接从本机会话文件去重统计，同一次请求只算一次，子代理和 `codex exec` 也包含在内。价格表内置于程序，完全不联网。会话收起、移走或删除后，历史用量账本依然完整保留。

### 4 · 旧会话的三种处理

| | 存在哪 | 能腾出多少 | 记忆检索与放回 |
| :-- | :-- | :-- | :-- |
| **收起** | 压缩后留在本机 + 备份盘 | 一部分（会话里多是截图，约 10–30%） | 本机断网可查记忆，点一下离线放回 |
| **移走** | 只在备份位置 | **原会话文件 100% 腾空** | **记忆仍留本机可秒查**，点一下从备份位置放回 |
| **删除** | 哪都没有，备份与记忆一并清除 | 全部 | 彻底抹除，找不回来 |

副本读回来、逐块核对哈希无误后，才会删掉原文件。30 分钟内刚用过的会话自动跳过。磁盘快满时分批处理，空间不够就提前停下。

### 5 · 无感备份、一键放回与多台电脑共享记忆

- **备份不打扰你**：会话按内容切块、跨会话去重，打包后用 `zstd` 压缩、`age` 加密，直接写到你的备份位置，不在本机攒垃圾。工具改写或截短了会话，之前的版本也会保留（`hibernut versions <id>`）。
- **放回就能接着聊**：放回会把每个文件还原到工具期待的位置——Claude Code 的对话连同工具输出与子代理、Codex 的对话连同派生子线程、Antigravity 的对话和 `brain` 文件夹——并给出复制即用的继续对话命令。如果项目目录换了位置，hibernut 会提示映射（`--map 旧路径=新路径`）。
- **多台电脑自动同步记忆**：在另一台电脑上添加同一个备份位置，hibernut 会自动读取存在那里的 `age` 密钥，不用手输任何口令。加密记忆包会随备份一起同步（`hibernut sync`），新电脑不用先把几十 GB 含截图的原始包全拉下来，就能立刻用 `hibernut recall` 检索所有电脑上的历史经验。各工具的账号登录凭据永远不出各自本机。

## 支持的工具

| 工具 | 会话位置 | 继续对话 |
| :-- | :-- | :-- |
| **Claude Code** | `~/.claude/projects` | `claude --resume <id>` |
| **Codex**（桌面版、IDE、命令行） | `~/.codex/sessions`、`~/.codex/archived_sessions` | `codex resume <id>` |
| **Antigravity**（桌面版和 `agy`） | `~/.gemini/antigravity`、`~/.gemini/antigravity-cli` | 在 Antigravity 里打开 |

只管理各工具自己列出来的正式对话：磁盘上的 `codex exec` 记录和辅助线程保持不动（但它们的 Token 消耗会准确计入「用量」账本）。

## 隐私和安全

- **对工具目录严格只读**：扫描、统计 Token 和建立记忆索引时只读取文件；收起与移走必须等备份副本读回并逐块校验哈希通过后，才会移除原文件。
- **绝不触碰登录凭据**：不读取、不索引、不复制任何账号凭据（`~/.codex/auth.json`、OAuth token、`~/.claude.json` 里的账号信息）。
- **按需下载、纯本地运行的向量模型**：启用语义向量检索（`hibernut memory enable`）时，仅从 Hugging Face 按需下载一次开源多语言向量模型 `ibm-granite/granite-embedding-107m-multilingual` 权重（约 223 MB，Apache‑2.0；支持 `HF_ENDPOINT` 镜像、`HIBERNUT_MODEL_DIR` 自定义目录及 `HIBERNUT_MEMORY_MODEL` 切换模型），缓存在本机数据目录并由纯 Rust（`candle`）100% 在本地 CPU 上推理。**没有任何一句会话文本、向量或查询词会发往外网。** 未下载模型前，关键词/BM25 检索同样纯离线可用。
- **双重密钥脱敏（落盘前 + 输出前）**：内联 base64 图片等大块二进制数据会先被剥离，各类 API 密钥、Token、私钥与口令（`sk-ant-…`、`sk-…`、`ghp_…`、`github_pat_…`、`AKIA…`、`AGE-SECRET-KEY-…`、`Bearer …`、JWT、PEM 私钥、带账密的 URL 以及 `api_key`/`password`/`secret` 赋值）在**写入 SQLite 记忆表、生成分词与计算向量前**就会被替换成 `***`，在 **`hibernut recall`、网页界面或 MCP `recall_memory` 返回结果前**还会再执行第二次脱敏校验。
- **离机数据全程 `age`（X25519）加密**：无论是原始会话分块包，还是跨设备同步的记忆索引包，上传前都在本机用 `age`（X25519）完成加密。密钥存在本机并随备份存放在你的备份位置，供你自己的其他电脑自动解锁。请选用只有你能访问的备份位置（自己的移动硬盘、NAS 或私有存储桶）。
- **没有 hibernut 服务器**：除了你配置的备份位置、按需下载一次的本地向量模型权重，以及每天向 GitHub 查一次是否有新版本（不带任何个人或会话信息，可在设置里关闭），不会向任何地方发送请求。所有自动更新在安装前都会核对发布页的 SHA‑256 校验值。

## 常见问题

<details>
<summary><strong>把旧会话「移走」腾空磁盘后，还能回忆里面的技术决策吗？</strong></summary>

能。备份或移走会话时，经过双重脱敏的文本切片和量化向量仍保留在本机紧凑的记忆索引里（并加密同步到备份位置）。`hibernut recall`、「记忆」页和 MCP `recall_memory` 依然能毫秒级搜到已移走会话里的原话；只有当你想在原工具里接着往下聊时，才需要点「放回」。

</details>

<details>
<summary><strong>语义记忆会让安装包变大，或者把电脑风扇跑满吗？</strong></summary>

不会。程序本身依然只有约 14 MB，不下载模型也能直接用亚毫秒级的 BM25 检索。按需执行 `hibernut memory enable` 后，约 223 MB 的多语言模型只下载一次并缓存在本地；历史会话回填在系统能效核后台低优先级线程里小批量慢慢跑（随时可暂停），不卡界面也不抢前台编译资源。

</details>

<details>
<summary><strong>「收起」为什么比「移走」省的空间少？</strong></summary>

压缩是无损的。纯文字能压 3–5 倍，但会话体积的大头往往是 base64 截图，几乎压不动，整段会话压下来通常只有 1.1–1.5 倍。概览页会先按你本机的真实会话估算能省多少。想把几十 GB 彻底腾出来、同时保留完整的本地记忆检索，直接选「移走」。

</details>

<details>
<summary><strong>第一次打开会把硬盘写满吗？</strong></summary>

不会。没添加备份位置之前，hibernut 什么都不备份；添加之后，备份也是写到你选的存储位置，不堆在本机。

</details>

<details>
<summary><strong>换了新电脑，怎么找回会话和历史记忆？</strong></summary>

装好 hibernut，添加原来的备份位置。它会自动识别那里的密钥，先把加密记忆包同步下来，让你立刻就能用 `hibernut recall` 查所有历史会话；同时列出全部已备份会话，想接着用哪个再按需放回哪个。

</details>

<details>
<summary><strong>怎么用 Google Drive？</strong></summary>

Google 要求每个应用使用自己的 OAuth 客户端：在 [Google Cloud 控制台](https://console.cloud.google.com/apis/credentials) 建一个（类型选「桌面应用」），开启 Drive API，然后运行 `hibernut dest add gdrive --client-id … --client-secret …`。hibernut 只申请 `drive.file` 权限。

</details>

<details>
<summary><strong>hibernut 自己的数据和本地向量模型存在哪？</strong></summary>

macOS 在 `~/Library/Application Support/hibernut`，Windows 在 `%LOCALAPPDATA%\hibernut`，Linux 在 `~/.config/hibernut` 和 `~/.local/share/hibernut`。设置 `HIBERNUT_HOME` 可以更换数据目录，设置 `HIBERNUT_MODEL_DIR` 可以自定义本地向量模型的存放路径。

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
