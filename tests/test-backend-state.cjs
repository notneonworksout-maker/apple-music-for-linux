const test = require('node:test');
const assert = require('node:assert/strict');
const { BackendSnapshot } = require('../shell/backend-state');

test('late daemon reconnect replays readiness and latest state but never commands or tokens', () => {
  const state = new BackendSnapshot();
  state.record('event.backend_state', { state:'initializing' });
  state.record('event.ready', { authorized:true, storefront:'in', musicUserToken:'SECRET' });
  state.record('event.auth_changed', { authorized:false, musicUserToken:'SECRET' });
  state.record('event.track_state', { title:'First', status:'Playing' });
  state.record('event.track_state', { title:'Second', status:'Paused', token:'SECRET' });
  state.record('playback.play', { secret:'SECRET' });
  state.record('event.fft', { bars:[1,2] });
  const out = []; state.replay((method, params) => out.push({method,params}));
  assert.deepEqual(out.map(x=>x.method), ['event.ready','event.auth_changed','event.track_state']);
  assert.equal(out[1].params.authorized,false);
  assert.equal(out[2].params.title,'Second');
  assert.doesNotMatch(JSON.stringify(out), /SECRET|First|playback\.play/);
});
test('failed or replaced renderer invalidates ready and track state', () => {
  const state = new BackendSnapshot();
  state.record('event.ready', { authorized:true });
  state.record('event.track_state', { title:'old' });
  state.record('event.backend_state', {state:'failed',reason:'Renderer disconnected'});
  const out = []; state.replay((method,params)=>out.push({method,params}));
  assert.deepEqual(out,[{method:'event.backend_state',params:{state:'failed',reason:'Renderer disconnected'}}]);
  state.reset(); const empty=[]; state.replay(x=>empty.push(x)); assert.deepEqual(empty,[]);
});
