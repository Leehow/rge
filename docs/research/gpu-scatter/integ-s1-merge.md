# GPU Scatter S1：INTEG 合并说明

合并基线为 `cc8101c9`，来源为 `7dda7acf`；仅集成草的 GPU 散布和间接绘制，不包含 S2/S3。

| 冲突 | 处理 |
| --- | --- |
| `crates/agf-assets/src/world.rs`：`WorldDesc` 末尾和相邻类型 | 并存 `gpu_scatter` 与 `extends_chain`。前者默认缺省、不序列化空值；后者仍是只在磁盘加载时填充的运行时元数据，不进入世界 JSON。保留 `policy_chain`、风场/旗帜类型和 S1 配置类型；扩展原散布测试，确认 Rivervale opt-in 示例打开散布、沿用原世界 ID，并保留完整祖先链。 |
| `crates/agf-client/src/world_hot.rs`：PBR 热更测试与散布分级测试 | 分别保留完整测试，PBR 测试继续校验原地修改资产包后热、冷结果一致；S1 测试继续区分结构重建和 uniform 热更。 |
| `crates/agf-client/src/world_hot.rs`：继承策略测试与散布冷热一致性测试 | 分别保留完整测试；继承策略增删改仍触发结构重建，散布冷热一致性测试持有既有 PBR 环境读锁，避免并行资产包测试临时改写进程环境。 |

热更字段清单同时保留 wind、flags、extends_chain 和 gpu_scatter。默认世界仍走原 CPU 草路径。该候选的构建、测试和默认关闭时的像素等价性以 leehowpc 结果为准。
