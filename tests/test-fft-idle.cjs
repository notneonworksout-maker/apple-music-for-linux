const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

const html = fs.readFileSync(path.join(__dirname, '../shell/worker.html'), 'utf8');
const begin = html.indexOf('  function syncFftLoop()');
const end = html.indexOf('  // Provider-managed playback', begin);
assert.ok(begin >= 0 && end > begin);
// Exercise the exact installed worker function with synthetic state and clocks,
// without Electron, MusicKit, network, credentials or audio.
function fixture() {
  const timers = new Map();
  const events = [];
  let id = 0, starts = 0, stops = 0, samples = 0;
  const context = {
    dspState: { fft_enabled: true },
    music: { isPlaying: false }, analyser: {}, fftTimer: null,
    setInterval(cb, ms) {
      assert.equal(ms, 50); starts++;
      timers.set(id, cb);
      return id++;
    },
    clearInterval(key) { stops++; timers.delete(key); },
    emit(method, params) { events.push({ method, params }); },
    sampleFftBars(n) { samples++; return Array(n).fill(0.5); },
  };
  vm.createContext(context);
  vm.runInContext(html.slice(begin, end), context);
  return { context, timers, events,
    stats: () => ({ starts, stops, samples }),
    tick: () => { for (const cb of [...timers.values()]) cb(); },
    sync: () => vm.runInContext('syncFftLoop()', context)
  };
}

test('paused and uninitialized workers never schedule a high-frequency timer', () => {
  const f = fixture();
  for (let i = 0; i < 1200; i++) { f.sync(); f.tick(); }
  assert.deepEqual(f.stats(), { starts: 0, stops: 0, samples: 0 });
  f.context.music = null;
  f.sync(); assert.equal(f.timers.size, 0);
});

test('playing preserves 20Hz cadence, no duplicate timer even with ID zero', () => {
  const f = fixture();
  f.context.music.isPlaying = true;
  for (let i = 0; i < 100; i++) { f.sync(); f.tick(); }
  assert.deepEqual(f.stats(), { starts: 1, stops: 0, samples: 100 });
  assert.equal(f.events.length, 100);
  assert.equal(f.events[0].method, 'event.fft');
  assert.equal(f.events[0].params.bars.length, 24);
});

test('pause, disable, missing analyser, resume and missed-event fallback', () => {
  const f = fixture(); f.context.music.isPlaying = true; f.sync(); f.tick();
  f.context.music.isPlaying = false; f.sync();
  assert.equal(f.timers.size, 0);
  for (let i = 0; i < 1200; i++) f.tick();
  assert.equal(f.stats().samples, 1);
  f.context.music.isPlaying = true; f.sync(); f.tick();
  f.context.dspState.fft_enabled = false; f.sync(); assert.equal(f.timers.size, 0);
  f.context.dspState.fft_enabled = true; f.sync(); f.tick();
  f.context.analyser = null; f.tick(); assert.equal(f.timers.size, 0);
  f.context.analyser = {}; f.sync(); f.tick();
  assert.deepEqual(f.stats(), { starts: 4, stops: 3, samples: 4 });
});

test('production synchronization calls cover graph config, state events and existing heartbeat', () => {
  assert.match(html, /Object\.assign\(dspState, cfg\);\s+syncFftLoop\(\);/);
  assert.match(html, /function emitTrackState\(\) \{\s+syncFftLoop\(\);/);
  assert.match(html, /stateTimer = setInterval\(\(\) => \{[^]*?syncFftLoop\(\);/);
  assert.doesNotMatch(html, /startFftLoop/);
});
