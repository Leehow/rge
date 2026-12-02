# ENG-ROCK：INTEG 引擎切片清单

比较基点：`d59df8146570e4a52856f515ceac2a53084565d6`。原门禁候选：`a5923fceea8ba6e54f99302535b87f00b8c97be8`。以下列的是该基点上的**净差**与产生这些差异的历史，不能把逐提交行数相加当作净差。

- 原候选全树：114 个文件，+7149 / −163。原候选 `crates/**`：25 个文件，+2143 / −157。
- 含本轮门禁修补后（即本清单所在提交），`crates/**`：25 个文件，+2158 / −157。本轮单独相对原候选：3 个文件，+35 / −20。
- 候选没有变更根 `Cargo.toml`、`Cargo.lock` 或 `.cargo/`。本轮不改内容世界、私有资产、门禁阈值或基线。本清单及进度文档不是引擎。
- 分层审阅：`25b3d701` 是已随车道带入的 TERRAIN-BLEND 前置，并不在 `d59df814` 的祖先链中；应独立审阅，若 INTEG 目标已有等效改动则不要重复应用。BEDROCK 的功能链从 `d73cefa4` 开始；仍依赖明确的 `terrain:bedrock` 角色和扫描层。工具修复和热重载测试单列于下。不要把整分支当作单个引擎提交。
- 历史合并点 `bc524ac6`、`5e504bd4`、`d4060983`、`f4a1ce02` 不是可逐个移植的功能提交；其第一父差会混入上游更新。下面的净文件表保留了合并冲突解法的最终结果。`f4a1ce02` 的合并视图涉及 CLI、scene gate、world surface、render lib、outdoor、surface、terrain chunks，审阅时尤其核对这些接线。

## 非合并引擎提交（只统计 `crates/**`）

| 提交 | 说明 | 文件 | 新增 | 删除 |
| --- | --- | ---: | ---: | ---: |
| `25b3d701` | 前置：地形高度混合、坡噪与苔藓过渡 | 14 | 1140 | 50 |
| `d73cefa4` | 可选世界坐标基岩；地形、模型、ABI 与测试 | 10 | 560 | 28 |
| `8fff42f8` | 面板示例绑定恒等骨骼 | 1 | 3 | 1 |
| `590d1b73` | 缓存审计比较世界投影比例 | 1 | 5 | 0 |
| `59e87da1` | CLI：在 scene-gate 检查前接收模型库路径 | 1 | 15 | 0 |
| `ff3e3842` | scene-gate：仅在采样性能时要求性能镜头 | 1 | 53 | 3 |
| `c735892c` | 基岩投影尺度与石灰岩分级 | 4 | 55 | 7 |
| `3135b0d8` | 可选石灰岩分级、山丘过渡与亮度检测 | 10 | 221 | 32 |
| `cf483632` | 分层基岩与亮度检测（不含同提交的场景资料） | 3 | 92 | 80 |
| `a68426b7` | 加深基岩层理 | 2 | 34 | 35 |
| `a8944237` | 降低受光坡面色阶 | 2 | 12 | 6 |
| `0adc72d5` | 收紧层理接缝 | 2 | 91 | 15 |
| `ac69e799` | 保留基岩层的色调 | 2 | 32 | 28 |
| `f7b768c1` | 倾斜岩层 | 2 | 64 | 42 |
| `f6750005` | 缩短岩层搜索 | 2 | 50 | 32 |
| 本清单所在提交 | 测试常量注型；默认地表恢复 ORM 取值和旧混合常量；保持热重载热编辑测试 | 3 | 35 | 20 |

## 基点至本轮的净文件差

| 文件 | 新增 | 删除 |
| --- | ---: | ---: |
| `crates/agf-assets/src/light_rig.rs` | 4 | 0 |
| `crates/agf-assets/src/surface.rs` | 28 | 0 |
| `crates/agf-assets/src/world.rs` | 18 | 0 |
| `crates/agf-cli/src/main.rs` | 15 | 0 |
| `crates/agf-client/src/cache_check.rs` | 5 | 0 |
| `crates/agf-client/src/lighting_lint.rs` | 71 | 0 |
| `crates/agf-client/src/scanned_materials.rs` | 115 | 0 |
| `crates/agf-client/src/scene_gate.rs` | 56 | 2 |
| `crates/agf-client/src/world_builder.rs` | 84 | 7 |
| `crates/agf-client/src/world_surface.rs` | 17 | 3 |
| `crates/agf-client/tests/terrain_blend_hot.rs` | 475 | 0 |
| `crates/agf-core/src/mesh.rs` | 5 | 0 |
| `crates/agf-render/examples/rock_surface.rs` | 243 | 0 |
| `crates/agf-render/src/abi.rs` | 50 | 3 |
| `crates/agf-render/src/lib.rs` | 198 | 73 |
| `crates/agf-render/src/model.wgsl` | 181 | 5 |
| `crates/agf-render/src/outdoor.rs` | 17 | 4 |
| `crates/agf-render/src/outdoor.wgsl` | 275 | 47 |
| `crates/agf-render/src/surface.rs` | 18 | 3 |
| `crates/agf-render/src/surface.wgsl` | 65 | 9 |
| `crates/agf-render/src/surface_types.wgsl` | 1 | 1 |
| `crates/agf-render/src/terrain_chunks.rs` | 33 | 0 |
| `crates/agf-render/src/terrain_chunks.wgsl` | 2 | 0 |
| `crates/agf-render/tests/surface_gpu.rs` | 55 | 0 |
| `crates/agf-render/tests/terrain_chunks_gpu.rs` | 127 | 0 |

计数复核：`git diff --numstat d59df814 HEAD -- crates/`。逐提交数字用 `git diff --numstat <sha>^ <sha> -- crates/`。
