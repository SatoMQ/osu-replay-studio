// Copy into the OSRA checkout root before bundling (see docs/PROGRESS.md).
import { readFileSync } from 'node:fs';
import { parseOsrReplay } from './src/core/binary/OsrParser.ts';
import { parseOsuBeatmap } from './src/core/binary/OsuParser.ts';
import { evaluateReplaySession } from './src/core/evaluator/ReplayEvaluator.ts';

const [replayPath, mapPath] = process.argv.slice(2);
if (!replayPath || !mapPath) throw new Error('usage: node <bundle> replay.osr beatmap.osu');
const replay = await parseOsrReplay(readFileSync(replayPath));
const map = parseOsuBeatmap(readFileSync(mapPath, 'utf8'));
console.log(JSON.stringify(evaluateReplaySession(replay, map).hitEvents));
