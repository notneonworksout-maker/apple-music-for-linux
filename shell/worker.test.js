const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const html = fs.readFileSync(__dirname + '/worker.html', 'utf8');
const script = html.split('<script>')[1].split('</script>')[0];

function start() {
  const events = [], responses = new Map(), ramps = [], saved = [];
  let request, boot, id = 0;
  const music = {
    currentPlaybackDuration: 120, currentPlaybackTime: 118, isPlaying: true,
    shuffleMode: 0, repeatMode: 0, storefrontId: 'gb',
    addEventListener() {},
    seekToTime(t) { this.currentPlaybackTime = t; },
    pause() { this.isPlaying = false; },
  };
  function node() {
    return {
      connect() {}, disconnect() {}, frequency: {}, Q: {}, threshold: {}, knee: {},
      ratio: {}, attack: {}, release: {},
      gain: { setTargetAtTime() {}, cancelScheduledValues() {}, setValueAtTime() {},
        linearRampToValueAtTime(value) { ramps.push(value); } },
    };
  }
  const window = {
    addEventListener(_, cb) { boot = cb; },
    MusicKit: { PlaybackStates: { playing: 2 }, PlaybackBitrate: { HIGH: 256 },
      configure: async () => music },
    AudioContext: function () {
      return { sampleRate: 48000, currentTime: 0, createGain: node,
        createBiquadFilter: node, createDynamicsCompressor: node, createConvolver: node,
        createAnalyser: node, createBuffer: (_, n) => ({ getChannelData: () => new Float32Array(n) }) };
    },
    amflWorkerBridge: {
      onRpcRequest(cb) { request = cb; },
      sendNotification(method, params) { events.push({ method, params }); },
      sendRpcResponse(response) { responses.set(response.id, response); },
      getBootstrapConfig: async () => ({ developerToken: 'test' }),
      saveAuthToken(token, region) { saved.push([token, region]); },
    },
  };
  vm.runInNewContext(script, { window, document: {}, HTMLMediaElement: class {},
    MutationObserver: class { observe() {} }, setInterval() {}, clearInterval() {} });
  boot();
  async function call(method, params = {}) {
    const key = ++id;
    await request({ id: key, method, params });
    const response = responses.get(key);
    if (response.error) throw new Error(response.error.message);
    return response.result;
  }
  return { music, call, events, ramps, saved };
}

test('commands during bootstrap wait for MusicKit and publish shuffle and repeat', async () => {
  const { call, events } = start();
  for (const expected of [true, false]) {
    assert.equal((await call('playback.toggle_shuffle')).shuffle, expected);
    assert.equal(events.at(-1).params.shuffle, expected);
  }
  for (const expected of ['all', 'one', 'none']) {
    assert.equal((await call('playback.cycle_repeat')).repeat, expected);
    assert.equal(events.at(-1).params.repeat, expected);
  }
});

test('concurrent logins share one authorization and preserve storefront', async () => {
  const { call, music, saved } = start();
  let opens = 0;
  music.authorize = async () => {
    opens++;
    await new Promise(resolve => setImmediate(resolve));
    music.isAuthorized = true;
    return 'test-user';
  };
  const results = await Promise.all([call('auth.login'), call('auth.login')]);
  assert.equal(opens, 1);
  assert.ok(results.every(r => r.authorized && r.storefront === 'gb'));
  assert.deepEqual(saved, [['test-user', 'gb']]);
});

test('cancelled sign-in can be retried', async () => {
  const { call, music, saved } = start();
  music.authorize = async () => { throw new Error('Cancelled'); };
  await assert.rejects(call('auth.login'), /Cancelled/);
  assert.equal(saved.length, 0);
  music.authorize = async () => { music.isAuthorized = true; return 'test'; };
  assert.equal((await call('auth.login')).authorized, true);
});

test('seeking clamps to track bounds and rejects malformed positions', async () => {
  const { call } = start();
  const seek = position_secs => call('playback.seek', { position_secs });
  assert.equal((await seek(-5)).position_secs, 0);
  assert.equal((await seek(130)).position_secs, 120);
  await assert.rejects(seek('bad'), /Invalid seek/);
});

for (const action of ['pause', 'seek', 'disable', 'next track']) {
  test('fade restores gain on ' + action + ' without scheduling a skip', async () => {
    const { call, music, ramps } = start();
    await call('auth.status');
    await call('dsp.apply_config', { crossfade_secs: 5 });
    assert.equal(ramps.at(-1), 0.05);
    if (action === 'pause') await call('playback.pause');
    if (action === 'seek') await call('playback.seek', { position_secs: 10 });
    if (action === 'disable') await call('dsp.apply_config', { enabled: false });
    if (action === 'next track') {
      music.currentPlaybackTime = 0;
      await call('playback.toggle_shuffle');
    }
    assert.equal(ramps.at(-1), 1);
  });
}

test('relative seeks use the live position and advance only beyond the end', async () => {
  const { call, music } = start();
  let skips = 0;
  music.skipToNextItem = async () => { skips++; };
  const seek = offset_secs => call('playback.seek_relative', { offset_secs });
  assert.equal((await seek(-10)).position_secs, 108);
  assert.equal((await seek(-200)).position_secs, 0);
  assert.equal((await seek(120)).position_secs, 120);
  assert.equal(skips, 0);
  await seek(1);
  assert.equal(skips, 1);
});
