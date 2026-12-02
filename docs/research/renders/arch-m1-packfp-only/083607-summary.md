# ARCH-M1-PACKFP-ONLY · 请求 018 · DX12 全目标回归

- 实测提交：`2cfd73b1095553fc44488a222c6c9ca3ae9233a2`，tree `c86b608f39d0b4e7a76e021f7ce0a9294a3f2f55`，无脏改动；与工作树 Git 对象和 desk 回执核对一致。
- 作业：`20261128-083615-44963-arch-m1-packfp-only-33d229`；leehowpc 原生 Windows 11 / DX12 / RTX 5080（621.40）；`dev-opt`，退出 0。测试耗时 151.03 s；desk 端到端 393.591 s。
- 命令：`cargo test --offline --locked -p agf-client --profile dev-opt --features shader-hot --test hot_reload_gpu -- --ignored --nocapture`。完整 LPC `run.log`：4 通过、0 失败、0 忽略、0 筛除，其中两条实际 GPU 场景通过，另外两项是顶层 helper 入口。desk 文本镜像在预期的坏 WGSL 诊断处截断，以回收的 `.lpc/run.log` 为准。

| 对照（同一机位，640×360） | 变化像素 / 230,400 | 最大通道差 |
| --- | ---: | ---: |
| shader-hot 冷帧 vs 常驻首帧 | 0 | 0 |
| PACKFP 常驻 v1 vs 资产编辑后的常驻 v2 | 64,282 | 137 |
| PACKFP 常驻 v2 vs 独立冷进程 v2 | 0 | 0 |

以上为原始 PNG 解码后的 RGBA 重算，PACKFP 的 RGB 测试口径也得到相同数字。四组 shader-hot uniform / WGSL / 自动曝光 / temporal 热冷对照均为 0 px，坏 WGSL 保留旧管线亦为 0 px；常驻连拍完成 10 次，材质更新覆盖 16 个部件。PACKFP 报告变化字段 `packs:pbr`、`packs:props`，重建为 `terrain_cached` 且命中地形缓存。

## 画面核对

- [同机位对照](083607-parity-cam0.jpg)，1968×846，q88：shader-hot 冷帧和常驻首帧的中央树群清楚可见，地面无遮挡；PACKFP 的 v1 树叶鲜绿、v2 黄褐，画面边缘近树切边但未遮住中央树群，两个 v2 构图及配色一致。[历史失败对照](132733-historical-cam0.jpg)保留了修复前首帧串色。
- [shader-hot 连拍与编辑图集](083607-shader-hot-review.jpg)，1340×1140，q88：10 张连拍交替展示 cam0 和 cam1，cam1 右侧前景近树切边但中央主体仍清楚；编辑组可见 WGSL 改变光色和材质改变树叶，坏 WGSL 保持修改前的画面。
- 逐张检查了回收的 24 张 PNG（由两张图集覆盖）和作业自带的 PACKFP 三联图。JPEG 仅供目视，数值均来自原始 PNG。

## SHA-256

| 凭据 | SHA-256 |
| --- | --- |
| desk `submit-results/018.json` | `06d47460e332086392721f16dde1e6592a5dbfaec79e9c593d960c527d6a7034` |
| 原始 `.lpc/lpc-run.json` | `d6db8b39a9182104f51b81a466b0ba4035b9ef5d82ba41a307876f62524a3953` |
| 原始 `.lpc/run.log` | `20ad8b70d08592a5fc964da2001fc2ef6fbdbb63c71534b655853e9ebd443a27` |
| 原始 `acceptance.json` | `3786972c0f5583e74e2c8e975a24df1299116989a8153cafc95c91c233e76d02` |
| 原始 `pack_fp_parity.json` | `e30f4cb1fb8c3e21dab79271e8f478cd07d10ed17a686bc7c4326f6e54f8d226` |
| `083607-parity-cam0.jpg` | `ba8211ae32cf6edaeb56c67c8211a5909deb4da9cba8fedf2e9ddf518510a75f` |
| `083607-shader-hot-review.jpg` | `37413ad8384d683b2cca50943d751a8d8fd5d75378d2ffab2ba8f88153c3820e` |

| 原图 | PNG 文件 SHA-256 | 解码 RGBA SHA-256 |
| --- | --- | --- |
| shader-hot 冷帧和常驻首帧 | `2c90cb6b0df95eb794a018a0667dc41a37dc5bd0f8e1954d315ed023efec06fb` | `cb3a624908cfaa885a6125e7b293f2686939ad3a67979396c8a8f05607d4530f` |
| PACKFP 常驻 v1 | `f3a696224f8273a2182a321f21e426e9a77d09db55b6c7d69162e7005dcc4f38` | `385a1c9b34eb4352169c723d62e1ae6e8f99406dfcf63f0471c7992771064486` |
| PACKFP 常驻 v2 和独立冷进程 v2 | `482300e3093c0207dc506acfd99e46fc377e3e656346e006c2d1f65469aecaf9` | `62faa99d5c9f0e1a6ed01559650be912a5dbacd3c09b0c9da04a4ef4457123e4` |

原始工件由 desk 在车道 `submit-results/018-s5pjsq4z/test-1/` 回收，PC 产出目录是 `runs/ARCH-M1-PACKFP-ONLY-018-test-1/`。本作业只验证 lane 的两条 GPU 场景；未验证正式 INTEG 工作区与八机位门禁、Vulkan 或性能。该作业不是两边清空并打印资产变量的 release 像素门禁，不将其中耗时当作 CPU-quiet 性能数据。下一步由 desk 以修复提交 `2cfd73b1` 复跑正式 INTEG 第 5 行；本轮不重复提交 lane 作业。
