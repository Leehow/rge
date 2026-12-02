# ENG-ROCK：INTEG Gate 3 失败回放

[比较图](comparison.jpg)以黄色圆圈标出原图差异坐标；独立 JPEG 与比较图用于审阅，不用于计算像素。严格对照来自留存的 12 对 PNG；[像素与 SHA-256](pixels.json)记录全部输入及 5 个差异像素。左上是零原点。主图 5/8 完全一致；4/4 composition 一致；最大通道绝对差 1。

| 镜头 | 画面备注 |
| --- | --- |
| Castle-dragon / dragon_orbit | 两边都能看到城堡近侧塔群与墙体，外侧屋顶有构图裁切；黄圈在塔间露出的棕色表面，不在龙身。 |
| Castle-dragon / road_lookup | 两边主体城堡清楚，差异在左下缘棕色坡脚；没有逐像素深度分类来确认材质类别。 |
| Rivervale / road_approach | 两边山堡主要塔群仍可见，下墙被树遮挡；三个黄圈均在右侧近景陡坡，1/4 分辨率深度分类对应地形。 |

主机 leehowpc / RTX 5080 / DX12 / release，主图 1280×720、4× MSAA。两侧日志的环境块均未列出 AGF_PACK_DIR、AGF_PROJECT_ASSETS 或 AGF_DECAL_ATLAS；共用的生成资产目录未清空。这是门禁旧候选的失败证据，不是新改动的 GPU 结果。
