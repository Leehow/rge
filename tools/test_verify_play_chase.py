import copy
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from verify_play_chase import compare, review_images


def reports():
    rust = {"world": "castle-demo", "cpu_summary": {
        "tick": 3600, "world_t": 30.000001907348633, "digest_sha256": "0" * 64,
        "active_camera": {"mode": "follow:dragon_chase", "eye": [0, 3, 4],
                          "target": [0, 0, 0], "fov_deg": 50},
        "actors": {"hero": {}, "dragon": {"source": "routine", "state": "flap"}},
    }}
    script = copy.deepcopy(rust)
    script["cpu_summary"]["actors"]["dragon"]["source"] = "script"
    return rust, script


class PlayChaseEvidence(unittest.TestCase):
    def test_cli_hashes_raw_reports_and_rejects_wrong_replay(self):
        rust, script = reports()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            a, b, out = root / "rust.json", root / "script.json", root / "out"
            a.write_text(json.dumps(rust), encoding="utf-8")
            b.write_text(json.dumps(script), encoding="utf-8")
            cmd = [sys.executable, str(Path(__file__).with_name("verify_play_chase.py")), str(a), str(b),
                   "--out", str(out), "--commit", "a" * 40, "--host", "test-host",
                   "--backend", "cpu", "--rust-job", "cpu-a", "--script-job", "cpu-b"]
            subprocess.run(cmd, check=True, capture_output=True)
            summary = json.loads((out / "a2-summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["runs"]["rust"]["inspect_sha256"],
                             hashlib.sha256(a.read_bytes()).hexdigest())
            self.assertEqual(summary["capture_status"], "not_run")
            script["cpu_summary"]["active_camera"]["mode"] = "player"
            b.write_text(json.dumps(script), encoding="utf-8")
            cmd[cmd.index("--out") + 1] = str(root / "rejected")
            result = subprocess.run(cmd, capture_output=True, text=True)
            self.assertEqual(result.returncode, 1)
            self.assertIn("did not select", result.stderr)
            self.assertFalse((root / "rejected/a2-summary.json").exists())

    def test_exact_and_subcentimetre_are_distinguished(self):
        rust, script = reports()
        self.assertTrue(compare(rust, script)["exact_camera_match"])
        script["cpu_summary"]["active_camera"]["eye"][0] = 0.005
        result = compare(rust, script)
        self.assertFalse(result["exact_camera_match"])
        self.assertEqual(result["max_error_m"], 0.005)

    def test_wrap_frame_is_distinct_from_a2(self):
        rust, script = reports()
        with self.assertRaisesRegex(ValueError, "expected tick 11280"):
            compare(rust, script, a3_wrap=True)
        for report in rust, script:
            report["cpu_summary"].update(tick=11280, world_t=94.00000762939453)
            report["cpu_summary"]["actors"]["dragon"]["state"] = "perch"
        self.assertEqual(compare(rust, script, a3_wrap=True)["tick"], 11280)
        script["cpu_summary"]["actors"]["dragon"]["state"] = "land"
        with self.assertRaisesRegex(ValueError, "expected dragon in perch"):
            compare(rust, script, a3_wrap=True)

    def test_camera_gate_rejects_false_positives(self):
        cases = [
            ("world", "synthetic-castle-dragon"),
            ("cpu_summary.tick", 3599),
            ("cpu_summary.world_t", 29.0),
            ("cpu_summary.active_camera.mode", "player"),
            ("cpu_summary.actors", {"dragon": {"source": "script", "state": "flap"}}),
            ("cpu_summary.actors.dragon.source", "routine"),
            ("cpu_summary.active_camera.eye", [7.05, 3, 4]),
            ("cpu_summary.active_camera.target", [0.01, 0, 0]),
            ("cpu_summary.active_camera.target", [float("nan"), 0, 0]),
            ("cpu_summary.active_camera.fov_deg", 49),
        ]
        for field, value in cases:
            with self.subTest(field=field):
                rust, script = reports()
                obj = script
                *parents, key = field.split(".")
                for parent in parents:
                    obj = obj[parent]
                obj[key] = value
                with self.assertRaises(ValueError):
                    compare(rust, script)

    def test_review_archives_images_and_rejects_mismatched_capture(self):
        try:
            from PIL import Image
        except ImportError:
            self.skipTest("optional Pillow unavailable")
        pair = reports()
        summary = compare(*pair)
        summary.update(commit="a" * 40, host="test-host", backend="dx12")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "out"
            out.mkdir()
            paths = []
            for i, report in enumerate(pair):
                d = root / str(i)
                d.mkdir()
                paths.append(d / "inspect.json")
                Image.new("RGB", (1280, 720), (100 * i, 0, 100)).save(d / "final.jpg")
                report["capture"] = {
                    "image": "final.jpg", "tick": 3600, "world_t": summary["world_t"],
                    "size": [1280, 720], "render_size": [1280, 720], "quality": "high",
                    "samples": 4, "temporal": "off", "adapter": {"backend": "Dx12"},
                }
            sheet = review_images(paths, pair, summary, out)
            with Image.open(out / sheet["file"]) as image:
                self.assertEqual(image.width, 2000)
                self.assertLessEqual(abs(image.height - 60 - 1000 * 720 / 1280), 1)
            self.assertEqual((out / "a2-rust.jpg").read_bytes(),
                             (paths[0].parent / "final.jpg").read_bytes())
            pair[1]["capture"]["quality"] = "fast"
            with self.assertRaisesRegex(ValueError, "same adapter and render settings"):
                review_images(paths, pair, summary, out)


if __name__ == "__main__":
    unittest.main()
