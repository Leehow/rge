# ENG-ROCK：INTEG 第二轮默认关闭像素门禁（失败留档）

leehowpc / RTX 5080 / DX12，release，1280×720，4× MSAA，基线 `d59df814`、候选 `9b210b25`、三项资产环境在两边清空。这里的图是**旧失败**，不是修补后的结果。[摘要](summary.json)列出全部无损 PNG 的哈希和逐像素差异。原始 PNG 与两侧 gate.json 见 desk 的 `lanes/integ/evidence/engrock2-pre-d59df814/{base,cand}/`，作业 ID 见摘要。

[并排审阅图](comparison.jpg)（左基线、右候选；圈标差异位置）。两侧 [dragon_orbit 基线](dragon_orbit-base.jpg) / [候选](dragon_orbit-candidate.jpg)：俯视城堡上部和林地，画面上部远山无前景遮挡，1 个差异点在远山而非城堡。[road_approach 基线](road_approach-base.jpg) / [候选](road_approach-candidate.jpg)：城堡塔楼可辨、底部有树遮挡，右侧近景坡面完整可辨，2 个差异点都在坡面。JPEG 仅用于审阅，比较使用原始 PNG，零原点左上角。

| 镜头 | 坐标 | 基线 RGB | 候选 RGB |
| --- | --- | --- | --- |
| Rivervale / dragon_orbit | (874, 19) | (121, 106, 110) | (120, 105, 110) |
| Rivervale / road_approach | (1042, 476) | (40, 28, 20) | (39, 28, 20) |
| Rivervale / road_approach | (1063, 541) | (45, 32, 18) | (46, 32, 18) |

8 张主图 6 张相同，4 张 composition 图全相同；三处所在的 1/4 分辨率采样邻域均为 Terrain。最大通道差 1。保留原基线和原零像素门槛。
