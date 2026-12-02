# FX-SMOKE · C1 旧粒子移植预检

## 决定：移植常驻粒子切片，不合整支

- 以 `835994c4` 为引擎基线，已含 `92a42b0a` 和 `fbf2a1d2`。协调方案固定在 `2c7ffce4:docs/handoff/showcase-fx-plan.md`。以其调查基线 `4f71c728` 执行 `git rev-list --left-right --count`：粒子头 `5f58aef7` 左/右独有 94/21，SEQ-MDSMOKE `afc8c7c5` 为 144/54。协调方案的旧基线整支合并预演各有 16 个文本冲突；这不是 C1 实测冲突数，也不应视作可挑取的改动清单。
- 源头为 `c2e2bb4f`，用 `5f58aef7` 的树核对最终语义。SEQ-MDSMOKE 提供规格草案与序列工具，不含 `world_particles.rs`、`particles.rs` 或效果库；不从它移植引擎。旧车道 `7bb582af` 的解析式 `smoke_emitters` 是独立 VFX 原型，可参考颜色、烟源定位方法和对照配置；不要在 C1 同时引入两套世界常驻烟合同。已有枪烟与火盆 VFX 保持原样。
- [Godot 粒子属性](https://docs.godotengine.org/en/stable/tutorials/3d/particles/properties.html)及其 [固定种子 API](https://docs.godotengine.org/en/stable/classes/class_gpuparticles3d.html)支持连续发射、固定频率和首帧预热；复用 AGF 现有 60 Hz CPU 模拟，不采用外部 GPU 模拟。[GPU Gems 3 §23.4–23.5](https://developer.nvidia.com/gpugems/gpugems3/part-iv-image-effects/chapter-23-high-speed-screen-particles#234-depth-testing-and-soft-particles)说明透明粒子在不透明深度交界处的柔化和 Alpha 合成；复用旧粒子的深度间隙淡出与预乘 HDR，不引入对少量烟羽未必划算的降采样/升采样，也不用加法火花模拟灰烟。两项参照均不引入外部依赖、源码或资产。

## 切片与 C1 接线

| 层级 | 复用与约束 |
| --- | --- |
| CPU 模拟 | `5f58aef7:crates/agf-core/src/particles/sim.rs:386–431` 的有界粒子池、连续点/盘发射、预热和固定步进；保留寿命曲线及风、浮升、阻尼、卷噪。剔除龙下洗、事件 burst、屋面碰撞采样、树冠网格采样和序列工具。按当前风参量做薄适配，不移植旧整套 `wind.rs`；C1 当前草用 `outdoor.rs:305` 的 XZ 方向作为输入，后续统一风场时复用同一采样器。风向最终由机位投影验证，不仅凭 XZ 符号。 |
| 世界/时间 | `world_particles.rs:388` 的加载、查找 effect、lint 和 world placement；`:612` 的首帧/倒退预热及 `5f58aef7` 的瞬态清理原则。C1 `world_builder.rs:1116` 建世界，`scene_gate.rs:569` 的 `apply_world` 由离屏、Play 和 resident 共同调用；单次 `apply_world` 不代表每个 capture 子帧都会更新，需显式核对 `scene_gate.rs:1023` 多帧循环及 Play 会话时钟。新字段缺省 `None`；无烟不加载效果文件、不提交粒子、不改变旧 VFX，白模不绘烟。世界变更默认重新构建；接入 ARCH-M1-C1 后补穷举分类和非 NoOp 测试，不偷设 uniform tier。 |
| 渲染 | `5f58aef7:crates/agf-render/src/particles.rs:169,279,342` 的程序软烟图层、实例化背到前排序；`particles.wgsl:154–170,188–219` 的不透明深度间隙、受光与预乘合成。C1 候选接点为云合成结束后、`lib.rs:2019` 时间重建前；须实查预通道深度在 MSAA/未启用时间重建时的可用性。没有深度的路径不能声称通过软交界验收。旧 shader 还写 motion/reactive（`:221–230`）；先核对 C1 的目标 ABI 和历史重置，不覆写 `temporal.wgsl` 或既有绑定。 |
| Shader 热加载 | 建议新单元 `particles`：`particles.wgsl`，沿现有 VFX 的 lighting group 1 组合依赖（`abi.wgsl`、`realism_types.wgsl`、`surface_types.wgsl`、`lighting.wgsl`、`surface.wgsl`、`gi_voxel.wgsl`），入口 `vertex` / `fragment`。C1 的 `shader_hot.rs:20–54,489` 是枚举、依赖和穷举组合，`lib.rs:1187` 另有穷举重建分派。若新增粒子单元，既有实现不是仅加一条数据就能热重建：登记条目只能末尾追加；配套冷建/热重建适配交重构线程审核，不覆盖现有逻辑。临时直连只供分支原型，不可进共享栈。 |

`af0f74cd` / `5f58aef7:examples/fx/castle.particles.json:9` 的 `chimney_smoke` 可作为模板：18/s、6–10 s 寿命、12 s 预热、0.6 m 软深度、无地面碰撞。它是旧场景参数，不是本镜头的调优结果；不取 `95e9c029` 的龙尘/余烬修订，不复制旧世界的坐标。

## 下一步与判据

1. `0001c` 只迁工作所需的场景数据。C1 未跟踪 `showcase-v6.world.json`；读 `88b7bf3f` 的世界 JSON 核对直接跟踪引用，C1 有两份 castle compound plan 与两份 LUT，缺 `examples/worlds/showcase.weather-families.json`。相对引用还应递归核对；私有包和 PC 模块库以实际资产检查为准，不能把上述清单当作已可渲染。
2. `0002` 做常驻烟切片。只在 keep 和右侧塔附近各择一个可见实体出口，烟向画面右上，保持 106 机位、1014 灯。锁定种子、起始/预热时刻、机位轨迹和质量档位后测试固定步进、首帧非空、倒退/重开及有界；旧模拟的 tick 网格从预热时刻起算，LOD 还可改变发射，故不承诺任意跳时、任意机位历史或跨 GPU 像素一致。
3. 新代码提交后用 desk 新编号：受影响 crate 测试、同一时刻同场景开/关各 854×480、4×MSAA PNG（同 leehowpc/DX12）、已注册新 WGSL 热改后的像素与采用同一改动的冷启动相等、默认八机位关闭 0 changed pixels。若八机位出现差异，区分合并基线上已有差异和烟切片引入的差异，不自动接受新基线。人工复看出烟源头、漂移、主体可见比例、前景遮挡与底缘地形断面；有资产回退的帧不收，保留盖章评审对照与哈希。协调方确认 480p 前不发 4K。本项仅查源，无新执行证据。

## 0001c 场景数据迁移

- 原样引入 `88b7bf3f` 的 `examples/worlds/showcase-v6.world.json`（blob `2e6a49d3`）及 `examples/worlds/showcase.weather-families.json`（`eefd2882`）；没有复制旧 `smoke_emitters` 或关烟 overlay。旧原型的复用范围已列在上文，单一常驻粒子合同留给 0002。
- 两份 LUT 与来源字节一致。两份 `examples/compounds/rivervale{,-far}-castle.plan.json` 都通过 C1 compound Schema，但各自与来源计划不同；保留 C1 的版本，避免把共享城堡几何退回旧分支。检查两份本地模型库 manifest 及其 glTF、缓冲和纹理引用；25 + 3 个模型条目的文件均存在。没有验证 leehowpc 的模块库或运行时角色解析。
- 原世界通过 `88b7bf3f` 的 Schema（JSON 重复键按后者覆盖，来源 Schema 有 `look`、`shadows` 重复键，未迁 Schema）。C1 的 `load_world_bytes` 在反序列化前执行 Schema 检查；用同一份 C1 Schema 离线得到 12 个拒绝位置：根级 `ground`、`model_libraries`、`prop_lines`、`weather_families`；`atmosphere.scattering.sky_exposure_ev`；五项 `frame_dressing` 的 `asset`/`variant`；`render.look`；四项 `props[].height_m`。未删字段、未放宽 Schema，也未把这个场景当成已可加载的对照。
- 未调整 106 机位或源提交自称采用的 1014 灯光。源文件保存的是 key 方位 93.73770279108317°、仰角 35°、4900 K、48,000 lx；与 desk 的 5164 K 文字要求不同，不能将两者视为已核实等价。先由协调方确认 C1 展示场景和灯光输入，再发 480p 开关对照；不为这一步移植旧展示引擎。

## 0002 常驻粒子窄移植

- 从 `c2e2bb4f` 的固定步进、连续点/盘发射、寿命曲线、卷噪、程序软烟图层和实景深度合成移植，参考 `5f58aef7` 的重开预热语义。沿用 [GPU Gems 的软深度](https://developer.nvidia.com/gpugems/gpugems3/part-iv-image-effects/chapter-23-high-speed-screen-particles#234-depth-testing-and-soft-particles) 与 [Godot 的固定时钟、预热和视深排序](https://docs.godotengine.org/en/stable/tutorials/3d/particles/properties.html) 作为独立对照，不导入其引擎、依赖或代码。本次只接受 `agf-particles/0.1` 的常驻烟子集；不支持事件、下洗、地形碰撞、挂点、网格卡、翻页、加法和旧风场。
- `particles` 缺省、显式 `null` 或空 emitters 都关闭；白模不运行粒子。现有 VFX 不变。当前草的 XZ 朝向是临时风向输入，速度 1.4 m/s 是粒子适配值，不是草的物理风速。用 106 眼点和目标计算，草的 XZ 方向在屏幕右轴上的单位投影约 +0.989；这是几何计算，不是烟羽的实际屏幕追踪。
- CPU 发射池按画面时钟采样、固定 60 Hz，首帧预热；倒退、超过预热上限的跳时或显式镜头重开会重开。三种绘制入口使用同一粒子模拟与渲染 pass；同种子、起点和目标时刻的帧分割等价由 CPU 测试检查。遮挡深度来自同帧单样本 realism 预通道（即使颜色是 4×MSAA），预乘 HDR 合成在水/云之后、时域重建之前；未移植旧 motion/reactive 目标，动态时域拖影仍需实测。
- 热注册仅追加 `particles` 单元、路径、依赖及其重建分派；合法候选编译后交换。未改 resident 或 world 热编辑逻辑。合流前由 ARCH-M1-C1 将新字段分到完整世界重建，并加非 NoOp/冷启等价用例。
- `showcase-v6-smoke-on.world.json` 只覆盖粒子，用旧原型的主堡烟囱、右塔火盆两个坐标作为候选，不带第三处村庄烟。C1 原始和开烟世界分别有相同的 12 处 Schema 拒绝；本地跟踪的展示车道版本也是 12 处。无镜头、灯、旧场景字段变更。请在兼容场景上复核坐标，再做同机位原图对照。此次没有新引擎图、4K 或像素实测。
