const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const html = fs.readFileSync(path.join(__dirname, '../src/bin/present/web/stage.html'), 'utf8');
const script = html.match(/<script>([\s\S]*?)<\/script>/)[1];
const slide = (text, notes='') => ({ text, notes, item:0, group:'Verses', uuid:'same-slide' });
const state = (version, slides_version, title='Presentation') => ({ version, slides_version, title, items:[title], item:0, index:0, shown:0, slide_cleared:false, black:false, stage_message:null, nostage_items:[] });
async function run(states, lists, statuses=[]) {
  const elements = new Map();
  const element = (id) => {
    if (!elements.has(id)) elements.set(id,{ textContent:'',style:{},clientHeight:500,clientWidth:900,scrollHeight:20,scrollWidth:30,querySelector:()=>element(id+'-p') });
    return elements.get(id);
  };
  const stop = new Error('finished test'); let current=0, reads=0;
  const ctx=vm.createContext({ Date,performance:{now:()=>1000},setInterval(){},window:{addEventListener(){}},document:{getElementById:element},setTimeout(resolve,delay){if(delay===100) resolve();else throw stop;},fetch:async(url)=>{
    if (url.startsWith('/api/state')) {
      if(current>=states.length) throw stop;
      return {ok:true,status:200,json:async()=>states[current++]};
    }
    assert.ok(url.startsWith('/api/slides'));
    const i=Math.max(current-1,0); reads++;
    const status=statuses[i]||200;
    return {ok:status===200,status,json:async()=>lists[i]};
  }});
  vm.runInContext(script.replace(/loop\(\);\s*$/, 'globalThis.result=loop();'),ctx);
  await ctx.result.catch(e=>{assert.equal(e,stop);});
  return { text:element('cur-p').textContent,notes:element('notes').textContent,next:element('next-p').textContent,reads };
}
test('stage refreshes after switching presentations with the same slide count',async()=>{
  const r=await run([state(1,1,'John'),state(2,2,'Genesis')],[[slide('For God')],[slide('In the beginning','New notes')]]);
  assert.equal(r.text,'In the beginning');assert.equal(r.notes,'New notes');
});
test('stage refreshes edited words and notes without changing presentation or slide',async()=>{
  const r=await run([state(1,1),state(2,2)],[[slide('Before','Old notes')],[slide('After','Edited notes')]]);
  assert.equal(r.text,'After');assert.equal(r.notes,'Edited notes');
});
test('timing-only state updates reuse the slide list',async()=>{
  const r=await run([state(1,1),state(2,1),state(3,1)],[[slide('Same')],[slide('Same')],[slide('Same')]]);
  assert.equal(r.text,'Same');assert.equal(r.reads,1);
});

test('a list changed between requests is retried with its matching state',async()=>{
  const r=await run([state(1,1),state(2,2),state(3,3)],[[slide('Before')],[],[slide('Latest')]], [200,409,200]);
  assert.equal(r.text,'Latest');
});

test('clearing the slide list on project reset clears Stage NEXT',async()=>{
  const r=await run([state(1,1),{...state(2,2),shown:null}],[[slide('Current'),slide('Old next')],[]]);
  assert.equal(r.text,'');assert.equal(r.next,'');assert.equal(r.notes,'');
});
