"""CPU asset preflight; the engine and the production library are not used."""
import json
import math
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/blender-bridge/jobs"))
from lib_arch_bldg import windmill, windmill_parts


class ShowcaseWindParts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.candidate = json.loads((ROOT / "examples/fx/showcase-wind.prototype.json").read_text())
        cls.arch = json.loads((ROOT / cls.candidate["architecture"]).read_text())
        cls.world = json.loads((ROOT / cls.candidate["world"]).read_text())

    def test_split_preserves_static_recipe_in_all_lods(self):
        mill = self.arch["windmills"][0]
        # C1 has a different tower/cap recipe from the source showcase branch.
        for lod, (body_n, rotor_n) in enumerate(((984, 360), (204, 360), (29, 48))):
            with self.subTest(lod=lod):
                body, rotor, pivot = windmill_parts(self.arch, mill, lod)
                self.assertEqual(list(pivot), self.candidate["windmill_attachment"]["local_pivot_m"])
                self.assertEqual(len(body.faces), body_n)
                self.assertEqual(len(rotor.faces), rotor_n)
                self.assertEqual(windmill(self.arch, mill, lod).faces, body.faces + rotor.faces)
                self.assertTrue(all(f["mat"] == mill["sails"]["material"] for f in rotor.faces))
                zs = [v[2] for f in rotor.faces for v in f["v"]]
                self.assertLessEqual(max(abs(z - pivot[2]) for z in zs), 0.12)
                self.assertTrue(any(v[2] < pivot[2] - 0.12 for f in body.faces for v in f["v"]))

    def test_candidate_matches_frozen_camera_and_prop(self):
        camera = next(c for c in self.world["cameras"] if c["name"] == self.candidate["camera"])
        self.assertEqual(camera["eye"], [-16.626, 20.057, 138.35])
        self.assertEqual(camera["target"], [30.207, 38.0, 27.868])
        rotor = self.candidate["windmill_attachment"]
        prop = next(p for p in self.world["props"] if p["id"] == rotor["prop"])
        self.assertEqual(prop["model"], "arch_rivervale-castle_windmill-mill")
        self.assertEqual(self.world["windmills"], [])
        wind = math.radians(self.candidate["wind_candidate"]["dir_deg"])
        yaw = math.radians(prop["yaw_deg"])
        self.assertAlmostEqual(math.cos(wind)*math.sin(yaw) + math.sin(wind)*math.cos(yaw), 1.0)

    def test_smoke_candidate_matches_source_kitchen_recipe(self):
        # These offsets describe the source showcase asset, not a C1 kitchen export.
        smoke = self.candidate["chimney_candidates"]
        props = {p["id"]: p for p in self.world["props"]}
        self.assertIn(smoke["prop"], props)
        kitchen = next(b for b in self.arch["buildings"] if b["id"] == "kitchen")
        self.assertEqual(len(smoke["local_positions_m"]), kitchen["chimneys"])
        x = 0.56 * kitchen["footprint_m"][0] / 2
        y = kitchen["height_m"] + kitchen["roof"]["height_m"] + 1.81
        for p, sign in zip(smoke["local_positions_m"], [-1, 1]):
            self.assertAlmostEqual(p[0], sign * x)
            self.assertAlmostEqual(p[1], y)
            self.assertEqual(p[2], 0.0)


if __name__ == "__main__":
    unittest.main()
