# FX-WIND 0001：统一风场移植说明

## 结论

不新造第二个风模型。采用本仓库 W‑1 的环境场、植被权重、布边约束和转子行为；
以 SHOWCASE-FX 在 `2c7ffce4` 的 `docs/handoff/showcase-fx-plan.md`
为协调依据（在协调分支读取，不从此分支引用）。不整合 `d9a847a4`：
方案对该分支的整支试合报告 22 个冲突，并涉及共享布局、深度和运动向量。
本轮只做资产几何分离、拟用参数和拍摄脚本，不改引擎或 shader 注册。

- [Godot：global / per-instance shader uniforms](https://godotengine.org/article/godot-40-gets-global-and-instance-shader-uniforms/)：
  强度和方向全场共享，植被和烟各自解释。采用这种分工，不引入 Godot。
- [Crytek：Crysis procedural vegetation](https://developer.nvidia.com/gpugems/gpugems3/part-iii-rendering/chapter-16-vegetation-procedural-animation-and-shading-crysis)：
  沿风向的主弯与叶尖细节分开，锚点附近不弯；与 W‑1 权重路线一致。
  不移植外部示例代码，不新增依赖或第三方许可。
- [Blender 的 glTF 导出说明](https://docs.blender.org/manual/en/5.1/addons/import_export/scene_gltf2.html)：
  独立对象的局部变换可以导出；保留静态塔身，把活动叶片做成独立资产／节点。用引擎风速驱动角度，不把一种固定风烘焙成 GLB 循环。

## 最小引擎切片（待协调审阅）

| 消费面 | 复用与核验 |
| --- | --- |
| 地表草、植被模型、impostor、旗布 | W‑1 `9d5be3c8` + `4c1a0ae8` 权重 + `71d8c631` 上传修订。在主绘制、深度、阴影与运动向量共享变形；旗布固定缝边而非全物体位移。缺省（无 world wind 字段）完整走旧路径，保留旧世界原本就有的草树动画；不把“功能关闭”定义为全场静止。 |
| 转子 | W‑1 `WindRotor` 的限速和绝对时间求角度。旧代码转整件 shape，不能直接绑定已烘焙风车；朝向使用轴向入流，并以真实 local hub 做枢轴。零相位应还原静态外观。 |
| 烟 | 常驻粒子由 FX-SMOKE 协调移植；使用同一风速采样接口，不引入 W‑1 下洗、wake、第二套 wind.rs 或火焰事件。 |
| 河面 | 同一风场只驱动表面小波，不替换河流流速、不改水网格和水位。W‑1 借用的 `water_refr.z` 现已供 IBL 云量使用，不移植该槽位。 |
| 云 | 用位移积分驱动同一体积云密度／云影坐标；当前 shader 采样 `p + offset`，要让形状顺风移动，采样偏移须取负；静态 HDRI 不可当会动的云。显式开启体积云并按镜头检查是否重复，不改 1014 灯。 |

W‑1 在 `wind.rs` 先将时间相位按 1 回卷再乘方向，斜风时噪声 UV 会跳；
应在乘方向后按分量回卷，CPU/GPU 双侧一致（current / previous 与阵风 / 湍动各自取样），并测约 5.333 秒及 8 秒前后的连续性。
原 rotor 用场的基础速度和独立正弦，不是轴向局部阵风；移植时需明确使用
同场风的低通量以及可 seek 的角度积分，而不是每帧将瞬时角速度乘绝对时间。

## Showcase 资产和门禁

- `showcase-v6.world.json` 中 `windmills: []`；现有主体是
  `rivervale-castle.windmill-mill` / `arch_rivervale-castle_windmill-mill`。
  `windmills[].model` 当前也是静态整模。轴点来自 arch 配方
  `(0, height_m + 1, -(radius_top_m + 1))`；旋转局部 Z。塔身、烟囱、原机位和灯光独立于参数原型。
- `lib_arch_bldg.py::windmill_parts` 源头保留轴杆/塔身，分出四帆；
  `windmill` 按原顺序重组，不改变现有离线烘焙输入。下游应复用原 UV、材质和天气权重，
  不用世界名分支、不根据共用 timber 材质拆帆、不替换塔身或地脚。
- 接线后先检查关闭功能的八机位逐像素基线，再在同一 LEEHOWPC / DX12
  用 106 机位、1014、854×480 / 4×MSAA 做 PNG 前后对照，检查缺包、可见主体和底边。
  时间序列另核对近景草、树冠、旗锚点、轴杆固定、烟的源点及顺风方向；
  河面/云若被遮挡需要诊断机位，不用不可见素材宣称通过。烟测审阅前不安排 4K。

## 0002：C1 适配取舍

[NVIDIA 的程序树实现](https://developer.nvidia.com/gpugems/gpugems3/part-i-geometry/chapter-6-gpu-generated-procedural-wind-animations-trees)
支持用世界空间平铺场驱动多个实例；[Godot 的原生实例 uniform 实现](https://godotengine.org/article/godot-40-gets-global-and-instance-shader-uniforms/)
则将风方向、强度与实例权重分开。二者均支持复用 W‑1 的公共场和根部权重，
但不证明当前 C1 的阴影和重投影天然正确：这些路径必须分别核对。
[Blender 5.3 glTF](https://docs.blender.org/manual/en/5.3/addons/scene_gltf2.html)
可保存独立对象的局部坐标与节点变换；因此先导出静止塔身与独立转子，
不在本轮把转子接进引擎，也不替换生产资产。
