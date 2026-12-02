# Codex 实施入口：AGF 自研版 v0.2

## 任务目标

根据本包实现 Rust 原生 2D/3D 策略与 RPG 通用表现层。自主研发 wgpu renderer，完整后端协议与 Agent 工具。重点让测试快速定位问题：纯 CPU 核心、真实 GPU 离屏、原生窗口三条验证路径共用产品代码。不要重新回到完整游戏引擎方案。

当前工程已有可运行的 Rust 客户端、独立示例后端和边镇本地宿主接线。续做先读[完整交付执行规格](SPEC.md)和[现有证据](docs/progress.md)，从当前未完成项继续。下面的首轮搭建步骤供空工作区使用。

## 阅读顺序

1. AGENTS.md 与 docs/01-product.md，理解产品边界与 PR-01 至 PR-42。
2. docs/02-architecture.md，固定六生产 crate、状态所有权、版本轴和主循环。
3. docs/03-protocol.md、两份既有 Schema 与 examples/valid，先落实消息状态机。
4. docs/09-testing.md 与 docs/10-test-contracts.md，理解判定来源、执行模式、测试格式和证据。
5. docs/08-renderer.md，理解自研 GPU 管线、资源、色彩、参考/优化路径和 readback。
6. docs/04-render-assets.md 与 docs/05-agent-tooling.md，理解内容、导入、交互和 CLI。
7. docs/06-implementation.md 按 M0–M6 交付；docs/07-decisions-sources.md 核实依赖和来源。

## 从第一块工作开始

先运行本包的两个 Python 校验脚本，确认合同资料可读取。随后创建 workspace 与依赖锁定记录；不要一次创建大量未接线模块。M0 的首批成果为：纯 CPU DTO/校验入口、测试 runner 报告格式、能力诊断、最小 wgpu/egui probe、可重复的读回测试计划和实际执行记录。

建立最小 runnable slice 后再推进协议 reducer、参考离屏 renderer、2D 闭环、3D/资产、Agent 工具和跨平台发布。具体依赖与完成条件按 06，不把“能打开窗口”“只画三角形”写成项目完成。

建议初次指令：

> 请阅读本包 AGENTS.md、CODEX_START.md 及对应规范，按 docs/06-implementation.md 从 M0 开始实施。采用 Rust + wgpu 自研 renderer，不引入完整游戏引擎。先建立合同验证、可控时钟、能力报告与最小测试 runner，再实现第一条垂直路径。每个工作块运行风险相关测试并报告证据；缺 GPU 或目标平台时继续能完成的工作，将对应验收标为 blocked/not_run。保持 wire/content 0.1 与自由文本输入语义。不要只生成骨架或把预期结果作为实测结果。

## 固定技术路线

- Rust 2024 edition。M0 联合验证 wgpu 30.0.2、egui 系列 0.37.0、winit 0.30.13 候选，成功解析构建后锁定实际工具链与依赖；必要补丁调整记录理由。
- `agf-render` 自行实现 GPU 资源、pass、2D/3D、材质、动画、capture；egui 使用同一 Device。
- `agf-core` 无 GPU；`agf-assets` 纯 CPU 导入/cook；network 在 client 模块。
- 文档 v0.2 不改变 `agf/0.1`、`agf-content/0.1`；新增 `agf-test/0.1`。
- `reference_v1`/`standard_v1` 是画质，`reference`/`optimized` 是算法路径，不能混作同一枚举。
- native 游戏窗口和 UI 必须存在；无需场景编辑器；不要采用 WebView/HTML 代替原生实现。

## 每个 AI 工作块

先写清要改变的可观察行为、相关合同和一个会失败的验收点；实现后用对应层级验证。不是所有小改动都写新测试：已有测试足以覆盖时复用，新的复杂或高影响行为要补有意义的 oracle。

保持一个可重复失败的案例直到修复。失败报告必须指出最早不一致的层级、复现命令和实际原因。若失败源于规范缺口，先明确修订，不同时放松实现和测试。不要将所有问题归为“GPU 不稳定”。

提交实施证据：task_id、版本、运行环境、commands、assertions、artifacts、limitations。区分代码已实现和已验证；保留失败/重跑次数。无需每步向用户重复申请已授权的普通修改与验证。

## 必须保护的测试事实

- 对 renderer 的测试必须产生实际 GPU 提交与读回；CPU/Schema 校验、noop 和静态 PNG 不能冒充。
- 输入测试通过实际 UI 布局和拾取路径；直接改 selection 或发命令只能是低层单元测试。
- 自动发送中文字符串不证明 OS IME；目标平台需要真实输入法与 DPI/窗口 smoke。
- 所有必需用例通过才可聚合 passed。能力不足不自动 skip 后通过发布 gate。
- 参考实现用于小场景正确性，不要求维护第二套完整引擎；优化路径有意改变画质时另建基线。
- 候选 baseline、测试规格示例与预期结果不能被当作已审查基线或实测报告。

## 交付终点

2D/3D 同一逻辑场景、独立 Rust/Python 后端、鼠标和自由文字、完整资产工作流与自动测试工具形成闭环。真实 TRPG 集成按 IN 用例单独报告；没有仓库就注明未完成。发布需具备目标系统实际证据和锁定负载的性能报告，详见 06/09。最后汇报改了什么、为何、如何验证、哪些平台或行为仍未验证。
