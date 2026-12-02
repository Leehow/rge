# 007h 英雄注视：实拍复验与 yaw 限位

**三项定向测试通过。** 下图是独立诊断场景，不是 007h 正片重拍。ON/OFF 同用 `hero_three_quarter` 机位、灯光、英雄与龙头轨迹，仅切换英雄的 `look_at`；程序化目标在画外。见[场景说明](../README.md)。

![同机位对照：上排 OFF，下排 ON；列为 f192、f216、f267、f383](off-on-comparison.jpg)

## 作业与采集

- Desk 请求 **HERO-LOOKAT-INTEG/010**，PC 作业 **20261129-065638-12623-integ-hero-lookat-port-658a89**，UTC 2026-11-29 11:56:36–12:00:32。回执与 LPC 记录均指向干净提交 `6e09f109fce0f47ac98b4a3cd0cff1abd628eb12`，leehowpc／Windows 11／RTX 5080（621.40）／DX12。
- `cargo test --offline --locked -p agf-client --profile dev-opt --test hero_lookat_review hero_lookat_007h_ -- --ignored --nocapture`：`hero_lookat_007h_telemetry`、`hero_lookat_007h_yaw_limit_telemetry`、`hero_lookat_007h_render` 均通过，3 passed / 0 failed，退出 0；测试 99.51 s，desk 回执 235.796 s。本作业不是性能测量；运行日志未报告资源缺失或替换。
- [ON](on-capture.json)／[OFF](off-capture.json) 各采集 192 帧，1920×1080、24 fps、4×MSAA，从 8.0 s 开始，时间抗锯齿关闭。PC 工作树内完整帧序列留在 `runs/HERO-LOOKAT-INTEG-010-test-1.raw/{on,off}/frames/`，文件编号从 00000 起对应全局 f192。

## 逐帧判定

- [007h 路径 CSV](hero-lookat-per-frame.csv)：f192–383 连续 192 帧。头部对目标误差 1.200°–9.903°（均值 6.230°，峰值 f342），192/192 帧低于 15° 且优于同帧 idle；idle 均值 23.811°。这条真实轨迹没有触限。**该骨架没有独立眼骨；眼列只是头部方向代理，未验证独立眼动。**
- [限位 CSV](hero-lookat-yaw-limit.csv)：同一英雄绑定姿势、关闭 idle，在内存中用独立轨迹驱动 265 帧（0–11 s／24 fps），仅有骨骼遥测，无图像。求解器、实测头部、实测颈部的最大绝对 yaw 分别为 **59.999947°、59.999943°、20.999983°**；最大绝对 pitch 分别为 0.000003°、0.000006°、0.000005°。六通道均未超过 ±60°；本轨迹未测试 pitch 触限。
- 7.750000→7.791667 s，目标请求从 **+179.560074° 跳到 −179.898941°**，实测头 yaw 仅从 **+6.394353° 降到 +5.818178°**，未反转。全段求解器／头／颈最大单帧 yaw 变化为 2.625596°／2.625596°／0.918963°，均低于测试的 5° 判据；末帧实测头 yaw +0.001737°。

## 抽帧目检

| 帧 | OFF | ON |
| --- | --- | --- |
| f192 | [JPEG](off-f192.jpg)：英雄从头到靴完整，脸近水平，无遮挡。 | [JPEG](on-f192.jpg)：全身可见，下巴抬起，前景无遮挡。 |
| f216 | [JPEG](off-f216.jpg)：脸、近侧肩甲和双靴可见，保持 idle。 | [JPEG](on-f216.jpg)：头朝上，头颈轮廓清楚，角色未裁切。 |
| f267 | [JPEG](off-f267.jpg)：全身可见，头部只有轻微上扬。 | [JPEG](on-f267.jpg)：四组中仰头最明显，全身无遮挡。 |
| f383 | [JPEG](off-f383.jpg)：头接近水平，双靴完整，无遮挡。 | [JPEG](on-f383.jpg)：较 f267 收回，头仍略抬，全身可见。 |

八张 JPEG 保留 PC 返回的 1920×1080 样本；对照页是完整画幅缩放（1984×696、q88），未裁剪。远处可见诊断地形，前景没有用于判断脚部接地的地面；未验地形、贴地或完整动画片段。

## 凭据

归档的原始 CSV、采集回执、八张 JPEG 和对照页见 [SHA256SUMS](SHA256SUMS)。以下为未复制入库的 desk 凭据：

| Desk 凭据 | SHA-256 |
| --- | --- |
| 010 请求 JSON | `8f9856812a16adc4b102d3bcd778ba92203b21ac4d61cc0a140e704a9edc5ae3` |
| 010 回执 JSON | `2963e727db166d6839fdb9462e9ef922ae8bfa24b075730b507eaf3680b84bdd` |
| `test-1.log` | `e7e3a5db779b082617e64d84443dbcbe894108ea534188e124847ab05b44679f` |
| `.lpc/lpc-run.json` | `c943018fe5b007d539b97c2d480d47dd75f7cdb77945fa3807aefeeb3105eb4a` |
| `.lpc/run.log` | `c85f8e8371c0714ca35392d599bce5ebba046f8b9232db9520fb3996fec41f89` |

本作业不替代正式 INTEG 门禁、不作默认关闭像素等同结论，也未运行 amax/Vulkan 或 FF。
