# FX-SMOKE · 006–009 验证摘要

候选：`claude/fx-smoke-c1@913052bf1ceb7e689c14d0df10397251efff0f9a`（作业记录均为干净源码）。主机：leehowpc，Windows 11 原生。GPU 用例使用 DX12、RTX 5080；009 配置 DX12，但未进入 GPU 阶段。

| 请求 | 作业 ID | 退出码 | 实测 |
| --- | --- | ---: | --- |
| 006 默认构建 | `20261126-152656-3493-fx-smoke-c1-c35c2c` | 101 | `crates/agf-client/src/outdoor_world.rs:676`：`RivervaleWorld::bare` 构造器漏初始化 `particles`（E0063） |
| 007 CPU 用例 | `20261126-152656-3504-fx-smoke-c1-c35c2c` | 101 | 同一 E0063，另有 `crates/agf-render/src/lib.rs:3563` 嵌套测试模块找不到未限定的 `shader_hot`（E0433）；测试未执行 |
| 008 GPU 用例 | `20261126-152657-3650-fx-smoke-c1-c35c2c` | 0 | 1 通过、0 失败、0 忽略；测试 60.74 秒 |
| 009 默认八机位像素 | `20261126-152656-3595-fx-smoke-c1-c35c2c` | 101 | release 构建阶段复现 E0063，未渲染；相对 `15486f47` 的八机位指标不可用，并非 0 px |

008 的 160×96、4×MSAA 离屏测试中，不透明墙完全挡住烟时，全帧与无烟精确相同；墙前交界的中心像素红通道为 **83 / 108 / 163**（无烟 / 软边 / 硬边）。开烟改变了画面，编辑后的 WGSL 经热重载与冷启动得到精确相同的全帧像素。用例见 `crates/agf-render/tests/ambient_particles_gpu.rs:93`。该用例在内存读回断言像素，不导出图片；009 没有生成候选帧。因此没有可提交的 JPEG、原件图像哈希或对照板。

## SHA-256

| 请求 | Desk 结果 JSON | LPC 作业记录 |
| --- | --- | --- |
| 006 | `462fb3fe8610cd670ed4a19f87fb0d43515356bc3cbd08f92c852a0a0eb99ad4` | `1939396bbf9d425a1f348a157536207f8d146d1cc7779bc060167cd9495436a6` |
| 007 | `aa91e7a697457a3f90314eeb7f5c1b4ce290a7e590aa647deac52f8ab0c5a646` | `035383b4fb2a5c128face7f384347d5bb60c2caaa0fa6f7433e4f37a84d3838e` |
| 008 | `233f1ccfdc2ed9f65780310c289b4d375fa4e6941d2e6fce78951cff75133705` | `be982a356c9e84179535caddbb3625468efcbf5a10f8822148747224780467f8` |
| 009 | `05157a8d78d42d577bb93d90bf31d076d8c768a362a703d2d574d5f2cbdd34dc` | `3011247cc90f2128dc715d2dad63575ac17cca561328430992a1c67c2d31abd3` |

正式展示图另受场景兼容阻断：C1 Schema 对开、关烟世界各拒绝同样的 12 处既有字段。下一项先修编译并重新验证，不改断言或基线；仅在展示场景通过 Schema 且保留 106 机位、1014 灯光与私有资产后，提交 854×480 的开关烟对照。
