"""Generate InkForge's iOS app icons and picker previews with Pillow."""

import argparse
import json
import re
from pathlib import Path

from PIL import Image, ImageColor, ImageDraw, ImageFont, ImageOps


ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "apple/InkForgeApp"
CATALOG = APP / "Assets.xcassets"
SIZE = 1024
SCALE = 3
PREVIEW_SIZE = 174


def icon_options():
    model = (APP / "Workspace/WorkspaceViewModel.swift").read_text(encoding="utf-8")
    options = re.findall(
        r'alternateIconName: (nil|"[^"]+"),\s+displayName: "([^"]+)",\s+'
        r'backgroundHex: "(#[0-9A-Fa-f]+)",\s+nibAccentHex: "(#[0-9A-Fa-f]+)"',
        model,
    )
    if len(options) != 10:
        raise ValueError(f"Expected ten curated icons, found {len(options)}")
    return [
        ("AppIcon" if name == "nil" else name.strip('"'), label, ImageColor.getrgb(bg), ImageColor.getrgb(nib))
        for name, label, bg, nib in options
    ]


def mix(color, other, amount):
    return tuple(round(a + (b - a) * amount) for a, b in zip(color, other))


def outline(start, *segments):
    points = [start]
    for control1, control2, end in segments:
        for step in range(1, 65):
            t = step / 64
            u = 1 - t
            points.append(tuple(
                u**3 * a + 3 * u**2 * t * b + 3 * u * t**2 * c + t**3 * d
                for a, b, c, d in zip(start, control1, control2, end)
            ))
        start = end
    return [(round(x * SCALE), round(y * SCALE)) for x, y in points]


def draw_icon(background, accent):
    gradient = Image.new("RGB", (1, SIZE))
    top = mix(background, (255, 255, 255), 0.14)
    shade = 0.09 if min(background) > 180 else 0.23
    bottom = mix(background, (13, 19, 32), shade)
    gradient.putdata([mix(top, bottom, y / (SIZE - 1)) for y in range(SIZE)])
    icon = gradient.resize((SIZE, SIZE))

    mask = Image.new("L", (SIZE * SCALE, SIZE * SCALE))
    draw = ImageDraw.Draw(mask)
    # A pressure stroke tapers from the point through one curl to a lifted end.
    draw.polygon(outline(
        (502, 615),
        ((526, 680), (432, 718), (438, 750)),
        ((448, 810), (602, 740), (696, 697)),
        ((745, 675), (802, 677), (822, 700)),
        ((783, 688), (744, 711), (705, 732)),
        ((589, 801), (410, 870), (394, 769)),
        ((387, 720), (475, 683), (496, 622)),
    ), fill=255)
    draw.polygon(outline(
        (414, 208),
        ((470, 208), (554, 208), (610, 208)),
        ((628, 208), (635, 220), (639, 237)),
        ((649, 296), (669, 345), (702, 390)),
        ((711, 402), (710, 415), (701, 429)),
        ((640, 519), (553, 586), (512, 665)),
        ((471, 586), (384, 519), (323, 429)),
        ((314, 415), (313, 402), (322, 390)),
        ((355, 345), (375, 296), (385, 237)),
        ((389, 220), (396, 208), (414, 208)),
    ), fill=255)
    hole = (475, 378, 549, 452)
    draw.ellipse(tuple(point * SCALE for point in hole), fill=0)
    slit = [(501, 415), (523, 415), (523, 610), (512, 643), (501, 610)]
    draw.polygon([(x * SCALE, y * SCALE) for x, y in slit], fill=0)
    icon.paste(accent, (0, 0, SIZE, SIZE), mask.resize(icon.size, Image.Resampling.LANCZOS))
    return icon


def write_asset(folder, image, image_entry):
    target = CATALOG / folder
    target.mkdir(parents=True, exist_ok=True)
    image.save(target / "Icon.png", optimize=True)
    contents = {"images": [image_entry], "info": {"author": "xcode", "version": 1}}
    (target / "Contents.json").write_text(json.dumps(contents, indent=2) + "\n", encoding="utf-8")


def write_sheet(icons, path):
    sheet = Image.new("RGB", (1432, 788), "#E8EBF0")
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.load_default(size=16)
    for index, (name, image) in enumerate(icons):
        y = 34 + (index // 5) * 376
        x = 28 + (index % 5) * 280
        for size, left, top in ((256, x, y), (60, x + 98, y + 268)):
            thumbnail = ImageOps.contain(image, (size, size), Image.Resampling.LANCZOS)
            device_mask = Image.new("L", (size * SCALE, size * SCALE))
            ImageDraw.Draw(device_mask).rounded_rectangle(
                (0, 0, size * SCALE - 1, size * SCALE - 1), radius=size * SCALE * 0.215, fill=255
            )
            sheet.paste(thumbnail, (left, top), device_mask.resize(thumbnail.size, Image.Resampling.LANCZOS))
        draw.text((x + 128, y + 350), name, fill="#242936", font=font, anchor="mt")
    path.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sheet", type=Path, help="Write the contact sheet to this path.")
    args = parser.parse_args()

    CATALOG.mkdir(parents=True, exist_ok=True)
    (CATALOG / "Contents.json").write_text(
        json.dumps({"info": {"author": "xcode", "version": 1}}, indent=2) + "\n", encoding="utf-8"
    )
    icons = []
    for name, label, background, accent in icon_options():
        icon = draw_icon(background, accent)
        write_asset(f"{name}.appiconset", icon, {
            "filename": "Icon.png", "idiom": "universal", "platform": "ios", "size": "1024x1024",
        })
        preview = icon.resize((PREVIEW_SIZE, PREVIEW_SIZE), Image.Resampling.LANCZOS)
        write_asset(f"{name}Preview.imageset", preview, {
            "filename": "Icon.png", "idiom": "universal", "scale": "3x",
        })
        icons.append((label, icon))
    if args.sheet:
        write_sheet(icons, args.sheet)


if __name__ == "__main__":
    main()
