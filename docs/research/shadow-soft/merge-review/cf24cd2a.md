# Shadow-soft 合并审查：Showcase S01 `cf24cd2a`

车道父提交 `85c3b3f4d046697f398834fc595ff3b97b0ac24d`；待合入父提交 `cf24cd2ad71cdc59b59041d910fa9c343c5ae360`；共同祖先 `abc0f7a294cae2b5fd9df2f3cba4665cfb752478`。这是待审查的车道合并解析，**不准入 INTEG**。审阅 [combined diff 与自动合并文件的补正](cf24cd2a.diff)；该文件为审阅稿，不是可应用补丁。

| 位置 | 解析及理由 |
| --- | --- |
| [世界 DTO](../../../../crates/agf-assets/src/world.rs#L909) / [Schema](../../../../schemas/agf-world-v0.1.schema.json#L284) | Git 自动合并产生两个同名 Rust 字段，而 Schema 人工冲突涉及两个同名 JSON 对象。收敛为一个带 17 个具名字段的严格对象；保留 S01 的 `look` 和三个预留阴影字段，不让 `pcss` / `max_distance_m` 成为运行字段的别名。 |
| [热更分类](../../../../crates/agf-client/src/world_hot.rs#L222) | 运行软阴影保持 `UniformOnly`；S01 的 `resolution`、`max_distance_m`、`pcss` 保持 `TerrainCached`，混合改动取结构层级。保留 Rust 的穷举解构；massing 仍走结构重建，`look` 仍走 uniform 分类。 |
| [S05 诊断](../../../../crates/agf-client/src/world_builder.rs#L1303) | 只报告仍无运行消费者的三个预留字段。共享角直径被现有 resolver 读取，不再标记为纯合同字段。测试仍精确断言诊断集，另外断言角直径确实被解析、且 S05 的 `pcss: true` 单独不会开启软阴影。 |
| [热／冷回归](../../../../crates/agf-client/src/world_hot.rs#L2308) | 保留 S01 原合同组合，补测同一对象同时填写两侧字段时的读取、序列化往返、热更／撤销及与冷构建一致性。原软阴影 GPU 及逐字段 uniform 回归未改。 |

## 必须审定的取舍

共享角直径无法在同一个无版本区分的字段中同时维持两侧的后置条件：S01 Schema 原为 `[0, 10]`，运行路径的 Schema 和 Rust 原为 `(0, 20]`。本解析保留运行路径范围，在合并合同里 `0` 不再合法，而 `(10, 20]` 合法；这是待批准的兼容性变化，不宣称 S01 原合同完全不变。省略字段仍保留默认行为，未修改展示世界、shader 或像素基线。

后续 220630 审查修正将有效范围统一为 `(0, 10]`；上述数值是合并当时的记录，不是现行合同。旧式 PCF 用 `enabled: false`，而不是角直径 0。

参考 [Serde 字段属性](https://serde.rs/field-attrs.html) 和 [JSON Schema 对象约束](https://json-schema.org/understanding-json-schema/reference/object#additional-properties)：保留现有严格未知字段拒绝，使用一个显式 DTO，不引入 flatten 或无约束字典。外部资料不决定项目的角度范围和热更分类。

## 验证边界

Rust 语法解析、Git 空白和冲突标记检查、JSON 重复键和双亲字段对照均通过，不等于 Rust 编译或执行。leehowpc 的 `dev-opt` 构建和定向回归须在审查后针对发布的新合并 SHA 运行；035–040 属于历史 SHA。正式 DX12 八机位及 Vulkan 未验证。
