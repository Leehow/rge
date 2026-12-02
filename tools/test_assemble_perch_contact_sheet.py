import unittest

from assemble_perch_contact_sheet import foot_contact_failures


def planted_manifest():
    sequence = {"window_s": [5, 15]}
    closeups = [{"time_s": t} for t in (5, 9, 14)]
    for side in ("left", "right"):
        sequence.update({
            f"{side}_max_gap_m": 0.008,
            f"{side}_max_penetration_m": 0,
            f"{side}_max_slide_m": 0.001,
            f"{side}_max_speed_m_s": 0.02,
            f"{side}_max_toe_spread_m": 0.001,
            f"{side}_min_forward_dot": 0.99,
        })
        for closeup in closeups:
            closeup[f"{side}_slide_vs_t05_m"] = 0.001
            closeup[f"{side}_foot"] = {
                "gap_m": 0.008,
                "penetration_m": 0,
                "toe_spread_m": 0.001,
                "front_toe_forward_dot": 0.99,
                "toe_min_y_m": [0.008, 0.009, 0.008, 0.008],
            }
    return {"foot_contact_summary_t05_t15": sequence, "foot_closeups": closeups}


class PlantedContactReviewTest(unittest.TestCase):
    def test_valid_planted_contact(self):
        self.assertEqual(foot_contact_failures(planted_manifest()), [])

    def test_lowest_point_does_not_hide_floating_toes_or_fast_slide(self):
        manifest = planted_manifest()
        manifest["foot_contact_summary_t05_t15"]["left_max_speed_m_s"] = 0.0546
        right = manifest["foot_closeups"][0]["right_foot"]
        right.update(gap_m=0, toe_min_y_m=[0, 0.035, 0.076, 0.114])
        failures = foot_contact_failures(manifest)
        self.assertEqual(len(failures), 2)
        self.assertIn("sequence left speed_m_s", failures[0])
        self.assertIn("t=5 right measured toe spread", failures[1])

    def test_missing_nonfinite_boundary_and_flipped_measurements_fail(self):
        manifest = planted_manifest()
        sequence = manifest["foot_contact_summary_t05_t15"]
        del sequence["left_max_gap_m"]
        sequence["right_max_speed_m_s"] = 0.05
        sequence["right_min_forward_dot"] = float("nan")
        manifest["foot_closeups"][2]["right_foot"]["front_toe_forward_dot"] = -0.7
        failures = foot_contact_failures(manifest)
        self.assertEqual(len(failures), 4)
        self.assertIn("missing or non-finite", failures[0])
        self.assertIn("sequence right speed_m_s", failures[1])
        self.assertIn("missing or non-finite", failures[2])
        self.assertIn("t=14 right forward dot", failures[3])


if __name__ == "__main__":
    unittest.main()
