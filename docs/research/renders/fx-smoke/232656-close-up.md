# FX-SMOKE 232656：关烟近景被模块库前置检查阻断

Desk 请求 016 在 `claude/fx-smoke-c1@dd7dda1ffebe303d3ff386c9a3a45cf3df17655c` 上执行，使用 amax/Vulkan、`examples/worlds/smoke-chimney-close.world.json`、`chimney_close`、854×480、4×MSAA、PNG，指定 `target/showcase-kit/library`。作业 `20261126-232708-75855-fx-smoke-c1-c35c2c` 在同步阶段明确报 `module library manifest not found: target/showcase-kit/library`，退出 **26**。前面的 `--copy-dest` 提示未阻止作业进入同步；实际阻断是模块库清单缺失。作业记录 `build_seconds=0`、`run_seconds=0`，无 GPU 设备记录、PNG 或 `gate.json`，不是视觉失败或成功。

原始回执、日志和运行记录分别位于 Desk 的 `lanes/fx-smoke/submit-results/016.json`、`lanes/fx-smoke/submit-results/016-0hr09rhr/render.log`、`lanes/fx-smoke/submit-results/016-0hr09rhr/render/.lpc/lpc-run.json`。已请 Desk 将 [008/009 验证过的同主机库](224458-amax/README.md)补到本车道，核验清单与文件后以新编号重试 016；须先验证厨房与烟囱真实可见，再从同一提交串行拍开烟帧。近景像素比较、审阅图与哈希、106 生产档以及 4K 本轮均未运行。没有改渲染代码、世界输入、门禁或基线。
