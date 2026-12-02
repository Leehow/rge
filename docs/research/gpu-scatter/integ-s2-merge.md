# GPU Scatter S2：INTEG 合并候选

目标基线 `abc0f7a2`（S1 已合入），合并来源 `c818a6c0`。来源分支的 `596e0894` 只记录 S1 证据；以它到 `c818a6c0` 的代码差异核对 S2 边界。未纳入 S3。

合并尚未提交时，`git diff origin/claude/realism-2 HEAD --stat -- crates Cargo.*` 无输出：`HEAD` 仍指向目标基线，不能用两提交差分代表候选。以 `git diff HEAD --stat -- crates Cargo.*` 核对已解冲突的工作树，得到 7 个文件、1354 行新增、116 行删除，无 Cargo 或依赖锁变更：

| 路径 | 增 / 删 | S2 增量 |
| --- | ---: | --- |
| `crates/agf-assets/src/world.rs` | 6 / 5 | 调整 opt-in GPU 草的密度、半径、宽高比例、坡度阈值；不改开关默认值。 |
| `crates/agf-client/src/world_builder.rs` | 57 / 12 | 规则派生坡度阈值；打包 16 位法线 Y 分量，生成带草规则高度范围的遮罩。 |
| `crates/agf-client/tests/gpu_scatter_s1.rs` | 1 / 1 | 来源 S2 将较低草密度下的最小重叠样本数从 500 改为 150；仍要求至少两个重叠 tile 和逐实例 bit 一致。合并未进一步放宽。 |
| `crates/agf-client/tests/gpu_scatter_s2.rs` | 876 / 0 | 新增确定性、容量截断以及分布、比例、坡度对照的 GPU 集成测试。 |
| `crates/agf-render/src/gpu_scatter.rs` | 198 / 34 | 三阶段 compute dispatch、暂存区与 CPU 侧校验。 |
| `crates/agf-render/src/gpu_scatter.wgsl` | 215 / 63 | 确定性的计数、前缀和、写入，替代原子追加；按新遮罩和坡度约束筛选草。 |
| `crates/agf-render/src/shader_hot.rs` | 1 / 1 | 更新冷热共用的 S2 compute 入口表。 |

除 `shader_hot.rs` 外，其余六个源码文件相对目标基线的增删行逐项匹配来源 S2 差分。唯一冲突保留目标分支的内嵌冷源和磁盘热源共用登记，只把 `GPU_SCATTER_ENTRIES` 改为 `count_tiles`、`prefix_sum_tiles`、`emit_tiles`。三个名字与 WGSL 定义和生产 pipeline 一致；没有改动冷热源逐字节比较、Naga 校验或热更逻辑。

`WorldDesc::gpu_scatter` 缺省仍为空，`GpuScatterDesc.enabled` 与草规则 opt-in 默认仍为 `false`；只有独立 Rivervale opt-in 示例配置了 GPU 草。合入的 JPG 和 survey 是来源分支的既有证据，不代表本候选复验。

## 验证交接

- 已完成范围、入口和冲突标记的静态核对，`git diff --check HEAD` 通过。
- desk 在 runner 提交并推送实际合并 HEAD 后执行请求 001（dev-opt 构建）、002（agf-render 全量 lib）、003（agf-client / agf-assets 的 `gpu_scatter` 定向测试）。分开记录普通测试和显式忽略的 GPU 集成用例，不将忽略计作通过。
- 本候选的 workspace（相对基线 0 新失败）、默认关闭且无私有资产包的同机 DX12 release 八机位（0 px）、Luau 与独占 `ui_perf` 门禁仍由 desk/INTEG 验证；Vulkan 待验。来源分支的历史结果不替代这些门禁。
