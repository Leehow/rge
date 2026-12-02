#!/usr/bin/env python3
"""Check documentation deliverable integrity, never engine functionality."""
from pathlib import Path
import hashlib
import json
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
issues = []
files = sorted(p for p in ROOT.rglob('*') if p.is_file() and '__pycache__' not in p.parts)
md_files = [p for p in files if p.suffix == '.md']
json_files = [p for p in files if p.suffix == '.json']
relative_names = [str(p.relative_to(ROOT)) for p in files]
if len({name.casefold() for name in relative_names}) != len(relative_names):
    issues.append('Case-folded path collision')
for expected in ['CODEX_START.md', 'AGENTS.md', 'AGF_FULL_SPEC.md', 'AGF_TEST_PLAN.md',
                 'docs/08-renderer.md', 'docs/09-testing.md', 'docs/10-test-contracts.md',
                 'schemas/agf-v0.1.schema.json', 'schemas/agf-content-v0.1.schema.json',
                 'schemas/agf-test-v0.1.schema.json']:
    if not (ROOT / expected).is_file():
        issues.append('Missing required file: ' + expected)
for path in json_files:
    try:
        json.loads(path.read_text(encoding='utf-8'))
    except Exception as error:
        issues.append(f'Invalid JSON {path.relative_to(ROOT)}: {error}')

link_count = 0
for path in md_files:
    source = path.read_text(encoding='utf-8')
    inside = False
    visible = []
    for line in source.splitlines():
        if line.startswith('```'):
            inside = not inside
            continue
        if not inside:
            visible.append(line)
    if inside:
        issues.append('Unclosed code fence: ' + str(path.relative_to(ROOT)))
    for target in re.findall(r'\]\(([^)\s]+)\)', '\n'.join(visible)):
        if target.startswith(('http://', 'https://', 'mailto:', '#')):
            continue
        link_count += 1
        relative = target.split('#', 1)[0]
        if not (path.parent / relative).exists():
            issues.append(f'Broken local link: {path.relative_to(ROOT)} -> {target}')
    if re.search(r'Bevy 0\.20|bevy_egui|首版使用一个 Bevy|首个客户端复用 Bevy|五个生产 crate', source):
        issues.append('Obsolete engine decision: ' + str(path.relative_to(ROOT)))

wire = json.loads((ROOT / 'VALIDATION_REPORT.json').read_text())
tests = json.loads((ROOT / 'examples/tests/SPEC_VALIDATION_REPORT.json').read_text())
if wire['status'] != 'PASS' or tests['status'] != 'passed':
    issues.append('A required specification validator did not pass')
if wire['engine_implemented'] or wire['gpu_tests_run'] or tests['engine_tests_run'] or tests['gpu_tests_run']:
    issues.append('Unexpected engine execution claim in design-only report')

report = {
    'status': 'passed' if not issues else 'failed',
    'scope': 'Design document package structure, JSON syntax, Markdown links, fences and validator reports',
    'design_version': '0.2',
    'wire_version': 'agf/0.1',
    'content_version': 'agf-content/0.1',
    'test_version': 'agf-test/0.1',
    'canonical_chapters': len(list((ROOT / 'docs').glob('[0-9][0-9]-*.md'))),
    'json_schemas': wire['schema_count'] + tests['schemas_checked'],
    'wire_content_positive_examples': wire['positive_examples'],
    'test_positive_documents': tests['positive_documents_checked'],
    'negative_examples': wire['negative_cases'] + tests['negative_documents_rejected'],
    'test_suite_definitions': tests['suite_definitions_checked'],
    'test_case_definitions': tests['case_definitions_checked'],
    'wire_trace_messages': wire['trace_messages'],
    'checked_local_markdown_links': link_count,
    'engine_implemented': False,
    'engine_tests_run': False,
    'gpu_tests_run': False,
    'real_trpg_backend_connected': False,
    'approved_image_baselines': 0,
    'reading_files': {
        name: {'bytes': (ROOT / name).stat().st_size,
               'sha256': hashlib.sha256((ROOT / name).read_bytes()).hexdigest()}
        for name in ['AGF_FULL_SPEC.md', 'AGF_TEST_PLAN.md']
        if (ROOT / name).is_file()
    },
    'issues': issues,
}
(ROOT / 'PACKAGE_VALIDATION_REPORT.json').write_text(json.dumps(report, ensure_ascii=False, indent=2) + '\n')
print(json.dumps(report, ensure_ascii=False, indent=2))
if issues:
    sys.exit(1)
