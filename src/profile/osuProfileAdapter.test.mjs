import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import {
  defaultProfilePreferences, loadProfilePreferences, osuProfileAdapter, parsePublicProfileRef,
  rankHistoryPaths, readPreview, refreshPreview, saveProfilePreferences,
} from './osuProfileAdapter.ts';

test('distinguishes numeric usernames from canonical raw osu! IDs', () => {
  assert.deepEqual(parsePublicProfileRef('username', ' 00123 '), { kind: 'username', value: '00123' });
  assert.deepEqual(parsePublicProfileRef('userId', ' 00123 '), { kind: 'userId', value: '123' });
  assert.deepEqual(parsePublicProfileRef('username', 'Some User_[X]-2'), { kind: 'username', value: 'Some User_[X]-2' });
  for (const value of ['0', '-1', '1e2', '9223372036854775808', '0x10', '7/../5']) assert.equal(parsePublicProfileRef('userId', value), null);
  for (const value of ['[ ]', '../player', 'https://test', 'bad\0name', 'x'.repeat(33)]) assert.equal(parsePublicProfileRef('username', value), null);
});

test('public lookups fail closed and cannot substitute the demo fixture', () => {
  for (const ref of [{ kind: 'username', value: 'Demo Player' }, { kind: 'userId', value: '123' }]) {
    assert.deepEqual(osuProfileAdapter.read({ kind: 'public-profile', ref }), { kind: 'network-disabled' });
  }
  const fixture = osuProfileAdapter.read({ kind: 'preview' });
  assert.equal(fixture.kind, 'fixture');
  assert.equal(fixture.profile.userId, null);
  fixture.profile.recent.length = 0;
  assert.ok(osuProfileAdapter.read({ kind: 'preview' }).profile.recent.length > 0);
});

test('offline preview uses only cache; manual refresh and staleness never access the network', () => {
  const local = { ...defaultProfilePreferences, preview: true };
  const offline = { ...local, offline: true };
  assert.deepEqual(readPreview(offline, 1_000), { kind: 'offline-no-cache' });
  assert.equal(refreshPreview(offline, 1_000), offline);
  const cached = refreshPreview(local, 1_000);
  assert.equal(readPreview(cached, 2_000).freshness, 'cached');
  assert.equal(readPreview(cached, 901_000).freshness, 'stale');
  assert.equal(readPreview({ ...cached, offline: true }, 901_000).freshness, 'offline');
});

test('persist only selector, demo preferences and cache marker; reject invalid saved data', () => {
  const prefs = { ...defaultProfilePreferences, publicRef: { kind: 'userId', value: '21' }, previewSnapshotAt: 1234 };
  const storage = { getItem: () => storage.value, setItem: (_key, value) => { storage.value = value; } };
  saveProfilePreferences(storage, { ...prefs, clientSecret: 'not persisted' });
  assert.deepEqual(loadProfilePreferences(storage), prefs);
  assert.doesNotMatch(storage.value, /clientSecret|not persisted/);
  storage.value = '{"preview":"true","previewSnapshotAt":-1,"publicRef":{"kind":"userId","value":"-3"}}';
  assert.deepEqual(loadProfilePreferences(storage), defaultProfilePreferences);
});

test('rank history does not connect through unavailable ranks and lower ranks render higher', () => {
  const { paths, points, best, worst } = rankHistoryPaths([100, null, 40, 50]);
  assert.equal(paths.length, 2);
  assert.equal(points.length, 3);
  assert.equal(best, 40);
  assert.equal(worst, 100);
  assert.ok(points[1].y < points[0].y);
  assert.deepEqual(rankHistoryPaths([null, 0]).points, []);
});
