# 风车节点与固定旗缘：实现依据

- [Khronos glTF 2.0 节点和动画](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#nodes)：旋转是节点状态，不是网格状态。AGF 的静态场景节点使用矩阵而不是 glTF TRS 通道；转子用独立 placement 并保留网格 Arc，局部枢轴由前后平移表达。
- [Crytek 的 Crysis 顶点程序动画](https://developer.nvidia.com/gpugems/gpugems3/part-iii-rendering/chapter-16-vegetation-procedural-animation-and-shading-crysis)：全局风和顶点权重/多个波形可叠加，适用于无碰撞细节。旗面使用旗缘距离，风场提供强度、阵风和噪声；草和树沿用本来路径。
- [Blender 固定布料顶点](https://docs.blender.org/manual/en/latest/physics/cloth/settings/shape.html)：模拟和程序摆动都采用硬固定旗缘。比较模式只模拟小网格与结构边，不搬入 Blender 求解器，也不声称模拟自碰撞。
- 本地前置：`23a2217d`（转子 DTO、积分、局部 Z 薄片拆分与旗帜 DTO）、`c9852562`（grounded mesh 的帆面枢轴恢复）、`98766a53`（参考旗帜波形与运行节点标识；不采纳逐帧帆网格烘焙）。不移入试验世界、烟粒子或堡门特例。
