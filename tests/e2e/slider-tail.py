"""Run with a published sidecar. A fixed reference grid can skip tail eligibility."""
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

fixture = runpy.run_path(str(Path(__file__).with_name('visual-fixtures.py')))
beatmap, anchors, _ = fixture['sequence'](42)
# 8442 + 300 - 36 = 8706. Keep the cursor in the follow area and omit
# samples at the threshold. One release precedes it, the other follows it.
with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    (root / 'map.osu').write_bytes(beatmap)
    for release, expected in [(8705, 'IgnoreMiss'), (8708, 'SliderTailHit')]:
        modified = [a for a in anchors if not 8558 < a[0] <= 8770]
        modified.extend([(8688, 214, 300, 2), (release, 206, 300, 0), (8770, 190, 300, 0)])
        frames = fixture['replay_frames'](sorted(modified))
        # Intentionally wrong score must still trigger mismatch.
        (root / 'play.osr').write_bytes(fixture['replay'](beatmap, frames, 639013536000000000, 5, 1))
        result = subprocess.check_output([sys.argv[1], '--replay', root / 'play.osr', '--beatmap', root / 'map.osu'])
        run = json.loads(result)['reconstructed']
        tail = next(j for j in run['objects'][17]['judgements'] if j['type'] == 'SliderTailCircle')
        print(release, tail['result'], run['mismatch'])
        assert run['mismatch']['detected'] and run['mismatch']['metrics']['score']
        assert tail['result'] == expected
