# Castle-dragon · oak 固定后的基线提案（006）

> **已被取代**：本页的 `12 / 846 / 8 / 63 px` 来自 `640×480`、1× MSAA 的 desk `pixel-diff`，不代表正式 `1280×720`、4× MSAA、清空资产环境变量门禁的真实差异。请以正式门禁数据与原因分析为准：[清空环境变量的正式门禁基线提案（`fc5fde18`，238 / 3,797 / 566 / 268 px）](../cleared-env-fc5fde18/README.md)。

**提案，未冻结。** 在同一个 desk pixel twin 上，祖先版与固定 oak 的候选版都选中程序化 oak；此前扫描树导致的变化不再出现在角色表里。仍有五处其他角色加入扫描变体。四个机位均非 0 px；本次是两侧资产清单相同的配对诊断，不是严格清空资产环境的正式像素门禁，也不是齐备私有资产的展示验收。

## 捕获条件与数值

同一 `pixel-twin-asset-policy-extends-a784f2750f45`，leehowpc / Windows 11 / RTX 5080（621.40）/ DX12，release、optimized、640×480、1× MSAA、PNG；相机眼点、视点、视角、光照和分级一致。场景灯光（太阳方位 145.8°、高度 47.9°、5534 K），不是标准 showcase 灯光。两侧四个机位的自动曝光系数分别逐值相同。

| 机位（三联图） | 变化像素 / 307,200 | 最大 RGB 差 / 255 | 目视核对 |
| --- | ---: | ---: | --- |
| [castle_road](castle_road.jpg) | 12 | 1 | 正面城墙与塔楼清楚；下方地形断面可见但不遮主立面，两侧观感一致。 |
| [dragon_chase](dragon_chase.jpg) | 846 | 97 | 俯视可见内庭、近处城墙和外侧树带；主要差异是河岸与墙外的零星小块，不是整片树冠。 |
| [dragon_orbit](dragon_orbit.jpg) | 8 | 13 | 主塔和外墙占据画面中心，外围有几处散点；没有前景挡住城堡，也没有旧提案的全屏曝光差。 |
| [road_lookup](road_lookup.jpg) | 63 | 89 | 从下方能看清主要墙面和塔楼天际线；左下树冠和右下岩石没有遮住主体，只有少数局部差异。 |

三联图左为祖先、中为候选、右为差值热图。黑为 0，紫为 1–4，暖色为 ≥5；计数取原始 PNG 任一 RGB 通道有差的像素，不使用 JPEG。没有逐像素对象 ID，不能把每个散点都归给某种植物。640×480、1× MSAA 的数值也不能直接与历史 1280×720、4× MSAA 提案比较。

## 角色解析

| 角色 | 解析上下文数 | 祖先 → 候选 |
| --- | ---: | --- |
| `tree:oak` | 8 | 程序化 `oak` → 同一 `oak`；由默认顺序回退改为仅 `[procedural]`，也涵盖映射到 oak 的秋色槽。 |
| `prop:fern` | 3 | 保留原四个扫描 fern，继承后加入 `moss_01`。 |
| `prop:weed` | 2 | 保留原扫描 weed/nettle，继承后加入 `celandine_01`、`dandelion_01`、`periwinkle_plant`、`shrub_sorrel_01`。 |
| 其他角色 | 35 | 入选来源和模型/变体列表未变。 |

基准为默认策略，候选先读 Rivervale 策略，再用 Castle-dragon 子策略替换同名 oak 条目。Rivervale 策略 blob `084d758cc08d0639577949c2f4f3c3e436bb1895` 未变，本次未渲染 Rivervale。总散布 **7,033 → 7,192**：meadow-grass 5541→5583、meadow-undergrowth 563→647、shore-reeds 450→455、lakeside-willows 0→1，cloth 32、fence 18、wall-clutter 81 均不变。完整 48 行与各规则计数在 [measurements.json](measurements.json)；生成脚本核对相机、资产清单、策略链、oak 顺序及 desk 差值。

## 资产根与放行边界

- 两边实际加载同一个锁定的 `pack:vegetation@0.1.0`（23 件，均无缺项，锁内 pack manifest SHA-256 `006eda9120c2d5966dda48ae2681c70ee4937e59ee4e6f90e75270358f97449c`）。Windows 可经共享 junction 解析锁内的原始路径。desk 的 `pixel_twin_assets_absent: true` 检查的是 twin 本地没有 `.assets` 与 showcase-kit，并非 PC 不加载共享包的证明。
- 两边 `gate.json` 记录的实际项目资产根都是 `examples/worlds/.assets`，不是 PC 共享的 `E:/rge/assets`。六件锁定道具对这个根均不可见：`picke_dirty_01`、`rusted_spade_01`、`wooden_broom`、`wooden_bucket_02`、`wooden_lantern_01`、`wooden_stool_02`。这不意味着 PC 缺文件：工单记录它们已复制且 manifest 校验 86 项、0 失败。不向 twin 同步这些资产。
- 两侧记录未打印 `AGF_PACK_DIR`、`AGF_PROJECT_ASSETS`、`AGF_DECAL_ATLAS` 的值；Windows runner 源还会初始化 `AGF_PACK_DIR`。因此不把 desk 的 `ok` 或其请求级 “pack-free” 标签当正式像素门禁通过。已留 desk 补证；不替换正式基线，不进入 INTEG。

## 来源与复算

| 版本 | 实测提交 | leehowpc 作业 | 编译 / 渲染 |
| --- | --- | --- | --- |
| 祖先 | `7480e123c321c0b3ff937c2c5f8d1af9da5ff4f9` | `20261128-010102-27157-pixel-twin-asset-policy-extends-a784f2750f45` | 同提交缓存命中，0 s / 163 s |
| 候选 | `504e702789afba84a471f08bda3bc1d6e4f8c42a` | `20261128-010417-91886-pixel-twin-asset-policy-extends-a784f2750f45` | Rust 实现有变化，重建 645 s / 174 s |

两个 scene-gate 均 exit 0；desk 请求 `006` 总计 1087.704 s。原件留在 PC 各自的 `jobs/<作业 ID>/result/`；desk 副本为 `submit-results/006-vvfkbyrv/{base,candidate}/`，请求结果为 `submit-results/006.json`。原始 PNG、两侧 gate 及运行记录 SHA-256 均在 [measurements.json](measurements.json)。复算：`python3 -B compare.py <desk-dir> <submit-results/006.json> <out-dir>`。本轮未修改引擎、世界、策略、资产或已接受基线。
