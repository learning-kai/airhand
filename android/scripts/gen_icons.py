"""Generate Android launcher and in-app artwork from the two source images."""

from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
RES = ROOT / "android/app/src/main/res"
FULL_ICON = ROOT / "assets/icon.png"
BRAND_MARK = ROOT / "assets/brand-mark.png"

SIZES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}
ADAPTIVE_MARK_SCALE = 0.72

ADAPTIVE_ICON = '''<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
  <foreground android:drawable="@mipmap/ic_launcher_foreground"/>
  <background android:drawable="@color/ic_launcher_background"/>
</adaptive-icon>
'''

BACKGROUND_COLOR = '''<?xml version="1.0" encoding="utf-8"?>
<resources>
  <color name="ic_launcher_background">#FFFFFF</color>
</resources>
'''


def adaptive_foreground(mark: Image.Image, pixels: int) -> Image.Image:
    canvas = Image.new("RGBA", (pixels, pixels), (0, 0, 0, 0))
    size = max(1, round(pixels * ADAPTIVE_MARK_SCALE))
    scaled = mark.resize((size, size), Image.Resampling.LANCZOS)
    canvas.alpha_composite(scaled, ((pixels - size) // 2, (pixels - size) // 2))
    return canvas


def main() -> None:
    full_icon = Image.open(FULL_ICON).convert("RGBA")
    brand_mark = Image.open(BRAND_MARK).convert("RGBA")
    if brand_mark.size != (1024, 1024) or brand_mark.getchannel("A").getextrema()[0] != 0:
        raise ValueError("brand-mark.png must be a 1024×1024 RGBA image with transparent corners")

    nodpi = RES / "drawable-nodpi"
    nodpi.mkdir(parents=True, exist_ok=True)
    brand_mark.resize((256, 256), Image.Resampling.LANCZOS).save(nodpi / "ic_yunshu_brand.png")

    for density, pixels in SIZES.items():
        output = RES / f"mipmap-{density}"
        output.mkdir(parents=True, exist_ok=True)
        full_icon.resize((pixels, pixels), Image.Resampling.LANCZOS).save(output / "ic_launcher.png")
        full_icon.resize((pixels, pixels), Image.Resampling.LANCZOS).save(output / "ic_launcher_round.png")
        adaptive_foreground(brand_mark, pixels).save(output / "ic_launcher_foreground.png")

    adaptive_directory = RES / "mipmap-anydpi-v26"
    adaptive_directory.mkdir(parents=True, exist_ok=True)
    (adaptive_directory / "ic_launcher.xml").write_bytes(ADAPTIVE_ICON.encode("utf-8"))
    (adaptive_directory / "ic_launcher_round.xml").write_bytes(ADAPTIVE_ICON.encode("utf-8"))

    values = RES / "values"
    values.mkdir(parents=True, exist_ok=True)
    (values / "ic_launcher_background.xml").write_bytes(BACKGROUND_COLOR.encode("utf-8"))

    saturation = brand_mark.convert("RGB").convert("HSV").getchannel("S")
    bounds = saturation.point(lambda value: 255 if value >= 50 else 0).getbbox()
    if bounds is None:
        raise ValueError("brand-mark.png has no colored artwork")
    cropped = saturation.crop(bounds)
    alpha = cropped.point(lambda value: max(0, min(255, round((value - 30) * 2.5))))
    notification = Image.new("RGBA", cropped.size, (255, 255, 255, 0))
    notification.putalpha(alpha)
    notification.thumbnail((88, 88), Image.Resampling.LANCZOS)
    notification_icon = Image.new("RGBA", (96, 96), (0, 0, 0, 0))
    notification_icon.alpha_composite(
        notification, ((96 - notification.width) // 2, (96 - notification.height) // 2)
    )
    notification_icon.save(nodpi / "ic_stat_airhand.png")

    tv_banner = Image.new("RGBA", (320, 180), (255, 255, 255, 255))
    tv_icon = full_icon.resize((180, 180), Image.Resampling.LANCZOS)
    tv_banner.alpha_composite(tv_icon, ((320 - tv_icon.width) // 2, 0))
    tv_output = RES / "drawable-xhdpi"
    tv_output.mkdir(parents=True, exist_ok=True)
    tv_banner.convert("RGB").save(tv_output / "tv_banner.png")
    print("Generated Android artwork from assets/icon.png and assets/brand-mark.png")


if __name__ == "__main__":
    main()
