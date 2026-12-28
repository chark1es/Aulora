#!/usr/bin/env python3
"""Writes tests/pictures: small pictures, and the masks that MediaPipe itself finds in them.

usage: record.py <selfie_segmenter_landscape.tflite> <gogh> <holbein> <leonardo>

It needs mediapipe, numpy and Pillow; mediapipe 1.5.0 wrote what is there. The three files
are photographs of paintings from Wikimedia Commons, all in the public domain:

    gogh      Vincent van Gogh - Self-Portrait - Google Art Project (454045).jpg
    holbein   Hans Holbein the Younger - The Ambassadors - Google Art Project.jpg
    leonardo  Mona Lisa, by Leonardo da Vinci, from C2RMF retouched.jpg

each 1280 pixels wide. The fourth picture is drawn here. Nobody's own picture is among them.
"""

import sys
from pathlib import Path

import mediapipe
import numpy
from mediapipe.tasks.python import BaseOptions, vision
from PIL import Image, ImageDraw

SIZE = (256, 144)
# How far down the middle of the part is that is cut out, over the whole width.
MIDDLES = {"gogh": 0.4, "holbein": 0.42, "leonardo": 0.33}


def figure():
    picture = Image.new("RGB", SIZE, (191, 199, 194))
    draw = ImageDraw.Draw(picture)
    draw.ellipse((58, 92, 198, 208), fill=(38, 51, 102))
    draw.ellipse((102, 21, 154, 89), fill=(199, 153, 128))
    return picture


def cut(path, middle):
    whole = Image.open(path).convert("RGB")
    height = whole.width * 9 / 16
    top = max(0, min(whole.height - height, whole.height * middle - height / 2))
    part = whole.crop((0, int(top), whole.width, int(top + height)))
    return part.resize(SIZE, Image.LANCZOS)


def main():
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    model, *paths = sys.argv[1:]
    pictures = {"figure": figure()}
    for (name, middle), path in zip(MIDDLES.items(), paths):
        pictures[name] = cut(path, middle)
    out = Path(__file__).resolve().parent.parent / "tests/pictures"
    options = vision.ImageSegmenterOptions(
        base_options=BaseOptions(model_asset_path=model),
        running_mode=vision.RunningMode.IMAGE,
        output_confidence_masks=True,
        output_category_mask=False,
    )
    with vision.ImageSegmenter.create_from_options(options) as segmenter:
        for name, picture in pictures.items():
            pixels = numpy.array(picture)
            image = mediapipe.Image(image_format=mediapipe.ImageFormat.SRGB, data=pixels)
            sure = segmenter.segment(image).confidence_masks[-1].numpy_view().squeeze()
            mask = numpy.floor(sure * 255 + 0.5).astype("uint8")
            (out / f"{name}.rgb").write_bytes(pixels.tobytes())
            (out / f"{name}.mask").write_bytes(mask.tobytes())
            print(name, f"{(sure > 0.5).mean():.0%} is a person")


if __name__ == "__main__":
    main()
