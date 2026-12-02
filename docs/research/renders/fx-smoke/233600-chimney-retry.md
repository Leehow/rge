# FX-SMOKE 233600｜补库已验证，渲染被参数预检阻断

- 用已推送且干净的 `claude/fx-smoke-c1@1af4e548e340c8d38a8fd5a64e86c6c3e0f4bbab` 重拍。旧 016 的失败回执保留；新请求 **018** 使用同一关烟世界 `examples/worlds/smoke-chimney-close.world.json`、`chimney_close`、854×480、4×MSAA、PNG，以及 `target/showcase-kit/library`。
- amax/Vulkan 作业 `20261126-235106-90234-fx-smoke-c1-c35c2c` 的记录确认新库清单 SHA-256：`93f26fa0ec7b9c016dc4491eb93afc5c2ad176d2a20cc8f39087f8b5604ad0f6`。世界输入哈希与该提交的实际文件一致。Release 构建完成（377 秒），随后 `agf --check-args` 拒绝 `--module-library`：**退出 26，实际运行 0 秒，未排 GPU**。回执、参数检查日志和作业记录在 Desk `lanes/fx-smoke/submit-results/018.json`、`lanes/fx-smoke/submit-results/018-hnl0ds6o/render/.lpc/`；远端作业目录为 `jobs/20261126-235106-90234-fx-smoke-c1-c35c2c/`。
- 此修订在 `crates/agf-client/src/world_builder.rs:510` 读模块库环境变量，但不含全局 CLI 参数实现。Desk 在 amax PNG 路线上同时设置了 `AGF_MODULE_LIBRARY` 并传了不受支持的参数；省略请求字段会连环境变量一同移除。最小修复是保留经校验的环境变量，不向该路线再追加同名参数。等 Desk 采用兼容命令或修复模板后串行拍摄。
- **未取得 PNG、`gate.json` 或实际 GPU 设备记录；未完成 0 未放置／0 回退、目检或并排对照。** 开烟 017 未入队，避免相同的预检失败。没有变更渲染输入、引擎或基线；未发 106 或 4K。
