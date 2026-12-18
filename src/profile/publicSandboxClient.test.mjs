import test from 'node:test';
import assert from 'node:assert/strict';
import { publicSandboxController, rankDateTicks, describeFault, percent } from './publicSandboxClient.ts';

const rose = {id:9100000001,username:'Rose Circuit',avatar_key:'rose-circuit',country_code:'KZ',pp:4111,accuracy:97.125,
  global_rank:40123,country_rank:422,rank_history:[10,8,7],rank_history_end_ms:Date.UTC(2026,0,31),best:[],recent:[]};
const plain = (o={}) => ({source:'synthetic',scenario:'ok',connected:false,selected_id:null,lookup:null,...o});
const data = (status='refreshed',error=null) => plain({connected:true,selected_id:rose.id,
  lookup:{status,profile:rose,updated_at_ms:12500,error}});
test('mount reads status only; explicit connect sends no credentials, lookup sends trimmed nickname only', async()=>{
  const log=[];
  const ctl=publicSandboxController(async (cmd,arg)=>{
    log.push([cmd,arg]);
    return cmd.endsWith('lookup') ? data() : plain({connected:cmd.endsWith('connect')});
  });
  await ctl.run('status');await ctl.run('status'); await ctl.run('lookup','Rose Circuit');
  assert.equal(ctl.get().data.connected,false);
  await ctl.run('connect'); await ctl.run('lookup','  Rose Circuit ');
  assert.deepEqual(log,[['public_profile_status',undefined],['public_profile_connect',undefined],['public_profile_lookup',{username:'Rose Circuit'}]]);
  assert.equal(ctl.get().data.lookup.profile.username,'Rose Circuit');
});
test('a stale saved selection can reopen without transport or an error; old timestamp is retained', async()=>{
  const cmds=[]; const ctl=publicSandboxController(async (cmd)=>{cmds.push(cmd);return data('stale_cache');});
  await ctl.run('status');
  assert.deepEqual(cmds,['public_profile_status']);assert.equal(ctl.get().data.lookup.updated_at_ms,12500);
  assert.equal(ctl.get().data.lookup.status,'stale_cache');assert.equal(ctl.get().data.lookup.error,null);
});
test('rate limited cached selection keeps warning and blocks refresh until the local cooldown, never automatically retries', async()=>{
  let t=1000;let calls=0;
  const ctl=publicSandboxController(async ()=>{calls++;return calls===1 ? data('stale_cache',{kind:'rate_limited',retry_after_ms:30000}) : data();},()=>t);
  await ctl.run('status'); assert.equal(ctl.get().retryAt,31000);assert.equal(ctl.get().data.lookup.profile.id,rose.id);
  t=30999;await ctl.run('refresh');assert.equal(calls,1);
  t=31000;await ctl.run('refresh');assert.equal(calls,2);assert.equal(ctl.get().retryAt,0);
});
test('unknown lookup removes previous result; unexpected native error text and data are not displayed',async()=>{
  let k=0;
  const ctl=publicSandboxController(async ()=>{if(++k===1)return data();if(k===2)return plain({connected:true,selected_id:rose.id,lookup:{status:'error',profile:null,updated_at_ms:null,error:{kind:'not_found',retry_after_ms:null}}});throw Error('sensitive backend details');});
  await ctl.run('status');await ctl.run('lookup','nobody');assert.equal(ctl.get().data.lookup.profile,null);assert.equal(ctl.get().data.lookup.error.kind,'not_found');
  await ctl.run('lookup','other');assert.equal(ctl.get().data.lookup,null);assert.doesNotMatch(ctl.get().message,/sensitive/);
});
test('unknown source or nonmatching profile ID is rejected; disconnect or scenario change never searches',async()=>{
  const ctl=publicSandboxController(async()=>({...data(),source:'remote'}));await ctl.run('status');
  assert.equal(ctl.get().data,null);assert.ok(ctl.get().message);
  const mismatch=publicSandboxController(async()=>({...data(),selected_id:42}));
  await mismatch.run('status'); assert.equal(mismatch.get().data,null);
  const history=[];
  const sane=publicSandboxController(async(cmd,args)=>{
    history.push([cmd,args]);
    return cmd.endsWith('disconnect')?plain():data();
  });
  await sane.run('status');await sane.run('mock_scenario','unsupported');await sane.run('mock_scenario','server_error');
  await sane.run('disconnect');assert.deepEqual(history.map(x=>x[0]),['public_profile_status','public_profile_mock_scenario','public_profile_disconnect']);
  assert.deepEqual(history[1][1],{scenario:'server_error'});
});
test('rank labels use the observation UTC day, unknown days stay relative, and percent values are not multiplied by 100',()=>{
  const last=Date.UTC(2026,0,31,23,30);const labels=rankDateTicks(last,7);
  assert.deepEqual(labels.map(t=>t.x),[0,50,100]);assert.match(labels[0].label,/25/);assert.match(labels[2].label,/31/);
  assert.deepEqual(rankDateTicks(null,1),[{x:50,label:'День 1'}]);assert.deepEqual(rankDateTicks(last,0),[]);
  assert.equal(percent(0),'0,00 %');assert.equal(percent(98.74),'98,74 %'); assert.equal(percent(null),'—');
  const kinds=['unauthorized','forbidden','not_found','rate_limited','server','network'];assert.equal(new Set(kinds.map(describeFault)).size,kinds.length);
});
