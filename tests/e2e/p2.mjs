import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';


const libraryRows = 'section[aria-labelledby="replay-library-title"] tbody tr';
const firstChunk = 'Первый фрагмент.';
const lastChunk = ' Завершённый ответ.';
const timeout = 30_000;

function workingSet(app) {
  const script = [
    '$all = @(Get-CimInstance Win32_Process)',
    '$root = @($all | Where-Object ExecutablePath -eq $env:REPLAY_P2_APP)',
    'if ($root.Count -ne 1) { throw "Expected one test app process" }',
    '$tree = $root; $parents = $root.ProcessId',
    'while ($parents) { $children = @($all | Where-Object { $_.ParentProcessId -in $parents -and $_.ProcessId -notin $tree.ProcessId }); $tree += $children; $parents = $children.ProcessId }',
    '$tree | Group-Object Name | ForEach-Object { @{name=$_.Name; count=$_.Count; bytes=[long](($_.Group | Measure-Object WorkingSetSize -Sum).Sum)} } | ConvertTo-Json -Compress',
  ].join('\n');
  const groups = JSON.parse(execFileSync('powershell.exe', ['-NoProfile', '-Command', script], {
    env: { ...process.env, REPLAY_P2_APP: app }, encoding: 'utf8',
  }));
  return [groups].flat();
}

function frameTimes(client, interval) {
  return client.execute((ms) => new Promise(resolve => {
    const intervals = [];
    let start;
    let previous;
    const frame = (timestamp) => {
      start ??= timestamp;
      if (previous !== undefined) intervals.push(timestamp - previous);
      previous = timestamp;
      if (timestamp - start < ms) requestAnimationFrame(frame);
      else {
        intervals.sort((a, b) => a - b);
        const percentile = (p) => intervals[Math.ceil(p * intervals.length) - 1];
        resolve({ frames: intervals.length, p50Ms: percentile(.5), p95Ms: percentile(.95), maxMs: intervals.at(-1) });
      }
    };
    requestAnimationFrame(frame);
  }), interval);
}

async function timedOpen(client, selector, target) {
  return client.execute((css, text, limit) => new Promise((resolve, reject) => {
    const click = [...document.querySelectorAll(css)].find(button => button.closest('tr').textContent.includes(text));
    const started = performance.now();
    const previousCanvas = document.querySelector('.playfield canvas');
    click.click();
    const check = () => {
      const canvas = document.querySelector('.playfield canvas');
      const audio = document.querySelector('audio');
      if (canvas && canvas !== previousCanvas && audio.readyState >= 1 && document.querySelector('#seek')?.max > 0) {
        requestAnimationFrame(() => resolve({
          readyMs: performance.now() - started, audioSeconds: audio.duration, timelineSeconds: Number(document.querySelector('#seek').max),
        }));
      } else if (performance.now() - started > limit) {
        reject(new Error(document.querySelector('.workspace-page [role="alert"]')?.textContent || 'Canvas, audio metadata or timeline not ready'));
      } else requestAnimationFrame(check);
    };
    requestAnimationFrame(check);
  }), selector, target, 25_000);
}

async function coach(client, navigate, openOtherReplay) {
  const received = [];
  const server = createServer(async (req, res) => {
    try {
      assert.equal(req.method, 'POST');
      assert.equal(req.url, '/v1/chat/completions');
      const parts = [];
      for await (const part of req) parts.push(part);
      const body = JSON.parse(Buffer.concat(parts));
      assert.equal(body.stream, true);
      const input = JSON.parse(body.messages.at(-1).content);
      const record = { scope: input.evidence.scope.kind, closed: false, response: res };
      received.push(record);
      res.on('close', () => { record.closed = true; });
      res.writeHead(200, { 'Content-Type': 'text/event-stream' });
      const chunk = (text, finish) => 'data: ' + JSON.stringify({ choices: [{ index: 0, delta: { content: text }, finish_reason: finish }] }) + '\n\n';
      res.write(chunk(firstChunk));
      record.finish = () => res.end(chunk(lastChunk, 'stop') + 'data: [DONE]\n\n');
    } catch (error) {
      if (!res.headersSent) res.statusCode = 400;
      res.end();
      console.error(error);
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  try {
    await navigate('Settings');
    await client.$('.provider select').selectByAttribute('value', 'compatible');
    await client.$('.provider input[type="url"]').setValue('http://127.0.0.1:' + server.address().port + '/v1');
    await client.$('.provider input[list="models"]').setValue('p2-loopback');
    await navigate('Replay Workspace');
    await client.$('#coach-tab').click();
    await client.$('#coach-question').waitForDisplayed({ timeout });
    const question = client.$('#coach-question');
    const history = client.$('.coach-history');
    const send = async (count) => {
      await client.$('.coach-preview input[type="checkbox"]').click();
      await client.$('button=Отправить').click();
      await client.waitUntil(() => received.length === count, { timeout });
      await client.waitUntil(async () => {
        const card = client.$('.coach-card[aria-live="polite"]');
        return await card.isExisting() && (await card.getText()).includes(firstChunk);
      }, { timeout, timeoutMsg: 'SSE fragment did not render while the server was holding the stream open' });
      assert.equal(received.at(-1).response.writableEnded, false);
    };

    await question.setValue('P2 отмена и повтор потока');
    await client.$('.coach-compose button[type=submit]').click();
    await send(1);
    await client.$('button=Отмена').click();
    await client.waitUntil(() => received[0].closed, { timeout });
    assert.equal(await history.isExisting(), false);
    assert.equal(await client.$('.coach-card[aria-live="polite"]').isExisting(), false);
    await client.$('button=Повторить запрос').click();
    await send(2);
    assert.deepEqual(received.map(item => item.scope), ['map', 'map']);
    received[1].finish();
    await client.waitUntil(async () => await history.isExisting() && (await history.getText()).includes(lastChunk.trim()), { timeout });
    assert.equal((await client.$$('.coach-history article.coach-turn')).length, 1);

    await client.$('.coach-fields select:has(option[value=moment])').selectByAttribute('value', 'moment');
    await question.setValue('P2 смена реплея во время потока');
    await client.$('.coach-compose button[type=submit]').click();
    await send(3);
    assert.equal(received[2].scope, 'moment');
    await openOtherReplay();
    await client.waitUntil(() => received[2].closed, { timeout });
    assert.equal(await client.$('.coach-card[aria-live="polite"]').isExisting(), false);
    assert.equal(await client.$('.coach-history').isExisting(), false);
    console.log(JSON.stringify({ coach: { scopes: received.map(item => item.scope), partial: true, cancelled: true, retry: true, replayChange: true } }));
  } finally {
    server.closeAllConnections();
    server.close();
  }
}

export async function testP2({ client, navigate, app, screenshot, analysisRuns }) {
  const play = async () => {
    await client.$('button[aria-label="Воспроизвести"]').click();
    await client.waitUntil(() => client.execute(() => !document.querySelector('audio').paused), { timeout });
  };
  const pause = async () => { await client.$('button[aria-label="Пауза"]').click(); };
  const selectSkin = async (name) => {
    await navigate('Skins');
    const row = client.$('//article[contains(@class,"skin-row")][.//strong[text()="' + name + '"]]');
    await row.$('button=Активировать').click();
    await row.$('.tag').waitForDisplayed();
    await navigate('Replay Workspace');
    await client.$('.playfield[data-skin-status="loaded"] canvas').waitForDisplayed({ timeout });
    return client.execute(() => localStorage.getItem('active-skin'));
  };
  const renderedSkin = async (name, colour) => {
    const png = await screenshot(name);
    assert.ok(await client.execute(async (base64, [r, g, b]) => {
      const bytes = Uint8Array.from(atob(base64), char => char.charCodeAt(0));
      const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
      const ctx = canvas.getContext('2d');
      ctx.drawImage(bitmap, 0, 0);
      bitmap.close();
      const bounds = document.querySelector('.playfield canvas').getBoundingClientRect();
      const scale = canvas.width / innerWidth;
      const { data } = ctx.getImageData(bounds.x * scale, bounds.y * scale, bounds.width * scale, bounds.height * scale);
      for (let i = 0; i < data.length; i += 4) {
        if (Math.abs(data[i] - r) < 10 && Math.abs(data[i + 1] - g) < 10 && Math.abs(data[i + 2] - b) < 10) return true;
      }
      return false;
    }, png.toString('base64'), colour), 'Cursor colour missing from rendered playfield: ' + name);
  };
  const idleRam = workingSet(app);
  const runs = [];
  const findReplay = async (target, stored) => {
    await navigate('Replay Library');
    const button = stored ? 'contains(@class,"time-link")' : 'normalize-space()="Открыть"';
    await client.$('//tr[td[contains(.,"' + target + '")]]//button[' + button + ']').waitForDisplayed({ timeout });
  };
  for (const [label, player, seconds] of [['long', 'P2-Long-00', 600], ['stress', 'P2-Stress-00', 1800]]) {
    await findReplay(player, false);
    const cold = await timedOpen(client, 'tbody button.secondary', player);
    assert.ok(cold.timelineSeconds >= seconds - 1 && cold.audioSeconds >= seconds);
    const coldRam = workingSet(app);
    await play();
    if (label === 'long') {
      const before = await client.execute(() => {
        const audio = document.querySelector('audio');
        return { time: audio.currentTime, src: audio.currentSrc };
      });
      const a = await selectSkin('P2 Skin A');
      await renderedSkin('p2-skin-a', [255, 0, 255]);
      const b = await selectSkin('P2 Skin B');
      await renderedSkin('p2-skin-b', [0, 255, 150]);
      assert.ok(a && b && a !== b);
      const after = await client.execute(() => {
        const audio = document.querySelector('audio');
        return { time: audio.currentTime, src: audio.currentSrc, paused: audio.paused };
      });
      assert.equal(after.src, before.src);
      assert.equal(after.paused, false);
      assert.ok(after.time > before.time);
      console.log(JSON.stringify({ skin: { playedThrough: true, beforeSeconds: before.time, afterSeconds: after.time } }));
    }
    const playFrames = await frameTimes(client, 3000);
    await pause();
    const seek = await client.execute((percent) => {
      const scrubber = document.querySelector('#seek');
      const time = Number(scrubber.max) * percent;
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(scrubber, String(time));
      scrubber.dispatchEvent(new Event('input', { bubbles: true }));
      return time;
    }, .95);
    await client.waitUntil(() => client.execute(t => Math.abs(document.querySelector('audio').currentTime - t) < .1, seek), { timeout });
    await play();
    const tailFrames = await frameTimes(client, 3000);
    await pause();
    const selector = libraryRows + ' button.time-link';
    const counts = await analysisRuns();
    const warm = [];
    for (let round = 0; round < 6; round++) {
      await findReplay(player, true);
      const result = await timedOpen(client, selector, player);
      assert.equal(result.timelineSeconds, cold.timelineSeconds);
      if (round > 0) warm.push(result.readyMs);
    }
    assert.equal(await analysisRuns(), counts);
    const warmRam = workingSet(app);
    const ipc = await client.execute(async (player) => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      const rows = await invoke('library_list');
      const replay = rows.find(row => row.player === player);
      if (!replay) throw new Error('Replay not found for IPC measurement');
      const args = { id: replay.id };
      const measure = async () => {
        const started = performance.now();
        const result = await invoke('library_open', args);
        return { ms: performance.now() - started, result };
      };
      await measure(); // warmup
      const timesMs = [];
      let result;
      for (let round = 0; round < 5; round++) {
        const sample = await measure();
        timesMs.push(sample.ms);
        result = sample.result;
      }
      const bytes = value => new TextEncoder().encode(JSON.stringify(value)).length;
      return { timesMs, argsJsonBytes: bytes(args), resultJsonBytes: bytes(result), frames: result.frames.length, objects: result.objects.length };
    }, player);
    assert.equal(await analysisRuns(), counts);
    runs.push({ label, cold, warmReadyMs: warm, playFrames, tailFrames, coldRam, warmRam, ipc });

  }
  console.log(JSON.stringify({ performance: { idleRam, runs } }, null, 2));

  await coach(client, navigate, async () => {
    await navigate('Replay Library');
    const other = client.$('//tr[td[contains(.,"P2-Long-00")]]//button[contains(@class, "time-link")]');
    await other.click();
    await client.$('#seek').waitForDisplayed({ timeout });
  });

  await navigate('Replay Library');
  const index = client.$('//section[contains(@class,"panel")][.//h2[normalize-space()="Найденные реплеи"]]');
  await client.waitUntil(async () => (await index.$$('tbody input[type="checkbox"]')).length === 13, { timeout });
  const marked = await client.execute(() => {
    const heading = [...document.querySelectorAll('h2')].find(item => item.textContent === 'Найденные реплеи');
    const rows = [...heading.closest('section').querySelectorAll('tbody tr')].filter(row => /P2-Stress-(?!00)\d\d/.test(row.textContent));
    rows.forEach(row => row.querySelector('input').click());
    return rows.length;
  });
  assert.equal(marked, 11);
  const countLibrary = () => client.execute(async () => (await window.__TAURI_INTERNALS__.invoke('library_list')).length);
  const before = await countLibrary();
  await client.$('button*=Импортировать выбранные').click();
  await client.waitUntil(async () => /сохранено [1-9]/.test(await index.getText()), { timeout });
  await client.$('button=Отменить импорт').click();
  await client.waitUntil(async () => (await index.getText()).includes('· отменено'), { timeout });
  const saved = Number((await index.getText()).match(/сохранено (\d+)/)[1]);
  assert.ok(saved > 0 && saved < marked);
  assert.equal(await countLibrary(), before + saved);
  assert.match(await index.getText(), /ошибок 0/);
  console.log(JSON.stringify({ batch: { selected: marked, committed: saved, cancelled: true } }));
}
