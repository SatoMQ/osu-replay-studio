import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { setTimeout as delay } from 'node:timers/promises';

export async function visualReview({client, navigate, screenshot, profile, importMs,fixtures,selectFile,restart,analysisRuns}) {
  console.log(JSON.stringify({profile, importMs}));
  const geometry = () => client.execute(() => ({width:innerWidth,height:innerHeight,dpr:devicePixelRatio,
    field:document.querySelector('.playfield').getBoundingClientRect().width,
    overflow:document.documentElement.scrollWidth-innerWidth}));
  const seek = async ms => {
    await client.execute(value => {
      const input = document.querySelector('#seek');
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input, String(value/1000));
      input.dispatchEvent(new Event('input',{bubbles:true}));
    },ms);
    await check(ms);
  };
  const check = async (ms, index) => client.waitUntil(() => client.execute((ms,index) => {
    const a = document.querySelector('audio');
    return a.paused && Math.abs(a.currentTime*1000-ms)<2 && (index == null || document.querySelector('.playback').dataset.selected===String(index));
  }, ms, index), {timeout:4000,timeoutMsg:`Expected paused at ${ms}, root ${index}`}).catch(async error => {
    console.log('actual', await client.execute(()=>[document.querySelector('audio').currentTime, document.querySelector('.playback').dataset.selected]));
    throw error;
  });
  await client.waitUntil(()=>client.execute(()=>document.querySelector('audio').readyState>=1));
  await seek(10674);
  await navigate('AI Coach');
  const ask = async (question) => {
    await client.$('.coach-workspace > .coach-fields select:has(option[value="moment"])').selectByAttribute('value','moment');
    await client.$('#coach-question').setValue(question);
    await client.$('button=Спросить').click();
    await client.waitUntil(()=>client.execute(q=>[...document.querySelectorAll('.coach-question')].at(-1)?.textContent===q,question));
  };
  await ask('Почему я прожал стрим на сотки?');
  const viewport = await geometry();
  console.log('viewport',viewport);
  assert.equal(viewport.overflow, 0);
  await screenshot('stream');
  if(process.env.VISUAL_SCENE?.startsWith('layout')) {
    for(const [width,height] of [[1200,800],[1366,768],[1920,1080],[2560,1440]]) {
      await client.setWindowSize(width,height);
      await client.execute(()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done(true)))));
      const metrics=await geometry();
      const visible=await client.execute(()=>{
        const panel=document.querySelector('#replay-sidebar').getBoundingClientRect();
        const first=document.querySelector('[data-series=b] button').getBoundingClientRect();
        return first.top>=panel.top && first.bottom<=panel.bottom;
      });
      console.log('layout', width,height,metrics,visible);
      await screenshot(`layout-${width}`);
      assert.equal(metrics.overflow,0);
      assert.ok(visible,'first note of the analogue should be available above the fold');
    }
    const perf=await client.execute(()=>new Promise(done=>{
      const times=[];
      const nodes=document.querySelectorAll('[data-series=a] button');
      function next(){
        const button=nodes[times.length%nodes.length];
        const start=performance.now();button.click();
        requestAnimationFrame(()=>{
          if(button.getAttribute('aria-pressed')!=='true'||document.querySelector('.playback').dataset.selected!==button.dataset.root) return done(null);
          times.push(performance.now()-start);
          if(times.length===100) done(times.sort((a,b)=>a-b)[94]); else next();
        });
      }
      next();
    }));
    assert.ok(perf!=null);console.log('100 selections p95 ms',perf);
    return;
  }
  if (process.env.VISUAL_SCENE?.startsWith('pair')) {
    await client.$('button=Сравнить попытки').click();
    await client.$('.attempt-picker [role=status]').waitForDisplayed();
    assert.match(await client.$('.attempt-picker').getText(),/профил/);
    await selectFile('[data-testid="replay-file"]',path.join(fixtures,'second.osr'));
    await client.waitUntil(async()=>await analysisRuns()===2,{timeout:30000});
    await client.waitUntil(()=>client.execute(async()=> (await window.__TAURI_INTERNALS__.invoke('library_list')).length===2),{timeout:90000});
    await selectFile('[data-testid="replay-file"]',path.join(fixtures,'different.osr'));
    await client.waitUntil(()=>client.execute(async()=> (await window.__TAURI_INTERNALS__.invoke('library_list')).length===3),{timeout:90000});
    await client.execute(async()=>{
      const api=window.__TAURI_INTERNALS__.invoke;
      await api('library_set_profile',{name:'VisualTester'});
      for(const row of await api('library_list')) await api('library_link',{id:row.id,linked:true});
    });
    const reopen=async()=>{
      await navigate('Replay Library');
      const entry='section[aria-labelledby="replay-library-title"] tbody button.time-link';
      await client.waitUntil(async()=> (await client.$$(entry)).length===3);
      await (await client.$$(entry))[2].click();
      await client.waitUntil(()=>client.execute(()=>document.querySelector('#seek') && document.querySelector('audio').readyState>=1));
      await navigate('AI Coach');
      const threads=await client.$('.coach-thread select');
      await client.waitUntil(async () => (await threads.$$('option')).length > 1);
      await threads.selectByAttribute('value', await (await threads.$$('option'))[1].getAttribute('value'));
      await client.$('button=Сравнить попытки').waitForDisplayed();
    };
    await reopen();
    await client.$('button=Повторить участок').click();
    await client.$('[data-series=a] [data-root="20"]').click();
    await check(10397,20);
    const compare=async(negative=false)=>{
      await client.$('button=Сравнить попытки').click();
      await client.$('button=Проверить совет').waitForDisplayed();
      if(negative){
        const selector=await client.$('.attempt-picker select');
        await selector.selectByIndex(1);
        await client.$('button=Проверить совет').click();
        await client.$('.attempt-picker [role=status]').waitForDisplayed();
        assert.match(await client.$('.attempt-picker').getText(),/Версии клиента lazer отличаются/);
        assert.equal(await client.$('.attempt-result').isExisting(),false);
        await check(10397,20);
        console.log('different client build rejected, A retained');
        await selector.selectByIndex(0);
        const id=await selector.getValue();
        const cacheCount = remove => Number(execFileSync(process.env.E2E_VISUAL_PYTHON,['-c',`
import sys,sqlite3
with sqlite3.connect(sys.argv[1]) as db:
    assert db.execute('select count(*) from replays where player="VisualTester"').fetchone()[0]==3
    if sys.argv[3]=='true':
        assert db.execute('delete from analysis_cache where replay_id=?',(sys.argv[2],)).rowcount==1
    print(db.execute('select count(*) from analysis_cache where replay_id=?',(sys.argv[2],)).fetchone()[0])
`,path.join(profile,'app-data','replay-library.sqlite3'),id,String(remove)]));
        assert.equal(cacheCount(true),0);
        await client.$('button=Проверить совет').click();
        await client.waitUntil(async()=>await analysisRuns()===4,{interval:30});
        await client.$('button=Отменить сравнение').click();
        await client.$('button=Проверить совет').waitForDisplayed();
        assert.match(await client.$('.attempt-picker').getText(),/Сравнение отменено/);
        await check(10397,20);
        assert.equal(cacheCount(false),0);
        assert.equal(await client.$('.attempt-result').isExisting(),false);
        console.log('cancel during cache miss, A retained, retrying');
      }
      await client.$('button=Проверить совет').click();
      await client.$('.attempt-result').waitForDisplayed({timeout:20000});
      const result=await client.$('.attempt-result').getText();
      console.log('pair result',result);
      assert.match(result,/4 из 4/);
      assert.match(result,/недостаточно/);
    };
    await compare(true);
    await check(10397,20);
    assert.equal(await analysisRuns(),5);
    const second='[data-series=attempt] [data-root="22"]';
    await client.$(second).scrollIntoView({block:'center'});
    await screenshot('pair');
    await client.$(second).click();
    await client.waitUntil(async()=>await analysisRuns()===6,{timeout:25000});
    await client.$('button=К первой попытке').waitForDisplayed({timeout:30000});
    await check(10540,22);
    await client.$('button=К первой попытке').click();
    await check(10397,20);
    assert.deepEqual(await client.execute(()=>[...document.querySelectorAll('.playback-options input')].map(el=>el.type==='checkbox'?el.checked:el.valueAsNumber)),[true,9.897,11.395]);
    client=await restart();
    await reopen();
    await compare();
    assert.equal(await analysisRuns(),0);
    console.log('pair + restart passed');
    return;
  }
  if (process.env.VISUAL_RECORD) {
    await seek(9600);
    await client.execute(()=>{
      const toggle = document.querySelector('.controls button');
      toggle.click();
      const repeat = () => {
        const audio = document.querySelector('audio');
        if (audio.currentTime > 15.9) {
          const input = document.querySelector('#seek');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'9.6');
          input.dispatchEvent(new Event('input',{bubbles:true}));
        }
        requestAnimationFrame(repeat);
      };
      requestAnimationFrame(repeat);
    });
    await delay(90000);
    return;
  }
  if(process.env.VISUAL_SCENE==='before') return;
  const first = await client.$('[data-series=a] [data-root="20"]');
  await first.click();
  await check(10397,20);
  await client.$('button=Повторить участок').click();
  await check(9897);
  await first.click();
  await check(10397,20);
  const analogue=await client.$('[data-series=b] [data-root="36"]');
  await client.execute(el=>el.focus(),analogue);
  await client.keys('Enter');
  await check(14947,36);
  await client.$('[data-series=b] [data-root="37"]').click();
  await check(15019,37);
  await analogue.click();
  await check(14947,36);
  await client.$('button=Повторить участок').click();
  const repeatB = await client.execute(() => [...document.querySelectorAll('.playback-options input[type=number]')].map(el => el.valueAsNumber));
  console.log('repeat B',repeatB);
  await client.$('button=Назад к А').click();
  await check(10397,20);
  assert.deepEqual(await client.execute(() => [...document.querySelectorAll('.playback-options input')].map(el => el.type==='checkbox' ? el.checked : el.valueAsNumber)), [true,9.897,11.395]);
  await client.$('button=Повторить участок').click();
  await check(9897);
  await client.$('button=К измерениям').click();
  await client.$('#replay-sidebar > div:not(.coach-dock) > .visual-evidence').waitForDisplayed();
  await screenshot('analytics');
  await seek(8558);
  await client.$('button=Спросить об этом моменте').click();
  await seek(15600);
  await client.$('#coach-question').setValue('Почему я промахнулся?');
  await client.$('button=Спросить').click();
  await client.waitUntil(()=>client.execute(()=>document.querySelectorAll('.coach-question').length===2));
  const focus=await client.execute(()=>[...document.querySelectorAll('.coach-exchange > summary')].at(-1).textContent);
  console.log('pinned focus',focus);
  assert.deepEqual(repeatB,[14.447,15.945]);
  assert.match(focus,/0:03\.558–0:13\.558/);
  for(const [name,ms] of [['Начало',8442],['Нажатие',8425],['Засчитан промах',8558],['Хвост',8706]]) {
    const latest = (await client.$$('.coach-turn')).at(-1);
    await latest.$(`button*=${name}`).click();
    await check(ms,17);
    if(ms===8558) await screenshot('slider');
  }
  await navigate('Analytics');
  await client.$('button=Спросить об этом моменте').click();
  await seek(15600);
  await client.$('#coach-question').setValue('Что видно на слайдере?');
  await client.$('button=Спросить').click();
  await client.waitUntil(()=>client.execute(()=>document.querySelectorAll('.coach-question').length===3));
  assert.equal(await client.execute(()=>[...document.querySelectorAll('.coach-exchange > summary strong')].at(-1).textContent), 'Выбранный объект · #18');
  await client.$('button=Новый диалог').click();
  // Only damage a synthetic turn inside this runner's fresh, isolated profile.
  execFileSync(process.env.E2E_VISUAL_PYTHON, ['-c', `
import sys, sqlite3, json
with sqlite3.connect(sys.argv[1]) as db:
    rows = db.execute('SELECT id,payload FROM turns ORDER BY id').fetchall()
    assert len(rows) == 3
    key, raw = rows[-1]
    turn = json.loads(raw)
    assert turn['question'] == 'Что видно на слайдере?'
    del turn['report']['context']
    turn['markdown'] = 'Текст из архива'
    db.execute('UPDATE turns SET payload=? WHERE id=?', (json.dumps(turn), key))
`,path.join(profile,'app-data','coach-chat.sqlite3')]);
  const threads=await client.$('.coach-thread select');
  await client.waitUntil(async () => (await threads.$$('option')).length > 1);
  await threads.selectByAttribute('value', await (await threads.$$('option'))[1].getAttribute('value'));
  await client.waitUntil(()=>client.execute(()=>document.querySelectorAll('.coach-question').length===3));
  assert.match(await client.$('.coach-history').getText(),/Текст из архива/);
  const stored = (await client.$$('.coach-turn'))[1];
  await stored.$('.coach-exchange > summary').click();
  await stored.$('button*=Хвост').click();
  await check(8706,17);
  const stream = (await client.$$('.coach-turn'))[0];
  await stream.$('.coach-exchange > summary').click();
  await stream.$('[data-series=b] [data-root="36"]').click();
  await check(14947,36);
  await stream.$('button=Назад к А').click();
  await check(10397,20);
  await delayedAnswers(client, navigate, seek, check);
  console.log('visual review passed');
}

async function delayedAnswers(client, navigate, seek, check) {
  const requests = [];
  const server = createServer(async (req,res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const input = JSON.parse(JSON.parse(Buffer.concat(chunks)).messages.at(-1).content);
    requests.push({res, scope:input.evidence.scope.kind});
  });
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  try {
    await navigate('Settings');
    await client.$('.provider select').selectByAttribute('value','compatible');
    await client.$('.provider input[type=url]').setValue(`http://127.0.0.1:${server.address().port}/v1`);
    await client.$('.provider input[list=models]').setValue('visual-loopback');
    await navigate('AI Coach');
    await client.$('.coach-fields select:has(option[value=moment])').selectByAttribute('value','moment');
    for (const outcome of ['success','error','cancel']) {
      await seek(10674);
      await client.$('#coach-question').setValue('Почему я прожал стрим на сотки?');
      await client.$('button=Подготовить контекст').click();
      await client.$('.coach-preview input[type=checkbox]').waitForDisplayed();
      await client.$('.coach-preview input[type=checkbox]').click();
      const count = requests.length;
      await client.$('button=Отправить').click();
      await client.waitUntil(()=>requests.length===count+1);
      const {res,scope} = requests.at(-1);
      assert.equal(scope,'moment');
      await navigate('Analytics');
      const ask = await client.$('button=Спросить об этом моменте');
      assert.equal(await ask.isEnabled(),false);
      await client.$('#replay-sidebar > div:not(.coach-dock) [data-series=a] [data-root="20"]').click();
      await check(10397,20);
      await navigate('AI Coach');
      assert.equal(res.destroyed,false);
      if (outcome==='success') {
        const content = 'Сравните пример.\n<refs>{"version":1,"visuals":["analogue"]}</refs>';
        res.end(JSON.stringify({choices:[{message:{content},finish_reason:'stop'}]}));
        await client.$('.coach-turn [data-series=b]').waitForDisplayed();
        assert.equal(await client.$('.coach-turn [data-series=a]').isExisting(),false);
        await client.$('.coach-turn .visual-evidence > .coach-actions button.secondary').click();
        await check(14447);
      } else if (outcome==='error') {
        res.writeHead(500).end();
        await client.$('.coach-workspace [role=alert]').waitForDisplayed();
      } else {
        await client.$('button=Отмена').click();
        await client.waitUntil(()=>res.destroyed);
        assert.match(await client.$('.coach-workspace [role=status]').getText(), /отменён/);
      }
      await navigate('Analytics');
      await client.waitUntil(()=>ask.isEnabled());
      await navigate('AI Coach');
      assert.equal((await client.$$('.coach-turn')).length,1);
      console.log('loopback navigation',outcome);
    }
  } finally {
    server.close();
    server.closeAllConnections();
  }
}
