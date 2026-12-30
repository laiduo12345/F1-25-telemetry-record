<p align="center">
  <img src="docs/images/hero-banner.jpg" alt="F1 25 AI 工程师遥测插件横幅" width="100%" />
</p>

<h1 align="center">F1 25 AI 工程师遥测插件</h1>

<p align="center">
  <a href="README_ADDON.md">English</a> &nbsp;|&nbsp; <b>简体中文</b>
</p>

<p align="center">
  <a href="https://github.com/TAsteroid/F1-25-telemetry-record/releases/latest">
    <img src="https://img.shields.io/github/v/release/TAsteroid/F1-25-telemetry-record?style=flat-square&color=FF8000&label=Release" alt="最新版本" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/TAsteroid/F1-25-telemetry-record?style=flat-square&color=2b3137" alt="MIT 开源协议" />
  </a>
  <img src="https://img.shields.io/badge/F1%2025-2025%20%26%202026%20Pack-e10600?style=flat-square" alt="支持 F1 25 与 2026 Season Pack" />
  <img src="https://img.shields.io/badge/Swofty%20Launcher-%3E%3D1.10.86-FF8000?style=flat-square" alt="Swofty Launcher" />
  <img src="https://img.shields.io/badge/UI-自动中英双语-3b82f6?style=flat-square" alt="自动中英双语界面" />
  <img src="https://img.shields.io/badge/Built%20with-Rust%20%2B%20C%2B%2B23-dea584?style=flat-square" alt="Rust + C++23" />
  <img src="https://img.shields.io/badge/MCP-10%20Tools%20%2B%205%20Resources-00b894?style=flat-square" alt="内置 MCP Server" />
</p>

<p align="center">
  一个由 <b>Swofty Launcher</b> 原生托管的 <b>F1 25</b>（兼容 2025 原版与 2026 Season Pack）遥测导出与 <b>AI 赛道工程师</b> 开源模组。<br/>
  将 60Hz UDP 遥测流清洗为 AI 易读的结构化数据，内置零依赖 <b>MCP Server、多 CLI / API 工程师、实时 AI 改车对照、角色卡管理与长期赛事记忆库</b>，并在游戏内直接打通 24 kHz 双向语音电台（TR）、赛前到完赛全周期策略播报与实时 MFD 执行。
</p>

> [!IMPORTANT]
> **仅限单人离线模式**：本模组附带原生 C++ 引擎插件（`native/ai_engineer_radio.dll`）用于游戏内电台与实时 MFD 控制，请仅在 Swofty Launcher 的**单人离线 Profile** 中启用，联机前切回原版 Profile 即可。不修改 `F1_25.exe`、不影响存档、不随游戏小更新失效。

---

## 视觉亮点一览（`v0.6.1`）

<p align="center">
  <img src="docs/images/showcase-v061-zh.jpg" alt="v0.6.1 实时改车对照、赛前与进站提醒、完赛冷却圈点评与长期记忆库" width="48%" />
  &nbsp;
  <img src="docs/images/showcase-v060-persona-zh.jpg" alt="v0.6.0 工程师角色卡、赛事记忆、全中文界面与 24kHz TTS" width="48%" />
</p>

---

## 系统架构与数据流

```mermaid
flowchart LR
  subgraph Game["F1 25 / 2026 Season Pack"]
    UDP["60Hz UDP 遥测流<br/>(端口 20777)"]
    DLL["原生 C++ 插件<br/>(ai_engineer_radio.dll)<br/>通话键接管 · MFD · 防撞车 · 增益 · 静音"]
  end

  subgraph Addon["Swofty Addon (Rust 后台服务 · 自动中英 UI)"]
    PIPE["遥测清洗与导出<br/>summary.json & hotlap.csv<br/>8 大正赛自动策略触发器"]
    MEM["角色卡与长期记忆库<br/>(.md 人设卡 · 长期记忆 · BM25)"]
    HUB["电台中心与指令桥接<br/>实时改车对照 · MFD/车库边界防护"]
    MCP["内置 MCP Server<br/>(HTTP :20779 + --mcp Stdio)<br/>10 Tools · 5 Resources"]
    VOICE["语音引擎<br/>WinMM 录音 · STT / 原生多模态<br/>24 kHz SAPI / OneCore / 云端 TTS"]
  end

  subgraph AI["AI 赛道工程师后端"]
    CLI["多 CLI Agent<br/>Antigravity · Claude Code<br/>Codex · Gemini CLI"]
    API["DeepSeek / OpenAI 兼容 API<br/>(文本 · 原生音频 · 工具调用)"]
  end

  UDP --> PIPE
  DLL <--> HUB
  PIPE --> HUB
  PIPE --> MEM
  MEM <--> HUB
  MEM <--> MCP
  HUB <--> VOICE
  HUB <--> MCP
  MCP <--> CLI
  HUB <--> CLI
  HUB <--> API
```

---

## 核心特性

### 1. 实时遥测页 AI 改车建议逐项对照（`v0.6.1`）
- 当 AI 工程师在对话中提出车辆调教修改建议时，**实时遥测（Live）** 页的 **当前车辆调教（Active Car Setup）** 卡片会直接按项展示 **`当前值 → 建议值（±差值）`** 与工程师调教说明，再也不用翻聊天记录。
- 你在游戏车库拉动调教滑块时，卡片实时读取 UDP `PacketCarSetupData`：每一项改到位即自动亮起 **`✓ 已匹配`**，全部匹配后顶部状态自动变绿（`AI 建议已全部匹配 ✓`），并提供 **标记已应用** 与 **忽略建议** 快捷按钮。

### 2. 赛前到完赛全周期自动策略 — 八大智能触发器（`v0.4.0` – `v0.6.1`）
仅在正赛 / 冲刺赛启用（自动跳过暂停、观战及完赛/退赛状态；默认仅口播建议 `auto_strategy_allow_mfd_actions = false`）：
1. **赛前汇报（`v0.6.1`，`auto_strategy_on_pre_race`，默认开启）**：每场正赛严格触发一次——开启暖胎圈时在暖胎圈首帧立即播报，未开暖胎圈时在发车前策略 / 发车格界面（灭灯发车前）立即播报；中途加入正赛自动锁定防误报。
2. **进站窗口提醒（`v0.6.1`，`auto_strategy_on_pit_window`，默认开启）**：实时跟踪游戏策略理想进站圈，提前 1 圈提醒进站评估（忽略 `±1` 圈微调抖动，策略变动 `≥2` 圈或多停进站后自动重整下一停）；越过理想圈仍未进站时在最晚窗口追加唯一一次最终/补救提醒。
3. **天气变化与降雨/转干预报提前预警（`v0.5.3`）**：三档天气状态机（`干地` / `小雨` / `大雨暴雨`）仅在跨越换胎分水岭时触发（跳过纯云量变化），并提前扫描未来 `auto_strategy_weather_lead_min`（默认 10 分钟，可调 `0..=30`）预报提前提醒，避免二次进站。
4. **安全车 / 虚拟安全车**：双通道去重 + VSC 升级 Full SC 自动识别。
5. **红旗**：提示免费换胎与修补前翼。
6. **新增车损 / 动力单元故障 / 爆缸卡死**：**5 秒后缘滑动防抖**合并连续碰撞损伤后单次播报；爆缸/卡死立即播报，闪回或修好自动取消。
7. **每 N 圈定期播报**：默认每 10 圈播报一次（应急提醒后 30 秒静默防抖）。
8. **最后 N 圈冲刺 / 防守**：单次尾声策略提醒。

### 3. 工程师角色卡、完赛冷却圈点评 & 长期赛事记忆库（`v0.6.0` – `v0.6.1`）
- **工程师角色卡管理（`.md`，最高 8,000 字符）**：
  - 新增 `persona_cards_enabled` 总开关（默认关闭，完整保留经典回复风格 + 单行提示词体验，且单行提示词上限同步从 600 字符扩容至 **8,000 字符**）。
  - 开启后支持导入、切换、热重载多个 `.md` 角色卡，一键唤起外部编辑器修改人设或打开专属记忆目录，并通过 Windows 原生回收站（`SHFileOperationW`）安全删卡；CLI 温会话自动哈希去重，避免重复消耗 Token。
- **完赛冷却圈语音点评 & AI 长期记忆库自动维护（`v0.6.1`）**：
  - 自动追踪发车格起跑位次与完赛位次变化（如 `P12 → P4 (+8)`）；每节有效比赛（`≥1` 圈）结束后单轮自动完成两件事：**口播 1~2 句贴合人设的赛后冷却圈电台点评**（按名次进退夸奖/复盘/鼓励）+ **合并去重维护 `driver_profile.md` 长期记忆库**（按驾驶习惯、调教策略偏好、重要回忆与约定三板块精炼更新）。
  - 通过 `AI_MEMORY_BANK_START/END` 双区隔离**永久保留车手手写备忘**，精简版记忆库直接常驻热记忆上下文，工程师一开口就记得你的习惯与过往约定。
- **角色隔离本地 Markdown 赛事记忆 & BM25 检索（纯 Rust，零新依赖）**：
  - 每个角色卡拥有完全独立的本地 Markdown 记忆目录（`driver_profile.md` / `tracks/<赛道>.md` / `weekends/<日期>_<赛道>.md`），可直接用记事本、VS Code 或 Obsidian 查阅编辑，并在赛段结束/切换时零额外 Token 自动生成 10–15 行赛段总结。
  - **中英双语 BM25 渐进式按需回忆**：通过第 10 个 MCP 工具 **`race_memory`**（新增 `update_profile` 动作，配套 `f1://memory/index` 资源）以及 API 模式 OpenAI Function Calling（最多 2 轮工具调用，第三方网关不支持 `tools` 时自动静默降级）按需检索历史数据与偏好。

### 4. 全界面自动中英双语 & 自定义插件图标（`v0.6.0` – `v0.6.1`）
- 自动跟随 **Swofty Launcher 语言设置**：启动器设为中文时，全部 5 个标签页（实时遥测、圈速与最快圈、电台与 AI、AI 指令、设置）、顶部状态栏、操作通知与侧栏摘要均自动显示简体中文；设为其他语言时自动切换英文，**切换语言无需重启启动器即可实时刷新**，并配备全新 `256×256` 自定义插件图标（`icon.png`）。

### 5. 24 kHz 高音质语音电台、音量增益与防撞车队列（`v0.5.2` / `v0.5.4` / `v0.6.0`）
- **Windows 本地 SAPI TTS 24 kHz 升级（`v0.6.0`）**：输出采样率从 16 kHz 提升至 **`24 kHz` 16-bit 单声道 PCM**，与 `NaturalVoiceSAPIAdapter`（Edge / Azure 在线自然语音）原生采样率完美对齐，告别二次降采样音质损失。
- **独立电台音量 / 增益调节（`v0.5.4`）**：在设置页支持 **`20%`–`400%`** 独立音量增益（软限幅防破音，保存后下一句语音立即生效，无需重启游戏），Swofty Core v2 下零重编码透传原生 `rd::Message::gain`，Core v1 下自动启用 `tanh` PCM 软限幅兜底。
- **AI 电台防撞车排队 + 被抢占自动重播（`v0.5.2`）**：按真实音频时长追踪原版工程师播报（`speech.line` / `speech.line.timed` / `speech.line.end`），等待原版说完并冷却 **450ms** 后再开口；播报中被游戏突发语音抢麦打断时自动保留音频并在频道空闲后**重播（最多 2 次）**。
- **可选一键静音原版工程师（`v0.5.2`）**：开启 **`Mute Stock Race Engineer Radio (F1 25)`** 即可彻底静音原版工程师 TR（游戏内约 4 秒热生效无需重启，卸载插件时自动恢复）。
- **原生通话键接管 & 无麦快捷呼叫**：按方向盘/手柄原生 Talk 键即可直接开口用中/英文提问（原版指令如 `Box this lap` 依然照常生效）；无麦时可通过游戏内 `AI ENGINEER` MFD 页一键触发 `AI SETUP DIAG` / `AI PIT & WEATHER` / `AI PACE & ERS`。内置 WinMM `waveIn*` 独立录音线程与 **`Test Mic & STT (3s)`** 一键测麦诊断。

### 6. 多 CLI Agent 接入、一键 MCP 与原生多模态音频直传（`v0.5.0`）
| 接入模式 | 支持后端 | 核心能力 |
| :--- | :--- | :--- |
| **CLI Agent** | **Antigravity (`agy`)**、**Claude Code (`claude`)**、**OpenAI Codex (`codex`)**、**Gemini CLI (`gemini`)** | 自动探测路径与模型下拉选择、**一键 Auto-Register MCP & Permissions**（非破坏性合并最小权限）、静默无黑框后台常驻、赛中跨轮会话续接与赛后接管复盘。 |
| **API 模式** | **DeepSeek / OpenAI 兼容 API**（Gemini / GPT-4o / Qwen 等） | **Verify API & Fetch Models** 一键鉴权拉取模型；支持 **原生多模态音频直传**（静音过滤后直传 `16kHz` WAV，跳过 STT 延迟更低）与 `race_memory` 工具调用。 |
| **MCP Only** | 任意外部 MCP 客户端 | 提供 **10 个 MCP Tools**、**5 个 Resources** 与 `GET /api/v1/events` SSE 实时事件流，支持 Streamable HTTP（`127.0.0.1:20779/mcp`）与 `--mcp` Stdio 双模式。 |
| **Both** | CLI / API + 外部 MCP | 同时启用游戏内语音自动回复与外部 MCP 深度分析。 |

### 7. 自动 MFD 与车库手动调校清晰分界（`v0.5.1`）
严格区分可实时写入游戏的指令与车库手动调校，杜绝 AI 在电台里误称车库滑块已自动写入游戏：

| `AI Commands` 分组 | 执行方式 | 覆盖项目 |
| :--- | :--- | :--- |
| **LIVE MFD / PIT STOP** | 游戏主线程 / 进站队列自动执行生效 | 刹车平衡、开油/收油差速器、燃油模式、下一次进站轮胎配方（全雨/半雨/软/中/硬）、进站前翼微调（`up`/`down`/`balance`）、下一次进站胎压、`Box` 本圈进站、策略弹窗确认/保持 |
| **GARAGE SETUP** | 需玩家在 F1 25 车库调校界面手动修改（`实时遥测`页同步逐项对照亮绿 + `Mark as Applied` 上方明确提醒） | 前后翼角度、悬挂、防倾杆、车身高度、倾角/前束、刹车压力、发动机制动、配重、初始油量 |
| **DRIVER WHEEL / ADVISORY** | 车手方向盘操作与策略建议 | ERS 部署模式建议与赛道驾驶建议 |

- **非正赛自动过滤无效前翼指令**：练习赛 / 排位赛 / 计时赛自动过滤仅正赛进站可用的 `wing:*` 语音指令，消除 `voice:'wing:up' -> not active` 报错噪音；面板自动去重并对失败/未激活日志告警高亮。

### 8. 双协议 60Hz 遥测清洗与精简存储（`summary.json` & `hotlap.csv`）
- **双协议无缝兼容**：自动解析 **F1 25（`2025` 格式，22 车）** 与 **2026 Season Pack（`2026` 格式，24 车、量化 `int16` G 值）**，支持 Swofty 自定义赛道名。
- **全维度遥测与精简存储**：未来天气预报、第 1 圈即可读取的 `live_tyres` 与动态热胎压 `pressure_psi`、可用备胎集 `tyre_sets`（`PacketTyreSetsData`）、完整 46B 车损与六大动力单元部件（`MGU-H`/`ES`/`CE`/`ICE`/`MGU-K`/`TC`）、单圈耗油与 ERS 净能耗、按需现算的 **前后两位（P-2..P+2）与队友时间差**、闪回自动裁剪，以及可配置降采样率（默认 `5 Hz` / `10 Hz` / `Every 12 m` / `Every 15 m`）。自 `v0.6.1` 起，**归档每一圈的独立 CSV（`save_per_lap_csv`）** 默认关闭以节省硬盘空间（完全不影响 AI 看最快圈/近期 5 圈摘要、MCP 查圈与赛事记忆，需要离线画图时可在设置页随时重新开启）。

---

## 快速上手（Windows + Swofty Launcher）

1. **安装 Addon**
   - 前往 [Latest Release](https://github.com/TAsteroid/F1-25-telemetry-record/releases/latest) 下载最新 `tasteroid.ai-engineer-telemetry.swoftyaddon`。
   - 打开 **Swofty Launcher → Addons** 安装该文件，并在**单人离线 Profile** 中开启。
   - 打开左侧边栏 **AI 工程师（AI Engineer）**（界面自动跟随启动器语言显示中/英文），确认状态显示 `LISTENING :20777` 与 `MCP :20779`。

2. **在 F1 25 开启 UDP 遥测与语音识别**
   - 进入 F1 25 → `Settings → Telemetry Settings`：
     - `UDP Telemetry`：**On** ｜ `UDP Broadcast Mode`：**Off**
     - `UDP IP Address`：`127.0.0.1` ｜ `UDP Port`：`20777`
     - `UDP Send Rate`：`60Hz` ｜ `UDP Format`：`2025`（或 `2026`）
   - 开启游戏内 **语音识别（Speech Recognition）**，启用方向盘电台通话键接管。

3. **配置 AI 模式、角色卡、赛事记忆与语音电台**
   - 打开 **设置（Settings）**：
     - 点击 **选择目录…** 设置导出目录，并选择接入模式（**CLI Agent** / **DeepSeek & OpenAI API** / **MCP Only** / **Both**）。
     - **CLI 模式**：点击 **Detect CLI & Fetch Models** 探测路径与模型，再点击 **Auto-Register MCP & Permissions** 一键注册 MCP。
     - **API 模式**：填入 Base URL 与 API Key，点击 **Verify API & Fetch Models** 选择模型，也可开启 **原生多模态音频直传**。
     - **角色卡与赛事记忆**：按需开启 **工程师角色卡（`.md`）** 与 **赛事记忆**，享受赛后冷却圈点评、长期记忆库自动维护与 BM25 按需回忆。
     - **语音与电台**：选择 STT/TTS（24 kHz SAPI/OneCore 或云端），调节 **电台音量增益（20%–400%）**，并可按需开启 **静音游戏原版工程师电台**。

4. **免开游戏一键测试**
   - 进入 **电台与 AI（Radio & AI）** 标签页，直接点击 **`Test Mic & STT (3s)`** 或发送测试文本消息，无需启动 F1 25 即可验证整条链路。

---

## MCP Server 与开发文档

模组内置零依赖 MCP Server，提供 **10 个 MCP Tools**（`get_telemetry_summary`、`get_hotlap_csv`、`list_recorded_laps`、`select_hotlap`、`propose_setup_change`、`execute_mfd_command`、`get_command_status`、`get_radio_requests`、`reply_to_radio`、`race_memory`）、**5 个 Resources**（含 `f1://memory/index`）与 SSE 事件流（`GET /api/v1/events`）。

- **Streamable HTTP**：`http://127.0.0.1:20779/mcp`
- **Stdio 模式**：`f1-ai-engineer-helper --mcp`（导出目录内会自动生成 `mcp_config.example.json` 配置样例）
- **AI 桥接与 MCP 协议文档**：[`docs/ai-bridge-protocol.md`](docs/ai-bridge-protocol.md)
- **自定义 CLI Agent 适配指南**（可直接交给 AI 助手按规范自动新增其他 CLI 支持）：[`docs/cli-adapter-guide.md`](docs/cli-adapter-guide.md)

---

## 自行编译与打包

```bash
# 运行全部单元测试与端到端集成测试
cargo test

# 交叉编译 Windows (.exe + 原生 DLL) 与 Linux 二进制并生成 .swoftyaddon 安装包
./scripts/package.sh
```

打包产物位于 `dist/tasteroid.ai-engineer-telemetry.swoftyaddon`。

---

## 近期版本更新记录

| 版本 | 核心更新 |
| :--- | :--- |
| **[v0.6.1](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.6.1)** | 实时遥测页 AI 改车建议逐项对照（`当前值 → 建议值` + 车库拉杆到位自动亮绿 `✓ 已匹配`）、赛前汇报与进站窗口提醒（8 大自动策略）、完赛冷却圈语音点评与 `driver_profile.md` 长期记忆库自动维护（双区隔离保留手写备忘 + `race_memory.update_profile`）、全新 `icon.png` 插件图标、默认关闭逐圈 CSV 归档精简磁盘占用。 |
| **[v0.6.0](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.6.0)** | 全界面自动跟随 Swofty 中英双语、工程师角色卡管理（`.md` 最高 8,000 字）、角色隔离本地 Markdown 赛事记忆 + 零 Token 赛后总结 + 中英 BM25 按需回忆（第 10 个 MCP 工具 `race_memory` + API 工具调用）、Windows SAPI 24 kHz 高音质 TTS。 |
| **[v0.5.4](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.5.4)** | 游戏内 AI 电台音量 / 增益独立调节（`20%`–`400%` 软限幅防破音，免重启立即生效）。 |
| **[v0.5.3](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.5.3)** | 天气变化与降雨/转干预报提前预警自动策略（`AutoStrategyTrigger::WeatherChange`）+ `docs/cli-adapter-guide.md`。 |
| **[v0.5.2](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.5.2)** | AI 电台防撞车排队（450ms 冷却 + 被抢占自动重播最多 2 次）与可选一键静音原版工程师（约 4 秒热生效）。 |
| **[v0.5.1](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.5.1)** | 明确自动 MFD 与车库手动调校边界、非正赛过滤 `wing:*` 报错、AI Commands 去重三组展示与异常高亮。 |
| **[v0.5.0](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.5.0)** | 支持 4 家 CLI Agent（Antigravity / Claude Code / Codex / Gemini CLI）、一键注册 MCP 与权限、API 原生多模态音频直传。 |
| **[v0.4.0 – v0.4.5](https://github.com/TAsteroid/F1-25-telemetry-record/releases/tag/v0.4.5)** | WinMM `waveIn*` 独立录音线程与 `Test Mic & STT (3s)`、Whisper 无黑框静默启动、条件渲染 Settings UI、Windows SAPI/OneCore 音色、车损 5 秒防抖、`live_tyres` 与备胎集、自动正赛策略播报。 |

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。
