"""Check the capture receipt contract, without invoking a renderer or encoder."""
from pathlib import Path
import tempfile
import unittest

import capture_showcase as capture


class CaptureReceipt(unittest.TestCase):
    def test_rejects_asset_fallback_even_on_success(self):
        for message in ("missing: prop:timber", "model library target/showcase-kit/library not opened"):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, "asset fallback"):
                capture.checked_capture({}, Path("."), f"capture: world: {message}")

    def test_requires_all_review_inputs(self):
        with tempfile.TemporaryDirectory() as folder:
            scratch = Path(folder)
            report = dict(camera="concept_castle", frames=192, fps=24, size=[1920, 1080],
                          msaa_samples=4, start_s=0, mp4={"file": "concept_castle.mp4"})
            with self.assertRaisesRegex(ValueError, "did not encode"):
                capture.checked_capture(report, scratch, "")
            video = scratch / "concept_castle.mp4"
            video.write_bytes(b"\x00\x00\x00\x18ftyp")
            (scratch / "frames").mkdir()
            with self.assertRaisesRegex(ValueError, "misnumbered JPEGs"):
                capture.checked_capture(report, scratch, "")
            for i in range(192):
                (scratch / "frames" / f"{i:05}.jpg").touch()
            returned, frames = capture.checked_capture(report, scratch, "")
            self.assertEqual(returned, video)
            self.assertEqual(len(frames), 192)
            report["size"] = [854, 480]
            with self.assertRaisesRegex(ValueError, "size: expected"):
                capture.checked_capture(report, scratch, "")


if __name__ == "__main__":
    unittest.main()
