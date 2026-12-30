const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const html = fs.readFileSync(path.join(__dirname, '../shell/worker.html'), 'utf8');
const main = fs.readFileSync(path.join(__dirname, '../shell/worker.js'), 'utf8');
const source = html.match(/<script>\s*([\s\S]*?)\s*<\/script>/)[1];

function fixture(developerToken) {
  const notifications = [], answers = [], actions = [], saved = [];
  let requestHandler, readyHandler, audioContexts = 0;
  const provider = {
    isPlaying: false, isAuthorized: false, storefrontId: 'in',
    nowPlayingItem: null,
    addEventListener() {},
    async authorize() { this.isAuthorized = true; return 'SYNTHETIC_TEST_USER_TOKEN'; },
    async play() { this.isPlaying = true; actions.push('play'); },
    async pause() { this.isPlaying = false; actions.push('pause'); },
    async setQueue(params) { actions.push(['queue', params]); },
  };
  const bridge = {
    getBootstrapConfig: async () => ({ developerToken, storefront: 'in' }),
    sendNotification(method, params) { notifications.push({method, params}); },
    sendRpcResponse(resp) { answers.push(resp); },
    onRpcRequest(handler) { requestHandler = handler; },
    saveAuthToken(token, sf) { saved.push({token,sf}); },
    clearAuthToken() {},
  };
  const context = {
    window: {
      amflWorkerBridge: bridge,
      MusicKit: { PlaybackBitrate: {HIGH: 1}, Events: {},
        async configure(cfg) { actions.push(['configure', cfg]); return provider; }
      },
      addEventListener(event, fn) { if(event === 'DOMContentLoaded') readyHandler = fn; },
      AudioContext: function () { audioContexts++; throw new Error('Audio graph must not start'); }
    },
    setInterval: () => 1, clearInterval: () => {},
  };
  vm.createContext(context);
  vm.runInContext(source, context);
  return { notifications, answers, actions, saved,
    get audioContexts() { return audioContexts; },
    async start() { readyHandler(); await new Promise(resolve=>setImmediate(resolve)); },
    async call(id, method, params = {}) { await requestHandler({id, method, params}); return answers.at(-1); }
  };
}
test('missing owner token fails closed without provider calls or audio graph', async () => {
  const f = fixture('');
  await f.start();
  assert.equal(f.actions.length, 0);
  assert.equal(f.audioContexts, 0);
  assert.match(f.notifications.find(x=>x.method==='event.error').params.message, /developer token/i);
});
test('official provider interface responds to explicit mock sign-in and playback controls', async () => {
  const f = fixture('SYNTHETIC_DEV_TOKEN');
  await f.start();
  assert.equal(f.actions[0][0], 'configure');
  assert.equal(f.notifications.find(x=>x.method==='event.ready').params.dsp_ready, false);
  assert.equal(f.audioContexts, 0);
  await f.call('a','auth.login');
  assert.deepEqual(f.saved,[{token:'SYNTHETIC_TEST_USER_TOKEN',sf:'in'}]);
  await f.call('b','playback.play');
  await f.call('c','playback.pause');
  assert.deepEqual(f.actions.slice(1), ['play','pause']);
  assert.equal(f.audioContexts, 0);
  const dsp = await f.call('d','dsp.apply_config',{enabled:true});
  assert.equal(dsp.result.applied, false);
  assert.equal(dsp.result.reason, 'provider_managed_audio');
});
test('no site token scraping, cookie extraction, CDM verification bypass or origin rewrite', () => {
  for (const pattern of [/music\.apple\.com\/us\/browse/, /cookies\.get/, /no-verify-widevine-cdm/,
    /onBeforeSendHeaders/, /onHeadersReceived/, /disable-site-isolation-trials/, /auth\.apply_token/]) {
    assert.doesNotMatch(main, pattern);
    assert.doesNotMatch(source, pattern);
  }
  assert.doesNotMatch(source,/createMediaElementSource|HTMLMediaElement\.prototype\.play/);
  assert.match(source,/music\.authorize\(\)/);
});
