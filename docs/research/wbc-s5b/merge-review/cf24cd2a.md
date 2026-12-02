# WBC-S5B 合并 Showcase S01：冲突审查

- 候选父提交：`78593163aa81355bce1f50ee606d92130ced0d33`
- 上游父提交：`cf24cd2ad71cdc59b59041d910fa9c343c5ae360`
- 共同基线：`abc0f7a294cae2b5fd9df2f3cba4665cfb752478`

| 文件 | 解决方式 |
| --- | --- |
| [`crates/agf-cli/src/assets.rs:11–25`](../../../../crates/agf-cli/src/assets.rs#L11-L25) | 采用 S01 更新后的模块说明，保留 WBC 直接从所有者 `agf_wb_scatter` 导入 `ScatterSource`，而不是从 `agf_assets::world` 重导出。CLI 对 `agf-wb-scatter` 的直接依赖已存在。 |
| [`docs/progress.md`](../../../progress.md) | 两侧新增章节原样保留，共有历史只保留一份。旧回执仍归各自提交。 |

`assets.rs` 相对上游父提交只改导入；自 `fn flag` 起逐字节相同。因此 S01 的资产采购转发、外部工具要求、旧入口回退、解析结果和测试断言均未改写；WBC 的角色解析继续使用同一类型。没有额外修改依赖、测试、渲染或基线。

协调者 / 重构审查仍待确认。runner 推送合并后，由 desk 对同一提交执行 WBC-S5B/010–012。本记录不含编译、测试、摘要或像素通过结论。
