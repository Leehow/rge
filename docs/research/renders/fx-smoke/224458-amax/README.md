# FX-SMOKE 224458：amax 480p 关／开烟诊断

在同一试用提交、同一 amax／Vulkan GPU 上，开烟后塔楼间可见两小处淡灰烟；变化集中在城堡局部。两张图可用来判断烟效，但各有同样的 81 个构件实例未放置，**不作为完整资产展图或关烟零差异门禁**。

[并排对照](comparison.jpg) · [关烟](smoke-off.jpg) · [开烟](smoke-on.jpg) · [原图及审阅图 SHA-256](sha256.json)

## 实测条件与作业

- 来源：`claude/fx-smoke-trial@eb4e595f9e02a9689cacd4419b9a4bbbc0d908e7`。两次均为 Git 工作树 0 个改动；amax 快照额外计入 Git 忽略的私有资产，因此渲染戳显示 `dirty=true`。两帧的快照树同为 `d0dd71f8e0f5732549bf856b393ffdeef726f45e`。
- `host=amax backend=vulkan`，两次均为实际记录的 GPU0／RTX 3090、驱动 560.35.05，同一设备 UUID。模块库 `target/showcase-kit/library`，两次 manifest SHA-256 同为 `85f5f00dd75735a5046b6ae0149b29e0b1e166f56520720b1f36d818a8e9f8f9`；两份场景输入的 SHA-256 均与对应 Git blob 的原始字节匹配。
- 两次均通过 Desk 串行执行 `AGF_CAPTURE_PNG=1 agf scene-gate --world <world> --only concept_castle --size 854x480 --samples 4 --no-ablation --profile-frames 0 --module-library target/showcase-kit/library`。106 机位：eye `[-16.626,20.057,138.35]`，target `[30.207,38,27.868]`，垂直 FoV 32°。1014 灯光：相对机位方位 60°、高度 35°、5164 K、48,000 lx。

| Desk 请求 | 场景 | 作业 ID | 实测结果 |
| --- | --- | --- | --- |
| 008 | `examples/worlds/showcase-v6.world.json` | `20261126-224625-38055-fx-smoke-trial-4d6066` | Desk / amax 均报 20：GPU 产出 PNG 与 `gate.json` 后，多余的 `--pull` 查找不存在的目录。按原作业 ID 取回，无重渲染。 |
| 009 | `examples/worlds/showcase-v6-smoke-on.world.json` | `20261126-225232-17661-fx-smoke-trial-4d6066` | amax 记录为 0；本地转录遇到 `Errno 35`，Desk 回执仍报 20。按原作业 ID 取回，无重渲染。 |

原始 PNG、`gate.json`、`.lpc/lpc-run.json` 和完整远端日志见 Desk 的 `lanes/fx-smoke-trial/submit-results/008-e0g_vr00/render/`、`009-alhpgxhh/render/`。amax 远端原件位于各自作业目录 `jobs/<job-id>/result/`。Desk 回执保留原状态，未改写。

## 目检与数字

- **关烟**：城堡主体完整入画，左缘树和前景草未挡住塔楼，树冠只盖住少量坡脚；底边为草地，未见地形剖面，塔楼间无可辨识的烟。
- **开烟**：塔楼间多了两小处淡灰烟，暗墙前较容易看见；城堡轮廓仍清晰，前景未遮挡主要塔楼，底边未见地形剖面。
- 构图检查两帧均 **10/10**；城堡语义类别占画面 **11.69%**（不是城堡自身的可见比例）。PNG 解码 RGB 比较：**937 / 409,920 像素变化（0.229%）**，最大通道差 83、全图平均通道差 0.02245（0–255），变化像素包围框 `[376,187,547,236)`（左上为原点，右下不含）。
- 两份记录的 `world_assets_fallback` 都为空，完整运行日志也无 Desk 资产回退正则命中；但两份日志有**完全相同**的 81 条构件未放置诊断（70 条模型未找到、11 条超纹理预算）。所以两图可比较这一试用场景的烟效，不能证明资产齐全。没有调整预算、门禁或基线。

未发 4K，未合并试用分支。完整资产展图待解决构件加载后重拍；功能关闭的 8 机位门禁另等无私有包的 amax／Vulkan 基线。
