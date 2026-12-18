import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import { strict as assert } from 'node:assert';
test('Pixi uses CSP-safe synchronizers without enabling unsafe-eval', () => {
  const renderer = readFileSync(new URL('./Playfield.tsx', import.meta.url), 'utf8');
  const config = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
  assert.match(renderer, /import 'pixi\.js\/unsafe-eval'/);
  assert.doesNotMatch(config.app.security.csp, /unsafe-eval/);
});
