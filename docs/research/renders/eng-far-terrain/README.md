# ENG-FAR-TERRAIN：默认关闭像素回归

受测引擎 `b315f7f8`，参照 `25e5087a`。已查询并验证的证据与缺口见下文；不修改任何冻结基线。

## 002 · Rivervale，精简素材（非严格 pack-free）

- [并排审阅图](rivervale-default-off-comparison.jpg) · [逐镜头实测、原始 PNG SHA-256 和 Desk 记录定位](pixel-diff-002.json)
- amax / Vulkan / GPU 1，RTX 3090 驱动 560.35.05；两边均为 640×480、1× MSAA。镜头 eye/target/FOV、调色和景深逐项一致；工作树均干净。两边都没有私有素材包；amax 根据同一锁文件补入了同样的六项公开 Poly Haven 道具。因此只证明这一素材子集下的默认关闭结果，不把它记作严格 pack-free 或 Showcase 106 验收。
- 矩阵四项的 changed pixels / max channel delta / mean channel delta 均为 **0 / 0 / 0**。以 PNG 解码后的 RGB 计算，审阅 JPEG 不参与计算。逐块核对，四对 PNG 的图像数据块完全相同；原文件 SHA-256 不同只因取证标签。
- Desk 002 原回执在候选日志转发时因 Errno 35 返回 20，远端候选实际退出 0。对照由同一作业取回的候选 PNG 与原基线 PNG 在本地重新逐像素复算，未重拍，未更改原回执。

| 镜头 | 两边画面目视检查 |
| --- | --- |
| `concept_castle` | 城堡主体及远山可辨，前景树冠和右侧坡面遮住部分城堡底座；底边未见直线状地形截断。 |
| `road_approach` | 城堡上部可辨，中央树冠与右侧近坡遮挡较多，城堡底部在画面下缘；未见独立的地形断面。仅用于像素回归。 |
| `aerial_three_quarter` | 河道、林地和低处主城堡清楚，前景不遮主体，底边未见地形截断。 |
| `dragon_orbit` | 此 Rivervale 对照是俯视城堡的固定镜头；主体在画面下部，被底边切掉一部分，未见明显前景遮挡或地形截面。不作为飞龙镜头或构图验收。 |
