#!/usr/bin/env python3
"""Unit tests for tools/build-baseline/compare.py."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import compare  # noqa: E402


def sample_doc(
    job: str,
    profiles: list[str],
    wall_scale: float,
    *,
    host: str = "leehowpc",
    linker: str | None = "msvc link.exe",
    wrapper: str | None = None,
    no_change_rebuilt: list[str] | None = None,
) -> dict:
    rows = []
    for p in profiles:
        base = {"dev": 100.0, "dev-opt": 120.0, "release": 200.0}[p] * wall_scale
        rows.extend(
            [
                {
                    "profile": p,
                    "scenario": "cold",
                    "wall_seconds": base,
                    "cpu_peak_percent": 98.5,
                    "rebuilt_targets": ["agf_assets", "agf_render", "agf"],
                },
                {
                    "profile": p,
                    "scenario": "no-change",
                    "wall_seconds": 0.4 * wall_scale,
                    "cpu_peak_percent": None,
                    "rebuilt_targets": list(no_change_rebuilt or []),
                },
                {
                    "profile": p,
                    "scenario": "touch-wgsl",
                    "wall_seconds": 15.0 * wall_scale,
                    "cpu_peak_percent": 75.0,
                    "rebuilt_targets": ["agf_render", "agf_client", "agf"],
                },
                {
                    "profile": p,
                    "scenario": "edit-rust-line",
                    "wall_seconds": 25.0 * wall_scale,
                    "cpu_peak_percent": 82.0,
                    "rebuilt_targets": ["agf_assets", "agf_client", "agf"],
                },
            ]
        )
    doc = {
        "status": "passed",
        "mode": "Measure",
        "host": host,
        "platform": "native Windows",
        "job": job,
        "commit": "fe7813ef",
        "rustc": "rustc 1.100.0 (0ef1bc386 2026-11-09)",
        "cargo_jobs": "6",
        "rustc_wrapper": wrapper,
        "rows": rows,
    }
    if linker is not None:
        doc["linker_config"] = linker
    return doc


class CompareTest(unittest.TestCase):
    def test_before_after_includes_dev_opt_and_release_comparison(self) -> None:
        before = sample_doc("job-before", ["dev", "release"], 1.0, linker=None)
        after = sample_doc("job-after", ["dev", "dev-opt", "release"], 0.5, linker="rust-lld")
        md = compare.render_comparison(before, after)
        self.assertIn("| dev | 冷构建 | 100.000 | 98.50 | 50.000 | 98.50 | 2.00× (-50.00s) |", md)
        self.assertIn("| dev | 无改动 | 0.400 | n/a | 0.200 | n/a | 2.00× (-0.20s) |", md)
        self.assertIn("| dev-opt | 冷构建 | — | — | 60.000 | 98.50 | — |", md)
        self.assertIn("### 日常验证档位对照（优化前 `release` → 优化后 `dev-opt`）", md)
        self.assertIn("| 冷构建 | 200.000 | 60.000 | 3.33× (-140.00s) |", md)
        self.assertNotIn("### 核查提醒", md)

    def test_host_mismatch_raises(self) -> None:
        before = sample_doc("job-before", ["dev"], 1.0, host="leehowpc")
        after = sample_doc("job-after", ["dev"], 0.5, host="amax")
        with self.assertRaises(ValueError):
            compare.render_comparison(before, after)

    def test_invariant_warning_on_no_change_rebuild(self) -> None:
        before = sample_doc("job-before", ["dev"], 1.0)
        after = sample_doc("job-after", ["dev"], 0.5, no_change_rebuilt=["agf"])
        md = compare.render_comparison(before, after)
        self.assertIn("### 核查提醒", md)
        self.assertIn("expected 0 rebuilt targets", md)

    def test_cli_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            p = Path(td)
            b = p / "before.json"
            a = p / "after.json"
            o = p / "out.md"
            b.write_text(json.dumps(sample_doc("j1", ["dev", "release"], 1.0)), encoding="utf-8")
            a.write_text(json.dumps(sample_doc("j2", ["dev", "dev-opt", "release"], 0.6)), encoding="utf-8")
            rc = compare.main(["--before", str(b), "--after", str(a), "--out", str(o)])
            self.assertEqual(rc, 0)
            text = o.read_text(encoding="utf-8")
            self.assertIn("`j1`", text)
            self.assertIn("`j2`", text)


if __name__ == "__main__":
    unittest.main()
