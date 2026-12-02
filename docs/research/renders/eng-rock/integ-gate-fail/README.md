# Rivervale road_approach：修补前失败门禁的审阅图

`road-approach-failed-pair.jpg`：同一镜头、leehowpc / DX12 / release，左 `d59df814`，右 `a5923fce`；前景岩坡与城堡均可辨，树遮住部分下层城墙。圆圈标出源 PNG 中仅有的 3 个变化点，均在右侧岩坡内；JPEG 仅供定位，不能用于像素判定。

原件由 desk 保存于 `lanes/integ/evidence/engrock-pre-d59df814/{base,cand}/rivervale/road_approach.png`。基线作业 `20261128-081733-7484-m1b-base-6d2ce8`；失败候选作业 `20261128-084010-23351-integ-engrock-pre-39d0df`。

| 1280×720 像素坐标（左上角为零） | 基线 RGB | 候选 RGB |
| --- | --- | --- |
| (1233, 423) | (43, 32, 20) | (43, 33, 20) |
| (1042, 476) | (40, 28, 20) | (39, 28, 20) |
| (1063, 541) | (45, 32, 18) | (46, 32, 18) |

基线 PNG SHA-256：`9fcdadb6785211b98f6289a64940a887729486887a97753fb76f53e2825bad9e`；候选 PNG：`946919e52d0ecaa90b25ce376e80b8f72eb5b9693ebe3c0fe384d60c917cdcc0`；审阅 JPEG：`8fc7b894db4d61a74738932b4c642e58530b2bd41dd75a707bfa8135f61080d5`。

这里不含修补后 GPU 结果，不是基线变更提案。
