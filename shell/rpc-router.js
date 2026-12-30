'use strict';

// Map internal renderer correlation IDs to the exact daemon connection that
// initiated them. Daemon JSON-RPC IDs are reused after reconnection.
class RpcRouter {
  constructor({ now = Date.now, maxPending = 256, ttlMs = 25000 } = {}) {
    this.now = now;
    this.maxPending = maxPending;
    this.ttlMs = ttlMs;
    this.active = null;
    this.pending = new Map();
    this.next = 0n;
  }

  begin(connection) {
    if (connection !== this.active) this.pending.clear();
    this.active = connection;
  }

  retire(connection) {
    if (connection !== this.active) return false;
    this.active = null;
    this.pending.clear();
    return true;
  }

  isCurrent(connection) {
    return connection !== null && connection === this.active &&
      !connection.destroyed && connection.writable;
  }

  send(connection, message) {
    if (!this.isCurrent(connection)) return false;
    try {
      connection.write(JSON.stringify(message) + '\n');
      return true;
    } catch (_) {
      return false;
    }
  }

  forward(connection, message, publish) {
    if (!this.isCurrent(connection)) return false;
    const hasId = message.id !== undefined && message.id !== null;
    if (!hasId) {
      try { publish(message); return true; }
      catch (_) { return false; }
    }
    const now = this.now();
    for (const [id, pending] of this.pending) {
      if (pending.expires <= now) this.pending.delete(id);
    }
    if (this.pending.size >= this.maxPending) {
      this.send(connection, { jsonrpc: '2.0', id: message.id,
        error: { code: -32003, message: 'Worker request capacity exceeded' } });
      return false;
    }
    const correlation = 'amfl:' + (++this.next).toString();
    this.pending.set(correlation, { connection, id: message.id, expires: now + this.ttlMs });
    try {
      publish({ ...message, id: correlation });
      return true;
    } catch (_) {
      this.pending.delete(correlation);
      this.send(connection, { jsonrpc: '2.0', id: message.id,
        error: { code: -32002, message: 'Worker renderer unavailable' } });
      return false;
    }
  }

  complete(message) {
    if (!message || typeof message.id !== 'string') return false;
    const pending = this.pending.get(message.id);
    if (!pending) return false;
    this.pending.delete(message.id);
    if (pending.expires <= this.now()) return false;
    return this.send(pending.connection, { ...message, id: pending.id });
  }
}

module.exports = { RpcRouter };
