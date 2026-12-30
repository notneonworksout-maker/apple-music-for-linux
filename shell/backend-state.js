'use strict';

// Only latest state snapshots, never commands, credentials or arbitrary
// renderer payloads. Reconnects may occur after a renderer already initialized.
class BackendSnapshot {
  constructor() { this.reset(); }
  reset() {
    this.lifecycle = null;
    this.auth = null;
    this.track = null;
  }
  record(method, params = {}) {
    if (!params || typeof params !== 'object') return;
    if (method === 'event.backend_state' &&
        ['initializing', 'failed'].includes(params.state)) {
      this.reset();
      this.lifecycle = { method, params: {
        state: params.state,
        reason: typeof params.reason === 'string' ? params.reason.slice(0, 300) : ''
      } };
    } else if (method === 'event.ready') {
      this.lifecycle = { method, params: {
        authorized: params.authorized === true,
        storefront: typeof params.storefront === 'string' ? params.storefront.slice(0, 16) : '',
        widevine_version: typeof params.widevine_version === 'string' ? params.widevine_version.slice(0, 60) : '',
        bitrate: Number.isFinite(params.bitrate) ? params.bitrate : 0,
        requested_quality: typeof params.requested_quality === 'string' ? params.requested_quality.slice(0, 20) : '',
        dsp_ready: params.dsp_ready === true,
      } };
    } else if (method === 'event.auth_changed') {
      this.auth = { method, params: {
        authorized: params.authorized === true,
        storefront: typeof params.storefront === 'string' ? params.storefront.slice(0, 16) : ''
      } };
    } else if (method === 'event.track_state') {
      const track = {};
      for (const key of ['id', 'title', 'artist', 'album', 'artwork_url', 'status', 'repeat']) {
        if (typeof params[key] === 'string') track[key] = params[key].slice(0, 4096);
      }
      for (const key of ['duration_secs', 'position_secs', 'volume', 'bitrate']) {
        if (Number.isFinite(params[key])) track[key] = params[key];
      }
      track.shuffle = params.shuffle === true;
      this.track = { method, params: track };
    }
  }
  replay(send) {
    if (!this.lifecycle) return;
    send(this.lifecycle.method, this.lifecycle.params);
    if (this.lifecycle.method !== 'event.ready') return;
    for (const row of [this.auth, this.track]) {
      if (row) send(row.method, row.params);
    }
  }
}
module.exports = { BackendSnapshot };
