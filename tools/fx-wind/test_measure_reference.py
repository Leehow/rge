import unittest

import cv2 as cv
import numpy as np

from measure_reference import dense, propagation, trough_arrival


class ReferenceMeasurementTest(unittest.TestCase):
    def test_dense_flow_sign_and_scale(self):
        rng = np.random.default_rng(42)
        image = cv.GaussianBlur(rng.integers(0, 256, (80, 160), dtype=np.uint8), (5, 5), 0)
        moved = cv.warpAffine(image, np.float32([[1, 0, 3], [0, 1, -2]]), (160, 80))
        flow = dense(image, moved, 17)[20:-20, 20:-20]
        np.testing.assert_allclose(np.median(flow, axis=(0, 1)), [3, -2], atol=.15)

    def test_periodic_envelope_recovers_lag_and_spacing(self):
        x = np.arange(912, dtype=np.float32)[None]
        frame = np.arange(120, dtype=np.float32)[:, None]
        lags, peaks = propagation(np.sin(2*np.pi*(x-6*frame)/240))
        self.assertEqual([row["dx_px"] for row in lags], [18, 36, 54, 72])
        self.assertTrue(any(abs(p["dx_px"]-240) <= 3 for p in peaks))

    def test_trough_speed_and_no_arrival_for_static(self):
        x = np.arange(912, dtype=np.float32)[None]
        frame = np.arange(120, dtype=np.float32)[:, None]
        signal = -np.exp(-((x - 12*(frame-18))/48)**2)
        speed = trough_arrival(signal, 0, (.5, 4.5))["local_horizontal_front_speed_px_s"]
        self.assertAlmostEqual(speed, 288, delta=8)
        self.assertIsNone(trough_arrival(np.zeros_like(signal), 0, (.5, 4.5))
                          ["local_horizontal_front_speed_px_s"])


if __name__ == "__main__":
    unittest.main()
