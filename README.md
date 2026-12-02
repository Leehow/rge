# AGF 游戏表现层

> 本仓库只包含源代码，按 Apache-2.0 开源（见 LICENSE、NOTICE）。图片、模型、贴图、字体、音频等资产不在仓库中，需要自行准备。
> This repository contains source code only (Apache-2.0). Art assets are not included.

AGF 使用 Rust、wgpu、WGSL、winit 和 egui。在本机可启动原生窗口，切换同一地图的俯视和立体显示，点击物体，并从 GPU 读回最终画面。游戏规则由接入的后端负责。

双击 [启动联机宅邸.command](启动联机宅邸.command) 开始联机示例。点击书房门，再点侧栏的「打开」。在「自由行动」里输入文字并发送，后端会将原文加入日志。窗口可随时切换 2D 和 3D。示例服务使用随机本机端口和临时凭据，关闭窗口后自动退出。

双击 [启动渲染引擎.command](启动渲染引擎.command) 打开宅邸示例。点击「回放下一条消息」可以观察后端记录如何更新书房门与叙事。选择物体后，侧栏显示其身份和状态。命令行也可直接进入立体视图。

```sh
cargo run --locked -p agf-client -- --3d
```

[边镇冒险者源码入口](../chatrpgv5/dnd-adventure/README.md) 使用同一个渲染器，地图、棋子、可用操作和存档来自冒险宿主。[实施进展和实机证据](docs/progress.md) 列出已执行的测试、启动方式与后续里程碑。

### 连接自己的后端

原生客户端接受 `--connect URL`，从 `AGF_BACKEND_TOKEN` 读取凭据。宅邸示例协商 `agf-demo` 的内容哈希和 `text_intent` 能力。嵌入其他项目时，可通过 `agf_client::live::LiveGame::connect` 传入项目 ID、内容哈希和能力列表；后端实现 [AGF/0.1 协议](docs/03-protocol.md)。Python 是随附示例服务的运行环境。

```sh
./启动渲染引擎.command --live --3d
# 连接已启动的兼容服务，先在运行环境中设置其 AGF_BACKEND_TOKEN
cargo run --locked -p agf-client -- --connect http://127.0.0.1:4317
```

## 可游玩演示：城堡与龙（`agf play`）

龙站在主塔屋顶，主角在下面；龙自己循环“栖息 → 起飞 → 爬升入云 → 在云海上盘旋 → 俯冲 → 降落”（P-4 `castle-dragon.routine.json`，87 s 一圈，栖息 18 s），玩家操作主角走动。

```sh
export AGF_ASSET_PATH=/path/to/tripo/glb   # 英雄、龙、剑盾 GLB 所在目录（资产不进仓库，ADR-023）
cargo run --release -p agf-cli -- play                        # 默认 examples/play/castle-demo.play.json，2560x1440，垂直同步
cargo run --release -p agf-cli -- play --quality play        # 画质预设见 play 文件 quality.presets（默认 high）
cargo run --release -p agf-cli -- play examples/worlds/castle-dragon.world.json   # 换世界，沿用默认操作设置
```

- 启动后先显示中文操作卡（终端也会打印同一份列表），点击或按任意键开始。操作（数据在 `examples/play/castle-demo.input.json`，读物理键，窗口内关闭输入法）：WASD/方向键相对镜头移动，默认慢跑，Shift 奔跑，Ctrl 慢走，空格跳跃，左键攻击（动作片段到位后生效）；点击画面锁定鼠标后转视角（Esc 释放），滚轮/触控板缩放；C 切换主角镜头 / 龙追随 / 龙环绕（云层上方实时可见），V 电影预设镜头，F3 画质，M 静音（音频运行时由 A-1 接入 `play::audio_hook`，`--master-volume` 已透传），R 回到起点，F1 操作卡，F2 帧时间曲线，F4 输入/焦点调试，F10 或关窗退出。手柄绑定已写进数据，但本构建没有手柄后端（未加 gilrs），属于 not_run。
- 载入时世界在后台线程构建，碰撞代理由模型三角形生成（带叶片的模型只有树干挡身体，树冠只挡相机）；之后对主角、龙、电影镜头各画几帧预热管线与上传，再进入游戏。HUD 显示最近 2 s 的帧时间 p50/p99/最差。
- 本地会话日志写到 `code2-support/rge/logs/play-sessions/`（`AGF_PLAY_LOG_DIR` 可改），退出时另写逐帧 CSV（`--frame-log FILE`）。
- 自动回放/基准一律离屏、不开窗口：`agf play --replay acceptance|rotate|walk --out report.json [--capture-dir DIR --capture-every N]`，报告含帧时间分位与直方图、分 pass GPU 时间、CPU/GPU 利用率、验收指标（行走距离、卡住次数、相机进入角色帧数、相机环绕角度、跳跃高度）；`--soak 15` 循环 15 分钟；`--record FILE` 录下自己的操作供回放。要在窗口里演示回放用 `--window-replay NAME`，画面上有“自动回放中——按任意键/点击接管”。
- `agf play --inspect` 不开窗口，只报告世界、碰撞代理统计、出生点 16 向可行走距离和地形网格。
- 架构见 ADR-028：这是本地“演示权威”，移动与碰撞只是客户端表现层预测，不连接后端、不改协议。
- 只在 macOS（Metal，M1 Max）上实测；Windows/NVIDIA 走同一 wgpu 路径，未测试。

## 从空目录制作内容

同目录安装或构建 `agf` 与 `agf-client` 后，以下命令从空目录生成一枚 token 并渲染透明底预览。房屋配方使用相同步骤，预览参数为 `--profile 3d`。所有命令均在本地运行。

```sh
agf project init --path demo --template map-rpg
agf asset build --project demo/project.agf.json --recipe demo/token.recipe.json --json > token-report.json
python3 -c 'import json; print(json.dumps(json.load(open("token-report.json"))["entry"]))' > token-entry.json
agf asset import --project demo/project.agf.json --source demo/generated/investigator-token-01.png --entry token-entry.json --json
agf asset cook --project demo/project.agf.json --json
agf asset preview --project demo/project.agf.json --asset-id investigator-token-01 --profile 2d --out token-preview --json
agf capture --project demo/project.agf.json --snapshot demo/initial-view.json --camera overview-3d --profile 3d --out hall-preview --json
```

`agf agent stdio` 每行读入一个 JSON 请求并返回该操作的报告和退出码。例如 `{"command":"project.check","params":{"project":"demo/project.agf.json"}}`。预览和截图的输出目录应为空或尚未创建。使用 `./启动联机宅邸.command --project examples/archive-room/project.agf.json --profile 3d` 可用同一个客户端游玩档案室。


## v0.2 设计包

## 给 Codex 的入口

续做从[完整交付执行规格](SPEC.md)进入，按当前未完成项推进。项目约束见 [AGENTS.md](AGENTS.md)，原始 52 项任务和逐项验收见[实施合同](docs/06-implementation.md)。

设计 v0.2；wire `agf/0.1` 与 content `agf-content/0.1` 保持原合同；新增 test `agf-test/0.1`。不要机械修改 JSON 内全部版本号。

## 文件索引

| 文件/目录 | 用途 |
|---|---|
| `AGF_FULL_SPEC.md` | 完整阅读版，10 章及关键示例，由分章生成 |
| `AGF_TEST_PLAN.md` | 独立阅读的测试体系、机器合同与实施验收 |
| `CODEX_START.md` | 可直接给 Codex 的首轮实施指令 |
| `AGENTS.md` | 项目约束、验证与记录纪律 |
| `docs/01-product.md` | PR-01 至 PR-42、产品边界与用户流程 |
| `docs/02-architecture.md` | 六生产 crate、所有权、时钟、调度与扩展边界 |
| `docs/03-protocol.md` | HTTP/SSE、会话、原子更新、幂等和自由文本 |
| `docs/04-render-assets.md` | 地图、坐标、资产、glTF 子集、拾取与制作 |
| `docs/05-agent-tooling.md` | CLI、结构化输出、内容/hash、观测与诊断 |
| `docs/06-implementation.md` | M0–M6、CT/AT/IN 验收与唯一性能预算 |
| `docs/07-decisions-sources.md` | ADR、依赖依据、风险与版本演进 |
| `docs/08-renderer.md` | 自研 wgpu 资源、buffer ABI、pass、色彩、动画和捕获 |
| `docs/09-testing.md` | L0–L5、独立 oracle、影响选测、故障与发布矩阵 |
| `docs/10-test-contracts.md` | 有限测试步骤、inspect、断言、基线与报告语义 |
| `schemas/` | wire/content/test 三份 JSON Schema |
| `examples/valid/`、`examples/invalid/` | 协议正反例 |
| `examples/content/` | 项目、资产、prefab、场景和 recipe |
| `examples/happy-path.*` | 等价 JSONL/SSE 流 |
| `examples/tests/` | 待实施 fixture、suite、planned baseline、未执行报告、坏例 |
| `tools/validate_contract.py` | 实际可运行的协议/内容合同校验 |
| `tools/validate_test_specs.py` | 实际可运行的测试规格/引用/hash/报告规则校验 |
| `tools/build_reading_copy.py` | 从唯一维护源重建两份阅读版 |
| `tools/check_package.py` | 校验文档包完整性、链接、JSON 与生成副本 |

## 当前可以实际运行的检查

在本目录执行；需要 Python 3.12 或相容版本和 tools/requirements.txt 中锁定的 jsonschema。没有 Python 依赖时先在隔离环境安装它们。

```bash
python3 -m pip install -r tools/requirements.txt
python3 tools/validate_contract.py
python3 tools/validate_test_specs.py
python3 tools/build_reading_copy.py
python3 tools/check_package.py
```

第一份报告在 `VALIDATION_REPORT.json`；新增测试规格报告在 `examples/tests/SPEC_VALIDATION_REPORT.json`；包结构检查在 `PACKAGE_VALIDATION_REPORT.json`。这三份报告记录设计包检查。引擎用例、跨平台截图和性能样本另记入[实施进展](docs/progress.md)。

## 测试方案的主要决定

- CPU 核心、GPU 离屏、原生窗口分层，能力缺失明确 blocked。
- 参考算法与独立解析期望检查优化；两种表现比较语义，不要求图像相同。
- render_profile 表示画质，execution_path 表示算法；比较优化时画质保持一致。
- tick、seed、输入与资源版本固定；完成屏障替代猜测 sleep。
- 截图和状态绑定同一 frame；颜色空间、读回行对齐、资源代数都有检查。
- 改动按影响选择足够回归；发布再补齐真机、IME、性能与稳定性。
- 失败保存可重放 bundle；基线候选与批准分开，不能把新截图自动当真值。
- 测试自身有负控制，确保错误确实能让 gate 失败。

## 示例与实现的边界

原始 `examples/tests` 保留 frozen fixture 及 planned 状态。可执行用例位于 `tests/runtime/suites`。测试从所属测试项目的根目录运行。使用离线开发包自带的样例时，可以进入包内的 `share/agf` 后执行 `../../agf test run --suite tests/runtime/suites/01-cpu-replay.json --out /tmp/agf-replay --json`。命令输出 `agf-tool/0.1` 结果，完整 `agf-test/0.1` 报告写入输出目录的 `run.json`。开发 CLI 构建时启用 `gpu-tests` 并使用 `crates/agf-testkit/requirements.txt` 中的 Python 依赖。`examples/archive-room` 含公共模型、Tiled 地图、来源和许可。

边镇通过本地 RCL 宿主接入 AGF，独立的 Python 和 Rust 示例走 HTTP/SSE。各条接入路径的实际覆盖记录在[实施进展](docs/progress.md)。

### Android 有线实测

安卓测试包使用 arm64 原生客户端，内置档案室内容。构建需 Android SDK 35、Build Tools 35.0.0、NDK 28.2.13676358、JDK 17 和 Rust 的 `aarch64-linux-android` 目标。设置 `ANDROID_SDK_ROOT`、`JAVA_HOME` 后运行以下命令。将 `SERIAL` 替换为 `adb devices -l` 列出的有线设备，选用单独的测试签名文件和新的输出目录。

```sh
python3 tools/build_android_test.py --project examples/archive-room/project.agf.json --keystore /path/to/agf-debug.p12 --out /tmp/agf-usb.apk
python3 tests/android/usb_player.py --serial SERIAL --apk /tmp/agf-usb.apk --out /tmp/agf-usb-run
python3 tests/android/gpu.py --serial SERIAL --out /tmp/agf-android-gpu
```

测试通过 USB 映射临时端口连接独立示例后端。输出含 2D 和 3D 的实际按钮、目标、动作回执、GPU 读回及前台系统截图。离线时可从平板上的「AGF 渲染验收」直接启动。GPU 用例在同一台设备上独立运行，覆盖实际像素、深度、纹理过滤、雾、阴影、设备丢失及资源重建。

### 桌面验收

Windows 实机输入测试使用已登录的桌面、已配置的微软拼音和独立示例后端。在工程根目录运行，使用已安装 Pillow 的 Python，传入同一构建的玩家程序。脚本只在测试窗口处于前台时发键，依次保存候选窗、提交和恢复后的图像，以及后端实收文本。

```powershell
python tests/windows/ime_player.py --player C:/AGF/player/agf-client.exe --project examples/archive-room/project.agf.json --out reports/windows-ime
```

Linux 的 X11 窗口使用 Vulkan、X11 键盘运行库及可连接的 X 服务。Ubuntu 上的运行库包含 `libxkbcommon-x11-0` 与 `libxcb-xkb1`。使用 Xvfb 可复现虚拟桌面的原生窗口与输入用例，报告同时记录实际 Vulkan 适配器。

首次启动的独立测试使用生产窗口、真实 cook 和新的项目目录。报告分别记录首次 cook、几何与显示管线创建、场景上传准备，以及从启动到应用调用呈现的时长。系统文件和显卡驱动缓存保留。

```sh
python3 tests/bench/startup.py --cli /path/to/agf --player /path/to/agf-client --project examples/archive-room/project.agf.json --out reports/startup
```

修改分章/Schema/示例后重新运行相关校验和阅读版生成。不要手工同时维护 AGF_FULL_SPEC.md 和 docs 下同一段文字。
