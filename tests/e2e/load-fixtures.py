"""Generate local standard-mode replay, map and silent audio for Windows E2E."""

import hashlib
import lzma
from pathlib import Path
import struct
import sys
import wave


def osu_string(text):
    data = text.encode("ascii")
    assert len(data) < 128
    return bytes((11, len(data))) + data


def generate(root, name, objects, frames, copies):
    frame_ms = 10
    duration_ms = frames * frame_ms
    object_spacing = (duration_ms - 1000) // objects
    audio = name + ".wav"
    hit_objects = [
        f"256,192,{1000 + i * object_spacing},1,0,0:0:0:0:"
        for i in range(objects)
    ]
    map_data = f"""osu file format v14

[General]
AudioFilename: {audio}
Mode: 0

[Metadata]
Title: {name}
Artist: P2 E2E
Creator: Test
Version: Test

[Difficulty]
CircleSize: 4
OverallDifficulty: 5
ApproachRate: 8
SliderMultiplier: 1.4
SliderTickRate: 1

[TimingPoints]
0,500,4,2,1,100,1,0

[HitObjects]
""".encode("ascii") + "\n".join(hit_objects).encode("ascii") + b"\n"
    (root / f"{name}.osu").write_bytes(map_data)
    with wave.open(str(root / audio), "wb") as file:
        file.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
        seconds = duration_ms // 1000 + 1
        file.writeframes(bytes(seconds * 8000 * 2))
    records = "".join(
        f"{frame_ms}|{252 + i % 9}|192|{1 if i % 10 == 0 else 0},"
        for i in range(frames)
    )
    compressed = lzma.compress(
        (records + "-12345|0|0|1,").encode("ascii"),
        format=lzma.FORMAT_ALONE,
        preset=1,
    )
    digest = hashlib.md5(map_data).hexdigest()
    for i in range(copies):
        prefix = (
            struct.pack("<BI", 0, 20200101)
            + osu_string(digest)
            + osu_string(f"{name}-{i:02}")
            + osu_string(f"replay-{i:02}")
            + bytes(24)
            + struct.pack("<qI", 637135200000000000 + i * 10_000_000, len(compressed))
        )
        (root / f"{name}-{i:02}.osr").write_bytes(prefix + compressed + bytes(8))



def install_test_skin(root, token, rgb):
    import json
    import zlib

    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data)))

    width = height = 32
    row = b"\0" + bytes((*rgb, 255)) * width
    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(row * height)) + chunk(b"IEND", b"")
    skin_id = hashlib.sha256(png).hexdigest()
    directory = root / "skins" / skin_id
    directory.mkdir(parents=True)
    (directory / "0.png").write_bytes(png)
    (directory / "skin.json").write_text(json.dumps({
        "info": {"id": skin_id, "name": f"P2 Skin {token}", "author": "E2E", "version": "1",
                 "assetCount": 1, "skippedAssets": 0},
        "settings": {"hitCirclePrefix": "default", "hitCircleOverlap": 0, "comboColours": [],
                     "hitCircleOverlayAboveNumber": False, "cursorCentre": True, "cursorRotate": False,
                     "cursorTrailRotate": False, "sliderBallFlip": True, "allowSliderBallTint": False},
        "assets": {"cursor.png": {"index": 0, "width": width, "height": height}},
    }), encoding="utf-8")


if __name__ == "__main__":
    fixtures = Path(sys.argv[1])
    generate(fixtures, "P2-Long", objects=1_200, frames=60_000, copies=1)
    generate(fixtures, "P2-Stress", objects=10_000, frames=180_000, copies=12)
    install_test_skin(fixtures.parent, 'A', (255, 0, 255))
    install_test_skin(fixtures.parent, 'B', (0, 255, 150))
