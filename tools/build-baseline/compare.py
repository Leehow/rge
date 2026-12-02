#!/usr/bin/env python3
"""Compare before/after build-baseline measurements.json files and emit a Markdown table.

Reads measurements.json produced by tools/build-baseline/measure.ps1 across before
(e.g. dev, release) and after (e.g. dev, dev-opt, release) exclusive-window runs.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

SCENARIO_ORDER = [
    ("cold", "冷构建"),
    ("no-change", "无改动"),
    ("touch-wgsl", "touch WGSL"),
    ("edit-rust-line", "Rust 一行改动"),
]

PROFILE_ORDER = ["dev", "dev-opt", "release"]


def load_json(path: Path) -> dict[str, Any]:
    with path.open("r", encoding="utf-8-sig") as f:
        data = json.load(f)
    if not isinstance(data, dict) or "rows" not in data:
        raise ValueError(f"{path}: missing top-level 'rows' field")
    return data


def index_rows(doc: dict[str, Any]) -> dict[tuple[str, str], dict[str, Any]]:
    idx: dict[tuple[str, str], dict[str, Any]] = {}
    for row in doc.get("rows", []):
        key = (str(row["profile"]), str(row["scenario"]))
        idx[key] = row
    return idx


def fmt_wall(row: dict[str, Any] | None) -> str:
    if row is None or row.get("wall_seconds") is None:
        return "—"
    return f"{float(row['wall_seconds']):.3f}"


def fmt_cpu(row: dict[str, Any] | None) -> str:
    if row is None:
        return "—"
    v = row.get("cpu_peak_percent")
    if v is None:
        return "n/a"
    return f"{float(v):.2f}"


def fmt_speedup(before: dict[str, Any] | None, after: dict[str, Any] | None) -> str:
    if before is None or after is None:
        return "—"
    bw = before.get("wall_seconds")
    aw = after.get("wall_seconds")
    if bw is None or aw is None or float(aw) <= 0.0:
        return "—"
    ratio = float(bw) / float(aw)
    delta = float(aw) - float(bw)
    sign = "+" if delta > 0 else ""
    return f"{ratio:.2f}× ({sign}{delta:.2f}s)"


def check_invariants(label: str, doc: dict[str, Any]) -> list[str]:
    warnings: list[str] = []
    if doc.get("status") != "passed":
        warnings.append(f"{label}: status={doc.get('status')!r} (expected 'passed')")
    if doc.get("mode") != "Measure":
        warnings.append(f"{label}: mode={doc.get('mode')!r} (smoke runs must not enter official table)")
    for row in doc.get("rows", []):
        prof = row.get("profile")
        scen = row.get("scenario")
        rebuilt = row.get("rebuilt_targets") or []
        if scen == "no-change" and len(rebuilt) != 0:
            warnings.append(f"{label} {prof}/{scen}: expected 0 rebuilt targets, got {rebuilt}")
        elif scen == "touch-wgsl" and "agf_render" not in rebuilt and "agf-render" not in rebuilt:
            warnings.append(f"{label} {prof}/{scen}: expected agf_render in rebuilt targets, got {rebuilt}")
        elif scen == "edit-rust-line" and "agf_assets" not in rebuilt and "agf-assets" not in rebuilt:
            warnings.append(f"{label} {prof}/{scen}: expected agf_assets in rebuilt targets, got {rebuilt}")
    return warnings


def render_comparison(before: dict[str, Any], after: dict[str, Any]) -> str:
    if before.get("host") != after.get("host") or before.get("platform") != after.get("platform"):
        raise ValueError(
            f"Host/platform mismatch: before=({before.get('host')}, {before.get('platform')}) "
            f"vs after=({after.get('host')}, {after.get('platform')})"
        )

    b_idx = index_rows(before)
    a_idx = index_rows(after)

    warnings = check_invariants("before", before) + check_invariants("after", after)
    for field in ("rustc", "cargo_jobs"):
        if before.get(field) != after.get(field):
            warnings.append(
                f"env diff `{field}`: before={before.get(field)!r} vs after={after.get(field)!r}"
            )

    lines: list[str] = [
        f"- Host: `{before.get('host')}` ({before.get('platform')})",
        f"- 优化前 job: `{before.get('job')}` (`{before.get('commit')}`, linker=`{before.get('linker_config', 'msvc link.exe (default)')}`, wrapper=`{before.get('rustc_wrapper') or 'none'}`, jobs=`{before.get('cargo_jobs')}`)",
        f"- 优化后 job: `{after.get('job')}` (`{after.get('commit')}`, linker=`{after.get('linker_config', 'rust-lld / unspecified')}`, wrapper=`{after.get('rustc_wrapper') or 'none'}`, jobs=`{after.get('cargo_jobs')}`)",
        f"- Toolchain: `{after.get('rustc')}`",
    ]
    if warnings:
        lines.append("")
        lines.append("### 核查提醒")
        for w in warnings:
            lines.append(f"- {w}")

    lines.extend(
        [
            "",
            "| Profile | 场景 | 优化前 wall (s) | 优化前 CPU 峰值 (%) | 优化后 wall (s) | 优化后 CPU 峰值 (%) | 加速比 / 差值 |",
            "| --- | --- | ---: | ---: | ---: | ---: | ---: |",
        ]
    )

    for prof in PROFILE_ORDER:
        for scen_key, scen_label in SCENARIO_ORDER:
            b_row = b_idx.get((prof, scen_key))
            a_row = a_idx.get((prof, scen_key))
            if b_row is None and a_row is None:
                continue
            lines.append(
                f"| {prof} | {scen_label} | {fmt_wall(b_row)} | {fmt_cpu(b_row)} "
                f"| {fmt_wall(a_row)} | {fmt_cpu(a_row)} | {fmt_speedup(b_row, a_row)} |"
            )

    # Extra convenience table: daily scene-gate/capture profile switch (before release -> after dev-opt)
    has_rel_before = any((("release", s) in b_idx) for s, _ in SCENARIO_ORDER)
    has_devopt_after = any((("dev-opt", s) in a_idx) for s, _ in SCENARIO_ORDER)
    if has_rel_before and has_devopt_after:
        lines.extend(
            [
                "",
                "### 日常验证档位对照（优化前 `release` → 优化后 `dev-opt`）",
                "",
                "| 场景 | 优化前 release wall (s) | 优化后 dev-opt wall (s) | 加速比 / 差值 |",
                "| --- | ---: | ---: | ---: |",
            ]
        )
        for scen_key, scen_label in SCENARIO_ORDER:
            b_row = b_idx.get(("release", scen_key))
            a_row = a_idx.get(("dev-opt", scen_key))
            lines.append(
                f"| {scen_label} | {fmt_wall(b_row)} | {fmt_wall(a_row)} | {fmt_speedup(b_row, a_row)} |"
            )

    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", required=True, type=Path, help="Before measurements.json")
    parser.add_argument("--after", required=True, type=Path, help="After measurements.json")
    parser.add_argument("--out", type=Path, help="Optional output Markdown path (default: stdout)")
    args = parser.parse_args(argv)

    before = load_json(args.before)
    after = load_json(args.after)
    md = render_comparison(before, after)
    if args.out:
        args.out.write_text(md, encoding="utf-8")
    else:
        sys.stdout.write(md)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
