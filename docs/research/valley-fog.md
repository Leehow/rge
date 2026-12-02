# 共享谷雾：方案与世界数据合同

## 先例与选择

- [Epic：Exponential Height Fog](https://dev.epicgames.com/documentation/en-us/unreal-engine/exponential-height-fog-user-guide?application_version=4.27) 分开控制基准高度、垂直衰减和起雾距离。起雾距离可保护近景；文档也将这种解析雾与需要视锥体积采样的体积雾区分开。
- [Godot：Environment and post-processing](https://docs.godotengine.org/en/4.5/tutorials/3d/environment_and_post_processing.html) 将简化距离雾与高度雾作为各自的艺术控制，另提供体积雾。AGF 要求低海拔和距离同时影响同一份介质，不能用两种雾的独立覆盖代替沿光线积分。
- 本地已有光束 pass 的不透明深度、MSAA 最近覆盖样本与 HDR 混合，可复用。谷雾不需要另建 froxel、修改大气 LUT、按远山材质开第二套雾、或增加着色器注册项。相较已有按终点高度近似的旧雾，使用整段光线积分，高机位向下看也能累计低海拔路径。计算不依赖阴影级联距离。

## 数据与合成

只有一个入口：`atmosphere.valley_fog`。近河谷和远盆地使用同一套字段，不增加 terrain 专用参数。可加载的覆盖文件见 [Rivervale 示例](../../examples/worlds/rivervale-valley-fog.world.json)；它不是 showcase 试镜结果。例：

```json
{"atmosphere":{"valley_fog":{"enabled":true,"base_height_m":14,"scale_height_m":72,"extinction_per_m":0.0008,"start_m":180,"anisotropy":0.50}}}
```

| 字段 | 默认 | 含义 |
| --- | ---: | --- |
| `enabled` | false | 省略对象、空对象、false 或零消光均不启用 |
| `base_height_m` | 0 | 基准世界 Y（米）；其下密度封顶，避免指数溢出 |
| `scale_height_m` | 45 | 基面上密度降至 1/e 的高度差（米） |
| `extinction_per_m` | 0.001 | 基面消光（每米） |
| `start_m` | 0 | 相机到起雾点的射线距离（米），之前严格透明；之后随累积光程连续增加 |
| `anisotropy` | 0.45 | Henyey–Greenstein 前向散射系数 |

在深度界定的区间内按基准面切段，积分饱和指数剖面；接近平视时使用泰勒极限。用 Beer–Lambert 透射率合成 `L_scene*T + L_fog*(1−T)`，光源为现有天空环境项与太阳。它是场景表面和天空上附加的一层近地雾，不替代行星散射，也不是云体积、局部雾团或带阴影的光束。现有显式 `scattering.sun_shafts` 仍是独立的艺术光束效果；不要把它的旧近地消光参数复制到远地形作为第二套谷雾。

该层在已有 HDR 光束通道内合成，以光栅场景深度为止点；无几何覆盖时用相机远裁面。它不解析半透明物体或云内的逐段深度，不能用来判定云层和谷雾交界是否在物理上正确。关闭时不启动额外通道；已有光束开启时，谷雾关闭不改变其合成公式。
