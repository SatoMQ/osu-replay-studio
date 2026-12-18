#!/usr/bin/env python3
"""Analyze pinned public stable and lazer replays through Rust or the sidecar."""

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from urllib.request import urlopen
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / ".tmp" / "gameplay-fixtures"
# https://github.com/daladal/replayviewer-js/tree/13f14ae065a505634cf0176db8d75ea2d4a235fd/examples/minimal/assets
STABLE_SOURCE = (
    "https://raw.githubusercontent.com/daladal/replayviewer-js/"
    "13f14ae065a505634cf0176db8d75ea2d4a235fd/examples/minimal/assets"
)
# https://github.com/ranelb/osu-critique/blob/70db60527db4510ecd527f550b428bf13431929d/tests/fixtures/ATTRIBUTION.md
LAZER_SOURCE = (
    "https://raw.githubusercontent.com/ranelb/osu-critique/"
    "70db60527db4510ecd527f550b428bf13431929d/tests/fixtures"
)
# https://github.com/kszlim/osu-replay-parser/blob/dc47136bb3742b792e944b1be602a2fa525ff7d0/tests/resources/replay.osr
STABLE_NM_SOURCE = (
    "https://raw.githubusercontent.com/kszlim/osu-replay-parser/"
    "dc47136bb3742b792e944b1be602a2fa525ff7d0/tests/resources/replay.osr"
)
# Score, max combo and 300/100/50/miss counts from each replay header.
RECORDED = {
    "minimal-replay": (6_298_226, 532, (424, 4, 0, 1)),
    "osrparse-replay": (118_076_658, 2_385, (1_982, 1, 0, 0)),
    "deafheaven": (384_759, 205, (503, 74, 8, 31)),
    "domino": (1_043_260, 328, (208, 22, 1, 0)),
}


def fetch(url, name):
    destination = FIXTURES / name
    if not destination.exists():
        with urlopen(url, timeout=60) as response:
            destination.write_bytes(response.read())
    return destination


def checked_replay(url, name, sha256):
    replay = fetch(url, name)
    if hashlib.sha256(replay.read_bytes()).hexdigest() != sha256:
        raise ValueError(f"{name} does not match the pinned SHA-256 {sha256}")
    return replay


def fixtures():
    stable_replay = checked_replay(
        f"{STABLE_SOURCE}/replay.osr", "minimal-replay.osr",
        "da6b71b000b43a15dda48f97aa128fdab7a6906430250a375ebaace3d39ed907",
    )
    stable_hash = "5b66ca8c0a304c18998f6dcba47528ee"
    stable_map = FIXTURES / "minimal-replay.osu"
    if not stable_map.exists():
        archive = fetch(f"{STABLE_SOURCE}/map.osz", "minimal-map.osz")
        with ZipFile(archive) as beatmaps:
            for entry in beatmaps.namelist():
                if entry.endswith(".osu"):
                    data = beatmaps.read(entry)
                    if hashlib.md5(data).hexdigest() == stable_hash:
                        stable_map.write_bytes(data)
                        break
            else:
                raise ValueError(f"{archive.name} has no beatmap with MD5 {stable_hash}")
    yield "stable", stable_replay, stable_map, stable_hash, 429

    stable_nm_replay = checked_replay(
        STABLE_NM_SOURCE, "osrparse-replay.osr",
        "b109072aec1db77d484138e63ab861ce2f28598a6e6236d8714b059c63a26a61",
    )
    stable_nm_map = fetch("https://osu.ppy.sh/osu/129891", "osrparse-replay.osu")
    yield "stable", stable_nm_replay, stable_nm_map, "da8aae79c8f3306b5d65ec951874a7fb", 1983

    for name, md5, sha256, object_count in (
        ("deafheaven", "61f5e5dddb9145a53fb40ce1e716f44b",
         "92a428ffa03bc7a974463a81b8fedb9d4a6d2720b4741076a8d8165ae761b68c", 616),
        ("domino", "943f12287fe5baa7ad9c02e99fc0b624",
         "f5c86022c976b66daf1fa3a67acbeaeb12e5c766e4b14054da55e227b3d76744", 231),
    ):
        replay = checked_replay(f"{LAZER_SOURCE}/{name}.osr", f"{name}.osr", sha256)
        beatmap = fetch(f"{LAZER_SOURCE}/{name}.osu", f"{name}.osu")
        yield "lazer", replay, beatmap, md5, object_count


def build_bridge_test():
    output = subprocess.run(
        [
            "cargo", "test", "--locked", "--manifest-path", "src-tauri/Cargo.toml",
            "--no-run", "--bin", "osu-replay-studio", "--message-format=json",
        ],
        cwd=ROOT,
        env=dict(os.environ, TEMP=str(FIXTURES), TMP=str(FIXTURES)),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if output.returncode:
        messages = [
            json.loads(line).get("message", {}).get("rendered") or ""
            for line in output.stdout.splitlines()
            if line.startswith("{")
        ]
        raise RuntimeError(f"Could not build the Rust bridge test\n{''.join(messages)[-4000:]}\n{output.stderr}")
    for line in output.stdout.splitlines():
        if not line.startswith("{"):
            continue
        artifact = json.loads(line)
        if (
            artifact["reason"] == "compiler-artifact"
            and artifact["target"]["name"] == "osu-replay-studio"
            and artifact["profile"]["test"]
            and artifact["executable"]
        ):
            return (ROOT / artifact["executable"]).resolve()
    raise RuntimeError("Cargo produced no Rust bridge test executable")


def run_bridge(test_executable, sidecar, client, replay, beatmap):
    output = subprocess.run(
        [
            str(test_executable), "--ignored", "--nocapture", "--exact",
            "gameplay::tests::gameplay_sidecar_round_trip",
        ],
        cwd=ROOT,
        env=dict(
            os.environ,
            OSU_REPLAY_GAMEPLAY_SIDECAR=str(sidecar),
            GAMEPLAY_TEST_CLIENT=client,
            GAMEPLAY_TEST_REPLAY=str(replay),
            GAMEPLAY_TEST_BEATMAP=str(beatmap),
            TEMP=str(FIXTURES),
            TMP=str(FIXTURES),
        ),
        text=True,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
    )
    if output.returncode:
        raise RuntimeError(f"{replay.name}\n{output.stdout}\n{output.stderr}")
    for line in output.stdout.splitlines():
        if line.startswith("{"):
            return json.loads(line)
    raise RuntimeError(f"No gameplay report for {replay.name}\n{output.stdout}")


def run_sidecar(sidecar, client, replay, beatmap):
    output = subprocess.run(
        [str(sidecar)],
        cwd=FIXTURES,
        env=dict(os.environ, TEMP=str(FIXTURES), TMP=str(FIXTURES)),
        input=json.dumps({
            "protocolVersion": 2,
            "command": "analyze-replay",
            "replayPath": str(replay),
            "beatmapPath": str(beatmap),
        }) + "\n",
        text=True,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )
    try:
        report = json.loads(output.stdout)
    except ValueError as error:
        raise RuntimeError(f"{replay.name}\n{output.stdout}\n{output.stderr}") from error
    if (
        output.returncode
        or report.get("protocolVersion") != 2
        or report.get("engine") != "ppy-osu"
        or report.get("status") != "ok"
        or report.get("source", {}).get("client") != client
    ):
        raise RuntimeError(f"{replay.name}: {output.stdout}\n{output.stderr}")
    return report


def score_summary(summary):
    counts = {key.lower(): count for key, count in summary["judgementCounts"].items()}
    primary = tuple(counts.get(key, 0) for key in ("great", "ok", "meh", "miss"))
    return summary["score"], summary["maxCombo"], primary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sidecar", type=Path, help="published osu-replay-sidecar executable")
    parser.add_argument("--direct", action="store_true", help="run the sidecar directly")
    parser.add_argument("--repeat", type=int, default=1, help="compare complete simulations across fresh processes")
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("--repeat must be positive")
    sidecar = args.sidecar.resolve(strict=True)
    FIXTURES.mkdir(parents=True, exist_ok=True)
    test_executable = None if args.direct else build_bridge_test()
    failed = False
    for client, replay, beatmap, md5, expected_count in fixtures():
        try:
            if hashlib.md5(beatmap.read_bytes()).hexdigest() != md5:
                raise ValueError(f"{beatmap.name} does not match the pinned MD5 {md5}")
            report = (
                run_sidecar(sidecar, client, replay, beatmap)
                if args.direct
                else run_bridge(test_executable, sidecar, client, replay, beatmap)
            )
            for _ in range(1, args.repeat):
                repeated = (run_sidecar(sidecar, client, replay, beatmap) if args.direct
                            else run_bridge(test_executable, sidecar, client, replay, beatmap))
                if repeated["reconstructed"] != report["reconstructed"]:
                    raise ValueError(f"{replay.name}: non-deterministic reconstruction")
            report["fixture"] = replay.stem
            objects = report["reconstructed"].pop("objects")
            report["objectTypes"] = Counter(obj["objectType"] for obj in objects)
            report["judgementCount"] = sum(len(obj["judgements"]) for obj in objects)
            unresolved = sum(obj["result"] in (None, "None", "none") for obj in objects)
            completed = report["reconstructed"]["completed"]
            recorded = report["recorded"]
            raw = score_summary(recorded)
            actual = score_summary(report["reconstructed"])
        except (KeyError, OSError, RuntimeError, TypeError, ValueError, subprocess.TimeoutExpired) as error:
            print(f"{replay.name}: {error}", file=sys.stderr)
            failed = True
            continue
        print(json.dumps(report, ensure_ascii=True))
        if raw != RECORDED[replay.stem]:
            print(
                f"{replay.name}: recorded metadata {raw} differs from "
                f"the replay header {RECORDED[replay.stem]}",
                file=sys.stderr,
            )
            failed = True
        if client == "stable" and actual[1] != raw[1]:
            print(f"{replay.name}: max combo {actual[1]} differs from {raw[1]}", file=sys.stderr)
            failed = True
        if client == "lazer" and (actual != raw or report["reconstructed"]["mismatch"]["detected"]):
            print(f"{replay.name}: reconstruction {actual} differs from {raw}", file=sys.stderr)
            failed = True
        if len(objects) != expected_count or unresolved or not completed:
            print(
                f"{replay.name}: reconstructed {len(objects)} of {expected_count} objects, "
                f"unresolved={unresolved}, "
                f"completed={completed}",
                file=sys.stderr,
            )
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
