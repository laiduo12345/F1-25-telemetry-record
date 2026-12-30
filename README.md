# F1 Engineer · 独立版

[![Standalone](https://github.com/laiduo12345/F1-25-telemetry-record/actions/workflows/standalone.yml/badge.svg)](https://github.com/laiduo12345/F1-25-telemetry-record/actions/workflows/standalone.yml)

面向 F1 25 原版游戏的桌面比赛工程师，支持 2025 和 2026 两种 UDP 格式。游戏发出遥测，独立程序在本机生成仪表盘、策略建议和语音。**所有驾驶、调校和进站操作均由玩家在游戏内手动完成。**

基于 [TAsteroid/F1-25-telemetry-record](https://github.com/TAsteroid/F1-25-telemetry-record) v0.6.2。独立版只需一个可执行文件，无须安装 Swofty、游戏 DLL 或浏览器插件。保留了原项目的离线插件源码，旧版安装方法见 [中文](README_ADDON_ZH.md) / [English](README_ADDON.md)，仅适用于单机离线环境。

## Windows 快速开始

1. 打开 [独立版构建记录](https://github.com/laiduo12345/F1-25-telemetry-record/actions/workflows/standalone.yml)，进入最近成功的 main 构建，在 Artifacts 下载 **F1-Engineer-Windows-x64**。GitHub 可能要求登录。解压后运行 `f1-engineer.exe`，保留控制台窗口。程序使用系统默认浏览器打开 [127.0.0.1:20779](http://127.0.0.1:20779/)。
2. 通过 Steam 或 EA app 启动原版 F1 25，保留官方反作弊。不要加载离线插件、DLL 或 Mod 配置。打开游戏的「设置 → 遥测设置」，按下表配置。
3. 在仪表盘切换「实时」和「圈速分析」。无须 API Key 即可记录圈速、查看轮胎和车损、分析前后车、导出文件。进入赛道后检查 UDP 指示灯、车速和当前圈数。首个完整计时圈结束后可查看轨迹。
4. 要启用 AI，打开「设置」，选择后端、填入模型和密钥并保存。可先用文字提问。语音使用 Windows 默认输入输出设备，点击「绑定按键」后按方向盘、手柄或键盘上的空闲键。长按录音，松开发送。默认不绑定按键。
5. 结束时在控制台输入 `quit` 并回车。关闭网页不会停止采集或按键监听。

| F1 25 游戏内选项 | 建议设置 |
| --- | --- |
| UDP Telemetry | On |
| UDP Broadcast Mode | Off |
| UDP IP Address | 127.0.0.1 |
| UDP Port | 20777 |
| UDP Send Rate | 60 Hz |
| UDP Format | 2025 或 2026 |
| Your Telemetry / Show Online IDs | 可保持 Restricted / Off，自己驾驶的车辆数据仍可用 |

本项目使用 [EA 公布的 UDP 数据结构](https://forums.ea.com/blog/f1-games-game-info-hub-en/ea-sports%E2%84%A2-f1%C2%AE25-2026-season-pack-udp-specification/12187347)。独立版在游戏进程外运行，无游戏控制通道。项目与 EA 无隶属关系，未经 EA 或具体联赛认证。自动化测试使用合成数据和模拟模型，无法验证官方匹配、硬件兼容性或赛事规则。建议先在允许外部分析的私人房间核对实际表现。

## 能做什么

- **比赛策略**　复用赛前、进站窗口、雨量变化、安全车、红旗、碰撞损伤、周期汇报和冲刺阶段的触发条件。启用 AI 后在本机耳机中播报。原版工程师可能与助手同时说话，可在游戏音频菜单中自行调节。
- **对手节奏**　显示前后各两车与队友的时间差、胎龄和进站情况。相同圈号配对，至少三个可比圈样本后给出中位速度差。正数表示自己更快。只在同圈、追近趋势稳定且剩余赛程足够时估算追上需要的圈数。追上不等于能超车。
- **进站推演**　选取对手，输入预计新胎收益、错开进站圈数和进站损失。比较提前或延后进站的理论时间差。安全车期间请单独设置损失时间。该计算不预测交通、对手决策或安全车出现概率。
- **多人复盘**　不把受限的燃油、ERS、磨损当成对手的真实零值。按共享设定隐藏玩家名。以最终成绩包（ID 8）为准，在线比赛结束后短暂等待延迟的成绩，若丢包则回退到最后可用的圈数据。
- **设置建议**　模型返回的调校数值会经过校验，在仪表盘与当前值并排对比。有效建议只在内存中显示，游戏里手动调整后可核对。独立版拒绝来自命令文件、HTTP、MCP、文本模型或音频模型的游戏执行请求。

## AI、语音和数据

| 模式 | 用法 |
| --- | --- |
| API / API + MCP | 支持 OpenAI 兼容的 Chat Completions。填写形如 `https://api.deepseek.com/v1` 的基础地址和该服务可用的模型 ID。模型列表接口不可用时可手填。 |
| CLI + MCP | 先安装并登录 Codex、Claude Code、Gemini CLI 或 Antigravity，再将下方 MCP 地址注册到所用 CLI。遵循各 CLI 的本地权限设置。 |
| MCP | 由外部客户端读取问题并通过 `reply_to_radio` 回复。没有客户端时只记录并等待。 |

默认使用 Windows 语音识别和 SAPI / OneCore 合成。请安装所需系统语言的语音组件。也可分别配置兼容的云端 STT、TTS，或设置本地 Whisper CLI。多模态直传需启用支持 WAV 输入的 API 模型。语音可切换为纯文本。助手仅使用独立按键和系统扬声器，不接管游戏原生 Talk、MFD 或电台静音。

默认数据目录为 Windows 的 `%LOCALAPPDATA%\F1Engineer` 或 Linux 的 `~/.local/share/f1-engineer`。更换目录可使用 `--data-dir DIR`，仅启动服务可使用 `--no-browser`。

| 文件或目录 | 用途 |
| --- | --- |
| `config.json` | 本地配置，API 密钥以明文保存。切换服务地址时重新输入该服务密钥。请勿上传配置或整个数据目录。 |
| `cache/` | 麦克风录音等临时文件，可包含最近一次语音。 |
| `exports/latest/` | 当前摘要 `summary.json` 和选定的 `hotlap.csv`。 |
| `exports/sessions/` | 分场次记录。每圈 CSV 默认关闭，可在设置中开启。 |
| `exports/personas/<id>/persona.md` | 可选 Markdown 工程师人格卡，最多使用 8000 字符。 |
| `exports/personas/<id>/memory/` | 车手档案、赛道笔记、周末记录。可分别关闭记忆、自动采集和赛后档案更新。 |

启用云端服务后，相关服务可能收到提问、遥测摘要、圈速采样、记忆片段或语音。自动提醒和赛后总结也可能调用模型并计费。仅使用可信的服务和本机客户端。HTTP 与 UDP 都绑定回环地址，HTTP 无本机用户鉴权，请勿转发到公网。

## 开发与接入

默认 Streamable HTTP 地址为 `http://127.0.0.1:20779/mcp`。stdio 客户端可以在桌面程序运行后另启 `f1-engineer.exe --mcp`，自定义数据目录时两边使用相同的 `--data-dir`。本地工具包括 `get_telemetry_summary`、`get_hotlap_csv`、`list_recorded_laps`、`get_radio_requests`、`reply_to_radio` 和 `race_memory`（index/search/read）。本机 MCP 可以发送回复、显示建议，不能操作车辆。助手自身仍可依配置记录比赛与更新记忆。

使用稳定版 Rust 2024 和 Windows C++ 构建工具或 Linux 开发环境，从仓库根目录执行以下命令。

```sh
cargo test --locked
cargo build --release --locked --bin f1-engineer
python scripts/smoke.py
```

构建结果在 `target/release/`。也可运行 `cargo run --release --locked`。原 helper 保留 `--standalone` 入口。Linux 可用来接收同机遥测和运行测试，外部播放需要 `aplay` 和兼容的 TTS，方向盘 PTT 和 Windows 本机语音只支持 Windows。浏览器集成测试使用 Node.js、Playwright 和 Chromium，见 [构建流程](.github/workflows/standalone.yml)。

**排障**　如果看不到数据，请确认游戏与程序在同一台机器，未开启广播，UDP 端口未被其他软件占用。需要 SimHub 共享时可在关闭程序后编辑 `config.json`，将 `udp_forward_addr` 设置为另一个本机接收端，例如 `127.0.0.1:20778`。不要转发回监听端口。如果 20779 已使用，可修改 `mcp_http_port` 后重启。

## English quick start

Download the **F1-Engineer-Windows-x64** artifact from a successful [Standalone run](https://github.com/laiduo12345/F1-25-telemetry-record/actions/workflows/standalone.yml). Unzip and run `f1-engineer.exe`. Launch the stock game with anti-cheat enabled and send UDP 2025 or 2026 to `127.0.0.1:20777` at 60 Hz with broadcast off. Choose **EN** in the local dashboard, configure the AI backend, save, test audio and bind an unused push-to-talk button. No AI credentials are required to record telemetry. Type `quit` in the console to exit.

The companion provides advice via your default audio device and dashboard. Apply changes manually. Never load the separate offline addon in official multiplayer. This project is unaffiliated with EA. Check your league rules before using live advice. Keys are stored in plaintext in the local configuration. Cloud services can receive telemetry, prompts, memory and audio according to your selections.

[MIT License](LICENSE)
