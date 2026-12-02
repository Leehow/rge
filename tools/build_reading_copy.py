#!/usr/bin/env python3
"""Generate reading editions from canonical chapters; no engine execution."""
from pathlib import Path
import json
import re

ROOT = Path(__file__).resolve().parents[1]
PARTS = [
    ('01-product.md', '01 产品需求', '01-产品需求'),
    ('02-architecture.md', '02 Rust 架构', '02-rust-架构'),
    ('03-protocol.md', '03 后端协议', '03-后端协议'),
    ('04-render-assets.md', '04 资产与交互', '04-资产与交互'),
    ('05-agent-tooling.md', '05 Agent 工具', '05-agent-工具'),
    ('06-implementation.md', '06 实施与验收', '06-实施与验收'),
    ('07-decisions-sources.md', '07 决策与来源', '07-决策与来源'),
    ('08-renderer.md', '08 自研渲染器', '08-自研渲染器'),
    ('09-testing.md', '09 测试体系', '09-测试体系'),
    ('10-test-contracts.md', '10 机器测试合同', '10-机器测试合同'),
]


def chapter(filename, title, included):
    lines = (ROOT / 'docs' / filename).read_text(encoding='utf-8').splitlines()
    result = [f'## {title}']
    inside = False
    for line in lines[1:]:
        if line.startswith('```'):
            inside = not inside
        if not inside and re.match(r'^#{2,5} ', line):
            line = '#' + line
        result.append(line)
    text = '\n'.join(result)
    for source, source_title, anchor in PARTS:
        if source in included:
            text = text.replace('](' + source + ')', '](#' + anchor + ')')
        else:
            text = re.sub(r'\[([^\]]+)\]\(' + re.escape(source) + r'\)',
                          lambda m: m.group(1) + '（见完整设计的' + source_title + '）', text)
    return text


def example(title, relative):
    return '\n\n'.join([
        '### ' + title,
        '包内文件 `' + relative + '`。',
        '```json\n' + (ROOT / relative).read_text(encoding='utf-8').strip() + '\n```',
    ])


def validation_text():
    wire = json.loads((ROOT / 'VALIDATION_REPORT.json').read_text())
    test = json.loads((ROOT / 'examples/tests/SPEC_VALIDATION_REPORT.json').read_text())
    return (
        f'协议与内容检查：{wire["schema_count"]} 份 Schema、{wire["positive_examples"]} 个正例、'
        f'{wire["negative_cases"]} 个坏例、{wire["trace_messages"]} 条消息 trace。'
        f'测试规格检查：{test["schemas_checked"]} 份 Schema、{test["positive_documents_checked"]} 份正例文档、'
        f'{test["suite_definitions_checked"]} 个 suite 定义、{test["case_definitions_checked"]} 个 case 定义、'
        f'{test["negative_documents_rejected"]} 个坏例。'
        '这些是实际执行的规格校验，不能称为引擎用例通过；Rust 引擎、GPU、窗口、真机性能和真实 TRPG 接入尚未实现或执行。'
        'fixture providers 当前均 planned，批准的图像基线为 0。'
    )


header = '''# AGF 自研游戏表现层：产品、架构与测试设计

**设计 v0.2　2026 年 11 月 21 日**

AGF 是面向 AI 编程工作方式的 Rust 原生 2D/3D 游戏表现层。它独立提供地图、相机、角色/物件呈现、鼠标交互、原生 UI、资产与 Agent 工具，通过协议连接外部规则或模拟后端。Rust + wgpu + WGSL 自研 renderer 是本版的正式路线。

本次重写把研发自由与验证效率放在架构中心：CPU 核心可独立验证，GPU/窗口有真实执行路径，优化有小型参考，失败留下可重放证据，日常按风险选测，发布按资格矩阵验收。不预设 AI 开发工期或未经测量的性能。

设计版本为 v0.2；wire 为 agf/0.1、content 为 agf-content/0.1、test 为 agf-test/0.1。内部渲染变更不强迫后端改协议。

## 使用方式

交给 Codex 时推荐提供完整 AGF_Codex_Kit_v0.2.zip，从 CODEX_START.md 开始。包内有规范分章、3 份 JSON Schema、协议/内容例、机器测试规格、正反例、消息 trace、AGENTS.md 和已经可运行的 Python 合同校验脚本。

当前交付是完整实施规格与合同素材，尚无已实现的 Rust 引擎。所有性能目标和 GPU 测试均需在实施阶段真实执行。分章为维护源，本文件由 tools/build_reading_copy.py 生成。

## 阅读目录

'''
sections = [header + '\n'.join(f'- [{title}](#{anchor})' for _, title, anchor in PARTS)
            + '\n- [11 关键完整示例与交付校验](#11-关键完整示例与交付校验)\n']
included = {filename for filename, _, _ in PARTS}
sections.extend(chapter(filename, title, included) for filename, title, _ in PARTS)
appendix = ['## 11 关键完整示例与交付校验',
            '以下示例来自包内相应文件。内容中的 builtin 是待实施的符号资源，测试中的 provider 是待实现夹具；没有用占位图片冒充 GPU 结果。']
for title, relative in [
    ('项目入口', 'examples/content/project.agf.json'),
    ('同一逻辑空间的两种相机', 'examples/content/hall.scene.json'),
    ('角色与门的双模式绑定', 'examples/content/prefabs.json'),
    ('权威快照', 'examples/valid/01-snapshot.json'),
    ('结构化动作', 'examples/valid/02-command-open.json'),
    ('自由文本意图', 'examples/valid/03-command-intent.json'),
    ('原子更新', 'examples/valid/04-patch-open.json'),
    ('命令终态', 'examples/valid/05-command-result.json'),
    ('程序化房屋配方', 'examples/content/house.recipe.json'),
    ('2D token 配方', 'examples/content/token.recipe.json'),
    ('2D 行动测试规格', 'examples/tests/valid/02-door-2d.json'),
    ('颜色与奇数宽读回测试规格', 'examples/tests/valid/06-color-readback.json'),
    ('明确未执行的测试报告', 'examples/tests/valid/11-not-run-report.json'),
]:
    appendix.append(example(title, relative))
appendix += ['### 本次真实校验范围', validation_text()]
sections.append('\n\n'.join(appendix))
full = '\n\n'.join(sections) + '\n'
(ROOT / 'AGF_FULL_SPEC.md').write_text(full, encoding='utf-8')

test_parts = [PARTS[8], PARTS[9], PARTS[5]]
test_header = '''# AGF 自研版测试方案与实施验收

**设计 v0.2　2026 年 11 月 21 日**

本文件完整收录测试体系、机器测试合同和实施/验收路线。配合完整 AGF 设计中的 Rust 架构、自研渲染器、协议与资产合同使用。目标是缩短 AI 开发的验证与失败定位周期，保持可观察结果和发布资格的可信度。

这里的引擎、GPU、窗口、性能用例是待实现与待执行合同。当前可运行的是文档包的 Python 规格校验；不把预期结果、planned fixture 或基线元数据称为真实引擎通过证据。

## 目录

'''
test_sections = [test_header + '\n'.join(f'- [{title}](#{anchor})' for _, title, anchor in test_parts)]
test_included = {name for name, _, _ in test_parts}
test_sections.extend(chapter(name, title, test_included) for name, title, _ in test_parts)
test_sections += ['## 交付时的规格校验', validation_text()]
test = '\n\n'.join(test_sections) + '\n'
(ROOT / 'AGF_TEST_PLAN.md').write_text(test, encoding='utf-8')
print(json.dumps({
    'outputs': [
        {'path': 'AGF_FULL_SPEC.md', 'bytes': len(full.encode()), 'characters': len(full)},
        {'path': 'AGF_TEST_PLAN.md', 'bytes': len(test.encode()), 'characters': len(test)},
    ]
}, ensure_ascii=False))
