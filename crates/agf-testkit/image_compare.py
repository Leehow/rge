"""Decoded sRGB8 comparisons shared by the runner and the baseline review tool."""

import math
from PIL import Image, ImageChops


def difference(old, new, dest, settings):
    with Image.open(old) as old_image, Image.open(new) as new_image:
        if old_image.size != new_image.size:
            raise ValueError("baseline viewport mismatch")
        diff = ImageChops.difference(
            old_image.convert("RGBA"), new_image.convert("RGBA")
        )
    count = diff.width * diff.height
    included = Image.new("L", diff.size, 255)
    for mask in settings["masks"]:
        x, y, w, h = (mask[k] for k in ("x", "y", "width", "height"))
        if not (0 <= x < x + w <= diff.width and 0 <= y < y + h <= diff.height):
            raise ValueError("invalid mask")
        included.paste(0, (x, y, x + w, y + h))
    measured = included.histogram()[255]
    if count - measured > 0.005 * count:
        raise ValueError("mask exceeds default review budget")
    red, green, blue, alpha = diff.split()
    peak = ImageChops.lighter(
        ImageChops.lighter(red, green), ImageChops.lighter(blue, alpha)
    )
    hist = diff.histogram(mask=included)
    rms = (
        math.sqrt(sum((i % 256) ** 2 * n for i, n in enumerate(hist)) / (4 * measured))
        / 255
    )
    pixel_hist = peak.histogram(mask=included)
    outliers = sum(pixel_hist[settings["outlier_channel_delta"] + 1 :])
    visible = Image.merge("RGB", (ImageChops.lighter(red, alpha), green, blue)).point(
        lambda v: min(v * 4, 255)
    )
    visible.save(dest)
    return {
        "rmse": rms,
        "outlier_fraction": outliers / measured,
        "pixels_compared": measured,
        "pixels_masked": count - measured,
        "outliers": outliers,
        "passed": rms <= settings["rmse_max"]
        and outliers / measured <= settings["outlier_fraction_max"],
    }
