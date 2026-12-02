# AGF 实施进展

## 2026-11-29 · FX-RIVER B 隔离普通水面

- 普通水面恢复基座的顶点/索引摘要和 32 字节 GPU 布局；河道单独上传与绘制，保留原透明绘制顺序以及有、无方向提示两种模式。普通水面的 WGSL 段及沿入口找到的 53 个函数和 `3d10942f` 静态一致；分块地形继续用原法线，非河岸保留原湿地变暗常数。
- 分立河面仍纳入出景统计、Blender 导出及摘要正控；仅修改 `bundle.stats.scatter.river_stones` 不应改变驻留摘要，新增生产状态接口回归。两份河道样例继续参加 [B 摘要门禁](research/fx-river/slice-b.md)。
- 源码、清单与 Rust 语法检查已完成。leehowpc 作业 009 的 `dev-opt` 构建在干净的 `b17526f8` 上退出 0（Cargo 2 分 27 秒）。010 的河道库过滤在干净的 `47279405` 上 17 通过、0 失败；011 的驻留集成测试在干净的 `7556f6ad` 上 2 通过、0 失败。三份 desk 回执均因实际提交不是请求的 `560e8dbd` 判为失败，不能当作指定提交验收。[回执与原始证据](research/fx-river/slice-b.md#复验-010leehowpc--windows回执提交不匹配)。跨提交 OFF/ON 摘要、8 机位 + 4 构图的首轮 0 px 及冷热图形实测仍未运行；待 S5B 合入、desk 同步本车道并锁定候选快照后复验。

## 2026-11-28 · FX-RIVER B 河道阶段移植

- 在 WBC S5B 候选 `3d10942f` 上按职责提取纯 CPU 河道阶段，接入地形、河面、湿度与河石；未带 A 和 D1 atlas 查找。加入河道字段热编辑分级、驻留冷/热等价和 OFF 摘要布局回归。[移植边界和门禁](research/fx-river/slice-b.md)。
- leehowpc 在 `d7645e6a` 上通过 001 构建、002 两阶段测试（15 通过、1 忽略）和 003 过滤测试（16 通过，含 Naga）。004 驻留回归通过，字段分级测试在 Schema 解析时失败；测试夹具改为删除可选属性，006 由 runner 在新提交上复验。固定基线的跨提交摘要与像素门禁尚未运行，等 refactor 审查；WBC 合入 realism-2 后由 desk 合并到车道并复验。
- 005 严格 Clippy 在河面绕序测试的三元索引分组处失败；改用定长分组并检查无剩余索引，不改生产代码。006 的字段分级和驻留测试在 leehowpc 上均通过，但快照含两项未提交 WGSL 改动。007 的严格 Clippy 在 `7335429b` 退出 0，008 的绕序测试在 `b17526f8` 通过 1 项；两项实际提交均不是请求的 `a9b10211`，desk 回执均为失败，不能计作指定提交的通过。[PC 回执与日志哈希](research/fx-river/slice-b.md)。

## 2026-11-29 — foliage-light 引擎切片（INTEG 候选）

- 从 `5fabb096` 按代码块移植默认关闭的树叶透射与冠层补光；仅调该字段时热更 uniform，不重建树。保留稳定覆盖的显式 sample mask，独立延迟创建 VBAO ON/OFF 照明变体。默认 shader 保持原字节。
- 移植、计数器、测试、文档分别交接。测试保留主线 VBAO 三个回归，增加原始默认 shader 字节源校验、生产 impostor mask 和三开关组合。门禁、输出和尚未执行的项目见 [切片说明](research/foliage-light/integ-slice.md) 和 desk 报告；无本机构建、GPU 或发布通过声明。

## 2026-11-29 · Showcase S07：同步 `realism-2 81f81740`

- 保留 S07 已接线的显式 AgX look 和上游已接线的软阴影；S01 诊断仅保留三个待 S05 接线的阴影字段。保留双方进展记录及已自动合并的诊断 fixture，不修改世界或像素基线。
- 合并前候选 `86e9e29d` 的 leehowpc 005 重排作业已收齐：8 组、14 通过／0 失败／0 忽略，末组作业 `20261129-070559-28860-showcase-s07-7b2d0e` 退出 0。该回执不覆盖合并后的源码。
- 合并提交由 runner 发布；leehowpc `dev-opt` 构建及定向测试待 007–009 回执。代码解冲突待 desk 与 refactor 审查；正式 DX12 八机位、INTEG 及逐世界摘要门禁由 desk 在同一发布提交上执行。

## 2026-11-28 · Showcase S07：AgX 显式 look 候选

- 分 hunk 接入 Filament AgX、CPU 镜像、WGSL uniform/SDR 缓存、世界 uniform 热更和镜头证据。既有世界未开启新路径，旧 AgX、ACES、镜头曝光/LUT、S05 阴影保留；[切片账本与差分](research/showcase-world/slices/S07.md)。
- 本地静态检查了 18 个继承解析后的世界与 9 个 look 合同用例。leehowpc `001` 构建、`002` 定向库测试、`003` GPU resident 对照仅备好提交后模板；未取得 PC 结果。待 refactor 审查，正式八机位 0 px 未跑。
- 2026-11-29 审查补件：补全 Filament 三组 CDL 预设的固定版本、源文件及许可证归属，并逐项记录 S01 fixture 的五个删除项；未改实现或基线。已准备审查补件提交后的 leehowpc 复验 `004–006`，正式八机位 0 px 门禁仍由 desk 执行。

## 2026-11-29 · Showcase D1：移除生成的铁匠铺试验网格

- 移除网格及仅登记该网格的试验库清单；保留独立的厨房烟囱参数，不改资产 allowlist。未发现世界引用。静态核对确认 D1 相对资产锁基座不再带入这组文件。
- 未新增 PC 作业；旧候选的 Windows 构建和定向测试结果不代表新候选。D1 由 Desk 在 ASSET-LOCK-INTEG 独立切片完成后排队验收。

## 2026-11-28 · Showcase S03：世界模型库与落件移植

- 按 S03 账本接入每世界的有序模型库、哈希锁和热更、prop/prop_lines、显式构图资产、坡面底部采样与 footings、world-ground；生产世界未变。见[源 hunk 对照与残差](research/showcase-world/slices/S03.md)及[审查差量](research/showcase-world/slices/S03.diff)。
- leehowpc `dev-opt` 在修复提交 `0659d06a` 完成四 crate 构建、13 项定向库测试和 2 项 CLI 测试，均通过；[复验记录](research/showcase-world/slices/S03.md#122125--windows-修复后复验008010)。该批没有 GPU 或像素结果；S02→S03 顺序集成、17 个旧世界完整摘要比对和正式 INTEG 门禁仍待 desk。

## 2026-11-29 · Showcase D1：PC 构建与定向资产测试通过

- leehowpc / Windows 11 对 `c877675b` 的 `dev-opt` 客户端和 CLI 构建（001）成功。002 未启动；替代请求 003 全部八组退出 0，48 个不同用例通过，0 失败、0 忽略。[实测命令、作业 ID 和凭据哈希](research/showcase-world/slices/D1-validation.md)。
- 本轮仅收集构建和 CPU 测试证据，未验证生产重建、私包渲染或像素。资产锁正式合入后，由 desk 同步车道并在实际合并 SHA 上复验；生产建筑仍等待 S02 和 D3。

## 2026-11-28 · Showcase D1：资产输入移植，等候 PC 验证

- 移植外堡门楼/布局快照、标准城堡石的 PBR 比例、栅栏配方、林线与草地锁、烟囱样件；新版城堡与 compound 输入保持 Showcase 专用路径，不引入目录扫描或改动引擎。见[文件账本与验证边界](research/showcase-world/slices/D1.md)。
- 静态数据、资产哈希和 S02 候选 Schema 核对完成。leehowpc dev-opt 构建与定向资产测试等候提交后作业 001–002；生产建筑运行、私包渲染、合并后门禁未验证。
## 2026-11-29 · BEVY-SMAA-INTEG：同步 `realism-2 81f81740` 后定向验证

- 合并候选 `1883af48` 的 leehowpc `dev-opt` 双 crate 构建、7 项定向库测试、1 项 DX12 GPU 回归均通过。直接绘制及 UI 视口各自 Off→High→Off 相对冷启 Off 均为 0→218→0 个差异像素。见[实测命令、作业 ID 和凭据哈希](research/bevy-smaa/084941-wait-resolved.md)。
- 待 desk 执行正式 INTEG 门禁与合并冲突审阅后方可快进；Vulkan 待验证。未改引擎或正式基线。

## 2026-11-28 · BEVY-SMAA-INTEG：独立移植候选

- 在 `441fcc97` 上移植默认关闭的 SMAA 1x（不合并旧 Showcase 引擎，不变更 Cargo 依赖或既有世界）；提交清单、依赖核查、验证请求与评审差异见[移植记录](research/bevy-smaa/integ-port.md)。
- 候选 `96795504` 的 leehowpc `dev-opt` 构建通过，7 个定向过滤器共 15 个不同测试通过、0 失败、0 忽略。见[作业与凭据哈希](research/bevy-smaa/193901-autocollect.md)。正式 DX12 八机位无损零差、Vulkan 及启用效果仍未验证。先由 refactor 审阅，再由 desk 执行 INTEG 门禁。
- 已落实四项评审修订：补齐 [SMAA 来源、MIT notice 与 KTX2 复现步骤](../THIRD_PARTY.md)，两张 LUT 解码后与入库文件逐字节一致；冷编译接入 ARCH-VK 缓存，原生 UI 视口仅在开启 SMAA 时加 `COPY_SRC`；新增直接绘制和 UI 视口两条路径的常驻 Off→High→Off GPU 比特级回归。新候选的 leehowpc `dev-opt` 构建、定向库测试和回归由 desk 请求 003–005 验证；此前的 001–002 不覆盖这些修订。正式门禁由 desk 执行，不需第二次评审。
- 评审修订候选 `60c36516` 的回件 003–005 已核验：CLI 构建通过，7 项定向库测试及 1 项 DX12 GPU 回归通过。直接绘制和 UI 视口相对全新默认 Off 均为 Off→High→Off = 0→218→0 个差异像素。见[作业、计数和凭据哈希](research/bevy-smaa/022734-wait-resolved.md)。正式 INTEG 门禁和 Vulkan 待执行。
## 2026-11-29 · Hero look-at：007h 独立诊断

- 新增[诊断世界、轨迹来源和测试口径](research/renders/hero-lookat-integ/README.md)：固定正面三分之四机位，输入直接来自 007h 归档龙头世界坐标。保留原 B 构图与生产路径；默认不执行取证测试。世界 JSON Schema 静态验证和两套归档坐标对照已完成；候选 `c08835f7` 的 desk 作业 009 在 leehowpc／DX12 通过两项定向测试，ON/OFF 各采集 192 帧；头／眼代理对目标最大误差 9.903°（门槛 15°），未触限，八张抽帧已逐张目检。见[实测、同帧对照与哈希](research/renders/hero-lookat-integ/009-c08835f7/README.md)。待协调员云审；正式默认关闭门禁及 Vulkan 不由本次作业覆盖。

- 候选 `6e09f109` 的 desk 作业 010（leehowpc／DX12／`dev-opt`）通过三项定向测试。诊断世界复用画外程序化目标、不再加载专用标记模型；ON/OFF 各 192 帧，八张抽帧目检主体完整。独立绑定姿势限位 sweep 的实测头部 yaw 峰值 59.999943°，跨 ±180° 背后接缝未反转，最终回正。眼列仍是头部方向代理，未独立验证眼动。见[实测、逐帧数据、同帧对照与哈希](research/renders/hero-lookat-integ/010-6e09f109/README.md)。正式门禁须由 desk 对包含本归档的已推送确切提交首次执行；本次作业不覆盖 FF 或 Vulkan。

## 2026-11-28 · Hero look-at：INTEG 独立移植候选

- 仅将 `c91aaf3a` 相对 `9661a53b` 的六文件实现、测试和 Schema 增量移植到 `441fcc97`；未合入 showcase-engine。源补丁反向应用后的六文件与基线逐字节一致。见[移植说明](research/hero-lookat/integ-port.md)和[审查差分](research/hero-lookat/integ-port.diff)。
- 候选 `2a321e79` 的 leehowpc `dev-opt` 构建（001）和定向库测试（002）均退出 0；`look` 筛选合计 16 通过、0 失败、1 忽略。见[实测命令、作业和凭据哈希](research/hero-lookat/integ-port-validation.md)。新字段默认缺省；旧玩法共用求解器的行为兼容性待 refactor 核查，正式默认关闭八机位像素门禁仍待 desk。

- Refactor 条件已落实：注视角按三种查询顺序比对 bit、拒绝目标环且采样不含 look-at 的目标骨动画、补齐范围校验、独立分类并重建驻留 LookAt。见[合同、测试和门禁机位清单](research/hero-lookat/integ-refactor-conditions.md)。候选 `519b919f` 的 PC 构建 003 通过，三库测试 004 为 450 通过、19 失败、9 忽略；18 个失败名称在既有清单内，新增驻留往返用例在冷加载后找不到主角（fixture 的 GLB 引用了外部贴图），尚未验证热重载。见[实测结果、失败边界和凭据哈希](research/hero-lookat/integ-refactor-validation.md)。先修复 fixture 并用 PC 复验，随后才执行默认关闭 digest/八机位零差与启用镜头审片。
- 驻留回归在临时目录内生成自包含的 Knight GLB：将原 PNG 放入 BIN 块，保留原蒙皮、骨骼和动画，不改生产加载规则或资源。缺少主角、目标或求解器时附世界诊断；原 A→B→A 场景摘要、角度和骨骼矩阵断言保留。候选 `c4c356e4` 的 leehowpc 定向复验 005 为 1 通过，三库复验 006 为 451 通过、18 失败、9 忽略（退出 101）；驻留往返两次均通过，三库失败逐名比对基线新增 0。见[复验记录与凭据哈希](research/hero-lookat/integ-resident-recheck.md)。默认关闭 digest、八机位零像素差及 007h 启用审片移交 desk，尚未执行。

- 合并 `realism-2 81f81740` 后，候选 `0a44ec22` 的 leehowpc `dev-opt` 构建 007 通过；三库 008 为 465 通过、18 失败、12 忽略（退出 101），逐名比对 `ac13bff1` 清单无新增失败，注视驻留往返用例明确通过。见[合并候选回执与凭据哈希](research/hero-lookat/integ-merge-validation.md)。该候选的默认关闭 digest、DX12/release 八机位零像素差和 007h 启用审片均待 desk，旧基座结果不沿用。
## 2026-11-29 · ENG-PERCH R8：无资产移植切片

- 移植独立动作烘焙、刚性两骨 IK、默认关闭的飞行叠加和隔离审阅样例；冻结 007h B 相机并校验外部主堡模型库。原始模型空间支撑点只经过一次逆摆位变换，动作后只解承重腿。
- leehowpc / Windows 11，`dev-opt`：拆分缺失的 trait 导入修复后，干净候选 `d7a04f88` 的 007–009 全部退出 0。CLI 构建通过；`perch` 为 client 1 / core 22 项通过，`two_bone_ik` 为 client 0 项匹配 / core 6 项通过（两组不相加）；client 的 `review` 测试仅编译。
- 181 个合成可达样本最大支撑脚接触误差 **0.009 mm**（门槛 1 mm）；两个不可达样本的最大额外根骨位移按日志精度为 **0.000000 m**。这不等于实景帽石或 007h B 镜头验收。累计引擎补丁已从 `81f81740` 生成并反向检查，待 refactor 审查；未渲染、未运行正式八机位像素门禁、未合并。[作业与哈希](research/eng-perch/integ-r8.md#拆分修复后复验) · [重现累计引擎审查补丁](research/eng-perch/integ-r8.md#重现累计引擎审查补丁)
- 条件 4：B 镜头审阅预检对缺失的主堡模型文件给出明确路径和缺失诊断，保留 SHA-256 不符错误，不回退。leehowpc 在同一干净候选 `2d9f5dd4` 上完成 010（启用 `review`，编译出新增测试目标）和 011（缺文件、SHA-256 不符两个定向用例各通过一次，0 失败）；两项均退出 0，未使用真实模型库或 GPU。[作业与哈希](research/eng-perch/integ-r8.md#条件-4审阅模型库文件缺失或-sha-256-不符时明确失败)
- 条件 2：独立 Actor Motion Schema 补齐可选 `perch_actions`，新增 Schema 和 Rust DTO 对照测试；合并后的 leehowpc 定向回归与 CLI 构建待回执。[合同说明](research/eng-perch/integ-r8.md#条件-2独立-actor-motion-schema-支持-perch_actions)
## 2026-11-29 · WBC-S5B 同步 realism-2 `5fabb096`

- 仅手动合并本进展文档，保留 WBC-S5B、VBAO 和 eng-rock × VBAO 的交接记录；源码、测试和 Schema 沿用 Git 自动合并结果，未修改正式像素基线。
- leehowpc 的 `dev-opt` 构建、六阶段 crate 测试及散布规则往返回归（WBC-S5B/019–021）待 runner 推送合并提交后派发。此前 016–018 的通过结果仅适用于 `5425b63b`，不替代本次验证或 INTEG 门禁。

## 2026-11-29 · WBC-S5B 同步 realism-2 `81f81740`

- 仅手动解决本进展文档冲突，保留 WBC-S5B 和软阴影两侧历史；M3T、软阴影和稳定植被的源码与测试沿用自动合并结果，未改正式像素基线。
- leehowpc 的 `dev-opt` 构建、六阶段 crate 测试和 GPU 散布规则往返回归（WBC-S5B/016–018）待 runner 推送合并提交后派发。目前没有本提交的运行回执；旧回执不替代本轮构建、D6、世界摘要或 INTEG 门禁。

## 2026-11-28 · WBC-S5B 回收 GPU Scatter S2 合并后验证

- leehowpc 的 013（client / CLI 构建，Cargo 1 分 28 秒）和 015（散布规则往返，1 通过、185 筛除）均在 `0c2852b2` 退出 0。014 的六 crate 测试在后续文档提交 `46506bd7` 上退出 0（28 通过、0 失败、1 忽略），desk 因提交身份不符判为 failed。[命令、作业与凭据](research/wbc/s5b-move-report.md#wbc-s5b--gpu-scatter-s2-合并后回收013015)。
- 指定候选仍缺六 crate 的有效回执，未进入 INTEG 等待。三项均为 CPU 作业，无渲染产物。

## 2026-11-28 · WBC-S5B 回收旧配对的 D6 与世界摘要

- leehowpc 的严格 Clippy（D6）在 `88a9c2a4` 退出 0；以 `cf24cd2a` 为基线复核全部 18 个世界，总体摘要 18/18 相同，0 错误。[命令、作业、逐世界摘要与凭据](research/wbc/s5b-move-report.md#wbc-s5b--合并-gpu-scatter-s2-前的-d6-与世界摘要)。
- 这是 GPU Scatter S2 合并前的证据，不替代 `0c2852b2` 的 D6、摘要、像素或性能门禁；新合并提交的 013–015 由 runner 单独回收。

## 2026-11-28 · WBC-S5B 同步 GPU Scatter S2 基座

- 合入基座 `441fcc97`，仅解决本进展文档的冲突，保留双方记录；自动合并的源码和测试未手改。
- leehowpc 对本次合并提交的 `dev-opt` 构建、六阶段 crate 测试和散布规则往返回归（WBC-S5B/013–015）待 runner 推送后派发。此前回执仅适用于各自的提交，不作为本轮验证或 INTEG 放行证据。

## 2026-11-28 · WBC-S5B 同步 Showcase S01

- 合并基座 `cf24cd2a`。资产 CLI 保留 S01 的采购委托与兼容回退，也保留 WBC 的散布类型导入路径；两侧进展记录均保留。[合并审查](research/wbc-s5b/merge-review/cf24cd2a.md)。
- leehowpc 的 `dev-opt` 构建通过；六阶段 crate 测试 28 通过、1 忽略；GPU 散布规则往返回归 1 通过。010–012 均匹配合并提交 `6f865522`。旧配对的世界摘要回执退出 1，仅 4/18 世界能做双侧对照；新配对的摘要、D6 和八机位像素门禁仍待 desk 验证。见[命令、作业与凭据](research/wbc/s5b-move-report.md#wbc-s5b--showcase-s01-合并后回收010012)。

## 2026-11-28 · WBC-S5B 摘要候选编译回执

- leehowpc 上，固定候选 `71d4f0fe` 的 `world_build_determinism` 在 `dev-opt` 下编译成功，作业 `20261128-161209-81607-wbc-s5b-dig-64c9e7` 退出 0，Cargo 9 分 58 秒。基线 `abc0f7a2` 与候选的测试可执行文件均已由 Cargo 产物记录确认。Git 清单确认两侧各有相同的 18 个世界（7 个使用 `extends`）。[命令、作业与凭据](research/wbc/s5b-move-report.md#wbc-s5b--摘要候选编译回执)
- desk 已启动双侧摘要对照。车道回收等待超时，尚无对照退出码或世界结果，INTEG 准入仍待确认。

## 2026-11-28 · WBC-S5B D6 与摘要基线编译回执

- leehowpc 上，固定候选 `71d4f0fe` 的 D6（六 crate、全部 Cargo target、`-D warnings`）退出 0。基线 `abc0f7a2` 的 `world_build_determinism` 也已在 `dev-opt` 下编译成功（`--no-run`）。[命令、作业与凭据](research/wbc/s5b-move-report.md#wbc-s5b--d6-与当前摘要基线编译回执)。
- 尚未确认候选的摘要测试编译完成，未取得两侧 17 世界摘要对比、CPU 安静窗口水阶段计时或完整 INTEG 结果。007、009 的提交身份问题不受本次 D6 通过影响。

## 2026-11-28 · WBC-S5B 回收 007–009

- leehowpc / `dev-opt`：008 在指定提交 `71d4f0fe` 上通过（六 crate 共 28 通过、1 忽略）。007 构建和 009 新增往返回归在 `b53a8323` 上实际成功，但请求指定的是 `71d4f0fe`，两份 desk 回执均因提交不匹配被拒。两提交之间只有文档改动，不把两份回执补记为指定提交通过。[命令与原始凭据](research/wbc/s5b-move-report.md#wbc-s5b--gpu-散布验证回收007009)。
- 指定候选的 D6、17 世界摘要、水阶段计时和完整 INTEG 仍待 desk 结果。旧候选摘要编译退出 143，不能抵扣当前门禁。

## 2026-11-28 · WBC-S5B 旧基线摘要编译回执

- leehowpc 已编译旧基线 `cc8101c9` 的 `world_build_determinism`（`dev-opt --no-run`，退出 0）；见[回执明细](research/wbc/s5b-move-report.md#世界摘要旧基线编译回执)。本回执不含任何世界的摘要。
- 当前候选 `71d4f0fe` 的 007–009 尚无最终回执。INTEG 要求另做 `abc0f7a2` ↔ `71d4f0fe` 的 17 世界对照，不能用旧基线或旧候选结果替代。

## 2026-11-28 · WBC-S5B GPU 散布规则往返回归

- 在获批候选 `e1ba70eb` 上新增规则级 `gpu_scatter: true` 回归：加载最小世界、确认规则而非世界级配置启用 GPU 散布、序列化并重新解析规则、比对规则并再次验证启用结果。不改变生产行为。
- leehowpc 的 `dev-opt` 构建、六个阶段 crate 测试和新增测试由 desk 在新提交推送后运行（WBC-S5B/007–009）；本项未取得实测回执。D6、世界摘要、水阶段计时和完整 INTEG 仍由 desk 复验。

## 2026-11-28 · WBC-S5B 同步 GPU Scatter S1

- 解决合并 `abc0f7a2` 时的描述类型归属、草规则开关及地块接口冲突，保留 WBC 类型迁移和上游默认关闭的 GPU 草散布。见[双亲与引擎冲突差异](research/wbc-s5b/merge-review/abc0f7a2.md)。
- 已核对源码并解析四个 Rust 文件，未运行 leehowpc 构建、测试或渲染。此次跨 crate 的手工解决先交协调者和 refactor thread 审查；待放行后在合并提交上验证。上一候选的回执不能替代本次验证。

## 2026-11-28 · WBC s5b 重构审查条件

- 世界统计用顶层 `terrain_assembly_ms` 表示地形整段组装时间。补全高度网格索引与世界坐标插值的文档，并新增 [WBC CPU 世界摘要门禁](research/wbc/s5b-move-report.md#wbc-cpu-世界摘要门禁)。
- leehowpc 上的候选 `6fc8d9cd`：004 构建通过，005 阶段测试 28 通过 / 1 忽略，006 统计回归 1 通过。见[命令、作业 ID 和原始凭据哈希](research/wbc/s5b-move-report.md#wbc-s5b--条件验证回收004006)。
- 同候选的 [D6 六 crate 全目标 Clippy](research/wbc/s5b-move-report.md#d6-回执合并前候选) 已通过，只覆盖 `6fc8d9cd`。17 世界双提交摘要和 release 安静窗口水阶段计时尚无结果；不能判定 INTEG 准入，本轮无像素证据。

## 2026-11-28 · WBC s5b 兼容路径弃用

- [迁移与 Rust 兼容边界](research/wbc/s5b-deprecated-exports.md)：10 个纯兼容模块标记弃用；混合模块为可安全迁移的命名字段结构体和常量提供弃用入口。无法无损标记的枚举与函数保持重导出；场景加载、kit I/O、terrain/impostor 缓存和 recipe 仍归 assets。
- 根 workspace 调用切换到定义所在 crate；不改生成逻辑、阈值、shader、资产或覆盖率回滚。新增 agf-assets 的 wbc_compat 编译诊断和类型兼容测试。
- leehowpc 在干净候选 `14f5b4d2` 上完成 WBC-S5B/001–003 与 D6，四项均退出 0：client/CLI 构建通过，六 crate 单元测试 28 通过、1 忽略，兼容测试 6 通过，六 crate 全目标 Clippy（`-D warnings`）通过。[实测命令、作业 ID 与证据哈希](research/wbc/s5b-deprecated-exports.md#leehowpc-实测)。INTEG 门禁和合并仍由 desk 负责，未将本轮结果记为像素等价。

## 2026-11-28 · WBC s5b 移动审计

- [逐提交移动与合并审计](research/wbc/s5b-move-report.md)覆盖 `cc8101c9..a6adb524` 的 14 个历史引擎提交（其中一项覆盖率改动已回滚）、两次合并及未着色行分类。确认 terrain/kit 计时口径和部分 Rust API 已变，不作为纯移动或性能等价证据。
- 仅验证了 Git 差分与回滚 blob；本次未运行 Windows 构建、测试或 GPU。兼容路径弃用需单独提交，随后在同一候选上运行 dev-opt build、六 stage crate 测试和 D6 Clippy。

## 2026-11-28 · WBC Slice 5 同步 PACKFP `cc8101c9`

- 合并冲突仅在本进展文档；保留 WBC 与 PACKFP 两侧历史和实测记录，未手改引擎源码。[INTEG 审查清单](research/wbc/s5-integ.md) 继续保留 WBC 的 14 个独有非合并引擎提交及逐提交行数。
- 构建请求 `ARCH-M1-PACKFP/051` 待 runner 完成合并并推送后提交到 leehowpc（`dev-opt`）。D6 Clippy 也需在同一合并提交复跑；旧候选的构建、测试和 Clippy 不作为本轮通过证据。

## 2026-11-28 · WBC Slice 5 同步 realism-2 `d59df814`

- 合并解决保留独立 WBC kit 实现及上游旗布风摆输入，保留 WBC 地面类型及上游地形生成诊断。两侧进展记录已合并保留。
- leehowpc 047（构建）、048（六 crate 测试编译）及 D6 Clippy 在合并提交 `14f6a82f` 均因 kit 引用未依赖的 `agf_core::mesh::WindSway` 退出 101。修复提交 `1167080f` 改从定义所在的 `agf-geom` 导入；同一候选的 049 构建、050 六 crate 测试（29 通过、1 忽略）和独立 D6 Clippy 作业均退出 0。详见 [INTEG 审查清单](research/wbc/s5-integ.md)；refactor review 和集成门禁由 desk 在 PACKFP 后处理。

## 2026-11-28 · WBC Slice 5 D6 Clippy 修复

- leehowpc 在 `2491f7e3` 上运行六个阶段 crate 的 `cargo clippy --offline --locked … --all-targets -- -D warnings`，作业 `20261128-000422-66614-arch-m1-packfp-42d2c5` 退出 101：`agf-wb-impostor` 的同一个嵌套帧类型在两处触发 `clippy::type_complexity`。
- 两处改用私有 `RenderedFrame` 类型别名，不改变原元组或烘焙逻辑，不调整 lint。修复后尚未运行 Clippy；待 runner 推送修复提交后，由 desk 在 leehowpc 复跑同一命令。

## 2026-11-29 · ASSET-LOCK-INTEG：独立解析器候选

- 在 `81f81740` 上移植锁定包和贴花图集解析器，保留源版定向测试，不带入 Rivervale 内容策略。参见[切片说明](research/asset-lock/integ-slice.md)。
- leehowpc / `dev-opt`：干净候选 `268b55b8` 的 001–003 回执全部退出 0（客户端／CLI 构建通过，五组定向测试共 24 通过、0 失败）。六个未安装示例资产的文件校验为 `not_run`，无渲染输出；[作业与证据哈希](research/asset-lock/integ-slice.md#leehowpc-回执2026-11-29)。正式 INTEG 四门禁和适用的 digest 待协调员评审。

## 2026-11-29 · WEATHER-S11 — 合并 `realism-2 5fabb096` 与重名修复

- 消除 `crates/agf-render/src/weather.wgsl` 中 storage 变量 `weather_masks` 与函数 `fn weather_masks()` 的重名（改为 `weather_mask_stream`），保持 group 3 binding 1 只读 4 B/顶点遮罩流与基线 16 个顶点属性布局不变。
- 合并 `claude/realism-2@5fabb096`（含稳定植被 `FoliageOptions` / `fragment_stable` 与 VBAO `ColorPipelines` / `multibounce`）：默认 Models/Motion 管线、顶点布局与着色器字节保持与 `5fabb096` 逐字节一致；风化前向变体按 `[masked][kind][multibounce]` 惰性创建，同时遵守 `stable_foliage` 并校验默认与多反弹热/冷源码。
- 本次合并与修复尚未在 leehowpc 上编译或运行测试，不记为通过。待 leehowpc `dev-opt` 构建、渲染/资产/客户端定向测试及 S11 门禁执行后补记结果。

## 2026-11-29 · WEATHER-S11 — 修复属性预算与缓存比较

- leehowpc 在 `25b83ae9` 上的 004/007 因可选遮罩解构不全退出 101；005/006 因风化入口重复占用位置 14 退出 101（库测试 4 通过、2 失败；DX12 0 通过、5 失败）。
- 缓存比较补齐流的有无、长度和 RGBA 内容；仅有遮罩的风化前向入口按索引读独立 storage 流，继续使用基线 16 个顶点属性。GPU 回归改用跳过前缀的实际顶点索引，保留原蒙皮和像素断言。
- 008–011 使用与 004–007 相同的请求参数；已核对 leehowpc / Windows 11 / DX12 的 `dev-opt` 回执和执行记录，实际运行的提交均为 `1ef8707ab47827223d2941505210baf7424e0900`（树 `8f38b17b93c1f9fe6530e8924da9eb01f9af9796`）。

| 请求 | leehowpc job ID | 实测结果 |
| --- | --- | --- |
| 008 | `20261129-070317-64748-weather-s11-237414` | CLI 构建退出 0，Cargo 用时 59.55 s。 |
| 009 | `20261129-070317-64749-weather-s11-237414` | 渲染库筛选 4 通过、2 失败，退出 101。默认 Models 源字节对照通过；组合 shader 验证和风化冷热路径测试失败。 |
| 010 | `20261129-070317-64829-weather-s11-237414` | DX12 风化集成目标编译完成，实际执行 5 项，0 通过、5 失败，退出 101。 |
| 011 | `20261129-070317-64855-weather-s11-237414` / `20261129-073031-55321-weather-s11-237414` | 两阶段均退出 0：风化筛选资产库 10 通过、客户端 2 通过；风车筛选客户端 1 通过（资产库无匹配）。 |

- 009/010 的首条诊断均为 `redefinition of weather_masks`：[`weather.wgsl`](../crates/agf-render/src/weather.wgsl) 的 storage 变量与函数同名。010 在创建 shader 时失败，不是五个独立的像素断言失败。四单均无图像产物；默认关闭零像素、开启后的实景对照和 Vulkan 未运行。
- 后续：先消除 WGSL 重名，不改变绑定、位表、默认路径和断言；经 refactor 审阅后在修复提交重跑 009/010 的门，通过后由 desk 接合集成基线与 S03/S04/S06，再执行同主机像素对照和画面审阅。

## 2026-11-29 · WEATHER-S11 — 独立模型风化遮罩流

- 资产导入、烘焙、LOD 和风车分片保留独立 RGBA8 遮罩，不接触蒙皮权重；缓存比较及指纹仍检查遮罩。
- 默认 Models / motion shader 恢复为基线。风化材质首次绘制按是否有遮罩选择独立前向管线；无流时从顶点传入零，不分配占位缓冲。
- 增加基线源字节指纹及风化热/冷源验证、无流零值和 rig 蒙皮＋风化遮罩 GPU 用例。leehowpc `dev-opt` 构建及定向测试待 runner 推送后执行；合并 `81f81740`、refactor 审阅与同主机像素门禁尚未运行。详见 [S11](research/showcase-world/slices/S11.md)。

## 2026-11-29 · ENG-ROCK：同步 VBAO 基座 `5fabb096`（122700）

- 分块地形颜色绘制同时保留 `bedrock` 与 `multibounce`；普通和裁剪入口都使用独立的多重反弹变体。增强近场/裁剪管线仍按需创建，网格地形（含洞口回退）也保留两项选择。冷创建和热重建共用颜色管线工厂，未改材质位布局、预通道、阴影或 GI 的规则。
- 新增合成场景 GPU 回归：同一帧打开 bedrock 与 VBAO 多重反弹，用仅跳过近场或远景环颜色绘制的对照，分别验证读回里两个场都实际可见。
- **REVIEW NEEDED**：runner 发布合并候选后，desk 请求 048–051 执行 leehowpc `dev-opt` 构建、着色器/位布局与定向 GPU 回归。本轮没有新运行回执；正式 INTEG 门禁待审。

## 2026-11-29 UTC · FX-GODRAYS-VOLFOG 同步 `realism-2 5fabb096`

- 世界解算同时保留谷雾、VBAO 和接触阴影覆盖；VBAO 设置沿用上游原地热更，谷雾/光束结构判定保持不变。着色器注册保留光束索引与 VBAO 的模型/替身入口清单、冷热装配校验。
- leehowpc `dev-opt` 构建与定向 CPU/DX12 回归由 runner 提交后派发。本项没有新运行回执，旧结果不计入新提交；像素基线未改，世界构建摘要、八机位正式像素门禁和 INTEG 仍待 desk 验证。

## 2026-11-29 UTC · FX-GODRAYS-VOLFOG 同步 `realism-2 81f81740`

- 合并保留 `WorldLook::apply` 的谷雾赋值与上游软阴影覆盖，及世界热更门禁中两组原有断言。两侧进展记录均保留，未修改正式像素基线。
- 合并提交 `c81afda2` 的 leehowpc `dev-opt` 构建 037 已通过。DX12 定向 GPU 040–043 共 **8 通过 / 0 失败**：谷雾/光束常驻热改与冷启动（1×/4× MSAA）、光束几何和屏幕空间断言、着色器热改、林冠和云隙、谷雾起始距离与远处散射。[17 张逐张审阅的 JPEG、同机位对照、实跑命令及哈希](research/renders/fx-godrays-volfog/c81afda2-dev-opt/README.md)已归档。
- CPU 回执已收齐：038 仅 `c1_world_diff_gate` 在 `c81afda2` 通过，其余 3 项因车道 HEAD 变动未运行；039 的全注册单元冷热源/Naga 在文档后继 `4a31977b` 上实跑 1/1，但与请求 SHA 不符，desk 判失败。044、045 在只有文档和图证变化的后继 `0faaf54b` 补齐：谷雾冷加载/时段切换、世界目录解析/self-diff、光束编辑非 NoOp、注册 shader 单元冷热源一致及 Naga 校验共 **4 通过 / 0 失败**。[实跑命令、作业 ID 与 SHA-256](research/renders/fx-godrays-volfog/c81afda2-dev-opt/receipts.json)已归档；没有新回片。定向检查收齐，可交 desk 复审；世界构建摘要、八机位正式像素门禁、106 美术与 INTEG 仍未放行。
- [集成移植说明](research/fx-godrays-volfog/integ-port.md)的 `NEW-WORLDS` 段列出相对 `81f81740` 新增的五个世界，供 desk digest 门禁读取；清单本身不是实跑结果。

## 2026-11-29 UTC · 体积雾复审：CPU/GPU 补跑通过

- 032（`20261128-235401-62839-fx-godrays-volfog-3b6667`）要求 `96b7dda8`，等待同工作树上一作业后实际快照为干净的 `00e98a72`。第 1 项世界解析测试 1/1（0.11 秒），但 desk 对提交不符判失败；第 2 项未调度。两提交间只有进展文档变化，仍不把该结果记到请求 SHA。
- 033–035 在同一候选 `389413bd` 的 leehowpc / Windows 11 / RTX 5080 / DX12、`dev-opt` 上共 **6 通过 / 0 失败**（光束几何、屏幕空间和着色器热改 3 项；林冠/云隙 2 项；谷雾 1 项）。1×/4× MSAA 的滤波前/后颗粒度 **1.87 → 0.89**、孤立白点 **30 → 0**；1× 时域摇镜对同姿态冷启动的平均绝对差 **1.101/255**。17 张 JPEG、同机位对照板以及原片/JPEG/回执/日志 SHA-256 见[这批证据](research/renders/fx-godrays-volfog/389413bd-dev-opt/README.md)。这是 GPU 夹具，不是 106 美术验收、八机位像素门禁或性能测试。
- 036 在同一个 `389413bd` 上补跑两项世界测试，**2 通过 / 0 失败**：全目录解析和 self-diff（23 个世界、12 个有 extends；0.12 秒），光束世界编辑非 NoOp 和诊断映射（0.01 秒）。阶段作业分别为 `20261129-010531-96486-fx-godrays-volfog-3b6667` 和 `20261129-013205-3097-fx-godrays-volfog-3b6667`。未产图，也不替代完整世界构建 digest。
- 四个示例世界的构建 digest 交 desk 选定候选 SHA 后运行；INTEG、八机位像素门禁和机位 106 美术验收仍未放行。

## 2026-11-29 · 体积雾复审回执：031 未实际运行，待纠正请求

- leehowpc（Windows / DX12，`dev-opt`）回执 027–030 均对应 `d52cf162`：027 编译通过；028 在库测试编译因 `E0382` 退出 101；029 Naga 冷热源一致性 1/1；030 谷雾与光束常驻热改对比冷启动 2/2，1×/4× MSAA 哈希断言均通过（294.98 秒）。这些结果不包含八机位对照或美术审图。
- 031 的 `sun_shafts_gpu` 测试文件由 `gpu-tests` feature 启用，而请求只传了 `shader-hot`。阶段 1（`20261128-231200-4359-fx-godrays-volfog-3b6667`）和阶段 2（`20261128-233425-59804-fx-godrays-volfog-3b6667`）各运行 **0 项**，退出码 0 不计通过。阶段 2 的实际快照 `96b7dda8` 与请求的 `d52cf162` 不同，desk 判定来源不符并在 `valley_fog` 阶段前终止。该请求没有回片或图像哈希可收录。
- 031 的 SHA-256：回执 `bf462b0d7bcf4284bc78fdebc0bf61fbdc1ae3d3ddb562e7d1624581d1119732`；阶段 1/2 日志 `33165749edf80738c5d55e3689ed2910f687fd2e0d10da722bff8baff7e7afac` / `82b97b8ec694129a413cb2ac10db37675fcf9d436236430ac4c7fcdfdf301923`；阶段 2 实跑记录 `6b05610c03853fed565ee6d71349ba8940b36d8d3b9d57c17e1cbe6a3ac27aba`。
- 复测模板 033–035 各只运行一个筛选，启用 `gpu-tests,shader-hot`，分别覆盖光束几何/屏幕空间/着色器热改（预期 3 项）、林冠/云隙（2 项）、谷雾（1 项）；前两项请求回片，均排除 1080p/4K 性能测试。runner 将在文档提交推送后绑定实际 SHA，尚无复测回执。已登记的 032 独立核对请求与实跑 SHA。全批来源及断言核实后，再由 desk 跑四个示例世界摘要和 INTEG 门禁；尚不放行合并或美术验收。

## 2026-11-29 UTC · FX-GODRAYS-VOLFOG `052807-wait-resolved`（收集窄构建回执）

- leehowpc 请求 `027` 在 `d52cf16229c3ce1b4cb18dc15dbbaa30a117c447` 执行 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`，作业 `20261128-231200-4622-fx-godrays-volfog-3b6667`，退出 **0**。desk 阶段 **3281.997 秒**、总耗时 **3284.477 秒**（包含等待，不是编译测速）；Cargo 日志报告 **3.60 秒**。回执、构建日志与 LPC 记录 SHA-256 分别为 `2f446fd1f1f13172c7b8b1fed56acfe8d08192cdc17607fd1793176598a47acb`、`91b4b26249350dfc66aa1d9c48ed684ce13a26690d044d1a206ba3860dfe3b7e`、`fdb9af15f56d8ae5e2d5198d18853611c5ac5c2e5965ee7cc7794278de1a76d9`。
- 本请求仅构建，没有运行测试或生成回片，也不覆盖后续世界测试借用修复 `96b7dda8`。光束 GPU `031` 和世界测试复跑 `032` 仍交既有 desk 收集任务；四世界摘要、INTEG 门禁与美术验收不据此放行。

## 2026-11-29 UTC · FX-GODRAYS-VOLFOG `045156-wait-resolved`（修复世界门禁测试编译）

- leehowpc 的 `dev-opt` 请求 `028`（`d52cf16229c3ce1b4cb18dc15dbbaa30a117c447`，作业 `20261128-231200-4338-fx-godrays-volfog-3b6667`）在编译 `agf-client` 库测试时因 `E0382` 退出 **101**，两个筛选用例均未执行。将 `std::fs::read_dir(dir)` 改为 `std::fs::read_dir(&dir)`，让后续必备世界检查仍可使用同一个目录；断言、生产代码、世界数据和 WGSL 均不变。runner 推送修复后由 `032` 复跑两项原测试，尚无新 SHA 的实测回执。
- 同批、同原 SHA：`029`（`20261128-231200-4570-fx-godrays-volfog-3b6667`）的 Naga 冷热源一致性 **1 通过 / 0 失败**；`030`（`20261128-231200-4568-fx-godrays-volfog-3b6667`）的谷雾和光束热改对冷启动 GPU 哈希 **2 通过 / 0 失败**，覆盖 1×/4× MSAA；这两项无审图输出。构建 `027` 和光束 GPU `031` 尚无 desk 回执。不据此批准合并：世界测试、剩余车道回执与 desk digest / INTEG 门禁仍待完成。

## 2026-11-28 · FX-GODRAYS-VOLFOG `040929-refactor-fixes`（重构复审修订，待 PC 回执）

- 冷建的四条体积雾管线统一传入 GPU 提供的可选 `PipelineCache`；热重建仍不使用缓存。着色器正文不变。`SunShafts` 当前位于注册表索引 17；若 SMAA 先合入，合并时将体积雾枚举、列表和冷源分支顺序同步后移至 18，`ALL` 变为 19 项，已有条目不前移。上游来源已锁到 Bevy v0.20.1 的完整提交。
- 半分辨率的原始、深度及滤波纹理每帧清空，uniform 每帧改写，IGN 抖动只依赖像素坐标，因此未新增请求重置。常驻 GPU 测试用独立冷启动的像素哈希覆盖谷雾以及半分辨率、全分辨率光束的热关闭，并校验半分辨率重启与冷启动一致（1×/4× MSAA）。诊断视图默认关闭，示例全解析测试要求四个光束世界实际存在，并检查门禁世界解析后无诊断模式。
- Desk digest 门禁输入：`examples/worlds/showcase-v6-shaft-clouds.world.json`、`examples/worlds/showcase-v6-shafts-side-back-off.world.json`、`examples/worlds/showcase-v6-shafts-side-back.world.json`、`examples/worlds/showcase-v6-sun-shafts.world.json`。`rivervale-valley-fog.world.json` 继续由全目录解析用例自动覆盖。
- leehowpc `dev-opt` 请求 027–031 随提交推送后提交：构建、世界解析与诊断映射、Naga 冷热源一致性、常驻 GPU 逐像素哈希、光束 GPU 测试。没有本次提交的运行回执；不改变像素基线，美术和 INTEG 门禁仍待验证。

## 2026-11-28 · FX-GODRAYS-VOLFOG `211917-autocollect`（R1 冷源一致性门禁通过）

- leehowpc / Windows 请求 `026` 在 `a9290e9f82e403cd10f11d0fdfdd3e3017376e02` 执行 `cargo test --offline --locked -p agf-render --profile dev-opt --lib all_units_compose_and_validate_with_naga`，作业 `20261128-211927-45286-fx-godrays-volfog-3b6667`，退出 **0**。目标用例实际执行：**1 通过、0 失败、0 忽略、74 被过滤**，用例耗时 **0.45 秒**，测试阶段 **108.234 秒**，desk 总耗时 **110.331 秒**。
- 该用例遍历全部 18 个注册单元（含 `SunShafts`），用 Naga 校验冷源、磁盘热源和嵌入回退热源，并分别断言热、冷 WGSL 字节及入口元数据相同（`crates/agf-render/src/shader_hot.rs:946`）。因此 R1 的着色器源一致性门禁通过；这不是 GPU 热重载、像素一致性或场景审图证据。
- 原始证据 SHA-256：desk 回执 `3f2b7ffd52ab6d2b8a9b571d82e6ad27935484d46ea2ef45e29c60000aa8e2fd`；测试日志 `91a456e236f87ebefe50a9aeedefb63f68774a038ecd624d7cdd0a3712609039`；LPC 记录 `424110210e524ffa2aae4d4cca7054bfea29c9802d451522745add905b39e114`。本次为 CPU 单测，无图片或对照板；[既有合并块](research/fx-godrays-volfog/merge-review/010406-merge-441fcc97.md)仍交协调方与重构线程复审，本项不新增 PC 请求。

## 2026-11-28 · FX-GODRAYS-VOLFOG `210902-autocollect`（修复 R1 测试编译失败）

- leehowpc / Windows 请求 `025` 在 `c4560bb7890771a453677606f7e40584a45ddebc` 上执行 `cargo test --offline --locked -p agf-render --profile dev-opt --lib all_units_compose_and_validate_with_naga`，退出 **101**；作业 `20261128-210925-2646-fx-godrays-volfog-3b6667`，测试阶段 **482.691 秒**、desk 总耗时 **484.875 秒**。两处 `E0425` 来自测试仍引用已移除的 `sun_shafts::embedded_shader`；测试二进制未启动，Naga 没有运行。回执与日志的 SHA-256 分别为 `3a7a62d35bd2143a99b0a346151aba8b376fa3baa1cfc8fde1e0888843ac8fee`、`c95b2da5022956dc8ea847c3e804c7f4a2bf866af8dc2d7bc7aff51e5454cbb5`。
- 两处既有测试断言改用生产冷启动同一来源 `cold_source(ShaderUnit::SunShafts)`，保留逐字节比较与热源验证；生产代码和 WGSL 不变。修复提交推送后由 desk 请求 `026` 复跑原 Naga 门禁。尚无修复后的实测结果；本次为 CPU 单测，不产生图片或对照板，GPU、像素及视觉门禁未运行。

## 2026-11-28 · FX-GODRAYS-VOLFOG `210219-autocollect`（合并构建通过，R1 接入共享冷源）

- leehowpc 请求 `024` 在 `4e95f2a17b1ba94e7545aa7d2a7aabaa1addb529` 上执行 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`，退出 **0**；作业 `20261128-210239-39045-fx-godrays-volfog-3b6667`，构建阶段 **226.228 秒**，desk 总耗时 **228.319 秒**。回执与构建日志的 SHA-256 分别为 `b9bba3cc28eac07d4ef21ed8d539840da89befe3f4534b0edb3ea175ebbf43b4`、`a4746aad56eb7ec25723789634e07185244e67970dc1b30f65839d4cfbd3f89e`。这是 R1 修改前的构建证据，不含渲染产物。
- R1：光束冷启动管线与既有校验测试改为共同读取 `cold_source(ShaderUnit::SunShafts)`。着色器正文、灯光组号、8 个入口及热重载路径不变。runner 提交并推送后，由 desk 请求 `025` 在新提交上运行 `all_units_compose_and_validate_with_naga`，比较冷源与磁盘／嵌入回退热源并校验 WGSL。测试尚无回执；本轮没有 GPU、像素或视觉验收。

## 2026-11-28 · FX-GODRAYS-VOLFOG `200533-autocollect`（修复合并后构建失败）

- leehowpc `023` 在合并提交 `1ed7ed2b` 执行 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`，退出码 **101**；desk 耗时 **3249.095 秒**，构建阶段 **3247.029 秒**，作业 `20261128-200544-31236-fx-godrays-volfog-3b6667`。首个错误 `E0308`：`ShaderUnit::ALL` 声明 17 项，实际 18 项；第二个错误 `E0027`：常驻请求重置的穷尽解构漏列 `sun_shafts`。构建未进入测试或渲染，无回片可收集。
- 只校正注册表长度，并将 `sun_shafts` 显式列为无需请求间重置的 pass：每次编码重写 uniform、清空中间纹理，并按深度视图和尺寸更新绑定或资源；保留穷尽检查，不改渲染、着色器或热重载逻辑。
- 同一 `dev-opt` 构建门禁将在 runner 推送修复后由 desk 请求 `024` 复跑。未运行修复后的 PC 构建、Naga、GPU 或视觉门禁；只在 `024` 构建通过后继续 R1。

## 2026-11-28 · FX-GODRAYS-VOLFOG `010406-merge`（441fcc97 冲突消解）

- 保留车道谷雾/光束和上游风场、GPU 散布及着色器冷源基线。7 个文件已消解，5 个 Rust 文件通过语法解析；[合并块与待审范围](research/fx-godrays-volfog/merge-review/010406-merge-441fcc97.md)。
- 工作树由 runner 结案并推送，随后派发 leehowpc `023`（`agf-client`、`agf-cli`，`dev-opt`）。未获得回执，未运行 Naga、GPU 或视觉门禁；构建通过后再做 R1。

## 2026-11-28 · FX-GODRAYS-VOLFOG `063000-target-ref`（机位 106 美术参考）

- 从 `claude/showcase-fx@b7f22e84` 取出并目检 0002 概念图：光束从左上云隙斜向右下，在左侧远山前的薄雾中渐隐。已在[车道审图说明](research/renders/fx-godrays-volfog/README.md)记录取图命令与构图检查点。
- 本项仅确认美术目标；未改引擎或场景参数，未运行构建、测试、渲染或像素比较。机位 106 实际出图仍待后续单独审查。

## 2026-11-27 · FX-GODRAYS-VOLFOG：Bevy v0.20.1 体积雾移植、半分辨率双边去噪与 R2 热更闭环

- **任务与根因定位**：合并 `origin/claude/realism-2`（`7480e123`），诊断 `fx-godrays-trial` 橡树验证 v2 全画洗灰无光柱的四大根因（无 `FogVolume` 边界导致橡树后 80% 步进在开阔空气中叠加高强度散射；旧 CSM 查表用欧氏距离选级联、越界返 `1.0` 无回退且缺偏置；屏幕空间遮罩未收束日轮光晕锥；`lib.rs` 仅开谷雾时丢弃深度缓冲），并按 14:55Z 协调审图与 15:05Z 重构评审完成第 1–3 项与 R2/R3 整改。
- **引擎实现与受保护文件审计（相对 `7480e123`）**：
  - 移植 Bevy v0.20.1 `bevy_pbr::volumetric_fog`（MIT OR Apache-2.0，已更新 [THIRD_PARTY.md](../THIRD_PARTY.md)）至 `crates/agf-render/src/sun_shafts.{rs,wgsl}`：6 平面 `FogVolume` AABB 裁切、视空间 Z 级联选择与粗级联回退、无云影越界归零、Beer–Lambert 消光与入散射自衰减、Henyey–Greenstein 相位（`[-0.95, 0.95]`）、近场聚焦步进、IGN 抖动与四种诊断视图（`visibility` / `occlusion_mask` / `cascade` / `inscatter`）。
  - 对齐目标参考 `claude/showcase-fx@b7f22e84`：开启云影时在 150 m Cascade 3 末尾平滑接力至云影贴图体步进，`max_distance_m` 上限扩至 `4000 m`。
  - **半分辨率双边去噪管线（协调项 2 & 3，默认 `half / 32`）**：默认启用 `sun_shafts.resolution = "half"`、`steps = 32`（可选 `"full"`），执行半分辨率 MRT 步进（2×2 min 深度 + 线性视图深度 `R32Float` + 半分辨率 IGN 抖动）→ 3×3 跨双边滤波 → 2×2 深度感知双边上采样（并同通道合成 `valley_fog`），全程无帧间历史，兼顾单帧零颗粒与 Temporal ON 零鬼影。
  - **受保护文件改动清单（共 2 个，其余零改动，更正初版误报）**：
    1. `crates/agf-render/src/shader_hot.rs`（`+33/-1`）：末尾只增 `ShaderUnit::SunShafts` 及全部 8 个 WGSL 入口（R1 `cold_source` 按 15:05Z 指示延后至 `cold_source` 合入 `origin/claude/realism-2` 后执行）。
    2. `crates/agf-client/src/world_hot.rs`（`+200/-3`）：按 R2 显式分级 `atmosphere.valley_fog` 与 `atmosphere.scattering.sun_shafts`（开关/方法/步数/分辨率/调试视图 → `TerrainCached`，其余 24 个纯数值参数 → `UniformOnly`），并将全部 30 个字段纳入 `c1_world_diff_gate`。
- **leehowpc / DX12（RTX 5080）实测证据**（详见[审图与性能摘要](research/renders/fx-godrays-volfog/README.md)）：
  - `018` 阶段 1（`ffae2406`，`volfog_gpu_perf_1080p_and_4k`，硬件 `TIMESTAMP_QUERY` 5 帧中位数，作业 `20261127-104458-71241`）：
    - **1080p**：`half` 32（默认）/ 48 / 64 步合计 **`0.247 / 0.340 / 0.431 ms`** vs `full` 64 步 `1.413 ms`（最高 **5.7×** 提速）。
    - **4K**：`half` 32（默认）/ 48 / 64 步合计 **`0.940 / 1.278 / 1.616 ms`** vs `full` 64 步 `5.562 ms`（最高 **5.9×** 提速）。
  - `021`（`16f009b2`，`sun_shafts_gpu` 云隙 + 去噪 + 零鬼影 + 项 (c) 云层截断修复，1×/4× MSAA，作业 `20261127-113323-23035`）：恢复测试云层 `max_distance_m = 80_000 m` 消除右侧 `y = 67..69` 水平亮断层（`max(B - R)` 从 **`+19.6` → `-1.14`**）；默认 `half / 32` 下 Cell 8 单帧（Temporal OFF）颗粒 `1.87 → 0.89`、孤立白点 **`30 → 0`**；16 步纯体积雾原始 IGN `2.61` → 双边 `0.64`（**4.1×** 降噪）；Temporal ON 大角度镜头摇移 vs 冷启动 `mean_abs = 1.101`（**0 鬼影**）。已入库 [cell2-cloud-truncation-before-after.jpg](research/renders/fx-godrays-volfog/cell2-cloud-truncation-before-after.jpg)、[grain-ghosting-before-after.jpg](research/renders/fx-godrays-volfog/grain-ghosting-before-after.jpg) 与 [gpu-debug-sheet.jpg](research/renders/fx-godrays-volfog/gpu-debug-sheet.jpg)。
  - `019`（`ffae2406`，`agf-client --test volfog_hot_gpu`，作业 `20261127-105242-82505`）：**2/2 PASS（1× & 4× MSAA）**，`valley_fog` 与 `sun_shafts` 的 ON/数值 `UniformOnly`/结构 `TerrainCached`/OFF 热改均与冷启动渲染像素 **SHA-256 逐字节一致**。
  - `020`（`ffae2406`，`shader_hot` + `sun_shafts` + `c1_world_diff_gate`，作业 `110346-63201` / `110615-3845` / `110735-26550`）：**3/3 阶段全过（`exit 0`）**，覆盖全部 8 个 WGSL 入口的 Naga 校验与 30 个字段的 `≠ NoOp` 门禁。
  - `011` / `012` / `005` / `007` / `008`：机制 6/6 GPU、`agf-render` 61 单测 + `ui_gpu` + `ui_perf`、`luau-analyze` 与默认关闭 8/8 机位 **0 变化像素**（`aba50cde` vs `7480e123`，`ffae2406` 未改动 `lib.rs` 默认关闭短路路径且 `019` 复证 ON→OFF 逐字节一致）。
- **剩余阻断与下一步**：等待云端评审复审本轮 1–3 项与 R2/R3 交付；待 `cold_source` 合入 `origin/claude/realism-2` 后补做 R1；真实场景审图由带私有包的 `fx-godrays-trial` 合并本引擎提交后执行。

## 2026-11-27 · FX-GODRAYS 0004 共享低位谷雾

- `atmosphere.valley_fog` 默认关闭，沿场景深度积分同一指数介质，近谷与远盆地共用，独立于行星散射。复用现有光束 HDR / 1× 与 4× 深度入口，未加注册项、未修改 ATMOS 所有的着色器。见[方案、数据及限制](research/valley-fog.md)。
- 本地 Schema 接受 4 种配置、拒绝 7 个非法字段案例；积分公式 9 个区间对数值积分。desk 015–018 等候 runner 提交派发，Rust／Naga、实际 GPU 和无私有包的 8 机位均未实测。
- 受保护的世界参数热更新接线与正式 106／1014 的 480p 开关审图未完成；当前 C1 仍拒绝 showcase 原件的 12 处既有字段。无新视觉基准或 4K。

## 2026-11-26 · FX-GODRAYS 175245 对 C1 的默认关闭门禁

- desk `013` / `014`：leehowpc/DX12、同一不含私有资产的隔离工作树，候选 `06952f82` 对纯 C1 `835994c4` 的 640×480、1× 无损 PNG 对照 **8/8 机位 0 px**，对应原始 PNG 的 SHA-256 也逐张相同。[逐机位数据与并排图](research/renders/fx-godrays/175245-feature-off-vs-c1/README.md)。
- 只补证据，不改引擎、固定世界、正式基准或阈值。1014 光束开关试渲染另等 desk 的专用分支，本单未做展示场景验收。

## 2026-11-26 · FX-GODRAYS 0003 默认关闭像素基准

- desk `012`：leehowpc/DX12、`6d6e33c2` 对 `15486f47` 的八组 1280×720 PNG 比较全部完成，8/8 不为 0；范围 737,910–916,795 px。正式门禁未通过。[逐机位数据、审图和哈希](research/renders/fx-godrays/0003-pixel-baseline/README.md)。没有更新基准或调整阈值。
- 固定对照跨过 C1 的场景数据改动；不能将差异仅归于光束。待 desk 做同一资产集、同主机同机位的纯 C1 对照。仍未发现能加载 1014 原件的 C1 底座；未同步展示资产、未跑 480p/4K。

## 2026-11-26 · FX-GODRAYS 0002 屏幕空间光束与试镜数据

- 复用末尾已登记的 `SunShafts` HDR 后处理，加入显式选择的 `screen_space` 方法：太阳投影径向采样、深度遮挡遮罩、屏外衰减、云底透射近似。保留默认关闭与既有世界空间方法。修复前轮 CPU 测试的借用错误；新增 1×/4× 的遮罩／屏外／背面太阳回归，并把两种方法都纳入热编辑和冷启动像素对照。
- [试镜设计和覆盖](research/volumetric-sun-shafts.md#0002屏幕空间-v1-与两套同机位对照)：共用小云层及薄雾，分别在原 1014 和独立侧逆光灯架做开关。106 与默认场景不变。Python 合同／测试规格及覆盖字段校验通过；合并后的四份试镜世界仍与原件一致地被 C1 拒绝（12 处），未渲染。
- desk `010`、`011` 待 runner 提交／推送后派发 Rust 库与 1×/4× GPU 测试，本轮未拿到回执。480p 需要能加载完整场景的 C1 底座和真实资产；固定八机位关闭像素对照由独立工单执行。不接收替代图、不发 4K。

## 2026-11-26 · FX-GODRAYS 0001c 迁入 C1

- 从 `835994c4` 的后代工作树移植默认关闭的世界空间光束原型。保留 C1 引擎与既有热重载项，只追加一项 WGSL 注册；1× 与 4× 使用一个模块的不同入口。加上 shader 热编辑/冷启动像素对照和世界字段非 NoOp 用例。屏幕空间 v1 属于后续工单，本轮的 v2 原型不视为正式效果。
- 保留 `88b7bf3f` 的 showcase 场景与天气定义原件、1014 灯和106 机位；两个共享城堡 plan 保留 C1 版本，避免改动固定基准世界。已用本地 Draft 2020-12 校验器确定原场景和加光束场景均触发相同 12 处额外字段错误；旧场景不删字段，不以降级画面替代 480p 证据。现有 `rivervale.world.json` 和加光束后的副本均通过 Schema，四个越界样例被拒绝。
- 工作树仅完成静态检查，PC 构建、CPU 测试、1×/4× GPU 回归和八机位像素门禁待 runner 提交后派发（desk 006–009）。showcase 480p 开关并排图待场景能力合入 C1 后再发；未出图，不发 4K。

## 2026-11-26 · FX-GODRAYS 0001b 移植预检

- 在 C1 基线 `835994c4` 核对协调方案与旧原型，移植[太阳体积光研究笔记](research/volumetric-sun-shafts.md)，区分屏幕空间近似和世界空间遮挡，并保留旧原型中可复用的 shader、用例和场景覆盖索引。没有更改引擎、场景、注册表或基线。
- 旧分支 desk 请求 `001`–`005` 因工作树 HEAD 不匹配被拒收，未产生作业。C1 的构建、GPU 测试及实拍均未运行；待新基线接线后再递交 C1 验证。

## 2026-11-29 · ATMOS-3 摘要探针落盘（123200）

- 合并 `realism-2 5fabb096` 时保留 HDRI 云设置助手、基座植被选项和两侧进展。旧 stdout 双侧作业虽均退出 0，但摘要被日志交错打断，判为 INVALID；不修补旧输出。
- 探针每世界生成独立 JSON，保存原摘要和资产诊断，写入后 flush、同步并关闭；父进程从文件检查世界身份和远环。普通两进程确定性测试保持原样。[文件合同及门禁](research/atmos/integ-split.md#c1近场远环内容摘要desk-门禁-atmos3-digest)。
- runner 提交并推送后执行 leehowpc `dev-opt` 构建／测试编译（014–015）。本轮尚无构建、测试执行或文件门禁回执；desk 在新基座与对应 C1 用相同探针重做首次有效对照。

## 2026-11-29 · ATMOS-3 C3 无 HDRI 像素回归

- 复核 C2/C3 的七对历史无损 PNG：仅 Snow Monastery `valley-wide` 在 `(1263,644)` 的蓝通道由 124 变为 125。4× MSAA 的原条件不可用默认单采样的桌面 `pixel-diff` 请求替代。
- 恢复 C2 每帧的原云设置赋值，仅在有效 HDRI 存在时覆盖；保留体积云优先级，不改 WGSL、世界数据或基线。修订 `0d8110ad` 的 leehowpc `dev-opt` 构建（011）通过，渲染库测试（012）73 通过、0 失败。[4× MSAA 对照门禁](research/atmos/integ-split.md#c3-无-hdri-像素回归)仍待 desk 实拍。
- DX12 驻留测试（013）通过：HDRI 开关相差 34,280 px，A→B→A 三帧分别与对应冷建图 0 px 差异。[回执、无损 RGB 复算和审图](research/renders/atmos-3/c3-fix/validation.md)覆盖单采样夹具，不替代上一项的正式门禁。

## 2026-11-29 · ATMOS-3 C1 近场／远环摘要门禁

- 增加独立摘要探针、分区回归和逐世界对比工具。保持 C1–C3 原提交及原 `all`；父提交与 C1 应应用同一份探针补丁，固定在 leehowpc 对照。近场拼接高度与水面数据仍在 `near` 中。
- leehowpc 分区回归 010 在探针提交 `763c00e2` 上实跑：1 通过、0 失败。跨提交实跑仍待 desk 对两个固定快照应用同一探针，不能判定 C1 近场不变。见[实测回执及哈希](research/atmos/integ-split.md#010-分区回归实测)。

## 2026-11-28 · ATMOS-3 C3：HDRI 云层与天空 IBL

- HDRI 生效时隐藏旧手绘积云；天空 IBL 替换覆盖率优先取活动体积云，否则在 HDRI 生效时取解析天空覆盖率。未改 HDRI 加载或 WGSL。三提交的适用范围与门禁见[集成拆分](research/atmos/integ-split.md)。
- leehowpc `dev-opt` 请求 006–009 已在 `df46f87f` 实测：构建退出 0，渲染库 73 项通过（含云覆盖率优先级）；客户端库 123 通过 / 17 失败 / 4 忽略，17 个失败与客户端基线逐名相同。DX12 上无私有资产的 resident HDRI A→B→A 与冷建三对均为 0 px，冷建开关相差 34,280 px。见[作业、哈希及五帧对照](research/renders/atmos-3/c3-validation.md)。此夹具不是 C3 对父提交的逐机位门禁，无 HDRI 机位 0 px、变化机位图审及复冻仍由 desk／协调员执行。

## 2026-11-28 · ATMOS-3 C2：远水抗锯齿

- 在 C1 的 `3285a43e` 上单独移植水面足迹滤波：波浪／高光与反射、浅水焦散、岸边泡沫，不改远环地形的 HDRI 淡出。保留滤波生效前的原着色运算。
- leehowpc `dev-opt` 构建和渲染库测试由 runner 提交后请求 004–005 执行；近水与非水零像素差须由 desk 按[水面深度／投影足迹掩码](research/atmos/integ-split.md)对直接父提交验证。两项均未在本轮执行。

## 2026-11-28 · ATMOS-3 C1：远环边界残差

- 基于 `441fcc97` 单独移植 `ed2b4662` 的五点残差扩散和侵蚀后接缝恢复；不含远水、天空或场景改动。保留沟槽与接缝回归，新增有、无远环侵蚀时的串行／多线程完整世界摘要对照。远环使用标准库工作线程，而非 Rayon；默认并行策略不变。
- leehowpc `dev-opt` 构建、地形回归、世界摘要回归由 runner 提交后请求 001–003 执行，本轮未执行。逐机位像素与逐世界摘要门禁由 desk 针对 C1 单独执行，未验收。

## 2026-11-29 · eng-rock × VBAO 地形绘制合并预告（095900）

- 合入顺序未定。远端 `claude/realism-2@81f81740` 的 `TerrainChunks::draw` 仍只接收 `pass`；eng-rock（`7fd3ad68`）接收 `bedrock` 并选择 `enhanced_pipe` / `enhanced_far_pipe`，VBAO（`c6658c62`）接收 `multibounce` 并按需选择近、远场的颜色管线。
- **后合入的车道负责适配。** 由 desk 合入最新基座后，保留 `bedrock` 和 `multibounce` 两项独立输入（可用同一参数结构）；`enhanced` 和 `enhanced_far` 各保留多重反弹开、关的惰性管线，沿用 `select(multibounce)` 的选择方式。不允许双开时报错，也不能通过跳过近场或远场规避冲突。
- 后合入时新增 GPU 回归，用同一组画面读回分别断言 bedrock + VBAO（多重反弹开启）时近场与远场均实际绘制；由 desk 提交 leehowpc 构建及定向 GPU 检查，合并标记 **REVIEW NEEDED**。若 VBAO 先合入，本车道不提前改引擎。本项只记录交接，未执行双开测试。

## 2026-11-29 · ENG-ROCK × VBAO：分块地形绘制合并预告（095900）

- ENG-ROCK 的 `TerrainChunks::draw` 接收 `bedrock`，VBAO 整合候选接收 `multibounce`；两者修改的是同一颜色绘制入口。后合入的一方在 desk 合入新的基座后保留两个独立参数（可收进同一个参数结构），不能因两者同时启用而报错。先合入的一方无需为此预改。
- `enhanced` 和 `enhanced_far` 各保留 multibounce 开、关的惰性管线变体，沿用 `select(multibounce)` 的选择方式；保留现有地形裁剪选择，不能以跳过近场或远场规避冲突。
- 后合入时新增 GPU 回归：同一配置开启 bedrock 和 VBAO（含 multibounce），分别断言近场、远场确实绘制，不能只检查帧提交成功。由 desk 对合并候选执行 leehowpc 构建和定向回归，合并标记 **REVIEW NEEDED**。本项只留交接记录，尚未合并或执行双开测试。

## 2026-11-29 · ENG-ROCK：PC 合并回归通过

- leehowpc / DX12 的 045–047 已核对到 `7fd3ad68`：`dev-opt` 客户端与 CLI 构建成功，渲染库 82/82，合成地形过渡、近场洞口裁剪、远景山谷阴影各实跑 1 项并通过。047 首轮被调度台切换调度器中断，三项结论来自恢复后完整回执。见[作业 ID、命令及证据哈希](research/renders/eng-rock/045-047-summary.md)；不代表正式 INTEG 像素或平台门禁通过。

## 2026-11-29 · ENG-ROCK：同步 `realism-2 81f81740`，待合并审查

- 分块地形同时保留上游远景高度阴影和本车道的可选岩层过渡。Rust/WGSL 的 uniform 按同一顺序保留两组参数；颜色、预通道和阴影管线保持各自的裁剪选择。两侧历史进展均保留。
- 已检查冲突标记、Rust 语法、uniform 字段顺序及差异空白；未执行构建或 GPU 验证。[合并审查差异](research/eng-rock/merge-review/81f81740.diff)待协调员和重构线程审查。runner 发布后，由 desk 请求 045–047 运行 leehowpc `dev-opt` 构建及相关回归；正式 INTEG 门禁尚未运行。

## 2026-11-28 · ENG-ROCK：冻结材质 flags.w 位布局

- 在 `agf-render/src/abi.rs` 集中记录材质 `flags.w` 字段，并在编译期检查位宽和重叠。世界投影保留 bit 24；WEATHER 从 bit 25 起，本次不实现。模型和 impostor 着色器改用具名常量，并新增 Naga 解析比对。
- Desk 042–044 已在 leehowpc 验证 `31eb086f`：`dev-opt` 构建退出 0，`agf-render` 库测试 75/75 通过，位布局定向复验 1/1 通过。见[作业 ID、命令及证据哈希](research/renders/eng-rock/042-044-summary.md)。无新渲染图；正式八机位门禁仍由 INTEG 执行。

## 2026-11-28 · ENG-ROCK：S2 夹具修正后的两项定向回归通过

- Desk 041 在 leehowpc / Windows 11 / DX12 的 `1e92d8fe` 上两阶段均退出 0：冷热 WGSL/Naga 校验、合成地形过渡带 GPU 回归各实跑 1 项通过，无失败或忽略；切回默认后合成用例的 RGBA 不同字节数为 0。见[命令、作业 ID、覆盖范围与证据哈希](research/renders/eng-rock/041-summary.md)。无新评审图；引擎合并冲突仍待协调员与重构线程审查，之后由 INTEG 在当时栈顶执行正式门禁。

## 2026-11-28 · ENG-ROCK：同步 S2 冷热校验夹具，等待 PC 复验

- 冷构建夹具改为独立列出 S2 的 `count_tiles`、`prefix_sum_tiles`、`emit_tiles`；保留 Naga 校验和磁盘、嵌入两条路径的入口及源码逐字节比较。未改生产管线、WGSL、场景或基线。
- Desk 请求 041 将在修正提交发布后运行既有的冷热 WGSL/Naga 回归和地形过渡带 GPU 回归（leehowpc / Windows / DX12，`dev-opt`）。本项无新实测结果；正式 INTEG 门禁和冲突审查仍待处理。

## 2026-11-28 · ENG-ROCK：合入 GPU Scatter S2 后入口校验受阻

- 在 leehowpc / Windows / DX12 上，合并提交 `e0dc5960` 的 039 构建退出 0；040 冷热 WGSL/Naga 回归实跑 1 项、失败 1 项（退出 101）。旧冷构建夹具仍要求 S1 的 `main_grass`，与 S2 的三个入口不一致。地形 GPU 回归未启动，正式 INTEG 门禁未提交。见[命令、作业 ID、定位与证据哈希](research/renders/eng-rock/039-040-summary.md)。下一修复工单同步夹具后按新提交复验，不重投失败的旧提交。

## 2026-11-28 · ENG-ROCK：合并后构建和定向回归通过

- leehowpc / Windows / DX12 上，合并 SHA `2c0776dd` 的 037 构建退出 0；038 冷热 WGSL/Naga 校验及地形过渡带 GPU 回归各实跑 1 项通过，后者包括切回默认的 RGBA 字节恢复。见[命令、作业 ID 和证据哈希](research/renders/eng-rock/037-038-summary.md)。未生成新图，也未执行正式八机位严格 0 px 对比；下一步由 INTEG 按当时栈顶配对，并审阅引擎合并冲突差异。

## 2026-11-29 · VBAO 同步 `realism-2 81f81740`

- 保留 VBAO 按需颜色变体、稳定植被的片元覆盖及软阴影的远景环裁剪。冷热装配检查同时要求模型和树替身的普通、稳定片元入口；新增 DX12 测试分别绘制两者，覆盖稳定植被 × VBAO 的四种组合。世界配置测试同时覆盖大气 AO 和接触阴影覆盖值。
- `77289a8a` 的 leehowpc dev-opt 构建和 007–011 的所有定向检查通过：7 项 CPU、11 项 DX12 测试，另有 1 项树替身风特化测试被忽略；四种稳定植被 × VBAO 组合中模型与树替身均可见。[回执、实测读回、作业 ID 与哈希](research/bevy-vbao/integ-verification.md)。
- [合并冲突仍待审查](research/bevy-vbao/merge-review/81f81740.md)。本轮没有落盘图像；正式默认关闭八机位门禁和 Vulkan 均未执行，未改基线。

## 2026-11-28 · VBAO leehowpc 实测收集（231340）

- `e35e6cc0` 的 leehowpc dev-opt 构建通过，VBAO 源码测试 3/3、DX12 realism GPU 测试 6/6。OFF→ON→OFF 的两次 OFF 均逐字节匹配独立 cold OFF renderer。[请求 001–006、作业 ID、日志及哈希](research/bevy-vbao/integ-verification.md)。
- FOLIAGE-STABLE 尚未进入远端主线；由桌面合并新基座后再补四组合及默认 OFF 八机位零差门禁。本轮测试仅内存读回，无审阅图；未更新基线，未验证 Vulkan。

## 2026-11-28 · VBAO 按需创建与 OFF 回归（041101）

- VBAO resolve/denoise、颜色变体和各自布局的绑定延迟到首次使用。两条冷 AO 管线传递 renderer 的可选管线缓存，既有热更新缓存策略另列工单。OFF 源码继续使用 `cold_source(unit)` 的原始字节；基座 FNV 只留在[移植说明](research/bevy-vbao/integ-port.md)。
- 增加唯一环境光声明检查、冷热源码与入口验证，以及用独立 cold OFF renderer 对照 OFF→ON→OFF 的逐字节 framebuffer 回归。静态检查通过；候选实际编译、测试和像素门禁未运行。
- leehowpc dev-opt 请求 004（build）、005（VBAO 源码测试）和 006（realism GPU 测试）在 runner 提交并推送后生效。待 FOLIAGE-STABLE 进入集成基座，再做模型与树替身的四组合验证。

## 2026-11-28 · VBAO 按裁定独立移植（023443）

- 以 `441fcc97` 为基座，按 [生产移植差分](research/bevy-vbao/integ-port.diff) 接入默认关闭的 VBAO。原 `lighting.wgsl`、`realism.wgsl`、`realism_types.wgsl` 不变；只有 Diorama 实际启用 VBAO 且显式请求多重反弹时，颜色 pass 才选择单独装配的多重反弹管线。单独的 VBAO resolve / denoise 复用 GTAO 的目标纹理，不增加 render pass。
- 增加基座源哈希、冷热装配和 Naga 门禁，以及 GTAO / VBAO 切换和暖色缝隙的读回断言。维护期只核了源码字节、Rust 格式解析、Schema JSON 语法和补丁，不把这些当作编译或 GPU 实测。
- leehowpc 请求 001（dev-opt build）、002（CPU 源码哈希 / 着色器 / 合同测试）、003（realism GPU 回归）由 runner 在候选提交推送后盖章。评审后才提交默认关闭首次零像素差门禁；未更新基线。

## 2026-11-28 · VBAO 独立移植预审（015815）

- 从 `441fcc97` 审计原车道 `d1b7a678` 的增量，完成[来源与目标代码块映射](research/bevy-vbao/integ-port.md)。原车道的默认关闭变体仍包含曾导致像素差的共享照明代码；只恢复旧 shader 的消融移除了开启路径，不能当作生产修复。
- 依工单停在 refactor 接线边界。未改引擎、依赖、资产或基线；当前车道无候选提交，dev-opt build、realism 回归和正式像素门禁未运行。

## 2026-11-28 · SHADOW-SOFT：同步 `realism-2 441fcc97`

- 仅手动解决本进展文档的冲突，保留软阴影与 GPU 散布 S2 两侧记录。引擎、世界与证据文件沿用 Git 自动合并结果，未修改正式像素基线。
- 合并提交由 runner 发布后派发 leehowpc `dev-opt` 构建及软阴影定向回归（048–054）；本提交尚无实测回执。前次 041–047 的结果仅属于 `c6222445`；正式 DX12 八机位门禁及 Vulkan 尚未验证。

## 2026-11-28 · SHADOW-SOFT 041–047：审查修正后定向回归通过

- leehowpc / Windows 11，`dev-opt`；041–047 全部在干净提交 `c6222445` 上退出 0。041 构建通过，042–047 共 128 项测试通过、0 失败；043 中按标记忽略的 GPU 热更用例由 047 单独实际执行。覆盖太阳角直径边界、世界热更分类、S01 诊断、冷热 WGSL 字节一致与 Naga 校验、DX12 软阴影及远景环投影。
- RTX 5080 / DX12 合成场景：仅热改太阳角直径 2.5° → 0.533° 返回 `uniform_only`，36,141 / 230,400 px 改变。两档热改对对应冷启、热恢复对默认均 0 px。[六联图、逐张目检、实际作业与哈希](research/renders/shadow-soft/c6222445-dx12-hot-reload/README.md)。
- 交 INTEG 完成正式 DX12 / release 无私包八机位默认关闭零差门禁；此轮不改正式基线，不宣称已合入，Vulkan 未对该提交复验。

## 2026-11-28 · SHADOW-SOFT 220630：审查修正

- 世界 Schema 与 Rust 语义验证统一太阳角直径为 `(0, 10]` 度，渲染上传上限改为 10 度。零值不启用硬阴影；保留 `enabled: false` 的旧式 PCF。两个资产合同用例分别验证 10.0 与 10.01（同时覆盖 0）。
- 三个 S05 预留字段 `resolution`、`max_distance_m`、`pcss` 仍取结构层级；AgX look 与已接线的软阴影字段仍走 uniform 层。混合 JSON、纯 uniform 对照、逐个结构字段都覆盖热更与冷建。常驻 GPU 回归在 PCSS 开启时只改角直径，要求实际改变像素且与冷启哈希完全一致。
- 默认关闭时直接使用旧式 PCF 的级联混合与远端淡出算式，并保持远景环不裁剪的旧投影路径。未修改示例世界或正式像素基线。已准备提交后 leehowpc `dev-opt` 构建与定向回归请求 041–047；执行结果见上方 041–047 收件记录。正式 DX12 无私包八机位与 `cf24cd2a` 的逐像素对照由 INTEG 执行。

## 2026-11-28 · SHADOW-SOFT：同步 `realism-2 cf24cd2a`，待合并审查

- 统一软阴影与 Showcase S01 的 `render.shadows` DTO/Schema：运行字段仍是 uniform 热更，S05 预留字段沿用结构性层级且不接入渲染。两侧原有进展记录均保留。
- 共享太阳角直径的范围取运行路径原约束 `(0, 20]`，与 S01 原合同 `[0, 10]` 不完全相同，待协调员与 refactor 线程审定。见[合并审查](research/shadow-soft/merge-review/cf24cd2a.md)。本提交尚无 leehowpc 构建、定向回归或像素门禁结果。

## 2026-11-28 · SHADOW-SOFT 035–040：合并后构建与定向回归通过

- leehowpc / Windows 11、`dev-opt`，035–040 均在发布提交 `7598727f` 的同一干净源码树执行并退出 0。035 构建通过；036 的渲染器单测 72 项、软阴影合同 2 项通过（含冷热组装字节比对及 Naga 验证）；037 的世界热更单测 15 项、软阴影差分合同 1 项通过。037 忽略的 GPU 热更用例已由 040 显式执行并通过。
- RTX 5080 / DX12：038 软阴影 5 项通过，039 远景环定向 1 项通过（洞内与无远景环投影对照 0 px，接缝 RGB 通道和 180 对 361），040 热重载 1 项通过。040 原始 PNG 复算：热开启改变 47,802 / 230,400 px，热恢复对默认、热开启对冷启动均为 0 px。
- [同机位四联图、目检、作业 ID 及原件哈希](research/renders/shadow-soft/7598727f-dx12-hot-reload/README.md)。交 INTEG 判定正式 DX12 / release 无私包八机位默认关闭零差；Vulkan 未在此提交复验，未改正式基线。

## 2026-11-28 · SHADOW-SOFT：同步 `realism-2 abc0f7a2`

- 保留软阴影和 GPU 散布 S1 两侧的进展记录。软阴影的全着色器合同测试补录上游新增的 `GpuScatter`：保留 Naga 校验，将热组装结果与生产冷路径内嵌的 WGSL 逐字节比较。未改生产代码、世界配置或正式基线。
- runner 发布合并提交后派发 leehowpc `dev-opt` 构建和定向回归（035–040）。当前尚无该合并提交的构建或测试回执，正式 DX12 八机位像素门禁及 Vulkan 也未验证。

## 2026-11-28 · SHADOW-SOFT 033–034：合并构建及远景环 DX12 回归通过

- 已推送的合并候选 `42050dc9` 在 leehowpc Windows 11 的 `dev-opt` 合并构建通过（033，作业 `20261128-114014-27488-shadow-soft-8bb51e`，退出 0）。同一提交在 RTX 5080 / DX12 上的 `terrain_chunks_gpu` 定向回归通过（034，作业 `20261128-114422-8707-shadow-soft-8bb51e`，1 通过／0 失败／2 筛除）。
- 128×128 合成场景：旧不裁剪路径与开启软阴影后的裁剪路径相差 16,384 像素；开启裁剪与跳过远景环投影在洞内相差 0 像素；接缝中心 RGB 通道和为 180（阴影）对 361（无该阴影）。禁用 shader 裁剪和默认不裁剪分别复现 16,384 个变暗像素；恢复 shader 后与冷启逐字节相同，切回 OFF 后与初始默认帧逐字节相同。
- 定向用例只读回像素并记录数值，不导出审阅图。`test-1.log` 的 SHA-256 为 `0258ed121b9177cad51f4b5cd58c1b58a2fa9c6eddec6d54f3e857d1fd99503a`。正式 INTEG 无资产包 release 八机位门禁及 Vulkan 尚未验证，未更新正式基线。

## 2026-11-28 · SHADOW-SOFT 163717：恢复默认关闭时的地形投影路径

- 复算 leehowpc / DX12 的 1280×720 release PNG（`d59df814` → `0ad66968`）：Rivervale 的 `concept_castle`、`road_approach`、`dragon_orbit` 分别改变 23,068、285,589、4,857 RGB 像素，其余五机位为 0。变化区域与[历史远景环阴影深度裁剪对照](research/renders/shadow-soft/ab419b06/diff-review/README.md)一致；旧候选在默认关闭时仍对远景环跨近场内洞的投影块使用裁剪管线。
- 阴影深度绘制按当前帧的 `SoftShadows.enabled` 选管线：OFF 使用旧版不裁剪的深度管线，ON 才裁剪远景环内洞。不改世界配置、常驻重置、PCF 参数或正式基线。合成 GPU 用例保留洞内、接缝、热重载断言，并新增默认旧投影及切回 OFF 像素相等断言。
- 已解消与 `cc8101c9` 的进展文档冲突。合并后的 leehowpc 构建由 runner 发布后派发 033；新增 GPU 回归与八机位像素门禁尚未执行，不能记为通过。

## 2026-11-28 · SHADOW-SOFT 032：CLI 资产失败在合并基线复现

- leehowpc Windows 的 `dev-opt` 定向复跑（候选 `28432f79`，请求 032，作业 `20261128-100021-86236-shadow-soft-8bb51e`）执行 1 项：0 通过／1 失败、16 项被筛除、退出 101。与 030 相同，`assets::tests::resolve_reports_every_world_role_with_missing_advice` 在 `crates/agf-cli/src/assets.rs:203:9` 缺少 `prop:hay` 的缺失建议。
- 合并基线 `d59df814` 与候选 `0ad66968` 的独立 `dev-opt` workspace 作业（`20261128-070113-26655-integ-archvk-pre-302a6a`、`20261128-093723-22438-integ-shadow-pre-e75f2b`）均复现 CLI 与资产目录的相同断言；19 个失败名完全一致，新增 0、移除 0，两侧退出均为 101。未更改资产解析、测试断言或正式基线。八机位像素对照由 desk 单独执行，本条不是像素门禁结果。

## 2026-11-28 · SHADOW-SOFT 021–030：合并后定向验证

- 同一已推送候选 `0ad66968`：leehowpc Windows 的 `dev-opt` 合并构建通过（021）。渲染器 66 项单测、2 项阴影合同（含 WGSL 热／冷源码字节一致及 Naga 验证）、客户端 13 项定向 CPU 测试通过（022、024）；Luau `--require` 通过（027）。
- 同机 DX12：软阴影 GPU 5 项、地形 GPU 2 项通过（028、029；1 项地形性能测试保持 ignored）。023 在 Git 预检超时，未启动 PC 作业；028/029 分目标补齐。热重载 GPU 1 项通过（025），热开改变 47,802 / 230,400 px，撤销覆盖与默认、热开与冷启分别 0 px；[四张图、对照图与哈希](research/renders/shadow-soft/0ad66968-dx12-hot-reload/README.md)。
- 资产/CLI 套件分别 193/1/5、16/1/0（通过/失败/忽略；026、030），观察到的两个失败均与 PC 已登记基线同名；退出码仍为 101，结论仅覆盖本次定向范围，不替代 workspace 全量测试。
- Castle Dragon 与 Rivervale 的 release 八机位配对没有运行：现有 Windows 请求路线不能清空并打印三项资产环境变量，已交 desk 执行隔离门禁。未更新正式基线；INTEG 与 amax/Vulkan 待验。

## 2026-11-28 · SHADOW-SOFT 020：合并构建失败，已修正字段分类

- leehowpc 原生 Windows 上，合并提交 `9b4601af` 的 `cargo build --locked --profile dev-opt -p agf-client -p agf-cli`（请求 020，作业 `20261128-081643-90716-shadow-soft-8bb51e`）退出 101：`Renderer::reset_resident_request_state` 的穷尽解构漏列 `soft_shadows`（E0027）。该作业未运行 GPU。
- 将软阴影列入调用方逐世界／逐镜头写入的配置；保留穷尽解构，不在历史重置时抹掉已配置的阴影。由 runner 发布修复后派发 021，复跑同一构建。风险相关测试、八机位像素对照及 Vulkan 均未在修复提交上验证。

## 2026-11-28 · SHADOW-SOFT 131448：同步 `realism-2 d59df814`

- 解决场景捕获、地形阴影管线和进展文档冲突：场景捕获在当前机位的 LOD 上保留阴影覆盖和材质刷新；地形冷启动为普通与远景裁剪阴影管线传入上游缓存，热加载仍不向冷启动缓存写入。保留双方历史，未改变世界配置或正式基线。
- 旧提交 `be139cd3` 的 DX12 回执：Rivervale 017 只回收基线侧，候选退出 255；workspace-test 019 退出 143，没有完整回执，均不得计为通过。[016 的四张审阅图与同机位对照](research/renders/shadow-soft/be139cd3-dx12-hot-reload/README.md)为旧提交证据：开启软阴影改变 47,770 / 230,400 px，热恢复与基线、热开启与冷启动分别差 0 px。
- 合并后的 leehowpc 门禁：runner 发布后提交 020（`agf-client`、`agf-cli`，`dev-opt`）；当前无新合并提交的构建、DX12 像素或 Vulkan 结果。

## 2026-11-29 · Showcase S04：PC 构建及六项定向测试通过

- leehowpc / Windows 11：`a5fa367f` 的 dev-opt 构建（004）、四项库测试（005）及两项 DX12 合成场景 GPU 测试（006）均退出 0，合计 6 通过、0 失败、0 忽略；原始作业记录均匹配候选 SHA。旧 003 仅在 `81ad5c06` 通过 triplanar，第二项因 HEAD 变化未启动。见 [S04 验证状态](research/showcase-world/slices/S04.md#验证状态)。
- 这不是最新集成基座上的验收。`claude/realism-2@81f81740` 尚不含 ENG-ROCK 位表或 asset-lock atlas；待依赖与 desk 合并后复验，现有世界八机位像素门禁未运行。[Desk 回收索引](research/showcase-world/slices/S04.md#desk-回收索引)保留作业编号和结果哈希；004–006 无导出图像。

## 2026-11-29 · Showcase S04：修正材质位分配

- 沿用 ENG-ROCK 位表：24 预留给世界投影，25–26 给 WEATHER，27–28 给 S04。Rust 写入和 WGSL 读取同步，保留原 detail 用例，并增加 16 种 WEATHER/detail 组合检查和 Rust/WGSL 常量对照。组合测试模拟 WEATHER 位，不代表本片已接入天气。
- leehowpc dev-opt 构建和定向测试走提交后请求 004–005，结果待回收。先等 `31eb086f` 进入 `claude/realism-2`，再由 desk 合并并复验；atlas 依赖、GPU 像素门禁未在此工单完成。

## 2026-11-28 · Showcase S04：材质细节切片，待审查和 PC 门禁

- 移植模型清单细节层、UV/world triplanar 采样及缓存差异检查。保留 wind/impostor 位和 WEATHER 预留位；缺少 detail 图的材质仍走原路径。
- [S04 切片](research/showcase-world/slices/S04.md) 附引擎差量和针对 asset-lock resolver 的依赖补片。补片须在资产解析器进入目标后应用和验证，不另外引入解析器。
- 静态补丁检查已完成；leehowpc dev-opt 构建、CPU/shader 定向测试和 GPU oracle 由 runner 提交后安排（001–003），暂无运行结果。现有世界的字节级像素一致性尚未验证。

## 2026-11-28 · GPUSCATTER-S2：INTEG 合并候选

- 在 S1 基线 `abc0f7a2` 上集成 `c818a6c0` 的 S2 增量，解决散布着色器的冷热入口登记冲突，保留默认关闭，不包含 S3。源码差分和提交后请求见[合并说明](research/gpu-scatter/integ-s2-merge.md)。合并候选 `88d617bf` 的 leehowpc 请求 001–003 均退出 0：构建完成、渲染库 72 通过、定向测试 4 通过 / 2 个 GPU 集成用例忽略。见[作业与凭据哈希](research/gpu-scatter/integ-s2-validation.md)；完整 INTEG 门禁仍待 desk。
- 同步 Showcase S01 基座 `cf24cd2a` 后，leehowpc 在新候选 `441fcc97` 上复验 004–006，均退出 0：`dev-opt` 构建完成、渲染库 72 通过（含冷热着色器逐字节一致与 Naga 校验）、`gpu_scatter` 定向 4 通过 / 0 失败 / 2 个真实 GPU 用例忽略。[新候选作业与凭据哈希](research/gpu-scatter/integ-s2-validation.md#showcase-s01-合并后复验)；001–003 仅属于旧候选。本轮无渲染输出，正式 INTEG 门禁仍待 desk。
- 同步 `realism-2 81f81740` 后，leehowpc 007–009 在候选 `cf4163b2` 全部退出 0：构建通过、渲染库 79 项通过、定向 4 项通过 / 2 个真实 GPU 用例忽略；无渲染输出。[作业、哈希与门禁范围](research/gpu-scatter/integ-s2-validation.md#同步-realism-2-81f81740-后复验)。S2 源码已随 `441fcc97` 合入，不需重复合并；新增的逐世界 digest 仍由 desk 核对。

## 2026-11-28 · Showcase S01：合并后 PC 构建与定向回归通过

- leehowpc / Windows 11 在合并提交 `142664fe`（基座 `abc0f7a2`）上完成 `dev-opt` 构建（012）与四项测试过滤（013），全部退出 0；32 次通过（28 个不同测试）、0 失败、0 忽略，18 个示例世界（7 个继承）均通过解析与自比较。见[实测命令、作业 ID 和凭据哈希](research/showcase-s01/153334-autocollect.md)。
- PBR 子进程换包、S01 和 GPU 散布的冷热回归均通过。本批没有 GPU 渲染；人工解冲突待协调员与 refactor 审查，正式工作区、DX12 八机位零差、Luau、独占 UI 性能仍由 desk 执行；Vulkan 未验证，未开启 S02。

## 2026-11-28 · Showcase S01：旧基座复验零像素差，待合并后门禁

- leehowpc / DX12 / release / 4× MSAA：当前实现候选 `2c8dabee` 和诊断前 `cb986b68` 相对 `cc8101c9` 均为 8/8 主图和 4/4 构图 PNG 零差；旧失败点 Rivervale `dragon_orbit` (248, 672) 本轮三个版本均为 RGB (59, 66, 76)。旧失败 `5824a133` 的证据保留；本轮没有重跑该提交，不能据此归因或确认某个改动修复了该像素。
- `2c8dabee` 的 `dev-opt` 全工作区为 578 通过 / 19 失败 / 18 忽略，退出 101；19 项失败与 `ac13bff1` 登记基准逐名一致，新增 0、消失 0，S01 冷热一致性通过。
- [原图比较与作业记录](research/renders/showcase-s01/202143-recheck.json) · [同镜位差异定位图](research/renders/showcase-s01/202143-dragon-orbit-comparison.jpg)。JPEG 为无私有包 INTEG 对照截图，不作私有资产视觉验收；判定仅来自原 PNG。
- 复验仍基于 `cc8101c9`；desk 的远端集成基座已到 `abc0f7a2`。需由 desk 合并并按合并结果重做 leehowpc 构建、工作区逐名、8 相机零差、Luau 与独占 UI 性能门禁；未合并、未开启 S02，amax/Vulkan 待补。

## 2026-11-28 · Showcase S01：首次像素门禁失败（历史记录）

- leehowpc / DX12 / release / 4× MSAA 的旧集成候选 `5824a133` 相对 `cc8101c9`：Rivervale `dragon_orbit` 的河面 (248, 672) 从 RGB (59, 66, 76) 变为 (59, 67, 76)，其余 11 张 PNG 全零差（含四张构图图）。同工作树基座回放及独立工作树冷构建回放均 12/12 零差。
- [逐图像素与作业记录](research/renders/showcase-s01/184000-pixel-dump.json) · [同机同镜位审图](research/renders/showcase-s01/184000-dragon-orbit-pair.jpg)。审图能看出河面位置和主体，下缘裁切部分城墙，没有前景遮住主体大半；JPEG 不用于判定像素。
- 该差异已定位到坐标，尚未定位到产出它的渲染阶段。未修改生产代码、容差或基线。最新测试隔离候选尚未在原条件下重渲；已把等条件复验与分界提交交给 desk，S01 不放行，S02 未开启。

## 2026-11-28 · Showcase S01：集成库测试环境隔离

- leehowpc 的 `dev-opt` 工作区门禁在 `5824a133` 上报告 20 项失败，较基准的 19 项新增 `s01_world_fields_hot_and_cold_match`。最符合证据的原因是并行 PBR 热重载测试改写库测试进程的资产环境，而 S01 的场景哈希覆盖使用该环境生成的松树材质和纹理。
- PBR 回归改由独立测试子进程持有资产配置，保留原地换包、热重载和冷热字节级对照。S01 的全场景哈希断言不变，失败时额外报告应用／还原阶段与分项哈希。生产代码和场景数据未改。
- leehowpc 已在 `22eba799` 回收定向请求 `010`（1 通过、0 失败）和全库请求 `011`（119 通过、17 失败、4 忽略）。S01 冷热一致性与 PBR 换包均在全库中通过；17 项失败与历史库基准名单完全一致，退出码仍为 101。[实测与凭据哈希](research/showcase-world/slices/S01.md#库测试隔离复验工单-133949)。正式集成门禁由 desk 执行。

## 2026-11-28 · Showcase S01：合同字段诊断通过 PC 构建与定向测试

- 世界构建对有值但未接线的合同字段逐项报告路径和消费切片，不修改场景、Schema 或渲染行为。见 [S01 字段归属](research/showcase-world/slices/S01.md#尚未接线的世界字段工单-173300)。
- leehowpc / Windows 11 对候选 `3d0d5664` 完成 `dev-opt` 构建（`008`，Cargo 52.90 s）与定向测试（`009`，14 通过、0 失败）；两条新增诊断回归通过，17 个示例世界（含 6 个继承）均能解析且自比较无变更。见 [S01 实测作业与凭据哈希](research/showcase-world/slices/S01.md#合同字段诊断回收工单-122936)。
- 本次未运行渲染、像素对照或全工作区测试。正式 INTEG 门禁由 desk 执行；尚未合并，不开启 S02。

## 2026-11-28 · Showcase S01：PACKFP 合并构建通过

- 合并候选 `cb986b68`（PACKFP 基线 `cc8101c9`）的 leehowpc `dev-opt` 构建请求 `007` 退出 0：Cargo 51.00 s，desk 构建阶段 114.803 s。见 [S01 作业记录与凭据哈希](research/showcase-world/slices/S01.md#packfp-合并构建回收工单-121809)。
- 该请求只构建 `agf-client` 和 `agf-cli`，未运行测试或渲染；此前 12 项定向测试仍归属于合并前的 `acd8cfc9`。正式 S01 INTEG 门禁由 desk 在 WBC s5 之后执行，S02 尚未开始。

## 2026-11-28 · Showcase S01：世界合同补片通过 PC 构建和定向测试

- [世界合同补片账本](research/showcase-world/slices/S01.md#世界合同补片工单-161016)覆盖天空曝光、相机构图来源、道具、模型库、地表、阴影/调色、云与天气族。保持严格 `agf-world/0.1`，未改世界数据或启用后续渲染功能。
- leehowpc 对 `acd8cfc9` 完成 `dev-opt` build `005` 和 test-filter `006`，均退出 0。12 项定向测试通过：17 个现有示例世界（含 6 个继承）全部由正式 Rust 加载器读取，自比较均为 `None` 且无变更字段；非法输入、旧格式和 CPU 热/冷一致性回归亦通过。见[作业与证据摘要](research/showcase-world/slices/S01.md#leehowpc-回收工单-111344)。
- 本轮无渲染或像素证据，也未运行全工作区测试。正式 INTEG 门禁和合并由 desk 执行；S02 尚未开始。

## 2026-11-28 · Showcase S01：资产测试通过，示例世界门禁受阻

- 将采购顺序、套件锁记录和 demo-only 许可接到现有资产入口；保留策略继承、原有资产索引与纹理缩放限制。不引入实时采购工具或渲染行为。
- [S01 hunk 账本和残差](research/showcase-world/slices/S01.md) 记录来源、未迁移功能和兼容约定。leehowpc 上 `5d9f0632` 的 `dev-opt` 构建（`001`）通过；`002` 的测试编译报 E0277。修正后在 `dbcb78ff` 上复测：`003` 编译通过，7 项资产/CLI 测试通过，1 项世界回归失败；`004` 单独补跑原有父子策略继承断言，1 项通过。
- `showcase-v6.world.json` 已在基准中含严格世界 Schema 未接受的天空曝光与构图字段。世界回归未完成，不能判定全部世界自比较为 `None`。S01 不修改场景、不放宽 Schema；由 desk 确认可配对的世界数据和实现基准后重跑。PACKFP 后的正式集成门禁仍由 desk 执行。

## 2026-11-28 · ENG-GROUND：同步 realism-2 `441fcc97` 后的 PC 验证

- leehowpc 原生 Windows 11 验证合并提交 `789136187be8e2e08d21b6aea466da728cfe87b0`（父提交 `3fabdddc`、`441fcc97`）；两份 LPC 记录均为源树 `94ed863686bc9ff1134e6a6b18533b5edd611b2f`、`dirty=0`，未请求 GPU。
- 请求 `008`：`cargo build --locked -p agf-client -p agf-cli --profile dev-opt` 退出 0。Cargo 构建 **1m 19s**；desk 端到端 **1005.633s**（含等待；009 先占用同一工作树）。
- 请求 `009`：`cargo test --offline --locked -p agf-client --profile dev-opt --lib profile_cam` 退出 0。Cargo 测试编译 **11m 56s**，用例执行 **0.01s**；**2 通过 / 0 失败 / 0 忽略 / 142 筛除**，desk 端到端 **808.345s**。原始运行日志确认 `check_args_skips_unused_default_profile_cams_when_profile_frames_zero` 和 `scene_gate_checks_capture_and_explicit_profile_cameras_with_profiling_disabled` 均通过。

  | 请求 / 作业 | desk 回执 SHA-256 | LPC 记录 SHA-256 | PC `run.log` SHA-256 |
  | --- | --- | --- | --- |
  | 008 / `20261128-180709-45272-eng-ground-3c0e88` | `c9669e1043040b7b09ee56dd6ac095e8ca22a3cdc34edf13f9bc00e0efa2fa11` | `768973dcf78a3cfb102b9d645e7de5a31875a3edb38d81adf1116265de50c848` | `259d9a9a678335fcbd7f28e609310167ea731aff4af0a2daf0b814cbc799415f` |
  | 009 / `20261128-180709-45048-eng-ground-3c0e88` | `c2f25bfe5568da48a793e8697c9c586591471326eabd2762e2781f941caf6194` | `4e37ae4f713b19d821aeb8dda978da5f9d14b566c5599578c0246641304cbcfd` | `dd10140191b868cc5a1c09d33dc5c8107248afa969b11cb69221935e77711e28` |

- 仅通过构建与 CPU 定向测试，没有新渲染图像。历史 amax/Vulkan 图像不覆盖本次候选。全工作区、Windows/DX12 八机位像素对照、Luau 和独占 UI 性能仍待 desk/INTEG；Vulkan 未复验。

## 2026-11-28 · ENG-GROUND：同步 realism-2 `cf24cd2a` 后的 PC 验证

- leehowpc 原生 Windows 11 使用干净快照验证合并提交 `161ca299108385bd23f3f9241b1a09e04869a4a9`（父提交 `e2c2e86f`、`cf24cd2a`）。请求 `006`：`cargo build --locked -p agf-client -p agf-cli --profile dev-opt` 退出 0，Cargo 构建 5m 36s，desk 端到端 425.203s（含等待）。
- 请求 `007`：`cargo test --offline --locked -p agf-client --profile dev-opt --lib profile_cam` 退出 0。编译 51.96s，测试执行 0.01s；**2 通过 / 0 失败 / 0 忽略 / 142 筛除**，desk 端到端 555.907s（含等待）。原始日志确认实际运行了默认 profiling 镜头跳过用例 `check_args_skips_unused_default_profile_cams_when_profile_frames_zero` 和实际镜头文件回归 `scene_gate_checks_capture_and_explicit_profile_cameras_with_profiling_disabled`。

  | 请求 / 作业 | desk 回执 SHA-256 | LPC 记录 SHA-256 | PC `run.log` SHA-256 |
  | --- | --- | --- | --- |
  | 006 / `20261128-165031-56985-eng-ground-3c0e88` | `bf7c1ce8ad87e92b20af8f0f09fca26da353c83fe6bfaa65480fec4dfcea583e` | `471b7763fd9f6cfd40578706d04c703650727559501ebc86f22914b4bae4e56c` | `18497083e8954bfea8e74354fd34d8afb4614fec89395f29f6baa7dc2de5e8c3` |
  | 007 / `20261128-165031-56986-eng-ground-3c0e88` | `c0aef02cab092f90d4bed87b69f2a7e8536ae73950dcdc252192a71e0be1a226` | `42c86289e3f6187c75e8725fe10f140ce9a8e63855fc2f8086fa712747aac87a` | `55e2874ec7795e49f4f8216d31b05ae088f77ad8f134d9f51860be68a34a602a` |

- 本轮只执行构建和 CPU 定向测试，未运行 GPU 捕获，不新增评审图。历史 amax 图像不覆盖本次合并。候选 `161ca299` 交 desk/INTEG；全工作区、DX12 八机位像素对照、Luau、独占 UI 性能和 Vulkan 均未在本轮验证。

## 2026-11-28 · ENG-GROUND：同步 realism-2 `abc0f7a2`

- 镜头预检保留上游 `45000276` 的显式值校验：`--only` 和显式 `--profile-cams` 始终检查；`--profile-frames 0` 仅跳过未显式提供的默认 profiling 镜头。保留本车道的实际镜头文件回归，覆盖关闭 profiling 时的显式值和捕获镜头；未修改渲染运行路径。
- 合并提交 `2501415014f9e15bd0fbcc87e65ba8f4afe43598` 在 leehowpc（Windows 11，CPU 作业）通过两项 `dev-opt` 验证：desk 请求 `004` 的 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` 退出 0，Cargo 耗时 1m 08s；`005` 的 `cargo test --offline --locked -p agf-client --profile dev-opt --lib profile_cam` 退出 0，两项镜头预检均通过（2 通过 / 0 失败 / 0 忽略 / 137 筛除，测试执行 0.02s）。测试冷编译耗时 13m 19s，不与后续增量构建做性能比较。
- 原始凭据（作业 ID，依次为 desk 回执、LPC 记录、PC `run.log` 的 SHA-256）：

  | 请求 / 作业 | desk 回执 | LPC 记录 | PC 运行日志 |
  | --- | --- | --- | --- |
  | 004 / `20261128-143718-93960-eng-ground-3c0e88` | `4b2dc2d00fb99c1ec47251c1b9f74a984710992702ad9ee4584a70efa767cb0f` | `04d39c47c1ba387584462d5122a2e3f9fd72a8aab7658bc5d91092709208f71e` | `3608c7472f7e3a6020091fab4c0ca88b8ff7870c0b1f3e613e4726f948b187e8` |
  | 005 / `20261128-143718-93926-eng-ground-3c0e88` | `fd8cdd32306151f494240fc277c233265fb773943a596c8526219731605842ef` | `aa9f8b9052ca3986b07a565a492656b4048dcf9d96b8347564f3efe79d2faffd` | `7dbdf0e48023b3ad8445b613ec053853eb57d0545b717e905c6bd8ec63de13fa` |

- 本轮未执行 GPU 捕获、像素对照或全工作区测试，不新增评审图。下方旧 amax 证据不覆盖此次合并；`25014150` 的合并差异涉及 crate 测试，尚待 INTEG 和重构线程复核及完整门禁。

## 2026-11-27 · ENG-GROUND 0001：scene-gate 窄片像素复核

- `a8b60cc8` 只修正 `scene-gate` 的镜头预检：`--profile-frames 0` 时不检查 profiling 镜头，捕获镜头继续检查；回归见 `crates/agf-client/src/scene_gate.rs:1331`。
- amax/Vulkan 同一 GPU1、pack-free、640×480、单采样，`25e5087a → a8b60cc8` 的 Rivervale 与 Castle Dragon 各四个镜头均为 **0 变化像素、0 最大通道差、0.0 平均绝对通道差**。原 desk 请求只完成基线；从原作业取回后由 desk 只补候选。见 [实测摘要和原图哈希](research/renders/eng-ground/autocollect-evidence.json)、[Rivervale 比较图](research/renders/eng-ground/002-comparison.jpg)、[Castle Dragon 比较图](research/renders/eng-ground/003-comparison.jpg)。`road_lookup` 是仰视回归机位，只保留像素结果和原图哈希，不作城堡评审图。
- 两轮 amax CPU 工作区测试均为 **481 通过 / 2 已知失败 / 10 忽略**、退出 101，镜头预检回归均通过；desk 各排除 4 项 GPU 测试。950 原始新增/移除各 2 来自 amax 名单缺少目标前缀；核对测试名与首轮后无新增。
- 碎石分流与远景草地 `2485d361` 未移植：指定基线缺 Ground Map 接线。INTEG 确认基线与合成顺序后再补默认关闭的 shader 行为及其验证；本次像素证据不覆盖该功能或 Windows/DX12。

## 2026-11-28 · GPUSCATTER-S1：INTEG 合并候选

- INTEG 在 `1e9c4868` 的 workspace 复验中发现 1 项新增失败：渲染库的冷热 WGSL 一致性测试已经通过 `GpuScatter` 的磁盘组装和 Naga 校验，但其结果匹配未登记 `GpuScatter` 的 `Single` 形式。修复提交 `7c2ddae7` 补录该分支并与生产冷路径内嵌的 `gpu_scatter.wgsl` 逐字节比较，只改测试，不改 shader 或运行时。leehowpc 请求 `006` 的 `dev-opt` 渲染库全量复验退出 0，70 通过 / 0 失败 / 0 忽略 / 0 筛除，原失败用例通过。见[作业与凭据哈希](research/gpu-scatter/integ-s1-retest.md#006-渲染库全量复验)。完整 INTEG 门禁仍待 desk 在集成候选上复跑。
- 将 `7dda7acf` 的 GPU 草散布 S1 合到 `cc8101c9` 的候选工作树，保留 PACKFP 资产策略继承与热重载，默认不开启 GPU 散布。三个冲突块的处理见[合并说明](research/gpu-scatter/integ-s1-merge.md)。
- 合并提交 `2699c00d` 的 leehowpc `dev-opt` 构建请求 `001`（作业 `20261128-122846-28366-integ-gpu-scatter-s1-e31a29`，desk 请求 1137.138 s）及定向测试请求 `002`（作业 `20261128-122846-28525-integ-gpu-scatter-s1-e31a29`，1229.642 s）均退出 101：S1 新增了 `ShaderUnit::GpuScatter`，但目标分支的冷源匹配缺少该注册项，`agf-render` 报 E0004。首次测试过滤的编译未通过，无测试执行；第二个过滤未启动。
- desk 结果 JSON 的 SHA-256：`001` 为 `8b9b50c521479508098b7944e9a2701e024282ef9fd6ae7f03da97eaf637c9f8`；`002` 为 `19056f886306e08b6757020b9387c04560a3673b2cf522095f63ca6c44844810`。
- 修复提交 `661219c4` 补录同一内嵌 WGSL 文件及冷热共用入口，不改变默认关闭、着色器内容或渲染路径。leehowpc `dev-opt` 复验：003 构建退出 0；004 的 `gpu_scatter` 4 通过 / 0 失败 / 1 忽略（真实 GPU 集成），`world_hot` 15 通过 / 0 失败；005 的冷热源字节、入口元数据及 Naga 校验 1 通过 / 0 失败。没有渲染或图像输出。见[复验命令、作业 ID 和凭据哈希](research/gpu-scatter/integ-s1-retest.md)。完整 workspace、默认关闭的 DX12 八机位差分、Luau 与独占 UI 性能门禁仍由 desk 执行；Vulkan 待验证。

## 2026-11-28 · ARCH-M1-PACKFP-ONLY：隔离 GPU 测试的资产环境

- INTEG 的 leehowpc / DX12 历史原图复核：`d59df814` 冷帧、常驻首帧和 `70ee51b8` 冷帧的 640×360 RGBA SHA-256 均以 `cb3a6249` 开头；`70ee51b8` 常驻首帧为 `39b258c6`，与冷帧相差 116,432 像素、最大通道差 199。参见[带提交与主机标记的同机位对照](research/renders/arch-m1-packfp-only/132733-historical-cam0.jpg)；树木完整可见，只有失败帧中树叶和树皮变为黄褐色，符合并发 PACKFP 测试的第二版夹具配色。
- `hot_reload_gpu` 的 PACKFP 测试原先改写整个测试进程的 PBR、PBR overlay 和 prop 库环境，导致同进程的 shader-hot 用例可以在冷帧和常驻帧之间切换资产。现仅在子进程启动时指定夹具环境；同一子进程完成常驻 v1 → v2 自动重载，随后再启动独立的 v2 冷进程比较。保留原精确像素、热重载和耗时断言，并增加 shader-hot 首帧不应触发资产包重载的检查；不修改生产代码或 shader。
- 修复前、与失败候选引擎源码相同的提交 `e1eb8123` 上，leehowpc / DX12 单用例请求 `017`（作业 `20261128-082905-7534-arch-m1-packfp-only-33d229`）完成：退出码 0，1 通过 / 0 失败 / 2 筛除，测试 169.85 s；冷帧和常驻首帧的 RGBA SHA-256 均以 `cb3a6249` 开头。过滤掉 PACKFP 伴随测试能消除历史首帧失败；这不是修复提交的整套验证。
- 修复提交 `2cfd73b1` 的 leehowpc / RTX 5080 / DX12 全目标 GPU 回归请求 `018`（作业 `20261128-083615-44963-arch-m1-packfp-only-33d229`）通过：`dev-opt`，两条实际 GPU 场景及两个顶层 helper 通过，0 失败，151.03 s。原始 PNG 独立复算：shader-hot 冷帧与常驻首帧 0 px；PACKFP 常驻 v1 → v2 改变 64,282 px，常驻 v2 与独立冷进程 v2 为 0 px。见[回收证据、目视核对和哈希](research/renders/arch-m1-packfp-only/083607-summary.md)。正式 INTEG 第 5 行由 desk 以修复提交复跑；本次通过不代表正式门禁通过或已经合并。

## 2026-11-28 · ARCH-M1-PACKFP-ONLY 同步 ARCH-VK `d59df814`

- 保留 PACKFP 常驻检查、指标及缓存失效；磁盘重载将世界 JSON、继承链策略与资产包变化合为一次重建。热重用机位保留资产包检查；ping 保留后端与 GPU 票据后端信息。
- 完整重建和仅资产包重建都设置 `materials.pending = true`，保留有序材质命令，由现有绘制路径针对实际选中的 LOD 网格应用；不再调用旧的立即重放逻辑。原常驻回归改为验证目标暂缺时重建成功、恢复为新网格时原命令仍生效。
- 合并提交 `70ee51b84e8ab5d14fcbda37a75f9184149abd24` 的 leehowpc / Windows 11 构建请求 `016` 通过：`cargo build --locked -p agf-client -p agf-cli --profile dev-opt`，作业 `20261128-072800-90575-arch-m1-packfp-only-33d229`，退出码 0。Cargo 增量构建 1m48s，desk 构建阶段 172.216s、请求端到端 174.793s。LPC 确认源码树 `61edfa4fd4973313f4555c406fa1c6a9988a0035`，无未提交改动，未获取 GPU 票据。
- 原始凭据 SHA-256：`016.json` 为 `d595fc30647cb7195c100dbbf1af66ba80883bb585c71c6972fd5cf3dbba0c8d`；`build.log` 为 `7aaa6bae72d6a8afe6c6e1f8ec753f681fbd887db4432399eb4ffc9e3c616229`；`lpc-run.json` 为 `824a70344ef21093c05259422e8cbf3905c2c5bffc74d1a1dad4546b81ecba08`。
- 本作业仅编译，未执行测试、渲染或像素比对，无图像可归档。合并构建通过不替代 INTEG 第 5 行验收，车道仍等待 desk 门禁。

## 2026-11-28 · ARCH-M1-PACKFP-ONLY 合并候选

- 将 PACKFP 的资产包指纹检查接入 M1b 常驻会话；复用的 `scene_gate` 即使世界 JSON 未变也检查资产包，JSON 和资产包同时改变时按一个重建计划处理。保留两侧原测试，并用不触发 GPU 的相机加载失败路径覆盖 `scene_gate` 渲染前刷新。
- 合并提交 `0d8be1d995614899b662b697cdbe1bf824e18659`（父提交 `60397b18` 与 `0e4867d3`）的 leehowpc / Windows 11 构建请求 `013` 已通过：`cargo build --locked -p agf-client -p agf-cli`，作业 `20261127-224609-39162-arch-m1-packfp-only-33d229`，退出码 0；Cargo 的 `dev` 档耗时 2m30s，desk 请求总耗时 446.672s（含排队和同步）。LPC 确认源码树 `5ec96f3ead23319747292611091854f7929f0595`、无未提交改动，未获取 GPU 票据。
- 原始凭据 SHA-256：`013.json` 为 `5d1b8572982530346478271f81cb83d09d6be4986656abadd0959e7a89e5e72d`；`build.log` 为 `563fbfbaee718793ff00dd1f8887f4a19c4566574cece40f12ecc5593b8222bf`；`lpc-run.json` 为 `42a90ea413924f49f29120257ed0fe7f8d9d28e91007e87419b2529616bf0c29`。
- 同一合并提交的 `cargo test --locked --profile dev-opt -p agf-client` 尚无执行结果：desk 提交接口未暴露此测试档，请 desk 执行并回填作业与测试统计。构建未运行测试或渲染，没有新图像可归档；INTEG 第 5 行未验收。
- 合并审查后续：明确常驻 `reload` 的磁盘世界重载与独立资产包检查互斥；测试覆盖磁盘 JSON 与资产包同时变化及无变更时各计一次。结构重建与仅资产包重建都会把材质编辑重放失败记入世界和响应诊断，不中断重建；新增常驻协议回归测试。
- 修复提交 `3f79df6b71f6d8aa6ea13829a7d354d952794733` 的 leehowpc / Windows 11 构建请求 `014` 通过：`cargo build --locked -p agf-client -p agf-cli`，作业 `20261128-034504-89016-arch-m1-packfp-only-33d229`，退出码 0。Cargo `dev` 档耗时 10.50 s；desk 构建阶段 71.777 s，整个请求 73.302 s。LPC 源码树 `07c7ed34966ad4f0ebbb370de23f4f80e5a3c643`，无未提交改动和 GPU 票据。
- 请求 `014` 的 SHA-256：`014.json` 为 `0ec423650ba4891cb23c66b1479423b46d9eb97cc8f8853beb4f8eb24bfe0064`；`build.log` 为 `385dcd74b356a140a58dddd2cc6b16c8902b2218285084603ea2745130a79185`；`lpc-run.json` 为 `34f499537c1ffd7ba7df999ae21223dca801595e9f611d813df341f877058560`。
- `014` 未执行测试或渲染，未产生图像。两项新增/更新的 `dev-opt` 回归尚无实测结果，已交 desk（可由包含该修复的 INTEG 工作区门禁提供逐项结果）；INTEG 第 5 行仍待门禁。
- 合并提交 `aa6983ceb58cb9273ad9610f727e2aec2dd14a62`（父提交 `10878c2b`、`7a416175`）的 leehowpc / Windows 11 构建请求 `015` 通过：`cargo build --locked -p agf-client -p agf-cli`，作业 `20261128-040945-72482-arch-m1-packfp-only-33d229`，退出码 0。Cargo `dev` 档 48.15 s；desk 构建阶段 357.669 s、整个请求 359.078 s。LPC 源码树 `24ace86a08027060799ab6f87be75fd7cf3068e4`，无未提交改动，未获取 GPU 票据。
- 请求 `015` 的 SHA-256：`015.json` 为 `9b5a7db69bdfb99a0456f3c175046706468099bf9f9e356f06a5eade43d1839a`；`build.log` 为 `163cf1f06e81c958c6b1b98dd8fa8dfdc76e0d46075f98e90ae4c6efa01b81c9`；`lpc-run.json` 为 `ad75bae37589f8c17318e5480b598f0c1c66bffa85753482ef27e1b3d7026498`。
- desk 另在合并前的 `10878c2b` 上执行 `cargo test --locked --profile dev-opt -p agf-client --test pack_fingerprints resident_session_watches_packs_on_every_request_and_reports_quick_check_cost`。作业 `20261128-040618-3585-arch-m1-packfp-only-33d229`，退出码 0，1 通过 / 0 失败 / 0 忽略 / 5 筛除，测试 3.05 s。此结果不替代 `aa6983ce` 上的回归；未找到材质重放诊断回归的完结结果。`015` 未运行测试、渲染或像素比对，未产生图像；INTEG 第 5 行仍待门禁。

## 2026-11-28 · ARCH-VK 材质热编辑压缩

- 同一个对象选择器及部件的较新编辑覆盖较旧编辑中的同字段。保留其余字段的位置，使通配符、对象前缀和共享网格上的覆盖仍遵循提交顺序。每次绘制仍针对当前 LOD 网格解析生效材质。
- 定向测试覆盖 50 次重复设置、RGBA 与独立 RGB/alpha 的优先级、共享网格、不同部件和 LOD 切换。性能采样在 Showcase v6 的 `hero_castle` 机位比较同一选定网格的 50 条未压缩命令与压缩命令，记录 CPU 解析的 p50、p95 及主机负载。
- `ARCH-VK/954` 在 leehowpc 对 `e7955151` 执行 `cargo test --no-run --offline --locked -p agf-client --profile dev-opt --lib material_uniform`（作业 `20261128-072748-86596-arch-vk-67f3e8`）。编译退出 101：`serde_json::json!` 中的数组值直接接 `.map(...)`，宏不接受该写法。测试未运行，无计时或渲染产物。已把环境变量状态数组移到宏外计算，不改变字段、断言或采样；同一测试由 `ARCH-VK/955` 在修复提交推送后复验。
- `ARCH-VK/955` 在 leehowpc 原生 Windows 11 对干净的 `38e21b7c` 复验（作业 `20261128-072948-29608-arch-vk-67f3e8`）。`dev-opt` 编译通过（37.09 秒）；执行 `cargo test --offline --locked -p agf-client --profile dev-opt --lib material_uniform -- --nocapture`，结果 2 通过、1 失败，退出 101。日志显示压缩用例在进入 Showcase v6 计时前加载世界失败：当前 Schema 不接受 `atmosphere.scattering.sky_exposure_ev` 和 `cameras[11].frame_dressing` 条目中的 `asset` / `variant`。失败发生在场景装载，不在材质断言。
- Showcase 的 50→1 指令、形状数、命中部件数及 p50/p95 均未取得实测；未进入计时，也未获得计时前后整机 CPU 样本。原始日志保留在 desk 回执，未运行渲染或像素比较。下一步由 Desk/INTEG 确定契约匹配的 Showcase v6 场景和引擎版本，再按相同命令复验；不放宽 Schema，也不以不同场景代替该性能证据。

## 2026-11-28 · ARCH-VK 同步 realism-2 `511edd21`：待 desk 门禁

- 热世界同时保留资产策略整链指纹与有序材质编辑。完整重建成功后更新策略指纹，并标记材质待上传，由现有路径在选定机位的实际 LOD 网格上重新解析；不恢复已替换的旧网格覆盖表。
- 仅解决合并冲突；runner 完成提交和推送后，desk 在实际合并提交上执行 leehowpc 构建与 INTEG 门禁。此处不作为构建、像素或 Vulkan 的通过证据。

## 2026-11-28 · ARCH-VK 同步 realism-2 `d8d95e3c`：待合并审查

- 合并前 `e7cba60c`：desk 回报材质 LOD CPU 测试 2/2（作业 `20261128-050542-23440-arch-vk-67f3e8`）；leehowpc 原生 Windows / DX12 的回收 GPU 测试 1/1（作业 `20261128-050712-56227-arch-vk-67f3e8`），回收前后改变 41,100 px，恢复与独立冷会话差 0 / 230,400 px，最大通道差 0，RGB SHA-256 相同。这是合并前证据。
- 树木替身按风场延迟创建特化管线；主绘制、预通道和投影仍使用相同特化值。正常加载与延迟创建共用可选设备缓存，热编辑重建保持不使用持久缓存。`lighting.rs` / `realism.rs` 的特化辅助函数同时接收常量和缓存，避免自动合并后的未绑定变量。
- [渲染器合并差异](research/arch-vk/merge-review/100906-merge-d8d95e3c.diff) 留给 Refactor 审查。按工单的非平凡冲突停点，本轮未提交合并候选的 leehowpc 构建请求；Vulkan、合并后 DX12 像素和 INTEG 门禁均未运行。

## 2026-11-28 · ARCH-VK 同步 realism-2 `7a416175`：构建门禁通过

- leehowpc 原生 Windows 11 在干净的合并提交 `94b513091417f972b5d53cd333a9f4f8f9ccda8a`（tree `253a1c7c868b74f9adb53a45656acc2e645018f8`）执行 `cargo build --locked -p agf-client -p agf-cli`。请求 `ARCH-VK/952`、作业 `20261128-040933-68264-arch-vk-67f3e8`，退出 0。Cargo `dev` 增量构建耗时 1 分 48 秒；desk 请求端到端 216.714 秒。
- SHA-256：`952.json` 为 `a510b69d40242af135cb2c49ac336eacafb8429830969d8cbb7be78fced7bb30`，`build.log`（desk 转录）为 `f3fc8e8a18591c3c5c55eca230d1c79a73a166cc764a2afedeab76d95c451e91`，`lpc-run.json` 为 `9e0b65693649880a534aa7fde2fb46fbe5ba859e33594660daca8e6e8c857cef`，`run.log` 为 `9a0548faf90d1d944981c192b513bb7c9e24f15c5a06c678ef425ae137eb47d9`。原件保留在 desk 与作业归档。
- 本作业只编译，不取 GPU 锁；记录中的 DX12 是平台默认后端，不是运行证据。没有渲染图或像素对照；GPU 回归和 Vulkan 尚未由本作业验证。后续如需合入更新的集成头，由 desk 执行合并和 INTEG 门禁。

## 2026-11-28 · ARCH-VK 同步 realism-2 `0e4867d3`

- 合并保留 M1b 常驻会话 v2（预装世界、就绪文件、排队让票、外部回收后重建）与 ARCH-VK 后端绑定、票据隔离及 Vulkan 管线缓存。票据复用前先检查 helper 是否存活；重建后的第一帧全量应用材质覆盖，避免沿用旧设备的脏位。
- 构建门禁通过：合并候选 `c3ade5d15ad908604f035f44b413c9cc2f1e3607`（tree `019e38c7244341d089fa158364d46ab753ebac91`，无脏改动）在 leehowpc 原生 Windows 11 执行 `cargo build --locked -p agf-client -p agf-cli`（`ARCH-VK/951`，作业 `20261127-224457-16804-arch-vk-67f3e8`），退出 0。Cargo `dev` 冷构建用时 2 分 34 秒；desk 请求端到端 326.937 秒。回执的默认后端为 DX12，作业未取 GPU 锁，不代表 GPU 运行通过。
- 原始文件保留在 desk 与作业归档；SHA-256：`951.json` 为 `d5b62e5a0630e8f774e0b64841b5d5d7dfa32823a4184933dbdfede7a3a8412a`，`build.log`（desk 转录）为 `0f5f3b98d216d4b884fcc8a69b502fcfb3620844f3a375de54f5cedf7a8d5290`，`lpc-run.json` 为 `ddbbfaa0b5f9b960776d921bc49017f67df61e0fc492ad192e3195c8808865b5`，`run.log` 为 `bf90bb01f39845d31cf3c22a034b84856f757c448edd23e1cf17c6be14f7b4ec`。
- 测试仍待 desk 在同一候选上执行 `cargo test --offline --locked --profile dev-opt -p agf-render -p agf-client -p agf-cli --no-fail-fast`；现行测试请求不支持该 profile。未执行候选的 Vulkan 运行或 INTEG 像素门禁；本作业无画面产物。

### ARCH-VK：票据被回收后的材质回归用例

- 新增 `resident_reclaimed_ticket_material_edit_scene_gate_zero_px`（`resident_m1b_gpu`，默认忽略）。只终止用例自己的票据 helper；在 idle poll 之前发出 `set.material` + `flush_gpu: true`，断言不写入旧 renderer。下一次 `scene_gate` 必须复用世界、重建 renderer，并与同样材质的独立冷会话逐 RGB 像素一致；另外要求此次修改确实改变画面。
- 首次 leehowpc / DX12 运行（`e3525e47`，作业 `20261128-033537-26761-arch-vk-67f3e8`）在首帧因 `missing: tree:pine` 诊断退出（101），未到像素比较。夹具现明确只选程序化资产，三次渲染均要求报告中 pine 的实际来源是 procedural、有效顺序仅为 procedural；只豁免该决策记录的同一条无现成模型提示，其他资产回退仍失败。
- leehowpc 原生 Windows / DX12 的 `dev-opt` 复跑（`b4e2f9d4`，作业 `20261128-042953-72549-arch-vk-67f3e8`，退出 101）已到像素比较：16 个材质部件匹配，renderer 确实重建，恢复与独立冷启动差 **41,100 / 230,400 px**；回收前帧与独立冷帧的 RGB SHA-256 相同。历史失败审阅图和数据见 [reclaim-failed-b4e2f9d4](research/renders/arch-vk/reclaim-failed-b4e2f9d4/summary.json)。
- 根因是冷加载的散布网格使用粗 LOD；旧实现按当前网格身份记编辑，并在机位选择实际 LOD 之前上传。现在按顺序保留材质编辑，对选定机位的实际网格解析后上传，包括无对象 ID 的通配符编辑；独立 `capture` 也复用同一规则。新增 CPU 测试覆盖近／远／近切换与连续局部编辑，保留原 GPU 测试的两条像素断言。
- 修复版 `dev-opt` CPU/GPU 测试待 desk 在 runner 推送后执行，当前未验收。GPU 复跑：`cargo test --offline --locked --profile dev-opt -p agf-client --test resident_m1b_gpu resident_reclaimed_ticket_material_edit_scene_gate_zero_px -- --ignored --nocapture`；设置 `AGF_HOT_RELOAD_EVIDENCE_DIR` 收三组画面和 `parity.json`。ARCH-VK INTEG 仍等待实测 0 px。

## 2026-11-28 · ASSET-POLICY-EXTENDS：Castle-dragon 基线重冻结获批

- 协调员于 09:46Z 批准：仅少量地被变化，城堡保持原样，最大变化为 `dragon_chase` 的约 0.41%。[四张获批原始 PNG 的 SHA-256 与作业来源](research/asset-policy-extends/refreeze/README.md#已批准的-castle-dragon-基线身份)；Rivervale 不变。
- 已推送的重冻结提交 `ac2a546c` 不改写；[后续文档补记](research/asset-policy-extends/refreeze/README.md#补记为什么这是纠正而非回归)记录生效的父子策略、fern/weed 模型增量，以及两份 APE3 门禁的七条规则实例数变化。地被变化是正确合并策略后的基线纠正。
- 合并 `d8d95e3c` 之后的 `agf-client` / `agf-cli` `dev-opt` 构建与最终 INTEG 门禁另行记录；APE3 原始结果不能作为新提交的验证记录。

## 2026-11-28 · ASSET-POLICY-EXTENDS：第二轮正式门禁重冻结审阅包

- `dc8a84ca` 已修复两处因 Castle-dragon 固定 oak 而失效的继承测试前提。desk 的 `ape3-pre-7a416175` 工作区作业 `20261128-031143-98074-integ-ape3-pre-748b54`（`dev-opt`）中，两项无子策略夹具用例及两项实际世界合并用例均通过；工作区 **545 通过 / 19 失败 / 13 忽略**，失败名单相对 PC 基线无增减（exit 101，非全绿）。
- [第二轮清空环境变量正式门禁：四张三联图及总览](research/asset-policy-extends/refreeze/README.md)。复算 Castle-dragon 差异 **238 / 3,797 / 566 / 268 px**（road / chase / orbit / lookup）；Rivervale 四机位及四张 composition 全部 **0 px**。两份 gate 的角色决策只有 fern / weed 的入选模型改变，未做逐角色像素归因。待协调员审阅，desk 再重冻结 Castle-dragon 及合入；本轮未修改正式基线。

## 2026-11-28 · ASSET-POLICY-EXTENDS：修复 INTEG 门禁 2 项策略单测并重做清空环境变量基线提案

- **工作区单测修复（`leehowpc` / `dev-opt`）**：
  - 将 `crates/agf-assets/src/asset_resolve.rs:1070` 拆分为实仓合并测试 `castle_dragon_extends_rivervale_policy_and_pins_tree_oak_to_procedural`（覆盖 `rivervale -> castle-dragon` 策略合并、继承项、`tree:oak` 固定程序化以及 3 层 `castle-demo` 传递继承）与无子策略夹具测试 `child_world_without_dedicated_policy_inherits_parent_policy_and_resolves_tree_oak`（保留无子策略文件的 2/3 层纯继承与扫描阔叶解析覆盖）。
  - 将 `crates/agf-cli/src/assets.rs:207` 拆分为 `resolve_merges_parent_and_child_policy_for_castle_dragon` 与无子策略夹具测试 `resolve_inherits_parent_policy_without_dedicated_child_file`。
  - `leehowpc` 实测：`20261128-021704-5064-asset-policy-extends-fd80a5`（`agf-assets` 6/6、`agf-client` 4/4，exit 0）与 `20261128-022929-114-asset-policy-extends-fd80a5`（`agf-cli --bins` 2/2，exit 0），共 **12 passed / 0 failed**。
- **正式清空环境变量像素差异归因与新提案**：
  - 核对 `ape2-pre-fc5fde18`（`20261128-014807-35933-m1b-base-6d2ce8` vs `20261128-015407-23560-integ-ape2-pre-f801ed`）与历史 `006`：**差异原因不是资产环境变量或资产根**（两侧资产清单、全部 48 条角色解析与 20 条散布规则 `7,033 → 7,192` 均 0 差异；`assets.lock.json` 仍通过固定路径解析 `pack:vegetation@0.1.0`），而是 `006` 使用了 **`640×480`（4:3）+ 1× MSAA**，正式门禁使用 **`1280×720`（16:9，3× 总像素且多出 33.3% 侧翼视野）+ 4× MSAA**：50.9%–77.9% 的变化像素落在 16:9 侧翼，且 4× MSAA 产生大量 `Δ1–4` 边缘像素。
  - 在清空并打印 `AGF_PACK_DIR` / `AGF_PROJECT_ASSETS` / `AGF_DECAL_ATLAS` 的正式门禁下：Rivervale 4/4（含 4 张 composition）均为 **0 px**；Castle-dragon 四机位真实差异为 **238 / 3,797 / 566 / 268 px**（`castle_road` / `dragon_chase` / `dragon_orbit` / `road_lookup`，共 921,600 px），详见 [清空环境变量的正式门禁基线提案（`fc5fde18`）](research/renders/asset-policy-extends/cleared-env-fc5fde18/README.md)。未改动任何非测试引擎代码、世界或策略文件；待 desk 重跑正式门禁与协调员审阅。

## 2026-11-28 · ASSET-POLICY-EXTENDS：oak 固定后的四机位基线提案

- **006 实测**：leehowpc / DX12 release，同一 desk twin 的 `7480e123` → `504e7027`，四机位无损 PNG 分别变化 **12 / 846 / 8 / 63 px**（road / chase / orbit / lookup）。48 条角色解析中，8 处 oak 保持程序化模型且候选显式固定，只有 3 处 fern 与 2 处 weed 的入选列表改变；四机位自动曝光系数均不变。
- **证据与边界**：[前后图、热图、角色表、原件哈希和复算](research/renders/asset-policy-extends/oak-pinned-006/README.md)。两侧读取同一共享锁定植被包；六件道具未从 twin 默认根加载，并非 PC 未安装。没有清空并打印三项资产环境变量的运行证据，不冻结、不进 INTEG。

## 2026-11-28 · ASSET-POLICY-EXTENDS：回收 oak 对照 004 / 005

- **策略验证**：leehowpc 两侧四机位渲染进程均 exit 0；005 复用 004 的二进制缓存。48 条解析中仅 oak 的 8 处入选变化，散布总数均为 7192，Rivervale 策略文件字节不变。程序化 oak 让山谷阔叶混合冠层覆盖从 85.95% 提至 94.41%；无 oak 的高山针叶对照不变。
- **视觉验收阻断**：[同机位数值、八张原图目视复核及哈希](research/renders/asset-policy-extends/oak-only-004-005/README.md)。desk 将程序化角色提示判失败；另有实际六件锁定素材缺失，本轮未提交被拒收图片、未更新基线、未重新渲染 Rivervale。等 desk 补齐同套素材并区分有意程序化后再申请重跑。

## 2026-11-28 · ASSET-POLICY-EXTENDS：Castle-dragon oak 复核

- **实测诊断**：三个扫描替代物的 impostor 覆盖率 18.87%–23.75%，程序化 oak 为 35.70%–40.71%；山谷阔叶混合冠层覆盖 85.95% vs 94.41%，无 oak 的针叶对照不变。核对了锁定叶卡/法线和 impostor 文件；真实冠层法线贴图未导出。
- **候选**：仅 Castle-dragon 的 `tree:oak` 指定程序化，保留 Rivervale 对其他角色的继承。见[近景与俯视对照、数值、修订基线提案](research/renders/asset-policy-extends/oak-check/README.md)。未更新正式基线，未进 INTEG；扫描版作业 004 出图并复现历史烘焙统计，desk 误报白桦程序化为缺件，且 gate 有六项外围素材未安装；不提交此作业原图作为新基线。显式 pin 的 005 待提交后回收。

## 2026-11-28 · ASSET-POLICY-EXTENDS：Castle-dragon 基线提案

- **已复核**：对照 INTEG 的实际捕获树与原始 PNG，Rivervale 四机位均为 0 px；Castle-dragon 四机位变化分别为 56,023（road）、305,614（chase）、912,692（orbit）、52,487（lookup）。48 条解析记录中只有 oak、fern、weed 的入选模型或变体变化；orbit 还测得全屏自动曝光变化。
- **证据与待办**：[提案、四张逐机位对比图及可重跑统计](research/asset-policy-extends/baseline-proposal/README.md)。没有改正式基线，也未发现已定位的独立引擎缺陷；逐角色因果对照及缺失资产场景验收不计通过，交 INTEG 复核。本轮仅离线复核，没有新构建或渲染。

## 2026-11-28 · ARCH-M3T：回收 desk 战术复验 0008

- Desk 在 leehowpc 对车道提交 `3ba0cbdd` 运行 `dev-opt` 带脚本战术过滤测试：`agf-client` **37 通过**，`agf-core` **33 通过**，0 失败、退出 0；059 的 37 项逐名复验通过。见[命令、受测提交和原件 SHA-256](research/renders/arch-m3t/desk-tactical-0008-cpu.md)。
- 作业名虽含 `integ-m3t-c`，实际受测 tree 与车道一致，不能替代 5t 独立候选的验收。此作业不含 GPU 渲染、工作区失败名单对照或严格 Luau 检查；继续等待 desk/INTEG 5t。

## 2026-11-28 · ARCH-M3T：同步 441fcc97 后的 leehowpc 复验

- 干净合并提交 `de2cf9fa` 的 058–060 均退出 0：默认 `dev-opt` 构建通过（Cargo 2 分 31 秒）；带脚本的战术测试 **37 通过、0 失败、0 忽略、115 项被过滤**（0.31 秒）；严格 Luau **0 诊断**。T3 回放 17 帧一致；T5 录制回放 46,032 字节一致、HUD 回放 39 帧一致。见[命令、作业 ID、实测指标与原件 SHA-256](research/renders/arch-m3t/merge-441fcc97-058-060-cpu.md)。
- 此批无渲染或截图，未验证原生窗口、真实后端或 GPU 像素。等待 INTEG 5t 在独立候选上按许可清单复验，不整支合并车道。

## 2026-11-28 · ARCH-M3T：同步 cf24cd2a 后的 leehowpc 复验

- 干净合并提交 `dee96f7c` 的 055–057 均退出 0：默认 `dev-opt` 构建通过（Cargo 1 分 47 秒）；带脚本的战术测试 **37 通过、0 失败、0 忽略、115 项被过滤**；严格 Luau **0 诊断**。T3 回放 17 帧一致；T5 录制回放 46,032 字节一致、HUD 回放 39 帧一致。见[实际命令、指标、作业 ID 和原件哈希](research/renders/arch-m3t/merge-cf24cd2a-055-057-cpu.md)。
- 此批只验车道构建与 CPU／Luau，无渲染或截图。等待 INTEG 5t 按许可清单在独立候选上复验，不整支合并车道。

## 2026-11-28 · ARCH-M3T：同步 abc0f7a2 后的 leehowpc 复验

- leehowpc 在干净合并提交 `c6e9d460` 上执行 052–054，全部退出 0：默认 `dev-opt` 构建成功（Cargo 11 分 53 秒）；开启 `script` 的战术测试 **37 通过、0 失败、0 忽略**；严格 Luau 检查 **0 诊断**。T3 17 帧一致；T5 录制回放 46,032 字节一致、HUD 回放 39 帧一致。见[实际命令、作业 ID、回放指标与原件哈希](research/renders/arch-m3t/merge-abc0f7a2-052-054-cpu.md)。
- 本批只验车道的构建和 CPU／Luau，无渲染或截图。等待 INTEG 5t 在独立候选复验；不整支合并 `claude/arch-m3t-nav`。

## 2026-11-27 · ARCH-M3T T5：战术行动菜单候选组合与目标合法性上移 Luau（amax 049/050/051 实测通过）

- 沿用 A2/T3 隔离只读接缝模式，将战术行动菜单候选动作组合与瞄准目标合法性规则上移至可选 Luau 模块 `examples/scripts/tactical_action_menu.luau`（`--!strict`，返回带单例字符串标签的联合类型）；在 `agf-core/src/tactical/action_policy.rs` 建立纯 Rust `TacticalActionPolicy` 接缝与结果校验守卫，在 `agf-client/src/ui/tactical/action_menu_policy.rs`（`#[cfg(feature = "script")]`）以独立沙箱 `ScriptHost` 实现，并在 `agf tactical hud-demo|play|replay` 提供默认关闭的 `--script-action-menu` 开关；拾取、`arc_clear` 碰撞、意图与命令执行全部留在 Rust（`2c2bb273` / `e156b61d`）。
- amax（`host=amax`、`os=linux`、`backend=vulkan`）对干净提交 `e156b61d`（tree `335b54ce`）完成三项 CPU 与严格 Luau 实测，全部退出 0：请求 `049`（`20261127-043803-44664-arch-m3t-8f4dfb`）`--features script` `agf-client --lib tactical` **37/37**（`T5 recording replay: byte-identical (46032 bytes); menu_calls=2; legality_calls=17`、`T5 live HUD replay: 39 equal frames; menu_calls=36; legality_calls=17; bytes=68109`，含完整活体覆盖与伪造/重复/self/碰撞绕过/异常/超时/隔离负控制）；请求 `050`（`20261127-043900-59891-arch-m3t-8f4dfb`）默认特性 `agf-client` **32/32**、`agf-core` **33/33**（0 警告）；请求 `051`（`20261127-044000-75005-arch-m3t-8f4dfb`）`tools/check_luau.sh --require`（luau-analyze 0.748）**0 诊断**。[摘要与原件哈希](research/renders/arch-m3t/t5-049-051-cpu.md)。
- 诚实边界：均为 CPU 作业，无渲染图产出；离屏 GPU `tactical hud-demo`/`replay`、原生窗口、真实外部后端及中文 IME 门禁均为 `not_run`。当前等待重构审查 T5。

## 2026-11-27 · ARCH-M3T T4：具名跟焦与出站 FreeTextSink（amax 043/044/045 实测通过）

- 实现具名跟焦（`UiRequest::FocusCamera { actor }`、`TacticalEvent::CameraFocused { actor }`、`TacticalSim::camera_focus`）并接入 `TacticalSimBridge::focus_camera_on` 单一输入/录制路径，取代旧的直接写 `camera.target` + `Recenter` 降级；新增出站自由文本接口 `agf_core::tactical::free_text::{FreeTextSink, FreeTextSubmission, JsonlFreeTextSink, MemoryFreeTextSink, read_jsonl_log}` 并接入 `TacticalHudHost`（含失败缓存、复用原 `submission_id` 重试与可选 `--free-text-log`），不连接任何真实后端、不改动线协议 Schema。顺带修复 `agf-core/src/play/sim.rs:264` 既有合并遗留的测试 `World` 初始化器（`0ec80de3` / `9b92434f` / `6fc87477`）。
- amax（`host=amax`、`os=linux`、`backend=vulkan`）对干净提交 `6fc87477`（tree `3c3845e8`）完成三项 CPU 实测，全部退出 0：请求 `043`（`20261127-034534-47440-arch-m3t-8f4dfb`）默认 `agf-client --lib tactical` **32/32**、`agf-core --lib tactical` **30/30**（0 警告）；请求 `044`（`20261127-035000-11426-arch-m3t-8f4dfb`）`--features script` `agf-client --lib tactical` **34/34**（`T3 replay: 17 equal frames; 4 Luau calls; near=3.341 m far=8.926 m`）；请求 `045`（`20261127-041255-33270-arch-m3t-8f4dfb`）`agf-core --lib pressed_edges` **1/1**（0 警告）。[摘要与原件哈希](research/renders/arch-m3t/t4-043-045-cpu.md)。
- 诚实边界：均为 CPU 单测，无渲染图产出；离屏 `tactical hud-demo`、真实外部后端接入及原生 IME 窗口门禁均为 `not_run`（按工单延期）。当前等待重构审查 T4。

## 2026-11-26 · ARCH-M3T T3：默认与 script 战术单测复验通过（038/039）

- leehowpc 对干净提交 `cc5bc53f`（tree `9b3755dd`）完成复验：请求 038（作业 `20261126-150536-40552-arch-m3t-8f4dfb`，默认特性）退出 0，**30 通过、0 失败、0 忽略**（含 T2 全部 29 项与 `stale_hover_cannot_open_a_context_menu_in_the_live_hud`，0 警告）；请求 039（作业 `20261126-150536-40487-arch-m3t-8f4dfb`，`--features script`）退出 0，**32 通过、0 失败、0 忽略**（新增两条脚本差分与负控制测试），实测回放 `T3 replay: 17 equal frames; 4 Luau calls; near=3.341 m far=8.926 m`。`examples/scripts/tactical_ground_cursor.luau` 与已通过 037 严格分析的版本逐字节一致。[复验摘要与原件哈希](research/renders/arch-m3t/t3-038-039-cpu.md)。
- 本次仅为 CPU 门禁，无图片产出；DX12 离屏 HUD 与原生窗口仍为 `not_run`。待协调侧审查 T3 并派发后续工单（T4 需先确认真实外部后端契约）。

## 2026-11-26 · ARCH-M3T T3：首轮实测与编译修复

- leehowpc 请求 035、036 在 `eaf4264b` 上分别编译默认和 `script` 战术测试，均因桥接类型 `Pos2` 未导入而退出 101，未执行用例；037 严格 Luau 分析退出 0，日志无诊断。见[原件索引与哈希](research/renders/arch-m3t/t3-035-037-cpu.md)。
- 只补 `bridge.rs` 的类型导入，不改实现逻辑或测试断言。默认和脚本套件由 runner 在推送后提交 038、039；修复尚未实测，差分帧数、脚本调用数、DX12 离屏和原生窗口均未验证。

## 2026-11-26 · ARCH-M3T T3：地面移动光标试迁

- 合并门禁 034：leehowpc 的默认 `agf-client` / `agf-cli` 构建在 `00a23c6c` 退出 0，Cargo 编译 43.66 s。[摘要与原件哈希](research/renders/arch-m3t/t3-034-merge-build.md)。
- T3 只迁可达地面光标的跑／走显示。默认仍用 Rust；启用 `script` 特性后可给 `agf tactical play` 或 `agf tactical hud-demo` 加 `--script-ground-cursor`。隔离的脚本只读当前 HUD 快照中的选择 ID、步行开关、距离和阈值；运行错误或非法结果回落到 Rust。真实 HUD 用现有拾取器在同一输入阶段复核右键释放位置和悬停目标，避免旧目标菜单或提示从缓存漏出。不改 NAV、派发顺序或协议。
- 默认战术测试、脚本战术测试和严格 Luau 检查分别由 035、036、037 在 runner 推送后执行，均尚无结果。GPU／原生窗口未运行。

## 2026-11-26 · ARCH-M3T 004b：合并候选与 T3 预检

- 合并 `bde6ddf0` 的唯一文本冲突在本页，保留了 T2 CPU 复验与 INTEG 的两条记录。协议／内容校验 23 正例、10 反例通过，测试规格校验 23 正文档、11 反例通过。
- leehowpc 默认构建由 desk 请求 `034` 在 runner 推送合并提交后执行，当前为 `not_run`。T3 已定位地面移动光标的跑／走样式作为试迁点，待构建通过后单独提交实现和差分重放。

## 2026-11-26 · ARCH-M3T T2：战术单测整组复验（003c）

- desk 请求 `033` 已在 leehowpc / Windows 11 对干净的 `f6cfd6b4` 执行 `cargo test --offline --locked -p agf-client --lib tactical -- --nocapture`：**29 通过、0 失败、0 忽略**，63 项被过滤，退出 0。与 003b 旧版隔离记录的 29 个用例逐名一致；本轮未改代码或测试。[作业与证据摘要](research/renders/arch-m3t/t2-003c-cpu.md)。
- 本次只通过 CPU 门禁。DX12 HUD 离屏画面和原生窗口仍为 `not_run`，不算 T2 整体验收。

## 2026-11-27 · ASSET-POLICY-EXTENDS：按世界 `extends` 链解析资产策略与整链指纹失效

- **任务**：沿世界文件的 `extends` 链（根祖先到子世界）解析并合并 `rge-asset-policy/0.1` 资产策略（子世界覆盖父世界同名条目），使整条策略链的所有策略文件都纳入指纹与缓存失效，覆盖三类必测用例并核查 `claude/ground`（`3a0feb32` / `0c42c9a3`）上的临时 `examples/worlds/castle-dragon.asset-policy.json`。详见 [ASSET-POLICY-EXTENDS README](research/asset-policy-extends/README.md)。
- **实现状态**（提交 `ab69ec2c`，分支 `claude/asset-policy-extends`，基线 `7480e123`）：
  - `agf-assets::world`：新增 `WorldChainEntry`、`resolve_extends_with_chain`、`WorldDesc.extends_chain` 与 `WorldDesc::policy_chain`，保留 `resolve_extends` 兼容签名。
  - `agf-assets::asset_resolve`：新增 `ResolvedPolicy`、`Policy::for_world_chain`、`Policy::for_world_desc`、`Policy::watched_paths_for_chain` 与 `Policy::fingerprint_chain`；合并时显式顶层字段由子策略覆盖，`roles` 按角色名合并、同名角色由子策略整体替换；`fingerprint` 与 `watched_paths` 覆盖链上所有生效及候选策略文件；保留 `Policy::for_world` 兼容签名。
  - `agf-client` / `agf-cli`：`WorldAssets::for_world` / `WorldAssets::fingerprint()`、`world_builder::build_world_in_with`、`HotWorld`（`load_file`、`reload_from_disk`、`apply_scatter_updates`）与 `agf assets resolve --world` 均切换为按 `extends` 链解析与指纹失效。
- **执行记录（`leehowpc / DX12`，变更 crate + 全部直接反向依赖）**：
  - 请求 `001`（作业 `20261127-125058-68688-asset-policy-extends-fd80a5`，`agf-assets`/`agf-client`/`agf-cli` 过滤 `policy`）：**10 passed / 0 failed（exit 0）**，全部新增策略链与失效测试通过。
  - 请求 `002`（作业 `20261127-125058-68649-asset-policy-extends-fd80a5`，`agf-assets`/`agf-client`/`agf-render`/`rge-script` `--lib --no-fail-fast`）：`agf-assets` 190/1、`agf-client` 97/17、`agf-render` 58/0、`rge-script` 4/0；对照 `pc-failures-baseline.txt` **新增失败 0 项**。
  - 请求 `003`（作业 `20261127-125058-68666-asset-policy-extends-fd80a5`，`agf-cli`/`agf-testkit`/`rge-script` `--no-fail-fast`）：`agf-cli` 15/1、`agf-testkit` 0/0、`rge-script` 31/0；对照 `pc-failures-baseline.txt` **新增失败 0 项**。
- **`claude/ground` 临时 `castle-dragon.asset-policy.json` 核查与 INTEG 衔接**：
  - 当前 `7480e123` 无该文件；`origin/claude/ground` 上该文件除复制 `rivervale.asset-policy.json` 的全部条目外，还额外为 `tree:birch` 与 `tree:willow` 添加了 `accept: ["tree:broadleaf"]`（与父策略刻意保留白桦/垂柳生长树的说明不同）。合并本分支后：若沿用 `rivervale` 语义则直接删除该临时文件；若有意覆盖白桦/垂柳则应精简为仅含这两个角色的最小差量覆盖。
  - INTEG 位于 `PACKFP` 之后、`M3B B1/B2` 之前：合并 `PACKFP` 后，`world_hot.rs` 的 `PackFingerprintTable` 直接改调本分支已暴露的 `desc.policy_chain(base_dir)`、`Policy::watched_paths_for_chain` 与 `Policy::fingerprint_chain` 即可完成整链 watch 与 `world_build_cache` 联动。
- **未执行项**：全工作区与 8 机位像素门禁按车道规则留待 INTEG 执行（`not_run`）；Mac 未执行构建/测试/渲染。

## FX-WIND 084026：补齐缓存材质的风摆比较

- leehowpc 构建 025（`20261128-031517-70581-fx-wind-c1-4dbe15`，退出码 101）发现合并后的 `Material` 解构遗漏 `wind_sway`。两侧现均列出此字段，缓存值不一致时会报告字段路径和取值。
- leehowpc 构建 027 对已推送的 `de37eda81a659c44cc69f56e0a5b5febaa492015` 执行 `cargo build --locked -p agf-client -p agf-cli`（作业 `20261128-034213-34905-fx-wind-c1-4dbe15`，退出码 0；Cargo 20.24 秒，desk 总耗时 118.213 秒）。回执与构建日志的 SHA-256 分别为 `1bd733251a964b4579f37a909bd8e44a63b2b6b225522c520bc50a3257d6d88b` 和 `990789994722a33aa7071089f2f8af039123b1db2a0bac7cb5bb0e5e61054d96`。
- 027 是纯构建，没有图像或测试结果。旗布直接跳时回归、默认关闭八机位 0 px、工作区失败项按名比对待 desk / INTEG。

## FX-WIND 081134：CPU 旗布可直接跳时

- 保留默认 shader 旗面，只有显式 `motion: cloth` 使用 CPU 布料。非静风从 `t - 1 s` 的静止姿势和零速度做 120 个固定步；每步采样绝对时间风场。静风直接复用初始网格，不携带上一请求的位置或速度。
- 新增 CPU 回归：同一已驻留世界先求值 `t1` 再到 `t2`，与独立新建世界直接求 `t2` 的旗杆旗与垂旗逐字段精确一致；覆盖顺播、倒跳、长跳和重复时间，并断言直接跳时不是静止姿势。
- leehowpc 构建、CPU 回归执行及 INTEG 默认关闭八机位像素/工作区按名门禁待 desk 回执；此处不作为通过证据。

## FX-WIND 073706：将转子与旗布移到常规提交

- 以 `460b8bbd` 为起点移植 `d36b6014` 中的独立转子、程序旗布、世界字段和模型着色器；缺省不安装转子或旗布。动画保留形状集合的 `to_vec` / `Arc::from` 更新方式。结构热改测试和模型 WGSL 热装配测试随功能提交。
- 世界语义校验借用含转子列表的描述符。与 `fc5fde18` 合并时保留显式 PBR 传参、战术模型遮挡淡化和穷尽世界分级；合并后单独接入每个 resident 请求的风相位重置。leehowpc 构建、默认关闭的八机位无包像素对照及工作区按名门禁待执行。

## FX-WIND 224044：切换 amax / Vulkan 后的验证

- `1146a032` 的森林替身专项 GPU 测试（017）实际执行 **1 项，1 通过 / 0 失败**：风开启有像素变化，关闭和静风保留旧画面，热改与冷启动一致。夹具通过不等于真实场景八机位通过。
- 480p `concept_castle` PNG 请求（016）在出图前 **exit 2**：desk 的 Windows 命令链不适用于 amax。另以本地 Draft 2020-12 重查，同一场景对当前 C1 Schema 有 **12 条**错误。需 desk 使用 Linux 原生调用，并先拿到场景兼容的 C1；无新图、未排 4K。
- 正式 wind-off **0 px 未运行**：等 ARCH-VK 0002 的无私有包 Vulkan 基线；不与旧 DX12 数据比较。[作业摘要和哈希](research/renders/fx-wind/224044/summary.json)。

## FX-WIND 0004：隔离远景树替身的风摆计算，待 DX12 门禁

- 旧的无私有素材 PNG 中，河谷 `dragon_orbit` 的 `(197,260)` 落在远处树冠上。
  优先隔离远景替身顶点 `impostor_sway`；尚无分 pass 读回，不能把最终颜色差归因于具体 pass 或 FMA 指令。
- 主绘制、深度/法线预通道和投影共用显式 wind-off/on 顶点编译特化；无字段或静风用旧摆动式，
  只有非静风且有森林层才构建环境风版本。未改草、近景植被、材质 ABI、世界数据或阈值。
- desk 已返回 013–015：013 和 015 等待冷构建时 SSH 中断（exit 255）；014 无法确认前一作业状态，
  保留票据并退出 3，未生成新 PC 作业号。没有新 PNG 或测试计数；05805906 对 835994c4 的 0 px 门禁仍 **blocked**。
  [回执摘要、作业号与哈希](research/renders/fx-wind/0004/gate-summary.json) ·
  [排查与验证口径](research/fx-wind-impostor-parity.md)。
- 恢复已认证的 PC 连接后先核查旧作业是否仍在运行或能取回，再用新请求号补跑缺失项；
  不复用旧图作本次结果，不重投可能仍活着的作业。

## FX-WIND 0003：草浪与烟羽参考片

- 以 B1/B2 原片的 0–5 s、1280×720 / 24 fps 做图像平面测量，不将生成视频当作物理标定。
  B1 两个可跟踪局部阵风前沿向右扫过，约 **1240、2190 px/s**；整段没有稳定速度或可识别波长。
  前景草纹理 0.5 s 轨迹的半行程中位 **0.85 px**（只是草尖摆幅代理）。
- B2 烟羽总体近水平偏右，距画面向上竖直方向 **98°**；竖直光流中位 **−0.64 px/s**
  （向上为正，未见持续上升）；近／远区横向宽度（1σ）分别约 **15.2 / 15.7 px**，
  配对宽度差跨零，不能确认稳定扩张。未分析 B1 树或 B2 旗。
- C1 严格门禁仍有 1 px 差异，按工单仅采用 011 的 `rivervale / concept_castle` 静帧作
  构图参照，AGF 的 5 s 风开启序列和同口径指标均 **not_run**，没有新增 PC 请求。
  [盖章对照页](research/renders/fx-wind/0003/comparison.jpg) ·
  [测量摘要及输入哈希](research/renders/fx-wind/0003/measurements.json)。
- 本机只运行现有 OpenCV 工具和 Python 测试（5/5），未安装依赖或更改引擎。
  待协调方审查参考对照；门禁过后再在试验车道拍匹配的 480p 序列。

## FX-WIND 175631：C1 默认关闭像素门禁未通过

- leehowpc / DX12、无私有素材、640×480 原始 PNG：候选 `b1a97b56` 对 `835994c4`。
  010 的城堡四机位全为 0；011 的河谷四机位按 `concept_castle`、
  `road_approach`、`aerial_three_quarter`、`dragon_orbit` 顺序为 **0、0、0、1 px**。
- 河谷唯一差异在 `(197,260)`，绿色通道 76→77。009、011 的 C1 样本相同；
  012 的移植前 `53cee6dd` 和 C1 样本相同，012 的候选和 011 的候选相同。
  首个变化提交定位到风移植 `1a96946a`；尚未隔离具体渲染 pass，不把差异当成风已启用。
- [八机位 PNG 统计和哈希](research/renders/fx-wind/175631/gate-summary.json) ·
  [盖章 JPEG 对照](research/renders/fx-wind/175631/comparison.jpg) ·
  [二分复现](research/renders/fx-wind/175631/012-bisect/gate-summary.json)。
  008 的外部相机诊断不计入门禁；009 候选被磁盘门禁拒绝，011 原样重试成功。
- 未改引擎、场景或阈值。待修复并复跑严格 0 px 门禁后，才申请独立 showcase 试验分支；
  本轮不合并 showcase、不提交展示渲染。


## FX-WIND 0002: C1 ambient wind port and review assets

- Implementation candidate: W‑1 ambient sampler and 64-byte upload, outdoor grass/grass cards,
  tree weights and impostors, pinned procedural cloth (including the eave scatter recipes).
  Omitted or calm wind preserves the legacy rendering branch. No W‑1 actor emissions, water or
  cloud mapping, or engine-side windmill change. The rotor job exports review-only Blender assets.
- The 106 camera, 1014 lighting and existing placements are unchanged; two reed strips on the
  foreground ramp use different densities. Their actual coverage remains unverified.
- Local: contract and test-spec Python validators passed, windmill face preflight 3/3 and capture
  tool tests 2/2. The wind block and both scatter rules validate on a minimal world. The full
  showcase file still has the same 12 C1 Schema failures as before the port.
- leehowpc on `1a96946a`: Blender 5.3.0 exported all six review GLBs; verified hashes,
  pivot, UV, weather weights and embedded base color. The three CPU/WGSL filters passed
  14 + 1 + 1 tests. Both DX12 GPU wind tests passed (including calm = legacy and hot = cold).
  [Artifact and pixel metric summary](research/renders/fx-wind/0002b-verification.json).
- The fixed 1280×720 PNG baseline against `15486f47` is **not green**: 0/8 cameras have
  zero changes, and the two sides report different missing assets. These captures are
  diagnostic; the inputs differ and the deltas cannot be attributed to wind.
- The 106 / 1014 showcase smoke failed before capture on leehowpc: request 006 rejected
  `--module-library`, and request 007 (same inputs except that flag) confirmed the inherited
  C1 world-schema mismatch. No valid 480p showcase image, no before/after sheet and no 4K.
  Retain the static mill until review and separate integration of the body/rotor are complete.
- Refactor handoff: classify the new `WorldDesc.wind` field as a structural rebuild when
  ARCH-M1-C1 is integrated, with a non-NoOp test. Existing protected hot-reload files and pipeline
  registry are unchanged. The port does not yet supply wind-deformed motion vectors.


## 2026-11-26 · FX-WIND 0001c 场景和原型迁至 C1

- 保留 `835994c4` 的引擎和共享城堡规划。把 `88b7bf3f` 的 106 场景、两份隔离的规划快照、天气配置和风车资产配方带入车道；场景数据只改两条规划引用。移植 `d85c801a` 的研究、原型参数、捕获驱动及转子拆分，不搬旧引擎。
- 本地 Python：风车预检 3 项、捕获驱动 2 项均通过。C1 的原静态风车在三个 LOD 的全脸记录拆分前后哈希相同；本项未导出 GLB。场景对来源 Schema 通过，对当前 C1 Schema 有 12 处额外字段校验失败（地表、资产库、路边植被、天气、散射、机位布置、色调和道具高度）。
- 106 / 1014 的 480p DX12 烟测先由协调方提供能读取该场景的 C1 集成底座；不删视觉字段、不把缺件图当基线。当前未跑 PC 构建、GPU 像素基线或烟测；风场接线和热改等价测试留在后续实现切片。

## 2026-11-26 · FX-WIND 0001b 移植预检

- 核对 SHOWCASE-FX 协调方案与 C1 基线，锁定 W‑1 环境风、带权重植被和旗布的移植范围；`71d8c631` 只作打包修订参考，不带下洗 emitter 布局。详见 [C1 移植预检](research/showcase-wind-c1-preflight.md)。
- 只改文档；未移植引擎或场景，未发 PC 作业。资产拆分、默认关闭的像素比较和 480p DX12 烟测尚未运行。

## 2026-11-27 · Shader 冷启动源码统一（基线 `0e4867d3`）

- `agf-render` 的 16 个已注册 shader 单元由 `cold_source(unit)` 提供冷启动 WGSL。Models 保留此基线的 `model.wgsl`；Outdoor 保留单一合并模块；未修改热重载组装或 WGSL 文件。
- CPU 回归测试对每个单元比较冷启动、磁盘热装配和内嵌回退的源码字节，并执行 Naga 解析、验证与入口检查。保留 Tactical 的独立验证；它不在热重载注册表内。
- 已完成源码调用点审计、Rust 源文件语法解析、`git diff --check`。leehowpc 的 `dev-opt` 构建、`agf-render` 测试及桌面 INTEG 第 4 行尚待执行；未获取 GPU 或像素结果。

## 2026-11-27 · ENG-ROCK：默认关闭与开启证据

- 引擎切片 `d73cefa4`（直接父提交 `bc524ac6`），显式选用 `terrain:bedrock` 才启用。其后 `8fff42f8` 只改岩面夹具的蒙皮权重，`fc8f8fdc` 只补文档。
- amax / Vulkan pack-free、同一 GPU1：Castle Dragon 007（候选 `d73cefa4`）四镜头 **0 px**；Rivervale 011（候选 `fc8f8fdc`，作业 `20261127-040039-72020`）四镜头 **0 px**。两组合计 8 镜头。011 的候选相对 007 没有改场景渲染源。
- 开启夹具：008 在零权重下面板 **0 px**、退出 1。010（`8fff42f8`，作业 `20261127-034805-83116`）退出 0，面板 **1024 px**、地形 **92617 px**，面板完整可见。阈值未放宽。未做启用后的真实城堡美术验收。
- 工作区测试 005 曾在 90 分钟超时。其后 `950`（`2a292a5b`，作业 `20261127-031614-67908-eng-rock-c1cfa4`）完整结束：526 通过、2 失败、11 忽略。两条仍是 `prop:hay` 断言。基线文件用短测试名，desk 解析带目标前缀，added/removed 是同一对测试的两种写法，不是新失败。009 补跑显示 shader 冷热字节相同且通过 Naga，岩面 ABI 限制亦通过。详情与摘要见 [ENG-ROCK 证据](research/renders/eng-rock/README.md)。
- 将 `aerial_three_quarter` 定为 [实景岩面验收机位](research/renders/eng-rock/README.md#实景岩面验收aerial_three_quarterdx12-待跑)：默认 Rivervale 不变，使用单独的 bedrock 变体在同一候选上作开关对照。本提交合入 `7480e123`。leehowpc / DX12 实拍仍待构建通过后提交。
- 合入后的 leehowpc 构建 `012`（作业 `20261127-085536-31514-eng-rock-c1cfa4`，退出 101）卡在 `cache_check.rs`：C1 的表面缓存比较没有列出本切片新增的 `base_triplanar_m`。比较已补上该字段，避免投影尺度不同仍被当成同一次缓存。其后构建 `013`（作业 `20261127-103900-14472`）退出 0。
- 关闭端俯视 `014`（作业 `20261127-104720-98417`）在 release 构建之后退出 26：`agf --check-args` 不认识 scene-gate 上的 `--module-library`。该参数改为在子命令之前从全局参数取下，并写入 `AGF_MODULE_LIBRARY`；不传则环境不变。
- `015`（作业 `20261127-130440-90816`，`59e87da1`）已通过库参数，仍退出 26：`--profile-frames 0` 仍要求默认剖面机位 `overview_day`，而验收机位文件没有它。帧数为 0 时不跑剖面，检查改为只核对 `--only`。实拍改交到这个提交上。
- `016`（作业 `20261127-131144-2895-eng-rock-c1cfa4`，`ff3e3842`，leehowpc / DX12，release）进程退出 0。desk 因 `missing: tree:birch` 标了 ASSET FALLBACK。19:09Z 裁定：白桦保持程序化预设是 `rivervale.world.json` 的已知资产缺口，不是本切片缺陷；审阅只看岩面。castle-dragon 若要渲，用 ground 的 `castle-dragon.asset-policy.json`。
- `017`（作业 `20261127-141423-67851-eng-rock-c1cfa4`，`9785a760`，同一主机 / DX12 / release）进程退出 0，世界是 `rivervale-bedrock.world.json`。desk 再次标了同样的白桦回退，不计入岩面。两端相机一致。全帧 52554 / 921600 像素有差。风车旁浅灰石砌残墙变成棕褐横条（裁切平均差 7.47）；河湾崖壁只是更暖并露出层理（平均差 0.92）。崖件已加载，投影尺度未过。证据见 [ENG-ROCK 页](research/renders/eng-rock/README.md)。
- 19:35Z 审阅 `017` 为未过：开启端城堡下的浅色崖面变成棕褐碎块，远丘变红褐，崖件尺度未过。`c735892c` 把投影面定为 7 m（较高幕墙 `wall_height_m`），地形岩槽和崖件共用。可选基岩按亮度抬成冷灰，棕色只留给又更红又更暗的土缝。
- `018` / `019`（作业 `20261127-145033-66051` 与 `20261127-150306-77981`，同一 `c735892c`，leehowpc / DX12 / release，干净树）画出航拍和 `castle_road`。进程都退出 0，desk 仍因白桦标回退，不计入岩面。近景小块网格换成一整片层状浅灰岩面；塔楼平均差 0.96。远丘不再偏红，层理偏淡。证据见 [ENG-ROCK 页](research/renders/eng-rock/README.md)。
- 20:40Z 审阅 `019`：尺度通过，颜色未过。岩面在日照下接近白石膏，航拍谷壁和远丘一起变白。本轮把分级改到线性约 0.31–0.34（扫描解码后中位约 0.10，不是文件上的 0.34），裂缝在分级之后用曲率、AO 和层理压暗。城堡站点 120 m 内仍是岩，230 m 外陡坡交还非岩泼洒。`rock_mean_luminance` 0.25–0.40 量的是分级后的岩槽反照率，不算裂缝和光照。
- `020` / `021`（作业 `20261127-162050-25392` 与 `20261127-162925-72886`，同一 `3135b0d8`，leehowpc / DX12 / release，干净树 `bc90150f`）画出中灰这一对。进程都退出 0。desk 仍因白桦标回退，不计入岩面。关闭端两张 PNG 与 `018` 逐字节相同。开启端岩槽 lint 0.301，通过。近景左崖显示亮度 0.210，019 同一处是 0.369。远丘回到绿草。近处河湾仍是灰岩，不是 019 的白。7 m 不重开。这是交审记录，不是协调员通过。证据见 [ENG-ROCK 页](research/renders/eng-rock/README.md)。
- 22:12Z 审阅 `021` 为有条件通过：中灰和远丘成立，`castle_road` 崖壁仍是平整灰片加整齐橙色横条。分级不再把整条红层涂棕。ground `1f94cd42` 的 castle-dragon 贴花放在 `castle-dragon-r41.world.json`，崖层改为 `terrain:bedrock`，原 `castle-dragon.world.json` 不动。
- `022`（作业 `20261127-172735-51490-eng-rock-c1cfa4`，`cf483632`，leehowpc / DX12 / release，干净树）进程退出 0。desk 仍因白桦标回退，不计入岩面。岩槽 lint 0.319，通过。塔楼平均差 0.475，砌体没被重贴。航拍远丘绿草比例与 `021` 相同。近景左崖橙条基本消失，但同一裁切从 0.210 亮到 0.310，层理仍像一块灰板。一米的弯曲压不住扫描层，分级把其余层夹到天花板上。
- 这一轮把扫描中位以下的层在分级之后压暗，沿崖面弯几米，并让一段层理中途淡出。红层保持灰色，不再涂土。7 m 和 120/230 不改。分级函数不动，lint 仍只量分级。
- `023`（作业 `20261127-175010-53847-eng-rock-c1cfa4`，`a68426b7`，leehowpc / DX12 / release，干净树）进程退出 0。desk 仍因白桦标回退。lint 仍是 0.319。塔楼相对 `022` 平均差 0.476。航拍远丘绿/灰比例不变。近景左崖岩面亮度从 `022` 的 0.332 只降到 0.303，橙色比例停在 0.009。细层在这个距离上被平均掉，亮面还在。分级之后再乘 0.74，把这块日照岩面拉回 `021` 的 0.21 附近；红层仍是灰槽，并沿走向变淡。
- `024`（作业 `20261127-180645-51686-eng-rock-c1cfa4`，`a8944237`，leehowpc / DX12 / release，干净树 `ddfdd160`）进程退出 0。desk 仍因白桦标回退，不计入岩面。lint 0.319 通过。左崖岩面 `(20,520)–(430,700)` 亮度从 `023` 的 0.303 降到 0.247（中位 0.252；`021` 同一处 0.214），橙色比例仍是 0.009。右侧岩面从 0.279 降到 0.227。塔楼相对 `023` 平均差 0.282。航拍远丘绿/灰仍是 0.059 / 0.343。整面还是一块灰，扫描细层在这个机位上不成形。这一轮在弯曲后的高度上放层：间距逐层变，走几米就掐断，接缝是一条细暗线。分级和 7 m 不动。贴花世界等这张近景回来再交。不是通过。
- `025`（作业 `20261127-183038-82143-eng-rock-c1cfa4`，`0adc72d5`，leehowpc / DX12 / release，干净树 `4fa3507f`）进程退出 0。desk 仍因白桦标回退。lint 0.319 通过。左崖岩面亮度 0.238（中位 0.241），相对 `024` 的亮度比中位 0.977，低于 0.85 的只有 3.5%，接缝在画面上大约 4 像素。塔楼相对 `024` 平均差 0.0002。航拍远丘比例不变。层的色调被掐掉了，面上只剩发丝。这一轮让层的色调留在崖面上，只在一小段缺口里掐断一层，邻层还在。分级和 7 m 不动。贴花世界仍等这张近景。不是通过。
- `026`（作业 `20261127-184321-9400-eng-rock-c1cfa4`，`ac69e799`，leehowpc / DX12 / release，干净树 `b00fa493`）进程退出 0。desk 仍因白桦标回退。lint 0.319 通过。左崖岩面亮度 0.232（中位 0.234），橙色比例 0.009。相对 `025` 有 76% 的像素落在 0.95–1.02，低于 0.80 的只有 5.7%。塔楼平均差 0.0007。航拍远丘比例不变。放大三倍才看见一组仍然平行的波，原图还是一块灰。这一轮不再用一条门把色调掐掉：每一层保留自己的色调，并各自倾斜，使一层能楔灭而不是横贯整面；接触处大约 0.75 m 内交淡。分级和 7 m 不动。贴花世界仍等这张近景。不是通过。
- `027`（作业 `20261127-185954-18759-eng-rock-c1cfa4`，`f7b768c1`，leehowpc / DX12 / release，干净树）进程退出 1。`run.log` 是 `The requested Wait timed out before the submission was completed`。航拍 JPEG 写出来了，`castle_road` 和 `gate.json` 没有。单次 GPU 等待上限是 10 秒；十七层的逐片元扫描让这一帧没画完。不是层理结论，也不是通过。下一张先跳到能解释这个高度的那一层，再只比较两侧各两层。分级、0.74 和 7 m 不动。

- 按解锁工单归档 [026 计划的 029 岩面 / Ground R4.1 贴花参考并排](research/renders/eng-rock/026/README.md)。029 实跑退出 0，岩槽 lint 0.319465；贴花为 0，R4.1 参考镜头可见 100 枚，两图不可用来确认共存。待 desk 合入 `511edd21` 并完成构建后，复验当前基线。
- `511edd21` 合并保留世界风场与可选基岩；材质投影标志移至 bit 24，避免与 bit 13–15 的风摆模式重叠。提交后只排一份 R4.1 `castle_road` 开启端复跑（desk 请求 `030`），用 `26c13546` 的历史图审阅；构建、渲染、贴花共存与像素结果均待实测。
- `030`（`d4060983`，作业 `20261128-070339-79496-eng-rock-c1cfa4`）：leehowpc / RTX 5080 / DX12，release 构建 439 s，捕获退出 0；线性岩槽反照率 lint 为 0.319465（阈值 0.25–0.40）。但世界显式引用的 R4.1 图集未加载，贴花 0、状态 `not_run`；desk 另因 `prop:firewood` 回退将请求记为失败（实际选择程序化 `firewood-stack`）。不归档缺贴花图，不判断共存或默认关闭像素门禁。请 desk 核对 Ground 原版图集及贴图包、确认 firewood 资产策略后再排复验；本次未重复提交。
- 同步 `d59df814` 时保留岩槽 lint、Vulkan 缓存落盘和完整的着色器冷热字节校验。恢复 Ground `1f94cd42` 原版 R4.1 图集描述；R4.1 专用策略显式指定 `prop:firewood` 为程序化，其他角色不变。gate 在图集解码和贴花放置成功后显式记录 `decals_status=ok`；数量和镜头可见性仍单独检查。先等 leehowpc 构建 `031`，通过后以 `030` 的同一场景、镜头和渲染参数复验一次；贴花与视觉共存尚未核验。
- `031` 在 leehowpc / DX12 上以 `dev-opt` 构建合并后的 `f4a1ce02`（`agf-client`、`agf-cli`，作业 `20261128-073315-3376-eng-rock-c1cfa4`，退出 0）。随后同一提交的 `032`（作业 `20261128-074745-7616-eng-rock-c1cfa4`，release，退出 0，desk 回执 `ok`）在 R4.1 `castle_road` 实测图集加载成功，贴花 151 枚、镜头统计可见 100 枚；岩槽线性反照率 0.319465，通过。Firewood 有效来源仅程序化，选中 `firewood-stack`。近景确认墙基岩面与苔阶共存；[审阅图、历史并排及哈希](research/renders/eng-rock/032/README.md) 已归档。历史并排不是开关像素对照；默认关闭的八机位门禁由 desk/INTEG 另验。

- INTEG 复查 `a5923fce` vs `d59df814`：dev-opt 工作区测试在岩槽 lint 单测因 E0689 编译失败；8 张无损主图中 7 张 0 px，`rivervale/road_approach` 3 px（各差 1 色阶），另 4 张 composition 图均 0 px。已给旧色阶测试常量显式注型，默认扫描地表混合恢复直接读 ORM.r 及旧常量，不改变 opt-in 算式。[审阅图](research/renders/eng-rock/integ-gate-fail/README.md)、[引擎审阅清单](research/eng-rock/integ-engine-part.md)。对新提交的 dev-opt 测试与同条件 8 机位 0 px 门禁均待 leehowpc 实测。
- 请求 `033` 在 leehowpc 对 `22c6b585` 完成 dev-opt 定向库测试：岩槽色阶回归 1/1（`20261128-090427-2201-eng-rock-c1cfa4`），着色器冷热字节一致与 Naga 校验 1/1（`20261128-090658-50011-eng-rock-c1cfa4`）；两阶段均退出 0。[实跑日志索引及 SHA-256](research/eng-rock/033-targeted-tests.json)。未占 GPU，未产出新图。完整 dev-opt 工作区与同条件 pack-free 八机位仍待 INTEG，不能判定旧 `road_approach` 的 3 px 已归零。
- INTEG 第二轮 `9b210b25` vs `d59df814`：dev-opt 575 通过 / 19 失败 / 16 忽略，desk 对照无新失败；DX12 release 8 张主图 6 张相同，`dragon_orbit` 1 px、`road_approach` 2 px，4 张 composition 图相同。[坐标、RGB 和旧失败审阅图](research/renders/eng-rock/integ-gate2-fail/README.md)。扫描地表默认路径恢复原 RGB/法线/ORM 取样与 AO 层权重，与增强路径隔离，二者共用后续光照。未改变世界、基线或阈值。本修补的 Naga / 冷热字节检查走请求 034；正式八机位像素复验另验。
- 请求 `034` 对 `b566bb22` 在 leehowpc 上完成 dev-opt 着色器冷热字节一致性与 Naga 校验（作业 `20261128-105746-10668-eng-rock-c1cfa4`）：先编译后执行，退出 0，1 通过、0 失败、0 忽略、65 过滤，测试本体 0.23 s、desk 请求总耗时 358.349 s。[实跑命令、日志及 SHA-256 索引](research/eng-rock/034-shader-validation.json)。未用 GPU、无新图；正式默认关闭八机位继续由 INTEG 比较 `d59df814` 与 `b566bb22`。新候选没有完整工作区测试或开启后的 DX12 捕获。

## 2026-11-27 · SHADOW-SOFT 050100：合并 `realism-2 7480e123` 静态复核与 `render.shadows` 热重载测试补全

- 静态复核提交 `6b380906`（合并 `origin/claude/realism-2` C1 基线 `7480e123` 并将 `render.shadows` 接入 `WorldLook`、`scene_gate::apply_world` 与 `world_hot::classify_world_diff` 穷举分支）：所有结构体字面量、`PartialEq` 派生、JSON Schema 与合同脚本（`tools/validate_contract.py`、`tools/validate_test_specs.py`）校验通过。
- 补全 `crates/agf-client/tests/soft_shadows_hot_reload_gpu.rs`：
  - 在 CPU 用例 `render_shadows_diff_is_uniform_not_noop` 中覆盖全部 14 个 `render.shadows.*` 叶子字段（均为 `RebuildTier::UniformOnly` 且非 `NoOp`），并新增 `HotWorld::set_path` / `apply_merge_patch` 与冷启动 `world_builder::build_world` 的 `WorldLook` / `Realism` 逐字段一致性断言；
  - 为 GPU 用例 `render_shadows_hot_edit_matches_cold_start_gpu` 增加可选 `AGF_HOT_RELOAD_EVIDENCE_DIR` 留图与 `soft_shadows_hot_reload.json` 摘要输出，便于后续在 leehowpc 通过 `test-filter`（`evidence_dir: true`）回收 4 张源 PNG 目检。
- 按 11:09Z 公告（`COMPUTE HOST = LEEHOWPC`），在 `logs/desk/LEEHOWPC-GO` 出现前暂不提交 desk 作业；待放行后在 leehowpc（RTX 5080 / DX12）顺序补齐合并后构建（`MERGE = BUILD`）、`soft_shadows_hot_reload_gpu` / `agf-render` GPU 回归、以及同宿主 DX12 配对 8 机位差分（基线 `7480e123`）。

## 2026-11-27 · SHADOW-SOFT 950：全工作区 CPU 回归核验（0 新增失败）

- 核验已完成 amax 全工作区 CPU 回归作业 `950`（`20261127-031616-68291-shadow-soft-8bb51e`，`claude/shadow-soft@787c34ed`，与 `6d09873e` 及当前 HEAD 的 `crates/**` / `Cargo.*` 代码树完全一致；记录 `lpc-run.json` SHA-256 `0aa7fdb114cf0928a9cd0d9d9b2459017bbe2716bd0139d38573892ebdc370f5`）。
- 全工作区共 **449 passed / 2 failed / 8 ignored**（CPU 拆分排除 4 项 GPU 用例）；唯一 2 项失败为 `agf-assets` 的 `asset_resolve::tests::default_catalog_lists_every_library` 与 `agf-cli` 的 `assets::tests::resolve_reports_every_world_role_with_missing_advice`（均属 `prop:hay` 基线断言），与 `amax-failures-baseline.txt` 逐名一致，**新增失败 0 项**。未改代码、未提交新作业，维持等待 INTEG 合并 `ab419b06` 及 desk 重合入 `6d09873e`。

## 2026-11-27 · SHADOW-SOFT 026200：`ab419b06` 基线迁移准入差分掩膜与候选报告

- 按重构裁决 TICKETS 08:25Z（`ab419b06` 获准以基线迁移合入，新基线由 INTEG 从合并后的候选 HEAD 采集），从 `submit-results/008-3q47cbk0` 恢复的 amax / Vulkan 无私包原始 PNG 生成全部 4 个 Rivervale 机位的零阈值精确二值差分掩膜（640×480 无损 PNG）、三联叠加证明图（Q88 JPEG，长边 ≤ 2000 px）及四机位总览图，全部目检并校验像素与哈希。
- 四机位定量核验：曝光因子前后逐位一致（`delta = 0.0`），引擎深度 prepass 精确网格上 `Sky` 与 `Subject`（城塔）变化均为 **0**（`road_approach` 远离叶片轮廓的 4×4 主堡内部块同样为 **0 / 24,288 px**），右侧近坡真实树影在二值掩膜中保留清晰 0 差黑洞（最大封闭阴影空洞 **1,556 px**、下坡右缘阴影区 **1,238 px**）。
- 交付与挂接：[INTEG 候选报告](handoff/shadow-soft-ab419b06-candidate.report.md)、[四机位差分掩膜索引](research/renders/shadow-soft/ab419b06/baseline-masks/README.md)及 [ab419b06 验收总索引](research/renders/shadow-soft/ab419b06/README.md)。未改引擎代码、未改写正式基线、未新增远端作业；等待 INTEG 合入 `ab419b06` 并从合并 HEAD 采集新基线，以及 desk 将后续纹理预算修复 `6d09873e` 重合入 `shadow-soft-trial`。

## 2026-11-27 · SHADOW-SOFT 008/009：差分区域复核

- 从 amax / Vulkan 的无私包原始 PNG 复算 RGBA；道路机位 81,463 px 全部位于近坡或前景树冠，坡面仍有局部投影，塔楼、天空、曝光增益不变。Rivervale 另两个非零机位仅近场坡脚改变；航拍及 Castle Dragon 四个命名机位完全一致。七个整体变暗的像素只降低单个通道 1 级、均落在原变化区域内。
- [八张热图、五张前后裁图和区域归因](research/renders/shadow-soft/ab419b06/diff-review/README.md)，与 007 的裁剪负对照及洞外保留投影证据相符。只归因 `b4eabd2a` → `ab419b06` 可见变化，不更新正式基线；交 INTEG 审阅，合并门禁另跑。

## 2026-11-27 · SHADOW-SOFT 021800：远地形阴影片元纹理预算修复

- 引擎提交 `6d09873e` 将地形高度场采样绑定 `hf_height`（`group 2 / binding 1`，`R32Float`）收紧为纯顶点可见（`ShaderStages::VERTEX`），把归一化高度打包进已有且已对片元可见的法线纹理未使用 alpha 通道（本分支 `hf_normal.a`，合入 `showcase-engine` 后对应 `hf_maps` 第 0 层 `.a`），并在 `FieldGpu` / `TerrainField` 增加 `height_range`（最小高度、高度跨度、单步量化步长）。
- `chunk_heightfield_shadow` 改用 `hf_shadow_height_at` 经硬件双线性过滤采样法线贴图 `.a` 通道，并保留 0.5 步长量化余量防止缓坡自遮挡；未放宽或改动 `lib.rs` / `terrain_chunks.rs` 纹理预算上限（保持 14 张片元采样纹理契约），默认关闭时零像素变化（法线 `.xyz` 编码与默认分支不变）。
- 在 amax / Linux / Vulkan GPU1（RTX 3090，驱动 `560.35.05`，UUID `GPU-33941e64-0e3e-4c36-15c1-c9c4b2b87463`）运行作业 `20261127-023813-25016-shadow-soft-8bb51e`（与 `6d09873e` 同一树 `278a76738425260eafd1400db3955a9be2f2e9dc`）：`agf-render --release --features gpu-tests,shader-hot` 下 `--lib` 60 项（含新增 Naga 静态入口检查 `terrain_fragment_entries_do_not_read_hf_height` 与打包精度测试 `normal_alpha_height_packing_preserves_normals_and_bounds`）、`soft_shadows` 2 项、`soft_shadows_gpu` 5 项（含远地形阴影热重载逐像素一致）、`terrain_chunks_gpu` 2 项全部通过（0 失败，1 性能测试按标记忽略），退出码 0。待 desk 重合入 `shadow-soft-trial` 做 showcase 试拍与 DX12 后续回归。

## 2026-11-27 · SHADOW-SOFT 021201：远景环阴影内洞实测

- 修复 `ab419b06` 在 amax / Vulkan 的 `007`：4 通过、0 失败、1 性能测试忽略。洞内差异 0 像素；接缝所测 RGB 通道和有投影 178、停用 359；热关闭裁剪令 16,384 像素变暗，恢复后与冷启动 RGBA 完全相同。
- 与修复前 `b4eabd2a` 的同 GPU1、无私包 PNG 对照：Castle Dragon 四个命名镜头及 Rivervale 航拍共五对 RGB 完全一致；Rivervale 另三对的近景局部变亮，主要是道路机位右坡和前景树冠上的假阴影消失。两份 desk 失败回执保留，远端原件恢复齐全，Rivervale 仅补漏掉的候选侧；无基线更新。
- [八机位对照、目检与原件哈希](research/renders/shadow-soft/ab419b06/README.md)。可交 INTEG 作独立修复评审；未做 INTEG 合并门禁、私包美术验收、DX12 或性能判断。

## 2026-11-27 · SHADOW-SOFT 021200：远景环阴影内洞

- 级联阴影沿用四叉树的切割分组；只有远景环的切割组走深度片元裁剪，按主视图的同一世界 XZ 内洞判定丢弃被近场替代的片元。跨洞补丁的洞外部分仍投影，原阴影偏移、近场网格洞和远景外缘行为保持不变。无新世界字段、开关或采样纹理。
- 新离屏回归覆盖 1025 分辨率的合成远景环：洞内与停用远景环投影逐像素相同，接缝内侧保留由洞外投来的真实阴影；热编辑禁掉裁剪须重现伪影，恢复后须与冷启动逐像素一致。
- 实测待 desk：请求 `007` 由 runner 在发布后派发 CPU/Naga 和 GPU 回归；随后以修复前的 `b4eabd2a` 为对照，依次回收无私包 Rivervale、Castle Dragon 两组共 8 个命名镜头的无损差分和目检记录。不重设基线；尚无 GPU 或像素验收结论。

## 2026-11-27 · SHADOW-SOFT 015314 回归与取证

- `3c673578` 在 amax GPU1/Vulkan 的请求 `003`：CPU/Schema/Naga 2 项、真实 GPU 5 项通过，无失败、无跳过。请求 `004` 480p 重拍确认塔冠、塔基和全投影入画；0.533° PCSS 根/中/尖半影为 1.36/1.89/2.81 px，柱体 GPU 帧跨度 p50 0.709→0.744 ms（PCF→PCSS）。远山的两档同时改变 PCSS/高度场，单轮读数不证明性能收益。
- 请求 `006` 在同一 GPU 上以无私包的 PNG 比较 `835994c4` 与 `3c673578`：Castle Dragon 四个命名输出全部 0 px（其中缺龙模型的 orbit/chase 是同一画面）。请求 `005` 的 Rivervale 基线回收退出 20，无候选或指标。完整 8 相机门禁、DX12 与独立 Showcase 106 对拍仍未验收。
- [目检对照](research/renders/shadow-soft/3c673578/README.md)与[作业摘要、原件和审阅图哈希](research/renders/shadow-soft/3c673578/summary.json)。下一步由 desk 排查 Rivervale 回收；Showcase 试拍车道先排查近/远地形管线的片元绑定可见性，再发同版本配对。

## 2026-11-27 · SHADOW-SOFT 0002 交叉审查

- 正式世界加载器先过 JSON Schema：补上此前仅在 Rust DTO 中存在的 `render.shadows`，回归从实际最小世界调用 `load_world_bytes`。另补宽搜索、小遮挡物 GPU 用例，覆盖原采样盘的中心盲区。
- PCSS 搜索采样加入中心点，按实际 texel 中心比较接收面深度，对矩形正交投影按两轴独立换算米制半径，搜索上限与 PCF 半径分离。保留默认关闭的旧路径。探针扩大总览相机以容纳塔冠和全投影，改用 GPU 时间戳帧跨度中位数，旧图及 wall-time 积累仍保留作历史证据。
- 本轮已做静态合同、源码和历史图目检；修改后的 CPU/Naga、离屏 GPU 和热重载由 desk 请求 `003` 在发布后运行。正式 8 相机 PNG 差分、柱体/远山复拍、相机 106 trial 对拍尚未验收；不将旧探针或本版同程序开关往返视为跨版本 0 px。

## 2026-11-27 · ENG-FAR-TERRAIN：leehowpc DX12 默认关闭八镜头 0 px

- 候选 `40330e1b` 对基线 `7480e123`，同机 leehowpc / DX12 / RTX 5080。两侧 `release`、`standard_v1`（1x MSAA，无 TAA）、640×480、pack-free pixel twin。解码 PNG 后 8 个镜头 changed / max / mean 都是 0，文件字节相同。
- Castle Dragon 是 Desk `012`：基线作业 `20261127-133438-46707`，候选 `20261127-142501-45966`。SHA-256 前 12 位：`castle_road` `5f6819f0341d`，`dragon_orbit` `833a35feaa9f`，`dragon_chase` `eb023e1089ad`，`road_lookup` `f55d5933f029`。两侧都缺 `tree:oak`，回退到程序化 oak。
- Rivervale 是 Desk `013`：基线作业 `20261127-143333-89142`，候选 `20261127-144003-95277`。`concept_castle` `44c48f94b4f9`，`road_approach` `38cb759f274f`，`aerial_three_quarter` `f33b8bb6ebbf`，`dragon_orbit` `d323252d4d78`。两侧都缺 `tree:birch`。
- 这是默认关闭路径：两个世界都没有 heightmap 和新图层控制。候选现编 release，verdict `build`，不是 shader-hot。
- 同提交 Desk `011` 是默认 `dev` 的窄库测试，不是 dev-opt。失败名与 `pc-failures-baseline.txt` 里这次跑到的条目一致，没有新增。`agf-render` 库测试 61 过 0 败。整库 `workspace-test` 被槽位回收，没有完整失败名对照。
- Desk `015` / `20261127-153744-50905-eng-far-terrain-4c9edf` 在 leehowpc 对 `ade37b99` 执行 `tools/check_luau.sh --require`，退出 0，dirty 0。引擎树与 `40330e1b` 相同。
- 尚未完成：`--profile dev-opt` 的 `terrain_chunks_gpu` 和小区域 `world_build_determinism`（`test-filter` 还没有 profile 字段，等台票 0040）；amax/Vulkan 配对；Showcase 开启对照。不据此提交 INTEG 合入。

## 2026-11-27 · ENG-FAR-TERRAIN：合入 C1 `7480e123`

- 将 `origin/claude/realism-2` `7480e123` 合并进 `claude/eng-far-terrain`（merge，非 rebase）。文本冲突只有本页；两侧记录都保留。引擎差异相对该头仍是 `b315f7f8` 的默认关闭远环 DEM 与图层材质，没有带入场景数据。
- `FarRing`、`LayerDesc` 与 `surface_rule` 的自动合并保留了关闭路径：没有 heightmap、没有新图层控制时不启用 far material。`shader_hot` 源列表相对 `25e5087a` 未改，outdoor / terrain_chunks 仍在同一单元里。
- leehowpc/DX12 的 `agf-client`+`agf-cli` 构建，以及相对 `7480e123` 的严格八镜头对照，都还没跑。

## 2026-11-27 · ENG-FAR-TERRAIN：950 收件与 C1 基线切换

- amax 作业 `20261127-031614-67723-eng-far-terrain-4c9edf`（Desk 950，`66c3f1d9`）工作区测试退出 101：487 通过、2 失败、10 忽略。完整失败名与 001 和同主机 `25e5087a` 基线 903 一致，新增 0、消失 0。该结果仅覆盖旧基线上的引擎，不是 C1 合并后的运行结果。
- Desk 已修复像素作业回传，正式默认关闭门禁的基线改为 `7480e123`。本车道尚未包含 C1；等 Desk 将该提交合入车道、完成构建并推送后，再串行发 Castle Dragon 与 Rivervale 的严格无资产包 PNG 对照。旧基线原图保留为历史证据，不能替代 C1。本轮未启动新渲染，严格八镜头差值未测。

## 2026-11-27 · ENG-FAR-TERRAIN：同主机工作区失败对照

- 同主机基线已安装：`eng-foliage-tf` 903 / `20261127-022228-2686-eng-foliage-tf-2a191c`，干净 `25e5087a`，amax，480 通过 / 2 失败 / 10 忽略。候选仍是 Desk 001 / `20261126-235115-92370-eng-far-terrain-4c9edf`，干净 `b315f7f8`，487 通过 / 2 失败 / 10 忽略。
- 对两份原始日志用 `test-failures.py` 的目标名规则逐条对照：失败集合相同（两项 `prop:hay`），没有状态变化，没有只在基线出现的用例。候选多出的 7 项全部通过，都是本切片的 DEM、材质、热冷字节和布局测试。`amax-failures-baseline.txt` 两行不带 crate 前缀，包装器的 added/removed 会因此错位；验收以两份日志的完整失败名为准，新增 0。
- 严格八镜头候选侧和 Showcase 开启对照仍未跑。950 是文档提交上的工作区重测，不改变上述引擎对照。

## 2026-11-27 · ENG-FAR-TERRAIN 0002：确定唯一引擎候选

- INTEG 只取 `b315f7f8`（基于 `25e5087a`），不叠加 `9384ce55`。后者依赖原数据分支已有的远景材质基座；两份 DEM 生成文件相同。本车道还保证旧程序远环默认关闭、冷热映射一致、关闭时保留原法线 alpha。本轮未改引擎、场景或冻结基线。
- Desk 006 / `20261127-014524-26260-eng-far-terrain-4c9edf`：amax 上对仅增加取证文档和图的 `8f40aee9` 执行 `tools/check_luau.sh --require`，退出 0。工作区沿用同引擎 Desk 001：487 通过、2 项 `prop:hay` 失败、10 忽略；与历史失败名单比新增 0，同主机基线仍缺。
- Desk 007 / `20261127-014554-31250-pixel-twin-eng-far-terrain-f8d4ba801482`：严格 Castle Dragon 基线在 amax/Vulkan GPU0 退出 0，本机日志回传再次出现 Errno 35（Desk 退出 20），候选未运行。严格八镜头无对照结果；保留 003/005 已取回的严格基线，等 Desk 补候选侧，不以 002 的非严格四镜头替代。

## 2026-11-27 · ENG-FAR-TERRAIN：默认关闭的 amax 验证

- 引擎候选 `b315f7f8` 基于 `25e5087a`。本次只归档取证；未改引擎、场景数据、默认资源或冻结基线。
- amax CPU 工作区测试（Desk 001）执行到全部测试目标结束：487 通过、2 失败、10 忽略；另筛出 4 项 GPU 测试。两项失败均为 `prop:hay` 断言，属于历史 leehowpc 失败集；同主机的 `25e5087a` 失败集合尚未验明。远环 DEM、热编辑与冷构建映射、Outdoor 热冷 WGSL 字节一致及 Naga 验证通过。
- [002 审阅 JPEG、同镜头对照、指标与哈希](research/renders/eng-far-terrain/README.md)：amax/Vulkan 上 Rivervale 四机位解码 PNG 均 0 像素差；两边补入相同六项锁定的公开素材。不是严格无补入的八机位门禁。003、005 严格基线原图已取回，但两次 Desk 收件均因本地日志转发报错未启动候选；等待 Desk 补候选，不重拍基线。
- 004 合成 GPU 回归在 amax 编译队列被取消（退出 143，未编译或运行）。另需 Showcase 106/1014 的同机同素材开启/关闭对照。严格八机位、同主机工作区失败集合与选定候选的 Luau 门禁尚未通过；不提交 INTEG 合入。

## 2026-11-26 · INTEG-C1 8机位像素变化清单与二分归因

- **任务**：在无私有资产包（pack-free）环境下对照新 `origin/claude/realism-2` 像素基线 `25e5087a`（及合并共同祖先 `4f71c728`）完成 C1 候选 `835994c4` 的 8 机位 1280×720 无损 PNG 变化统计与提交级二分归因。
- **对比结果（`835994c4` vs `25e5087a`，`leehowpc / DX12`）**：
  - `castle-dragon` 4 机位变化 **95.31%–99.48%**（`castle_road` 916,795 px / max 197，`dragon_orbit` 881,309 px / max 196，`dragon_chase` 878,410 px / max 238，`road_lookup` 908,772 px / max 197）。
  - `rivervale` 4 机位变化 **80.06%–91.18%**（`concept_castle` 840,287 px / max 183，`road_approach` 740,151 px / max 201，`aerial_three_quarter` 737,875 px / max 140，`dragon_orbit` 744,641 px / max 182）。
- **二分定位结论**（见 [变更清单](research/renders/integ-c1/c1-change-list.md) 与 [汇总 JSON](research/renders/integ-c1/c1-pixel-summary.json)）：
  - `4f71c728..835994c4` 对 `crates/agf-render/` 与 `crates/agf-core/` **零改动**（无着色器/后处理/色调映射/雾效改动）；`4f71c728` 与 `15486f47` 在 8 机位上 0/921,600 px 差异。
  - **纯引擎改动**（`6a30986f`、`eeede035`，作业 `20261126-181710-42541-integ-c1-bisect-6b439c`）：仅影响 1,616–13,906 px（0.18%–1.51%），来自 `compound_build.rs:413-414`（`whole_model` 改用 `footprint_ground` 使 `rivervale-far-castle` 下沉入山顶）、`world_builder.rs:1734-1739`（`windmills` 改用 `footprint_ground`）、`compound_build.rs:215-244`（`road_ribbon` 修正三角形绕序、电介质与切线使道路不再发黑）及 `world_builder.rs:1640-1646`（`props` `footprint_ground`）。
  - **`rivervale` 与 `castle-dragon` 大幅变化的根本原因**：`rivervale.world.json` 本身包含城堡与远堡，且 `castle-dragon.world.json` 通过 `"extends": "rivervale.world.json"` 继承其配置；P-9b（`3ae70e8f..d2b5b8fb`）直接修改了 `rivervale.world.json` 与 `examples/compounds/rivervale-{,far-}castle.plan.json`，其中 `78b36884`（跟进 `b6686165`）修改 `sky.light_rig.approach` 使太阳方位与 HDRI 偏航旋转 `2.1°`（单独即改变 **49.1%–85.1%** 像素，作业 `20261126-185449-66919-integ-c1-bisect-6b439c`），其余变化来自 `trees.season = "summer"`、`scatter` 替换、`corridor` 清树及城堡/风车/鸟群/悬崖岩重排。`fbf2a1d2`（`castle v6 crag`）本身对这 8 个机位贡献为 0 px。
- **交付与状态**：8 张前/后/8×差异对照页已提交至 `docs/research/renders/integ-c1/`；当前状态 `waiting-on: coordinator review of C1 change list`。

## 2026-11-26 · ARCH-M1-C1 0001e/0001f 缓存根因修复与三项门禁重跑

- 在新干净候选 `a1917c2e`（基于 `28ea5d6c` 撤销 `0690c056` 的首发布者胜出权宜做法，改为四处缓存完整输入键、debug/test 同键二次插入逐字节一致性断言与互斥锁防毒化修复、`ScatterLayer::dedup_equal_meshes` 内容去重及资产包热改失效测试）完成 leehowpc / DX12（RTX 5080，驱动 `621.40`）三项门禁逐一单跑复验（`0690c056` 结果不再作为 C1 验收证据）：
  - 逐字节复现对照结论（`014`）：`same_key_rebuilds_are_byte_identical_across_all_four_caches` 在 `tree_species::species`、`scanned_trees::species`、`world_scatter::prop_lods`、`world_scatter::grass_groups` 四处均完成无缓存双建（及 `tree_species` 4 线程并发构建），全部字段逐字节一致；`insert_checked` 的等值断言保持开启；此前 `28ea5d6c` 的 `013` 暴露了测试内 `catch_unwind` 捕获 panic 时持锁导致 `Mutex` 毒化（3 通过 / 6 失败，`exit 101`），已在 `a1917c2e` 改为 panic 前先 `drop(map)` 释放锁。
  - `world_hot` 独立单测（请求 `014`，作业 `20261126-173106-23709-arch-m1-c1-024fd1`）：**9 通过 / 0 失败 / 0 忽略**（`exit 0`，114.84 s），覆盖原 5 项 + 新增 4 项（四缓存逐字节复现、完整输入键、同键二次插入变异 panic 与等值放行、资产包原地热改失效）。
  - GPU `hot_reload_gpu`（请求 `015`，作业 `20261126-173447-40163-arch-m1-c1-024fd1`，`--release --features shader-hot`，带 `evidence_dir` 拉回 21 张 640×360 源 PNG）：**1 通过 / 0 失败**（`exit 0`）。10 连拍首帧 `19847.3 ms`、后续 `12.2–16.4 ms`；世界 uniform `0.2923 s`、`render.auto_exposure` `0.2726 s`（`uniform_only`）、`render.temporal`（8 帧预热）`0.3069 s`（`uniform_only`）、WGSL `0.0498 s`（`gen = 3`）、材质 `0.0099 s`（16 部件）。独立无损解码 21 张源 PNG 核对：6 组冷热/坏 WGSL 保护对照全部 **`0 / 230,400` 变化像素（`max_abs = 0`）**，5 组改动项均真实改变像素。更新后的盖章审阅拼图与逐项哈希见 [ARCH-M1-C1 审阅页](research/renders/arch-m1-c1/README.md) 与 [verification.json](research/renders/arch-m1-c1/verification.json)。
  - 全工作区 `workspace-test`（请求 `016`，作业 `20261126-174103-70413-arch-m1-c1-024fd1`）：完整执行至 doc-tests 与汇总，**439 通过 / 19 失败 / 8 忽略**（`exit 101`，`world_hot` 9 项全过）；用 `test-failures.py` 对照 `pc-failures-baseline.txt` 逐项比对为 `added: []`、`removed: []`（非全绿，仍存在 19 项基线已知失败）。
- 剩余未关闭门禁保持明确：C1 城堡默认画面 `Pixel-Diff-Baseline` 仍待 desk / INTEG-C1 指定基线 worktree 后对比；AgX `RenderDesc.look` / 96 字节 `PostParamsGpu` 与镜头 rig 新字段仍不在当前候选内。

## 2026-11-26 · ARCH-M1-C1 最终验收（`render.auto_exposure` / `render.temporal` 与并发缓存修复）

- 在候选 `0690c056`（含 `de17d49a` 新增的 `render.auto_exposure` / `render.temporal` GPU 冷热逐像素对照测试，以及 `0690c056` 对 `tree_species` / `scanned_trees` / `world_scatter` 进程级缓存 `.entry().or_insert().clone()` 并发覆写根因修复与 4 线程屏障回归测试）完成 leehowpc / DX12（RTX 5080，驱动 `621.40`）复验：
  - `world_hot` 独立单测（请求 `012`，作业 `20261126-170205-48466-arch-m1-c1-024fd1`）：**6 通过 / 0 失败 / 0 忽略**（`exit 0`，13.83 s）；同批 `009` 因与 `010` 同时等待锁释放触发 `lpc` 缓存同步竞态返回 `exit 20`，已在同提交干净单跑 `012` 补闭环。
  - `hot_reload_gpu`（请求 `010`，作业 `20261126-155304-87911-arch-m1-c1-024fd1`，`--release --features shader-hot`，带 `evidence_dir` 留存全部 21 张 640×360 源 PNG）：**1 通过 / 0 失败**（`exit 0`）。10 连拍首帧 `15403.6 ms`、后续 `11.1–16.2 ms`；世界 uniform `0.2769 s`、`render.auto_exposure` `0.2645 s`、`render.temporal`（8 帧预热）`0.2887 s`、WGSL `0.0683 s`（`gen = 3`）、材质 `0.0113 s`（16 部件）。独立无损解码 21 张源 PNG 核对：常驻首帧、世界 uniform、`render.auto_exposure`、`render.temporal`、坏 WGSL 拒绝保留、WGSL 热重载全部 **6 组冷热/保护对照均为 `0 / 230,400` 变化像素（`max_abs = 0`）**，两项新增 render 字段均真实改变像素（`230,400 px / max 13` 与 `139,237 px / max 195`），维持 `UniformOnly` 分级无需降级。审阅拼图与逐项哈希见 [ARCH-M1-C1 审阅页](research/renders/arch-m1-c1/README.md) 与 [verification.json](research/renders/arch-m1-c1/verification.json)。
  - 全工作区 `workspace-test`（请求 `011`，作业 `20261126-155304-87910-arch-m1-c1-024fd1`）：完整执行至 doc-tests 与汇总，**436 通过 / 19 失败 / 8 忽略**（`exit 101`，`world_hot` 6 项全过）；用 `test-failures.py` 对照 `pc-failures-baseline.txt` 逐项比对为 `added: []`、`removed: []`（不是全绿）。
- 剩余未关闭门禁保持明确：C1 城堡默认画面 `Pixel-Diff-Baseline` 仍待 desk / INTEG-C1 指定基线 worktree 后对比；AgX `RenderDesc.look` / 96 字节 `PostParamsGpu` 与镜头 rig 新字段仍不在当前候选内。

## 2026-11-26 · ARCH-M1-C1 验证回收

- leehowpc / DX12 在干净候选 `b2254280` 上通过默认构建、world_hot 5/5、play_script_bridge 4/4、rge-script 31/31、GPU 热加载 1/1。GPU 热改到帧：世界 uniform 0.3016 s、WGSL 0.1150 s、材质 0.0112 s。独立留图作业的三对冷热源 PNG 及坏 WGSL 拒绝前后均为 0 像素差；[审阅图与逐项结果](research/renders/arch-m1-c1/README.md)。
- 全工作区作业 `20261126-142554-3902-arch-m1-c1-024fd1` 达到 doc-tests 和最终汇总：435 通过、19 失败、8 忽略、exit 101。按测试目标与全名逐条对照 desk 基线，新增 0、移除 0；不是全绿。
- C1 城堡默认画面仍缺 desk 指定的独立 C1 基线；合成 GPU 图不替代该门禁。AgX 96 字节布局与镜头 rig 新字段仍不在受测候选内。

## 2026-11-26 · ARCH-M1-C1 0001 当前城堡候选的世界热改分级

- 基于 `835994c4`。灰模及依赖镜头的植被走廊、布景改动进入整世界重建（可复用地形缓存）；不影响世界构建的镜头改动继续复用场景。世界根、渲染及相机 DTO 的穷尽匹配阻止新增顶层成员静默落入轻档；冷建和热改共用 WorldLook 解析。
- 增加当前 C1 Schema 新增的 91 个路径及补充回归，共 105 个单点改值样例覆盖两处 relief，并增加灰模热改/冷建和镜头资源复用测试。现有 Python 环境的合同与测试规格校验通过，105 个合法改值通过世界 JSON Schema 静态检查；尚未运行本变更的 Rust 测试、DX12 或像素验收。
- 此候选未含 AgX look 及 96 字节后期参数、镜头 rig 三个字段或若干审计清单中的独立城堡补丁；未从别的车道搬入。待 runner 提交后收取 desk 请求 001–005；全工作区、C1 默认图像对比和其余字段等集成车道安排。

## 2026-11-27 · FX-SMOKE 000500 烟囱实拍与 106 全景准备

- Desk 补采两张近景均成功，原 PNG、JPEG 审阅图、带戳并排图、作业 ID 和差异摘要见[烟囱近景实拍](research/renders/fx-smoke/233600-chimney/README.md)。右烟囱开烟后可见完整的下风烟羽；两帧使用不同物理 GPU，不作为同卡逐像素门禁。
- 106 全景新增固定曝光开／关场景，共用原机位、灯光与帧时间；仅开烟版有生产尺度烟源。全景尚未运行：待兼容展示引擎具备烟效、完整模块库及资产，再由 Desk 串行采集。未提交 4K 或改基线。

## 2026-11-27 · FX-SMOKE 233600 烟囱近景重试

- amax/Vulkan 的关烟请求 018 已读到新模块库清单 `93f26fa0…`，Release 构建完成；但当前分支不支持 Desk 额外传入的 `--module-library`，参数预检退出 26，未进入 GPU。开烟未提交，无图像、资产计数或视觉结论。已交 Desk 可保留模块库环境变量的串行补采命令。[本次作业记录与阻断](research/renders/fx-smoke/233600-chimney-retry.md)

## 2026-11-27 · FX-SMOKE 232656 关烟近景收件

- Desk 016（amax/Vulkan）在构建与渲染之前因厨房模块库清单缺失而退出 26；没有 PNG 或视觉结论。已将补库命令与来源校验交给 Desk。补齐后用新编号重试关烟，再串行取开烟帧；106 生产档仍待近景通过和兼容展示提交。[作业记录与阻断](research/renders/fx-smoke/232656-close-up.md)

## 2026-11-27 · FX-SMOKE 232245 烟雾可见性

- 重算 224458 的 amax 原始 PNG：106 机位两簇变化分别为 320 和 617 像素，落在两处烟源投影的上方及下风侧；两帧曝光倍率均为 0.3773934245。不是开关失效或烟羽完全被裁掉。源附近仍可能被墙体遮挡，不能从全景反推遮挡比例。
- 提高展示烟雾的粒子尺寸、Alpha 和发射率，保留软深度和受光。新增隔离城堡厨房模型的固定曝光近景，开烟版只多一个高发射率烟源。新场景通过当前 world Schema；近景首次 Desk 请求 016 待提交后运行。未验收新参数，未跑 106 重拍或 4K。详见[诊断、输入和收片步骤](research/renders/fx-smoke/232245-visibility.md)。

## 2026-11-27 · FX-SMOKE 224458 amax 关／开烟补采

- Desk 串行作业 008／009 均已产出 854×480 PNG；两份 Desk 回执都报 20，但远端记录分别为 20（多余拉取路径）／0（本地转录错误）。按原作业 ID 取回两帧，无重渲染。同一 amax／Vulkan／RTX 3090、106 机位、1014 灯光，构图均 10/10。
- 开烟后两处淡灰烟可见，解码 RGB 变化 937/409,920 像素。两帧各有相同的 81 个构件未放置，因此[带戳审阅图、并排板及哈希](research/renders/fx-smoke/224458-amax/README.md)仅用于烟效诊断，不作为完整展图。未发 4K；关烟的 8 机位门禁仍待无私有包的 amax／Vulkan 基线。

## 2026-11-27 · FX-SMOKE 224044 切换到 amax

- 试用提交 `eb4e595f` 已发布且工作树干净；两份展示 PNG 请求仅通过 Desk 空跑的版本和参数检查。线上 PNG 模板仍生成 Windows `cmd /c` 命令链，映射 GPU 后端到 Vulkan 并不能在 Linux 执行此命令。未重发已知不兼容的请求；已把串行取图命令交给 Desk。
- **无新作业或展示图，未做视觉验收。** 下一步是在 amax/Vulkan 同机收关烟、开烟两张 854×480 PNG，无资产回退后目检和归档。关烟像素门禁另等 ARCH-VK 0002 的无私有包 Vulkan 基线，不与 DX12 数值混比。

## 2026-11-27 · FX-SMOKE 0005 展示对照重采

- Desk 已将 showcase-kit 模块库同步到 PC 试用工作副本。随后在已发布的试用提交 `eb4e595f` 上，按 106 机位、1014 灯光提交两份 854×480、4×MSAA PNG 请求（关烟／开烟，Desk 004／005）。004 等待构建槽时 SSH 断开（255），005 未找到 LAN 主机（3）。同参数重试 006／007 在 origin 校验阶段被拒；之后只读查询确认试用 ref 仍指向 `eb4e595f`，但 PC 的 SSH 握手仍未通过探测。
- **无新 PNG，资产回退计数和逐图目检均未执行，未生成对照板。** 不使用缺库的 003 旧帧。待 Desk 恢复计算连接、核对中断作业 004 的远端状态后，收片或用新编号重投；未修改引擎、世界数据或基线，未发 4K。

## 2026-11-26 · FX-SMOKE 0004 展示试用分支

- 只渲染试用提交 `eb4e595f` 在 leehowpc 上通过 `cargo build --locked -p agf-client -p agf-cli`。Desk 003 在 RTX 5080／DX12 导出 854×480、4×MSAA 的关烟帧；确认了 106 机位和 1014 灯光（60°／35°／5164 K／48,000 lx）。
- **展示对照未通过。** PC 工作目录 `fx-smoke-trial-4d6066` 读不到 `target/showcase-kit/library` 的 manifest；程序跳过该库后仍退出 0，构图只过 8/10。此帧不作对照，不归档审图。待 Desk 同步模块库后，用同一试用提交重采开／关烟；未发开烟或 4K，未合并试用分支。

## 2026-11-26 · FX-SMOKE 175245 关烟 C1 门禁

- Desk 014/015 在 leehowpc／DX12 的无私有包独立工作树分别采集了基准 `835994c4` 与关烟候选 `b3107410`。640×480、单采样的 PNG 解码 RGB 对照为 **8/8 机位 0 px**；已独立复算并目检。见[逐机位数据、执行记录、并排对照及哈希](research/renders/fx-smoke/175245/README.md)。
- 仅通过相对 C1 的关烟门禁，未重置旧基线；待 Desk 提供只渲染试用分支再验证 1014 展示场景的开烟效果。未提交正式 480p 展图或 4K。

## 2026-11-26 · FX-SMOKE 010–013 实测

- 干净的 `42e940ce` 在 leehowpc 上通过默认构建、5 项 CPU 用例和 1 项 RTX 5080／DX12 离屏用例。全遮挡与热编辑／冷启动均为 0 px，软边中心 R 为 83（无烟）／108（软边）／163（硬边）。
- 默认关闭的八机位对 `15486f47` 为 **0/8 零差**。未加烟 C1 已有同量级漂移；013 与 C1 的剩余差为 518–15668 px，且资产解析的木桶输入不同，尚不能归因于烟雾。见[逐机位数据、作业记录摘要、目检与哈希](research/renders/fx-smoke/164704/README.md)。未改阈值或基线；待 INTEG 同资产 C1 对照，未发 480p 或 4K。

## 2026-11-26 · FX-SMOKE 0003 编译修复

- 裸世界构造补齐 `particles: None`，保持默认关烟。修正 CPU 着色器测试的模块路径，保留 Naga 解析与校验，并逐字节对照磁盘热组装与冷构建嵌入的粒子 WGSL。未改热加载注册表、生产渲染逻辑或场景数据。
- 桌面 runner 提交并推送后重跑：010 默认构建、011 CPU 粒子测试、012 GPU 热编辑/冷启动等价、013 相对 `15486f47` 的默认关闭八机位 PNG 基线。结果待收件；本项未发 480p 或 4K 展示图。

## 2026-11-26 · FX-SMOKE 006–009 实测

- leehowpc / DX12 验证了干净的 `913052bf`。008 在 RTX 5080 上以 4×MSAA 跑过一项离屏测试：全遮挡帧像素相等，交界处中心像素红通道为 83（无烟）/ 108（软边）/ 163（硬边），热编辑与冷启动帧像素相等。
- 006 默认构建、007 CPU 单测请求、009 release 基线请求均退出 101：裸世界构造漏初始化粒子字段，CPU 测试还缺 WGSL 注册模块的限定路径。CPU 用例未执行；八机位未渲染，像素差不可用。展示场景开关仍各有相同 12 处既有 Schema 拒绝，未发正式 480p 或 4K。见[作业摘要与哈希](research/renders/fx-smoke/152645-verification.md)。

## 2026-11-26 · FX-SMOKE 0002 常驻烟窄移植

- 实现常驻点/盘发射、60 Hz CPU 固定步进与首帧预热；缺省不启用。世界效果包使用既有草的 XZ 朝向，离屏与窗口共用软深度、受光、预乘 HDR 的实例化绘制；仅追加粒子 shader 的热注册。场景开烟 overlay 含主堡和右塔两处候选，不改基础世界、机位或灯光。
- 合同/测试规格的本地 Python 校验通过；独立 Schema 检查接受最小世界关闭、开启及 null，拒绝事件字段。原始展示世界与开烟 overlay 仍因同样的 12 处旧字段无法进入场景构建。编译、Rust 测试、GPU 深度与热/冷像素等价、默认八机位像素对照交 desk 请求 006–009，尚无结果。正式 480p 图待兼容场景；未提交 4K。边界和下一步见[粒子移植笔记](research/renders/fx-smoke/approach.md#0002-常驻粒子窄移植)。

## 2026-11-26 · FX-SMOKE 0001c 展示场景迁移

- 在 C1 基线 `835994c4` 上逐字节引入 `88b7bf3f` 的 `showcase-v6.world.json` 和其天气族数据。保留 C1 已有的两份城堡 plan 和两份 LUT；未合入展示分支或改动引擎。引用清单及来源见 [预检笔记](research/renders/fx-smoke/approach.md#0001c-场景数据迁移)。
- 源场景通过来源 Schema（重复键按后者覆盖）；C1 Schema 在 12 个对象位置拒绝额外属性，当前不能加载为烟雾对照。合同与测试规格的 Python 校验均通过，但不覆盖此场景加载门禁。本项未投 PC 作业、未渲染。继续 0002 的常驻烟切片；展示对照在协调方确定 C1 兼容数据/支持能力后执行。

## 2026-11-26 · FX-SMOKE 0001b 移植预检

- C1 上确认择取旧粒子分支的常驻发射、60 Hz 模拟与软深度渲染；不合旧分支，不采用上一轮独立原型作为第二套烟合同。来源、场景依赖、热加载接点与验收规划见 [预检笔记](research/renders/fx-smoke/approach.md)。
- 本项只交研究笔记，场景迁移和最小移植分别留给 0001c 与 0002。未运行新 PC 作业，未验证 C1 的 GPU 图、热加载或八机位像素。

## 2026-11-26 · INTEG-C1 001 城堡栈合并候选

- 以 `4f71c728` 为第一父提交，原样合入 `fbf2a1d2`；仅人工合并本页，保留两侧记录。未修改受保护的热加载、脚本或渲染管线代码。
- 本地合同及测试规格校验通过。随后 leehowpc（Windows 11 原生）对干净的合并提交 `2e8afe86` 执行 `cargo build --locked -p agf-client -p agf-cli`：desk 请求 `001`，作业 `20261126-133946-88524-integ-c1-02bbfb`，退出码 **0**，Cargo `dev` 冷构建耗时 **3 分 05 秒**。未取得 GPU 锁，未执行测试或渲染；仅默认 CPU 构建门禁通过。
- 作业记录 `lpc-out/20261126-133946-88524-integ-c1-02bbfb/lpc-run.json`（相对支持目录 `logs/`），SHA-256 `f5747ef0af450f0f726cbc7c85ed8108a86d1864f161810113fb614d47e91d55`。热加载、脚本特性和像素验收未验证；`render.massing` 及镜头 `corridor`、`frame_dressing` 的热加载分级风险仍由 ARCH-M1-C1 接手。

## 2026-11-26 · INTEG 0044e：A1 切镜重冻结裁定复验与默认像素基线迁至合并头

- **裁定来源**：重构线程 `TICKETS` 22:45Z 与协调者审图确认（`INTEG 0044e`）。
- **夹具修复**：`85ef30cd`（`crates/agf-core/src/play/sim.rs:261-265`）已获批准，无进一步修改。
- **A1 切镜基线重冻结独立提交与同提交复验**：独立提交 `2ac65891`（提交信息标明来源 `T2 Rapier landing height (pos.y≈6e-8 -> eye.y 1e-5)`，并同步更新 `docs/research/renders/arch-m3a/0001-a1-camera-baseline.md` 与 `a1-baseline/summary.json`；9 份冻结轨迹 JSON 保留自已推送提交 `85ef30cd`、未改写历史）。在该同一提交 `2ac65891` 上经 desk 请求 `012.json`（`leehowpc` 作业 `20261126-174637-97827-arch-m3t-t2-merge-7b758b`，`dirty=0`，`exit 0`）运行 `cargo test --offline --locked -p agf-client --features script --test play_camera_baseline --test play_script_bridge -- --nocapture`：
  - `play_camera_baseline` **7/7 PASS**，含 `scripted::camera_director_matches_frozen_a1_for_replay_live_and_missing_choices`（9 份冻结轨迹全部通过 `PoseTolerance::DEFAULT`，且 Luau 导演与 Rust 原生路径在 `PoseTolerance::EXACT` 及 `digest_sha256` 下逐字节一致）；
  - `play_script_bridge` **4/4 PASS**，含 `script_bridge_replay_is_deterministic` 与 2820 帧 `castle_dragon_script_aligns_with_json_routine_in_play_session`（`max_pos_err=0.000000m`、`max_orbit_eye_err=0.000000m`、`max_chase_eye_err=0.000000m`）。
- **默认像素基线迁移（`15486f47` → `claude/arch-m3t-t2-merge` 合并头）**：协调者审阅 `docs/research/renders/arch-m3t-merge/t2-diff-*.jpg` 后确认并接受 `castle-dragon` 四机位差异（100% 来自 T2 `f6cfd6b4`：栖停飞龙翼位略压低/更贴近地面 `flight.rs:846,856,723-726`，以及散播树干遮挡淡出屏门抖动 `model.wgsl:91,157`；Rivervale 4/4 与 `15486f47` 逐像素零差）。默认像素基线由 `15486f47` 迁至本分支最终合并头，已同步记入 [像素基线迁移说明](research/renders/arch-m3t-merge/README.md) 与 [pixel-summary.json](research/renders/arch-m3t-merge/pixel-summary.json)；本提交推送后即在其上提交一次 desk `pixel-baseline` 请求，由 desk 将产出的 8 张 PNG 安装至 `logs/desk/pixel-baseline/<head8>/` 并切换 wrapper（保留旧基线 `15486f47`）。
- **`ui_perf` 与快进边界**：未修改 `crates/agf-render/tests/ui_perf.rs`（由 desk 在 `leehowpc` 空闲时单独执行一次，后续由独立 Hydrogen 工单限制为独占槽位）；未自行快进 `claude/realism-2`，等待 desk 完成 `ui_perf` 与新基线安装后执行快进。

## 2026-11-26 · INTEG 0044d：定位并修复三项合并门禁阻断

- **A1 仿真夹具编译修复（`crates/agf-core/src/play/sim.rs:264`）**：将 `pressed_edges_record_tick_order_zero_tick_frames_and_camera_input_gate` 从旧 `World { grid: None, ... }` 改为 T2 的 `CollisionWorld::from_ground` + `World { collision: &cw, ... }`（纯测试夹具改动）。
- **冻结切镜 1e-5 m 差异定位与重冻结**：在 `leehowpc` 上用同一输入批次分别于 `f6cfd6b4`（T2 独立，作业 `20261126-154742-55253-arch-m3t-t2-merge-7b758b`）与 `4f71c728`（A2 独立，作业 `20261126-160510-73092-arch-m3t-t2-merge-7b758b`）逐 tick 打印 `player_orbit.eye`：T2 独立已复现 batch 1 `eye.y = 2.3700697`（`0x4017af39`），A2 独立保持 `2.3700597`（`0x4017af0f`）。根因为 T2 引入 Rapier3D `KinematicCharacterController` 与 `SKIN_M = 0.02`（`crates/agf-core/src/play/controller.rs:20,171-198,290-296,371-379`）在平地高度场接触收敛时产生约 `0.1 mm` 垂直微移，经 `OrbitCamera::update`（`orbit.rs:102-104`）平滑传递至 `eye.y`。按 20:45Z 裁定重冻结 `docs/research/renders/arch-m3a/a1-baseline/*.json`（9 份轨迹仅 `eye.y` 最大差 `8.3e-5 m`，`eye.x/z` 零差，全部模式切换/边沿/输入门控完全不变，容差未放宽），并实证启用 `script` 时 Rust 与 Luau 导演在 `PoseTolerance::EXACT` 与 `digest_sha256` 下仍逐字节一致。
- **Castle Dragon 四机位像素差二分**：在 `f6cfd6b4`（T2 独立，作业 `20261126-155845-29123-arch-m3t-t2-merge-7b758b`）实测 DX12 默认渲染，四机位 PNG 与合并候选 `85ef30cd` **SHA-256 逐字节一致（0 像素差）**，对 `15486f47` 的差异数完全一致（1,130 / 373 / 11,531 / 1,770 px）。根因归属 T2 两处预期改动：`crates/agf-core/src/flight.rs:846,856,723-726`（修复栖停无地面时不再下拉至 `0.0` 并更新默认翼姿参数）与 `crates/agf-render/src/model.wgsl:91,157`（ADR-035 非叶片不透明物体 `tint.a < 0.999` 屏门抖动，同步平滑化处于 LOD 渐隐带的树干）。已将四机位前/后/差异对照页与摘要入库 [arch-m3t-merge 证据目录](research/renders/arch-m3t-merge/README.md)，待协调者裁定是否迁移像素基线。
- **修复提交 `85ef30cd` 全门禁复验（leehowpc，干净工作树 `dirty=0`）**：
  - 作业 `20261126-162619-13737-arch-m3t-t2-merge-7b758b`：`tactical` **29/29**、`render_t` **2/2**、`--features script` 下 `play_camera_baseline` **7/7** + `play_script_bridge` **4/4**；全工作区 `--workspace --no-fail-fast` **0 编译错误**，466 passed / 20 failed / 10 ignored，基线 19 项完全命中（`removed=0`），另有 1 项新增失败 `ui-perf-test:ui_perf benchmark_showcase_frame_latency`（并发 5 构建争抢下 debug 墙钟 `steady_ui_avg=11.35ms` vs `<10ms`，本分支未改 `rge-ui`/`ui.rs`/`ui_perf.rs`）。
  - DX12 八机位 PNG（作业 `20261126-171748-60751-arch-m3t-t2-merge-7b758b` + `20261126-173045-21785-arch-m3t-t2-merge-7b758b`）：Rivervale **4/4 零差（SHA-256 同基线）**，Castle Dragon **4/4 与 T2 `f6cfd6b4` SHA-256 逐字节一致**。
- **剩余阻断与下一步**：未快进合并；等待重构线程与协调者审阅四机位 T2 差异图及全工作区 `ui_perf` 并发抖动说明，批准后再推进基线迁移或快进。

## 2026-11-26 · INTEG 0044b：恢复 Play 窗口表现插值

- 实时窗口在上一 tick 与当前 tick 之间摆放英雄，并以同一插值时间驱动世界动画、内置跟随／电影镜头、渲染时间和景深。固定步进（含无窗口捕获与窗口回放）以 alpha=1 取当前 tick，即使累加器中仍有实时窗口的余量。
- 切镜回归记录仍采样整 tick；未变更冻结 trace、脚本步进、会话记录、音频事件的整 tick 时钟或默认场景数据。新增两个时钟单测及一个真实 Session 的实时／固定步进相机回归。
- 本地协议/内容校验通过（23 正例、10 反例），测试规格校验通过（23 正文档、11 反例）；这两项不执行 Rust 或 GPU。
- leehowpc 实测干净的 `bde6ddf0`：战术 29/29（006）、插值时钟 2/2（010）、脚本桥接 4/4（011）。启用 `script` 的切镜测试 6/7（007）：冻结轨迹在 batch 1（tick 1→2）的 `player_orbit.eye.y` 首次偏离，预期 2.3700597，实测 2.3700697；实时／固定步进相机回归通过。
- 全工作区（008）在测试编译阶段因 `crates/agf-core/src/play/sim.rs:264` 的旧 `World.grid` 初始化失败（E0560），没有测试执行；不能将 19 项历史失败判为消失。DX12 默认 PNG（009）实际完成八机位比较，但只有 Rivervale 四机位零差，Castle Dragon 四机位均非零，最大 11,531 像素（`dragon_chase`）。[审查图、逐机位数值及哈希](research/renders/arch-m3t-merge/README.md)。
- 本轮只收集证据，未改引擎或冻结基线。暂不快进：由集成与重构负责人处理夹具编译、切镜和像素回归，再对修复提交复验。未验收原生窗口手感。

## 2026-11-26 · INTEG 0044 ARCH-M3T T2 合并候选

- 合并父提交为 T2 `f6cfd6b4` 与集成基准 `4f71c728`。Play 的脚本帧更新、切镜导演、镜头和角色表现沿用仿真 tick，战术 HUD 输入分发沿用 T2。渲染器同时保留战术 overlay 和 shader-hot 状态。
- 默认城堡场景及回放沿用 94 秒例程。战术场景引用独立的 flightplan 世界、例程与 Play 配置，保留 NAV 的 12 秒栖停、飞行包线、云层、角色出生点和画质配置。
- 本地协议/内容校验与测试规格校验通过。leehowpc 默认构建、战术单测、启用 `script` 的切镜与桥接测试、全工作区测试及 8 机位 PNG 对照由 desk 在合并提交推送后运行。当前状态为 `not_run`。

## 2026-11-26 · ARCH-M3T T2：修复 CPU HUD 夹具纹理生命周期（003b）

- leehowpc 逐个隔离 `7c5d8be4` 的 29 项：16 通过、8 项常规失败、5 项二次 panic 后异常退出。保留全部断言，修正无绘制器夹具的纹理清理及三个测试前置条件；产品绘制路径未改。[单例、作业 ID 与结果](research/renders/arch-m3t/t2-003b-cpu.md)。
- runner 推送本变更后，desk 请求 `033` 执行 `--lib tactical -- --nocapture`。修复提交尚无 29/29 实测汇总，DX12 离屏和原生窗口均为 `not_run`。

## 2026-11-26 · ARCH-M3T T2：GateCamera 修复后实机复验（003a）

- 干净提交 `1ce7c360` 在 leehowpc 成功编译 `agf-client` 测试目标，旧 E0063 未再出现。战术套件启动 29 项，日志可见 5 项通过、8 项失败，随后异常退出，无最终汇总（作业 `20261126-115112-958-arch-m3t-8f4dfb`）。
- 单独复现首个失败用例：`epaint` 检测到丢弃了仍有 1 项未应用更新的 `TexturesDelta`（作业 `20261126-115252-5579-arch-m3t-8f4dfb`，退出 101）。这是 CPU 门禁失败，不是 GPU/DPI 结果。DX12 离屏未提交；HUD tick、1440p/DPI、可见锚点、审查图和原生窗口均未验收。[执行交接](handoff/arch-m3t.report.md#t2-gatecamera-修复后实机复验003a)。

## 2026-11-26 · ARCH-M3T T2：修复截图相机编译（003-fix-gatecamera）

- leehowpc 作业 `20261126-114732-84118`（`0e902c3d`，退出码 101）确认旧的战术截图相机初始化缺少 `composition` 与 `light_rig`。两项显式设为 `None`，沿用普通相机默认值；不改相机位姿和 `scene_gate` 合同。
- 同次桌面验证的 `agf-core` 输入和战术测试分别为 4/4 与 26/26（`0e902c3d`）。修复提交的 `agf-client` 战术测试和 DX12 `tactical hud-demo` 仍为 `not_run`，待 runner 推送后依次通过 desk 白名单执行；原生窗口未验证。

## 2026-11-26 · ARCH-M3T T2：验收准备（002-verify）

- 头像点选现在检查按下、抬起两帧合计只产生一个与抬起同 tick 的 `SelectionChanged`；1440p 演示检查 egui 实际输出比例和非空标签锚点。HUD 快照过滤屏外锚点，与原有绘制裁剪一致；CPU 测例同时检查投影位置与屏外负例。
- 对照摘要记录两张图共用的 tick、物理视口和渲染矩阵。Python 协议与测试规格校验通过；Rust 只做语法解析，构建、CPU 测试、DX12 离屏和原生窗口仍为 `not_run`。命令和证据门禁见 [T2 验收交接](handoff/arch-m3t.report.md#t2-验收交接002-verify)。

## 2026-11-26 · ARCH-M3T T2：本地战术 HUD 输入接线（代码交接）

- 延续 `49d5164c` 的 `TacticalSession` + `TacticalHudHost` 接线：原生窗口和离屏都使用 egui 布局与同一个输入分发入口。此工单补齐批量鼠标边沿、HUD 实际按钮坐标、1440p DPI 首帧和原生跳帧时的纹理上传保留；旧 `tactical replay` / `lint` 入口保留。
- 两项 Python 合同检查通过；Rust 单测、真实离屏 GPU 与原生窗口验收均为 `not_run`。待下一工单构建后验证；正式后端与原生中文 IME 不在 T2。基线、验证命令与细节见 [ARCH-M3T 交接](handoff/arch-m3t.report.md#t2-代码交接)。

## 2026-11-26 · ARCH-M3T T1：冻结 NAV 基线与依赖差异（零合并）

- **任务**：按 `docs/handoff/SCRIPT_LAYER_TICKETS.md`（15:10Z M3 T 线）与 `arch-m3-map.md` §5 T1，冻结 `claude/tactical-nav` tip 基线（回放/配置/Schema/契约 SHA-256），在独立 target 复核锁定 CPU 测试与 `agf tactical lint`，盘点 Cargo/Renderer/Schema 差异、HUD 相对 `a3e59d4c` 的专属提交与 P-13 排除边界；本票**零合并**。
- **实现状态**（分支 `claude/arch-m3t-nav`，基于 `15486f47`，无代码或依赖修改）：
  - 冻结基线清单：`docs/research/renders/arch-m3t/nav-baseline-freeze.json`（固定 NAV tip `bab81067` / 代码 `84fe7e92`，HUD `b70bc8ce` 的 8 个专属提交与 `ccf4c905` 跳过结论，49 个新增 Cargo 包与 5 版本 `glam` 溯源，三方合并冲突矩阵与 P-13/Rapier/Humanoid 排除边界）。
  - 实测证据：`docs/research/renders/arch-m3t/t1-nav-lint.json`、`docs/research/renders/arch-m3t/t1-lpc-run.json`。
  - 交接报告：`docs/handoff/arch-m3t.report.md`。
- **执行记录**：
  - Python 合同/测试规格校验（`bab81067`）：`tools/validate_contract.py` PASS（23 正例 / 10 反例）、`tools/validate_test_specs.py` passed（23 正文档 / 11 反例拒绝）。
  - 独立 target 锁定 CPU 测试与 lint（`host=leehowpc`，`--no-gpu --prio 0`，job `20261126-101510-20712-arch-m3t-8f4dfb`，`target=E:\rge\targets\arch-m3t-8f4dfb`，`commit=bab81067`，`dirty=false`，`evidence=true`，**exit 0**，`run_seconds=956 s`）：`agf-protocol` 4/4、`agf-core --lib tactical` 26/26、`agf-assets --lib castle_dragon` 1/1、`agf-client --lib tactical` 2/2、`agf-render --lib` 55/55 全过；`agf tactical lint` **PASS**（64 tiles / 3,351 polys，path_lint 83/83，pick_accuracy 1011/1011，camera_lint 264/264 `min_subject_visible=1.0` / `below_0_6=0` 保留原 0.6 阈值，input_latency 4/4 0 ticks）。
- **剩余阻断与下一步**：`agf tactical replay`（GPU）、`navmesh_reachable_from_road`（缺 `rge-arch-nav/0.1`）、`tactical_ui_sheet`、窗口版 `agf play` 与原生 IME 均明确 `not_run`；11 项程序化回退角色、6 项未安装锁定资产与 30 处接地诊断已逐项记档。等待 desk/INTEG 协调 Cargo（49 包 + M2 `Cargo.lock`）与 Renderer（M1 `agf-render/src/lib.rs`）集成窗口后进入 T2。

## 2026-11-26 · ARCH-M1 0022 全量跨帧状态重置、防遗漏结构与 A→B→A / auto_exposure 实测（分支 `claude/arch-m1-hot`）

- **任务**：落实重构线程对 `34807078` 的有条件通过三项补充：(1) 逐一审计 `Renderer` 全部跨帧状态（含 auto-exposure GPU 缓冲、GI 累积/探针历史、realism/GTAO、VFX、residency 流式状态等）并给出重置/独立证明表；(2) 新增 A→B→A 交替双世界与 `render.auto_exposure` 开启世界的常驻 vs 冷启 0 px GPU 测试；(3) 每个有跨帧状态的 Pass 实现 `reset_for_new_request()` 并由 `Renderer::reset_resident_request_state()` 通过无 `..` 穷尽解构集中调用，防未来遗漏；在 leehowpc 完成 GPU 测试、全工作区测试基线对比及 0021 E2E 复跑。
- **实现状态**（提交 `eee3e80d` + `9948422e`，未改 `Cargo.toml`/`Cargo.lock` 与 `logs/lpc-*`）：
  - `crates/agf-render/src/{grade,post,gi,realism,atmosphere,surface,vfx,models,outdoor,terrain_chunks,forest,lighting,clouds,temporal}.rs` 全部实现 `reset_for_new_request(...)`；`PostProcessor::lut_key` 与 `SurfacePass::{uploaded_set,uploaded_atlas}` 升级为 `Weak` 防 ABA 指针复用；`crates/agf-render/src/lib.rs` 的 `Renderer::reset_resident_request_state()` 改为无 `..` 穷尽解构集中调度；`crates/agf-client/src/resident_session.rs` 将 `capture()` 的重置前移至 `gi_converge()` 之前。
  - `crates/agf-client/tests/resident_m1b_gpu.rs` 新增 `resident_alternating_worlds_aba_zero_px_parity`（`snow-monastery → skyreach → snow-monastery` 同 `Renderer`）与 `resident_auto_exposure_world_zero_px_parity`（`skyreach` `render.auto_exposure` + `instant=false` 平滑适应 GPU 状态重置直测），并支持 `AGF_HOT_RELOAD_EVIDENCE_DIR`。
- **执行记录**（`host=leehowpc`，DX12，RTX 5080，提交 `9948422e`）：
  - `008.json`（`prebuilt`，`20261126-180543-20164-arch-m1-fb483d`）：`exit 0`（`139.606 s`）。
  - `009.json`（`test-filter` + `evidence_dir`，`20261126-180839-50345` / `20261126-181148-83109`）：两项新 GPU 测试全部 PASS——A→B→A 6/6 组（含第二次 A 两机位，`2.425 s` vs 冷启 `17.065 s`）**0 px 差异**；`skyreach` `render.auto_exposure` 4/4 组（先以 `snow-monastery` `factor=3.7445` 污染缓冲）**0 px 差异**且 `factor`/`average_luminance` 逐位一致；`instant=false` 平滑适应直测重置归位 `[1.0, 0.18]` 且 **0 px 差异**；全部 0 资产回退。
  - `010.json`（`agf-render --features shader-hot shader_hot`，`20261126-181425-11796-arch-m1-fb483d`）：`exit 0`（`65.040 s`）。
  - `011.json`（`workspace-test`，`20261126-181608-31199-arch-m1-fb483d`）：`passed=396, failed=19, ignored=11`，对照 `pc-failures-baseline.txt` **`added=[]`、`removed=[]`**。
  - 0021 E2E 复跑（`snow-monastery`/`monastery-close`/`1280x720`/`samples=4`）：`012.json` 普通 `render` **`223.341 s`**（`20261126-190943-43505`），`013.json` `resident: true` 冷启 **`287.561 s`**（`warm=false`, `remote_ms=61447`, `20261126-191331-90056`），`014.json` `resident: true` 暖态 **`43.423 s`**（`warm=true`, `remote_ms=4246`, `total_ms=3870.3`, `worker_pid=13924`, 提速 **5.14×**，`20261126-191826-47505`）；三张 JPEG 逐字节相同（`309,235 B`，`4833b332...`，`0 px` 差异），resident RGBA `pixel_sha256` 均为 `cd281541...`。证据落入 `docs/research/renders/arch-m1/comparison-arch-m1-0022-reset-state.jpg` 与 `m1-0022-reset-state.json`。
- **剩余阻断与下一步**：无阻断；已满足 ARCH-M1b 合入前全部条件，交由集成车道合入 `claude/realism-2`。

## 2026-11-26 · ARCH-M1 0021 live LPC 常驻路径端到端实测（分支 `claude/arch-m1-hot`）

- **任务**：核对 `0020` 引擎侧与 `AMAX-LANE 0013` `CONTRACT.md` 逐字段一致，并在 `leehowpc` live desk `render` 路径上以同一世界/机位/尺寸/采样数对照非 `resident` 与 `resident: true`（冷启 + 暖态复用）。
- **实现与修复**：`crates/agf-client/src/scene_gate.rs` 修复 `check_args` 在 `--profile-frames 0` 且未显式传 `--profile-cams` 时误校验硬编码 rivervale 默认 `profile_cams` 导致非 resident 路径在非 rivervale 世界报 `exit 26` 的问题（保留显式 `--profile-cams` 校验以严格遵守 `0013` 契约，补单测于提交 `45000276`）。引擎侧与 `CONTRACT.md` 逐字段零不匹配。
- **执行记录**（`host=leehowpc`，DX12，RTX 5080，`snow-monastery`/`monastery-close`/`1280x720`/`samples=4`，提交 `45000276`）：
  - `002.json`（`prebuilt`，`20261126-173935-63260-arch-m1-fb483d`）：`exit 0`（`160.119 s`）；`006.json`（`test`，`20261126-174806-6019-arch-m1-fb483d`）：新增 `check_args` 单测 1/1 PASS。
  - `003.json`（非 `resident`，`20261126-174231-77157-arch-m1-fb483d`）：desk 端到端 **`133.435 s`**，0 资产回退，JPEG SHA-256 `4833b332...`。
  - `004.json` / `005.json`（`resident: true` 冷启与他车道入队让票后自动重建，`20261126-174508-89201` / `20261126-174637-97762`）：desk 端到端 **`69.256 s`** / **`66.827 s`**，`warm=false`，`remote_ms=44530` / `36478`，`gpu_ticket_held=false`，0 资产回退。
  - `007.json`（`resident: true` 暖态复用 `worker_pid=64712`，`20261126-175041-17898-arch-m1-fb483d`）：desk 端到端 **`36.441 s`**（提速 3.66×），`warm=true`，`remote_ms=5027`，`captures_done=2`，`gpu_ticket_held=false`，GPU 票据持用 `0 s`，0 资产回退。
  - 全部 4 组输出 JPEG 逐字节一致（`0` 差异像素），全部 3 组 resident 原始 RGBA `pixel_sha256` 均为 `cd281541d3b5d0a73ee35b38881f26368c10e0bae6d812c4bc7311c9aca2e47b`。证据落入 `docs/research/renders/arch-m1/comparison-arch-m1-0021-lpc-resident.jpg` 与 `m1-0021-resident-e2e.json`。
- **剩余阻断与下一步**：无阻断；交由集成车道审查后合入 `claude/realism-2`。

## 2026-11-26 · ARCH-M1b 常驻会话数据车道复用、GPU 排队立即让票与 PipelineCache 结论（分支 `claude/arch-m1-hot`）

- **任务**：合入最新 `claude/realism-2`（`4f71c728`）并完成 ARCH-M1b 引擎侧改造：支持数据车道按 `(prebuilt_id, world_path)` 复用常驻会话、空闲 10 分钟释放 GPU 票据、GPU 队列有其他等待作业时立即让票且回收后下次请求自动重建、常驻 vs 冷启 0 像素差异、二请求 `< 30 s`、零资产回退，并核查 `wgpu 30 PipelineCache` 在 DX12 上是否可用（不切换后端）。
- **实现状态**（详单见 `docs/handoff/arch-m1.report.md` §5）：
  - `crates/agf-render/src/gpu_ticket.rs`：`held()` / `acquire_with()` 检测票据助手子进程存活状态，外部 watchdog 回收后自动清理并允许无感重取。
  - `crates/agf-render/src/{clouds.rs,temporal.rs,lib.rs}`：新增 `Renderer::reset_resident_request_state()`（归零常驻复用时的云/TAA 帧抖动计数，不影响冷启路径）及无后端切换的 `probe_default_pipeline_cache()`。
  - `crates/agf-client/src/{scene_gate.rs,resident_session.rs}` 与 `crates/agf-cli/src/main.rs`：抽取 `render_loaded_world` 共享核心；新增 `scene_gate` / `poll_idle` / `pipeline_cache_probe` 命令、`ResidentConfig`（600 s 空闲放票 + `gpu_queue_dir`/`yield_signal_file`/`gpu_token_file` 立即让票并丢弃 `Renderer` VRAM）、TCP 长连接读超时防阻塞、`--session-protocol-version`（`2`）与 `agf scene-gate --session <ADDR>`，同时保持 `AMAX-LANE 0013` stdio 协议完全兼容。
- **执行记录**（`host=leehowpc`，Windows 11，DX12，RTX 5080，未改 `Cargo.lock`）：
  - CPU 单测与 release 构建（`20261126-162515-3720-arch-m1-fb483d`、`20261126-171736-60428-arch-m1-fb483d`）：`gpu_ticket` 1/1、`resident_session` 3/3、`world_hot` 2/2、`shader_hot` 3/3 全过，`agf-client`/`agf-cli` release 编译通过。
  - GPU 验收（`20261126-171003-9191-arch-m1-fb483d`，commit `310a4cc6`，`resident_m1b_gpu` 1/1 PASS）：`snow-monastery`（`monastery-close`、`monastery-kit`）与 `skyreach`（`deck_wide`、`hero_dragon`，含体积云+48帧TAA+飞龙）共 **10/10 组 / 9,216,000 像素全为 0 差异**、**0 条资产回退命中**；二请求端到端耗时 **`0.814 s`** / **`0.431 s`**（`< 30 s`）；GPU 队列等待触发让票耗时 **`0.370 s`**（`< 30 s`），让票后自动重建并保持 0 像素差异。
  - `wgpu 30 PipelineCache` 核查（实测作业 `20261126-171003-9191-arch-m1-fb483d` + 源码审计 `20261126-172317-88244-arch-m1-fb483d`）：`wgpu-hal 30.0.2` 仅在 `src/vulkan/adapter.rs:677` 声明 `F::PIPELINE_CACHE`，RTX 5080 DX12 实测 `feature_supported=false`；结论为 **仅 Vulkan 可用，DX12 不支持，不切换后端**。
  - 证据已落入 `docs/research/renders/arch-m1/`（`comparison-arch-m1b-resident-vs-fresh.jpg`、4 张审阅 JPEG 与 `m1b-acceptance.json`）。
- **剩余阻断与下一步**：无阻断；已具备交由集成车道审查并与 `AMAX-LANE 0013` 联调/合入 `claude/realism-2` 的条件。

## 2026-11-26 · ARCH-M3A A3 切镜选择类型约定（004b）

- 合并基线 `ab55c20d` 已包含 INTEG 0043 的 `4f71c728`。leehowpc 默认构建通过（作业 `20261126-133659-67537-arch-m3a-0947bc`）；同一提交启用 `script` 的切镜基线 6 项、脚本桥接 4 项通过，均无失败或忽略（作业 `20261126-133659-67392-arch-m3a-0947bc`）。
- 切镜导演的 `Choice` 改用 `mode` 标签联合，跟随／演出分支必须带 `slot` 和 `id`；脚本可执行部分不变。约定见 [脚本文档 §5.3](13-scripting.md#53-多形态返回值使用带标签的联合类型)。新增库测试检查三种返回表的完整 JSON 结构以及两个切镜分支回绕到玩家机位。
- 提交 `1efb5cb4` 在 leehowpc 通过 desk 请求 `011`–`014`：Luau 严格分析 0 条诊断，生成定义同步；切镜基线 6 项、脚本桥接 4 项、切镜导演库测试 1 项通过，0 失败、0 忽略（库测试另有 67 项被过滤）。9 组切镜轨迹和 SHA-256 均与原生路径完全一致。作业 ID、逐组摘要与原始记录 SHA-256 见 [004b 实测摘要](research/renders/arch-m3a/004b-verification-summary.json)。本轮未运行 A3 逐 tick 真实龙全圈门禁或 GPU 回放，无新图证。

## 2026-11-26 · ARCH-M3A A3 真实龙例程回放门禁

- 复用 Castle Play 世界、龙的 JSON 例程、真实 rig 和已接线的 Luau 脚本。在两套实际 `Session` 上按 120 Hz 对照完整 94 s 和回绕后一 tick；对比根变换、已发布模型矩阵、CPU 骨骼姿势、例程状态与事件。保留两路 JSON routine，用末尾相位偏移负对照确认脚本路径的已发布根变换不被 JSON 覆盖。
- 验收覆盖飞行中磁盘热重载、坏脚本回滚、显式 `glide` 动画状态优先级、原生事件未重复、脚本转场与音频命令只发一次。音频命令不等于音频播放。未修改运行时、资产或飞行内核。
- CPU 门禁：`cargo test --offline --locked --release -p agf-client --features script --test play_dragon_replay castle_dragon_real_play_full_loop -- --ignored --nocapture`，需真实资产主机。图证用 `tools/verify_play_chase.py --a3-wrap --images` 对照同一主机的 tick 11280 末帧，不含重载过程。
- A3 已通过 `813c808f` 合入包含 `c2d10da6` 的 A2 候选 `21ca287a`；004a 再合入 `claude/realism-2` 的 `4f71c728`，带入下述严格类型修复。新合并提交的 leehowpc 默认构建和启用 `script` 的切镜／桥接回归均为 `not_run`，交由 desk 在推送后执行；A3 全圈 CPU 与 GPU 回放不在 004a 范围，仍为 `not_run`。

## 2026-11-26 · ARCH-M3A A2 切镜导演严格类型修复（INTEG 0043）

- 合并提交 `21ca287a` 的严格分析作业 `20261126-124612-77400` 在切镜导演的 `return active` 报告一处 `Choice` 类型错误。将局部 `Choice` 的三个字段声明为只读：导演替换整张选择表，不写表字段，带具体 `slot`、`id` 的表可按其可选字段类型读取。未改运行逻辑、Rust 接口、生成定义或分析器设置。
- 修复收录于 `4f71c728`。INTEG 0043 的 leehowpc 严格分析、定义同步、启用 `script` 的切镜／桥接测试和 `rge-script` 全套测试见该集成工单的请求 `006`–`009`；不以合并前的 DX12 截图替代回归结果，本工单不新增 GPU 作业。

## 2026-11-26 · ARCH-M3A A2 合并候选（INTEG 0043）

- 将 ARCH-M3A A2 `c152204d` 与 `claude/realism-2` `c2d10da6` 合并。保留 M2 的回调归属、事务式重载与 RNG 计数，保留 A2 的 `set_routine_pose`、切镜导演及随轨迹采样的追逐前瞻；不含 A3。
- 已交接合并提交后的五项 leehowpc CPU 门禁：默认构建、`rge-script` 测试、Luau 定义同步、Luau 严格分析、启用 `script` 的切镜与桥接测试。以下 A2 实测属于合并前提交，不作为本候选的通过证据；本次未要求重跑 GPU 回放。

## 2026-11-26 · ARCH-M3A A2 实测

- 在 leehowpc 上验证干净提交 `265c7fee`：`rge-script` 12 项通过；`agf-client` 默认切镜基线 4 项通过，启用 `script` 后切镜与桥接共 10 项通过。无失败或忽略。
- 同一 release 构建在真实 `castle-demo` 回放到 tick 3600，两路均由输入切到 `follow:dragon_chase`。Rust 例程与 Luau 脚本的活动机位眼位差 **0 m**、目标点差 **0 m**，FOV 均为 **40°**。作业、姿态和输入报告哈希见 [A2 摘要](research/renders/arch-m3a/a2-summary.json)。
- leehowpc / DX12 / RTX 5080 的两张 1280×720 `high` 离屏 JPEG 逐字节相同，目检 [盖章对照图](research/renders/arch-m3a/a2-comparison.jpg) 可见两边相同的龙和地景。证据只覆盖这对回放末帧，不含原生窗口、帧历史或其他 GPU。

## 2026-11-26 · ARCH-M3A A2 验收工具

- `agf play --inspect --capture-dir DIR` 可从真实 Play 回放的末帧走现有绘制与 JPEG 读回路径，不开窗口；不带 `--capture-dir` 仍是纯 CPU。
- `tools/verify_play_chase.py` 核对真实世界、切镜、时间、角色来源和眼位/目标/FOV，生成摘要、哈希与可选的盖章对照图。Python 校验工具测试已执行；Rust 编译/测试、真实资产对照及 GPU 图均 `not_run`，见 [执行交接](research/renders/arch-m3a/0003-a2-verification.md)。

## 2026-11-26 · ARCH-M3A A2 切镜导演与追逐前瞻

- 代码交接：脚本只接手 Play 批末 C/V 决策；Rust 旧路线、机位算法和系统热键保留。追逐镜头改为从脚本当前姿态使用的同一编译例程做前瞻采样，不再针对该例程用线性外推。
- 复用 9 份 A1 冻结轨迹；新增重载失败/无效选择、真实输入选择追逐机位、例程过渡及循环对照断言。
- Rust 构建、CPU 测试、真实资产差分和渲染均为 `not_run`（代码工单无远程作业）。执行及判据见 [A2 交接](research/renders/arch-m3a/0002-a2-code.md)。

## 2026-11-26 · ARCH-M3A A1 Play 切镜差分基线

- **任务**：按 `docs/handoff/arch-m3-map.md` §5 实施 M3 A 线首票 A1（切镜差分基线）：合入 `claude/arch-m2b-bridge`（`c71e07bd`），沿真实 Play 输入路径冻结 C/V/缺机位/双键/零 tick/多 tick/变分组回放，输出边沿 tick、批生效点、机位 ID 与 pose，不调用渲染并保留既有 Rust 路径。
- **实现状态**：
  - 核心边沿观测与只读访问器：`agf-core/src/play/sim.rs` 新增 `PlayerSim::pressed_edges`（记录精确 `(tick, action)` 上升沿与 `BTreeSet` 顺序）及单测；`agf-client/src/play/session.rs` 同步清理并在 `Session` 上提供 `active_camera_id`、`follow_camera_names`、`cinematic_camera_names`、`camera_input_enabled`。
  - 基线录制与首分歧比较器：`agf-client/src/play/camera_baseline.rs`（`agf-play-camera-baseline/0.1`）实现 `record_replay_fixed_step`、`record_replay_schedule`、`record_live_dt_schedule` 与 `diff_camera_baselines`。
  - 冻结输入与 CPU 集成测试：`examples/play/camera-switch-baseline.input.json`（120 Hz，64 ticks）与 `crates/agf-client/tests/play_camera_baseline.rs`（4 项测试，默认与 `--features script` 均适用），覆盖重复一致性、同 tick `C+V`、批生效与下一 tick 相机控制、零 tick/多 tick/变分组与 4 类缺机位/无机位负控制。
- **执行记录**（`host=leehowpc`，`prio=0`，纯 CPU；证据 `docs/research/renders/arch-m3a/`）：
  - `20261126-104346-70446-arch-m3a-0947bc`（0 warnings，`exit 0`）：`agf-core play::` 32/32、`agf-client --lib play::`（默认关）3/3、`play_camera_baseline`（默认关）4/4、`--features script --lib play::` 3/3、`--features script --test play_camera_baseline` 4/4 全过；冻结 9 份基线轨迹 JSON（`fixed:1=db0bc0f146f4e3fd`、`fixed:2=7d15f3dacf68280e`、`fixed:4=13aa5c80ddd444fd` 等）且两套特性摘要逐字节一致。
  - `validate_contract.py` 与 `validate_test_specs.py` 均 PASS；GPU 渲染与交互窗口按 A1 范围记为 `not_run`。
- **剩余阻断与下一步**：无阻断；下一步按 `arch-m3-map.md` §5 进入 A2（切镜导演 adapter），直接以 `camera_baseline` 对比默认 Rust 路径与 Luau 切镜导演路径。详见 `docs/handoff/arch-m3a-a1.report.md`。

## 2026-11-26 · INTEG 0042 ARCH-M2 并入候选准备

- 以 `92a42b0a` 为第一父提交、`f653877c` 为合入来源；同时保留精确世界时钟 `tick_at` 与 M2 每 tick 的脚本步数/事件预算。
- 既有脚本测试补充精确时戳、后续钟表连续性、无效时戳不推进以及 pinned tick 的累计步数覆盖；未改玩法桥接或锁文件。
- 本条是纯代码准备，集成后的桥接、全工作区、脚本/类型与 8 机位 PNG 门禁需在 leehowpc 执行，当前为 `not_run`。

## 2026-11-26 · ARCH-M2 0014 PC 验证交接

- **范围**：静态核对 `ccea0a80` 的回归测试与历史源码快照，无源码或依赖变更。
- **证据**：历史 leehowpc 作业 `20261126-105120-97492-arch-m2-ba4486` 的 27 项通过只覆盖 `ea3af6e3`，不覆盖后续三项热重载回归。
- **状态**：本轮未提交 PC 作业；Rust 测试、定义生成校验和 Luau 严格检查均 `not_run`。下一条 agy 工单运行完整 CPU 批次，见 [ARCH-M2 交接](handoff/arch-m2.report.md)。

## 2026-11-26 · ARCH-M2 0013a 脚本宿主补充加固

- **任务与实现**：在已落地的 CX1 加固上，补齐模块字段元方法的回调归属、失败事务的回调 ID 回滚、闭包状态隔离与交错回调保序。新增 3 项 CPU 回归；不改依赖、类型产物或渲染路径。
- **执行**：协议/内容与测试规格静态校验通过；前序 PC 作业 `20261126-105120-97492-arch-m2-ba4486` 的 27 项通过只覆盖旧补丁。本轮 Rust 构建/测试、Luau 类型门禁、渲染均 `not_run`。
- **下一步**：PC CPU 工单复跑 `rge-script` 全套与类型门禁，命令见 [ARCH-M2 交接](handoff/arch-m2.report.md)。

## 2026-11-26 · ARCH-M1 热加载 + 常驻引擎会话（分支 `claude/arch-m1-hot`）

- **任务**：实现 `shader-hot` 特性（默认关）、world / 材质 / 镜头分级热改与常驻引擎会话（按次取/放 GPU 票据，空闲不持票）；合并 `claude/realism-2` (`15486f47`) 并完成 GPU 验收与默认构建逐像素回归。
- **实现状态**（详单见 `docs/handoff/arch-m1.report.md`）：
  - **着色器热加载（`shader-hot`，默认关）**：`agf-render` / `agf-client` / `agf-cli` 增加默认关闭的 `shader-hot` 特性；零新增外部依赖（`Cargo.lock` 未变），复用 `wgpu::naga`（30.0.2）做 WGSL 校验与入口点检查，纯 std 轮询监控 WGSL 目录；`crates/agf-render/src/shader_hot.rs` 建立 16 个 `ShaderUnit` 与精确文件依赖图；全渲染 pass 增加 `#[cfg(feature = "shader-hot")] rebuild_pipelines`，失败保留旧管线并打印错误；默认/release 构建仍走 `include_str!`。
  - **分级热改**：`Models::update_material_uniform` / `Renderer::update_material_uniform` 经 `queue.write_buffer` 原地更新材质 uniform；`crates/agf-assets/src/terrain_gen.rs` 增加元数据校验内存缓存与 Windows 并发 persist 保护；`crates/agf-client/src/world_scatter.rs` 增加 `ScatterRuleCache` + `build_scatter_incremental`；`crates/agf-client/src/world_hot.rs` 实现 `RebuildTier`（CameraOnly / MaterialUniform / UniformOnly / ScatterLayer / TerrainCached，含 `sky.hdri` 对齐）与 `HotWorld`。
  - **常驻引擎会话**：`crates/agf-client/src/resident_session.rs` 实现 `ResidentSession`（`load_world` / `set` / `reload` / `capture` / `status` / `release_gpu` / `ping`）与 RAII `GpuTicketGuard`（抓图读回后立即放票，空闲绝不持票），接入 `agf session`（stdio/TCP）、`agf mcp`（`rge_world_*` 工具）与 `agf agent stdio`。
  - **GPU 验收测试与证据**：`crates/agf-client/tests/hot_reload_gpu.rs` 与默认构建回归均在 `leehowpc`（Windows 11，DX12，RTX 5080 driver `621.40`，`dxc 10.0.26100.0`）实测通过，审阅 JPEG、对比拼图与指标 JSON 已落入 `docs/research/renders/arch-m1/`。
- **执行记录**（`host=leehowpc`，Windows 11，DX12）：
  - CPU 单测与编译（合并 `15486f47` 后，`20261126-091106-76594-arch-m1-fb483d`，exit 0）：`terrain_gen` 9 passed（1 ignored）、`world_hot` 2 passed、`resident_session` 1 passed、`shader_hot`（`--features shader-hot`）3 passed、`hot_reload_gpu --release --features shader-hot --no-run` 编译通过、`agf-cli --release` 默认构建通过。
  - GPU 四项验收（`20261126-095429-64864-arch-m1-fb483d`，`aab769a5`，`--release --features shader-hot`，exit 0）：
    - WGSL 热重载到新画面 **`0.1102 s`**（< 5 s，`gen=3`），坏 WGSL 拒绝且保留旧管线逐像素一致；
    - 材质 uniform 热改（16 parts）**`0.0090 s`**（< 1 s），World Uniform 热改 **`0.2966 s`**（< 1 s）；
    - 不重启连续 10 连拍全部通过（首帧 27.89 s 含管线创建，后续 13.0–21.5 ms/帧），每次操作后 `gpu_ticket_held == false`；
    - 基线、World Uniform 热改、WGSL 热重载 3 组冷/热无损 PNG 对照全部 **`0/230400` 差异像素**（SHA-256 逐位一致）。
  - 特性关闭默认构建回归（`aab769a5` 作业 `20261126-095844-78585-arch-m1-fb483d` vs `15486f47` 作业 `20261126-101117-15312-arch-m1-base-15486f47`，同 DX12/`dxc 10.0.26100.0`，`1280×720` 无损 PNG）：`rivervale` 4 机位 + `castle-dragon` 4 机位共 **8/8 机位逐像素完全一致**（`0 / 7,372,800` 差异像素，`max_abs_diff=0`，`RMSE=0.0`，`gate.json` 场景计数与光照/构图指标完全一致）。
- **剩余阻断**：无（GPU 验收与默认构建回归均已闭环）。
- **下一步**：交由集成车道审查 `docs/handoff/arch-m1.report.md` 与 `docs/research/renders/arch-m1/` 后统一合入 `claude/realism-2`。

## 2026-11-26 · ARCH-M2b Luau 脚本宿主接入 `agf-client::play` 循环

- **任务**：在默认关闭的 Cargo 特性 `script` 下将 `rge-script::ScriptHost` 接入 `agf-client::play` 主循环，完成 `HostState` ↔ 真实场景/角色/程序化网格/镜头/输入/拾取/UI/音频/世界字段的双向桥接，支持 `agf play --script <file.luau>` 并使 `castle_dragon_routine.luau` 与 JSON routine 在 CPU 摘要上逐帧对齐。
- **实现状态**：
  - 特性开关与参数预检：`agf-client/Cargo.toml` 与 `agf-cli/Cargo.toml` 新增默认关闭的 `script` 特性（`Cargo.lock` 仅增加 1 行工作区内部依赖 `"rge-script"`）；`agf-cli/src/check_args.rs` 支持 `--script` / `.luau` 预检。
  - 精确时钟锁步与纯加法钩子：`rge-script` 新增 `ScriptHost::tick_at(time_s)` 对齐 `Session::world_t()`；`ActorInstance` 新增 `ScriptActorOverride` 与 `script_root_from_euler`；`Session` 保持 `Send` 并新增 `ScriptCameraOverride` / `ScriptUiState` / `ScriptAudioEvent` / `cpu_summary`。
  - 双向桥接与 CLI：`agf-client/src/play/script_bridge.rs` 实现完整双向同步与磁盘热重载；`play::Options` / `play::inspect` / `PlayApp` 接入 `--script` / `--script-seed` / `--ticks` 与 HUD/toast 展示。
- **0003 · M2 加固后的 RNG 摘要修复**：Play 摘要改用与脚本宿主回放一致的 `HostState::total_rng_draws()`，包含根流与模块流。现有确定性用例仍要求两次回放的 SHA-256、完整摘要一致，且每次回放抽取数等于 180 tick；没有修改断言。集成候选 `475908b1` 修复前 3 通过 / 1 失败（leehowpc 作业 `20261126-114908-95688-integ-desk-bridge`）。修复后运行结果为 `not_run`；待 desk 合入候选并交后续验证项运行桥接测试。候选没有独立的 `play_camera_baseline` 测试目标。详见 `docs/handoff/arch-m2b.report.md`。
- **执行记录**（`host=leehowpc`，`prio=0`，纯 CPU；证据 `docs/research/renders/arch-m2b/`）：
  - `20261126-095455-67447-arch-m2b-aaaca9`：`rge-script` 11/11、`agf-client --lib play::`（默认关）3/3、`--features script --lib play::` 3/3、`play_script_bridge` 4/4 全部 PASS（0 warnings）；2820 帧全循环（94 s，剥离 JSON routine）`max_pos_err=0.000000 m`、`max_centre_err=0.000004 m`、`max_matrix_err=0.000002`、`max_orbit_eye_err=0.000000 m`；热重载 `1.0 ms`、错误原子回滚 `0.2 ms`。
  - `20261126-100033-86994-arch-m2b-aaaca9`：`agf-cli --bin agf`（默认关）0 warnings 编译通过（3 passed，仅基线已知项 `prop:hay` 失败）。
  - `20261126-100259-95422-arch-m2b-aaaca9`：`agf-cli --release --features script` 在真实 `castle-demo.play.json`（含 `wyvern_rig_4k.glb`）上 `--check-args` 与 `--inspect --ticks 3600` JSON vs `--script` 对照 `exit 0`：`dragon` 位置/中心/4×4 矩阵误差均为 `0.000000`，`dragon_orbit`/`road_lookup` 及全部 12 个静态机位误差均为 `0.000000 m`。
  - 合同校验 `validate_contract.py` 与 `validate_test_specs.py` 均 PASS；GPU 渲染截图与桌面窗口按约束记为 `not_run`。
- **剩余阻断与下一步**：`dragon_chase` 跟随相机沿曲线前瞻 `t ± 0.25 s` / `± 1.5 s` 与瞬时线性速度外推存在弯道差；音频队列待 A-1 运行时消费；由集成车道安排合入 `claude/realism-2`。详见 `docs/handoff/arch-m2b.report.md`。

## 2026-11-26 · ARCH-M0 构建 Profile（`dev-opt`）、`rust-lld` 链接器与冷编验证

- **任务**：按 `SCRIPT_LAYER_TICKETS.md` ARCH-M0 及 `审查意见 12:30Z` 新增 `dev-opt` 日常验证构建档、配置 Windows `rust-lld`（及 Linux/WSL 说明）、将日常 `scene-gate` 验证切至 `dev-opt`，按审查意见去除与 `ARCH-M0-BASE` 重复的测量脚本与文档，并在 leehowpc 原生 Windows 完成一次干净冷编门禁验证。
- **实现状态**：
  - `Cargo.toml`：新增 `[profile.dev-opt]`（`inherits = "dev"`、`opt-level = 1`、`incremental = true`、`codegen-units = 256`、`debug = 0`）和 `[profile.dev-opt.package."*"]`（`opt-level = 3`）；`Cargo.lock` 无改动。
  - `.cargo/config.toml`：`x86_64-pc-windows-msvc` 设 `linker = "rust-lld"`；`x86_64-unknown-linux-gnu` 保持 Rust `1.100.0` 内置 `rust-lld` 默认并附本机 `mold` 环境变量启用说明。
  - `tools/verify_local.sh`：`scene gate` 步骤默认改用 `--profile dev-opt`，保留 `--release` 用于最终出图/性能门禁。
  - 去重：`tools/build-baseline/{compare.py,test_compare.py}` 承接前后对比表生成（4/4 单测通过）；删除重复的 `tools/build-speed/{measure.ps1,run.sh}` 与 `docs/research/build-speed-2026-11.md`（由 `ARCH-M0-BASE` 单一维护）；保留 `tools/build-speed/verify.ps1`（新增 `-RequireCold` 冷 target 校验）。
  - `docs/handoff/arch-m0.report.md`：记录范围、冷编日志摘录与待并入 `docs/research/build-speed-2026-11.md` 的增量说明。
- **执行记录**（`leehowpc` 原生 Windows，CPU-only `--no-gpu`）：
  - 原生 Windows `rust-lld` 干净全量冷编（job `20261126-074351-34800-arch-m0-lld-cold-20261126`，提交 `c813965d`，`dirty=0`，`build2.lock`，`CARGO_BUILD_JOBS=3`，`--prio 3`，**`exit 0`**）：
    - 独立冷 target `arch-m0-lld-cold-20261126`（`COLD_TARGET=True`），`COMPILED_CRATES=298`、`FRESH_CRATES=0`、`RUST_LLD_INVOCATIONS=342`。
    - `cargo build --offline --locked --profile dev-opt -p agf-cli --bin agf -v` 完成（`BUILD_RC=0`，`WALL_S=713.34`，11m 53s，非独占共享负载）。
    - `dev-opt/agf.exe`（`53.22 MB`）探针全部通过：`--build-info` 返回合法 JSON（`dirty=false`、DXC 路径正常）、`--check-args-version` = `1`、`--gpu-hooks-version` = `1`。
    - `cargo test --offline --locked --profile dev-opt -p agf-protocol -p agf-core`：`agf-core` **67 passed / 0 failed**，`agf-protocol` **4 passed / 0 failed**。
  - 先前增量链接验证（job `20261126-073010-82573-arch-m0-ebd1e2`，`exit 0`）：`agf-cli` 增量重编链接耗时 `4.09s`。
  - 本地脚本与合同检查：`bash -n tools/verify_local.sh`、`test_compare.py` 4/4、`validate_contract.py` PASS、`validate_test_specs.py` passed。
- **剩余阻断与下一步**：
  - 正式前后基线对比表为 `not_run`，须等 coordinator 通知 leehowpc 独占窗口后由 `tools/build-baseline/run.sh` 采集前后数据并用 `tools/build-baseline/compare.py` 生成对比表，回填至 `ARCH-M0-BASE` 维护的 `docs/research/build-speed-2026-11.md`。
  - `Cargo.toml` / `.cargo/config.toml` 合入 `claude/realism-2` 须由集成车道按协调窗口通告后执行。

## 2026-11-26 · SKY-HDRI 评审收口（002-review：SHOWCASE 默认预设、半程环境光染色、地平线屏蔽与相对路径留档）

- **任务**：按 `002-review` 评审要求，将 `kloofendal_48d_partly_cloudy_puresky` 设为 SHOWCASE 默认天空 HDRI 预设（保留 `kloofendal_38d_partly_cloudy_puresky` 为柔光备选、停用 `sunflowers`），核算 `[0.84, 1.00, 1.49]` 相对 LIGHT-2 闭环值的四区饱和度偏差并将环境光染色向 1 拉回一半复测，确保地平线以下 HDRI 永不暴露并核查全部 4 个展示机位，清理提交证据中的本地绝对路径。
- **实现状态**：
  - 数据驱动预设与 SHOWCASE 默认：`assets/hdri/manifest.json` 定义 `kloofendal_48d_partly_cloudy_puresky`（`ambient_tint_strength: 0.5`, `replace_clouds: true`）与 `kloofendal_38d_partly_cloudy_puresky`；`SkyHdriDesc`、`agf-world-v0.1.schema.json`、`agf-assets::hdri` 与 `world_builder.rs` 支持 `sky.hdri.preset`、`ambient_tint_strength`、`replace_clouds`；`examples/worlds/rivervale.world.json` 默认挂载 `sky.hdri.preset = "kloofendal_48d_partly_cloudy_puresky"` 并关闭重复体积云（删除 `rivervale-hdri-sunflowers.world.json`）。
  - 地平线以下永不暴露：`crates/agf-render/src/outdoor.wgsl` 在 `sky_fs` 中将 HDRI 采样严格钳位在上半球（`v <= 0.4995`），`ray_dir.y < 0` 平滑过渡至大气地面半球色，并在 `sky_hdri_gpu.rs` 新增下仰防泄漏 GPU 断言。
  - 相对路径卫生：`docs/research/renders/sky-hdri/metrics.json` 及新增审计记录全部改为仓库相对路径，零本机绝对路径或用户名。
- **执行记录**：
  - 合同校验 `python3 tools/validate_contract.py`：PASS（23 正例 / 10 反例）。
  - CPU 单测（`host=amax`，`20261126-050517-59838-sky-hdri-fb6990`，`e58962ee`）：`agf-assets` 7/7 + `agf-client` 2/2 PASS（exit 0）。
  - 6 机位渲染（`host=leehowpc`，RTX 5080 DX12，`20261126-054243-87114-sky-hdri-fb6990`，`d4b2eb77`，`evidence=true`，exit 0）：`concept_castle_v2` 半程染色 `[0.9181, 0.9996, 1.2449]` 使 `roof_saturation` 由 `0.1919`（Δ`+0.0381`）回落至 `0.1592`（距 LIGHT-2 闭环 `0.1538` 仅 `+0.0054`）、`ground_saturation` 由 `0.2157` 恢复至 `0.2800`、`castle_saturation` 降至 `0.1827`；`hero_castle` 上 `wall_saturation=0.1887`（Δ`+0.0173`）与 `castle_saturation=0.1681`（Δ`+0.0186`）均落入 `|Δ| ≤ 0.03`。4 个展示机位（`concept_castle`, `road_approach`, `aerial_three_quarter`, `dragon_orbit`）像素级分类检查均为 `below_horizon_sky_px = 0`（`0.000%` 暴露 HDRI 地面）。
  - GPU 单测（`host=leehowpc`，RTX 5080 DX12，`20261126-062442-99700-sky-hdri-fb6990`）：`sky_hdri_gpu` 3/3 PASS（exit 0）。
- **剩余阻断与下一步**：本车道 `fe7813ef` 尚未合入 LIGHT-2 `331f1414` 的 `render.look.saturation=1.075` 与草地/森林反照率标定，故 `ground_saturation` 仍有基线差异；合入集成栈（LIGHT-2 + SHOWCASE + SKY-HDRI）后由集成/SHOWCASE 复核全栈四区与四机位。

## 2026-11-26 · NAV 战术点击模式核心（`agf-interaction/0.1`，分支 claude/tactical-nav）

**任务**：契约 docs/research/interaction-contract.md（含 §10）的核心：交互模式数据、战术轨道相机（缩放-俯仰曲线、地形碰撞、遮挡物抖动淡出）、CPU 拾取、导航（采用现成库，分瓦片、内容哈希缓存、平滑、悬停查询离帧线程）、路径跟随驱动 Rapier 控制器、编队、实时预测 + 后端对账、回合制等待接受、接近后行动、渲染器叠加层（选中描边、地环、路径/射程/范围、跳跃弧）、协议字段与本地演示后端、具名音效事件、测试与 lint。

**实现状态**：见本节“执行记录”；接口清单见契约 §11，ADR-036n（docs/07），THIRD_PARTY.md。本轮已完成：
- 合入 `origin/claude/realism-2`（`fe7813ef`，合并提交 `7a8e5332`），保留战术导航与上游 P-9/P-14/ATMOS/LIGHT-1/L-1 改动，按 ADR-035 将 `model.wgsl` 遮挡物抖动淡出置于 alpha cutout 之后，`prepass_fragment` 改用无 group 2 依赖的 `dither_hash`（`55babb5a`）。
- 跨平台动画包路径解析（`AGF_PACK_DIR`，`7174e0ba`）与离屏回放 `paths.json` 导出（按截图点记录实际预览与活动移动命令折线）。
- 修复合并 P-14 森林流式更新后暴露的遮挡物淡出缺陷（`f8c8b40a`、`84fe7e92`）：在 `TacticalSession::present` 中先恢复旧淡出并执行 `world.update_lod(camera.eye)`，再应用淡出；同时把加载期碰撞对齐的 `sim.occluders` 与实时 `scene.shapes[scatter_start..]` 尾部淡出（`tail_occluders`/`tail_fades`，共用 `agf_core::tactical::camera::step_fades` 并按世界包围盒中心重映射索引）分离，避免拾取与 `camera_lint` 的 `CollisionWorld` `owner` 索引漂移。
- TACTICAL-UI 契约接口（`TacticalSim::ui_state()`、动作查询、事件总线、`TacticalInput::Ui`）保持不变（docs/research/interaction-contract.md §11）；草稿 PR #16 保持开放。

**执行记录**（`leehowpc` Windows 11 原生 DX12，RTX 5080，DXC，均 `dirty=false`、`evidence=true`）：
- 合并基线 CPU 批量单测与 lint（`7a8e5332`，作业 `20261126-055116-11509-tactical-nav-e29ced`）：`agf-core` tactical 26/26、`agf-assets` `castle_dragon_extends` 1/1、`agf-client` tactical 1/1、`agf-render --lib` 55/55 全通过；`tactical lint` 冷烘焙 64 tiles / 3351 polygons 耗时 1603.2 ms，各项全过。
- 最终提交 CPU 单测与 lint（`84fe7e92`，作业 `20261126-090416-41773-tactical-nav-e29ced`，零编译警告）：`agf-core` tactical 26/26、`agf-client` tactical 2/2 全通过；`agf tactical lint` 全通过——碰撞 1618 个（8,214,716 三角形，`plain_meshes_without_internal_edge_fix = 0`）、导航网格 64 tiles（64 缓存）/ 3351 polygons / 9,032,804 输入三角形；路径 83/83 通过（0 违规、117 对不可达，最大坡 44.82°、最大单步 0.248 m，查询 p50 748 µs / p99 6641 µs）；拾取 1011/1011（100%：角色 137/137、地面 874/874，0 漏检）；镜头 264/264 最低可见度 1.0（`below_0_6 = 0`）；输入延迟 4/4 地面点击最坏 0 tick（60 Hz 下 1 帧）。
- GPU 离屏回放（1920×1080，16 帧）：
  - 改前基线（`7a8e5332`，作业 `20261126-083835-22315-tactical-nav-e29ced`）：发现移动 > 2 m 后第 04–15 帧前景森林树冠恢复不透明遮挡主角。
  - 改后验证（`84fe7e92`，作业 `20261126-092829-12936-tactical-nav-e29ced`，GPU 票 91 s，总耗时 439 s）：16/16 帧清晰无遮挡，`latency_ticks = [0, 0, 0, 0]`，`commands_resent = 0`，`paths.json` 导出 16 个截图点（4 预览 / 6 活动路径）。
- 评审证据已入库：`docs/research/renders/tactical-nav/`（含同机同后端前后对比表 `comparison-occluder-fade-before-after.jpg`、16 帧接触表 `contact_sheet.jpg` / `contact_sheet.json`、`paths.json`、7 张关键帧评审 JPEG 及 `README.md`）。

**剩余阻断 / not_run**：
- `navmesh_reachable_from_road = not_run`：当前城堡战术世界示例未配置 ARCH v3 的 `rge-arch-nav/0.1` 文档（不以出生点 19.5% 可达率冒充道路至城门可达性）。
- 真实窗口交互测试（`agf play`）及 TACTICAL-UI 端到端联调未在本车道执行（属窗口测试与 UI 车道职责）；按负责人 07:33Z 排期，本车道完成当前项后暂停，优先外部展示镜头。

## 2026-11-25 · RAPIER 角色控制器与碰撞改用 Rapier（ADR-032）

**任务**：按“先采用、后自研”把 `agf play` 手写的 2.5D 列网格碰撞与逐轴滑动换成 `rapier3d`（Apache-2.0）的 `KinematicCharacterController`；玩家手感与回放确定性合同不变。

**调研**：rapier3d（Apache-2.0，自带角色控制器）采用；parry3d 单用（要自写控制器）、avian3d（依赖 Bevy ECS）、PhysX/Jolt 绑定（C++ 工具链）、继续手写均不选。许可在各 crate 解包源码的 `Cargo.toml`/LICENSE 中核对，清单见 `THIRD_PARTY.md`。下载约 5 MB（rapier 相关 24 个 crate 的锁定上限 6.9 MB）；为 leehowpc 的 Windows 目标另取 safe_arch 与合并 realism-2 带入的 windows/aws-lc 系列 crate。

**实现状态**：
- `agf_core::play::collision::CollisionWorld`：静态 Rapier 世界（无刚体、无步进，只查询）；地形高度场（`collision.cell_m` 采样）、深水只挡身体的盒（不挡相机）、模型三角网格（LOD0，`FIX_INTERNAL_EDGES`，修不了拓扑时退回普通网格并计数）、树干圆柱、数据盒；`holes` 改为删除洞内三角形；树冠/叶片卡/透明/impostor 不进身体碰撞，相机仍按原规则被树冠盒挡住；碰撞体带类型与标签，探针可报“被什么挡住”。
- `agf_core::play::controller`：胶囊身体（半径 0.32、高 1.8，Rapier 保持 2 cm 间隙，脚底位置已扣除），坡度上限、autostep、贴地、沿墙滑动交给 Rapier；墙面法线去掉速度中朝墙分量。Rapier 的 autostep 在胶囊恰好停在墙前 offset 处时因数值噪声拒绝上台阶（0.35 m 箱形台阶实测），控制器补一次“上抬—前探—落到可走面”三次投射。速度/加减速/120 Hz 固定 tick 不变；`validate()` 不再需要按格限制速度（形状投射连续）。
- `agf_client::play`：`collision_build` 输出 `CollisionWorld`；会话的相机遮挡、出生点检查（`settle` + 8 方向 `probe`）、`--inspect` 的走路探针改走 Rapier。
- 合并构建标记 9c9a8c5（经 realism-2，含 A-LIB）；修了合并后 `load_stored` 缺 `max_texture_px` 的编译错误。

**执行记录**：
- 测试（agf-core play，36 个）：新增/改写坡度上限（30° 过、60° 拒）、0.35 m 台阶上去 / 0.6 m 拒、网格楼梯、沿墙滑动（沿墙速度保留、朝墙为 0）、60 m/s 下零厚度墙不穿、门洞高于身体可过 / 低于不可过、树冠不挡身体而树干挡、深水阻挡与回出生点、跳跃、重力落地、永不低于地形、回放确定性（每次重建碰撞世界，同帧型两次逐位相同，不同帧型结果相同）。leehowpc 上 36/36 通过的那次（PC 20:23–20:32）落在共享 target 的无效窗口，不算证据；最终提交上的测试与验收回放排队中（见剩余阻断）。
- 改前验收回放（Mac，基线 92f0485，现出生点 (48,-56)，1280×720，离屏）：行走 33.39 m，卡住 2 次，最长 324 tick，相机进入角色 0 帧，跳跃 0.62 m。records/rapier/before/。

**剩余阻断**：leehowpc GPU 队列积压，改前/改后验收回放（eb58eac / b60c5fb，带构建标记）已构建、等 GPU；最终提交上的 `--no-gpu` 单测待回放后提交。城门楼梯仍 not_run（本世界无可达城门）。

**下一步**：拿到 PC 上同机的改前/改后行走距离与卡住次数后补本节；Rapier 修复 autostep 容差后去掉补步。
## 2026-11-25 · HUMANOID 人形重定向工具 + Quaternius UAL 动作包（薄版，待与 Blender 路线比较）

**任务**：fighter（Tripo、Mixamo 式 65 关节）只有少量 Tripo clip。做通用人形重定向工具，并从 CC0 的 Quaternius Universal Animation Library 取动作。协调方中途要求保持“薄”：只做 idle / walk / run（另加 sprint），给出脚滑数字，用来与 leehowpc 上 Blender retarget-bake 路线比较后择一。

**调研（先采用再自研，ADR-032、THIRD_PARTY.md）**：没有可用的 Rust 人形重定向 crate（crates.io 检索 retarget / skeletal animation retargeting 无对应项）。ozz-animation（MIT）作采样→局部到模型→回局部的流程参考；ozz-animation-rs 是 MPL-2.0 且依赖 nightly `core-simd`，只读不依赖；three.js SkeletonUtils.retarget（MIT）作逐骨偏移与髋部缩放参考。以上许可都从仓库 LICENSE 原文核实。

**实现状态**：
- `agf_core::retarget`：按骨架映射角色配对（链长不等时按归一化位置配对）；逐骨 bind-to-bind 旋转偏移（源参考姿态精确映射到目标静止姿态，与骨长无关）；`align_limbs` 把目标四肢先摆到源参考骨方向（UAL 静止姿态是 T-pose，fighter 静止姿态手臂下垂约 20°，不对齐的话 idle 手臂会多压约 70°）；髋部位置 = 目标静止髋位 + 源位移 × 腿长比（root motion 与髋高一起缩放）；可选脚着地保持：脚踝与脚趾分别检测着地，同一次着地只取一个平足帧作钉点，脚趾着地时绕脚趾转，两骨 IK 修正量在着地前后各 2 个摆动帧内渐出；报告指标：脚滑、膝肘弯向翻转、旋转跳变超出量、root 速度。
- `agf_assets::anim_glb`：`load_rig`（不解码贴图）、`clip_glb`（只含节点层级与动画的小 GLB，经 `extra_clips` 按关节名合并，每个 70–140 KB，Tripo 的 clip GLB 每个 14 MB）、`bind_height`。
- CLI：`agf anim automap <glb> <asset> <out>`、`agf anim retarget <src.glb> <src_map> <dst.glb> <dst_map> --clips a=b,... --out <dir> [--align-limbs] [--foot-contact] [--src-ref clip@t] [--height-m] [--hz]`。
- `anim_studio retarget`：每个 clip 出 8 帧侧视、正视接触表（含骨架叠加），相机水平跟随髋部。
- `tools/build_anim_pack.py`：确定性构建 `humanoid-anim-ual` 包（`agf-pack/0.1`，visibility private）。

**UAL 来源与许可**：官方页 quaternius.com/packs/universalanimationlibrary{,2}.html 写明“License CC0”并链接 CC0 1.0；下载包内 `License.txt` 为 CC0 1.0 Universal。itch.io 上免费的只有 Standard 版（UAL1 15,904,933 B，sha256 cc73fc4e…37724；UAL2 18,735,003 B，sha256 4008ea20…f2a68，合计 34.6 MB）；“120+ 动作”指付费 Pro/Source 版，未使用。Standard 含 UAL1 43 个、UAL2 43 个 clip（各含一个 T-pose）。下载在 amax 上直连完成（Mac 只解析了 CDN 地址；amax 出口 159.226.x，无代理），文件经局域网 rsync 到 `records/quaternius-ual/`。之后 amax 离开局域网，文件已在 Mac 上，无需在 leehowpc 重新下载。

**执行记录**（leehowpc 通道，evidence=true；报告在 `records/humanoid/retarget-ik3/retarget-report.json`，按身高 1.8 m 折算，采样 30 Hz）：
- 腿长比 0.590（fighter 模型单位 / UAL 米），配对 64 个关节。
- idle：脚滑最大 0.05 cm/帧；翻转 0。
- walk：最大 0.74、平均 0.12 cm/帧（IK 前最大 4.05）；翻转 0；root 速度 1.03 m/s；IK 最大修正 11.6 cm；旋转跳变超出 28°（集中在修正渐出帧，需看接触表）。
- run（UAL Jog_Fwd_Loop）：最大 2.13、平均 0.95 cm/帧（IK 前 3.72）；翻转 0；5.69 m/s。
- sprint：最大 2.20、平均 0.44（IK 前 3.06）；翻转 0；8.76 m/s。
- 前两轮（仅脚踝着地；着地段内渐变）walk 1.56 → 3.83，run 2.43 → 2.61。原因见剩余阻断。
- 源数据本身：UAL jog/sprint 着地脚掌每帧滑 1.8–2.2 cm。
- 接触表：`docs/research/renders/humanoid/`（idle/walk/run/sprint，侧视 + 后视，各 8 帧，带骨架叠加的版本也在，leehowpc DX12 离屏）。目视：步态与手臂自然，膝肘没有翻转；本次的“正视”实为后视，已改名，代码已修正。
- 单元测试（leehowpc，commit eecfdf4）`cargo test -p agf-core -p agf-assets --lib -- retarget anim_glb`：5 + 1 通过，内容为静止→静止、骨长无关与 root 按腿长缩放、朝向换系、着地 IK 钉住滑脚且无翻转、四肢静止姿态对齐、clip GLB 往返一致。

**剩余阻断 / 未达标**：run 与 sprint 的 2.1–2.2 cm/帧略超 2 cm 目标，残差在蹬地帧（腿伸直，IK 够不着）；要降到 2 cm 以下需降髋（未做，保持薄版）。UAL Standard 没有起步/停步、原地转身、环顾（都只在付费版）。play 控制器的 clip 集未改动，提议片段见包内 `data/fighter-motion.proposed.json`。

**下一步**：主会话复审接触表；与 Blender retarget-bake 的成本和质量对比后择一保留。若保留本工具，补降髋，并重定向 UAL2 的剑击、格挡、受击、跳跃。

## 2026-11-25 · P-13 可游玩旗舰演示 `agf play`（城堡与龙）

**任务**：主人要“能玩的引擎”：龙在主塔屋顶循环（栖息 → 起飞 → 入云 → 云上盘旋 → 俯冲 → 降落），玩家操作主角。

**实现状态**：
- `agf_core::play`（纯 CPU、固定 120 Hz、确定性，ADR-028 本地演示权威）：`agf-input-map/0.1` 数据化输入映射 + `InputMapper`（物理键名、鼠标、手柄轴、失焦全释放）；角色控制器（walk 1.4 / jog 3.2 默认 / run 5.5，0.2 s 达到奔跑、0.15 s 停下，720°/s 转向，坡度上限、0.4 m 台阶、重力、可选跳跃、深水阻挡、出界回出生点、永不低于地形）；2.5D 列网格碰撞（模型三角形按格精确裁剪，门洞高于身高即可通行，数据可改盒/忽略/挖洞/加盒，叶片/透明/impostor 不挡身体）；轨道相机（遮挡立即推近、缓慢退回、不入地、0.6 m 内隐藏角色）；`PlayerSim`（事件按 tick 打戳的录制/回放 `agf-input-recording/0.1`，渲染插值）。
- `agf_client::play`：载入画面 + 后台建世界、全部镜头预热；主角走 P-10 locomotion/look-at/soft/set_action，龙走 P-4 `agf-routine/0.1`；C 切主角/龙追随/龙环绕，V 电影镜头，F3 画质，F1 操作卡（启动即显示，任意键开始），F2 帧时间曲线，F4 输入调试；HUD 显示近 2 s 帧时间 p50/p99/最差而不是平均 fps；IME 关闭、启动时抢焦点；画质预设数据化（默认 `play`）；`logs/play.active.d/<pid>` 守卫；本地会话日志 `logs/play-sessions/`；退出写帧时间 CSV；音频钩子留给 A-1。
- 自动回放/基准一律离屏无窗口（`--replay/--bench/--soak`）；窗口内回放只在 `--window-replay` 时出现，带“自动回放中——按任意键/点击接管”横幅。
- 合并：P-4 04c59a7（routine、castle-dragon 世界、相机 rig）、P-10 到 9fdc4c5（状态机、locomotion、look-at、soft、动作、头部修复）。

**执行记录**（原始 JSON/CSV/MP4 在 code2-support/rge/records/p13/，不进 git）：
- `cargo test -p agf-core play::` 32 通过；`cargo test -p agf-client --lib play::` 2 通过（play 文件、输入映射、回放路径校验）。
- run1（窗口、旧出生点、high）：主角 33 s 只移动 2.6 m（出生点在悬崖沟里），帧时间 p50 33.4 / p99 42.8 ms，机器 loadavg 51–100。
- run2（窗口、play 预设）：rotate p50 24.8 / p99 38.4 ms；acceptance p50 33.3 / p99 50.5 ms；GPU 利用率 99–100%，CPU encode p50 6–10 ms（每帧整场景 prepare）。
- run3（离屏、high、合 flightplan 后）：acceptance p50 48.0 / p95 90.1 / p99 145.5 ms（离屏逐帧等待 GPU，loadavg 80）；行走 17.4 m、相机进入角色 0 帧、环绕 360°、跳跃 0.62 m、撞障碍停顿 7 次（出生点在树林里，见下）；rotate p50 40.8 / p99 74.2 ms；22 s 捕获 records/p13/run3/acceptance-high-22s.mp4。
- `--inspect --probe-spawns`：城堡周围山坡都是树林（每个候选 8 m 内 8–15 棵树）；出生点改到 (48,-56)（中位可走 10 m、最远 40 m、距龙栖息点 40 m，朝向主塔）。

**剩余阻断 / 未验证**：手柄后端未接（无 gilrs，绑定在数据里，not_run）；`shadow_cascades`、`max_texture_px` 预设字段未生效（报告 not_enforced）；城门楼梯与 Tripo 城门 collision 提示（P-9 未合入本世界）not_run；OS 级按键/中文输入法窗口测试需要主人离开 10 分钟以上才跑；Windows/NVIDIA 未测；渲染器只要有动画 actor 就每帧整场景 prepare（CPU encode ~6–10 ms，R-INC 在做）。

**下一步**：R-INC 合入后复测帧时间；L-1 的画面修正合入；P-9 城堡与 Tripo 城门 collision 提示接入。

## 2026-11-26 · BLENDER-ARCH `0040-park-and-merge`（暂停引擎白模模式，合入 `blender-arch-clay` 与 `realism-2`）

- **状态**：按评审调度（`queue/0040-park-and-merge.md`）与 `logs/desk/NOTICE.md`（05:12Z），引擎内白模模式（`0da379e4` / `0ef006fd` / `070f089b`，已在 `amax` 编译并通过四机位实测）就此暂停封存（massing mode parked; clay render covers the need）；已合并 `origin/claude/blender-arch-clay`（`354fe1de`，携带 v5 装配/导出/Blender clay 渲染脚本与 manifest 摘要验证）及 `origin/claude/realism-2`（`fe7813ef`，栈 4–8 + 集成修复），为下一项 `0041-site-crag` 场地与方案数据迭代做好准备。

## 2026-11-26 · BLENDER-ARCH `003-massing-mode`（数据驱动白模模式 + 首批四机位无贴图白模证据表）

- **任务**：落实评审决定（`queue/003-massing-mode.md`）：在引擎与工具证据链路中新增通用、数据驱动的无贴图白模模式（`render.massing` / `scene-gate --mode massing` / `arch lint --mode massing`），仅执行结构与轮廓检查、全场景材质统一覆写为单一平灰、不执行材质与纹素密度 lint（带贴图模式原规则完全不变）；保留 `rivervale-arch-v5-base.world.json` 中的 `cliffside-castle-keep`（UV 修复延后至白模通过后的细化阶段）；在 `amax` 完成 CPU 构建与单测，并在 `NOTICE.md` 宣布 `GPU open` 后于 `amax` GPU1 渲染四机位无贴图白模并输出 2×2 证据表。
- **实现与修复**：
  - `schemas/agf-world-v0.1.schema.json`、`crates/agf-assets/src/world.rs`：在 `render` 下新增可选 `massing` 配置对象（`enabled`、`grey` 默认 `0.42`、`roughness` 默认 `0.88`）。
  - `crates/agf-assets/src/kit_build.rs`、`crates/agf-assets/src/arch_kit.rs`：新增 `AssembleOptions::skip_texel_lint` 与 `lint_kit_with(..., skip_texel)`；白模模式下不执行 `kit_texel::lint` / `kit_texel::failures` 并将 `texel_density_uniform` 记为 `not_run`，带贴图模式保持原规则不变。
  - `crates/agf-client/src/kit_buildings.rs`、`crates/agf-client/src/compound_build.rs`、`crates/agf-client/src/world_forest.rs`、`crates/agf-client/src/world_builder.rs`、`crates/agf-client/src/outdoor_world.rs`：新增 `BuildOptions`、`build_world_*_with`、`apply_massing_materials`（将所有 shape、building LOD、树/散布层、森林近景/远景 impostor 与树冠、5 层地形贴图、水面统一覆写为同一平灰；清空草叶、风化/贴花、VFX 与彩色灯笼；跳过材质家族/反照率带 lint 与套件纹素 lint，并在 `stats` 中记录 `mode=massing` 与 `material_lints=not_run`/`texel_lints=not_run`）。同步修复 `world_builder::module_library` 为先查 `AGF_MODULE_LIBRARY` 再回退 `AGF_GENERATED_LIBRARY`。
  - `crates/agf-client/src/scene_gate.rs`、`crates/agf-cli/src/arch_cmd.rs`、`tools/arch_massing_sheet.py`：为 `agf scene-gate` 与 `agf arch lint` 新增 `--mode textured|massing` / `--massing`（及 `--massing-grey`），并在 `gate.json` / `lint-massing.json` 中记录 `mode` 与白模元数据。
  - `crates/agf-assets/src/arch_massing.rs`：修复 `manifest.json` 写入 `sha256:` 前缀导致 `ModelLibrary::load` 报 `ASSET_HASH_MISMATCH` 的缺陷，并在单测中实测 `ModelLibrary::open` + `load`。
  - `crates/agf-assets/src/arch_silhouette.rs`：修正 v5 四机位回归单测，改为采样 `arch_site::stamps` 生成的真实外扩台地（使外突塔基落在所属台地上，与真实世界一致）。
- **实测执行记录（`host=amax`）**：
  - CPU 测试与构建（job `20261126-004504-75247-blender-arch-3aa87f`）：`agf-assets -- arch_` 14/14 PASS、`kit_build::tests::massing_mode` 1/1 PASS、`agf-client -- massing_mode` 2/2 PASS（含真实 `rivervale-arch-v5-base.world.json` 保留 `cliffside-castle-keep` 构建与全材质平灰断言）、`agf-cli --release` 编译通过。
  - 真实地形场地/白模/lint（job `20261126-010703-96771-blender-arch-3aa87f`，exit 0）：`arch site` 5 stamps、`arch massing` 59 GLB、`arch lint --mode massing` 25 项结构/可达性 + 全部 5 项四机位轮廓 lint PASS（`texel_density_uniform: not_run`；细化阶段的 `heroes_fit` 报 `mid-se` 因颈沟拉低地基需细化阶段处理）。
  - GPU1 渲染（job `20261126-011619-5100-blender-arch-3aa87f`，`NVIDIA GeForce RTX 3090`，Vulkan，`evidence=true`，`stamped_images=4`，`commit=0ef006fd`，exit 0）：渲染 `concept_castle`、`road_approach`、`aerial_three_quarter`、`dragon_orbit`（1920×1080，`mode=massing`，`grey=0.42`，`roughness=0.88`），拼出证据表 `docs/research/renders/blender-arch/v5-massing-evidence-sheet.png`。
- **下一步**：提交首批无贴图白模证据表交评审审查；在评审批准白模前不进入细节套件与 UV 修复阶段。

## 2026-11-26 · CASTLE-CLAY 001 四机位修正白模证据

- amax Blender 5.3.0 安装验收 READY；首轮后台 GPU 查询未初始化（exit 1），加 `gpu.init()` 后出图，但目视发现建筑体量错误：ModelLibrary 顶点在单位立方体内，导出器遗漏 metric bounds 反归一化。修正后重新装配、导出 59 件真实体量并渲染。
- CPU 作业 `20261126-003441-67945-castle-clay-903563` exit 0；GPU 作业 `20261126-003924-71435-castle-clay-903563` exit 0，Vulkan RTX 3090 GPU1，4 张 1600×900 stamped PNG。四图和 2472×1762 证据表见 `docs/research/renders/castle/massing-v5-clay/sheet.png`；目视确认阶梯城堡、塔楼和城墙均可辨识。
- 原方案投影 silhouette 四机位均为 4 层、检查通过；完整 lint 仍有 `heroes_fit` mid-se 高比 0.62 失败。白模不做材质/纹素门禁，不是引擎产品渲染验收。下一步由 desk 合并最新 realism-2、确认设计审查。

## 2026-11-26 · CASTLE-CLAY v5 Blender 白模审查（部分完成，工具门禁阻断）

- amax CPU 实际装配成功：新增 5 个场地印记、59 个白模 GLB/props；使用原有四个相机、真实 ground sampler、模型库读取和哈希校验导出几何。修正白模 manifest 的 SHA-256 前缀与模型库合同不符。
- 作业 `20261126-000330-44649-castle-clay-903563` exit 0。四机位 silhouette lint 均通过；完整 lint 的 `heroes_fit` 仍失败（mid-se 高比 0.62），材质/kit/nav 未运行。实测 JSON：`docs/research/renders/castle/massing-v5-clay/lint.json`。
- Blender GPU 作业 `20261126-000541-46167-castle-clay-903563` exit 22，指定 Blender 5.3.0 可执行文件存在，但归档校验标记缺失，runner 未启动 Blender。不得把 CPU 几何或 lint 当成渲染图；待 desk 完成共享工具验收后重跑四机位，再拼表。

## 2026-11-26 · BLENDER-ARCH v5（Karlštejn 四层阶梯式白模与轮廓检查预审修复）

- **任务**：按所有者 2026-11-26 分层轮廓要求（Karlštejn 三级阶梯院落 + 山顶主堡四层剪影，四机位 `concept_castle` / `road_approach` / `aerial_three_quarter` / `dragon_orbit` 无贴图白模证据表与轮廓 lint），在 `leehowpc` 下线迁移 `amax` 期间（遵循 `logs/desk/NOTICE.md` 不提交 `lpc-run.sh` 作业）完成全量离线代码/方案/轮廓预审修复，确保迁移完成后一次跑通首批白模交付。
- **修复与新增**：
  - `crates/agf-assets/src/arch_massing.rs`：修复 `manifest_models` 中 `json!({ "files": { fname: ... } })` 把键写成字面 `"fname"` 导致 `model_library::load_manifest` 哈希校验必然失败的缺陷，改为 `BTreeMap` 插入实际 GLB 文件名。
  - `tools/arch-plans/rivervale_castle_v5.py`、`examples/arch/rivervale-castle.arch.json`、`docs/research/renders/blender-arch/v5-template-vs-plan.png`：
    - 阶梯高程调整为 `13.0 -> 22.0 -> 31.0 m`（每级 `+9.0 m`，满足 6–12 m 规则），山顶主堡 `26.0 + 5.0 = 31.0 m`（顶高 `62.0 m`），兼顾 `concept_castle` 顶部天空留白与 `road_approach` 前墙占比。
    - 扩大内院北/西北/东北边界并调整 `palace` 长度与位置，消除 `keep` 与 `inner-nw`、`palace` 与 `inner-se` 的重叠；拉大 `mid-sw`/`mid-w` 间距至 `> 7 m`，并将外院水井 `well` 移离主门通道。
    - 修复英雄件拟合：`main-gate` `block_m` 改为 `[14.5, 8.0]`、`rise_m: 4.0`（`over = 0.943 <= 1.15`）；`mid-se` 高度拟合改为 `rise_m: 6.0` + `cone(5.5)`（`hr = 0.837 ∈ [0.8, 1.2]`）；`keep` 占地 `[15.0, 15.5]`（`over = 1.090 <= 1.15`）。
  - `examples/worlds/rivervale-arch-v5-base.world.json`：调整 `road_approach` 落到实际进场路 `concept-foreground` 人眼高度（`[17.94, null, 84.92]`，`eye_height_m: 1.7`），拉远 `aerial_three_quarter` 与 `dragon_orbit` 消除上下裁边。
  - `crates/agf-assets/src/arch_silhouette.rs`：补充 `rivervale_v5_passes_layered_silhouette_rules_on_all_four_cameras` 单测（阶梯地面解析 + 全部 4 机位断言通过）。
  - `tools/arch_massing_sheet.py`：新增通用白模世界合成（`--merge-world`）与 2×2 四机位白模证据表拼图/指标标注工具（`--sheet`）。
- **执行与验证（本机纯 CPU/Python，无 cargo/GPU）**：
  - `jsonschema` 对 `schemas/rge-arch-plan-v0.1.schema.json` 校验通过；`tools/validate_contract.py` PASS；禁止前缀扫描为空。
  - 离线模拟全部计划/要塞/英雄拟合规则与 `arch_silhouette.rs` 同口径 4 机位透视光栅化：0 项失败（`concept_castle` 4 层/前墙 26.0%/后部可见中位 60.6%/平顶 7.4%/std 0.179；`road_approach` 4 层/前墙 31.9%/后部 57.6%/平顶 7.1%/std 0.149；`aerial_three_quarter` 4 层/前墙 25.5%/后部 91.3%/平顶 11.9%/std 0.181；`dragon_orbit` 4 层/前墙 27.0%/后部 84.5%/平顶 7.5%/std 0.180）。
- **未执行（not_run，待 amax 计算通道开放）**：`cargo test -p agf-assets -- arch_`、`agf arch site`、`agf arch lint`、`agf arch massing` 与 `agf scene-gate` 四机位引擎白模渲染及证据表拼图（具体命令已写入 `logs/desk/lanes/castle/reports/002-continue.md` 的 `JOBS TO RUN`）。

## 2026-11-25 · BLENDER-ARCH v4/v4b：按史料的山嘴城堡，英雄件由方案摆放，套件只做幕墙

- **任务**：所有者要求城堡按真实城堡的设计逻辑（山嘴/山顶城堡）。协调方随后定方向：英雄件（Tripo 的主堡、双塔门楼、大厅、礼拜堂、转角塔）承载外观，由方案摆放；套件只做塔之间的幕墙、楼梯、游道和基础，而且不能再是盒子。另有 CC0-FIRST 材料评审 v3（套件纹素、砌层高度、Fab 石板屋顶）、WEATHER 遮罩约定、FREE-ASSETS 的 Pembroke 实测。
- **方案（`examples/arch/rivervale-castle.arch.json`，生成器 `tools/arch-plans/rivervale_castle_v4.py`）**：
  - 体量模板 Château Gaillard（同为三面悬崖的山嘴：外院在宽端、颈部凿沟、内院更高、主堡在尽端崖上）；细部模板 Pierrefonds 与 Coucy（圆塔叠涩垛墙、锥顶、双塔城门）；第二比例来源 Pembroke 与 Restormel。来源与取舍理由写在方案 `template` 与 `source` 里。
  - 外院 20.5 m、内院 29.5 m 两级台地；主门为双塔门楼（吊闸、吊桥坑），内门错开，另有后门；道路在墙下折返，坡度 ≤ 12°；颈部凿沟。
  - v4b：内院冠部向悬崖三面外推 3–5 m，以容纳英雄主堡（13.1 × 13.6 m，高 25 m，转 60°）；大厅移到冠部西南面；外院东北、东南角塔改为 r 4 m 的 Tripo 圆塔；拉直外院 3 号折点（14° 无塔），每个转角都有塔（`corner_deg` 10）。
  - 幕墙截面：厚 2.2 / 2.3 m，走道明写 1.95 / 2.05 m，女墙 0.5 m（叠涩外挑 0.25 m），垛 2.0 m 宽、顶高出走道 2.0 m，垛口 0.9 m 宽、1.2 m 深，每垛一条箭孔，每 6 m 一个排水口，垛顶高度按种子错落 0.12 m。取值在协调方范围内，靠近 Pembroke 实测的一端，出处写在方案 `source.curtain_section`。
- **新检查**：
  - 史料规则 `arch_fortress`（`rules.fortress`）：台地逐级升高、主堡远离主门、城门错开、道路在墙下、侧防塔间距、比例（幕墙 8–12 × 2–3 m，塔 15–25 m，主堡 25–35 m）、功能建筑、按类型的屋顶、门楼防御、开放边由另一道墙承接；新增 `curtain_section`（走道明写 1.5–2.5 m 且与截面一致、女墙约 0.5 m、垛 1.8–2 × 1.5–2 m、垛口 0.6–1.0 m）。
  - `heroes_fit`（`arch_hero`）：英雄件按高度或占地拟合方案元素，占地超出 15 % 或高度偏差超过 20 % 即失败，并给出方案或新英雄件需要的尺寸。
  - 套件纹素检查 `kit_texel`：在套件构建时检查，同一材质角色的各部件 UV 密度与面积加权中位数之比须在 0.8–1.25；`build_lods_with` 拒绝不合格的套件。
- **套件与引擎**：
  - `kit map` 的 `elements`：一个方案元素整体换成英雄模型，只保留套件的基础件；`agf arch assemble --kit` 输出英雄道具（缩放、偏移、盒形碰撞外壳）。
  - 程序化城堡套件（`assets/kits/castle.kit.json`）：石砌过梁和窗台的端面不再按木纹缩放 0.4（`KitMaterial.end_grain_scale`，木材显式声明 0.4，石材缺省 1.0）。这就是 CC0-FIRST 发现的 `ashlar_dark` 只有 0.34 倍密度的原因。砌层改为 0.22–0.34 m（塔 0.24–0.34 m），石长 0.36–0.68 m，砌缝变细，凸出量变小。
  - Blender `arch-kit`：
    - 遮罩按 `agf-weather-masks/0.1` 烘成 `COLOR_0` RGBA，库条目声明 `weather_masks`；导出缺 `COLOR_0` 时任务失败。
    - 大平面四边形加密到 0.5 m 网格（LOD1 为 1 m），距边 6 cm 加支撑环。
    - 新增排水口和错落的垛顶。
  - 材质按 CC0-FIRST 的分配：
    - 墙石 castle_stone，2 m 平铺（原来误用 4 m，石块是墙段的两倍大），按他们的反照率目标调色；
    - 修边用 Fab Roman Limestone，屋顶用 Fab Slate Roof，都只限演示；
    - 外院附属建筑用 reed_roof_04_band 茅草。
- **执行（leehowpc）**：
  - `cargo test -p agf-assets -- arch_ kit model_library`：31 项通过。全量 `cargo test -p agf-assets` 另有 4 项失败，都不在本道：2 个 world 用例在基线上就失败；`default_catalog_lists_every_library` 依赖 PC 上的道具库；第 4 项是本道自己的新测试，已修好（见上一行）。
  - `asset-import` 的 `cargo check` 在基线上就失败（`ModelEntry` 缺 `generated_from` 等字段），与本道无关。
  - `agf arch site`：4 个地形印记，已写进 `rivervale-arch-v4` 世界。
  - 在整形后的地面上 `agf arch lint`：PASS，30 项检查，含 `heroes_fit`（4 个英雄件）和 `curtain_section`。
RESULTS_V4B
- **剩余**：
  - 缺少合用的英雄件，需要协调方用 Tripo 生成（见报告）：大厅、礼拜堂、小型侧防圆塔。
  - Pembroke 那一排低 4 m、错开排列的墙面箭孔还没做。
  - AO 没有烘进 G 通道（not_run）。
  - 遮罩的着色器读取归 WEATHER 和 LIGHT-2。
  - NAV 读 `rge-arch-nav/0.1`，RAPIER 读 `props[].hulls`。

## 2026-11-25 · BLENDER-ARCH v3：整座城堡按方案装在整形后的崖上

- **任务**：协调者对 v2 的复核意见：石材类型、屋顶、开口与修边、风化遮罩、轮廓多样、库共享贴图、整座装配。追加要求：场地整形（不许用高基础垫起）、方案里的道路（坡度 ≤ 11°）、风车做成套件件、门前木栅。
- **实现**：
  - **石材**：一种石材用于全部砌体，即 Fab 的 Roman Limestone Wall（仅限演示，不进仓库），1.5 m 平铺，目测砌层约 0.38 m。调到概念墙的淡暖灰（中位 sRGB 150/146/138，饱和度中位 0.075），法线强度 0.7。修边用 medieval_wall_01（淡琢石）。CC0 备选是 medieval_blocks_06，3 m 平铺。
  - **屋顶**：
    - 石板逐排做成台阶环，下缘外挑；檐口有喇叭口外撇；出檐 0.4 m，下面是叠涩托环；顶上有尖饰。
    - 贴图用 Fab Slate Roof 做成 2×2 宏贴图：逐块明度抖动、地衣斑、雨痕；整体调暖调深（中位 86/80/74）。
  - **开口与修边**：箭孔深 0.55 m，向内斜开，配淡色琢石框；窗户同样斜开，带窗套。垛口加压顶，方角加隅石，墙上加束带，墙脚有勒脚和石带。
  - **新件**：双塔门楼（尖拱、拱石、吊闸、门扇）、内门、主堡（隅石、窗、叠涩垛墙、内收顶、4 个角楼、楼梯塔）、大厅（扶壁、两坡顶、烟囱）、风车（锥台塔身、帽、格栅风叶）、门前木栅，以及各自的基础件。
  - **场地整形**（`agf arch site` + 引擎新的 `plateau` 地形印记）：外院平台 22 m，内院 30 m 做成陡坎；路从低处木栅门（BLENDER-C 的进场坡道终点，标高约 9.6 m）沿崖折返上到主门，全长 71.5 m，平均 9.8°。基础件封顶 2 m。
  - **检查**：新增露头墙端、塔吞墙、路的坡度与宽度三项；塔身间隙按同墙 6 m、异墙 4 m 区分。
  - **风化遮罩**：
    - 资产侧已做：遮罩写进 `TEXCOORD_1`，库条目标 `uv1_role: weather_masks`，同时保留 `_MASKS` 属性。
    - 引擎接口提案写在 docs/04 §11.3d，等 LIGHT-2 实现（不新增贴图绑定）。
  - **库共享贴图**：79 种件共 94 MB，其中共享贴图 83 MB（v2 是 13 种件 209 MB）。
  - **方案修正**：内院和主堡重新排布，主堡 9×8 m、高 26 m，是最高的体量；小塔向内移，让它吞住 2.4–2.6 m 厚的墙，这正是 v2 里 outer-n 处缝隙的原因。
- **执行**（全部在 leehowpc）：
  - `cargo test -p agf-assets`：arch、ramp、model_library 等用例全部通过。另有 2 个 world 用例失败，在 p9 基线上就失败，不是本道引入的。
  - `agf arch site`：生成 3 个地形印记。
  - needs：79 种件；`arch-kit`（Blender 4.5.17）；assemble：181 个道具。
  - `agf arch lint --world rivervale-arch-v3 --kit`：**PASS**。navmesh 可达项 not_run，归 NAV。
  - v3 整座渲染：scene-gate 以 `GPU_DEVICE_LOST` 失败（79 个模型各自解码 4K 共享贴图）。修复：ModelLibrary 共享图像解码缓存，渲染器按 Arc 指针去重 GPU 贴图；v3 帧没有重渲，直接被 v4 取代（下一条）。
- **剩余**：
  - 风化遮罩要等 LIGHT-2 的着色器；墙台上的植被还没做。
  - 石材的 FFT 测得砌层 0.5 m，目测 0.375 m；砌缝/石面明度比按位移图量出 0.995，Fab 位移图的低处不一定是砌缝，这个量法要换。
  - 石材贴图 4K 在 1.5 m 平铺下是 2731 px/m，偏重；需要和 BLENDER-A 定同一石材与尺度。
  - ROCK 的崖面、GROUND 的草甸与路面、新天空要合进同一帧，才算概念图 v4。
  - NAV 消费 `rge-arch-nav/0.1`；RAPIER 读 `props[].hulls`。

## 2026-11-25 · BLENDER-ARCH 按方案出建筑：方案格式、结构检查、参数化套件（首个证据）

- **任务**：所有者评 v3 城堡“像乱七八糟打出来的”，墙很怪。改成专业顺序：先方案、白模，再用共享尺寸拼接的套件和少数共享材质；装配留在引擎，Blender 只出件。
- **诊断（实测）**：
  - v3 英雄镜头里的程序化幕墙：垛高 1.8 m 内约 4 层，即约 0.45 m/层（方案墙段投影到 hero_castle 相机，外墙 w4 在 51 m 处约 0.025 m/px，砌层约 18 px），石块长约 1.1 m；逐块几何上又叠一张 2 m 平铺的整墙砌石贴图，读成“砖”。协调者估的“约 1 m 高”实测是石块长度，砌层约 0.45 m。
  - 塔林：27 座塔、27 段墙（WORLD-RESEARCH 实测 10 座重叠、17 座间隙 < 2 m），塔是同两个 Tripo 网格按 0.33–0.69 缩放。
- **实现**：
  - 方案 `rge-arch-plan/0.1`（schema + `agf_assets::arch_plan`）：院、幕墙折线、塔（圆/方/D，外凸、高出游道、屋顶）、门与道路、建筑、开口、墙截面（墙高厚、垛墙、勒脚、石带、叠涩、基础、脚手架孔、箭孔间隔、磨损）、木栅（柱径、柱距、削尖、横档、随机）。`agf arch resolve` 从世界地面取样。
  - 结构检查 `agf arch lint`（`arch_lint`、`arch_kit::lint_kit`、`arch_nav`）：闭合、塔在墙线上、转角与长段有塔、塔身间隙 ≥ 6 m、塔半径档位、门在路上、建筑在院内贴墙不重叠、人体尺度、游道连续可达、主堡在高点、接缝、纹素密度一致、落地、从道路可达（连接图；导航网格可达归 NAV，记 not_run）。缺输入一律 not_run。
  - 引擎装配（`arch_kit`）：`--needs` 件清单，1 m 网格 8/4/2/1 m 墙模块，墙件从地面线起（半米档），下面接基础件；塔为基础 + 基座 + 4/2/1/0.5 m 塔身段 + 塔顶 + 屋顶；不缩放。输出世界 `props[]`（新增 `y_m`、`hulls`）。`AGF_MODULE_LIBRARY` 可写路径列表；导入器接受 `_` 自定义属性（gltf `extras` 特性）。
  - 导航与碰撞（交互合同 §10.8、RAPIER）：`rge-arch-nav/0.1`（游道、塔顶、院、道路；楼梯、门、城门可开关）；每件 `walkable`、`hulls`（盒/圆柱/圆锥）与 `_col.glb`。
  - Blender 任务 `arch-kit`（`jobs/arch-kit.py` + `jobs/lib_arch.py`，GPL）：按清单出件，LOD0–2、碰撞代理、`_MASKS`，共享材质按方案世界尺寸投影。
  - 方案：`examples/arch/evidence-run.arch.json`（首个证据）与 `examples/arch/rivervale-castle.arch.json`（按概念图与 BLENDER-C 的 concept_castle 相机：外院 7 塔、内院 4 塔、外门在进场路上、内门、大厅贴外东墙、主堡在内院、门前木栅）。
- **执行**：
  - 本机 `cargo test -p agf-assets arch_`：9 项通过（单 crate）。
  - leehowpc：`agf arch assemble --needs`（13 种件）；`agf blender arch-kit`（Blender 4.5.17，CPU）；`agf arch lint --world rivervale --kit`：**PASS**（最坏缝隙 -0.164 m 即无缝、最深嵌入 1.49 m；纹素密度石材 293 px/m（p5 283）、修边 512、石板 682；落地：最高件底在地面下 2.06 m）。城堡方案在真实地面上 lint **PASS**（14 个可走面从道路可达，30 条连接）；首次运行抓到外墙北段 1.75 m 游道落差无塔无楼梯，已在方案里加楼梯。
  - 引擎证据（scene-gate，DX12 RTX 5080，LIGHT-1 光照，相机 `arch_evidence`）：`docs/research/renders/blender-arch/evidence-v2-sheet.jpg`（概念图裁切 | 新套件 v2 | v1 | 同帧现有墙）。v1（4 m 平铺 medieval_wall_02、平板墙、灰泥压顶）经协调者 QA 否决；v2 改为 castle_wall_slates 7 m 平铺（目测砌层约 0.3 m、石块 0.3–0.7 m；FFT 主频给出 0.875 m，是低频带的假峰，不采用）、叠涩垛墙、1.5×1.0 m 垛、0.5 m 垛口、隔一垛一个箭孔、脚手架孔、垛顶磨损、勒脚与琢石石带。
  - 木栅模块转台图、套件与 modular_fort_01 参考件对照：`palisade-turntable.jpg`、`qa-kit-vs-modular-fort.jpg`。
  - 首次引擎渲染里新件全部没加载：gltf crate 不认 `_MASKS` 属性名。已开 `extras` 特性并加导入测试。
- **剩余**：
  - 风化目前只有引擎的世界空间表面风化（污渍、苔藓、雨痕在 v2 里很弱）；引擎还不读 `_MASKS`（W3）。屋顶石板远看偏光滑。
  - 门楼、主堡、大厅还没有件类型（`pending` 列出）；城堡方案还没在世界里替换 compound；门前木栅只出了样件。
  - 石材世界尺寸需和 BLENDER-A 统一（本道 castle_wall_slates 7 m；BLENDER-A 用 medieval_wall_02 3.5 m）；修边用 medieval_wall_01。
  - 每件 GLB 各嵌一份贴图，需要库级共享。
  - 导航网格可达等 NAV（claude/tactical-nav）消费 `rge-arch-nav/0.1`；物理用 `props[].hulls` 等 RAPIER 接入。
- **下一步**：门楼/主堡/大厅件；把城堡方案装进世界替换 compound；风化遮罩接入着色（与 P-9c 商定）。

## 2026-11-25 · P-9b 城堡概念图对照 v3（接手 P-9）

**任务**：让可玩世界向概念图 concept-v2 靠拢：前景缓坡草地与进场路、灰白石灰岩崖面、木栅栏与木门楼、风车、左上框景阔叶树、远景城堡、鸟群；合并 P-14 森林与 LIGHT-1 光照；生成栅栏模块接入；交接出生点给 P-13。全部做成数据驱动的通用能力。

**实现状态**：
- 地形：`relief[].ramp`（坡道/鞍部，折线剖面，`half_width_m`、`shoulder_m`、单侧 `shoulder_left_m`/`shoulder_right_m`、`fill|cut|both`），在所有抬升与崖体之后作用（`world::apply_relief`）。rivervale 用它把观者草地接到木门（鞍部西侧陡降，崖与谷在左）。去掉了把观者挖进坑里的 `south-meadow`。
- 群落方案：`approach.gate_toward_m`（外门朝向）与 `approach.via_m`（蜿蜒进场路），路从观者脚下进画面，绕到东侧外门。
- 道路带：三角形绕向朝下导致双面着色翻转、接近全黑，已改为朝上；切线沿 u；横截面取中心差分，不再在弯处折叠。单测 `ribbon_tests`。
- 崖面：`cliff_dressing.slope` 坡度规则在陡面放 Tripo 崖石（按高度缩放、朝下坡、外推、坐最低地面，外院与路带留空）。
- 材质家族：库掩膜（G-IMPORT `material_families`）按家族统计与保护；`target_srgb`（暖白石灰岩 0.66/0.61/0.52、木 0.42/0.34/0.25）；`delight` 去烘焙光；`albedo_band` 逐模块报 lint 带通过与否；套件着色 Lab 色域钳制 + 通道增益比 ≤ 1.2（偏紫的根因是逐通道独立增益）；木门进 `castle_timber`；风车经 `world_members` 进石材家族。aged 系列的家族掩膜用 `examples/families/rivervale-castle-aged.families.json` 的 `only` 固定后重打标。
- 生成栅栏：主人生成的两个 Tripo 模块按 aged 管线导入（`tripo_castle_aged_palisade_segment`、`tripo_castle_aged_palisade_gate_post`，generated 来源、Tripo 条款），跑了正面检测（置信度 0.04，栅栏不是建筑）、家族打标与反照率 lint；`modules.palisade_segment|palisade_gate_post` 沿方案栅栏线重叠摆放，门柱夹住木门。程序化占位仍作回退。
- 镜头框景物：`cameras[].frame_dressing[]`（`frame_x`、`distance_m`，模型或树种；树走项目资产策略，可得扫描阔叶树），在走廊与 clearings 之后放置。
- 落地检查：所有世界的 props、风车、框景物、群落库模块与整体模型，结果在 `stats.grounding`；props、风车、框景物、整体模型改为坐在足迹最低地面（远景城堡不再悬空）。
- 季节：`trees.season` + `trees.season_variants`，rivervale 设 summer（秋色树种解析为 summer-oak），不改树种表。
- 合并：P-14 森林（森林在 compounds、clearings、走廊、props、框景物、风车之后构建；`LoadOptions.max_texture_px` 语义修复）；LIGHT-1（光照 rig、补光、测光曝光、色调趾部）。castle 的 `stone_grade` 去掉，改由家族 `target_srgb` 承担（grade 原来也乘到岩石、路和木构上）；`light_rig.approach` 跟随新视角。
- 出生点交接 P-13：`examples/play/rivervale-castle-concept.spawn.json`（hero.spawn [60, 57]，yaw -163.2°，朝主堡；yaw 约定待 P-13 对照其控制器确认）。

**执行记录**：
- v3 渲染：leehowpc（DX12，RTX 5080），`scene-gate --only hero_castle,castle_topology --size 2560x1440`，lpc-run.json `evidence=true`（含 lpc-stamp 构建戳）。证据在 `docs/research/renders/p9-castle/concept-v3-lpc/`，对照表 `concept-match-v3-sheet.jpg`。
- 元素 IoU / 可见比例（CPU 代理，leehowpc，`--no-gpu`）：castle 0.37/0.61、keep 0.39/0.41、cliff 0.18/0.15、gatehouse 0.23/0.54、palisade 0/0、windmill 0.67/0.78、road 0.20/0.48、framing_tree 0.68/0.85、far_castle 0/0.01、birds 0.05/0.29、boulders 0.38/0.86。
- 亮度（tools/lighting_stats.py）：帧中位 0.127（概念 0.111）、p5 0.003（0.009）、城堡中位 0.13、对比 6.3（8.5）、天空 p99 0.35（0.82）、地面饱和度 0.63（0.37）。
- 材质家族：石材模块 ΔE 18–22 → 0.9–1.1，反照率中位线性亮度 0.14–0.18 → 0.31–0.33（lint 带 0.30–0.50 通过）；木构 ΔE 6–9 → 0.3–0.5，0.08–0.09 → 0.10–0.11（带 0.08–0.25 通过）；风车 ΔE 19.7 → 1.0；套件 61 件 ΔE 中位 17.9 → 13.5，增益比 ≤ 1.2，不再偏紫。
- 落地检查：49 件中 31 件失败（多为崖边塔模块悬空 5–17 m，远景城堡埋 27 m）。
- 单测：amax 上 agf-assets 128 过、2 败（rivervale 现有 clouds，云相关断言是旧前提，非本次引入）；agf-client 42 过、3 败（ribbon 测试已改正；`rivervale_exports_building_anchors_for_wall_props` 村屋数 6≠5 与 agent_session 为既有）。之后新增的 ramp / 色域 / de-light 单测因 leehowpc 队列与脚本故障 not_run。

**剩余阻断**：地面仍是橙色土与稀疏草（来源未定位：不是 terrain:grass 分级）；风车读作塔、叶片侧对；城堡太近太宽、崖面被鞍部挡住（坡度规则只放了 2 块岩石）；栅栏不在画面；远景城堡不在画面；鸟群偏小；套件墙仍像砖；崖边塔悬空；天空高光偏低（LIGHT-1）。Metal 渲染由协调方的里程碑批次做。

**下一步**：机位后退并抬高、栅栏线与崖面入镜；地面层分级做成数据并定位橙色来源；风车朝向按叶片法线求；塔模块坐落按崖边规则。

## 2026-11-25 · L-1 play 窗口画面与离线不一致（1× MSAA 叶片 cutout 失效）

**任务**：owner 反馈 `agf play` 画面发黑、有块状损坏（草地和树冠上有藏青色方块，树冠出现白色穹顶，塔边有白/紫色块），离线渲染没有这些问题。

**实现状态**：
- 根因：`model.wgsl` foliage 片元的旧顺序是 背面 discard → LOD 交叉淡化 discard → `fwidth` → cutout discard。在 Metal 1×（无 A2C，即 `play` 预设）下，最后这个 cutout discard 没有生效，叶卡和草卡的透明 texel 被画了出来。4× 走 A2C 覆盖率，所以看不出来。修复办法是先算导数并做 cutout，再做其余 discard；`impostor.wgsl` 按同样顺序调整。这与 Bevy PBR 采样 base color 后立即 alpha_discard 的做法一致，没有移植代码。
- 定位过程：问题在离屏 scene-gate 中同样复现（与窗口、交换链、sRGB 无关）。触发条件是 `--samples 1`，TAAU 不是原因。逐个关闭云、水、prepass/GTAO、阴影、post、IBL 后问题依然存在；Metal API 校验无报错；把 cutout 提前后问题消失；分支着色调试排除了 override 和 hash seed 两种可能。
- `play/bench.rs`：报告新增 `capture_cameras` 字段（每张截图对应的相机 eye/target/fov），用于在离线环境按同一相机重渲（改动很小，属于 P-13 的文件）。
- 新增 GPU 测试 `crates/agf-render/tests/cutout_parity_gpu.rs`：20 棵树组成的林子，realism 全开，对比 1× 与 4× 的覆盖率和叶色占比。

**执行记录**：
- `cargo test --release -p agf-render --features gpu-tests --test cutout_parity_gpu`：修复前失败（叶色占比 1× 0.89 / 4× 1.00），修复后通过（1.00 / 1.00，交叉淡化时 0.99 / 1.00）；`impostor_gpu`、`realism_gpu` 均通过。
- 证据与数值：`docs/research/renders/l1-look/README.md`。hero_castle 在 play 设置下，块状像素 5.88% → 1.43%（4× 参考值 1.47%），白色像素 0.122% → 0.016%。
- not_run：真实窗口截图与 play 帧时间。原因是 owner 在机器前（HID idle < 1 s），按规定不开可见窗口。

**剩余阻断**：castle_road 机位下塔两侧的树冠在 1× 时仍有亮蓝色块和灰色点状外壳，4× 没有，正在排查。静止相机下 TAAU 帧间差均值约 2/255，1–1.9% 的像素每帧变化超过 16 级，属于残留闪烁。play 的电影镜头没有应用相机 LUT 和 exposure_bias（已移交 LIGHT-1）。

**下一步**：修复塔边树冠的 1× 问题；owner 空闲时补做真实窗口对比截图与帧时间。

## 2026-11-25 · P-10 蒙皮生成角色与程序化生物动作

**任务**：Tripo 生成的蒙皮角色（wyvern 56 joints / 85k 顶点、Mixamo fighter 65 joints）走生成资产导入路径时保留 skin 和 clip；按资产存放骨架映射；做数据驱动的程序化飞行和飞行状态机、路径跟随、clip 混合与 root motion、控制器移动、look-at、挂点附件；渲染侧加蒙皮运动矢量；补测试和证据。

**实现状态**：
- agf-assets：`skinned_glb.rs`（`normalize_glb` 遇到带骨骼的文件走包装节点归一化；贴图上限；`merge_clips`；`skin_report`）；`model.rs` 新增 `max_texture_px`（上限 8192，超出时降采样，不再拒绝）；库清单 `max_texture_px` / `sockets` / `grip` / `anchors`；`lod.rs` 支持蒙皮 LOD；`actor_rig.rs`（读 motion 数据加载 actor、附件）。
- agf-core：`animation.rs`（`Pose`/`Trs`/`PoseDriver`，`Rig::pose/world/palette_of`，节点名）；`skeleton.rs`（`agf-skeleton-map/0.1` 与 auto-mapper）；`flight.rs`（飞行、状态机、脚部 IK、`wing_phase`）；`path_follow.rs`；`clip_mix.rs`；`locomotion.rs`（`set_locomotion`、`set_action`）；`look_at.rs`；`attach.rs`（挂点、握点、锚点）；`actor_motion.rs`（`MotionDesc`、`ActorMotion`）；`synthetic_rig.rs`。
- agf-render：`motion.rs` / `motion.wgsl`（蒙皮运动矢量，接入 temporal resolve），`models.rs` 加上一帧 palette，`lib.rs` 加上一帧对象变换、`motion_vectors`、`capture_motion`。
- 数据：`assets/rigs/`（两份已复审的骨架映射、fighter 挂点及其 spec、Tripo 道具握点）、`assets/motion/`（wyvern 飞行参数、循环 routine）；schemas：`agf-skeleton-map-v0.1`、`agf-sockets-v0.1`（含 grips）、`agf-actor-motion-v0.1`。
- 工具：`crates/agf-client/examples/anim_studio.rs`（automap、flap、walk、sockets、motion、states、loco、cost）。

**执行记录**：
- CPU：`cargo test -p agf-core -p agf-assets` 全部通过，新增内容包括：skin 在归一化后保留（joint 数、权重和、inverse bind、clip，Tripo 实际文件见 ignored 测试，release 下已跑通过）、贴图上限、Z 轴朝上的源、跨文件合并 clip、蒙皮 LOD 保留权重、附件在 LOD 切换后不变、auto-mapper（合成的有翼骨架、改名后结果不变、双足）、飞行确定性（任意求值顺序逐位相同）、翼尖轨迹包络与上拍收翼、滑翔时锁翼、头部稳定、尾部弹簧稳定与静止、路径弧长、协调转弯倾斜、状态机循环 41 个周期无漂移、接缝与各状态切换连续、栖息脚接地（1× 与 6× 缩放）、上拍顶点的选取、移动速率随速度变化且保持原地、单次动作、look-at 限位与平滑、挂点跟随动画骨骼、未知骨骼报错清楚。
- GPU：`tests/skinned_motion_gpu.rs` 通过，运动部分 v = −0.062，静止部分为 0，同一时间重绘为 0。
- 证据：`docs/research/renders/p10-anim/`，包括扇翅（侧视、3/4、倾斜扇翅、倾斜滑翔、MP4）、骨架叠加、运动矢量调试图、fighter idle→walk（root motion 已提取）、手持剑盾戴盔与收剑背盾、脚滑曲线、各飞行状态 strip、栖息网格对比、移动 strip。
- 成本：2560×1440，wyvern 开启蒙皮与关闭时的帧时差在噪声内（6.34 / 6.31 ms，复测 5.92 / 6.00 ms），CPU pose+palette 0.006 ms（`p10-cost.json`；与其他 agent 共用 GPU，为上限值）。
- 脚滑（walk，原地播放加 actor 按 clip 速度移动）：着地时右脚平均 0.10 m/s，左脚 0.35 m/s（walk 速度 1.20 m/s）；不做 root motion 处理时 clip 循环接缝处有 171 m/s 的跳变。

**剩余阻断**：见需求记录中的“P-10 交接”。

**下一步**：P-4 / P-13 按 `ActorMotion` 接入；栖息网格变体按对比结果决定；turn 动画与原地转身。

## 2026-11-25 · ATMOS 物理天空：Hillaire 2020 LUT（移植 Bevy v0.19.1）

**任务**：天空发灰（英雄镜头天空饱和度 0.079 对概念图 0.13、天空 p99 0.44 对 0.82）。把 Bevy 的大气 LUT（透射率、多次散射、天空视图、空气透视体）移植进渲染器，让天空、太阳、云的光照与雾取自同一个大气；介质是世界数据；单位沿用 LIGHT-1/LIGHT-2（太阳 lux、天空 nits、引擎值 = /10000）。分支 `claude/realism-2-atmos`（基于 `claude/realism-2-light` 41b8ce8，另 cherry-pick 了 `claude/lpc-stamp` 9c9a8c5）。

**实现状态**（docs/08 §8.3o、ADR-037（合并时由 ADR-033 改号）、`THIRD_PARTY.md`）：
- `agf-render/src/atmosphere.{rs,wgsl}`：四个计算通道（透射率 256×128、多次散射 32×32 仅在介质变化时重算；天空视图 400×200、空气透视体 32³ 每帧），CPU 镜像（`AtmosphereScattering::{optical_depth, transmittance, sun}`）。
- 太阳：相机处透射率给出太阳颜色与地面照度（`lighting.sun.w`、`sun_color`）；rig 的 lux 缺省按“地面”解释，大气层顶照度由透射率反推（`sun_illuminance_at: space` 可改）。
- 天空：`eval_sky_cov` 用天空视图表 + 物理日盘（上限 2000 引擎单位）；手绘积云/远山的天顶、地平、受光色取大气值；IBL（SH9 补光、反射、云的环境光）随之来自同一张表。
- 空气透视：光照组绑定 19 的空气透视体（内散射）+ 闭式透射率，替代闭式 `aerial_perspective`；云在平均距离上走同一函数。
- 雾：高度雾颜色 = SH9 各向同性份额 + 太阳 HG 前向散射；户外远景雾取天空视图表地平线色。
- 数据：`atmosphere.scattering`（schema、`ScatteringDesc`、校验、`scattering_from_desc`），缺省地球；rivervale 开启并把原来的谷地霾写成 Mie（0.03/km 散射、0.003/km 吸收、标高 1.5 km）。`gate.json` 的 `light.atmosphere` 记录透射率、太阳色温、层顶/地面照度。
- 移植时修正的问题：Bevy 0.19 的步进 `dt = t_i - t_{i-1}` 把采样点放在其代表区间的远端，指数介质的光学深度偏低（40 步时 Rayleigh 约 -15 %、Mie 约 -70 %）；GPU 测试首轮因此失败（天顶光学深度 0.054 对 0.063），改为整段中点采样后通过。

**执行记录**（leehowpc RTX 5080 DX12，`lpc-run.json` evidence=true；证据 `docs/research/renders/atmos/`）：
- 单测 `cargo test -p agf-render --lib`：51 通过，含 `atmosphere::tests` 四项（天顶对闭式解、地平对 Chapman 函数、地平以下为零与太阳参照、uv 映射）与 WGSL 校验。
- GPU `atmosphere_gpu`：透射率表对 CPU 镜像，天顶光学深度 0.0619/0.1436/0.2754 对 0.0627/0.1449/0.2769（≤1.3 %），地平 2.2645/4.6901/9.9522 对 2.2642/4.6904/9.9514（≤0.01 %）；渲染器的太阳与 CPU 一致；4 km 外暗盒抬亮并偏蓝、对比下降；关闭时（非缺省介质参数）逐字节等于缺省。
- 英雄镜头与日落镜头（`examples/scene-gate/rivervale-atmos.cameras.json`，一个进程两台相机）前后对照：`hero_castle-before-after.jpg`、`sunset-before-after.jpg`；指标表 `sky-metrics.md`：

| 量 | 概念图 | 前 | 后·地球介质 | 后·rivervale 霾 |
|---|---|---|---|---|
| 天空饱和度 | 0.129 | 0.078 | 0.107 | 0.100 |
| 天空 p99 | 0.819 | 0.440 | 0.471 | 0.455 |
| 帧中位 | 0.111 | 0.114 | 0.095 | 0.103 |
| key:fill（灰球） | — | 6.53 | 6.83 | 6.92 |

  太阳（hero_castle，37°）：透射率 0.903/0.791/0.638，色温 5353 K，层顶 59 700 lux → 地面 48 000 lux；key:fill 由物理天空自然落在 6–8 带内。日落镜头（4°）：太阳 2617 K，城堡背后的暖色光晕与天空同源。

**门槛（与 CLOUD-LOOK 共用）**：未达到。天空饱和度 0.078 → 0.100（目标约 0.13），天空 p99 0.44 → 0.46（目标约 0.82）。p99 是云顶亮度，云的着色归 CLOUD-LOOK；大气给云的输入（太阳色/照度、SH 环境光、空气透视）已接好。地球介质下饱和度更高（0.107），加回谷地霾后降到 0.100——这是数据上的取舍。

**回归**：所有其他世界不开 `atmosphere.scattering`，关闭路径逐字节不变（GPU 测试断言）；rivervale 光照 lint：灰球曝光、key:fill、阴影下限、帧中位、纯黑占比通过，p5 0.0020 与前相同未过（道路黑楔，P-9）。地球介质版本帧中位 0.095 未过，是去掉霾后远景变暗所致，加霾后恢复。

**未运行**：其他世界（castle-dragon、snow-monastery、skyreach 等）的 scene-gate 前后对照、`agf-render` 其余 GPU 测试套件——按 PC 队列规则未提交，依据是关闭路径逐字节不变的 GPU 断言；Metal/Vulkan 后端；性能（每帧两个计算通道的耗时）未测。`agf-assets world::tests` 两项（skyreach/castle-dragon 断言 rivervale 无云层）在基线即失败。

**下一步**：CLOUD-LOOK 提亮云顶后复测共用门槛；云层高度处的透射率（目前用相机处）；按需给 IBL 以外的半球补光路径也接大气；测帧时成本。

## 2026-11-25 · LIGHT-1 光照设计：灯光 rig、补光、曝光、色调趾部、光照 lint

**任务**：所有者看 P-9 概念对照 v1：“不够亮，黑乎乎的，光线设计有问题，影子也不正常”。把光照做成数据驱动的引擎能力（不是逐场景手调），并给出可复核的度量与 lint。分支 `claude/realism-2-light`（基于 `claude/realism-2-p9`）。

**根因（实测）**：
1. 色调：后处理对比度在显示线性域按 `(x-0.5)·1.08+0.5` 做，低于 0.037 的值全部压成纯黑——v1 有 21.7 % 纯黑像素、p5 = 0。只修这一处（旧太阳不变），纯黑降到 0.5 %、帧中位 0.036 → 0.061。
2. 主光方向：v1 太阳（方位 80°）相对 hero_castle 在 118°，即从城堡背后打来；灰球受光面在画面里 0 个像素（lint 状态 `key_behind_subject`）。
3. 云影：50 % 云量时城堡恰在云影里（CPU 估计太阳可见度 0.25）；关云影 A/B：key:fill 2.3 → 4.3、城堡 p95/p25 3.4 → 5.3。
4. 主光偏弱：天空补光固定时 26000 lux 的太阳只有约 4:1 的 key:fill。
5. 反照率：Tripo 年代版城堡石材族线性中位 0.17–0.24（区间 0.30–0.50），木材族 0.04–0.065 且 17–36 % 纹素低于 0.03。
6. 探针 GI 开启时阴影面补光减半（key:fill 6.5 → 14、纯黑 1.2 % → 9 %），rivervale 维持 GI 关闭（交 GI 负责方）。
7. 底部中间的黑楔是道路带（`rivervale-castle/road`）本身发黑，不是阴影（裁切图 `light1/shadows/ground-wedge.jpg`：楔上的草正常受光，边界跟道路带几何走）；P-9 在修。

**实现状态**（docs/08 §8.3l、docs/09 §7.5、ADR-031、`THIRD_PARTY.md`）：
- 灯光 rig：`agf_assets::light_rig`（`solve`/`describe`、色温↔线性 RGB），世界 `sky.light_rig`（`camera` 或 `approach`）与相机 `light_rig`；`key_illuminance_lux`、`key_cct_k`、`key_to_fill`、`subject_in_sun`（沿风向平移云场直到主体及周围在阳光里，`CloudLayer::field_offset_m`）。
- 补光：体积云开启时天空 IBL 按云层覆盖率烘焙积云（漫反射 SH 与反射看到同云量天空）；叶卡透射阴影下限 0.25、冠层环境光下限 0.3。
- 曝光：`render.auto_exposure.target_display`（显示线性目标，经 `tone.rs` CPU 镜像求反得 key）、`low/high_fraction` 0.45/0.55 按帧中位测光、`incident_window_ev` 夹在 rig 入射曝光 ±0.25 档；适应曲线移植 Bevy 的 EV 域线性+指数（MIT/Apache-2.0）。曝光与调色统一走 `agf-client/src/shot_look.rs`。
- 色调：对比度改为绕 0.18 的幂曲线（`post.wgsl grade_contrast` ↔ `tone.rs`），不压黑、不提前削顶。**改动了共享色调代码，需告知 L-1。**
- 校准与 lint：`agf scene-gate --calibrate on|all`（灰/白/铬球，后处理校准探针输出色调映射前的线性值；灰球曝光、key:fill、阴影下限、主光/补光色温、云下太阳可见度、帧中位/p5/纯黑；`key_behind_subject` 判失败）；阈值数据 `examples/lighting/daylight.lint.json`。
- 反照率 lint：`tools/albedo_lint.py`（按材质族掩码统计，区间 `examples/lighting/albedo-bands.json`），结果 `docs/research/renders/light1/albedo-lint-tripo.json`；rivervale 城堡 `stone_grade` 提到等效 ×1.5（数据层修正，不改贴图）。
- 度量工具：`tools/lighting_stats.py`（帧中位/p5/纯黑、城堡 p95/p25、天空 p99 与饱和度、地面）。
- rivervale 数据：`sky.light_rig`（进路 [44,28]→[38.5,3.9]，主光左前 45°、仰角 37°、5200 K、48000 lux、subject_in_sun、key:fill 6–8）与 `render.auto_exposure`（target 0.115）。

**执行记录**（amax RTX 3090 Vulkan，2560×1440，4×MSAA；证据 `docs/research/renders/light1/`）：

线性亮度（Rec.709 Y，sRGB 解码），`tools/lighting_stats.py`；概念图区域见 `p9-castle/concept-regions.json`，渲染图区域用构图类别图。amax Vulkan，2560×1440。

| 量 | 概念图 | v1（前） | 仅趾部修复 | 后（rig+曝光+补光） |
|---|---|---|---|---|
| 帧中位 | 0.1110 | 0.0356 | 0.0608 | 0.1145 |
| 帧均值 | 0.1931 | 0.1030 | 0.1239 | 0.1390 |
| p5 | 0.0090 | 0.0000 | 0.0032 | 0.0020 |
| 纯黑占比 (<0.0005) | 0.0004 | 0.2173 | 0.0050 | 0.0099 |
| 城堡中位 | 0.1030 | 0.0224 | 0.0488 | 0.1487 |
| 城堡 p95/p25 | 8.5087 | 16.3877 | 3.8013 | 6.7965 |
| 天空高光 p99 | 0.8190 | 0.4874 | 0.5093 | 0.4368 |
| 天空饱和度 (sRGB HSV 中位) | 0.1294 | 0.0347 | 0.0325 | 0.0786 |
| 地面中位 | 0.0713 | 0.0536 | 0.0785 | 0.1321 |
| 地面饱和度 | 0.3706 | 0.8431 | 0.5109 | 0.6087 |

灰球（hero_castle，后）：受光 0.194（+0.10 EV）、背光 0.030、key:fill 6.5、主光 5571 K、补光 6692 K（偏蓝）。lint：灰球曝光/key:fill/阴影下限/帧中位通过；p5 0.0020 与纯黑 1.0 % 未过（左侧针叶树冠内部与道路带黑楔）。
进路视角 play_road（Metal M1 Max）：主光 44°、key:fill 6.4、灰球 +0.26 EV；帧中位 0.031 未过——画面大半是发黑的道路带，修好前不可判。castle_road（Metal）：主光 5°、key:fill 7.4、灰球 −0.26 EV、帧中位 0.151（略高于 0.13）。
单测（Mac 与 amax 均通过）：`tone`（对比曲线端点/支点/单调不压黑、趾部、求反）、`light_rig`（正面/侧面约定、往返、v1 背光、色温往返、解析）、`lighting_lint`（数据、帧统计、球检查、摆放）、`shot_look`（显示目标、入射夹持）。

**剩余阻断与未运行**：
- Metal 英雄镜头前后对照两次因 `Wait timed out`（10 s 提交等待，Mac GPU 被其他作业占满）失败，按新机器规则停止；Metal 只有 play 视角。前后对照为 amax Vulkan。
- GPU 测试：`clouds_gpu` 3 项失败（覆盖率 0.23 vs 0.5、条纹比 1.84、云海 0.196）——未与基线对比，可能与云 IBL/色调改动有关，也可能是 cloud-look 已知的条纹问题；`temporal_gpu`（改了平滑步长断言并写明理由）、`realism_gpu`、`outdoor_world_gpu` 因 cargo 在第一个失败目标处停止而 not_run。待 leehowpc 通道上与 p9 基线成对重跑。
- `agf-assets world::tests` 两项、`agf-client rivervale_exports_building_anchors_for_wall_props` 在 p9 基线即失败（rivervale 已有云层、村舍锚点 6 个），非本分支引入。
- 天空高光 p99 0.44（目标 0.6–0.75）：天空与云随主光同比缩放后曝光抵消（r8 实验已回退），提亮云顶属云外观（ag/cloud-look）。
- play 窗口路径（p13）尚未接 `shot_look`：电影机位应调用 `shot_look::grade_for` 与 `exposure_for_view`，玩家机位用 `grade_for(None)`。
- 阴影：英雄镜头城堡在第 4 级联（约 44–150 m，纹素约 0.17 m，法线偏移约 0.27 m），大形体投影正确、垛口等小细节偏软，150 m 外无级联阴影；未见 acne；木桶落地接触阴影弱。PCSS/接触阴影按新优先级另行处理。

**下一步**：按所有者新顺序：Filament 物理光照单位（太阳 lux、天空 nits、EV100 曝光）→ Bevy 曝光/色调/环境光 → Bevy CSM + PCF/PCSS 与屏幕空间接触阴影（Bend Studio 参考，先核许可）；在 leehowpc 通道上成对重跑 GPU 测试；拿到 Cycles 真值后对齐亮度表。

## 2026-11-25 · P-9 城堡重设计与镜头构图（P-7c）

**任务**：所有者要求“城堡设计的好看一点”，并提出“先用 agent 设计结构然后 codex 出图”。参考构图是第三方渲染图，只作质量与构图标杆，不进 git。范围：
- 群落方案数据格式；
- Codex 风格表与英雄模块参考图（Tripo 由另一个 worker 生成）；
- 构图检查与相机搜索；
- 鸟群；
- 套件扩展与按方案装配；
- 风化融合（接手 D-1）；
- 重新取景 hero_castle。

**实现状态**：
- `rge-compound/0.1`（ADR-029，docs/04 §11.3c）：
  - 选址：山脊轴与崖侧，崖体地形印记 `relief[].crag`；
  - 院墙沿等高线，轮廓保留内凹角；
  - 台地逐级；塔的高度与屋型多样；主堡贴崖并带楼梯塔、挑台塔与前置低楼；大厅沿山脊；
  - 道路绕开建筑，外围有栅栏；
  - 轮廓规则全部写成数据，逐条报告实测值，包括从世界相机做的透视天际线；
  - `agf compound plan|check`，附带俯视图、立面图和相机视角轮廓图；
  - 世界文件用 `compounds[]` 装配；`modules` 与 `whole_model` 接生成模块；`stone_grade`、`replaces`；顶层有 `relief[]`、`windmills[]`。
- 构图检查（ADR-029，docs/08 §8.3k）：
  - 相机 `composition` 字段；
  - GPU 路径：预通道深度 + 分类重画；
  - CPU 代理：`agf shot lint|search`，相机搜索按罚分排序。
- 鸟群：`agf-core::flock`（固定步长 boids），三种翼位共享网格实例绘制，数据在 `wildlife.flocks[]`。
- 风化（ADR-030）：
  - 合并 D-1（PR #4）；位与绑定按 §8.3i 解决；
  - 新增 `weathering.growth`：北向苔藓、雨痕、大尺度起伏；
  - 贴花图片移到包目录，未安装时贴花记为 not_run。
- 套件：
  - `form.door` 可关；
  - 城堡套件的主屋顶改为石板瓦；
  - 墙段按墙顶台阶切块，并埋到最低地面。
- Codex：两套风格表（干净版与年代版），8 个英雄模块参考，以及整城概念图 concept-v2。Tripo worker 已据此生成模块，经 `AGF_MODULE_LIBRARY` 接入。

**执行记录**：见 `docs/research/renders/p9-castle/critique.md`，其中有前后对比、构图数值、评分与帧时。单测：
- `compound`（确定性、规则跨 12 个种子成立、墙贴地、违规能被抓、Schema 往返、轮廓指标、主堡附属体量、崖体印记）；
- `composition`（合成帧数值、罚分、亮度、id 匹配）；
- `crag_tests`；
- `flock`；
- `wildlife`；
- `world_builder` 锚点测试已更新。

**剩余阻断**：见 world-requirements 的“P-9 交接”。

**下一步**：同上。
## 2026-11-25 · P-4 体积云、景深、展示场景与龙的循环例程

**任务**：核心票 P-4：数据驱动的体积云层（云海之上 / 之中 / 之下都成立）、性能路径（降分辨率步进、时间累积、深度感知上采样）、云阴影、展示世界（skyreach、龙）、相机与序列工具；范围随后扩大到旗舰镜头 `hero_dragon`（长焦景深、生物材质特性、`actors[]`）、城堡世界里循环的龙例程（供 P-13 可玩演示）与相机预设。

**实现状态**：
- agf-render：`cloud_noise.rs`（CPU 确定可平铺噪声）、`clouds.rs/.wgsl`（球壳步进、锥形光线步进、多八度多次散射向各向同性过渡、双瓣 HG、Beer-powder、天空 SH 环境、空气透视、云距离重投影累积、最近深度回退的上采样、云阴影图、演员包围球投影、近相机密度淡入、调试视图、质量档位）、`dof.rs/.wgsl`（薄透镜 CoC、半分辨率聚集）、材质表面扩展（`MaterialGpu` 112 字节）、限临边昏暗的小日盘、CPU 端 naga 着色器校验单测。光照组 binding 12 = 云阴影图（11 是 GI），GI 探针追踪也看得到云阴影；消融位 512 = 云、1024 = 景深。
- agf-core：`routine.rs`（`agf-routine/0.1`）；agf-assets：`world_cinematic.rs`（`clouds`、`actors[]`、`camera_paths[]`、相机挂接）、世界文件 `extends/append`、相机镜头字段、远景环山体包络与侵蚀（移植自 ag/d6）；agf-client：`actors.rs`（接 P-10 的 `motion/attach`，例程生成运动状态）、`cinematic.rs`（`agf capture`）、scene-gate `--clouds` 叠加与 rig 相机。
- 数据：`skyreach.world.json`、`castle-dragon.world.json`（继承 rivervale）+ `castle-dragon.routine.json`（94 s）、`examples/clouds/fair-weather-cumulus.clouds.json`。默认世界（rivervale、雪山寺院、minimal）不变。

**执行记录**：
- CPU：`cargo test --locked --workspace` 全部通过（含云噪声确定性 / 平铺 / 覆盖率均衡 / 蓝噪声、景深薄透镜、例程连续与坡度、Catmull-Rom、世界继承、castle-dragon 例程的周期 / 栖息时长 / 入云高度 / 低空掠过、着色器 naga 校验）。
- GPU（经 GPU 锁）：skyreach r1–r3、castle-dragon 静帧与 87 s 追拍循环（960×540、12 fps，ffmpeg 编码）。skyreach 1440p 整帧中位数 13.3 ms（共用 GPU，云边际在噪声里，待安静窗口）。GPU 测试与 r4 见下一条记录。
- not_run：安静窗口下的云成本（≤ 3 ms 未证实）；1440p 终版 MP4；P-9 新城堡替换。

**剩余阻断**：P-10 的 perch / takeoff / land 姿态在 wyvern_rig_4k 上把骨骼甩开数十米（已附复现交 P-10），城堡世界暂时强制 `glide`。

**下一步**：r4 云对比度（多次散射八度、环境光）落地后推送；P-13 接入例程与相机预设；amax 渲染通道就绪后改在 amax 出证据。

## 2026-11-25 · P-14 世界尺度森林：一张规则掩膜驱动三层植被（ADR-036，docs/08 §8.3n；合并时由 ADR-029、§8.3l 改号）

- **任务**：“盘子”以外只有绿地；要求整个地形读作大森林（近处真树、中距 impostor、远处地形冠层，三层无缝、同源规则），并有覆盖门禁与证据。
- **实现**：
  - 数据：`agf-world/0.1` 新增 `forest`（群系 / 覆盖噪声 / 排除区 / 分层 / 冠层），schema 与语义校验；无 `forest` 的世界不变。rivervale 加三个群系（谷地阔叶秋林、山地针叶、河岸柳桦），雪山寺院把两条松树散布规则换成两个高山针叶群系。
  - `agf_assets::forest`：规则求值、到水距离变换、RGBA8 掩膜烘焙（近场 + 远景环）、按世界网格单元纯函数摆树（瓦片确定、跨瓦片间距、精确硬排除）。`forest_canopy`：由同一批树 LOD0 的正上方视图盖章合成可平铺冠层瓦片（新 `impostor::top_view`）。
  - 渲染：`TerrainCanopy`（掩膜 + 冠层瓦片绑定，抬高的冠层壳、冠层材质 + 视差 + 透射、林下压暗与落叶层，四叉树盒放宽）；`ForestLayer` impostor 层（瓦片剔除后每个 impostor 网格一次实例化绘制，进预通道与阴影）；`impostor.wgsl` 森林实例抖动淡出与摆动钩子（`impostor_sway`，留给 ag/w1-wind-sway 的风场）。
  - 客户端：`world_forest`（构建掩膜 / 物种 / 冠层，按相机流式瓦片：近层进形状尾部、中层进 `OutdoorScene.forest`）；建筑与障碍物（将来 P-9 的 `clearings` 也走这里）为清空区。
  - 工具：`agf scene-gate --forest-coverage`（裸地占比门禁 + 分类图）、`--forest-ablation`（分层成本与计数）；`TERRAIN_FOREST_DEBUG`、`TERRAIN_SKIP_CANOPY`、`TERRAIN_SKIP_FOREST_IMPOSTORS`。
- **执行记录**（渲染在 amax RTX 3090 / Vulkan，2560×1440 4×MSAA；证据 `docs/research/renders/p14-forest/`）：
  - 单测：`agf-assets` 113 通过 / 2 忽略（含 forest 6 项、forest_canopy 1 项），`agf-render` lib 30 通过（含 naga 校验森林着色器），`world_builder` 8 通过（含三层同源掩膜 / 排除区 / 确定性、无森林世界不变）。
  - 1:19 帧（castle-dragon `dragon_chase`，t = 79 s）前后对比：前（同代码、去掉 `forest` 段）补丁外全是草坡；后为连续森林到山脚。覆盖门禁 `bare_fraction`：dragon_chase 0.032、castle_road 0.017、cloud_top（云隙俯视）0.010；rivervale 返程高视角 0.087、overview_day 0.080、盘子边缘 0.014、地平线 0.027、2 km 高俯视 0.016。
  - 分层成本（rivervale，3 轮 × 60 帧，最好帧边际，RTX 3090）：返程高视角 impostor 层 1.65 ms、冠层 0.50 ms、远处植被合计 2.25 ms（全帧 6.7 ms）；overview_day 1.70 / 0.55 / 2.29 ms；地平线 0.23 / 0.16 / 0.48 ms。impostor 层 18 次绘制、约 7.4–9.9 千可见实例（总 3.3–3.6 万）、阴影实例 0.6–1.3 万。近层在高视角下为 0。
  - 无森林世界：CPU 侧测试保证不出现冠层 / 森林层 / 报告键；像素对比（rivervale 去掉 `forest` 段，hero_castle / hero_lakeside，时间阶段关）改动前后 8 位平均差 0.003 / 0.0003（最大 48 / 10），而改动前二进制自己跑两次也差 0.0012 / 0.0002（最大 25 / 8）——amax 上渲染本身逐次不确定（GI 收敛与阴影），无法给出逐字节证明，差异与自身噪声同量级。
  - 雪山寺院（改后，镜头站位自动清空）：`bare_fraction` monastery-close 0.015、monastery-kit 0.18、valley-wide 0.24、path-walk 0.31（后两者森林群系只占画面 1–8 %，主要是陡于 40° 的岩坡边缘与窄冠松林的地面空隙）。
  - 构建：rivervale 森林 3.5 s（掩膜 1.3 s、物种已缓存时 1.0 s、冠层 0.6 s）。
  - 冠层颜色统计（线性均值）与 impostor 图集同量级（报告 `world.forest.canopy.stats` / `impostor_atlas_stats`）；冠层是正上方视图、图集是侧视多帧，两者不完全相等，画面上交接带看不到台阶。
- **未达成 / 剩余**：
  - 预算：远处植被在 RTX 3090 上已约 2.25 ms，高于“M1 Max ≤ 1.5 ms”；M1 Max 帧时 not_run（P-13 占 GPU 优先，需要所有者给安静窗口）。可降成本的方向：impostor 层只在近两级阴影级联投影、`impostor_m` 650 → 450、impostor 片元走单帧简化着色。所有者已明确先画面后性能，本票未做。
  - 雪山寺院：地形大多是 > 40° 的岩坡，森林只能长在台地上，覆盖门禁见证据目录。
  - amax 上 `pack:vegetation` 未解析（锁文件是 Mac 路径），amax 渲染里的橡树 / 松树是生长规则树；Mac 上会用包里的扫描树。
  - ag/d6-atmosphere（PR #12）的远景环地形部分（扭曲、幂次、山体包络、远景环侵蚀）已由 P-4 并入，本票不重复；它的千米级岩层条带与云部分不在本票范围，未并入。
  - P-9 `clearings[]`：并入后经障碍物清空区自动生效（需要在 P-9 把 clearings 推入 obstacles 的代码放在森林构建之前，或森林直接读 `clearings`）。
  - 证据分支：`claude/realism-2-p14-evidence`（P-4 + P-14 合并，含一处语义合并修正 `LoadOptions.max_texture_px`）、`claude/realism-2-p14-evidence-before`、`claude/realism-2-p14-noforest`，只用于出图，不合并。

## 2026-11-25 · 构建产物卫生（AGENTS.md「Build outputs」）

- **任务**：负责人要求编译产物每次构建后清理，不再越积越多。
- **实现**：AGENTS.md 新增「Build outputs」规则；Mac 启动脚本的 target 回退不再指向 `code2-support/rge/build` 本身，而是 `build/mac-play`；清扫与上限脚本放在仓库外 `code2-support/rge/logs/`（`lpc-hygiene.ps1`、`rge-hygiene.sh`），由构建包装在成功构建后调用。
- **执行记录**：Mac 一次性清理，见 `code2-support/rge/logs/hygiene/`；PC 清扫逻辑用合成 target 自测过，真实构建后的首次运行待队列跑到。
- **剩余**：PC 旧的共享 `E:\rge\target`、`target2` 闲置满一天后由清扫删除。

## 2026-11-25 · ADOPT-SURVEY 采用优先调查与决策表（ADR-034）

- **任务**：通用子系统逐项决定是采用依赖、移植、参考，还是保留自研并对照参考；上游许可以源码树里的许可文件为准。
- **实现状态**：只有文档，没有改代码。
  - docs/07 新增 ADR-034 和 §8：34 行决策表，分光照阴影、天空大气、其他画面项、其余、推迟的性能项五组；另有许可问题清单和前五项。
  - 仓库根新增 `THIRD_PARTY.md`：已采用的 Rust 依赖（锁定版本加许可）、随仓库的字体与 CC0 资产、已移植代码（AgX，许可未核实）、待决项和计划项。
- **执行**：
  - 用 GitHub API 和原文读取核对了约 50 个上游仓库的许可文件，没有克隆任何仓库。
  - 用本机 cargo registry 扫了 `Cargo.lock` 里全部 496 个包的许可字段。
  - 已重建阅读版。没有编译，也没有渲染。
- **剩余阻断**：
  - 现有 AgX 常量的许可来源无法核实（出自 iolite 博文，页脚写 “All rights reserved”），需按 §8 #3 改用 Filament 的 Apache-2.0 实现。
  - `webpki-root-certs`（CDLA-Permissive-2.0）要所有者决定。
  - NVIDIA RTXGI 和当前的 AMD FSR SDK 因许可被排除。
- **下一步**：
  - LIGHT-1：#5 软阴影滤波、#6 Bend 接触阴影、#1 光照单位、#3 AgX。
  - D-6：#10 大气 LUT。
  - A-LIB：#14 meshopt。
  - A-1：合并前决定是否改用 kira。
  - 新开 VFX lane：#13 粒子。

## 2026-11-25 · WARMSTART-DXC：DX12 用 DXC、GI 管线延迟创建、渲染器线程、构建确定性闸门

**落地说明（先读）**：本分支修正了散布物绘制顺序（`ScatterLayer::shapes` 原先按 `Arc` 指针地址排序，每个进程都不同；现按 group/LOD 排名，见提交 “Scatter shapes: stable mesh order”）。**散布物的绘制顺序因此改变**：这个提交前后的证据不做逐像素对比；之后同一提交、同一编译器下两次渲染逐像素相同（见下）。DX12 着色器编译器从 FXC 换成 DXC 也是执行路径变化，FXC 与 DXC 的出图同样不做逐像素对比。

- **任务**：离线作业启动约 150 s，其中渲染器创建在 leehowpc 上约 116 s，是本分支的目标。
- **根因**：wgpu 30 的 `Dx12Compiler::Auto` 在 PATH 上找不到 `dxcompiler.dll`，就退回 FXC。
- **实现**：
  - DXC 查找：`AGF_DXC_DIR` → exe 旁 → SDK `bin\<ver>\x64`（≥ 10.0.26100）。被 wgpu 拒绝的 DXC 先在临时 instance 上探测，不行就退回 FXC 并打一行日志。SDK 的 `Redist` 里是 DXC 10.0.19041，wgpu 会拒绝，所以不用。
  - `--dx12-compiler`；编译器写进 `--build-info` 和 `startup` 块。
  - GI 烘焙管线首次使用时才创建（`lazy.rs`）。
  - scene-gate 的渲染器放在单独线程，与世界构建并行。
  - `agf_core::timing` 计时 span 与 `--timing`。
  - `world_digest` 与测试 `world_build_determinism`：snow-monastery、rivervale 各在两个进程里构建，内容摘要必须相同。
  - `AGF_CAPTURE_PNG` + `tools/pixel_diff.py`，以及 `tools/dx12-compiler-equivalence.cmd`。
  - 文档：08 §10、09 §10.3、`THIRD_PARTY.md`、Mac 端口清单第 9 行。
- **执行**（leehowpc，RTX 5080，DX12；提交 77b73dd；一个作业内依次完成）：
  - 确定性：`cargo test --release -p agf-client --test world_build_determinism` 通过。snow-monastery 7916 个形状 / 7898 个实例，rivervale 8272 / 8127，两个进程的摘要相同。
  - hero_castle（2560×1440，每次一个进程）：
    - DXC 第一次：到首帧 61.3 s，渲染器 38.3 s。
    - DXC 第二次：到首帧 41.9 s，渲染器 19.8 s，与第一次逐像素相同。
    - FXC：到首帧 148.4 s，渲染器 137.0 s。
  - DXC 对 FXC 的像素差：最大 103/255，平均 0.033/255；有差异的像素 4.39 %，差 > 1 的 0.39 %，差 > 8 的 0.089 %。差 > 8 的像素 67 % 在水面（画面下三分之一），差 > 24 的有 87 % 在水面：是水面 SSR/折射命中与否的单像素噪点和两个小块。其余是树叶镂空边缘的孤立像素。原因是两个编译器的浮点运算顺序和融合不同，阈值判断（SSR 命中、alpha cutoff）落在了临界值另一侧。平均差远低于一个色阶，正常观看看不出。证据在 `records/warmstart/dxc-eq/`（PNG、`diff_x16.png`、`crop_*.png`）。
- **未解决**：
  - 可玩构建若要不依赖 Windows SDK，需要附带可再分发的 DXC ≥ 1.8.2502（GitHub 版本），下载要所有者同意。目前没有 SDK 的机器会退回 FXC。
  - Metal 启动时间留到 Mac 端口时测。

## 2026-11-25 · A-LIB 资产角色、解析顺序、项目锁文件、导入工具与资产包（ADR-023/024）

- **任务**：资产解析顺序做成数据；扫描 CC0 树与地被走项目导入而不进引擎；资产包。
- **实现**：
  - `assets/roles/asset-roles.json`：9 类角色要求。
  - `asset_resolve`：策略 `rge-asset-policy/0.1`；构建报告 `asset_resolution`，`missing:` 建议不点名来源。
  - `project_assets`：`assets.lock.json` + `.assets/`。
  - `asset_pack`：`agf-pack/0.1`，再分发闸门，`LICENSES.md`，确定性目录与 `.tar`。
  - 客户端 `world_assets`/`scanned_trees`。
  - CLI `agf assets search|roles|resolve|import|fetch`、`agf pack build|add|verify|list`、`agf demo`。
  - 独立导入工具 `tools/asset-import`：meshoptimizer 二次误差木质 LOD、扫描枝叶烘焙成卡片、风权重回退、CPU impostor、预算校验、`fetch --all` 可复现校验。
- **执行**：
  - 原始下载 1.79 GB（树）+ 0.06 GB（地被/杂物），CC0，存于仓库外。
  - `pack:vegetation@0.1.0` 含 23 个资产，130.2 MB，全部 CC0，无排除、无标记；两次构建 `.tar` 的 SHA-256 相同。单棵树 10.3–14.5 MB。
  - 证据在 `docs/research/asset-library/`：树种对照表、三个英雄镜头前后对比、代价表、雪山寺院、缺口清单。
  - 评分 31/37/34 → 31/37/35。
- **剩余**：
  - 橡树、桦树、秋枫没有 CC0 扫描，仍用程序化。
  - 扫描树不吃树种调色。
  - 远处镂空变稀要等渲染侧的 mip 覆盖率保持。
  - `base-surfaces-props` 包留给 A-MIGRATE，`medieval-village` 包等 P-7b。

## 2026-11-25 · RealismGpu 具名位域（realism flags 不再共用 flags.w）

**任务**：P-3b（GI）、D-2（平面反射通道）、D-1（曲率凹度）三方都要占 `realism.flags.w`；改成具名位，避免冲突。

**实现状态**：
- `RealismGpu` 末尾追加 `bits: vec4u`（144 → 160 字节，已有偏移不动）；`REALISM_*` 常量在 `realism.rs` 与 `realism_types.wgsl` 各定义一次：GI_ON=1、SURFACE_ON=2、CURVATURE_ON=4、第 4–5 位通道类型（MAIN/PLANAR/GI_BAKE/CAPTURE = 0/16/32/48），其余保留。位表与规则见 docs/08 §8.3i。
- P-3b 的 GI 读取从 `flags.w` 改为 `realism_bit(REALISM_GI_ON)`；`flags.w` 退役恒 0。
- GI 地形体素光栅与探针追踪改绑 `Lights.realism_bake_uniform`：与主 uniform 同处写入、内容相同，仅通道类型 = GI_BAKE；目前无着色器读通道类型，画面不变。

**执行记录**：
- 新单测 `realism::tests`（naga 解析 WGSL 比对常量集合与取值、结构体大小与偏移、位不重叠且全部有归属）3/3 通过；把 WGSL 的 `REALISM_SURFACE_ON` 临时改成 8u 时比对测试按预期失败（已还原）。
- `tools/verify_local.sh --no-scene-gate`（经 GPU 锁）PASS：workspace 180 通过 / 4 忽略，GPU 渲染测试 72 通过 / 1 忽略（含 `gi_gpu` 的 GI 关逐字节不变与开启时的渗色、漏光阈值）。报告 `docs/verification/2026-11-25T0724Z-ae8334d.md`。
- not_run：GI 开启时改动前后两个提交的逐字节截图对比；scene-gate。

**剩余阻断**：无。

**下一步**：PR #8（D-2）用 `REALISM_PASS_PLANAR` 代替写 `flags[3]`；P-9（接手 D-1）用 `REALISM_SURFACE_ON` / `REALISM_CURVATURE_ON`，并在 GI_BAKE 通道跳过贴花与屏幕空间查表。

## 2026-11-25 · P-3b 探针级联（合并 realism-2 后重做）

**任务**：合并 `origin/claude/realism-2`（P-7 套件、P-8 树）；按 Tier A 复审改 GI：查表 ≤ 0.5 ms（三维纹理 + 硬件三线性 + GTAO 通道半分辨率）、相机居中的级联与增量更新、天空/阳光反弹/本地光分项、点光源与自发光进烘焙、无效探针不读黑、植被部分遮挡；复评英雄镜头，不变好就默认关闭。

**实现状态**：
- 合并冲突：`world.rs`（`trees` 与 `gi` 并存）、`scene_gate.rs`（树/对象消融与 GI 消融并存）、`world_builder.rs`、`model.wgsl`（LOD 交叉淡入与 `gi_translucent` 并存）、文档；`AGF_FULL_SPEC.md` 重建。体素化跳过 impostor 卡片；树的 LOD 网格与代理正常体素化（植被标记）；套件建筑按普通模型体素化，材质自发光进入体素。
- agf-render：`gi.rs` 重写（级联、环形寻址、新露出格子优先的调度、体素盒对齐、确定性收敛）；`gi_combine.wgsl`（新）；`gi_bake.wgsl` 多级步进、点光源阴影射线、自发光、天空可见度分项、命中点弯曲法线；`gi_sample.wgsl` 三维纹理查表；`realism.rs/.wgsl` GTAO 通道第二个输出与 SH9 绑定；`lighting.rs/.wgsl` 11 号绑定改为半分辨率 GI 纹理、`realism.flags.w`、镜面遮蔽 `ibl.w`。原 P-3 的固定体、逐像素 8 探针 Chebyshev、贴地放置、`gi.volumes/auto` 全部删除。
- 世界文件 `gi` schema 改为 `cascades[]` 与新参数；rivervale、雪山寺院为 `"gi": {"enabled": false}`；小巷曝光恢复 −0.6 EV。scene-gate 新增 `--gi on|off`，`--gi-dump` 改为探针状态计数。

**执行记录**：
- CPU 单测：`gi::tests`（环形滚动只露出新格、纹素一一对应、体素盒对齐与上限、设置解析与上限、L1 投影、正交相机）、`world_builder::gi_section_maps_to_renderer_settings`。
- GPU `tests/gi_gpu.rs` 4 项全过：红墙渗色 R/G +0.065（远处 +0.019）、薄墙漏光 0.27 %（阈值 2 %）、开阔实心地面与天空 SH9 一致、关闭逐字节不变与烘焙确定。
- 渲染：`docs/research/renders/p3b-gi/`（GI 开/关与 P-7 并排、`critique.md`）。光照：alley 6→5、castle 5→6、lakeside 5→4，因此默认关闭。
- 成本（协调方安排的时段，我方 GPU 任务暂停，但 CPU 负载 200–537、另有 codexmat / asset-library 的 agf 与 ag-d2 测试在跑，上限）：GI 开/关全帧交替，开时最好帧 51.1 / 48.8 / 56.8 ms；查表边际 −3.7…+4.6 ms，在噪声内，≤ 0.5 ms 未能证实；摊销重扫在每帧 256 个探针时为 +6–8 ms（中位），默认改为每帧 32 个。证据 `p3b-gi/p3b-cost.json`、`p3b-gi/timing/`。

**剩余阻断**：小巷缺光源（P-7b 亮窗与溢出光未合并）；薄墙亮侧 1 格内略暗；无每探针可见度项。

**下一步**：P-7b 合并后复评小巷；在真正空闲（CPU 也空闲）的机器上复测查表；降低单探针追踪成本（射线数、步进）以便提高每帧探针数。

## 2026-11-25 · P-3 间接光（辐照度探针体）

**任务**：缓存的漫反射间接光（反弹光），数据驱动、默认关闭；烘焙确定、可摊销；着色替换天空 SH9；GPU/CPU 测试、三个英雄镜头前后对比、成本与 ADR。

**实现状态**：
- agf-render：新模块 `gi.rs`（`GiSettings`/`GiVolume`/`GiGround`、确定性放置与上限、体素盒、CPU 地面查询、L1/Chebyshev 的 CPU 参考、`GiPass` 编排）、`gi_voxel.wgsl`、`gi_resolve.wgsl`、`gi_bake.wgsl`、`gi_sample.wgsl`；`lighting.rs` 光照组加 11–14 号绑定并对计算可见、`lighting.wgsl` 的 `shade_pbr_ambient` 换用 `gi_apply`（含镜面遮蔽）；`models.rs`/`outdoor.rs`/`terrain_chunks.rs` 各加一条体素化管线与绘制函数，`model.wgsl`/`scene.wgsl`/`outdoor.wgsl`/`terrain_chunks.wgsl` 各加一个 `*_gi_fs` 入口（叶卡与草设 `gi_translucent`）；`lib.rs` 接线 `encode_gi`、`set_gi`/`gi_stats`/`gi_converge`/`gi_readback`/`set_gi_continuous`，`profile_skip` 改为 u16，位 256 = GI。
- 世界文件 `gi`（`agf-assets/world.rs` + schema）；`world_builder::gi_settings`（`auto`：补丁矩形与建筑簇）；scene-gate 每镜头截图前收敛烘焙、`gate.json` 记 `gi` 与 `gi_bake`、消融 `gi_probes` 与 `gi_bake_amortized_ms`、`--gi-dump`。
- 数据：rivervale `gi.auto`；`hero_alley.exposure_bias_ev` −0.6 → +0.4（GI 去掉过亮的天空环境光后重定曝光，评语中写明，旧曝光图保留）；雪山寺院一个显式贴地体。
- 文档：ADR-021（含与原定立方图烘焙的偏离及理由）、08 §8.3h、12 scene-gate 说明、需求记录“P-3 交接”。

**执行记录**：
- CPU 单测：`gi::tests`（放置确定性与下标、探针/体/体素上限、常数与方向瓣的 L1 投影、Chebyshev 与插值权重、体素化正交相机）、`world_builder::gi_auto_covers_patches_and_separate_building_clusters`。
- GPU `tests/gi_gpu.rs` 4 项：红墙渗色（R/G 增益 0.10，远处 0.03）、薄墙漏光（亮室的 0.76 %，阈值 2 %）、开阔地面与天空 SH9 一致（+2.7 %）、关闭逐字节不变与烘焙确定性。`cargo test --locked -p agf-render --features gpu-tests` 全部通过。`tools/verify_local.sh --no-scene-gate` 全部通过（报告 `docs/verification/2026-11-25T0420Z-8aa409e.md`；运行开始时尚未提交，报告里的提交号是基线，工作区为本票改动）。单独跑时 `ui_perf`（UI CPU 帧时守卫，阈值 10 ms）在机器负载平均 175–217 时两次失败（17.9 / 10.5 ms），verify 与 `gpu-tests` 轮次中通过；UI 路径未改。
- 渲染：`docs/research/renders/p3-gi/`（before / after / after-old-exposure / bake 复测、并排图、`p3-gi.json`、`critique.md`、雪山寺院前后）。光照评分 alley 6 → 6、castle 5 → 6、lakeside 5 → 5。
- 成本（GPU 与另外 2–3 个 scene-gate 共用，利用率 90–100 %，均为上限）：查表边际最好帧 5.4–8.9 ms；收敛烘焙 0.3–1.6 s/镜头（进程首次 11–15 s）；摊销重扫（64 探针/帧）在噪声以下；显存 102.7 MiB。

**剩余阻断**：体素粗（0.7 m）导致低矮植被与冠层偏暗；点光源/自发光不进烘焙，小巷缺暖色反弹；查表成本偏高（未在空闲 GPU 上复测）；SSGI 未做。详见需求记录“P-3 交接”。

**下一步**：每体独立体素盒或覆盖率体素；灯光进烘焙；空闲 GPU 上复测查表成本并考虑三维纹理 + 硬件三线性的快速路径；短程 SSGI。

## 2026-11-25 · P-7b 亮窗、小巷构图、茅草、生成细节

**任务**：P-7 评审后的追加工单。按顺序做了：
1. 窗内光写成套件数据：颜色和强度、按太阳高度的时段开关、逐窗种子、窗后假室内、窗外暖光。
2. 晾衣绳规则与小巷镜头。
3. 茅草发黑。
4. G-TEX 生成的修边贴图和镂空门窗通过覆盖文件加叠加库接入，默认场景不变。

**实现状态**：
- `opening.interior` 由 `kit_build`、`kit_openings`、`kit_buildings` 实现：窗后有房间盒，亮的房间拆成每栋一个形状，`set_time_of_day` 按太阳高度在亮、暗之间切换并加点光源，`update_lod` 只取最近的 16 盏灯。半透明玻璃试过：渲染器的混合路径会把房间遮掉，所以有室内的窗不再加玻璃面，只留铅条。
- 晾衣绳：配方改为两个墙钩之间拉绳，挂小件、低饱和的布，新增 `cloth-line-c`，并重新锁定哈希；`eave-cloth` 规则改为挂高 2.8 m、密度 9、间距 7 m。小巷镜头改了目标点，世界文件和 cameras 文件同步改。
- 茅草：tint 提亮；新增 `materials[].occlusion`（扫描 AO 的强度）；最上一层用较亮的色调档。
- 生成细节：
  - `pbr_library` 加入 `AGF_PBR_OVERLAY` 叠加库。与 G-TEX 分支同一语义：`generated-private` 套件必须带来源记录，`set` id 和角色都优先于基础库。
  - `kit.rs` 加入 `AGF_KIT_OVERRIDE`（`rge-kit-override/0.1`，按 merge patch 合并）。
  - 镂空卡新增 `shutter_halves`、`when_lit`。
  - 新工具 `tools/pack_generated_overlay.py`：把原图打包成仓库外的私有叠加库。
  - 示例覆盖文件 `examples/overrides/gentex-detail.kit-override.json` 覆盖木构、茅草屋、寺院三个套件；城堡留给 P-9。
- `agf kit-sheet --time day|golden|dawn`，联系表会画出亮窗。

**执行记录**：
- 已合并 origin/claude/realism-2（e0cac79，含 P-3b GI）。
- `tools/verify_local.sh --no-scene-gate` PASS（`docs/verification/2026-11-25T0647Z-91022e0.md`）。
- CPU 测试通过：套件 15 项（含覆盖文件），pbr_library（generated-private 必须带来源），kit_buildings，rivervale 世界测试（黄昏时全部窗内亮、白天全部暗，白天的灯更少）。
- 渲染证据在 `docs/research/renders/p7b/`（经共享 GPU 锁运行，开始时 GPU 占用 98 %）。评分：小巷 31 → 32（CC0）/ 33（生成细节），湖边 34 → 35，城堡 37 不变。`--gi on` 下室内更暖，但看不出小巷地面上的暖色反弹。

**剩余阻断**：
- 窗没有玻璃反射
- 窗内只有房间盒，没有视差室内
- 窗外暖光偏弱，在 GI 下看不出反弹
- 修边贴图在每根横梁上重复，能看出来
- 生成资产不在仓库里，复现需要先运行打包工具

**下一步**：把窗外暖光强度调高后配合 GI 复测；修边条按构件随机偏移和翻转；渲染器修好混合路径后恢复玻璃。
## 2026-11-25 · D-5 树种预设与调参

**任务**：在 P-8 生长规则树核心合入后，仅通过世界文件数据精调 Rivervale 树种（橡树、秋色阔叶、金黄秋叶、白桦、岸松、新增河岸柳树）与雪山寺院高山针叶树预设，对照参考图改善城堡秋色树冠配比、色彩层次与湖边夏日绿冠观感，补齐树种转台联系表与英雄镜头并排图。

**实现状态**：
- 严格未改动任何 Rust / WGSL 源码，未向引擎仓库新增资产载荷。
- `examples/worlds/rivervale.world.json`：为 `summer-oak`、`autumn-maple`（含深赭红/焦橙/金黄琥珀/晚秋橄榄绿四色连片调色板）、新增 `autumn-amber`（金黄秋叶）、`birch`、`shore-pine` 与新增的 `lakeside-willow` 编写完整数据覆盖（自定义 `crown_profile`、`crown_irregularity`、`trunk_wander`、季节调色板与树皮色调、`shore-pine` `lod1_ratio: 4.0`），并新增 `lakeside-willows`（落位 2 棵）、`castle-hillside-amber`（落位 2 棵）、`castle-hillside-late-green`（落位 3 棵）散布规则恢复城堡坡面红橙/金黄/晚绿混交层次。
- `examples/worlds/snow-monastery.world.json`：保留 P-7 寺院建筑套件与机位，精调 `alpine-pine` 为窄尖冷绿高山针叶，新增高海拔风塑矮松 `timberline-pine` 及 `timberline-pines` 林线散布规则（落位 473 棵，配合 4,423 棵 `alpine-pine`）。
- 文档：`docs/08-renderer.md` §8.3g、`docs/research/world-requirements-2026-11-24.md`（“D-5 交接”）、`docs/research/renders/d5-tree-presets/critique.md`，并重建 `AGF_FULL_SPEC.md`。

**执行记录**：
- 已合并最新 `origin/claude/realism-2`（含 P-7 模块化建筑套件），并在新基线上重渲 `docs/research/renders/d5-tree-presets/`（`before/`、`after/`、`side-by-side-hero_{alley,castle,lakeside}.jpg`、`tree-sheet-{before,after}.{jpg,json}`、`monastery/{valley-wide,path-walk,monastery-close,monastery-kit}.jpg`、`critique.md`）。按 PR #7 评审意见移除冗余 `profile-*.json` 原始文件，帧时由专门工单跟踪。
- 本地验证：`tools/verify_local.sh --no-scene-gate` 全部通过（contract + test specs、live backend contract、workspace tests、client lib without graphics、CPU replay suite、GPU render tests），报告见 `docs/verification/2026-11-25T0543Z-6df72c8.md`。

**剩余阻断**：`patches[].trees` 仅有四个固定槽位（已通过 `scatter` 规则补充柳树与城堡坡面混交树种）。

**下一步**：随 P-8 帧时优化工单在空闲 GPU 上评估树边际成本。

## 2026-11-25 · P-7 模块化建筑套件

**任务**：把建筑改为“引擎生成器 + 套件数据”。套件件由程序化截面构成，引用 PBR 库材质；装配读取 `buildings[].kit/form/style`。rivervale 的房屋与城堡、雪山寺院的建筑都只通过数据替换，不改代码。另按协调方转来的 G-TEX 结论，加入 `set` 材质槽、修边贴图条表、镂空图片卡和贴花锚点导出。

**实现状态**：
- agf-assets（全部为新模块）：
  - `kit.rs`：数据结构、schema 与语义校验
  - `kit_mesh.rs`：倒角梁（长纹与端面 UV、修边映射）、位移圆角石块、破边凹入填板、圆柱、旗帜布
  - `kit_frame.rs`：木构墙规划，开洞立筋、开间、斜撑带、山墙椽线裁切
  - `kit_masonry.rs`：按层砌石、层线对齐洞口、转角咬合、垛口、牛腿、扶壁
  - `kit_roof.rs`：双坡、四坡、攒尖；分层茅草（檐口参差、斜接屋脊、屋脊卷、锯齿压条）；搭接瓦；椽头、封檐板、博风板；锥顶瓦
  - `kit_openings.rs`：洞口侧壁、门楣、窗台、内嵌窗框与铅条、门扇与百叶、镂空卡
  - `kit_build.rs`：楼层、石基与台阶、出挑、烟囱、旗帜、塔楼、外院；下垂、倾斜、苔藓；三级细节；贴花锚点
  - `kit_gallery.rs`：件的展示
  - 其他：`world.rs` 增加 `buildings[].kit/form` 与 `settlements[].center_m/setback_m/seed`；`pbr_library.rs` 增加按 id 取套件
- agf-client：
  - `kit_buildings.rs`（新）：材质绑定，`set` 优先于 `role`，只把有贴图的材质算作可用；按距离切换 LOD 并同步形状边界；聚落沿路摆放
  - `kit_sheet.rs`（新）：`agf kit-sheet`
  - `outdoor_world.rs`：同 id 的旧预设改由套件装配；新增 `building_lods`、`decal_anchors()`
  - `world_builder.rs`：接入套件和聚落
  - `scene_gate.rs`：新增 `--object-ablation`
- 数据：`assets/kits/{timber_village,thatched_cottage,castle,monastery}.kit.json`；rivervale 7 栋建筑配了 kit/form（城堡含外院和 4 座塔）；雪山寺院 3 种建筑沿路摆 9 栋，另加镜头。
- 文档：04 §11.3b、07 ADR-022、world-requirements“P-7 交接”、`schemas/rge-kit-v0.1.schema.json`。

**执行记录**：
- `tools/verify_local.sh --no-scene-gate` 全部通过，报告 `docs/verification/2026-11-25T0408Z-a07f011.md`：工作区 169 passed / 4 ignored，无图形客户端库 35 passed，CPU 回放通过，`cargo test -p agf-render --features gpu-tests` 60 passed / 1 ignored。
- 新 CPU 测试：
  - 套件 schema 和语义报错
  - 表单逐字段合并
  - 同种子装配逐顶点一致，换种子则不同
  - 两种木构套件，每种 12 个种子 × 2 种表单：开洞不与任何构件相交，填板不与构件和洞口重叠，墙面采样点全部被覆盖
  - 砌体开洞
  - 全部套件三级 LOD 的三角形数递减、边界一致、近景预算
  - 城堡塔楼由表单驱动
  - 层线对齐洞口
  - 倒角盒闭合且法线朝外
  - 石块位移封顶
  - 修边、镂空卡与回退，贴花锚点位置
  - 聚落沿路、朝路、逐实例种子
  - 每个套件都能生成件展示
- 证据：`docs/research/renders/p7-kits/`（前后英雄镜头与并排图、`kit-sheet.jpg/json`、`monastery/`、`p7-cost.json`、`critique.md`）。评分：小巷 30 → 31，城堡 36 → 37，湖边 32 → 34（只重评轮廓和材质两个维度）。
- 帧时：见 `p7-cost.json`。GPU 在几乎每次运行前都被其他进程占用 96–100 %，数字只是上限，不能据此证明“不变慢”。

**剩余阻断**：见 world-requirements“P-7 交接”。主要几项：
- `lod.rs` 聚类在薄几何上出现空洞，LOD2 改为原生远景装配
- 没有地面平整
- 缺拱券、雕花和多翼平面
- 修边贴图和镂空卡等 G-TEX 资产进库后才有画面
- 帧时没能在空闲 GPU 上测

**下一步**：GPU 空闲时复测成本；把 P-2 贴花的放置改为读取 `decal_anchors()`；拱券和弧形洞口件；建筑足迹下的地面平整；茅草颜色和苔藓条纹调到参考图。
## 2026-11-24 · D-1 表面风化/贴花收口与鹅卵石视差遮蔽（POM）

**任务**：接手 P-2 交接分支（`origin/handoff/p2-surface-dirt`）并合入 `origin/claude/realism-2`（P-8 生长规则树），补齐 CC0 高度图抓取与有界按视距淡出的鹅卵石 POM、标定墙体泛潮/檐下水渍在 `rivervale` 与 `snow-monastery` 中的数据驱动效果，并产出完整本地验证与消融成本表。

**实现状态**：
- 资产工具与 PBR 库：`tools/fetch_pbr_assets.py` 支持 `--update-height` 按需抓取并 SHA-256 锁定 Poly Haven `Displacement` 高度图；`assets/pbr/sources.json` 为 `cobble`（`cobblestone_floor_04`）启用 `"height": true` 并在 `assets/pbr/manifest.json` 锁定其 SHA-256（按新资产规则不把 `assets/pbr/cobble/height.jpg` 载荷提交进引擎树）；`crates/agf-assets/src/pbr_library.rs` 在本地存在时校验并打入 `PbrSet.arm` 的 Alpha 通道（未拉取时平滑回退 `255`，零新增绑定/显存）。
- 渲染与 schema：`schemas/agf-world-v0.1.schema.json`、`crates/agf-assets/src/surface.rs`、`crates/agf-render/src/{surface.rs,surface_types.wgsl,lib.rs,outdoor.wgsl}`、`crates/agf-client/src/world_surface.rs` 新增可选 `weathering.parallax`（默认 `scale_m = 0.0` 关闭，`fade_m`、`steps` 2..=16）；`outdoor.wgsl` 在道路/鹅卵石层（`layer == 1`）做有界线性步进 + 1 步割线细化、按视距与掠射角平滑淡出，`--surface-skip 2` 可消融。
- 数据调优：`examples/worlds/rivervale.world.json` 与 `examples/worlds/snow-monastery.world.json` 启用 `weathering.parallax`、修正 `wall-stains`/`eave-drips` `multiply` 混合 `tint` 过亮问题、将 `wall-damp` `lift_m` 调至 `0.0` 贴紧石基座，并新增 `cottage-eave-drips`（3.0 m）覆盖单层湖畔木屋。
- PR #4 审查修订（2026-11-25）：
  1. `surface.wgsl` 新增世界空间多频噪声盒边侵蚀（地面贴花 X/Y 双向侵蚀、墙面贴花 X + 上缘不规则蠕变，`edge_fade = 0` 保持精确盒体以通过 `surface_gpu` 覆盖率测试）；`outdoor.wgsl` 向 `surface_shade` 传入道路层权重 `road_weight`，将积水与 `road_edge` 贴花（`road-mud`）限定在道路层，彻底消除矩形贴花轮廓与草地镜面积水。
  2. `agf-assets::surface::mask_value`（`MaskKind::Band`）加大垂直多频起伏，`surface.wgsl` `multiply` 混合加入 0.36 暗化下限并重调 `wall-damp` / `grime`，恢复暮光石基座的石块与灰缝对比度。
  3. 性能与重叠优化：`MAX_DECALS_PER_TILE` 31 → 15、`cull_decals` 增加屏幕尺寸剔除（< 8 px）、收紧规则 `distance_fade_m`（`[18..24, 32..42]` m）与密度/盒深（2.8 m）、跳过无粗糙度/法线权重的 `decal_aux` 采样与饱和早退；新增 `Renderer::read_decal_overlap()`（`hero_alley` 可见 41 贴花、瓦片 max 11 / mean 0.55、逐像素 max 6 / mean 0.391 非天空 / 1.472 覆盖像素）。
  4. 补充近距掠射角 POM 对比图 `pom-grazing-ab.jpg`（1.35 m 高、~22° 俯角，仅切换 `parallax.scale_m` `0.0` vs `0.045`），如实记录在英雄镜头距离下差异较细微；压缩 `d1-surface-dirt/` 全部 JPEG 至 ≤ 2560 px / q80（总计 3.42 MB），并删除误带入的 `docs/research/renders/p2-surface/`。
- 文档：更新 `docs/08-renderer.md` §8.3e、`docs/12-agent-creative-pipeline.md` §6.3、`docs/research/world-requirements-2026-11-24.md`（“D-1 交接”）、重建 `AGF_FULL_SPEC.md`，并更新 `docs/research/renders/d1-surface-dirt/critique.md`（去掉自评总分，保留各维度观察）。

**执行记录**：
- `tools/verify_local.sh --no-scene-gate` 全部 6 项通过（`contract + test specs`、`live backend contract`、`workspace tests`、`client lib without graphics`、`CPU replay suite`、`GPU render tests`），报告见 `docs/verification/` 最新文件。
- 新增单元测试：`pbr_library::tests::cobble_heightmap_packs_into_arm_alpha_when_library_is_present`、`surface::tests::parallax_desc_parses_and_validates_bounds`、`surface::tests::cull_drops_tiny_subpixel_decals_by_screen_size`。
- 证据：`docs/research/renders/d1-surface-dirt/`（总 JPEG 3.42 MB：`before/`、`after/`、`monastery/`、三张 `side-by-side-*.jpg`、两张 `crop-*.jpg`、`pom-grazing-ab.jpg`、`critique.md`、三组 `profile-*.json`）；`snow-monastery.world.json` 零代码改动跑通渲染。
- 6 轮 × 60 帧交错表面消融计时（Apple M1 Max，2560×1440，4×MSAA，release）：实测前后主机 `ioreg` GPU 利用率 40% → 87%（外部进程竞争仍在），`hero_alley` 贴花边际由优化前 +6.10 ms 降至 +2.52 ms 最好 / −0.69 ms 中位，`hero_castle` 可见贴花降至 0，完整数字见 08 §8.3e 与 `critique.md`。

**剩余阻断**：GPU 空闲复测消融耗时（确认 ≤ 1.5 ms 目标）与 POM-only 边际耗时待在无外部负载窗口补跑；建筑生成器导出真实墙面与檐口线、整片大网格地面高度图污垢及墙体/石基座 POM 留待 P-7 模块化套件统一收口。

**下一步**：保持 PR #4 为 Draft 推送至 `ag/d1-surface-dirt`，更新 PR 正文并评论汇报逐项修复结果与重叠数据。

## 2026-11-24 · P-8 树的写实度（资产约束内）

**任务**：在“不用外部生成服务、不用付费资产、不下载成树，只用 assets/pbr 现有 CC0 扫描图”的约束下，让树在 5–60 m 与 60–400 m 都读作真树：生长规则骨架 + 树种数据、更多更小的叶簇卡与数据驱动色调、树皮 UV/分叉/根部、LOD 链 + 八面体 impostor（按哈希缓存）、风动层级权重；通过数据在 rivervale 与雪山寺院打开。

**实现状态**：
- agf-assets：`tree_growth.rs`（新）空间殖民 / 轮生 L 系统骨架、管道模型（有目标主干半径时求解指数）、5 个预设（oak、birch、pine、willow、autumn_broadleaf）与 JSON 覆盖合并、簇卡/针叶枝卡、调色板 part + 每簇色码、根部外扩/分叉过渡/按周长树皮 UV、LOD0/1/树冠代理、`uv1.y` 风动层级打包；`impostor.rs`（新）CPU 确定性烘焙上半球八面体图集（反照率、物体空间法线 + 深度、由帧深度估计的天空可见度），SHA-256 键磁盘缓存；`world.rs` + schema：`trees`、`patches[].trees`、`$defs/TreeSpecies`、引用校验；`Material.impostor`（agf-core），cook 格式串升为 `...-imp1`。
- agf-render：`impostor.wgsl`（新）与 `models.rs` 的 impostor 主/预/阴影管线；`abi.rs` 材质标志；`model.wgsl` 两处小改（植被每簇色码、tint.a 作为与 impostor 互补的抖动淡出）。
- agf-client：`tree_species.rs`（新，树种 → 材质 → LOD 链 + impostor，进程内缓存）、`tree_sheet.rs`（新，`agf tree-sheet`）；`world_scatter.rs` 生长树生成器与交叉淡入；`outdoor_world.rs` 村落树位映射、东岸混松、按开阔侧转向，生长树移到每帧尾段；`world_builder.rs` 传树位与树种报告；`scene_gate.rs` `--tree-ablation`。
- 数据：rivervale `trees` + 补丁四个树位（距离 20/45/70 m、impostor 8×8×160 px）；雪山寺院 `alpine-pine` + 4 段 LOD 距离。
- 文档：08 §8.3g、12 §6.3、schema 说明、world-requirements “P-8 交接”。

**执行记录**：
- `cargo test --locked --workspace`、`cargo test --locked -p agf-render --features gpu-tests`：均通过（工作区：agf-assets 74 passed / 2 ignored，agf-client 34 passed / 2 ignored，其余 crate 全过；gpu-tests 14 个测试目标共 60 passed，含新 `impostor_gpu`）。`world_builder` 散布测试一度失败（规则给 3 个距离时生长树不再剔除），已改为“非 4 个值时最后一项作剔除距离”。
- 新 CPU 测试：骨架按种子确定、管道模型逐节点成立、LOD 卡数/面数递减、`uv1.y` 打包往返、根部外扩、预设覆盖合并、八面体编解码、烘焙确定性/缓存命中/键随网格变化。GPU：`tests/impostor_gpu.rs` 橡树与松树 5 视角 IoU 0.81–0.94（阈值每视角 0.75、均值 0.82）。
- 证据：`docs/research/renders/p8-trees/`（`before/`、`after/`、三张并排图、`tree-sheet.jpg/json`、`monastery/`、`p8-cost.json`）。
- 帧时（交替测量，GPU 21/24 次运行前利用率 97–100 %）：最安静的成对测量里树的边际改前 −0.4–3.3 ms、改后 3.2–8.0 ms；表见 08 §8.3g。

**剩余阻断**：英雄镜头“不变慢”未达成（树多约 3–5 ms，且在共用满载 GPU 上测得）；风动只存权重未动画；impostor 无深度写入、阴影为公告牌；树冠代理近看呈泡泡状；首次构建多 10–15 s。

**下一步**：阴影级联用更粗的树 LOD（渲染器支持每形状阴影网格）、代理改不透明内核 + 镂空外壳、impostor 远处单帧着色；GPU 空闲时复测；风动批次读 `uv1.y`。

## 2026-11-24 · P-1 地形性能（世界文件路径）

**任务**：先剖析（scene-gate 消融 + 地形细分消融）再修：分块地形 LOD/剔除、远景环着色、按足迹滤波的程序噪声（顺带远山摩尔纹）、远处少取纹理、阴影与预通道的远景环；英雄镜头 2560×1440 原生目标 < 16.6 ms。

**实现状态**：
- agf-render：`terrain_chunks.rs` 按补丁判定是否与洞/外缘相交，只有相交补丁走 discard 管线，其余恢复隐藏面消除；`TerrainChunkStats.cut`；每场 `flags`（AO 取样保持旧行为）；`Renderer::terrain_profile_skip` + `TERRAIN_*` 消融位。`outdoor.wgsl`：`fbm4_filtered`、地面层按 LOD 淡到层均值并跳过取样、去平铺/三平面/岩石只取用到的样本、岩石大平铺远处淡到均值（去远山横纹）、五层采样去掉动态数组。`terrain_chunks.wgsl`：无 discard 的着色器带外缘淡出，雪线噪声早退。
- agf scene-gate：`--terrain-ablation`、`--profile-rounds`，gate.json 增加中位数边际与 `terrain_chunks`。
- 文档：`08` §8.3d（剖析表、决策、未改项及原因）。

**执行记录**：
- 剖析与前后数字：`docs/research/renders/p1-terrain-perf/`（`p1-terrain-perf.json`、`before/`、`after/`、并排图、远山条纹裁剪）。最好帧（交替测量，GPU 与 PID 714 等共用，利用率 23–100 %）：alley 22.9 → 17.2、castle 29.7 → 19.4、lakeside 35.2 → 24.8 ms；TAAU 67 %：16.2 → 12.9、20.5 → 16.5、25.0 → 19.7 ms。
- 新测：`terrain_chunks` 单测 `lod_selection_respects_range_bounds`、`cut_classification_is_exact_and_sparse`；GPU `tests/noise_filter_gpu.rs`（着色器自身噪声库对盒式超采样参考）。
- `cargo test --locked --workspace` 与 `cargo test --locked -p agf-render --features gpu-tests` 通过。

**剩余阻断**：原生 16.6 ms 目标在共用 GPU 下未达到；改后地形边际约 3–7 ms，余下是模型、预通道+GTAO、模型阴影、水面。TAA 截图存在进程间约 1.4 的整体差（既有，未查）。

**下一步**：模型阴影级联与预通道/GTAO 的同法剖析；在 GPU 真正空闲时复测；查 TAA 截图的进程间不确定性。

## 2026-11-24 · R-6 真实扫描资产成为默认路径

**任务**：用 CC0 摄影扫描模型替换程序化道具/石头作为默认路径（生成器保留为后备与草模），导入器按需通用修复；植被卡片用扫描图集；城堡崖加高并铺扫描岩面；晾布悬垂；对照参考图评分。

**实现状态**：
- 资产：`tools/fetch_model_assets.py`（先读元数据算量、超预算拒绝；MD5 校验；临时目录暂存；只拷 API 列出的文件）；`assets/models/`（25 个 Poly Haven 模型，glTF + 1k，`manifest.json` 逐文件 SHA-256）；PBR 库加草叶/草穗图集（Foliage006/002）。本票互联网下载约 77.6 MB（预算 90 MB）。
- agf-assets：`model.rs`（`LoadOptions.root_node` 选件、`root_mesh_nodes`、按索引逐顶点生成切线且容忍退化 UV）；`model_library.rs`（`rge-model-library/0.1`，URI 经清单解析并校验哈希、透明度遮罩合入基色、镂空双面材质标为植被并写遮蔽斜坡、落地居中）；`lod.rs`（顶点聚类三级 LOD）；`props.rs`（`model` 来源、`select_preferring_scans`）；`grass_cards.rs`（扫描草叶合成草丛卡 + 三交叉卡网格）；`tree_gen.rs`（叶卡沿枝条、LOD0 820 张小卡、`leaf_card_maps` 合成图集法线）；`mesh_gen.rs` 新形状 `cloth`（悬链线下垂、竖褶、皱纹、双面）；`world.rs`/schema：`patches[].relief`、散布 `overlap_obstacles`；`scatter.rs` 按原因统计拒绝数。
- agf-client：`world_scatter.rs`（扫描件 LOD 链、按标签扫描优先、`generator: grass`、拒绝统计进 gate.json）；`outdoor_world.rs`（补丁高度含世界文件抬升、120 块岸石改扫描件、有草卡规则时去掉 GPU 芦苇带并把草叶减到 1.4 万）；`village_trees.rs` 叶卡带法线；`world_builder.rs` 传 relief / 草卡开关。
- 数据：道具库 +51 个扫描件条目（按件拆分套装）；晾布配方改用 `cloth`；rivervale 加 relief 与 10 条散布规则（城堡崖面/巨石/碎石、草地灌木蕨类荨麻、枯木、墙脚碎石、梯子、墙脚杂草、岸边芦苇草丛、草地草丛）；寺院石块改按标签取扫描件。

**执行记录**：
- 新增单测：model 3 项（外部 .bin/.png 经读取器解析、按节点选件去平移、缺切线逐顶点生成且容忍退化 UV）；model_library 4 项（全部模型文件哈希与 CC0、篡改拒绝、越界路径/非 CC0 拒绝、扫描件落地居中且真实尺寸 + 选件 + 透明度合入）；lod 2 项；grass_cards 2 项；mesh_gen 布料 1 项；props 扫描优先 1 项，配方道具加 GLB 审计。
- `cargo test --locked --workspace` 通过（agf-assets 66 passed / 1 ignored，agf-client 34 passed / 2 ignored）。另一位 worker 同时在改 agf-render，本轮未跑 `gpu-tests`。
- 渲染：`docs/research/renders/10-real-assets/`（8 机位、`vs-reference.jpg`、`critique.md`，英雄镜头 28/34/30，上轮 27/32/29）；`10-real-assets/monastery/`（3001 块扫描石、4423 棵松）。未测帧时。

**剩余阻断**：CC0 库没有整栋中世纪房屋/茅屋、推车、草捆、麻袋、石台阶，成树体积超预算（清单见 world-requirements “R-6 交接”）；城堡正下方崖面仍是平滑地形（规则在那里被补丁的树和石头挡住）；贴花未做；镂空卡片 mip 覆盖率保持需要渲染侧（`mips.rs`）；`KHR_texture_transform` 未实现（本批未用到）。

**下一步**：负责人决定 mip 覆盖率与贴花；补丁里的手摆推车/树迁成数据后城堡崖面可整体换扫描件；如需整栋房屋与推车，需另行决定是否使用生成服务。

## 2026-11-24 · R-5a 时间重建/超分阶段（WGSL TAA/TAAU）+ 自动曝光 + 每镜头 LUT

**任务**：可插拔时间阶段（本票 WGSL 后端）、共享输入（抖动、重投影、渲染比例与 mip 偏置、后处理拆分）、自动曝光、`.cube` LUT 与镜头数据、MSAA 关系 ADR、scene-gate 预热与 67 % 轮次。

**实现状态**：
- agf-render：`temporal.rs`/`temporal.wgsl`（Halton(2,3) 抖动、渲染尺寸与输出尺寸分离、`log2(scale)` 纹理偏置、预通道深度相机重投影 + 去遮挡、YCoCg 方差裁剪、按距离权重累积、防闪烁、镜头切换重置、RCAS；MetalFX/DLSS 名称回退 WGSL 并报告）；`grade.rs`/`exposure.wgsl`（64 桶直方图自动曝光，平滑或 instant；`.cube` 解析与 3D 纹理 LUT；曝光偏置）；1× 时植被哈希 alpha。全部默认关闭，关闭时逐字节不变。
- 数据：`agf-world/0.1` `render.temporal`、`render.auto_exposure`，相机 `exposure_bias_ev`/`lut`/`lut_strength`；`examples/luts/`（`tools/make_grade_luts.py`）；rivervale 镜头接 LUT，新增 `windmill_lane`。
- agf scene-gate：`--temporal --render-scale --warmup --samples --auto-exposure --grade --sequence --no-ablation`；gate.json 分开记录 render_profile 与时间阶段实际执行路径。`tools/temporal_report.py`（vs-reference、裁剪对照、SSIM/ΔE、序列条）。
- 文档：ADR-019（`07`）、§8.3c（`08`）。

**执行记录**：
- 单测：temporal 7 项（Halton、抖动、抖动矩阵、重投影、尺寸/偏置、镜头切换、后端回退）；grade 4 项（半精度、.cube、恒等 LUT、两份 LUT）。GPU：`tests/temporal_gpu.rs` 6 项（静态场景 TAA 对 4×4 超采样参考边缘误差 1.85 vs 无 AA 5.52；TAAU 67 % 3.49；移开物体 8 帧后无残影；自动曝光亮暗 64× 场景收敛到相近亮度；恒等 LUT ≤ 1；关闭设置逐字节不变 + 回退报告）。
- `cargo test --locked --workspace` 与 `cargo test --locked -p agf-render --features gpu-tests` 通过（先在只含本票提交的隔离工作树中，再在合入 R-6 提交后的分支头上）。渲染在 R-6 资产提交之前的 5aacb9b 上产生。
- 渲染：`docs/research/renders/09-temporal/`（TAA 100 %）与 `scale67/`；SSIM 与帧时见 `critique.md`、`metrics.json`、`frame-times.json`；英雄镜头 30/32/29（上轮 27/32/29）。
- 帧时（2560×1440，最好帧，GPU 与用户 agf-client 窗口 PID 714 等共用，ioreg 利用率 78–100 %）：hero_alley 21.4 → 13.3 ms、hero_lakeside 33.5 → 21.6 ms（TAA 100 % → TAAU 67 %）。

**剩余阻断**：没有逐物体运动向量（风动植被、风车叶、船靠邻域裁剪）；1× 渲染器下树叶卡片出现深蓝底色（既有缺陷，无时间阶段也出现），使 1×+哈希 alpha 案不可用；67 % 细纹理偏软；自动曝光未在村落数据中启用（需按场景标定 key）。

**下一步**：R-5b MetalFX 后端同法对比；逐物体速度（预通道第二目标）；修 1× 植被缺陷后重测 MSAA 关系。

## 2026-11-24 · R-4a 道具库 + 规则散布（+ R-4b 建筑风格接入数据）

**任务**：通用道具库（哈希锁定）、`agf-world/0.1` 散布规则（锚点/簇/对齐/密度图/间距/贴地）、确定性 CPU 生成与实例化绘制；针叶树种；村落杂物、水面重调与建筑风化风格全部写成世界文件数据；雪山寺院松树与石块散布。

**实现状态**：
- agf-assets：`props.rs`（`rge-prop-library/0.1` 清单、`agf-prop-recipe/0.1` 配方：完整 `agf-mesh/0.1` 或引用生成器预设 + 扫描材质绑定，读取前校验 SHA-256）；`scatter.rs`（锚点 terrain / building_wall / building_door / under_eave / road_edge，簇、对齐、偏航抖动、密度图、规则内最小间距、跨规则占地不重叠、障碍/建筑避让、贴地与按坡倾斜、按 id 的确定性种子）；`tree_gen` 新增 `TreeKind::Conifer`（直干、分层轮生下垂枝、针叶簇卡片，3 级 LOD）与 `needle_card`；`world.rs`/schema 增加散布字段、`buildings[].style`、`water`。
- 数据：`assets/props/`（19 件：推车、木桶、木箱、陶罐、陶壶、长凳、木板堆、靠墙木板、草捆、麻袋、麻袋堆、柴垛、栅栏段、水桶、两种晾布、水井、两种石块）；`tools/lock_props.py`；PBR 库新增 linen（cotton_jersey）、hessian（hessian_230）、needles（LeafSet019），共 11 MB。
- agf-client：`world_scatter.rs`（解析来源、运行规则、按相机距离选 LOD/剔除并按网格排序成实例批）；`outdoor_world.rs` 导出房屋地面矩形（墙带顶点外包，门在生成器 +Z）、障碍与村道折线，按 `buildings[].style` 调用 `preset_*_styled`；`world_builder.rs` 接散布、道路锚点、水面覆盖、密度图相对世界文件解析。

**执行记录**：
- 单测：scatter 4 项（确定性/种子敏感、间距与不重叠、贴墙朝外且门洞留空、密度图调制与路边等距栅栏）；props 3 项（全部配方哈希校验并在占地内构建、篡改拒绝、配方校验）；tree_gen 针叶 2 项；world 散布字段/风格校验；world_builder 散布 LOD/剔除/按网格分组、rivervale 锚点与规则产出。
- `cargo test --locked --workspace` 通过；`cargo test --locked -p agf-render --features gpu-tests` 通过。
- 渲染：`docs/research/renders/08-props/`（8 机位、`vs-reference.jpg`、`critique.md`，英雄镜头 27/32/29，上轮 24/31/27）；`08-props/monastery/`（4423 棵松、2994 块石）。未测帧时（`--profile-frames 0`）。

**剩余阻断**：道具干净崭新（无污渍/磨损贴花，R-4 第 4 项未做）；晾布是平板无褶皱；松树偏暗偏稀；寺院建筑/道路地形/聚落仍未实现；散布实例无 impostor，远处松树以最粗 LOD 绘制。

**下一步**：R-4 贴花；R-5a。

## 2026-11-24 · R-3 世界文件驱动村落 + 远景真山 + 空气透视

**任务**：通用世界构建器（`agf-world/0.1` → 户外渲染数据）、远景环从同一地形描述生成并加山、积雪规则、空气透视；村落迁为 `examples/worlds/rivervale.world.json`；`agf scene-gate --world`；雪山寺院异题材复验。

**实现状态**：
- agf-assets：`terrain_gen::generate_far_ring`（近场内复制近场；外侧在 `blend_m` 内从近场边缘高度过渡到同一噪声，再加按半径增长的山脉层）、`stitch_near_to_ring`、`seam_error`；近场缓存键不含远景环；schema 增加 `far_ring.{blend_m,stitch_m,mountains,mountain_rise_m}`、`atmosphere.aerial_perspective`、`patches[]`。
- agf-render：`Atmosphere.aerial`（Rayleigh + Mie、指数高度衰减闭式路径、HG 太阳光晕，默认关闭且逐位不变），`TerrainSurfaceRule.snow`，`TerrainHeightfield.mesh_hole`（网格地形与分块地形并存），分块地形岩石视距宏平铺。
- agf-client：`world_builder.rs`；`RivervaleWorld.look`（切时段后保留水位与空气透视）；`scene_gate --world`（远平面 30 km）。村落内容作为 `builtin:rivervale-village` 补丁保留，写死清单见 `docs/research/world-requirements-2026-11-24.md` “R-3 交接”。

**执行记录**：
- 单测：`far_ring_seam_is_continuous`（对齐网格接缝 < 1 cm，实际 4e-6 m；不对齐 < 0.6 m 且 < 拼接前 5%；山脉升高、近场内部不变、确定性、缓存键不含环）；`world_builder` 3 项（通用小世界：远景环、雪规则、诊断、水位/空气透视在切时段后保留、机位贴地；rivervale 文件网格对齐；时段分桶）；`world.rs` 非法 atmosphere/patch/far_ring。GPU：`tests/aerial_perspective_gpu.rs`（4 km 处亮暗盒对比明显降低、暗盒偏蓝，40 m 处几乎不变；关闭时与默认帧逐字节相同）。
- `cargo test --locked --workspace` 通过；`cargo test --locked -p agf-render --features gpu-tests` 通过。
- 渲染：`docs/research/renders/07-mountains/`（8 机位、`vs-reference.jpg`、`critique.md`，英雄镜头 24/31/27）；`07-mountains/monastery/`（3 机位）。
- 帧时（release、2560×1440、4×MSAA、M1 Max，60 帧 × 5 轮；用户的 agf-client 窗口 PID 714 同时占用 GPU，噪声大，消融出现负值，只作相对参考）：世界文件 vs 旧构建器，最好帧 hero_castle 27.1 vs 15.9 ms、hero_lakeside 30.5 vs 15.9 ms、hero_alley 16.9 vs 9.8 ms；“天空+地形”边际 16.8 vs 6.4 ms（castle）、17.6 vs 5.0 ms（lakeside）。新增成本主要是 2 km 近场 + 32 km 远景环的分块地形（以及远景环进预通道供水面 SSR）。`timing-world.json` / `timing-legacy.json` 同目录。

**剩余阻断**：分块地形成本需无争用复测并优化（远景环 LOD 范围、远景环出预通道条件、阴影选点）；山形单调（只有一层 ridged）、远处岩石偏紫、雪少；寺院复验暴露的引擎缺口见 world-requirements “R-3 交接”。

**下一步**：R-4（道具散布、建筑不规则度、贴花）；顺带地形检查工具与散布系统。

## 2026-11-24 · R-2 水面 SSR + 折射（§8.3b 第 5 项）

**任务**：水面屏幕空间反射与折射，作为 agf-render 通用能力，由 `OutdoorWater` 数据开关，默认关闭；户外村落预设打开。

**实现状态**：
- 数据：`OutdoorWater.{ssr, ssr_steps, ssr_max_distance_m, ssr_thickness_m, refraction, refraction_strength, absorption, scatter_color}`；三套村落光照预设打开两项（`absorption` [0.38,0.13,0.11]，`scatter_color` 取各预设 `deep_color`）。
- 主通道在不透明/地形/草/天空之后拆段：4×MSAA 直接 resolve 到场景颜色副本（4 级 mip），单采样走纹理拷贝；第二段 Load 后画半透明、水、VFX。水面效果开启时预通道必画，分块地形远景环也进预通道。
- SSR：28 步二次分布线性步进 + 5 次二分，厚度测试，边缘/距离/朝相机/粗糙度淡出，未命中回退 IBL/解析天空。折射：波浪法线偏移、前景剔除、预通道重建水深、Beer-Lambert（视线 + 竖直路径）+ 散射色；泡沫用重建水深。细节、偏离（线性而非层次步进、无平面回退）与限制见 08 §8.3b “5 实现状态”。

**执行记录**：
- `tests/water_screen_gpu.rs` 3 项：红盒立于水中，镜像点水面在 SSR 开时明显变红、旁侧水面不变，4×MSAA 与单采样两条路径都测；红色河床 0.15 m 处折射开时可见、3 m 处按吸收明显变暗但仍透出；三项都验证关闭后与默认帧逐字节相同。
- `cargo test --locked -p agf-render --features gpu-tests` 全部通过（旧测试未改）；`cargo test --locked --workspace` 通过（88 passed / 2 ignored）。
- 截图前后对比：`docs/research/renders/05-water-ssr/`（hero_lakeside、lakeside_high、overview_day、hero_castle；左旧右新）。
- 帧时（release、2560x1440、4xMSAA、M1 Max）：全程 GPU 利用率 100%（另一个 agf-client 村落窗口在跑），只作相对参考。hero_lakeside 交替两轮：关闭时最好 13.6/14.3 ms、水+VFX 消融边际 0.0/1.6 ms；打开时最好 17.7/21.1 ms、水+VFX 边际 5.2/4.4 ms。估计新增约 3–4 ms（含 MSAA 颜色+深度中途存取、全分辨率 SSR、远景环进预通道）。`timing.json` 同目录。

**剩余阻断**：成本偏高需无争用复测；SSR 每步用逆矩阵重建，可改线性深度；可考虑半分辨率 SSR 或减步数；浅水处岸边偏亮青色、细小闪点（河床本身纹理 + 焦散）需美术回调；副本已含雾，水面再加一次雾；草与屏幕外物体不进反射；无平面反射回退。

**下一步**：无争用复测；SSR 降本（线性深度 / 半分辨率）；§8.3b 6（TAA）、7（自动曝光）。

## 2026-11-24 · 写实核心 1–4（预通道 / GTAO / 接触阴影 / 天空 IBL）

**任务**：按 ADR-018、08 §8.3b 实现 1–4 项，作为 agf-render 通用能力，由数据开关，默认关闭；户外村落预设打开。

**实现状态**：
- `Atmosphere.realism: Realism`（`agf-render/src/realism.rs`）；关闭时渲染逐位不变。实现细节与偏离（法线存世界空间而非视空间）见 08 §8.3b “1–4 实现状态”。
- 预通道：单采样深度 + `Rg16Float` 八面体法线，覆盖模型（叶卡 alpha 测试）、盒体、网格地形、分块地形近场。
- GTAO 半分辨率 2×4 + 4×4 双边模糊；接触阴影 16 步 / 0.6 m 与 GTAO 同通道；主通道按屏幕位置深度感知上采样（4×MSAA）。
- 天空 IBL：天空键变化时烘 128² 立方图（无日盘）、6 级 GGX 预滤波、计算着色器 SH9；替换半球环境光与水面逐像素天空反射。
- 消融位 64 / 128；`agf scene-gate` PARTS 增加两项，新增 `--skip MASK` 出 A/B 图。

**执行记录**：
- `tests/realism_gpu.rs` 3 项像素真值：盒底地面 AO 开 138 / 远处 159、关时两处同为 159，关闭后与默认帧逐字节相同；接触阴影使盒后背光侧地面 140→75，远处不变；IBL 白板朝上 (116,136,160) 偏蓝、朝下 (125,105,76) 偏地面色，关闭时全黑。
- `cargo test --locked -p agf-render --features gpu-tests` 全部通过（旧基线未改）；`cargo test --locked --workspace` 通过。
- 截图：`docs/research/renders/04-realism-core/`（8 个机位，开启）；帧时 `gate-timing.json`。
- 帧时（release、2560x1440、4xMSAA、M1 Max）：测量全程 `ioreg` 显示 GPU 利用率 100%，第一轮另有无关 `rcl` 进程占满 CPU/GPU，第二轮未见高 CPU 进程但 GPU 仍被占用，数字只作相对参考。第二轮中位/最好：overview_day 22.0/20.7 ms、hero_alley 18.9/17.9 ms、hero_lakeside 20.8/20.3 ms；第一轮最好 11.2/12.3/13.3 ms。边际成本：预通道+GTAO+接触阴影 1.3–3.1 ms（两轮一致在 hero 机位约 2.8–3.1 ms），IBL 查询在噪声内（≤0，烘焙只在天空变化时发生）。

**剩余阻断**：受争用影响，尚无干净的 16.6 ms 预算结论；预通道的叶卡 alpha 测试是主要成本，可改用 LOD1 / 低 mip 采样；IBL 让阴影区整体偏暗，曝光/`ibl_diffuse` 需美术回调；接触阴影半分辨率，细小物体边缘偏软；GTAO 无时间累积。

**下一步**：无争用环境复测帧时；§8.3b 5（SSR/水面）、6（TAA）、7（自动曝光）。

## 2026-11-24 · B2-3 分块地形（CDLOD）+ 远景环

**任务**：第二批工单 B2-3（`docs/research/world-requirements-2026-11-24.md`）：agf-render 内通用的分块高度场地形渲染，4 km 近场 + 20 km 以上远景环，无裂缝，给出 2560x1440 帧时。

**实现状态**：
- 数据：`TerrainHeightfield`（边长、分辨率、最小角 XZ、高度 `Arc<Vec<f32>>`、可选 `TerrainFarRing`、`TerrainSurfaceRule`、`TerrainLod`），`OutdoorScene.heightfield`；存在时替代网格地形的绘制与投影，网格路径（村落、旧测试）不变。
- 渲染：`agf-render/src/terrain_chunks.rs` + `terrain_chunks.wgsl`。高度 `R32Float` + `textureLoad` 手工双线性；法线 CPU 预计算为 `Rgba8Snorm`；32×32 共享网格按四叉树节点实例化（整节点 + 四个象限子范围，共 ≤5 次 draw/场）；CPU min/max 金字塔视锥剔除；CDLOD 顶点形变。远景环同一路径，近场内 discard，外缘淡入天空；有远景环时天空绘制山脉层关闭。片元共用 `terrain_shade`。阴影按级联光视锥选点、粗一级。
- 深度约定不变；30 km 远平面要求 near ≥ 1 m（见 08 §8.3a）。

**执行记录**：
- 单测（CPU）：`terrain_chunks` 4 项，其中裂缝测试逐条共享边比较形变后的边折线；`range_factor` 为 2.0、3.5 时该测试失败、4.5 通过，默认取 5.0。
- GPU：`tests/terrain_chunks_gpu.rs`（合成 4 km / 2049² 近场 + 24 km / 1025² 远景环），两个机位：地平线下无天空/清屏色/黑像素；外望机位地平线以上远景山占 96781/220800 像素；主视图节点 130（近 69 + 远 61）和 84（30 + 54），每场景 8 次 draw；级联节点 [6,10,22,50]、[3,3,3,4]。截图 `docs/research/renders/b2-terrain/`。
- 帧时（release、2560x1440、4xMSAA、M1 Max，另一进程占用 GPU 约 24%）：外望机位中位 19.8 ms / 最好 16.8 ms，去掉天空+地形后最好 10.8 ms；航拍机位最好 7.0 ms，去掉后 1.1 ms。数字受争用影响，只作相对参考。
- `cargo test --locked -p agf-render --features gpu-tests` 全部通过（含旧 scene 14、outdoor_world_gpu 4、creative_vfx_gpu 4，新增 terrain_chunks_gpu 1 + 1 ignored 帧时）；`cargo test --locked --workspace` 88 passed / 0 failed / 2 ignored。

**剩余阻断**：程序化（未绑扫描层）地形着色在千米距离出现摩尔纹条带（噪声无导数滤波，网格路径同样存在）；远处空气透视仍是旧雾模型（B2-5）；近场与远景环接缝依赖生成器给出一致高度；尚未接入 world.json / 生成器输出（B2-2/B2-7）。

**下一步**：B2-2 的高度图接入 `TerrainHeightfield`；B2-5 大气；程序化地形着色按距离降频或改走扫描层。

## 2026-11-24 · 户外场景画质 Phase 0（扫描 PBR / 分层地形 / 程序化树木 / 级联阴影 / AgX）

**任务**：用场景质量门禁（`docs/12-agent-creative-pipeline.md` §6）度量并提升「溪谷村落」画质；本阶段为 Phase 0。

**实现状态**：
- 纹理：全材质 CPU mip 链 + 三线性 16x 各向异性（`agf-render/src/mips.rs`、`models.rs`）。
- 扫描 PBR 库：13 套 CC0（Poly Haven、ambientCG）43 MB，SHA-256 锁定并加载时校验；`tools/fetch_pbr_assets.py` 获取；`AGF_PBR_LIBRARY=off` 回退程序化预设；无新增 crate。
- 地形：5 层 1024² 数组纹理，去平铺、三平面岩石、高度混合（`outdoor.rs`、`outdoor.wgsl`）。
- 树木：`tree_gen.rs` 分枝骨架 + 树皮管 + 叶簇卡片，2 级 LOD；`Material.foliage`（双面、风动、透射、alpha-to-coverage）；村落现为 380 棵树、120 块岩石。
- 阴影：户外 4 级联 × 2048²；有界场景仍为单张整场景图。
- 光照/后期：`sun_color`、`sun_inscatter`、统一雾模型、`PostFx.agx`（AgX）、村落饱和度 ≤ 1.08、天空后绘制。
- 渲染代码：合并重复世界编码器为 `encode_world_into_linear`。

**执行记录**：
- `agf scene-gate` 评分（rubric /60），产物在 `docs/research/renders/{00-baseline,01-phase0-first,02-phase0-second,03-phase0-third}`（各含 `critique.md`、`gate.json`）：16 → 28 → 29 → 31。
- 帧耗时：2560x1440、4xMSAA、release、M1 Max；测量时另一进程占满 GPU，第 03 轮中位数 11.1–16.5 ms，**总览视角 60 fps 未验证**。方法：连续吞吐 + 消融（`Renderer::profile_skip`）。
- 测试：`cargo test --locked --workspace` 84 passed / 0 failed / 2 ignored；`cargo test --locked -p agf-render --features gpu-tests` 全部通过（scene 14、outdoor_world_gpu 4、creative_vfx_gpu 4、ui_gpu 1、ui_perf 1，另含新增 mips 2 项）；新增单测：`pbr_library` 2、`tree_gen` 2、`mips` 2。地牢场景像素测试未改基线即通过。

**剩余阻断**：总览视角 60 fps 未在无争用环境验证；评分 31/60 仍低于理想门槛。

**下一步**：GTAO、天空/IBL 环境光、SSR 或平面水面反射、降低地形着色器开销、房屋几何细节与杂物（clutter）。

## 2026-11-24 · 野外大世界开放场景（「溪谷村落」160m × 160m：天空云雪山 / 多生物群系地形 / 反射河湖 / 5.5 万株风吹草丛 / 中世纪村落与悬崖古堡）

围绕“有树有水有草、有半木村落/茅草屋/风车/木栈桥与悬崖红旗古堡的野外大场景”目标，纯 Rust + `wgpu` + `WGSL`（**0 新增 crate，`--locked` 不变**）补齐户外大世界专用渲染管线与中世纪建筑/植被资产库，并完成 5 机位 MCP 视觉自迭代。

| 工作块 | 实现状态 | 实测命令与结果 |
|---|---|---|
| 户外大世界 GPU 管线（`crates/agf-render/src/{outdoor.rs,outdoor.wgsl,lib.rs,lighting.rs}`） | 新增 `OutdoorScene` 按需挂载到 `Renderer::set_outdoor`（默认 `None`，既有 20 项场景测试逐像素零漂移）：① **解析大气天空 + 动态漂浮云穹 + HDR 太阳盘 + 360° 三层远景雪山**（`eval_sky_and_mountains` 同时供天空与水面倒影复用）；② **6 层世界空间程序化 PBR 高度场地形**（草甸 / Voronoi 鹅卵石村道 / 湿润河滩沙石 / 林地落叶 / 陡坡自动层理岩壁+苔藓 / 河床），双向参与方向光阴影（含大世界 140m 阴影聚焦框）；③ **动态菲涅尔反射河湖水面**（4 频滚动波纹法线、水深浅绿→深蓝透射、岸边动态浪花泡沫、静水湾睡莲与太阳高光闪烁）；④ **单 Draw Call GPU 实例化随风草丛**（3 片交叉曲面草簇，4 类植被：草甸 / 水岸芦苇 / 山坡金麦 / 野花，风浪摇曳 + 根部 AO + 逆光透射）。 | `cargo test --locked -p agf-render --features gpu-tests`：**24 passed / 0 failed**（新增 `outdoor_world_gpu` 4 项实机 Metal GPU 测试，验证 4× MSAA HDR、30,000 株实例化草、阴影、迷雾裁剪与 `draw_rge_ui` 缓存失效）；`cargo clippy --locked -p agf-render --no-deps --lib --test outdoor_world_gpu --features gpu-tests -- -D warnings` 零警告。 |
| 中世纪村落与多物种树林程序化 3D 资产（`crates/agf-assets/src/{mat_gen.rs,village_gen.rs}`） | 新增 9 套无缝户外 PBR 材质（`TudorPlaster`、`DarkTimber`、`ThatchRoof`、`SlateRoof`、`FieldstoneWall`、`RoughBark`、`LeafCanopyEmerald`、`LeafCanopyAutumn`、`WarmWindowGlow`，合计 15 套）与 17 套带挂点的确定性 GLB 模型：3 款都铎二层悬挑半木民居、2 款湖畔茅草农舍、悬崖石堡（圆角箭塔+城垛+红旗）、可实时旋转帆叶的风车（`sail_hub` / `hub_center`）、木栈桥与渔灯、系泊木舟、河谷石拱桥、石井、木轮手推车、多层级夏绿/金秋阔叶橡树、银桦树与河岸苔石。 | `cargo test --locked -p agf-assets`：**23 passed / 0 failed**（全部 15 套材质无缝拼接与全部 17 套模型 `audit_glb().valid == true`、接地与 SHA-256 确定性全部通过）。 |
| 「溪谷村落」160m × 160m 场景组装、自由漫游与 MCP 视觉自检（`crates/agf-client/src/{outdoor_world,ui_host,agent_session,main}.rs`、`examples/ui-showcase/tactical.ui.json`） | 组合 S 形河谷湖泊、192×192 地形（73,728 三角面）、**55,000 株**实例化草甸/芦苇/麦坡/野花、96 棵夏绿+秋红树、32 块河岸苔石、都铎半木广场、茅草湖畔村、2 座实时旋转帆叶风车、木栈桥与轻晃小舟、石拱桥、悬崖古堡与广场篝火；支持 `--world village --time day\|golden\|dawn` 启动、`WASD` 自由飞览、360° 拖拽环绕、点击地形贴地行走、抽屉内一键在「溪谷村落 ↔ 东塔地牢」及「晴日午后 / 暮金黄昏 / 晨雾微光」间无刷新切换，并保留烈焰火球/CoC 左轮开枪与物理建模配乐。 | 经 2 轮 `agf mcp` 5 机位实拍精修（抬头全景构图同时收入双风车+古堡+雪山+木栈桥、压降近景雾浓度、拓宽悬崖堡基并增强岩壁层理、加密至 55,000 株柔和草甸），`Village HUD` 视觉探针 **100.0 / 100**；全工作区 **100 passed / 0 failed**（2 ignored）；`cargo check --locked -p agf-cli --no-default-features` 通过；实拍成图留存 `examples/ui-showcase/previews/village-{overview-daylight,overview-golden,lakeside-closeup,alley-closeup,castle-river-closeup}.png`。 |

## 2026-11-24 · Agent 原生全栈创作管线（UE5 级 3D 光效 / 程序化 3D+PBR 建模 / 法术与 CoC 枪战 HDR 特效 / 纯数学物理建模音频）

> 注：后来的场景质量门禁将 Phase 0 之前的村落评为 16/60，下文“UE5 级”等描述不代表该评分。

经三方架构评审（[docs/12-agent-creative-pipeline.md](12-agent-creative-pipeline.md)，联合 Claude Fable `claude-fable-5-2` 与 Codex Astra `gpt-6.2-astra` 审查）后，三条核心工作流并行落地并完成全链路闭环集成，全程保持 **0 新增第三方 crate（`--locked`）**、6 生产 crate 边界与 `agf/0.1` 协议不破坏、纯 CPU `agf-cli --no-default-features` 编译通过。

| 工作块 | 实现状态 | 实测命令与结果 |
|---|---|---|
| 程序化 PBR 贴图与 3D 建模 IR（`crates/agf-assets/src/{mat_gen,mesh_gen,recipe}.rs`） | 新增 `agf-mat/0.1` 无缝 PBR 贴图生成器（6 套预设：`DungeonFlagstone`/`HammeredBronze`/`ObsidianRune`/`CharredOak`/`GlowingCoals`/`WeatheredMarble`，输出高度场 Sobel 法线、空腔 AO、glTF ORM 与 HDR 自发光）与 `agf-mesh/0.1` 确定性 3D 建模 IR（`Lathe`/`Box(bevel)`/`Cylinder`/`Sphere`/`Column`/`Extrude` 凹多边形耳切、`RepeatSpec`、glTF 空节点 `sockets`、0.0001m 量化 SHA-256 确定性 GLB、`audit_glb`/`normalize_glb` 及 JSON Pointer 级错误定位）；内置锻铜火盆、哥特槽纹大理石柱、符文黑曜石方尖碑、地牢石板地面与炭化橡木青铜书柜，升级 `recipe.rs` 扩展分发器。 | `cargo test --locked -p agf-assets`：**19 passed / 0 failed**；全部 3 套四向转台模型均通过 `audit_glb`（`valid: true`, `grounded: true`, `centered_xz: true`, `diagnostics: []`，火盆 1348 tris 含 `flame` socket、石柱 2636 tris 含 `torch_mount` socket、方尖碑 172 tris 含 `aura_center` socket）；预览见 `examples/ui-showcase/previews/mesh-{brazier,pillar,obelisk}-turntable.png`。 |
| UE5 电影级光效、Dual-Kawase HDR Bloom、ACES Filmic 与无状态 HDR VFX（`crates/agf-render/src/{lighting,post,vfx}.rs` + `*.wgsl`） | 在 `LIGHT_GROUP` binding 5 接入 `DynamicLightsGpu`（16 盏动态点光/聚光 + 确定性 CPU 多谐波闪烁 + 严格战争迷雾 `R8Uint` 零透光校验 + 半球 IBL/金属伪环境反射 + 指数高度雾）；新增 4 级 Dual-Kawase HDR Bloom + Narkowicz ACES Filmic 色调映射 + 暗角调色（`PostFx::diorama_hdr()` 按需开启，默认关闭保证既有 14 项场景测试逐像素零漂移）；新增 O(1) 确定性 `seek(t)` 分析式 HDR VFX（`BrazierFlame`、`ArcaneFireball` 三阶段奥术法阵+拖尾流星+爆裂冲击波、`CocGunshot` 1920s 左轮星芒+70ms 照亮全室闪光+曳光弹道+跳弹火星+漂浮硝烟）并自动汇入动态光源。 | `cargo test --locked -p agf-render --features gpu-tests`：**20 passed / 0 failed**（`scene` 14 + `creative_vfx_gpu` 4 + `ui_gpu` 1 + `ui_perf` 1）；`--release` `ui_perf` 稳态 `steady_ui_avg=0.85ms`、`steady_gpu_avg=3.81ms`、**总单帧 `4.66ms`**；2×3 分镜图见 `examples/ui-showcase/previews/vfx-{fireball,coc-gunshot}-storyboard.png`。 |
| 纯数学物理建模音乐、音效与无锁自适应播放（`crates/agf-assets/src/synth.rs`、`crates/agf-client/src/music.rs`） | 零外部采样文件、100% 纯 Rust 数学物理建模：8 种乐器（Karplus-Strong 鲁特琴/竖琴、拉弦大提琴、铜管号角、长笛、战鼓、教堂钟、暗色合唱铺底）+ 4-tap Hadamard FDN 混响 + `-1.0 dBFS` 真峰值限幅器；20s 8 小节 D-Dorian 三分轨自适应配乐（`base`/`explore`/`combat`）与 4 种物理音效（`coc_revolver_shot` 含弹壳落地声、`arcane_fireball`、`brazier_crackle`、`steel_sword_clash`）；内置 ITU-R BS.1770 声学探针与 800×360 双面板波形+声谱图 PNG；`AdaptiveStemSource` 无锁逐采样交叉淡入淡出。 | `dungeon_score`：`clipped_samples=0`、`true_peak_db=-1.15 dB`、`-9.6 LUFS`、无缝循环接缝 `-59.68 dB`；`coc_revolver_shot`：`crest_factor_db=21.33 dB`、`0 clips`；`arcane_fireball`：`crest_factor_db=13.82 dB`、`0 clips`；WAV 与声谱图留存于 `examples/ui-showcase/previews/audio/` 及 `audio-{score,gunshot,fireball}-spectrogram.png`。 |
| 统一 MCP 创作控制面与原生交互展示（`crates/agf-client/src/{creative,agent_session,ui_host}.rs`、`crates/agf-cli/src/mcp.rs`、`examples/ui-showcase/tactical.ui.json`） | `agf mcp` 扩至 15 个工具，新增 `rge_build_candidate`、`rge_preview`（3D 转台 / 2×3 特效静音分镜 / 音频声谱）、`rge_audio_play`；`rge_open`/`rge_screenshot` 支持 `ue5_hdr` / `vfx` / `time_s`；原生窗口启动自动以程序化 PBR 石板、4 根哥特石柱、5 座炭化橡木青铜书柜、2 座火焰火盆、1 座奥术方尖碑与 UE5 光效增强场景，底部行动栏与 `3D 视口` 抽屉直接驱动「烈焰火球」「左轮开枪」（含后坐力震屏）、「UE5 电影光效」「HDR Bloom 滑块」及「纯数学物理建模配乐 / 战斗情绪变奏」。 | 经 3 轮 MCP 静默视觉自检与精修（书柜顶面去高光噪点、抽屉 6 开关+3 滑块完整同屏），`UE5 Parchment HUD` 与 `Drawer cfg` 视觉探针均达 **100.0 / 100**；全仓测试 **91 passed / 0 failed**（`agf-assets` 19、`agf-core` 11、`agf-protocol` 4、`rge-ui` 8、`agf-render` 20、`agf-client` 28、`agf-cli` 1，2 ignored）；`cargo check --locked -p agf-cli --no-default-features` 通过；预览图见 `examples/ui-showcase/previews/ue5-{dungeon-showcase,fireball-live-hud,gunshot-live-hud,drawer-cfg}.png`。 |

**剩余开放项与下一步**：后续可按需接入 SoundFont（SF2）增强管弦音色作为纯数学链路的可选高保真后端；将程序化 3D/VFX/纯数学音频管线与《边镇冒险者》真实 RCL 战斗/检定事件联机绑定。

## 2026-11-24 · 古卷羊皮纸复杂皮肤鲁棒性压测：AI 概念图生成 → 资产拆解 → RGE 换肤管线升级 → MCP 闭环自迭代

围绕“从零用图像生成设计复杂中世纪泥金羊皮纸皮肤、拆解装载并压测引擎鲁棒性”的真实挑战，暴露并补齐了 5 项引擎级换肤/材质短板，实现**同一份 `tactical.ui.json` 节点树零改动**在「暗金黑曜石」与「中世纪泥金古卷羊皮纸」间单帧热切换。

| 工作块 | 实现状态 | 实测命令与结果 |
|---|---|---|
| 概念设计图生成与 12 件模块化 2D 资产拆解（`examples/ui-showcase/assets/parchment/`） | 生成 16:9 复杂概念设计图 `previews/parchment-concept-mockup.jpg` 及 3 张 `#00FF00` 绿幕模块化 2D 套件表；通过连通域切分 + 绿幕抗锯齿抠图去溢色（`G <= max(R, B)`）+ 无缝平铺化 + `agf asset defringe` + `agf asset infer-9slice` + `agf theme extract-palette` 产出 12 件带透明通道的 Retina PNG 资产（泥金手抄本页、铆钉黄铜毛边牌匾、缝线深棕皮质底栏、羊皮纸/浮雕皮质行动卡、中空黄铜星盘头像环、火漆印章 CTA、雕花橡木横梁、带红缎书签页、植物纹金箔分隔花饰、八向罗盘徽章、无缝小牛皮平铺底纹）。 | `agf asset infer-9slice` 全部 7 件九宫格资产自动推断角边成功；alpha 棋盘格人工目视复核零绿边；留存 `previews/parchment-concept-vs-engine.png`。 |
| 引擎鲁棒性 5 项升级（`crates/rge-ui`、`crates/agf-render/src/ui/`） | ① **主题驱动多图层与贴图覆盖**：`StylePatch` 新增 `image`/`track_image`/`fill_image`/`thumb_image`/`thumb_color`，`Theme` 新增 `class_layers`/`class_foreground_layers`，允许纯主题 JSON 注入九宫格底图、平铺底纹、自定义 WGSL 与前景徽章。② **非拉伸锚定装饰层**：`PaintLayer::Image` 新增 `size`/`align`/`offset`，可将罗盘徽章、火漆印章、中空星盘外环精准锚定并突破布局盒（三盒分离）。③ **GPU 无缝平铺与正片叠底修正**：`ImageFit::Tile` 与 `NineSliceSpec.tile_center` 在 `image.wgsl` 落地 1:1 物理像素平铺；修复 `BlendMode::Multiply` 在 `alpha < 1` 时的预乘混合公式避免泛白。④ **主题感知 RichText BBCode 与 Tooltip/Toast 换肤**：`RichPalette::from_theme` 读取 `bb_gold`/`bb_red`/`bb_green`/`bb_muted` 并纳入 `ShapeKey` 缓存键，解决浅色纸面上 `[gold]` 发白不可读问题；Tooltip/Toast 支持主题底色/九宫格贴图。⑤ **内置控件换肤与字体**：`Slider`/`Switch`/`ProgressBar`/`TabBar` 支持贴图轨道/激活标签/滑块旋钮及浅色去脏阴影；羊皮纸主题启用 `Songti SC` 宋体书法排版与自定义 `shaders/parchment_vellum.ui.wgsl` 纸张纤维/格线着色器；`ui_host` 按启动主题自动同步 `theme.parchment` 开关态。 | `cargo test --locked -p rge-ui`：8 passed（新增 `theme_class_layers_anchored_ornaments_tiled_image_control_skins_and_rich_palette`）；`agf-assets` 3 passed、`agf-core` 11 passed、`agf-protocol` 4 passed、`agf-render --features gpu-tests` 16 passed、`agf-client --lib` 25 passed、`agf-cli --bin agf` 1 passed（全工作区 **68 passed / 0 failed**，2 ignored）；纯 CPU `cargo check --locked -p agf-cli --no-default-features` 通过。 |
| `agf mcp` 静默自迭代与实机性能复验 | 通过自身 `agf mcp` 连续执行 3 轮无头 GPU 渲染→目视审查→修复（抽屉四角金箔与标题避让、底部行动经济单行防折行、火漆印章文字居中与缎带防裁切、`[gold]` 与按钮对比度提亮、暗金原主题回归检查与 1024×640 窄窗检查）。 | `FINAL_DEFAULT`、`FINAL_LOG`、`FINAL_CFG` 视觉探针均达 **100.0 / 100**（0 issues，0 WCAG AA 失败），`FINAL_INV_TOOLTIP` 96.0（0 AA 失败）；概念图全局像素相似度 `rge_diff_mockup` 达 **78.7%**；`--release` `ui_perf` 2560×1440 稳态 `steady_ui_avg=0.36 ms`、`total_avg=8.69 ms`；含 12 件资产+平铺+WGSL+全屏读回+探针的 `agf mcp` 帧均值 **44.66 ms**；成图留存 `examples/ui-showcase/previews/{parchment-grimoire-render,parchment-log-render,parchment-inv-render,parchment-default-render,parchment-concept-vs-engine}.png`。 |

## 2026-11-24 · RGE Agent 静默自迭代 MCP 引擎 + 地图点击移动 + 原生应用图标

按纯 Agent 控制引擎方向落地 **Playwright-MCP 风格后台静默 GPU 自迭代闭环**（`agf mcp`），并补齐演示地图点击移动与 macOS Dock / 跨端窗口应用图标。

| 工作块 | 实现状态 | 实测命令与结果 |
|---|---|---|
| 语义树 + Set-of-Mark + 真实帧缓冲视觉代码化（`crates/rge-ui/src/agent.rs`） | 实现 `semantic_snapshot()`（输出 Playwright-MCP 风格极简 YAML、UI 短号 `[ref=eN]`、可选 3D/2D 后端世界实体投影 `[ref=wN]`、源码 `class`/`bind` 映射与布局诊断）、`emit_som_overlay()`（GPU 原生 Set-of-Mark 编号框叠加）与 `visual_probe()`（直接采样真实 GPU RGBA 帧缓冲：穿透毛玻璃/3D 实测每个文字节点 WCAG 对比度、四角 HUD 占屏比与中心 3D 留白率、左右视觉重心平衡分、成图 Top-8 Hex 色板、越界/小点击区审计与 0–100 总分）。 | `cargo test --locked -p rge-ui`：6 passed。 |
| 纯后台静默常驻 GPU 会话与标准 MCP Server（`agf-client::agent_session`、`agf-cli::mcp`） | 新增 `agf mcp`（JSON-RPC 2.0 stdio MCP 2024-11-05，零弹窗不抢焦点），常驻离屏 `wgpu` 设备并暴露 12 个工具：`rge_open`、`rge_snapshot`、`rge_visual_probe`、`rge_screenshot`（全图/`som`/`crop`/`debug`/`states`）、`rge_act`、`rge_patch`（内存热修返回 `pixel_delta_pct` + `score_before→score_after`）、`rge_undo`、`rge_diff_mockup`（全局 + 4×3 分区热力图）、`rge_save` 与 3 个 AI 2D 资产工具。 | `cargo test --locked -p agf-client --lib`：25 passed（新增 `headless_agent_self_iteration_loop_detects_fixes_verifies_and_undoes` 实机验证低对比度自动发现→热修提分→SoM/局部裁剪→撤回）；`cargo test --locked -p agf-cli --bin agf`：1 passed（`mcp_jsonrpc_handshake_and_headless_self_iteration_loop`）；`cargo check --locked -p agf-cli --no-default-features` 通过；实测 `--release` 2560×1440 下单次 `rge_patch + 渲染 + 视觉探针` 耗时 **21.1 ms**，`SoM` 截图耗时 **29.2 ms**，实机产出见 `examples/ui-showcase/previews/agent-som.png`。 |
| 演示地图点击移动与原生应用图标（`agf-client::ui_host`、`app_icon`、`assets/icons/rge-app-icon.png`） | 制作 512×512 透明圆角暗金二十面骰图标，macOS 启动时通过 AppKit `NSApplication.setApplicationIconImage:` 动态替换 Dock 黑底 `exec` 图标（Windows/Linux 同步设置 `with_window_icon`）；离线战术演示接入 `cam.ground` 地板点击行走（平滑步进、脚步起伏、自动转向目的地、实时更新移动尺数与富文本战报）以及中文自由意图（“往前走/向门走”等）响应。 | `--release` 编译零警告通过，全工作区 **66 passed / 0 failed**（2 ignored）。 |

## 2026-11-24 · RGE 界面引擎 M3（Godot 级控件、组件模板、3D 视口交互与 F3 实时检查器）

将 `rge-ui` 全面补齐至 Godot Control 级原生体验，覆盖富文本、网格行囊、滑块/开关/分页/动态滞后血条、悬浮 Tooltip/Toast、组件预制体复用、3D SubViewport 拖拽旋转/缩放/拾取与内置 F3 实时检查器。

| 工作块 | 实现状态 | 实测命令与结果 |
|---|---|---|
| Godot 级控件与组件模板（`crates/rge-ui`） | 新增 `Grid` 多列布局、`RichText`（BBCode `[b]`/`[color=...]`/`[gold]`/`[red]`/`[green]`/`[muted]` 分段着色与加粗）、`Slider` 拖拽滑块、`Switch` 弹性开关、`ProgressBar`（含受击延迟掉血拖尾）、`TabBar` 自动显隐分页、`Tooltip` 悬浮延迟淡入+自动边界防裁切、`Toast` 浮动通知、`ease_out_back`/`ease_out_cubic` 补间动画，以及 `components` + `"use"`/`"props"` 预制体模板展开与 `swap_theme` 无刷新换肤。 | `cargo test --locked -p rge-ui`：6 passed（新增 `m3_godot_controls_components_richtext_tooltip_and_inspector`）；全工作区 64 项测试零警告通过。 |
| 3D SubViewport 交互与 F3 实时检查器（`agf-render`、`agf-client`） | `agf-render` 静态 3D 缓存键补齐 `Environment` 光照与阴影哈希；`ui_host` 与 `live_ui` 接入 `<Viewport>` 拖拽旋转/平移、滚轮缩放、点击 3D `Camera::pick` 射线拾取并动态驱动 `WorldAnchor` 3D 浮标跟随；新增内置 `F3` Godot 风格实时检查器（实时 FPS、CPU/GPU 耗时、60 帧矢量折线图、悬停节点属性与 SceneTree 节点树）。 | `--release` 基准（132 节点含毛玻璃+Arc+12 格行囊+3D）：`steady_ui_avg=0.32 ms`、`steady_gpu_avg=3.42 ms`、**总单帧 `3.74 ms`**；60 帧实机窗口 `RGE_UI_LIVE_TEST=60`：`p50=1.13 ms`，6 次交互生效。 |
| Godot 级 CRPG 战术工作台演示（`examples/ui-showcase/`） | 集成 4×4 手绘 AI 道具表 `objects.png`，以 `InventorySlot` 组件模板渲染 4×3 行囊网格+富文本 Tooltip；工作台 3 分页串联富文本战报/中文意图输入、装备行囊、以及实时驱动底层 `wgpu` 3D 投影/方向光阴影开关/太阳方位角滑块/摄像机缩放与热换肤。 | 4 态 Contact Sheet、装备行囊页与 3D 视口设置页离屏渲染全 0 诊断；已保存至 `examples/ui-showcase/previews/{contact-sheet,hud-obsidian,workbench-inventory,workbench-viewport}.png`。 |

## 2026-11-23 · RGE 界面引擎 M2（毛玻璃、解析矢量、文本编辑、Contact Sheet 与实机联机接管）

在 M1 声明式引擎与 2ms 级性能优化的基础上完成 M2 全量交付：原生毛玻璃、解析矢量圆环/连线、桌面级文本编辑与动态数据绑定、Agent 多状态 Contact Sheet，以及 `rge-ui` 零 `egui` 接管真实 `agf/0.1` HTTP POST + SSE 联机后端。

| 工作块 | 实现状态 | 实测命令与结果 |
|---|---|---|
| 毛玻璃 `BackdropBlur` 与解析矢量管线（`crates/agf-render/src/ui/`） | 新增 `blur.wgsl`（半分辨率 2-Pass 可分离高斯模糊 + 圆角裁切合成）与 `vector.wgsl`（解析 SDF 抗锯齿 `Arc` 环形进度/光环与 `Line` 胶囊线段）；在 `examples/ui-showcase/tactical.ui.json` 与 `live_hall.ui.json` 启用毛玻璃面板与头像金红渐变 `Arc` 能量环。 | `cargo test --locked -p agf-render --features gpu-tests`：16 passed（14 既有场景 + `ui_gpu` 覆盖 Blur/Arc/Line/Quad/Shadow/Glyph/CustomShader/Viewport + `ui_perf`）；`--release` 基准实测 `steady_ui_avg=0.24 ms`、`steady_gpu_avg=1.79 ms`、**总单帧均值 `2.03 ms`**；实机 60 帧 macOS 窗口 `RGE_UI_LIVE_TEST=60`：**`p50=0.82 ms`、`p95=2.87 ms`**，6 次交互全部触发。 |
| 桌面级交互与响应式数据绑定（`crates/rge-ui`） | 实现 `InputCursor` 选区/光标移动/Delete/Home/End/全选/剪贴板复制剪切粘贴、`Shift+Enter` 多行输入与 IME 预编辑下划线；滚动惯性与自动滚动条；弹窗/抽屉淡入 `appear_t` 与 `Escape` 先失焦再关顶层弹窗；节点支持 `bind_text` / `bind_visible` / `bind_width` / `bind_progress` 与 `UiEngine::set_data`；修复点击按钮未清除输入框焦点的交互缺陷。 | `cargo test --locked -p rge-ui`：5 passed（新增 `m2_text_editing_selection_clipboard_and_escape_modal`、`m2_data_bindings_backdrop_blur_and_vector_arc`）。 |
| Agent `--states` Contact Sheet（`agf-client::ui_host`、`agf-cli`） | `agf ui render --states "default,hover:...,toggle:..."` 单次离屏渲染多状态并自动拼合 2×2 `contact_sheet.png` 与逐状态诊断摘要，供 Coding Agent 一次读图审查多交互态。 | `./target/release/agf ui render ... --states "default,hover:btn_sword,toggle:pause_modal,toggle:narrative_drawer"`：4 态全 0 诊断，输出留存于 `examples/ui-showcase/previews/contact-sheet.png` 与 `hud-obsidian.png`。 |
| 真实 `agf/0.1` 联机宿主接管（`agf-client::live_ui`、`live_hall.ui.json`） | 新增 `LiveUiController` 与 `run_live_ui_window`，`agf-client --ui ... --connect URL` 直接通过 `rge-ui` 驱动真实 HTTP POST + SSE `LiveGame`：`<Viewport>` 点击 3D/2D 射线拾取（`Camera::pick`）、选中实体自动生成动态操作按钮与世界锚点浮标、权威日志+流式草稿实时同步、中文自由文本原样提交 `text_intent`；配套一键启动脚本 [启动界面联机演示.command](../启动界面联机演示.command)。 | `cargo test --locked -p agf-client --lib`：24 passed（2 ignored），新增 `live_ui::tests::live_ui_connects_clicks_3d_door_runs_action_and_sends_chinese_text` 实连 `examples/hall_backend.py`，完整验收 3D 选门→点动态“打开”按钮→`revision` 推进且门变为 `open`→中文自由行动写入权威日志；纯 CPU `cargo check --locked -p agf-cli --no-default-features` 通过；预览图见 `examples/ui-showcase/previews/live-hall.png`。 |

**剩余开放项与下一步（M3）**：Windows / Linux / Android 跨端实机验证与触摸/系统 IME 复验；将《边镇冒险者》完整 RCL 战斗/角色卡 HUD 迁移到 `rge-ui`；引入组件化模板（`<Component>` / 插槽复用）与可编辑节点检查器。

## 2026-11-23 · RGE 声明式界面渲染引擎（v0.3 M1 + AI 资产/Agent 工具链）

围绕“面向 AI 生成 2D 美术与 Coding Agent 的原生声明式界面渲染引擎（路线 B）”完成首轮垂直切片，保留既有 `agf/0.1`、`agf-content/0.1` 与全部回归基线不变。架构规格见 [11-ui-engine.md](11-ui-engine.md)。

| 工作块 | 实现状态 | 实测命令与结果 |
|---|---|---|
| 纯 CPU 声明式 UI 内核（`crates/rge-ui`） | 已实现 `rge-ui/0.1` 文档/主题、三盒分离（`layout_rect` / `visual_outset` / `hit_shape` 含 `AlphaMask`）、Taffy Flexbox/Grid/Stack 布局、Cosmic-Text 高 DPI 中文排版、交互状态机/IME 光标区/补间动画、扁平 `DisplayList` 与结构诊断（溢出/截断/重叠/对比度）。零 GPU/窗口依赖。 | `cargo test --locked -p rge-ui`：2 passed（三盒溢出、视口穿透、弹窗切换、AlphaMask 不规则命中、中文截断诊断）。 |
| 自研 GPU UI 渲染器（`crates/agf-render/src/ui/`） | 新增 5 条 instanced WGSL 管线：`quad.wgsl`（SDF 圆角/渐变/描边/圆角裁剪）、`shadow.wgsl`（解析高斯投影）、`image.wgsl`（图集子矩形/GPU 九宫格 9-Slice/Alpha 遮罩/去色滤镜/Normal·Additive·Multiply 混合）、`glyph.wgsl`（2048×2048 物理像素动态字形图集）、`custom_header.wgsl`（受校验的自定义 UI 片段着色器，坏着色器报错并保留旧管线）；支持将 2D/3D 场景作为 `<Viewport>` 合成进 UI 树任意位置。 | `cargo test --locked -p agf-render --features gpu-tests`：原有 14 项 + 新增 `ui_gpu` 共 15 passed（Apple M1 Max / Metal）。 |
| AI 资产加工与 Agent UI 工作台（`agf-assets::ui_tools`、`agf-cli`、`agf-client::ui_host`） | CLI 与 `agf agent stdio` 同步接入 `asset.defringe`、`asset.slice_sheet`、`asset.infer_9slice`、`theme.extract_palette`、`ui.inspect`、`ui.render`（含 `--debug layout,9slice,overflow,hit` 与 `--scene-project` 实景合成）、`ui.diff_mockup`、`ui.simulate`。原生窗口壳支持 `agf-client --ui ...`、实时文件热重载、原生 IME 与 F2 排版诊断叠加层。 | `cargo test --locked -p agf-assets -p agf-core -p agf-protocol` 与 `cargo test --locked -p agf-client --lib`（23 passed, 2 ignored）零回归；`cargo check --locked -p agf-cli --no-default-features`（纯 CPU 构建）通过；实跑 `asset.infer-9slice`（`deckle.png` 推断出 `[19,19,19,19]`）、`asset.slice-sheet`、`theme.extract-palette`、`ui.render`（2560×1440 2× Retina）、`ui.simulate`（悬停/弹窗/中文输入提交 12 步全过）、`ui.diff-mockup` 与 `agf agent stdio`。 |
| 旗舰交互演示（`examples/ui-showcase/`） | 复用 AI 生成的毛边羊皮纸 `deckle.png`、头像表 `portraits.png`、动作图标条 `ink-actions.png` 与 2 份自定义 WGSL（金色流光 + 舞台暗角），提供暗金/羊皮纸两套可一键切换主题与双点启动脚本 [启动界面引擎演示.command](../启动界面引擎演示.command)（已切换 `--release` 并预编译）。 | 离屏实机渲染输出留存于 `examples/ui-showcase/previews/`。实机性能修复：`TextEngine` 补齐 `measure`/`shape` 缓存与快速系统字体加载、`UiRenderer` 缓存图片/自定义着色器 BindGroup、静态 3D `<Viewport>` 缓存、`winit` 事件循环合并指针移动与 16ms 节流、子图标点击冒泡至父按钮；2560×1440 稳态单帧耗时由 **1,202.83 ms（Debug）** 降至 **16.54 ms（Debug，`steady_ui_avg=1.26 ms`）** 与 **2.17 ms（Release，`0.22 ms CPU + 1.95 ms GPU`）**；真实原生 macOS 窗口 60 帧交互实测 `RGE_UI_LIVE_BENCH`：`p50=1.22 ms`、`p95=5.88 ms`，6 次弹窗/抽屉/图标冒泡点击全部生效。 |

**剩余开放项与下一步**：实机原生窗口的真人交互/跨平台（Windows/Linux/Android 触摸与真实 IME）尚未跨端复验；`BackdropBlur`（毛玻璃 Kawase 降采样）、多行文本编辑选区/剪贴板、以及用 `rge-ui` 全面接管 `LiveHall` 与《边镇冒险者》完整 HUD 留在 M2–M3。

## 当前续做位置 · 2026-11-22

### 本轮候选版与验收范围

本轮以 Android 有线实机、Windows/DX12 和 macOS/Metal 原生桌面、Linux 软件 Vulkan 分别登记。平板实际安装的 APK 有 9 项 GPU 实测及 7 组系统画面/GPU 配对。后续源代码增加了图集、UI 混合、模型材质和上传回滚等检查，Mac、Windows 和 Linux 候选各实跑 14 项。新源码另外完成 Android 离线构建，两份 APK 身份分别记录。补齐 X11 运行库后又复验了 WSLg 的 XWayland，进程退出码为 1；可复核的 Linux 原生输入和窗口来自虚拟 X11 桌面。

[机器可读总报告](../../../code2-support/rge/records/presentation-content.YjaHDu/candidate/qualification.json) · [Android 已实测 APK](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/AGF.apk) · [Mac 玩家包](../../../code2-support/rge/records/presentation-content.YjaHDu/candidate/macos/player) · [Windows 玩家包](../../../code2-support/rge/records/presentation-content.YjaHDu/windows-candidate-final/player) · [Linux 玩家包](../../../code2-support/rge/records/presentation-content.YjaHDu/linux-matrix-bundle/player.tar.gz) · [WSLg 桌面回执](../../../code2-support/rge/records/presentation-content.YjaHDu/linux-xwayland-final/window-interactive.json)

Android 已完成 USB 实机验收。安装包内的 Rust 渲染器在 Adreno 830 上以 Vulkan、4× MSAA 绘制 3040×1904 画面。七个关键帧各有一张 GPU 读回和一张系统截图。2D 开门成功，3D 锁门时保留原状态；系统退到后台再回来后仍可选门、切换视图及提交指令。GPU 独立程序九项通过，其中一项在计算着色器内读取 168 个值，覆盖相机、物体、材质与关节的字段和数组步长。[可安装 APK](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/AGF.apk) · [玩家动作](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/player/report.json) · [九项 GPU 测试](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/gpu/report.json)

桌面与平板使用同一版 GPU 数据布局。四种宿主记录依次为 160、128、64、64 字节。模型管线在第 0 组绑定相机和骨骼，第 1 组绑定材质及贴图，第 2 组绑定光照。物体变换和着色参数经过实例缓冲。当前缓存布局版本为 2；两种视图均在相同画质下比对了参考与优化输出。[Metal 套件](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/tests.log) · [DX12 套件](../../../code2-support/rge/records/presentation-content.YjaHDu/win-final/gpu-tests.log)

联机流在解码后按条数和原始数据字节计量。受控暂停读取方时分别达到 256 条（61,332 字节）和 7 条大消息（14,681,730 字节）；下一条会超过上限。独立后端的 2,050 条突发使真实客户端丢弃旧流、请求完整快照、重新达到 Ready，之后开门一次，后端仅收到一次提交。表现事件的 TTL 从完整消息抵达时计时。在后端暂扣回执的测试里，操作面板在 1.15 ms 内排出“正在提交”，此时门仍然关闭。这个测点在 UI 绘制列表，未计入屏幕扫描时间。[两个上限](../../../code2-support/rge/records/presentation-content.YjaHDu/backlog-real-stream-fixed.log) · [断流及后续行动](../../../code2-support/rge/records/presentation-content.YjaHDu/bounded-live.log) · [UI 等待反馈](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/pending/slow_submit-ea15c753-0639-42ef-8dae-f087b72d6753/feedback.json)

在 1080p 固定负载下，RTX 5080 / DX12 的 2D、3D 帧间隔 p95 为 5.56、5.25 ms。M1 Max / Metal 对应为 18.59、18.92 ms，均高于 16.7 ms 预算。Mac 等待下一张可绘制表面的 p95 为 17.34、16.32 ms；世界绘制 pass 的 GPU p95 为 10.33、0.72 ms。各段按各自样本统计，帧间隔终点为应用调用呈现。Windows 使用 Mailbox，Mac 使用 FIFO；不同呈现模式的结果仅作各自平台验收。[按阶段的样本汇总](../../../code2-support/rge/records/presentation-content.YjaHDu/current/frame-pacing.json) · [Mac 显示条件](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/display-conditions.json) · [Windows 桌面输入](../../../code2-support/rge/records/presentation-content.YjaHDu/win-final/input/run.json)

开发包从测试项目的工作目录解析 suite 与资产。CLI 和 stdio 的测试命令返回 `agf-tool/0.1`，证据目录中的 `run.json` 保留 `agf-test/0.1`。取消真实 CLI 后，测试执行器记录 blocked 并关闭受其管理的子进程。超时和取消分别取证。从 Python 参考解释器逐步核对正式 Rust 重放的序号、revision、Ready、可见对象和表现次数，涵盖正常流、重复流、重放转 live、序号缺口及事务末项失败。[取消和超时](../../../code2-support/rge/records/presentation-content.YjaHDu/owner-controls/checks.json) · [命令结果](../../../code2-support/rge/records/presentation-content.YjaHDu/tool-envelope.json) · [逐步差分](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/trace-reference)

当场景文件写坏后，联机和离线玩家均保留上一代场景。联机玩家仍能在原后端开门，等待最新内容的截图则返回加载错误。原文件修复后，截图恢复就绪，门保持打开。客户端在叙事草稿和正式日志中都显示了“书房门已经开了。”这条测试文本，两个时刻门的权威状态均为关闭。后端私有证人既没有进入渲染状态，也没有出现在玩家面板、日志或 inspect 中。[热更新与恢复](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/complete-reload.log) · [玩家观察记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/visibility) · [后端权限记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/backend-visibility.log)

### 原生输入、显示器及本轮修复

Windows 使用已配置的微软拼音。系统候选栏显示首选“你好”，先前取消的拼音未提交，选择候选时仍未产生 POST，按回车后独立后端仅收到一次“你好”。最小化再恢复后沿用了同一玩家进程。首次启动暴露了示例后端按 Windows 本机 GBK 解码 UTF-8 JSON 的问题，修正文件读取后，在相同区域设置下复验成功。[候选窗](../../../code2-support/rge/records/presentation-content.YjaHDu/current/windows-ime-painted/candidate-detail.png) · [提交与窗口恢复](../../../code2-support/rge/records/presentation-content.YjaHDu/current/windows-ime-painted/report.json) · [默认编码复验](../../../code2-support/rge/records/presentation-content.YjaHDu/current/ime-utf8-verified.log)

Mac 在两块物理显示器上分别移动同一玩家窗口，测试了 540×380 和 720×460 两种逻辑大小，并检查 GPU 目标、UI 缩放与恢复后的实际画面。两块屏都报告 2× 缩放。另向默认系统音频端点提交一次 4,000 样本的短音效，设备消费约 169 ms，同一事件未重复播放。听感尚待人工确认。[两屏、尺寸和恢复](../../../code2-support/rge/records/presentation-content.YjaHDu/current/mac-displays/report.json) · [系统音频回执](../../../code2-support/rge/records/presentation-content.YjaHDu/current/actual-audio.log)

Linux 在 Xvfb 虚拟 X11 桌面中用 winit 打开了 1080×700 原生窗口，软件 Vulkan 绘制了档案室，开发包在该桌面完成两例输入、十条断言。首次窗口失败定位到系统缺少 X11 键盘动态库；两份 Ubuntu 运行库经发行版摘要核对、解压至测试专用目录后可运行。WSLg 自身的 Wayland 连接在建立事件循环时被对端重置。[窗口图](../../../code2-support/rge/records/presentation-content.YjaHDu/current/linux-virtual-x-fixed/window.png) · [Linux 输入](../../../code2-support/rge/records/presentation-content.YjaHDu/current/linux-input/input/run.json) · [Wayland 原始错误](../../../code2-support/rge/records/presentation-content.YjaHDu/linux-qualified/window.log)

GPU 实测发现，一个双纹素的线性过滤图集帧在边缘混入相邻帧，首轮本应为蓝色的位置实际读到 RGB (174, 0, 200)。修复后裁切边界按半个源纹素延展，内部保持原采样比例，完整纹理与 nearest 仍走原来的两个三角形。另在真实 GPU 对照了世界色彩转换后的 UI 混合、透明网格的远近顺序与正反面、非均匀缩放后的法线和上传失败时的上一帧。坏纹理在占用新槽位前被拒，设备无验证错误；修复内容后可继续提交。[原失败](../../../code2-support/rge/records/presentation-content.YjaHDu/current/atlas-before.log) · [14 项 Metal 测试](../../../code2-support/rge/records/presentation-content.YjaHDu/current/material-and-upload.log) · [玩家内容代数](../../../code2-support/rge/records/presentation-content.YjaHDu/current/device-content-gate.log)

联机测试还把真实开门产生的 SSE 消息、POST 的行动与 ID、终态结果及效果 ID 录入公开测试记录。用原消息进行 CPU 重放，最终可见视图、命令结果集合和实际播放的效果 ID 与联机客户端一致；再补发旧流没有新增效果。[CPU 与真实连接](../../../code2-support/rge/records/presentation-content.YjaHDu/current/semantic-wire.log) · [原始流与逐步状态](../../../code2-support/rge/records/presentation-content.YjaHDu/current/semantic-wire)

当前 Mac 的 30 分钟稳定性记录包含 107,783 个应用呈现间隔，452 次场景切换和 453 次本地选择。选择到呈现调用的 p95 为 36.68 ms，两个地点各自的资源计数始终返回同一组值，进程峰值 / 结束驻留内存为 178.8 / 162.2 MB。离线候选版另外完成了全部九套、13 个 case、49 条断言，以及边镇 31 项回归与独立存档启动。[原生长测](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/bench_session/bench.json) · [候选用例](../../../code2-support/rge/records/presentation-content.YjaHDu/candidate/macos/suites) · [边镇启动画面](../../../code2-support/rge/records/presentation-content.YjaHDu/candidate/macos/dnd-window.png)

两组相同画质的 Mac 对照保留了所有未达标结果。在 FIFO 下把允许排队的帧数由默认值降为 1，没有让 2D 或 3D 达到 16.7 ms。将同一 1080p 负载明确移到 120 Hz 内屏，2D / 3D 的 p95 为 17.29 / 19.02 ms；60 Hz 外屏分别为 18.54 / 19.13 ms。对照只调整了独立测量程序，玩家继续采用平台默认队列配置。[FIFO 原始对照](../../../code2-support/rge/records/presentation-content.YjaHDu/current/metal-fifo/comparison.json) · [逐屏结果](../../../code2-support/rge/records/presentation-content.YjaHDu/current/monitor-check/results.json) · [wgpu 的 Metal 队列映射](https://docs.rs/wgpu/30.0.2/wgpu/type.SurfaceConfiguration.html)

候选构建的同步负载同样保留失败结果。固定 1,000 个对象、20 批/秒、每批更新 100 个对象；两次各 1,200 个样本的 p95 为 2.567 和 2.400 ms。第二次确认本机无 Rust 编译进程，拆分测点中解码加校验的 p95 为 1.701 ms，原子应用为 0.782 ms。前一构建曾达到 1.825 ms；当前候选的 2 ms 预算继续开放。[候选首轮](../../../code2-support/rge/records/presentation-content.YjaHDu/candidate/macos/bench_sync/bench.json) · [复核](../../../code2-support/rge/records/presentation-content.YjaHDu/candidate/macos/bench_sync-after-builds/bench.json) · [环境](../../../code2-support/rge/records/presentation-content.YjaHDu/candidate/sync-conditions.json)

Windows 的长测首次在内存采样处退出，原因是原测量器调用了 Unix 的 ps。改为读取 Windows 当前进程工作集后，DX12 原生窗口跑满 1,800.00 秒，留下 551,294 个应用呈现间隔、452 次地点切换和 453 次选择反馈。选择到应用呈现的 p95 为 21.10 ms，资源计数按地点重复，进程工作集峰值 / 结束为 211.7 / 144.7 MB。Windows 和 Mac 的 GPU 驻留字节都未采集。Windows 带真实 GPU 时间戳的 1080p / 4× MSAA 两个固定负载，应用帧间隔 p95 为 5.53 / 5.19 ms。[首次退出](../../../code2-support/rge/records/presentation-content.YjaHDu/current/windows-perf/bench_session.log) · [Windows 原生 30 分钟](../../../code2-support/rge/records/presentation-content.YjaHDu/current/windows-session/bench_session/bench.json) · [Windows 2D](../../../code2-support/rge/records/presentation-content.YjaHDu/current/windows-perf/bench_2d_small/bench.json) · [Windows 3D](../../../code2-support/rge/records/presentation-content.YjaHDu/current/windows-perf/bench_3d_small/bench.json)

### 跨平台玩家验收

| 平台 | 本轮实际运行 | 尚待验收 |
|---|---|---|
| 联想拯救者 Y700（TB322FC），Android 16 / API 36，Adreno 830 | 通过 USB 安装 arm64 测试包。3040×1904、Vulkan、4× MSAA。离线可切换 2D/3D；触摸点选同一 `archive-gate`，2D 独立后端批准开门、revision 0→1，3D 锁门被拒、仍为 0。返回桌面直至 Activity 停止，再切回应用后 Vulkan 资源代数由 1 变为 2；同一进程保留了选择，仍能用触摸来回切换视图并执行行动。系统截图与 GPU 读回分别留存，七组证据都校验了图像摘要。点按本机英文软键盘后，后端实收原文 `agf`。 | 中文候选词人工验收、音频、长期性能和其他安卓设备。 |
| Windows，RTX 5080 / DX12 | GPU 探针、公共 Tiled 场景和 GLB 模型捕获通过。首次 SSH 会话 0 建窗口失败；转到已登录用户桌面会话 1，同一可执行文件完成 3D 窗口呈现并正常退出。正式输入套件另在桌面窗口实际执行两例、十条断言；离线包从临时工作目录启动。RTX 5080 的前一版固定 2D/3D 负载分别达到 5.55 / 5.19 ms 的 p95。 | 人工可读性、真人鼠标与听感。微软拼音候选选取和取消已实测。 |
| macOS，M1 Max / Metal | 从独立玩家目录启动原生窗口，从开发包运行联机玩家窗口输入套件。边镇正常启动入口用独立存档生成新画面。 | Mac 系统中文输入法、不同缩放倍率之间的跨屏切换、两项固定负载的 p95 帧间隔。 |
| Linux，Windows 上的 WSL2 / Vulkan | llvmpipe 软件适配器完成离屏 GPU 实测，虚拟 X11 原生窗口与输入测试均通过。 | Linux 硬件 GPU、直接物理桌面及真人输入法。 |

[安卓整套报告][android-run] · [安卓 3D 系统截图][android-frame] · [Windows 桌面运行][win-native] · [Windows 2D 帧间隔](../../../code2-support/rge/records/presentation-content.YjaHDu/windows-qualified/bench_2d_small/bench.json) · [Windows 3D 帧间隔](../../../code2-support/rge/records/presentation-content.YjaHDu/windows-qualified/bench_3d_small/bench.json) · [Windows 实际画面][win-frame] · [Linux 测试][linux-tests] · [Mac 离线窗口][mac-kit-frame] · [开发包运行][mac-kit-test] · [边镇启动][rcl-window]

**安卓 GPU 实测。** 直接在 Y700 上运行与桌面相同的渲染测试程序，当时的八项全部通过；新增布局探针后的九项结果见上文。首轮七项通过，唯一失败点是两纹素之间的红色分量。保留原始读回后核对整段颜色梯度，Adreno 报告纹素坐标小数精度为 8 位。在原采样点，连续权重预期为 12，八位定点截断的预期为 0，设备实测为 0。现在用同一个采样模型检查全部 14 个位置，保留原来的两个位置及逐通道容差。程序同时检查 alpha 遮罩、阴影、迷雾、MSAA、坏 shader、旧句柄和受控设备重建。[首轮失败](../../../code2-support/rge/records/presentation-content.YjaHDu/android/gpu-oracles/gpu-tests.log) · [实际梯度](../../../code2-support/rge/records/presentation-content.YjaHDu/android/sampler-probe/samples.png) · [设备精度](../../../code2-support/rge/records/presentation-content.YjaHDu/android/sampler-limits.json) · [八项实测](../../../code2-support/rge/records/presentation-content.YjaHDu/android/qualified/gpu/report.json) · [系统键盘回执](../../../code2-support/rge/records/presentation-content.YjaHDu/android/keyboard/submitted.json) · [Khronos 采样规则](https://docs.vulkan.org/spec/latest/chapters/textures.html)

**稳定性与帧率。** Mac 在 1920×1080、4× MSAA 下完成 1,800 秒离屏 Metal 运行，记录 452 次完整场景切换。两个场景的资源计数稳定，后半程 RSS 为 55.1–55.5 MB，未取得 GPU 驻留字节数。选择到 GPU 完成的 p95 为 24.92 ms。原生窗口 3D 的帧间隔 p95 / p99 为 12.76 / 17.80 ms；2D 首轮为 18.76 / 21.9 ms，p95 超过 16.7 ms 预算。开启临时显示器保活后的 2D 完整复测共 3,590 个样本，p95 / p99 为 19.56 / 20.83 ms，仍超过 p95 预算。前几次原生长测遇到系统遮挡超时。保持显示器唤醒后，原生 Metal 窗口实跑 1,800.01 秒、107,520 个呈现间隔、452 次场景切换。453 次选择反馈的应用级 p95 为 36.59 ms，测点在调用呈现之后；两地的网格、纹理、姿态资源计数稳定，RSS 峰值 174.0 MB、结束 155.1 MB。离屏记录只覆盖 GPU 完成时刻。[原生 30 分钟](../../../code2-support/rge/records/presentation-content.YjaHDu/native-session-display-awake/bench.json) · [离屏稳定性与内存][stable-run] · [3D 帧间隔][bench3d] · [2D 首轮][bench2d] · [2D 复测](../../../code2-support/rge/records/presentation-content.YjaHDu/native-2d-awake/bench.json)

**网格生命周期（M2-01 / M4-05）。** 上传的网格现在带 GPU 设备标识和可复用槽位的版本。移出场景后旧句柄失效，即使重新加载相同网格也不能取到新资源。真实 GPU 测试复验重载像素一致、失效句柄和跨设备错误。[测试记录](../../../code2-support/rge/records/presentation-content.YjaHDu/release-review-rust.log)

**测试工具。** 九套实施版用例实际执行 13 个 case、49 条断言。原生 Metal 窗口的中文输入框保留前后空格和 Shift+Enter 换行，聚焦输入框时 W 不移动地图，焦点移回地图后 W 生效。故意错色后在同一断言重现失败，planned fixture 返回 blocked。两张真实灰阶与透明混合图已生成基线提案，错误审批摘要会被拒绝，候选仍待人工审阅。一次性测试库另用故意改错的图片验收了逐通道比较、差异图和脱离原基线库的失败重放。[比较器验证](../../../code2-support/rge/records/presentation-content.YjaHDu/qualified-visual-controls.log)[九套运行][nine-suites] · [Windows 桌面输入](../../../code2-support/rge/records/presentation-content.YjaHDu/windows-qualified/input/run.json) · [故障重放][negative-run] · [基线提案][proposal] · [错误摘要][negative-review]

**可见区域（M4-03 / G-15）。** 两种视图的世界片元按地图坐标读取 `R8Uint` 网格，未探索区域显示黑色，已探索区域在线性色彩空间保留 25% 亮度，界面单独合成。网格最大为 256×256，取整、越界与交互对象过滤使用同一空间约定。公开装饰受片元遮罩控制，动态对象仅在可见格参与拾取，横跨隐藏格的路径不提交给叠加绘制。非零原点、非单位格距、四个独立像素、两种显示转换及去掉网格后恢复均在 GPU 上通过。[渲染测试](../../../code2-support/rge/records/presentation-content.YjaHDu/fog-final-workspace.log)

**从空目录制作交互内容（M5-04）。** 用正式初始化入口生成项目，增加温室活板门 prefab 和新的对象 ID，cook 后将同一客户端接到读取该项目的独立服务。在 2D、3D 分别点击活板门，确认后端只打开新门，原书房门保持关闭。[实际点选与状态测试](../../../code2-support/rge/records/presentation-content.YjaHDu/authored-object.log)

### M0–M6 实施任务索引

每行列出该任务已有的运行证据及其适用范围。“已验”只适用于该行的明确合同。在末列写明未完成条件的任务继续开放。各平台、人工判断和真实 RCL 的要求独立登记。

[115 项产品、协议、工具、GPU、故障与 RCL 合同逐项索引](../../../code2-support/rge/records/presentation-content.YjaHDu/current/contract-index.json)按 PR、CT、AT、T、G、F 和 IN 的原编号列出测试内容、状态和证据。

| 任务 | 本次候选版的结果 | 证据与待验条件 |
|---|---|---|
| M0-01 | 已验，workspace、构建和 CPU 核心依赖 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/startup-clippy.log) |
| M0-02 | 已验，Schema 正反例与 Rust wire 解码分别执行 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/rig-workspace.log) |
| M0-03 | 已验，确定性 CPU 重放和逐消息状态对照 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/trace-reference) |
| M0-04 | 构建能力、真实 GPU 及不具备 GPU provider 的情况分别报告；系统输入法另验 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/tool-envelope.json) |
| M0-05 | 已验，真实设备上的着色、提交、读回及原生窗口 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/tests.log) |
| M0-06 | 已验，错色、超时及程序退出分别有不同结果 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/owner-controls/checks.json) |
| M0-07 | 本地 CPU-only 构建运行 CPU case，两个 GPU case 均返回 blocked；托管 CI 回执待取得 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/headless/qualification.json) |
| M1-01 | 已验，协商、公共 HTTP/SSE、流切分及非法 counter | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/bounded-live.log) |
| M1-02 | 已验，快照、原子事务、选择失效与独立参考逐步比对 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/trace-reference) |
| M1-03 | 已验，回执丢失按原 ID 查询、拒绝及 unknown | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/bounded-live.log) |
| M1-04 | 已验，依赖、时限、重复和 replay 效果，草稿由权威日志接管 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/bounded-live.log) |
| M1-05 | 已验，队列两种上限、完整重同步、终止旧流及其后一次开门 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/bounded-live.log) |
| M1-06 | 已验，Python 后端真实连接及成功、拒绝和断线 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/python-live.log) |
| M1-07 | 已验，原文、选区和权限过滤限于示例后端；真实宿主另见 IN-05 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/rust-backend-live.log) |
| M1-08 | 已验，外部地图非零原点、非单位格距及双视图拾取 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/map-workspace.log) |
| M1-09 | 已验，公开 socket 录制的状态、命令结果和效果 ID 与 CPU 重放相符；旧流补发不重复效果 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/trace-reference) |
| M2-01 | 已验，设备代数、网格旧句柄、四类 GPU 布局、销毁和重建 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/gpu/report.json) |
| M2-02 | 已验，固定相机、纹理、网格和已知像素 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/tests.log) |
| M2-03 | 已验，色彩、深度、预乘透明度及 UI 合成 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/suites/06-color-readback/run.json) |
| M2-04 | 已验，非对齐宽度、GPU 完成屏障和当前帧 stamp | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/3d-optimized/inspection.json) |
| M2-05 | 已验，坏 shader 拒绝、旧有效管线保持 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/suites/08-render-faults/run.json) |
| M2-06 | 已验，同画质的参考和优化路径对照，保留独立像素 oracle | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/3d-reference/final.png) |
| M2-07 | 逐通道、ROI、差异图和提案流程已验；两张产品基线待人工审阅 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/qualified-visual-controls.log) |
| M3-01 | 原生窗口及高 DPI 坐标已验；跨显示器手动检查仍开放 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/win-final/window.png) |
| M3-02 | 已验，Tiled 外置图集、八种翻转、层序和坐标 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/tiled-oracle.log) |
| M3-03 | 拾取、点击与集合去重有自动用例；真人鼠标及多显示器组合另验 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/navigation-tests.log) |
| M3-04 | 已验，窗内操作、权威成功和拒绝、日志与选择后的面板 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/player/report.json) |
| M3-05 | 原文、选区、动作参数与焦点路由有自动用例；中文系统候选窗另验 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/win-final/input/run.json) |
| M3-06 | 已验，规范化输入、同帧捕获、取消与恢复 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/owner-controls/checks.json) |
| M3-07 | Windows 系统中文候选与取消已验，Mac 输入法及人工可读性待验 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/native-text-routing/run.json) |
| M3-08 | 内存输出验证声部、静音与去重，Mac 默认端点实际消费 PCM；真人听感待验，Android 测试包不含输出模块 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/audio-tests.log) |
| M4-01 | 已验，两个公共 GLB 的网格、贴图和材质在真机绘出 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/3d-optimized/final.png) |
| M4-02 | 已验，阴影方向、着色通道、姿态与动画时间 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/animation-compare.json) |
| M4-03 | 已验，代理选择、可见格及 UI 分层遮挡 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/fog-final-workspace.log) |
| M4-04 | 已验，2D/3D 同对象行动、成功与拒绝 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/player/report.json) |
| M4-05 | 代数和坏更新回滚已验，离线与联机都会拒绝给失败更新出具新截图；全部异步 GPU 上传交错仍开放 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/reload-tests.log) |
| M4-06 | 已验，具名公共资源、来源与许可、导入和捕获 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/win-final/player/package.json) |
| M4-07 | 双画质和同画质双路径有样例；低能力硬件组合覆盖有限 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/2d-reference/inspection.json) |
| M5-01 | 已验，初始化、导入、检查、cook、预览、打包，CLI/stdio 用同一服务 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/authoring.log) |
| M5-02 | 已验，确定配方、局部重建、坏输入不污染上一代 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/authoring.log) |
| M5-03 | 已验，选测、隔离、失败重放和独立审阅记录；真实视觉提案待审 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/qualified-visual-controls.log) |
| M5-04 | 已验，从空项目创作门并由两种视图实际操作 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/authored-object.log) |
| M5-05 | 已接真实边镇，已验旧 revision 拒绝和存档重开；RCL 自由文本与流式叙事接口缺失 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/rcl-adapter/result.json) |
| M5-06 | 已验，Rust/Python 双后端使用相同客户端 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/rust-backend-live.log) |
| M5-07 | 选测理由和故障实测已记录；完整发布分母见 M6-02 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/packaged-plan-qualified.json) |
| M6-01 | Mac/Windows 原生窗口及 Android 实机；Linux 原生 X11 软件 Vulkan 已验，硬件资格开放 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/win-final/qualification.json) |
| M6-02 | 实跑九套 13 个 case、49 条断言；剩余平台、故障及人工项未计入通过 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/macos/suites) |
| M6-03 | Mac 长时运行已实测；当前候选的同步及两个短负载超预算 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/frame-pacing.json) |
| M6-04 | 玩家/开发包分开、可离线启动；内置 primitive 的许可证仍在清单中标明待核 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/macos/player/package.json) |
| M6-05 | 设备实操和规范化输入有记录；Windows 实际拼音与 Mac 同倍率跨屏已验；不同倍率及人工审阅待验 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/player/report.json) |
| M6-06 | 不同操作系统上离线重建、搬移运行、合成错误重放；托管干净机器和独立人工复现仍开放 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/win-final/qualification.json) |
| M6-07 | 当前为候选，交付范围、性能失败和平台缺口见本页 | [记录](../../../code2-support/rge/records/presentation-content.YjaHDu/current/frame-pacing.json) |

### 边镇真实宿主与 AGF 的接口（IN-01–IN-06）

| 范围 | 来源与可验证的行为 |
|---|---|
| 规则与持久化 | 边镇启动脚本构建桌面客户端并选择 RCL 规则包。宿主通过 `Rules::call` 发送有序 JSON-RPC，核对响应 ID，调用 `rcl.presentation`、行动及待决选择接口。宿主持有会话、存档与视图版本。[启动入口](../../chatrpgv5/dnd-adventure/启动游戏.command) · [真实规则调用](../../chatrpgv5/dnd-adventure/src/rules.rs) · [持久化](../../chatrpgv5/dnd-adventure/src/persistence.rs) |
| 地点、权限与渲染 | `Controller::view` 构造 `GameView`。地形来自 `world`，棋子用 `Pawn.key` 和 `cell` 定位。宿主把可见记录与地点数据相交后发布敌方棋子；未披露的目标不会由渲染器补造。原生适配器用地形种类与海拔生成格子，用 `heading/details/log` 显示宿主文字。[视图构造](../../chatrpgv5/dnd-adventure/src/game/controls.rs) · [渲染适配](../../chatrpgv5/dnd-adventure/src/game/presentation.rs) |
| 动作与结果 | 点击棋子、地面、菜单分别发送 `Target(key)`、`Move(cell)`、`Button(index)`，带上当前 revision。worker 丢弃过期输入，处理合法意图后重新发布权威视图。规则失败按实际规则状态决定回滚或重新打开。已向同一宿主先提交旧 revision 的另一职业，再提交当前 revision 的战士选择。只有后者推进状态，重新启动同一隔离存档后恢复到相同的属性选择页。[命令分发](../../chatrpgv5/dnd-adventure/src/game.rs) · [选择与重开记录](../../../code2-support/rge/records/presentation-content.YjaHDu/rcl-adapter/result.json) · [正常入口][rcl-window] |
| 能力缺口 | 当前边镇本地输入枚举提供系统操作、外观、移动、目标和按钮。玩家原文、选区和分段叙事尚无对应的真实 RCL 裁定接口。IN-05 的自由文本与流式叙事开放；独立 Rust/Python 后端另有验证。[RCL 方法清单](../../chatrpgv5/rcl/openrpc.json) · [服务分发](../../chatrpgv5/rcl/crates/rcl-server/src/dispatch.rs) |

**同步性能（M1-05 / M6）**。在本机 M1 Max 用 release 版本、1,000 个对象、每秒 20 批、每批实际更新 100 个对象运行。每次预热 10 秒，再记录 60 秒、1,200 批。首轮 p95 为 7.608 ms；改为按稳定 ID 预检整批、原子提交后为 2.383 ms；按正式 Schema 的互斥操作分支校验并直接移交已解码的 payload 后为 1.825 ms，满足 2 ms 预算。三次的原始样本和失败都已保留。该次同步测量的结果与后续候选分别登记。[首轮](../../../code2-support/rge/records/presentation-content.YjaHDu/bench-sync-first/bench.json) · [事务改进](../../../code2-support/rge/records/presentation-content.YjaHDu/bench-sync-indexed/bench.json) · [复测](../../../code2-support/rge/records/presentation-content.YjaHDu/bench-sync-codec/bench.json) · [原始样本](../../../code2-support/rge/records/presentation-content.YjaHDu/bench-sync-codec/samples.jsonl)

**玩家与工具（M2 / M3 / M5 / M6）**。有限 Tiled 地图已通过外置 TSJ、两套图块、图层覆盖、八种 GID 翻转的实际像素验收。房屋五视角和透明 token 已从正式命令输出。GPU 已验收 4× MSAA 边缘覆盖、同画质裁剪前后逐像素一致、真实坏 shader 被拒后前一帧保持。项目 watch 遇到坏场景保留旧代数，修好后原子切换。PCM16 音效的内存输出已覆盖静音、16 声部上限和时长，实际听感待人工核验。3D 光照、阴影和材质采样已通过[GPU 像素测试](../../../code2-support/rge/records/presentation-content.YjaHDu/pbr-oracle.log)。[Tiled](../../../code2-support/rge/records/presentation-content.YjaHDu/tiled-oracle.log) · [GPU](../../../code2-support/rge/records/presentation-content.YjaHDu/shadows-initial.log) · [资源替换](../../../code2-support/rge/records/presentation-content.YjaHDu/reload-tests.log) · [音频](../../../code2-support/rge/records/presentation-content.YjaHDu/audio-tests.log)

**跨后端与离线运行**。独立 Rust HTTP/SSE 示例用与 Python 后端相同的客户端输入路由，分别验收开门成功、锁门拒绝及中文自由文本。档案室可从包含字体、来源清单和已 cook 内容的本机玩家目录离线启动。边镇重新用独立存档通过原生启动，回归 31 passed、35 ignored。故意错色的失败包移出原测试目录后仍在相同断言重现预期与实测差异。[Rust 后端](../../../code2-support/rge/records/presentation-content.YjaHDu/rust-backend-ui.log) · [离线包清单](../../../code2-support/rge/records/presentation-content.YjaHDu/offline-player/package.json) · [离线画面](../../../code2-support/rge/records/presentation-content.YjaHDu/offline-window.png) · [失败重放](../../../code2-support/rge/records/presentation-content.YjaHDu/replayed-wrong-gray/replay.json) · [边镇画面](../../../code2-support/rge/records/presentation-content.YjaHDu/dnd-new-window.png)

**M5 制作与离屏捕获。** 从空目录生成 token 和房屋、检查源文件、导入、cook、再次 cook；更改 token 的采样设置只重建该资产。损坏源文件后上一次发布的索引保留，过期场景替换被拒绝，CLI 和 stdio 的成功及失败结果一致。已实测 2D 透明及深浅背景、3D 五视角和两种模式的带 UI 离屏场景。透明 token 中心为 (64,102,204,255)，角落为 (0,0,0,0)。场景截图使用指定的内容相机，同时记录真实提交、视图版本和对象屏幕坐标。本节的制作结果与平台发行资格分别登记。[从空目录运行](../../../code2-support/rge/records/presentation-content.YjaHDu/author-first.log) · [房屋五视角](../../../code2-support/rge/records/presentation-content.YjaHDu/preview-house/preview.json) · [实际场景](../../../code2-support/rge/records/presentation-content.YjaHDu/scene-3d/final.png) · [同帧记录](../../../code2-support/rge/records/presentation-content.YjaHDu/scene-3d/inspection.json)

**M4 公共模型和动画。** 公共 GLB 已经在同一渲染器呈现 Poly Haven 松树和 KayKit 骑士。松树使用源文件的两张贴图、枝叶 alpha mask 和索引网格；骑士从外置贴图、节点和原始权重绘制，GPU 使用 joint palette。CPU 已测父子矩阵、inverse bind、STEP、最短弧 LINEAR 和按实际时间段缩放的 CUBICSPLINE。固定 tick 0 和 14 的两张图只在角色区域变化，重复 tick 0 完全一致。完整 M4 还需阴影、扩展材质和其余矩阵验收。[姿态比较](../../../code2-support/rge/records/presentation-content.YjaHDu/animation-compare.json) · [实机画面](../../../code2-support/rge/records/presentation-content.YjaHDu/pose-14.png) · [Rust 回归](../../../code2-support/rge/records/presentation-content.YjaHDu/rig-workspace.log)

**外部项目到第二张地图。** 场景、两种 profile 的 prefab、状态 tint、尺寸、pivot、变换和矩形/盒拾取来自正式项目文件。已验收东塔档案室 8×5、原点 (10,20)、格距 2，两种视图都能选择并操作 archive-gate。[地图与正常玩家输入](../../../code2-support/rge/records/presentation-content.YjaHDu/map-workspace.log)

**M1-04。** M1-04 的 CPU 与联机语义已接通。同一 event_id 重放不重复触发，依赖 revision、目标存在及 TTL 按可控时钟判断；临时文本只追加连续 live 块，权威日志提交后清除草稿。运行器已执行 TC-ATOMIC-01、TC-RECONNECT-01，共 8 项断言。8 个独立后端与玩家 UI 路由用例通过，包括将最终 patch 挂起、实际观察草稿，再释放 patch 检查最终日志。当前 float_text 已进窗口；声音、clip 和相机的具体播放随对应渲染任务验收。[故障报告](../../../code2-support/rge/records/presentation-content.YjaHDu/faults/run.json) · [联机测试](../../../code2-support/rge/records/presentation-content.YjaHDu/live-tests.log) · [完整执行规格](../SPEC.md)

## 2026-11-21 · 原生客户端与独立后端联机

[联机宅邸](../启动联机宅邸.command) 使用本机回环地址启动一个 Python 游戏服务和一个 Rust 原生客户端。窗口通过 HTTP 提交带稳定 ID 的命令，从 SSE 接收快照、原子更新和命令终态。门的开合、拒绝理由和已提交的文字均来自服务端。客户端主线程处理输入和绘制，网络任务负责握手、按序还原可见状态，并发布最新已提交视图。

| 工作项 | 实际验收 |
|---|---|
| M1-01 / CT-01、CT-02 | Rust 校验器直接加载原包 wire Schema，另查整数的原始编码。SSE 测试覆盖逐字节拆分、BOM、换行组合、未完成帧和错误 ID。内容哈希不匹配时，服务端没有收到订阅请求。 |
| M1-02、M1-04 / CT-05、CT-07、CT-08 | 真实 socket 断开后，客户端携带最后已应用的 `epoch:seq` 续传。重播的同步标记到达时仍冻结输入，当次 live 标记到达后恢复。序号缺口触发完整快照；恢复期间已移除的书房门同时从场景和选中状态清除。 |
| M1-03 / CT-06、CT-14 | 真实 POST 回执丢失后按原命令 ID 查询。结果为 unknown 时可继续查询。两次并发 POST 只有一次执行，换会话提交相同逻辑负载仍能去重，复用同一 ID 改变负载返回 HTTP 409。拒绝开门时视图版本保持 0。 |
| M1-05、M1-06 | 握手限定的补丁操作数被超过时，客户端丢弃整批，重新取得完整快照。独立 Python 示例只监听回环地址；未授权请求返回 401。 |
| M1-07 / CT-10、CT-13 | 通过玩家共用的 egui 输入路由在 2D 和 3D 点击书房门；发送带首尾空格、换行的中文行动。独立服务实收文字与选择上下文都匹配，窗口读回同一条日志。 |

**证据。** 本机执行 17 个 Rust 测试，其中 7 个使用真实 HTTP/SSE 和玩家输入路由。另有 2 个 Python HTTP 测试。在 M1 Max / Metal 上，原生 3D 窗口读取已提交的世界并捕获了最终画面。输入路由用例注入的是 egui 按钮和文本事件，系统输入法仍待真机人工验收。[Rust 全工作区结果](../../../code2-support/rge/records/live-session.KUfiCo/rust-workspace-tests.log) · [HTTP 测试](../../../code2-support/rge/records/live-session.KUfiCo/http-backend-tests.log) · [实际命令与重连轨迹](../../../code2-support/rge/records/live-session.KUfiCo/final-interactive) · [原生窗口截图](../../../code2-support/rge/records/live-session.KUfiCo/open-door-3d.png)

**复验。** 运行 `cargo test --locked -p agf-protocol -p agf-core -p agf-client` 与 `python3 tests/live/test_backend.py -v`。为 Rust 测试设置 `AGF_LIVE_EVIDENCE` 可留存各场景的测试请求与断点记录。HTTP 测试另外设置 `AGF_CAPTURE_CLIENT` 为已构建的 agf-client 路径，可在指定证据目录生成 3D 窗口截图。设计包合同、旧 CPU 回放和 257 像素离屏颜色用例均单独复验。[CPU 回放](../../../code2-support/rge/records/live-session.KUfiCo/cpu-replay/run.json) · [离屏颜色](../../../code2-support/rge/records/live-session.KUfiCo/gpu-color/run.json)

**实现范围。** 本轮联机后端为独立示例。边镇继续使用原有本地 RCL 接线。下游锁文件已同步，现有套件 31 项通过、35 项 ignored，原启动脚本使用独立存档成功呈现。[边镇回归](../../../code2-support/rge/records/live-session.KUfiCo/dnd-tests.log) · [启动画面](../../../code2-support/rge/records/live-session.KUfiCo/dnd-window.png) M1 的一次性表现、分段叙事和完整压力矩阵仍有待验项。通用动作参数表单、公共模型导入、Windows/Linux 窗口和性能资格也在后续阶段。

SSE 的空行派发和 UTF-8 解码按 WHATWG 规范实现。HTTP 库提供的网络块只作为解码器输入，AGF 自行校验事件 ID 并在业务应用成功后推进断点。[WHATWG SSE](https://html.spec.whatwg.org/multipage/server-sent-events.html) · [reqwest Response](https://docs.rs/reqwest/0.13.5/reqwest/struct.Response.html#method.chunk)

## 2026-11-21 · 首个可运行版本

独立工程位于 `code2/rge`，六个生产 crate 和一个开发测试 crate 已接线。窗口由 winit 驱动，自研 WGSL 将 2D 瓦片和 3D 方块画入线性颜色纹理。3D 使用独立深度缓冲，显示转换和 egui 合成后得到 `final_sdr`。窗口呈现和离屏截图共用这份结果。地图点击经过玩家面板、物理像素换算和场景拾取。

边镇源码直接使用 AGF 的 Rust 客户端库。冒险宿主继续持有存档、调用 RCL 并发布 GameView。玩家菜单、地面和棋子选择携带画面对应的 revision 返回原宿主。现有地图先用基础地形格和棋子绘制。旧客户端的植被、美术建筑、人物图册和昼夜光照尚待重新接入。

## 已执行的验收

| 工作项 | 实际执行与结果 | 记录 |
|---|---|---|
| M0-01 构建与依赖 | macOS 27.2.1，Apple M1 Max，Rust 1.100.0。wgpu 30.0.2、egui 系列 0.37.0、winit 0.30.13 已联合编译。核心依赖树只含 CPU 库。格式检查和全目标 Clippy 通过。 | [依赖树][deps] · [Clippy][clippy] |
| M0-02 合同资料 | 原包 3 个 Schema、46 个正例文档、21 个坏例通过规格检查。Rust 端另测了整数编码、整批回滚、重放同步标记。完整 wire DTO 校验与断线恢复仍在 M1。 | [协议与内容校验][contract] · [测试规格校验][specs] |
| M0-03 / M1 确定性回放 | 开发 CLI 在 CPU 模式读取原始七条消息，三个断言分别验证最终版本 2、书房门已打开、客户端已就绪。 | [CPU 报告][cpu] |
| M0-05 / M2 绘制与读回 | 原生窗口绘出中文界面和 2D、3D 场景，分辨率为 2160×1400。真实 GPU 对两组 257×257 图像执行十个断言，覆盖灰阶、预乘透明混合、错误计数及 1280→1028 字节行跨度。 | [GPU 报告][gpu] · [2D 窗口][hall2] · [3D 窗口][hall3] |
| M2-03 / M2-06 排序、深度与实例化 | 同一组相交物件在 2D 按绘制顺序覆盖，在 3D 由深度决定可见面。两个模式分别检查解析像素与整幅图的参考/实例化一致性。 | [Rust 测试][tests] |
| M0-06 / M3 输入与失败判定 | 将指针按下和释放送入实际 egui 布局。侧栏按钮只响应一次，地图收到零次点击；两种视图点击都选中同一对象。故意改错灰阶后退出 7，原包 planned 用例退出 3 并报告 blocked。 | [输入测试][tests] · [故意失败][wrong] · [缺 provider][blocked] |
| 边镇本地宿主接线 | 在独立存档中，职业菜单来自真实宿主；选择战士后 revision 1→2，进入属性分配。随后原启动脚本重开该存档并呈现界面。边镇现有 Rust 套件 31 项通过，35 项标为 ignored。宿主选择回执来自兼容 stdio 接口，原生窗口和指针路由分别验收。 | [动作回执][action] · [重新启动后的画面][border] · [边镇测试][dndtests] |

本次仅在 macOS/Metal 执行。远程 CPU CI 已配置，尚无托管运行记录。工作目录没有 Git 提交，测试报告以所执行二进制的 SHA-256 标识构建。可复用的实施用例在 `tests/runtime`，原包的 planned fixture、坏例和基线仍可独立验证。

## 运行

在工程根目录运行。Mac 启动脚本自动选择构建目录。需重复使用该机缓存时可以先设置 `CARGO_TARGET_DIR=/Volumes/samsung/rcl-build/rge/target`。

```sh
./启动渲染引擎.command
./启动渲染引擎.command --3d
cargo run --locked -p agf-cli -- inspect-trace examples/happy-path.trace.jsonl
cargo test --locked -p agf-core -p agf-protocol -p agf-assets
cargo test --locked --workspace --all-features
```

开发测试运行器需要安装 `crates/agf-testkit/requirements.txt`。可用 `AGF_TEST_PYTHON` 指向对应 Python 环境。每次运行使用新的输出目录，以保留先前的实际结果。

```sh
cargo run --locked -p agf-cli --features test-tools -- test run --suite tests/runtime/suites/01-cpu-replay.json --out reports/replay --json
cargo run --locked -p agf-cli --features gpu-tests -- test run --suite tests/runtime/suites/06-color-readback.json --out reports/color --json
```

## 首个版本交付时的待验项

首轮覆盖原生渲染、测试运行器和本地宿主切换。M1 的完整协议校验、正式 HTTP/SSE、断线恢复和自由文本往返仍待实现。接下来按实施计划扩展 2D 精灵、3D 公共资产与动画、热更新、平台和性能验收。当前 2D/3D 图元与地图样例只覆盖基础几何；Windows、Linux、移动平台、系统输入法和发布包均未在本轮验收。[实施计划](06-implementation.md)

旧 Bevy 表现层源码已按文件校验后归档，Godot 对照工程整体移至 [切换前记录][legacy]。已安装的旧 App 保留此前版本。本轮新代码由两个源码启动脚本运行。

[deps]: ../../../code2-support/rge/records/2026-11-21-first-renderer/logs/core-dependencies.txt
[clippy]: ../../../code2-support/rge/records/2026-11-21-first-renderer/logs/clippy-final.log
[contract]: ../../../code2-support/rge/records/2026-11-21-first-renderer/logs/rge-contract-final.json
[specs]: ../../../code2-support/rge/records/2026-11-21-first-renderer/logs/rge-spec-final.json
[cpu]: ../../../code2-support/rge/records/2026-11-21-first-renderer/final-cpu/run.json
[gpu]: ../../../code2-support/rge/records/2026-11-21-first-renderer/final-gpu/run.json
[tests]: ../../../code2-support/rge/records/2026-11-21-first-renderer/logs/rust-tests-final.log
[wrong]: ../../../code2-support/rge/records/2026-11-21-first-renderer/final-controls/wrong-gray/run.json
[blocked]: ../../../code2-support/rge/records/2026-11-21-first-renderer/final-controls/planned/run.json
[hall2]: ../../../code2-support/rge/records/2026-11-21-first-renderer/first-light/hall-2d.png
[hall3]: ../../../code2-support/rge/records/2026-11-21-first-renderer/first-light/hall-3d.png
[action]: ../../../code2-support/rge/records/2026-11-21-first-renderer/first-light/host-action.json
[border]: ../../../code2-support/rge/records/2026-11-21-first-renderer/first-light/border-town-resumed.png
[dndtests]: ../../../code2-support/rge/records/2026-11-21-first-renderer/logs/rge-adventure-tests.log
[legacy]: ../../../code2-support/chatrpgv5/records/render-cutover-20261121

[android-run]: ../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/player/report.json
[android-frame]: ../../../code2-support/rge/records/presentation-content.YjaHDu/layout-v2/android/player/3d-action-display.png
[win-native]: ../../../code2-support/rge/records/presentation-content.YjaHDu/windows-v2/interactive-result.json
[win-frame]: ../../../code2-support/rge/records/presentation-content.YjaHDu/windows-v2/interactive-3d.png
[linux-tests]: ../../../code2-support/rge/records/presentation-content.YjaHDu/linux-v2/tests.log
[mac-kit-frame]: ../../../code2-support/rge/records/presentation-content.YjaHDu/macos-qualified/window.png
[mac-kit-test]: ../../../code2-support/rge/records/presentation-content.YjaHDu/macos-qualified/packaged-router/run.json
[rcl-window]: ../../../code2-support/rge/records/presentation-content.YjaHDu/dnd-grid-window.png
[stable-run]: ../../../code2-support/rge/records/presentation-content.YjaHDu/bench-session-offscreen/stability-review.json
[bench2d]: ../../../code2-support/rge/records/presentation-content.YjaHDu/bench_2d_small-first/bench.json
[bench3d]: ../../../code2-support/rge/records/presentation-content.YjaHDu/bench_3d_small-first/bench.json
[nine-suites]: ../../../code2-support/rge/records/presentation-content.YjaHDu/macos-qualified/suites
[negative-run]: ../../../code2-support/rge/records/presentation-content.YjaHDu/final-replay/replay.json
[proposal]: ../../../code2-support/rge/records/presentation-content.YjaHDu/baseline-proposal/proposal.json
[negative-review]: ../../../code2-support/rge/records/presentation-content.YjaHDu/stale-review-control.json

### WEATHER-S11：模型风化族（PC 首轮编译失败，已修正调用点）

按源 hunk 接入模型风化族、glTF RGBA 遮罩与密度 lint、独立 slate 材质槽、模型 uniform/位标记、同路径 sidecar 重载。默认无族保留既有表面路径。未引入其他切片、生产数据或依赖变更；分片接缝见 [S11](research/showcase-world/slices/S11.md)。本轮检查 Rust 语法与补丁空白；leehowpc 编译交 runner 的提交后请求 WEATHER-S11/001。CPU、GPU、像素与 Vulkan 运行验证待后续。

重构审阅跟进：补充风化 uniform 逐位确定性、遮罩烘焙输入键和缓存输出指纹的回归测试，并记录 S01 诊断 fixture 中已由 S11 消费的字段。定向 CPU 测试交 WEATHER-S11/002 提交后请求，尚无运行结果；默认关闭的零像素门仍依赖 desk 合入 S03/S04/S06。

首轮 PC 测试编译 WEATHER-S11/001 在 `a42285fd` 返回 101（job `20261128-231301-29226-weather-s11-237414`）：`lint-masks` 的本地 glTF 依赖读取回调未借用 `PathBuf`。已改为按接口传 `&Path`；WEATHER-S11/003 随修正提交重新执行同一编译门，不重复投递已有的 002。未执行 DX12 图形用例，也无像素、图像或 Vulkan 验收证据。

### 2026-11-28 · ENG-ROCK Gate 3 差异与默认路径隔离

- 对 d59df814 与 b1061c9b 的 DX12/release 原 PNG 重算：8 张主图中 5 张全同，另外 3 张共差 5 px（各仅一通道差 1）；4 张 composition 全同。坐标、RGB、原图 SHA-256、作业号及审阅图见 [Gate 3](research/renders/eng-rock/integ-gate3-fail/README.md)。
- cc8101c9 已由 runner 合入 70d8cf9a。默认扫描地表不再与增强路径合并中间累积值后才归一化和着色；恢复原默认计算顺序，保留增强路径原式。静态源码对照不等于 DX12 像素证据。
- 请求 035 在 leehowpc 对干净的 `89496998` 先编译再运行 dev-opt 库测试：着色器冷热字节一致与 Naga 校验通过（作业 `20261128-121002-98963-eng-rock-c1cfa4`，退出 0；1 通过、0 失败、0 忽略、65 过滤，测试本体 0.28 s）。[实跑命令、回执与 SHA-256](research/eng-rock/035-shader-validation.json)。未占 GPU、无新图。
- 正式 INTEG 复验仍待执行：候选固定为 `89496998`，同基线 `d59df814`，8 张主图与 4 张 composition，严格 0 px。不能据 035 判定 Gate 3 的 5 px 已归零；未更动基线、阈值或两世界数据。本候选完整 dev-opt 工作区及功能开启后的 DX12 渲染尚未验证。

### 2026-11-28 · ENG-ROCK Gate 4 差异与地形管线隔离

- INTEG 实测基线 `cc8101c9`、候选 `89496998`：leehowpc / DX12 / release / 1280×720 / 4× MSAA。复算 12 对原 PNG，3 张主图共差 5 px，另外 5 张主图及 4 张构图图全同；坐标、RGB、作业号、哈希和审阅图见 [Gate 4](research/renders/eng-rock/integ-gate4-fail/README.md)。两端切换到相同的同机基线，门槛仍为 0 px。
- 将地形增强从片元运行时分派移到管线创建常量。默认扫描地表函数与基线源码逐字相同，程序地表的默认坡度算式恢复原式；启用时才延迟创建增强管线。普通网格、近远分块、GI 烘焙与 Shader Hot 重建使用一致的选择逻辑。未改世界数据、资产、对照图或门槛。
- 本地仅做原图比对、静态源码及 Rust 语法检查。待 runner 推送后，desk 036 运行冷热着色器与小场景真实 GPU 测试（默认 → 增强 → 默认需恢复原始 RGBA）。正式 INTEG 复拍仍待完成；着色器专化导致的实际像素变化和五点的最终根因，不能用源码检查代替。

### FOLIAGE-STABLE-INTEG — slice A (004707)

- Ported opt-in stable vegetation LOD masks and independent material-aware alpha mip coverage on top of `441fcc97`; both default off. River and surface-atlas changes remain out of scope. Source map and review diff: [integ-port](research/foliage-stable/integ-port.md).
- Added shader mask partition, material/atlas mip coverage, hot/cold, probe guard, Vulkan cache key and resident A→B→A tests. On leehowpc, candidate `4f909c82` passed the dev-opt build and all 82 executed tests across requests 001–005. See [PC verification](research/foliage-stable/pc-verification.md) for the job IDs, counts and artifact hashes.
- Refactor approved the candidate at `4f3d0801` and requested two more regressions (023428). Both use the resident capture path at 1× and 4× MSAA and compare the final OFF RGBA bytes against an independently loaded cold OFF session. The coverage-mips-only case also asserts that the uploaded impostor albedo switches from 8 mip levels to 6 and back, with new device-scoped texture identities on each switch and reuse on a repeated ON capture. 8× remains shader-mask arithmetic only.
- On leehowpc, `e7deb808` passed the dev-opt build and all 9 tests executed across desk requests 006–009. The 1×/4× resident round trips matched cold OFF byte-for-byte, and the mip-only toggle verified actual atlas replacement and reuse. See the [follow-up evidence](research/foliage-stable/pc-verification.md#resident-round-trip-follow-up-006009). The desk-owned same-host pack-free DX12 release eight-camera 0 px OFF gate remains pending; the fixture captures were not exported for visual review, and no Vulkan or release qualification was run.

### Showcase S03 审查修订（054144）

- S03 模型库的 pack 引用通过项目锁解析，独立路径和锁内 pack 复用对应的热更监控；无新字段的世界恢复旧放置与网格行为。21 条占位与 S01 字段逐项对照见 [S03.md](research/showcase-world/slices/S03.md)。
- 纯接地算法已移出客户端；基座尚无 WBC 几何 crate，暂落现有 mesh 模块，desk 须在带 WBC 基座的合并中将其归入 `agf-geom`。当前实现未修改任何 Cargo 清单或锁。
- Mac 仅做静态检查。提交后提交器调度 Windows `dev-opt` 构建、定向库测试和围栏测试；17 个旧世界逐项 `world_digest` 与 `441fcc97` 相等仍待 desk 门禁实测。

### Showcase S03 验证回收（004429）

- leehowpc 的 005–007 均实跑于 `f08e068a`，在同一 Rust 所有权错误处退出 101。测试用例没有执行，未运行 GPU 渲染。作业 ID、阶段耗时和证据哈希见 [S03 实测记录](research/showcase-world/slices/S03.md#004429--windows-构建与定向测试回收)。
- 本项只归档证据。下一修复项应在新提交上复跑这三项；WBC 几何归位、17 个旧世界摘要及正式集成门禁仍未验证。

### Showcase S03 热更编译修复（075243）

- 项目与安装包重扫从下一份指纹表借用刚保存的 `AGF_PACK_DIR` 快照，修复移动后借用（E0382），不改变 pack 回退逻辑或测试断言。
- leehowpc 请求 008–010 从 005–007 原样重提，由 runner 在推送后绑定修复提交。构建和测试结果待回收；未新增或变更资产、相机、渲染与摘要门禁。

### Showcase S03 复验回收（122125）

- 在 leehowpc 原生 Windows 11 上核实 008–010 的九份运行记录都指向 `0659d06a` 的同一干净源码树：008 构建退出 0；009 的七组过滤器合计 13 通过、0 失败、0 忽略；010 CLI 合计 2 通过、0 失败、0 忽略。009 另实测加载 18 个示例世界，其中 7 个使用继承。命令、作业 ID 和日志哈希见 [S03 复验记录](research/showcase-world/slices/S03.md#122125--windows-修复后复验008010)。
- 这批未运行渲染，不把示例自比较当作 17 个旧世界的跨提交完整摘要对照。WBC 几何归位、S02→S03 顺序集成及正式 INTEG 门禁由 desk 接手。
