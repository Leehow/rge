"""Run the public authoring interface in an empty project, including negative controls."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

AGF = os.environ.get("AGF_BIN", "agf")


class Authoring(unittest.TestCase):
    def test_empty_project_to_incremental_cook(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project = root / "project.agf.json"

            def run(*args, status=0):
                result = subprocess.run(
                    [AGF, *args, "--json"], capture_output=True, text=True
                )
                self.assertEqual(
                    result.returncode, status, (result.stdout, result.stderr)
                )
                reply = json.loads(result.stdout)
                self.assertEqual(reply["ok"], status == 0)
                return reply

            run("project", "init", "--path", root, "--template", "map-rpg")
            source_manifest = (root / "assets.json").read_bytes()
            built = {}
            for kind in ["token", "house"]:
                recipe = root / f"{kind}.recipe.json"
                cmd = ("asset", "build", "--recipe", recipe, "--project", project)
                report = run(*cmd)
                self.assertEqual(report, run(*cmd))
                self.assertEqual((root / "assets.json").read_bytes(), source_manifest)
                entry = report["entry"]
                built[kind] = entry
                filename = root / entry["source"]["path"]
                inspected = run("asset", "inspect", "--source", filename)
                self.assertEqual(inspected["sha256"], entry["source"]["sha256"])
                if kind == "house":
                    self.assertEqual(inspected["bounds"], [[-2, 0, -2.5], [2, 4, 2.5]])
                    self.assertEqual(inspected["triangles"], 16)
                else:
                    self.assertEqual(
                        (inspected["width"], inspected["height"]), (128, 128)
                    )

            for entry in built.values():
                ef = root / "entry.json"
                ef.write_text(json.dumps(entry))
                cmd = (
                    "asset",
                    "import",
                    "--source",
                    root / entry["source"]["path"],
                    "--entry",
                    ef,
                    "--project",
                    project,
                )
                first = run(*cmd)
                self.assertEqual(run(*cmd), first)

            cook = ("asset", "cook", "--project", project)
            first = run(*cook)
            ids = sorted(e["asset_id"] for e in built.values())
            self.assertEqual(first["built"], ids)
            repeat = run(*cook)
            self.assertEqual(repeat["built"], [])
            self.assertEqual(repeat["cache_hits"], ids)
            p = json.loads((root / "assets.json").read_text())
            image = next(a for a in p["assets"] if a["asset_type"] == "image")
            image["image"]["sampler"] = "nearest"
            (root / "assets.json").write_text(json.dumps(p))
            third = run(*cook)
            self.assertEqual(third["built"], [built["token"]["asset_id"]])
            self.assertEqual(third["cache_hits"], [built["house"]["asset_id"]])
            self.assertNotEqual(first["content_hash"], third["content_hash"])

            lock = (root / "content.lock").read_bytes()
            bad_source = root / image["source"]["path"]
            original = bad_source.read_bytes()
            bad_source.write_bytes(b"broken")
            self.assertEqual(
                run(*cook, status=6)["errors"][0]["code"], "CONTENT_CONFLICT"
            )
            self.assertEqual((root / "content.lock").read_bytes(), lock)
            bad_source.write_bytes(original)

            scene = root / "hall.scene.json"
            before = scene.read_bytes()
            expected = "sha256:" + hashlib.sha256(before).hexdigest()
            replacement = root / "replacement.json"
            replacement.write_bytes(before + b"\n")
            change = (
                "scene",
                "replace",
                "--scene-id",
                json.loads(before)["scene_id"],
                "--source-file",
                replacement,
                "--expect-sha256",
                expected,
                "--project",
                project,
            )
            run(*change)
            self.assertEqual(
                run(*change, status=6)["errors"][0]["code"], "CONTENT_CONFLICT"
            )
            self.assertEqual(scene.read_bytes(), replacement.read_bytes())

            requests = [
                {"command": "asset.lint", "params": {"project": str(project)}},
                {
                    "command": "asset.lint",
                    "params": {"project": str(project), "asset-id": "unknown"},
                },
            ]
            proc = subprocess.run(
                [AGF, "agent", "stdio"],
                input="\n".join(map(json.dumps, requests)) + "\n",
                capture_output=True,
                text=True,
                check=True,
            )
            actual = list(map(json.loads, proc.stdout.splitlines()))
            self.assertEqual([v.pop("exit_code") for v in actual], [0, 3])
            self.assertEqual(
                actual,
                [
                    run("asset", "lint", "--project", project),
                    run(
                        "asset",
                        "lint",
                        "--asset-id",
                        "unknown",
                        "--project",
                        project,
                        status=3,
                    ),
                ],
            )


if __name__ == "__main__":
    unittest.main()
