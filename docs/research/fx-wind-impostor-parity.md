# FX-WIND 0004：远景树替身的 wind-off 像素回归

`175631` 在同一 leehowpc / DX12、无私有素材、640×480、1 sample 下用两个独立批次复现
`rivervale / dragon_orbit` 的 `(197,260)`：`(77,76,51)` → `(77,77,51)`。
首个变化提交为 `1a96946a`。现存 PNG 的该坐标落在远处树冠。河谷的森林包含近景网格、
中距替身和远处地形冠层，屏幕位置本身不能鉴定绘制者、投影或预通道贡献。

优先验证的表达式是 `impostor_sway` 中的旧式
`vec3f(0.85,0.,0.52)*top*top*0.0011*(0.7+gust)`，以及其进入
`world += impostor_sway(center, 2.*rw)*(corner.y*0.5+0.5)` 的结果。
移植没有改变旧表达式的文本，却把它放在一个读取 uniform、可走纹理采样和提前返回的函数中。
这是代码生成差异的候选，不是已证实的浮点收缩或通道归因。旧表达式和外围顶点计算保持不变；
冷态和热重载都显式选择顶点特化值，主绘制、深度/法线和投影一起选择。
环境风特化首次用到才创建；不改变其他风消费者。

已有实践：[Unity 静态着色器变体](https://docs.unity.com/en-us/engine/6000.6/manual/materials-and-shaders/shaders/writing-custom/shader-writing/sl-multiple-program-variants/shader-conditionals-choose-a-type)
用独立编译变体隔开动态分支；[Khronos 特化常数示例](https://docs.vulkan.org/samples/latest/samples/performance/specialization_constants/README.html)
说明在创建 pipeline 前提供常数让驱动移除未用路径。两者支持采用特化代替 uniform 分支，
但都不能证明本项目 DX12 的代码生成或最终输出逐位相同，需要实际 PNG 对照。

## 验证

- 013（城堡四机位）和 014（河谷四机位，原外部相机文件）原样复用 010/011 的世界、机位和无损选项。
  两组基准固定为 `835994c4`，每组必须逐机位检查解码 PNG 的 changed_pixels 和 max_abs 均为 0；
  desk 回执 exit 0 表示作业完成，不等于像素门禁通过。
- 015 运行 `agf-render` 的 `impostor_gpu` 测试目标。单棵流式替身使用真实 atlas；
  环境风必须改变读回，修改风摆增益及 WGSL 的默认值后，显式关闭和静风必须恢复原有像素，
  编辑后的热／冷启动输出必须相同。
- 如果 014 归零，证明本次替身特化消除了该可见回归，但不能单凭该结果辨别主绘制、预通道或投影。
  需要更细归因时，在相同机位独立切换三条 pipeline 的旧运行时分支，比较首个变化的中间读回；
  不用 JPEG、容差或跳过某道 pass 的输出代替八机位门禁。
