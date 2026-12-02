# WBC s5b · agf-assets 旧路径迁移

本次只迁移搬运项的引用；[移动审计](s5b-move-report.md)不变。弃用提示统一使用 “moved to <crate>::<path>; removed at WBC s6 or showcase S03, whichever comes first”，其中替代路径按 Rust 导入语法拼写。

| 原 agf-assets 路径 | 新路径与兼容做法 |
| --- | --- |
| lod、kit_build、kit_frame、kit_gallery、kit_masonry、kit_mesh、kit_openings、kit_roof、kit_texel | 同名 agf_wb_kit 模块；旧模块保留原重导出，在模块边界标记弃用 |
| scatter | agf_wb_scatter::scatter；旧模块保留原重导出，在模块边界标记弃用。三个几何类型 BuildingAnchor、Obstacle、Polyline 的定义位于 agf_geom |
| building_style | BuildingStyle 是指向 agf_wb_kit::building_style::BuildingStyle 的弃用类型别名；BuildingKind 和 recipe apply 保持原样 |
| kit | 命名字段结构体和 KIT_SCHEMA、KIT_OVERRIDE_SCHEMA 常量指向 agf_wb_kit::kit；加载、schema 校验入口和 override 文件处理保留 |
| terrain_gen | Heightfield 指向 agf_geom；CragDesc、SaddleDesc 指向 agf_wb_ground；GENERATOR_VERSION 引用 agf_wb_terrain 常量；缓存入口保留 |
| impostor | ImpostorAtlas、ImpostorSettings、TopView 和 BAKE_VERSION 指向 agf_wb_impostor；cached_bake 保留 |
| world | 搬运的命名字段结构体分别指向 agf_wb_terrain、agf_wb_scatter、agf_wb_ground；WorldDesc 和场景读取保留 |

## 保留但不能单独发出诊断的项

[直接在 pub use 上加 deprecated 不会产生预期诊断](https://github.com/rust-lang/rust/issues/142436)；[更早的编译器复现](https://github.com/rust-lang/rust/issues/47236)亦覆盖同一问题。纯兼容模块参考 [Rust 标准库旧整数模块](https://doc.rust-lang.org/std/i32/)在模块定义处标记；不同于标准库定义了自己的旧常量，这里的 stage 项仍是原定义。[rustc 路径检查](https://raw.githubusercontent.com/rust-lang/rust/master/compiler/rustc_passes/src/stability.rs)不对仅作中间路径段的模块发出弃用诊断，因此旧模块被导入时诊断，直接写完全限定的成员路径或直接导入被重导出的成员时不保证诊断。stage 正本不加标记。

在混合模块中不弃用整个模块。[类型别名只替代类型命名空间中的名称](https://doc.rust-lang.org/reference/items/type-aliases.html)，不适合替代元组/单元结构体构造器，也不能保留枚举的变体导入命名空间。函数包装会创建新的函数项而不是原函数项。为保留兼容性，下列名字仍是无单项诊断的原重导出：

| 兼容模块 | 枚举（保留变体导入） | 函数（保留函数项身份） |
| --- | --- | --- |
| kit | BracePattern、CardMode、ChimneyPlace、OpeningKind、Piece、RoofType、TowerRoof、WallKind | merge_patch、validate、validate_form |
| world | NoiseKind、ScatterAlign、ScatterAnchor、ScatterSource、RampMode | apply_relief |
| terrain_gen | — | crag_lift、default_stitch_m、generate_far_ring、generate_heightfield、seam_error、stitch_near_to_ring、terrain_key |
| impostor | — | bake、bake_key、frame_basis、frame_dir、hemi_oct_decode、hemi_oct_encode、hue_jitter、impostor_mesh、top_view |

目标范围是根 workspace（crates/*）。独立的 tools/asset-import 不在根 workspace 内，本次不改其 manifest 或 lockfile。根锁只增加已锁定的本地 stage crate 依赖边，不改版本或外部依赖。

## 验证

agf-assets 的 wbc_compat 集成测试将弃用警告和未触发的预期诊断均视为错误：测试旧模块导入、结构体和常量的诊断，旧结构体构造/解构和类型身份、旧枚举的单项/通配变体导入、原函数项身份、新路径和 assets 自有入口无诊断。

### leehowpc 实测

2026-11-28，WBC-S5B 四项作业均在 leehowpc（原生 Windows 11）对干净提交 `14f5b4d215c5438229e3242b720a88f2eeb4d187`、树 `c69497058871d208887e8bace48c4829081d0824` 执行。提交和树已与各作业原始运行记录核对。

| 请求 | 实际命令 | 作业 ID | 结果（desk 耗时） |
| --- | --- | --- | --- |
| 001 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-122832-20993-integ-wbc-s5b-af7f5d` | 退出 0（601.127 秒） |
| 002 | `cargo test --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --profile dev-opt` | `20261128-124103-8145-integ-wbc-s5b-af7f5d` | 退出 0：28 通过、0 失败、1 忽略（149.809 秒） |
| 003 | `cargo test --offline --locked -p agf-assets --profile dev-opt --test wbc_compat` | `20261128-124359-74401-integ-wbc-s5b-af7f5d` | 退出 0：6 通过、0 失败（312.862 秒） |
| D6 | `cargo clippy --offline --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --all-targets -- -D warnings` | `20261128-130225-59715-integ-wbc-s5b-af7f5d` | 退出 0（67 秒；原始记录中命令 9 秒、总计 55 秒） |

002 唯一忽略项为 `terrain_gen::tests::terrain_perf`。证据保留在 desk 的 WBC-S5B 作业档案及按作业 ID 索引的原始 `lpc-run.json`，未将运行日志复制进仓库。

| 请求 | 回执 SHA-256 | 日志 SHA-256 | 原始记录 SHA-256 |
| --- | --- | --- | --- |
| 001 | `880ff58b7f2b23fe2e44748f40a774bb3db700f3d6c5bca02c0d55eadd0731a0` | `749e5dfec6b0c116c13b89cc9d8b06e347c52f1d8b3c642dec5e48cd23a051b7` | `ac524025b04abf4675b4d2ac747b815ae646861a2887d19828d70a5465151a46` |
| 002 | `91a8861675a549752bf6e558a3b534626a6c46d5fe40ae19fa8228283a9bdf26` | `0680bf50acbbdef7f95f9b0018ea81461cac9a0d6910c235cd4937e8f394e64d` | `614954affcdab99b4513f1de1544e2a9ea3df26588a4d1a13ad3c0c4028bf2b0` |
| 003 | `54ddd9ef5ac141090763ee278f0775361cbb2b87cf94719f6cc5c4e698a877b8` | `c46dbc5b4e11e37d04cc4d9e36bf4f1c30fbda4210875ef843e52d5856aaad96` | `d197a28413e712bea1d1f6e08a3e00721a50f894e673b7b4280be79d3210560f` |
| D6 | `b65be423af6a4438aced0f0b3614a5908f11b0d6a0ef539e7834deacac90dffc` | `f87ecfa2d160248cf33b6eabe7e6293b29dc5e95094dbc3ce57cbd70bbf88154` | `8c1cc3c2a95f44fd1f35e39b14a631fb5718fcec60ac908bad2d89b74a053f54` |

以上为候选构建、指定测试和 lint 证据，不包含全 workspace 测试、八机位像素对照、Luau 或 UI 性能门禁，不证明视觉等价或可发布。INTEG 门禁和合并由 desk 执行。
