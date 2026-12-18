import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import os from 'node:os';
import { copyFile, cp, mkdir, mkdtemp, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { remote } from 'webdriverio';

if (process.platform !== 'win32') throw new Error('Windows is required for the WebView2 integration test');
const root = process.cwd();
const app = path.resolve(process.env.E2E_APP || 'src-tauri/target/debug/osu-replay-studio.exe');
const driver = process.env.TAURI_DRIVER || path.join(process.env.USERPROFILE, '.cargo/bin/tauri-driver.exe');
if (!process.env.MSEDGEDRIVER) throw new Error('Set MSEDGEDRIVER to the WebView2-compatible msedgedriver.exe');
const tempRoot = path.resolve(process.env.E2E_TEMP_ROOT || path.join(os.tmpdir(), 'osu-replay-studio-e2e'));
await mkdir(tempRoot, { recursive: true });
const profile = await mkdtemp(path.join(tempRoot, 'run-'));
const env = { ...process.env, WEBVIEW2_USER_DATA_FOLDER: path.join(profile, 'webview'), REPLAY_STUDIO_E2E_DATA: path.join(profile, 'app-data'), APPDATA: path.join(profile, 'roaming'), LOCALAPPDATA: path.join(profile, 'local') };
await Promise.all([mkdir(env.APPDATA, { recursive: true }), mkdir(env.LOCALAPPDATA, { recursive: true })]);
if (process.env.E2E_MISSING_GAMEPLAY) env.OSU_REPLAY_GAMEPLAY_SIDECAR = path.join(profile, 'missing.exe');
const fixtures = path.join(env.REPLAY_STUDIO_E2E_DATA, 'fixtures');
await mkdir(fixtures, { recursive: true });
if (process.env.E2E_SKINS_DIR) {
  await cp(path.resolve(process.env.E2E_SKINS_DIR), path.join(env.REPLAY_STUDIO_E2E_DATA, 'skins'), { recursive: true });
}
const realReplay = process.env.E2E_REPLAY;
const realArchive = process.env.E2E_MAP_ARCHIVE;
const lazer = process.env.E2E_LAZER_REPLAY;
if (lazer && (realReplay || realArchive || process.env.E2E_P2_PYTHON)) throw new Error('Use a single lazer export');
if (!!realReplay !== !!realArchive) throw new Error('Set both E2E_REPLAY and E2E_MAP_ARCHIVE, or neither');
const p2Python = process.env.E2E_P2_PYTHON;
if (p2Python && realReplay) throw new Error('P2 stress fixtures must be synthetic');
if (process.env.E2E_VISUAL_PYTHON) {
  assert.ok(!realReplay && !p2Python && !lazer);
  execFileSync(process.env.E2E_VISUAL_PYTHON, ['tests/e2e/visual-fixtures.py', fixtures]);
} else if (process.env.E2E_RENDER_VERIFY) {
  assert.ok(process.env.E2E_RENDER_BASE && process.env.E2E_SKINS_DIR);
  for (const ext of ['osu','osr']) await copyFile(`${process.env.E2E_RENDER_BASE}.${ext}`, path.join(fixtures, `synthetic.${ext}`));
} else if (lazer) {
  await copyFile(lazer, path.join(fixtures, 'synthetic.osr'));
} else if (p2Python) {
  execFileSync(p2Python, ['tests/e2e/load-fixtures.py', fixtures], { stdio: 'inherit' });
} else if (realReplay) {
  await copyFile(realReplay, path.join(fixtures, 'synthetic.osr'));
  await copyFile(realArchive, path.join(fixtures, 'map.osz'));
} else {
for (const name of ['synthetic.osr', 'synthetic.osu']) await copyFile(path.resolve('src-tauri/tests/fixtures', name), path.join(fixtures, name));
// WAV bytes with the filename declared by the synthetic map. This is test audio,
// not the original recording of any real beatmap.
const samples = 22050 * 5;
const wav = Buffer.alloc(44 + samples * 2);
wav.write('RIFF', 0); wav.writeUInt32LE(wav.length - 8, 4); wav.write('WAVEfmt ', 8);
wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
wav.writeUInt32LE(22050, 24); wav.writeUInt32LE(44100, 28); wav.writeUInt16LE(2, 32);
wav.writeUInt16LE(16, 34); wav.write('data', 36); wav.writeUInt32LE(samples * 2, 40);
await writeFile(path.join(fixtures, 'test.mp3'), wav);
}
const embedded = process.env.E2E_EMBEDDED === '1';
const vite = embedded || process.env.E2E_EXISTING_VITE ? null : spawn(process.execPath, ['node_modules/vite/bin/vite.js', '--host', '127.0.0.1', '--port', '1420', '--strictPort'], { cwd: root, env, stdio: 'inherit' });
const bridge = spawn(driver, ['--native-driver', process.env.MSEDGEDRIVER], { cwd: root, env, stdio: 'inherit' });
let client;
const run = async () => {
  for (let i = 0; i < 80; i++) {
    if ((vite && vite.exitCode !== null) || bridge.exitCode !== null) throw new Error('Vite or tauri-driver exited during startup');
    try { if ((embedded || (await fetch('http://127.0.0.1:1420/')).ok) && (await fetch('http://127.0.0.1:4444/status')).ok) break; } catch { /* Retry until local services are ready. */ }
    if (i === 79) throw new Error('Timed out waiting for Vite and tauri-driver');
    await delay(250);
  }
  const connect = () => remote({ hostname: '127.0.0.1', port: 4444, logLevel: 'error', capabilities: { 'tauri:options': { application: app } } });
  let started = performance.now();
  client = await connect();
  const navigate = label => client.execute((text) => {
    const buttons = [...document.querySelectorAll('nav button')];
    const button = buttons.find(item => item.title === text || item.textContent.trim() === text);
    if (!button) throw new Error(`Navigation button not found: ${text}`);
    button.click();
  }, label);
  const analysisRuns = () => client.execute(() => window.__TAURI_INTERNALS__.invoke('e2e_analysis_runs'));
  const evidence = () => client.execute(async () => (await window.__TAURI_INTERNALS__.invoke('prepare_coach', { scope: { kind: 'map' } })).context);
  const screenshot = name => client.saveScreenshot(path.join(profile, `${name}.png`));
  const selectFile = async (selector, file) => {
    const input = await client.$(selector);
    await client.execute(element => { element.hidden = false; element.style.display = 'block'; }, input);
    await input.setValue(file);
    await client.execute(element => { element.hidden = true; element.style.display = ''; }, input);
  };
  await client.$('[data-testid="replay-file"]').waitForExist({ timeout: 30000 });
  if (embedded) assert.equal(await client.execute(() => location.hostname), 'tauri.localhost');
  assert.equal(await client.execute(() => window.__TAURI_INTERNALS__.invoke('e2e_isolated')), true,
    'Build the application with --features e2e-tests; refusing to write to user data');
  assert.equal(await analysisRuns(), 0);
  const startupMs = performance.now() - started;
  await screenshot('workspace');
  if (lazer) {
    const status = () => client.execute(() => window.__TAURI_INTERNALS__.invoke('automation_status'));
    assert.deepEqual((await status()).roots, []);
    assert.equal((await status()).progress.maps, 0);
    await selectFile('[data-testid="replay-file"]', path.join(fixtures, 'synthetic.osr'));
    await client.waitUntil(() => client.execute(() => {
      const audio = document.querySelector('audio');
      return !!document.querySelector('.playback canvas') && audio.readyState > 0 && audio.paused && audio.currentTime === 0;
    }), { timeout: 145000, timeoutMsg: 'Expected silent import' });
    await client.$('.controls button').click();
    await client.waitUntil(() => client.execute(() => {
      const audio = document.querySelector('audio');
      return !!document.querySelector('.playback canvas') && !audio.paused && !audio.muted &&
        audio.volume > 0 && audio.currentTime > 0.3 && Number(document.querySelector('#seek')?.value) > 0.2;
    }), { timeout: 145000, timeoutMsg: 'Play button did not start playback' });
    assert.equal(await analysisRuns(), 1);
    assert.deepEqual((await status()).roots, []);
    assert.ok((await evidence()).entries.some(entry => entry.id === 'gameplay' && Number.isFinite(entry.metrics.score)));
    await navigate('Analytics');
    await client.$('[data-testid="gameplay"] table[aria-label="Сверка с реплеем"]').waitForDisplayed({ timeout: 15000 });
    console.log('lazer: empty index, one export, silent import, manual playback, timeline, canvas and gameplay analytics passed');
    return;
  }
  await client.execute(() => window.__TAURI_INTERNALS__.invoke('e2e_add_fixture_roots'));
  await navigate('Settings');
  await client.$('button=Обновить индекс').click();
  await client.waitUntil(async () => /карт: [1-9]/.test(await client.$('.settings-section [role="status"]').getText()), { timeout: 30000 });
  await navigate('Replay Workspace');
  if (p2Python) {
    const { testP2 } = await import('./p2.mjs');
    await testP2({ client, navigate, app, screenshot, analysisRuns });
    console.log(JSON.stringify({ p2: true, profile }));
    return;
  }
  started = performance.now();
  await selectFile('[data-testid="replay-file"]', path.join(fixtures, 'synthetic.osr'));
  const seek = await client.$('#seek');
  await seek.waitForExist({ timeout: 135000 });
  assert.equal(await seek.isExisting(), true, 'import must expose the replay timeline');
  const importMs = performance.now() - started;
  assert.equal(await analysisRuns(), 1, 'first import must run the engine once');
  const freshEvidence = await evidence();
  if (process.env.E2E_MISSING_GAMEPLAY) {
    assert.ok(!freshEvidence.entries.some(entry => entry.id === 'gameplay'));
    await navigate('Analytics');
    await client.$('[data-testid="gameplay"] [role="alert"]').waitForExist({ timeout: 15000 });
    await navigate('Replay Library');
    const entry = await client.$('section[aria-labelledby="replay-library-title"] tbody button.time-link');
    await entry.waitForDisplayed({ timeout: 15000 });
    await entry.click();
    await client.waitUntil(async () => await analysisRuns() === 2, { timeout: 15000 });
    console.log("Missing sidecar: playback, warning and retry passed");
    return;
  }
  assert.ok(freshEvidence.entries.some(entry => entry.id === 'gameplay' && Number.isFinite(entry.metrics.score)),
    'official gameplay must reach Coach on import');
  if (process.env.E2E_VISUAL_PYTHON) {
    const { visualReview } = await import('./visual.mjs');
    const restart = async () => {
      await client.deleteSession();
      client = await connect();
      await client.$('button[title="Replay Library"]').waitForDisplayed({ timeout: 30000 });
      assert.equal(await client.execute(()=>window.__TAURI_INTERNALS__.invoke('e2e_isolated')),true);
      return client;
    };
    await visualReview({client, navigate, screenshot, profile, fixtures, selectFile, importMs, restart, analysisRuns});
    return;
  }
  if (process.env.E2E_RENDER_VERIFY) {
    const shots = path.resolve(process.env.E2E_RENDER_OUTPUT || path.join(profile, 'render'));
    await mkdir(shots, { recursive: true });
    const capture = async name => {
      await client.$('.playback .playfield canvas').saveScreenshot(path.join(shots, `${name}.png`));
    };
    const seekTo = async seconds => {
      await client.execute(value => {
        const input = document.querySelector('#seek');
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, String(value));
        input.dispatchEvent(new Event('input', { bubbles: true }));
        input.dispatchEvent(new Event('change', { bubbles: true }));
      }, seconds);
      await client.waitUntil(async () => Math.abs(await client.execute(() => Number(document.querySelector('#seek').value)) - seconds) < 0.02, { timeout: 10000 });
      await client.execute(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)))));
    };
    await navigate('Replay Workspace');
    await client.$('.playback canvas').waitForDisplayed({timeout:30000});
    assert.equal(freshEvidence.entries.find(e => e.id === 'coverage').metrics.object_count, 263);
    await seekTo(32.36);
    await capture('slider-default-32.36');
    await navigate('Skins');
    const skins = await client.execute(() => window.__TAURI_INTERNALS__.invoke('list_skins'));
    for (const [assets, name] of [[99, 'slider-faint-percent-32.36'], [359, 'slider-opaque-percent-32.36']]) {
      const skin = skins.find(item => item.asset_count === assets || item.assetCount === assets);
      assert.ok(skin, `Expected local skin with ${assets} assets`);
      await client.waitUntil(() => client.execute(n => [...document.querySelectorAll('.skin-row')].some(row => row.innerText.includes(`${n} ресурсов`)), assets), {timeout:10000});
      await client.execute(assets => {
        const row = [...document.querySelectorAll('.skin-row')].find(item => item.innerText.includes(`${assets} ресурсов`));
        const button = row && [...row.querySelectorAll('button')].find(item => item.textContent.includes('Активировать'));
        if (!button) throw new Error(`Skin activation button unavailable for ${assets} assets`);
        button.click();
      }, assets);
      await navigate('Replay Workspace');
      await client.waitUntil(() => client.execute(() => document.querySelector('.playfield')?.dataset.skinStatus === 'loaded'), { timeout: 30000, timeoutMsg: `Skin ${assets} did not load` });
      await seekTo(32.36);
      await capture(name);
      await seekTo(3.08);
      await capture(`hud-${assets}-3.08`);
      await navigate('Skins');
    }
    console.log(JSON.stringify({ renderVerified: true, assets: [99, 359], time: 32.36, screenshots: shots }));
    return;
  }
  await navigate('Analytics');
  await client.$('[data-testid="gameplay"] table[aria-label="Сверка с реплеем"]').waitForExist({ timeout: 15000 });
  await client.$('#overview-tab').click();
  await navigate('Replay Workspace');
  await client.waitUntil(async () => client.execute(() => {
    const audio = document.querySelector('audio');
    return !!audio && audio.readyState >= 1 && Number.isFinite(audio.duration);
  }), { timeout: 30000, timeoutMsg: 'Indexed test audio did not load' });
  assert.equal(await client.execute(() => document.querySelector('audio').paused), true,
    'audio must remain paused after import until the player starts it');
  assert.ok(Math.abs(await client.execute(() => document.querySelector('audio').currentTime)) < 0.01);
  await client.$('button[aria-label="Воспроизвести"]').click();
  await client.waitUntil(async () => client.execute(() => document.querySelector('audio').currentTime > 0.1), { timeout: 10000 });
  const clockDifferenceMs = await client.execute(() => Math.abs(document.querySelector('audio').currentTime - Number(document.querySelector('#seek').value)) * 1000);
  await client.$('button[aria-label="Пауза"]').click();
  const pausedTime = await client.execute(() => document.querySelector('audio').currentTime);
  assert.ok(pausedTime > 0);
  await client.execute(() => {
    const seek = document.querySelector('#seek');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(seek, '1');
    seek.dispatchEvent(new Event('input', { bubbles: true }));
    seek.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await client.waitUntil(async () => Math.abs(await client.execute(() => document.querySelector('audio').currentTime) - 1) < 0.1, { timeout: 5000, timeoutMsg: 'Seek did not update audio clock' });
  await navigate('Replay Library');
  await navigate('Replay Workspace');
  assert.ok(Math.abs(await client.execute(() => document.querySelector('audio').currentTime) - 1) < 0.1, 'navigation must preserve playback position');
  await client.execute(() => {
    const fields = document.querySelectorAll('.playback-options input[type="number"]');
    const set = (element, value) => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(element, value);
      element.dispatchEvent(new Event('input', { bubbles: true }));
    };
    set(fields[1], '1.4'); set(fields[0], '0.2');
    document.querySelector('.playback-options input[type="checkbox"]').click();
  });
  await client.$('button[aria-label="Воспроизвести"]').click();
  await client.waitUntil(async () => client.execute(() => document.querySelector('audio').currentTime > 1.2), { timeout: 10000 });
  await client.waitUntil(async () => client.execute(() => document.querySelector('audio').currentTime < 0.9), { timeout: 10000, timeoutMsg: 'Loop did not return to its start' });
  await client.$('button[aria-label="Пауза"]').click();
  for (const rate of ['0.5', '1', '2']) {
    await client.$('.playback-options select').selectByAttribute('value', rate);
    const expectedRate = freshEvidence.provenance.clock_rate * Number(rate);
    await client.waitUntil(async () => Math.abs(await client.execute(() => document.querySelector('audio').playbackRate) - expectedRate) < 0.001, {
      timeout: 5000,
      timeoutMsg: `Playback rate did not settle at ${expectedRate}`,
    });
  }
  await client.$('.playback-options select').selectByAttribute('value', '1');
  await screenshot('imported');
  await navigate('Settings');
  await client.$('.provider select').selectByAttribute('value', 'mock');
  await navigate('Replay Workspace');
  await client.$('#coach-tab').click();
  await client.$('#coach-question').waitForDisplayed({ timeout: 30000 });
  assert.match(await client.$('.coach-dock .mode').getText(), /без реального ИИ/);
  await client.$('#coach-question').setValue('Почему я теряю accuracy?');
  await client.$('button=Спросить').click();
  await client.$('[aria-label="История диалога"]').waitForExist({ timeout: 30000 });
  assert.match(await client.$('[aria-label="История диалога"]').getText(), /accuracy/i);
  await client.$('#coach-question').setValue('Что проверить дальше?');
  await client.$('button=Спросить').click();
  await client.waitUntil(async () => (await client.$('[aria-label="История диалога"]').getText()).includes('Что проверить дальше?'), { timeout: 30000 });
  await client.$('button=Перегенерировать последний ответ').click();
  await client.waitUntil(async () => (await client.$('button=Перегенерировать последний ответ').isEnabled()), { timeout: 30000 });
  await screenshot('coach');
  await navigate('Replay Library');
  await client.$('h2=Библиотека реплеев').waitForDisplayed();
  const libraryEntry = 'section[aria-labelledby="replay-library-title"] tbody button.time-link';
  await client.$(libraryEntry).waitForDisplayed({ timeout: 30000 });
  const indexSection = await client.$('//section[contains(@class,"panel")][.//h2[normalize-space()="Найденные реплеи"]]');
  await indexSection.$('tbody input[type="checkbox"]').click();
  await client.$('button*=Импортировать выбранные').click();
  await client.waitUntil(async () => (await indexSection.getText()).includes('сохранено 1'), { timeout: 30000, timeoutMsg: 'Batch import did not complete successfully' });
  assert.equal(await analysisRuns(), 1, 'batch reimport must skip analysis');
  await screenshot('library');
  await client.$(libraryEntry).click();
  await client.$('#seek').waitForDisplayed({ timeout: 30000 });
  await client.waitUntil(async () => client.execute(() => document.querySelector('audio')?.readyState >= 1), { timeout: 30000 });
  assert.equal(await analysisRuns(), 1, 'same-process reopen must skip analysis');
  assert.deepEqual(await evidence(), freshEvidence);
  await client.deleteSession();
  client = await connect();
  await client.$('button[title="Replay Library"]').waitForDisplayed({ timeout: 30000 });
  assert.equal(await analysisRuns(), 0, 'analysis counter resets in a new process');
  await navigate('Replay Library');
  await client.$(libraryEntry).waitForDisplayed({ timeout: 30000 });
  assert.equal((await client.$$(libraryEntry)).length, 1, 'batch reimport must not duplicate a replay');
  started = performance.now();
  await client.$(libraryEntry).click();
  await client.$('#seek').waitForExist({ timeout: 30000 });
  const reopenMs = performance.now() - started;
  await client.waitUntil(async () => client.execute(() => document.querySelector('audio').readyState >= 1), { timeout: 30000, timeoutMsg: 'Indexed audio was not restored on reopen' });
  assert.equal(await analysisRuns(), 0, 'reopen after restart must skip analysis');
  assert.deepEqual(await evidence(), freshEvidence, 'local Coach evidence survives cache restoration');
  await client.$('button[aria-label="Воспроизвести"]').click();
  await client.waitUntil(async () => client.execute(() => document.querySelector('audio').currentTime > 0.1), { timeout: 10000 });
  await client.$('button[aria-label="Пауза"]').click();
  await client.$('#coach-tab').click();
  await client.$('#coach-question').waitForDisplayed({ timeout: 30000 });
  const threadSelector = await client.$('.coach-thread select');
  await client.waitUntil(async () => (await threadSelector.$$('option')).length > 1, { timeout: 30000 });
  const savedThread = (await threadSelector.$$('option'))[1];
  await threadSelector.selectByAttribute('value', await savedThread.getAttribute('value'));
  await client.waitUntil(async () => (await client.$('[aria-label="История диалога"]').getText()).includes('Что проверить дальше?'), { timeout: 30000 });
  if (!realReplay) {
    const recalculate = 'button=Пересчитать в osu!lazer';
    await navigate('Analytics');
    await client.$(recalculate).click();
    await client.waitUntil(async () => await analysisRuns() === 1, { timeout: 15000 });
    await client.$('button=Отменить импорт').click();
    await navigate('Replay Library');
    await client.$(libraryEntry).waitForDisplayed({ timeout: 15000 });
    await client.$(libraryEntry).click();
    await client.$('#seek').waitForExist({ timeout: 15000 });
    assert.equal(await analysisRuns(), 1, 'cancellation must preserve the cache');
    await navigate('Analytics');
    await client.$(recalculate).click();
    await client.waitUntil(async () => await analysisRuns() === 2, { timeout: 15000 });
    await client.$('#seek').waitForExist({ timeout: 135000 });
    assert.deepEqual(await evidence(), freshEvidence, 'forced reconstruction must reproduce evidence');
  }
  console.log(JSON.stringify({ realFixture: !!realReplay, startupMs, importMs, reopenMs, clockDifferenceMs, profile }, null, 2));
};
try {
  await run();
} catch (error) {
  if (client) console.error(await client.execute(() => ({origin:location.origin, state:document.readyState,
    canvas:!!document.querySelector('.playback canvas'), coach:!!document.querySelector('#coach-question'),
    loaded:performance.getEntriesByType('resource').filter(r=>/Coach|Analytics|Playfield|pixi|App.tsx/.test(r.name)).map(r=>[new URL(r.name).pathname,r.responseStatus,Math.round(r.duration)])})).catch(()=>null));
  if (client) await client.saveScreenshot(path.join(profile, 'failure.png')).catch(() => {});
  throw error;
} finally {
  if (client) await client.deleteSession().catch(() => {});
  bridge.kill();
  vite?.kill();
}
