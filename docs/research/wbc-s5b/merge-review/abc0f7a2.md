# WBC-S5B 合并 GPU Scatter S1：引擎冲突审查

候选父提交为 `049de8d612df89073b35c999989cd82455a610ad`，上游父提交为 `abc0f7a294cae2b5fd9df2f3cba4665cfb752478`，共同基线为 `cc8101c9b439c5b3aa3169eadeb5888247c4536f`。[引擎差异](abc0f7a2-engine.diff) 是相对 Git 原始 `AUTO_MERGE` 树 `decb3643dac83db2f55d61541d46aca2b8941e05` 的工作树差异，只包括手工解决和必要的接线；不是所有从 S1 引入的代码。差异中以减号标注的冲突标记只存在于合并前的树。

| 文件 | 审查点 |
| --- | --- |
| `crates/agf-assets/src/world.rs`、`crates/agf-wb-scatter/src/desc.rs` | 保留旧路径的弃用别名，不恢复已迁出的描述类型；把 S1 的规则级 `gpu_scatter` 字段和原 Serde 属性移到唯一的 `ScatterDesc` 定义。未指定时为 false，false 不序列化。世界级配置、语义校验和两个层级的启用判定仍来自上游。 |
| `crates/agf-client/src/world_builder.rs` | 保留 GPU 开启时关闭 CPU 草卡/草叶的条件；草规则类型用 WBC 路径。修正自动合并后失效的 `patch_ref` 和 `ActivePatch.rect`：GPU 场与 CPU 散布使用同一 `GroundPatch` 和地面采样函数。地块矩形及内外判定仍由同一地块提供，未改区域优先级、采样或遮罩计算。 |
| `crates/agf-client/src/world_scatter.rs` | 现有 S1 阶段测试使用生产模块导入的同一个 WBC 类型，不通过弃用别名；断言不变。 |
| `docs/progress.md` | 保留双方进展，不把旧提交的测试结果记到本次合并。 |

静态核对：Rust 2024 语法解析通过；逐父树比较了别名、规则级开关、世界启用函数、地面分派、GPU 场采样/遮罩主体和进展记录。没有运行 Cargo 或生成渲染证据。此处跨越描述类型和地块接口，按工单交协调者及 refactor thread 审查；审查后才给 runner/desk 排新合并提交的 leehowpc 构建与测试。
