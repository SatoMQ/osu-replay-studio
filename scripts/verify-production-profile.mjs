// Run after a Vite production build, including one made with VITE_OSU_PROFILE_MOCK=1.
import assert from 'node:assert/strict';
import { readdir, readFile } from 'node:fs/promises';
import { join, relative, resolve } from 'node:path';

const root = resolve(process.argv[2] || 'dist');
async function files(dir) {
  const entries = await readdir(dir, { withFileTypes: true });
  return (await Promise.all(entries.map(e => e.isDirectory() ? files(join(dir, e.name)) : join(dir, e.name)))).flat();
}
const paths = await files(root);
assert(paths.includes(join(root, 'index.html')), 'Not a Vite distribution: missing index.html');
let localProfileFound = false;
const mockAsset = /PublicProfileSandbox|publicSandboxClient|rose-circuit|slate-echo/i;
for (const path of paths) {
  assert(!mockAsset.test(relative(root, path)), 'Bundled mock asset: ' + relative(root, path));
  if (!/\.(?:html|js|css|json|map)$/i.test(path)) continue;
  const content = await readFile(path, 'utf8');
  if (/\.js$/i.test(path) && content.includes('player-local-panel')) localProfileFound = true;
  for (const marker of ['public_profile_', 'player-public-panel', 'pubmock-', 'Rose Circuit', 'Slate Echo', '.pm-search']) {
    assert(!content.includes(marker), 'Bundled mock marker ' + marker + ': ' + relative(root, path));
  }
}
assert(localProfileFound, 'Local profile did not reach the production frontend');
console.log('PASS production profile: local panel present; no public mock UI, IPC, or assets (' + paths.length + ' files).');
