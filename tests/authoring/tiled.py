"""Independent pixel oracle for Tiled flags, empty tiles, multiple sets and layers."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from PIL import Image

AGF = os.environ.get("AGF_BIN", "agf")


class Tiled(unittest.TestCase):
    def test_public_import_to_gpu(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def run(*args, status=0):
                p = subprocess.run(
                    [AGF, *map(str, args), "--json"], capture_output=True, text=True
                )
                self.assertEqual(p.returncode, status, (p.stdout, p.stderr))
                return json.loads(p.stdout)

            def write(path, data):
                path.write_text(json.dumps(data))

            project = root / "board" / "project.agf.json"
            run("project", "init", "--template", "map-rpg", "--path", project.parent)
            src = root / "source"
            atlases = src / "art"
            atlases.mkdir(parents=True)
            colors = [(220, 20, 40), (30, 170, 80), (40, 90, 240), (250, 210, 30)]
            image = Image.new("RGB", (16, 16))
            for y in range(16):
                for x in range(16):
                    image.putpixel((x, y), colors[(y // 8) * 2 + x // 8])
            image.save(atlases / "corners.png")
            Image.new("RGB", (16, 16), (210, 45, 220)).save(atlases / "overlay.png")
            for name in ["corners", "overlay"]:
                write(
                    atlases / (name + ".tsj"),
                    {
                        "type": "tileset",
                        "image": name + ".png",
                        "tileheight": 16,
                        "tilewidth": 16,
                        "tilecount": 1,
                        "columns": 1,
                        "name": name,
                    },
                )
            flags = [
                0,
                0x80000000,
                0x40000000,
                0xC0000000,
                0x20000000,
                0xA0000000,
                0x60000000,
                0xE0000000,
            ]
            m = {
                "orientation": "orthogonal",
                "type": "map",
                "width": 10,
                "height": 2,
                "tilewidth": 16,
                "tileheight": 16,
                "tilesets": [
                    {"firstgid": 1, "source": "art/corners.tsj"},
                    {"firstgid": 6, "source": "art/overlay.tsj"},
                ],
                "layers": [
                    {
                        "type": "tilelayer",
                        "width": 10,
                        "height": 2,
                        "data": [1 | f for f in flags] + [0, 1] + [0] * 10,
                    },
                    {
                        "type": "tilelayer",
                        "width": 10,
                        "height": 2,
                        "data": [0] * 9 + [6] + [0] * 10,
                    },
                    {
                        "type": "objectgroup",
                        "name": "markers",
                        "objects": [
                            {"id": 1, "name": "entry", "point": True, "x": 8, "y": 8},
                            {
                                "id": 2,
                                "name": "room",
                                "x": 16,
                                "y": 16,
                                "width": 16,
                                "height": 16,
                            },
                        ],
                    },
                ],
            }
            raw = src / "grid.tmj"
            write(raw, m)
            report = run("asset", "inspect", "--source", raw)
            self.assertEqual(len(report["dependencies"]), 4)
            self.assertEqual(report["map"]["chunk_size"], 32)
            self.assertEqual(len(report["map"]["objects"]), 2)
            entry = {
                "asset_id": "floor",
                "asset_type": "tilemap",
                "source": {
                    "kind": "file",
                    "path": "maps/grid.tmj",
                    "sha256": report["sha256"],
                },
                "provenance": {
                    "origin": "original",
                    "author": "AGF tests",
                    "source_url": "",
                    "attribution": "",
                    "license": "LicenseRef-Project-Original",
                },
                "tags": [],
            }
            write(root / "entry.json", entry)
            run(
                "asset",
                "import",
                "--project",
                project,
                "--source",
                raw,
                "--entry",
                root / "entry.json",
            )
            scene = project.parent / "hall.scene.json"
            doc = json.loads(scene.read_text())
            doc["map_asset_id"] = "floor"
            doc["cameras"][0]["focus"] = {"u": 5, "v": 1, "h": 0}
            doc["cameras"][0]["ortho_height"] = 10
            write(scene, doc)
            snap = project.parent / "initial-view.json"
            v = json.loads(snap.read_text())
            v["payload"]["view"]["entities"] = []
            write(snap, v)
            cooked = run("asset", "cook", "--project", project)
            self.assertEqual(cooked["built"], ["floor"])
            cap = run(
                "capture",
                "--project",
                project,
                "--snapshot",
                snap,
                "--camera",
                "overview-2d",
                "--profile",
                "2d",
                "--out",
                root / "frame",
            )
            screen = Image.open(root / "frame/final.png")
            left, top, w, h = cap["viewport"]

            def pixel(x, y):
                return screen.getpixel(
                    (
                        round(left + w / 2 + (x - 5) * h / 10),
                        round(top + h / 2 + (y - 1) * h / 10),
                    )
                )[:3]

            # Source quadrants observed at display TL, TR, BL, BR, in Tiled's documented order.
            reference = [
                (0, 1, 2, 3),
                (1, 0, 3, 2),
                (2, 3, 0, 1),
                (3, 2, 1, 0),
                (0, 2, 1, 3),
                (2, 0, 3, 1),
                (1, 3, 0, 2),
                (3, 1, 2, 0),
            ]
            for col, indices in enumerate(reference):
                for quadrant, (x, y) in enumerate(
                    [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]
                ):
                    self.assertEqual(
                        pixel(col + x, y), colors[indices[quadrant]], (col, quadrant)
                    )
            self.assertEqual(pixel(8.5, 0.5), pixel(8.5, 1.5))
            self.assertEqual(pixel(9.5, 0.5), (210, 45, 220))
            img = project.parent / "maps/art/overlay.png"
            Image.new("RGB", (16, 16), (11, 22, 33)).save(img)
            next_cook = run("asset", "cook", "--project", project)
            self.assertEqual(next_cook["built"], ["floor"])
            self.assertNotEqual(next_cook["content_hash"], cooked["content_hash"])
            m["layers"][0]["data"][0] = 5
            write(raw, m)
            self.assertIn(
                "unknown GID",
                run("asset", "inspect", "--source", raw, status=2)["errors"][0][
                    "message"
                ],
            )
            m["infinite"] = True
            write(raw, m)
            self.assertIn(
                "infinite",
                run("asset", "inspect", "--source", raw, status=2)["errors"][0][
                    "message"
                ],
            )


if __name__ == "__main__":
    unittest.main()
