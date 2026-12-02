# AGF 自研版实施约束

本文件服务于本包的实现工作。用户的明确指示优先；不得为了机械遵守某个流程而反复要求已获授权的确认。

## 产品

Rust + wgpu + WGSL 自研原生 2D/3D 游戏表现层；winit 管窗口，egui 管原生玩家 UI。不要引入 Bevy、Godot 或其他完整游戏引擎。外部后端拥有规则、权限、存档和可见事实。TRPG 自由文本必须原样发送，不用菜单或关键词规则替代。

设计 v0.2；wire `agf/0.1`、content `agf-content/0.1`、test `agf-test/0.1`。版本轴不能机械全部升级。生产为 protocol/core/assets/render/client/cli 六个 crate，开发测试另有 agf-testkit。core 不依赖窗口、网络等待或 GPU。

## 开始与完成

阅读 CODEX_START.md 和相关规范。按 06 的 M0–M6 建立可运行增量，每步都保留实际执行证据。当前包只有规格、Schema、示例与 Python 合同校验，没有实现好的引擎；不要把例子的 expected 当实测 actual。

先冻结合同与建立最小测试 runner，再扩展被测能力。一个工作块交付实现、覆盖当前风险的测试、执行命令与证据；未执行项目明确 not_run/blocked。GPU 缺失时继续 CPU 工作，不画替代图、不写假设备、不将缺失能力标 passed。

## 界面（rge-ui）

做或改任何界面（`.ui.luau` 首选，`.ui.json` 也可）前先读 `docs/agents/skills/rge-ui-design/SKILL.md`：用 UI Kit 的主题、原型和组件（`kit.Panel{...}` / `"use": "Panel"`；缺组件用 `kit.define` 在 Luau 里加，不改 Rust），不手写颜色/像素/字号；交付前用 `rge-ui-preview --review` 自查，分数 ≥ 90 且无 error。设计说明在 `docs/handoff/ui/UI_DESIGN_v1.md` 和 `UI_DESIGN_v2.md`（简报、图标、行式列表、反 AI 味规则）。

## 必须保持的边界

- 不把 GPU handle、实例下标或 shader 参数塞进后端 wire。
- UI/相机/选择立即本地响应，后端事实只由有效快照和原子 patch 改变。
- HTTP POST + SSE 是首版唯一正式进程外路线；协议中所有 Ready 路径等待新的 live sync_complete。
- command_id 重试复用；不能对未知结果自动换新 ID 重做行动。
- 同一绘制路径用于玩家窗口和离屏 capture；同一输入路径用于玩家事件与测试注入。
- 固定seed/tick/viewport只保证规定范围的复现，不声称跨 GPU 像素完全相同。
- 优化对照使用相同画质；render_profile 与 execution_path 分开记录。
- 底层 bug 修复不能靠删除断言、扩大视觉遮罩或自动接受新 baseline 通过。
- 有意改变视觉结果时提交可审查 baseline proposal，写明原因与影响；按已有授权完成审查流程，不能伪造审查记录。
- 文档/Schema/代码冲突要定位并最小修正，不悄悄改变合同迎合实现。
- 实际 TRPG 接入必须读取真实仓库，不能猜其 DTO、函数或持久化语义。

## 验证

先运行当前变更需要的合同/CPU/图形套件。达到覆盖当前风险所需证据后停止不必要扩测；发布按 06/09 的完整平台门禁。影响未知、shader ABI、依赖锁等共享变动扩大验证。不要用连续重跑直到成功掩盖 flaky。

`agf test ...` 是待实现命令。现有可运行脚本在 tools/ 下，分别校验协议/内容和新增测试规格；它们不运行 GPU，不证明真实后端连接。生成的报告必须保持这一边界。

## Build outputs

规则来自负责人（2026-11-25）：编译产物不许越积越多，每次构建后旧的要删。只管 cargo 产物；源码、工作树、未提交改动、渲染图、records/证据、日志、资产包、Tripo 输出、secrets、music 一律不动。

- **构建机上每个工作树一个 target 目录，由包装脚本设置。** leehowpc 是 `E:\rge\targets\<name>`（`lpc-run.sh`）；Mac 不再构建，例外时经 `logs/build-sem.sh`，它把 target 设为 `code2-support/rge/build/targets/<工作树>-<路径哈希>`。不要让多个工作树共用一个 target：cargo 1.100 按相对路径给工作区 crate 算哈希，另一个分支的 agf-core 等会被当作新鲜产物复用。
- **worker 与 agy 工单绝不自己设 `CARGO_TARGET_DIR` 或 `--target-dir`**，也不在工作树里留 `target/` 构建；`lpc-run.sh` 拒绝这类命令，`build-sem.sh` 覆盖它。
- **每次构建成功后清扫**（构建槽仍持有时）：本工作树 target 中超过窗口未用的单元（`<profile>/build/<pkg>/<hash>`）和 incremental 目录删掉，不删刚结束那次构建用到的；没有单元的 profile（多半是用不到的 debug）整个删掉；然后按上限从最旧的删。闲置超过一天的 target 整个删掉。目录只有在含 `CACHEDIR.TAG` 或 `.rustc_info.json`、位于我们自己的根下且没有 cargo 在用时才会被动。
- **上限**：leehowpc 合计 60 GB、单个 target 10 GB、窗口 6 小时；Mac 合计 10 GB、单个 4 GB。PC 没有编译缓存（sccache 不在离线可用范围）；Mac 上的 sccache 不供 rge 使用。
- 脚本：`code2-support/rge/logs/lpc-hygiene.ps1`（PC）、`logs/rge-hygiene.sh`（Mac，默认 dry run，`--apply` 执行）；清单和尺寸写在 `logs/hygiene/`。`lpc-status.sh` 显示两台机器的构建产物大小。
- **冻结的对照二进制**（target 外复制出来做前后对照的 agf）必须登记在 `code2-support/rge/logs/hygiene/frozen-binaries.tsv`（路径 → 车道分支）；车道合并或分支删除后 7 天由清扫删除，未登记的会被报出。
- **agf 的 `target/world-cache`** 可再生，不算编译产物但计入上限：leehowpc 合计 3 GB、Mac 1 GB，从最旧的删，不动本次作业的工作树和 2 小时内写过的。
- Mac 上资产与 Tripo 脚本要用的 agf 放在 `code2-support/rge/bin/agf`（另有 `bin/asset-import`），不要为此保留 target 目录。

## 修改与记录

分章文档是唯一维护源，AGF_FULL_SPEC.md 是生成物。改章后重建阅读版。标准验证阈值集中在 06/09/10，不在 README 复制另一套。进展写 docs/progress.md，包含任务、实现状态、执行记录、剩余阻断与下一步。
