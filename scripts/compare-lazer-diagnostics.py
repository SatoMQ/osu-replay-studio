#!/usr/bin/env python3
"""Compare this diagnostic's circle rows with pinned OSRA and osu-critique outputs."""
import argparse
from collections import Counter
import json
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("diagnostic", type=Path)
    parser.add_argument("osra_events", type=Path, help="array of OSRA evaluateReplaySession().hitEvents")
    parser.add_argument("critique_objects", type=Path, help="osu-critique *_objects.json")
    args = parser.parse_args()
    report, osra, critique = (
        json.loads(p.read_text(encoding="utf-8"))
        for p in (args.diagnostic, args.osra_events, args.critique_objects)
    )
    if report["map_hash"] != critique["beatmap_md5"]:
        raise ValueError("osu-critique used a different beatmap")
    by_osra_index = {o["objectIndex"] - 1: o for o in osra}
    by_critique_index = {o["i"]: o for o in critique["objects"]}
    circles = report["matching"].pop("circles")
    totals = {}
    mismatches = []
    compared_frames = set()
    for circle in circles:
        i = circle["object_index"]
        ref1, ref2 = by_osra_index[i], by_critique_index[i]
        t = circle["start_time_ms"]
        if ref1["targetTime"] != t or ref2["t"] != t or ref2["kind"] != "Circle":
            raise ValueError(f"Different circle identity at object {i}")
        row = totals.setdefault(circle["status"], Counter())
        row["circles"] += 1
        row["osra_successful_heads"] += int(ref1["judgement"] > 0)
        row["critique_successful_heads"] += int(ref2["result"] in {"300", "100", "50"})
        if circle["association"] is not None:
            action = circle["association"]
            if action["frame_index"] in compared_frames:
                raise ValueError(f"Reused press at object {i}")
            compared_frames.add(action["frame_index"])
            osra_agrees = ref1["judgement"] > 0 and action["map_time_ms"] == ref1["tapTime"]
            critique_agrees = ref2["result"] in {"300", "100", "50"} and action["offset_ms"] == ref2["error_ms"]
            row["osra_same_tap_time"] += int(osra_agrees)
            row["critique_same_tap_offset"] += int(critique_agrees)
            if not (osra_agrees and critique_agrees):
                mismatches.append(i)
    report["comparison"] = {
        "osra_revision": "73f8428616739f0f3f55876d7287dd5d4473d74f",
        "osu_critique_revision": "70db60527db4510ecd527f550b428bf13431929d",
        "counts_by_rust_status": totals,
        "reconstructed_disagreement_object_indices": mismatches,
        "max_osra_center_distance_units": max(
            (sum((c["center"][axis] - by_osra_index[c["object_index"]]["target" + axis.upper()]) ** 2
                 for axis in ("x", "y")) ** 0.5 for c in circles),
            default=None,
        ),
        "osu_critique_export_time_scale": critique["trust"]["calibrated_scale"],
        "stored_score_counts": critique["counts_recorded"],
        "osu_critique_aggregate_counts": critique["counts_detected"],
        "osra_aggregate_counts": dict(Counter({label: sum(e["judgement"] == score for e in osra)
                                              for label, score in (("300", 300), ("100", 100), ("50", 50), ("miss", 0))})),
        "limitations": "Cross-implementation agreement, not authoritative per-object game results. OSRA does not include fixture identity in hitEvents; supply outputs from the same input.",
    }
    print(json.dumps(report, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
