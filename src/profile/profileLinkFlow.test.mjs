import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { createProfileLinkFlow } from './profileLinkFlow.ts';

const examples = Array.from({ length: 5 }, (_, i) => ({ id: 'id' + i, map_title: 'Map ' + i, played_at_ms: 1000 - i }));
function offer(name = 'Nova', snapshot = 'reviewed', count = 113) {
  return { profile_name: name, snapshot: count ? snapshot : null, count, examples: examples.slice(0, count) };
}
const deferred = () => { let resolve; const promise = new Promise(fn => { resolve = fn; }); return { promise, resolve }; };

test('preview never writes on entry, reading or cancellation; examples do not cap the total', async () => {
  let reads = 0, writes = 0;
  const flow = createProfileLinkFlow({ preview: async () => { reads++; return offer(); }, confirm: async () => { writes++; return { linked: 113 }; } });
  assert.equal(flow.getSnapshot().kind, 'idle');
  assert.equal(reads, 0);
  assert.equal(await flow.confirm('Nova'), false);
  await flow.preview('Nova');
  assert.equal(flow.getSnapshot().count, 113);
  assert.equal(flow.getSnapshot().examples.length, 5);
  flow.cancel();
  assert.equal(await flow.confirm('Nova'), false);
  assert.equal(reads, 1); assert.equal(writes, 0);
});

test('confirmation binds the reviewed token to the active name and ignores rapid double-clicks', async () => {
  const wait = deferred(), tokens = [];
  const flow = createProfileLinkFlow({ preview: async () => offer(), confirm: token => { tokens.push(token); return wait.promise; } });
  await flow.preview('Nova');
  assert.equal(await flow.confirm('nova'), false);
  const completed = flow.confirm('Nova');
  assert.equal(flow.getSnapshot().kind, 'saving');
  flow.cancel(); await flow.preview('Other');
  assert.equal(await flow.confirm('Nova'), false); assert.deepEqual(tokens, ['reviewed']);
  wait.resolve({ linked: 113 });
  assert.equal(await completed, true);
  assert.deepEqual(flow.getSnapshot(), { kind: 'done', name: 'Nova', count: 113 });
});

test('a late read or cancelled read cannot revive an earlier selection', async () => {
  const first = deferred();
  let n = 0;
  const flow = createProfileLinkFlow({ preview: () => ++n === 1 ? first.promise : Promise.resolve(offer('Other', 'fresh', 1)), confirm: async () => { throw Error('unexpected write'); } });
  const slow = flow.preview('Nova');
  flow.cancel();
  await flow.preview('Other');
  first.resolve(offer()); await slow;
  assert.equal(flow.getSnapshot().name, 'Other'); assert.equal(flow.getSnapshot().snapshot, 'fresh');
});

test('stale snapshots require a fresh read and a separate second confirmation', async () => {
  let n = 0, writes = 0;
  const flow = createProfileLinkFlow({ preview: async () => offer('Nova', 'token' + ++n, n),
    confirm: async token => { writes++; if (token === 'token1') throw Error('Список изменился'); return { linked: 2 }; } });
  await flow.preview('Nova'); assert.equal(await flow.confirm('Nova'), false);
  assert.match(flow.getSnapshot().message, /изменился/);
  assert.equal(await flow.confirm('Nova'), false); assert.equal(writes, 1);
  await flow.preview('Nova'); assert.equal(writes, 1); assert.equal(await flow.confirm('Nova'), true); assert.equal(writes, 2);
});

test('empty, renamed or malformed previews cannot be confirmed', async () => {
  for (const [result, kind] of [[offer('Nova', '', 0),'empty'],[offer('Other'),'error'],[offer(null, '', 0),'error'],
    [{ ...offer(), snapshot: null },'error'],[{ ...offer(), count: NaN },'error'],[{ ...offer(), examples: [] },'error']]) {
    const flow = createProfileLinkFlow({ preview: async () => result, confirm: async () => { throw Error('unexpected write'); } });
    await flow.preview('Nova'); assert.equal(flow.getSnapshot().kind, kind); assert.equal(await flow.confirm('Nova'), false);
  }
});
