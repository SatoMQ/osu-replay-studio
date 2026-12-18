"""Offline evidence for the cross-map decision; no production imports, network, or writes."""
import argparse
from collections import Counter, defaultdict
from dataclasses import dataclass, replace
import json
from math import isclose
from pathlib import Path
import sqlite3
from statistics import mean, median, pstdev


@dataclass(frozen=True)
class Attempt:
    map_key: str  # exact map revision, not a title
    phase: int
    accuracy_pct: float
    ur: float
    # This fixture starts AFTER the production provenance/reconciliation checks.
    # One named condition represents the whole cohort key minus the map.
    condition: str = "std|NM|1x|lazer-build-A|reconstruction-A"
    mode: str = "std"
    offsets: int = 44


def repeats(map_key, phase, accuracy_pct, ur, n):
    return [Attempt(map_key, phase, accuracy_pct, ur) for _ in range(n)]


def paired(rows, field, condition="std|NM|1x|lazer-build-A|reconstruction-A"):
    """Equal map weight; one exact condition, same maps, both phases supported."""
    groups = defaultdict(lambda: [[], []])
    for row in rows:
        if row.mode != "std" or row.condition != condition:
            continue
        if field == "ur" and row.offsets < 20:
            continue
        groups[row.map_key][row.phase].append(getattr(row, field))
    per_map = {
        key: median(b) - median(a)
        for key, (a, b) in groups.items() if min(len(a), len(b)) >= 5
    }
    return per_map, (mean(per_map.values()) if per_map else None)


def naive(rows, field):
    by_phase = [[getattr(a, field) for a in rows if a.phase == phase] for phase in (0, 1)]
    return [mean(x) for x in by_phase]


def fixed_panel(per_map, required):
    """A missing map is not permission to quietly change the benchmark."""
    required = frozenset(required)
    if len(required) < 2 or not required.issubset(per_map):
        return None
    return mean(per_map[key] for key in sorted(required))


def counterexamples():
    rows = (repeats("easy", 0, 98, 100, 15) + repeats("hard", 0, 88, 180, 5)
            + repeats("easy", 1, 99, 95, 5) + repeats("hard", 1, 89, 175, 15))
    acc = naive(rows, "accuracy_pct")
    ur = naive(rows, "ur")
    per_acc, balanced_acc = paired(rows, "accuracy_pct")
    per_ur, balanced_ur = paired(rows, "ur")
    assert acc == [95.5, 91.5] and per_acc == {"easy": 1, "hard": 1}
    assert ur == [120, 155] and per_ur == {"easy": -5, "hard": -5}
    assert fixed_panel(per_ur, ["easy", "hard"]) == -5

    uneven = (repeats("practice", 0, 90, 100, 20) + repeats("other", 0, 90, 100, 5)
              + repeats("practice", 1, 92, 100, 20) + repeats("other", 1, 87, 100, 5))
    values = naive(uneven, "accuracy_pct")
    _, balanced = paired(uneven, "accuracy_pct")
    assert values[1] - values[0] == 1 and balanced == -.5

    # Population SD x10 is the definition in replay_telemetry::timing_stats.
    a, b = [-10, 10] * 10, [30, 50] * 10
    within = [10 * pstdev(x) for x in [a, b]]
    pooled = 10 * pstdev(a + b)
    assert within == [100, 100] and isclose(pooled, 223.60679774997897)

    clean = repeats("A", 0, 90, 100, 5) + repeats("A", 1, 91, 95, 5)
    assert paired(clean, "ur")[1] == -5
    for bad in [{"map_key": "A-revision2"}, {"mode": "unknown"}, {"offsets": 19},
                {"condition": "std|DT|1.5x|lazer-build-A|reconstruction-A"},
                {"condition": "std|NM|1x|lazer-build-B|reconstruction-A"}]:
        assert paired([replace(x, **bad) if x.phase == 1 else x for x in clean], "ur") == ({}, None)
    assert paired(clean[:-1], "ur") == ({}, None)  # 4 != 5, not a zero delta
    # Removing a difficult map in phase 1 doesn't make the selected panel improve.
    depleted = [x for x in rows if not (x.phase == 1 and x.map_key == "hard")]
    surviving, survivor_delta = paired(depleted, "accuracy_pct")
    assert survivor_delta == 1 and fixed_panel(surviving, ["easy", "hard"]) is None
    return {"composition": {"naive_accuracy_pct": acc, "paired_delta_pp": balanced_acc,
                            "naive_ur": ur, "paired_delta_ur": balanced_ur},
            "repetition": {"attempt_delta_pp": values[1] - values[0], "map_delta_pp": balanced},
            "offset_pooling": {"within_ur": within, "pooled_ur": round(pooled, 3)},
            "missing_required_map": {"delta_on_remaining_pp": survivor_delta, "fixed_panel": None},
            "insufficient_or_incompatible": "abstain"}


def fixture_inventory(path):
    if not path.is_file():
        raise ValueError("Supply the existing, synthetic VisualTester QA database only")
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        db.execute("PRAGMA query_only=ON")
        if db.execute("SELECT name FROM local_profile WHERE singleton=1").fetchone() != ("VisualTester",):
            raise ValueError("Not the synthetic VisualTester fixture")
        counts = db.execute(
            "SELECT count(*) FROM replays WHERE profile_id=1 GROUP BY map_digest"
        ).fetchall()
    # An upper bound, not a reimplementation of the game's eligible-report policy.
    return {"linked_attempts": sum(n for n, in counts), "maps": len(counts),
            "maps_by_attempts": dict(sorted(Counter(n for n, in counts).items())),
            "maps_with_10_attempts_before_phase_or_quality_filters": sum(n >= 10 for n, in counts)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qa-db", type=Path)
    args = parser.parse_args()
    result = {"synthetic": counterexamples()}
    if args.qa_db:
        result["qa_inventory"] = fixture_inventory(args.qa_db)
    print(json.dumps(result, indent=2))
