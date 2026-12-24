"""Generate the iOS home-screen icon and transparent in-app logo."""

from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
FULL_ICON = ROOT / "assets/icon.png"
BRAND_MARK = ROOT / "assets/brand-mark.png"
APP_ICON = ROOT / "ios/Airhand/Assets.xcassets/AppIcon.appiconset/AppIcon.png"
LOGO = ROOT / "ios/Airhand/Assets.xcassets/Logo.imageset/Logo.png"


def main() -> None:
    full_icon = Image.open(FULL_ICON).convert("RGBA")
    brand_mark = Image.open(BRAND_MARK).convert("RGBA")
    if full_icon.width != full_icon.height:
        raise ValueError("icon.png must be square")
    if brand_mark.size != (1024, 1024) or brand_mark.getchannel("A").getextrema()[0] != 0:
        raise ValueError("brand-mark.png must be a 1024×1024 RGBA image with transparent corners")

    APP_ICON.parent.mkdir(parents=True, exist_ok=True)
    LOGO.parent.mkdir(parents=True, exist_ok=True)
    full_icon.resize((1024, 1024), Image.Resampling.LANCZOS).save(APP_ICON)
    brand_mark.save(LOGO)
    print("Generated the iOS home-screen icon and transparent in-app logo")


if __name__ == "__main__":
    main()
