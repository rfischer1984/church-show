// Regression checks for layout bounds and live-source tracking; no browser or dependencies needed.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const html = fs.readFileSync(path.join(__dirname, '../src/bin/present/web/workspace.html'), 'utf8');
const context = vm.createContext({});
vm.runInContext(html.slice(html.indexOf('const clampPanel ='), html.indexOf('function applyPanels()')), context);
const fit = (value, mode, width, height) => {
  context.input = { value, mode, width, height };
  return JSON.parse(vm.runInContext('JSON.stringify(clampPanels(input.value, input.mode, input.width, input.height))', context));
};
test('all panels remain usable when a saved large layout is reopened in a smaller window', () => {
  for (const mode of ['show', 'edit']) {
    const p = fit({ left: 700, right: 800, bottom: 900 }, mode, 960, 544);
    assert.ok(p.left >= 160 && p.right >= 250);
    assert.ok(960 - 36 - p.left - p.right >= (mode === 'edit' ? 300 : 280) - 1);
    assert.ok(p.bottom >= 120 && p.bottom <= 544 - 238);
  }
});
test('missing or malformed saved sizes restore sensible defaults', () => {
  const p = fit({ left: null, right: 'huge', bottom: null }, 'show', 1440, 844);
  assert.deepEqual(p, { left: 250, right: 380, bottom: 270 });
});
test('growing the app can keep the operator’s chosen sizes', () => {
  assert.deepEqual(fit({ left: 275, right: 480, bottom: 200 }, 'show', 1600, 1000), { left: 275, right: 480, bottom: 200 });
});
const liveContext = vm.createContext({
  S: { src: 'file:john', on_screens: [{ src: 'file:john', item: 0, screen: 'purple' }] },
  L: { op_playlists: [{ src: 'op:Sunday', items: [{ src: 'file:john' }] }] },
  screensList: () => [{ id: 'main', name: 'Main', color: '#4f8dff' }, { id: 'purple', name: 'Screen 2', color: '#a46bff' }],
  esc: (s) => s.replaceAll('&', '&amp;').replaceAll('"', '&quot;'),
});
vm.runInContext(html.slice(html.indexOf('function liveScreens('), html.indexOf('function markLive()')), liveContext);
const run = (s) => vm.runInContext(s, liveContext);
test('a presentation on an independent output gets a LIVE badge and its screen name', () => {
  assert.equal(run("liveSrc('file:john')"), true);
  const badge = run("liveBadge('file:john')");
  assert.match(badge, /class="liveflag"/);
  assert.match(badge, /Live on: Screen 2/);
  assert.equal(run("liveBadge('file:unrelated')"), '');
});
test('a presentation played inside a playlist is marked live too', () => {
  run("S.on_screens = [{ src: 'op:Sunday', item: 0, screen: 'main' }]");
  assert.equal(run("liveSrc('file:john')"), true);
  assert.match(run("liveBadge('file:john')"), /Live on: Main/);
});
test('routing the same slide to a different screen refreshes its live metadata', () => {
  const first = run('liveKey()');
  run("S.on_screens = [{ src: 'op:Sunday', item: 0, screen: 'purple' }]");
  assert.notEqual(run('liveKey()'), first);
  assert.match(run("liveBadge('file:john')"), /Live on: Screen 2/);
});
test('stopping output removes the LIVE badge', () => {
  run('S.on_screens = []');
  assert.equal(run("liveBadge('file:john')"), '');
});
const machineContext = vm.createContext({ PEER: { active: null, localOpen: true, open: new Set() }, closed: new Set(['network']) });
vm.runInContext(html.slice(html.indexOf('function toggleMachine('), html.indexOf('async function peerDo(')), machineContext);
test('only one machine is expanded and returning local collapses peers', () => {
  vm.runInContext("toggleMachine('remote-a'); toggleMachine('remote-b')", machineContext);
  assert.equal(vm.runInContext('PEER.active', machineContext), 'remote-b');
  assert.equal(vm.runInContext('PEER.localOpen', machineContext), false);
  assert.equal(vm.runInContext('PEER.open.has("remote-a")', machineContext), false);
  vm.runInContext('toggleMachine(null)', machineContext);
  assert.equal(vm.runInContext('PEER.active', machineContext), null);
  assert.equal(vm.runInContext('PEER.localOpen', machineContext), true);
  assert.equal(vm.runInContext('PEER.open.size', machineContext), 0);
});
test('late Scripture results cannot overwrite a newer reference', async () => {
  const pending = [], input = { value: 'John 3:16' };
  const ctx = vm.createContext({ BS: { bible: 'KJV', searchId: 0 }, clearTimeout() {}, $: () => input, enc: encodeURIComponent, bsRender() {}, api: () => new Promise((resolve) => pending.push(resolve)) });
  vm.runInContext(html.slice(html.indexOf('async function bsSearch()'), html.indexOf('scriptureAutocomplete($("bs-filter")')), ctx);
  const older = vm.runInContext('bsSearch()', ctx);
  input.value = 'John 3:16;Genesis 1:1';
  const newer = vm.runInContext('bsSearch()', ctx);
  pending[1]({ label: 'John 3:16; Genesis 1:1', rows: [['John',3,16,'For God'],['Genesis',1,1,'In the beginning']] }); await newer;
  pending[0]({ label: 'John 3:16', rows: [] }); await older;
  assert.equal(vm.runInContext('BS.result.label', ctx), 'John 3:16; Genesis 1:1');
});

function savingContext(overrides = {}) {
  const calls = [];
  const ctx = vm.createContext({
    calls,
    projectBusy:false, PROJECT:{}, ED:{doc:null},
    flushPresentation:async()=>calls.push('flush'), projectWorkspace:()=>({}),
    api:async(path)=>{ calls.push(path); return path === '/api/project' ? {dirty:true} : {name:'Saved.finn'}; },
    showProjectName:()=>{}, toast:()=>{}, refreshProject:async()=>({dirty:true}),
    chooseProjectSave:async()=> 'cancel', saveProject:async()=>false,
    ...overrides,
  });
  vm.runInContext(html.slice(html.indexOf('async function leaveProject()'),html.indexOf('async function openProject(')),ctx);
  return {ctx,calls};
}
test('cancelling a project switch preserves the current project', async()=>{
  const {ctx,calls} = savingContext();
  assert.equal(await vm.runInContext('leaveProject()',ctx),false);
  assert.deepEqual(calls,['flush','/api/project/workspace']);
});
test('failed or cancelled Save prevents switching projects', async()=>{
  const {ctx} = savingContext({chooseProjectSave:async()=> 'save'});
  assert.equal(await vm.runInContext('leaveProject()',ctx),false);
});
test('discarding permits switching only after edits reach working storage', async()=>{
  const {ctx,calls} = savingContext({chooseProjectSave:async()=> 'discard'});
  assert.equal(await vm.runInContext('leaveProject()',ctx),true);
  assert.equal(calls[0],'flush');
});
test('both embedded scripts parse successfully',()=>{
  for (const m of html.matchAll(/<script>([\s\S]*?)<\/script>/g)) new vm.Script(m[1]);
});

const updateContext = vm.createContext({});
vm.runInContext(html.slice(html.indexOf('function updButtons(u)'), html.indexOf('function renderUpdate(u)')), updateContext);
const offerButtons = live => JSON.parse(vm.runInContext(`JSON.stringify(updButtons({state:'available',live:${live}}))`, updateContext));
test('update offers both install times and a reminder while idle', () => {
  const buttons = offerButtons(false);
  assert.deepEqual(buttons.map(b => b[0]), ['Skip This Version', 'Remind me later', 'Install after I quit', 'Install and restart']);
  assert.equal(buttons.find(b => b[1] === 'quit')[3], undefined);
  assert.deepEqual(buttons.find(b => b[1] === 'now').slice(1), ['now', true, false]);
});
test('a live update offer keeps after-quit available and disables restart', () => {
  const buttons = offerButtons(true);
  assert.deepEqual(buttons.find(b => b[1] === 'quit').slice(1), ['quit', true]);
  assert.deepEqual(buttons.find(b => b[1] === 'now').slice(1), ['now', false, true]);
});

test('Remind me later permits the next daily offer without interrupting live screens', () => {
  const nodes = new Map();
  const element = id => {
    if (!nodes.has(id)) {
      const classes = new Set();
      nodes.set(id, {dataset:{},style:{},textContent:'',innerHTML:'',firstElementChild:{style:{}},
        classList:{contains:c=>classes.has(c),toggle:(c,on)=>on?classes.add(c):classes.delete(c)},
        querySelector:selector=>id==='b-update'?element('chip-span'):null,
        setAttribute(){},prepend(){}});
    }
    return nodes.get(id);
  };
  const c = vm.createContext({$:element,setTimeout(){},mb:n=>`${n} MB`,esc:s=>s,mdChangelog:()=>''});
  vm.runInContext('let updShown=false; const updDismissed={};',c);
  vm.runInContext(html.slice(html.indexOf('function updButtons(u)'),html.indexOf('const updDismissed = {};')),c);
  const render = (state,live=false) => vm.runInContext(`renderUpdate({state:'${state}',version:'0.40.3',current:'0.40.2',live:${live},size:10})`,c);
  render('available');assert.equal(element('upd').classList.contains('open'),true);
  vm.runInContext("updShown=false;updDismissed['available0.40.3']=true",c);
  render('available');assert.equal(element('upd').classList.contains('open'),false);
  render('idle');render('checking');render('available',true);
  assert.equal(element('upd').classList.contains('open'),false);
  render('available');assert.equal(element('upd').classList.contains('open'),true);
});
