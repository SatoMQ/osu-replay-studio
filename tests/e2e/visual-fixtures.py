"""Generate two offline lazer NM attempts for P2/P4 visual coaching E2E."""

import hashlib
import json
import lzma
import math
from pathlib import Path
import struct
import sys
import wave


DURATION_MS = 18_000
BEAT_MS = 60_000 / 211
HEADER = f"""osu file format v14

[General]
AudioFilename: test.wav
Mode: 0

[Metadata]
Title: Stream Study
Artist: Visual E2E
Creator: Test
Version: 211 BPM

[Difficulty]
HPDrainRate: 3
CircleSize: 3.8
OverallDifficulty: 8.5
ApproachRate: 9
SliderMultiplier: 1.4
SliderTickRate: 1

[TimingPoints]
0,300,4,2,1,70,1,0
9828,{BEAT_MS},4,2,1,70,1,0

[HitObjects]
"""


def sequence(entry):
    objects = []
    anchors = [(0, 256, 192, 0)]
    tones = []

    def circle(t, x, y, offset, dx=0, dy=0):
        key = 1 + len(objects) % 2
        objects.append(f"{x},{y},{t},1,0,0:0:0:0:")
        anchors.extend([(t + offset, x + dx, y + dy, key),
                        (t + offset + 24, x + dx, y + dy, 0)])
        tones.append((t, 440 + key * 110))

    def stream(start, offsets):
        # Both runs follow the same two-repeat slider, with identical geometry.
        t = start - 569
        objects.append(f"116,240,{t},6,0,L|186:240,3,70")
        anchors.append((t - 3, 116, 240, 1))
        for span, x in enumerate((186, 116, 186), 1):
            anchors.append((t + round(span * BEAT_MS / 2), x, 240, 1))
        anchors.append((t + 450, 186, 240, 0))
        tones.append((t, 330))
        # UAT note times, with a 72 ms first gap and six 71 ms gaps.
        for i, offset in enumerate(offsets):
            circle(start + 71 * i + (i > 0), 160 + 27 * i, 160, offset,
                   (10, 3, -4, 2, -9, -8, 12, 17)[i], 2)

    for i in range(17):
        circle(1692 + 375 * i, 156 + 50 * (i % 5), 125 + 90 * (i % 2), -2)

    # Root 17. Press outside the head, then enter while held and follow the tail.
    objects.append("330,300,8442,6,0,L|190:300,1,140")
    anchors.extend([(8200, 400, 235, 0), (8425, 372.4, 300, 2), (8441, 368.3, 300, 2),
                    (8451, 367.8, 300, 2), (8459, 362.9, 300, 2),
                    (8520, 294, 300, 2), (8558, 276, 300, 2), (8706, 207, 300, 2),
                    (8742, 190, 300, 2), (8770, 190, 300, 0)])
    tones.extend([(8442, 880), (8706, 440)])
    circle(8892, 240, 174, -3)
    stream(10397, (entry, 20, 31, 32, 34, 36, 28, 18))  # roots 20..27
    for i in range(7):
        circle(11322 + 427 * i, 366 - 36 * i, 270 - 90 * (i % 2), 7)
    stream(14947, (-3, -11, -8, -9, -8, -27, -26, -25))  # roots 36..43
    circle(16156, 256, 272, 0)
    anchors.append((DURATION_MS, 256, 192, 0))
    return (HEADER + "\n".join(objects) + "\n").encode("ascii"), anchors, tones


def replay_frames(anchors):
    # Sample motion between key changes, preserving every exact press time.
    records = []
    previous = 0
    for (t, x, y, keys), (end, nx, ny, _) in zip(anchors, anchors[1:]):
        for now in range(t, end, 8):
            f = (now - t) / (end - t)
            px, py = x + f * (nx - x), y + f * (ny - y)
            records.append(f"{now - previous}|{px:.2f}|{py:.2f}|{keys},")
            previous = now
    records.append(f"{DURATION_MS - previous}|256|192|0,-12345|0|0|1,")
    return "".join(records).encode("ascii")


def osu_string(text):
    data = text.encode("ascii")
    assert len(data) < 128
    return bytes((11, len(data))) + data


def block(data):
    packed = lzma.compress(data, format=lzma.FORMAT_ALONE, preset=1)
    return struct.pack("<I", len(packed)) + packed


def replay(beatmap, frames, ticks, ok, score, build="2026.1204.0"):
    great = 45 - ok - 1
    parts = {"large_tick_hit": 4, "slider_tail_hit": 3, "ignore_hit": 3}
    info = {
        "client_version": build, "online_id": -1, "rank": "A", "mods": [],
        "statistics": {"great": great, "ok": ok, "miss": 1, **parts},
        "maximum_statistics": {"great": 45, **parts},
        "total_score_without_mods": score,
    }
    return (
        struct.pack("<BI", 0, 30_000_001)
        + osu_string(hashlib.md5(beatmap).hexdigest())
        + osu_string("VisualTester")
        + osu_string(hashlib.md5(frames).hexdigest())
        + struct.pack("<6HIH?IBq", great, ok, 0, 0, 0, 1, score, 34, False, 0, 0, ticks)
        + block(frames) + struct.pack("<q", -1) + block(json.dumps(info).encode("ascii"))
    )


def write_audio(path, tones):
    rate = 24_000
    pcm = bytearray(DURATION_MS * (rate // 1000) * 2)
    length = 48 * (rate // 1000)
    for t, frequency in tones:
        start = t * (rate // 1000)
        for i in range(length):
            envelope = math.sin(math.pi * i / length) ** 2
            sample = 12000 * envelope * math.sin(math.tau * frequency * i / rate)
            struct.pack_into("<h", pcm, 2 * (start + i), round(sample))
    with wave.open(str(path), "wb") as audio:
        audio.setparams((1, 2, rate, 0, "NONE", "not compressed"))
        audio.writeframes(pcm)


def generate(root):
    root.mkdir(parents=True, exist_ok=True)
    beatmap, first, tones = sequence(42)
    _, second, _ = sequence(4)
    (root / "synthetic.osu").write_bytes(beatmap)
    write_audio(root / "test.wav", tones)
    # Scores and combo measured with osu-replay-sidecar 2026.1204.0.
    # Use fixed .NET timestamps one minute apart so imports are reproducible.
    ticks = 639_013_536_000_000_000
    a = replay(beatmap, replay_frames(first), ticks, ok=5, score=643_656)
    b = replay(beatmap, replay_frames(second), ticks + 600_000_000, ok=4, score=673_795)
    (root / "synthetic.osr").write_bytes(a)
    (root / "second.osr").write_bytes(b)
    (root / "different.osr").write_bytes(replay(beatmap, replay_frames(second), ticks + 1_200_000_000,
                                                 ok=4, score=673_795, build="2026.1117.0"))


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
