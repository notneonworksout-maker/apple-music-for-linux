const test = require('node:test');
const assert = require('node:assert/strict');
const { RpcRouter } = require('../shell/rpc-router');

function connection() {
  return { destroyed: false, writable: true, messages: [],
    write(line) { this.messages.push(JSON.parse(line)); } };
}
const request = (id, method = 'synthetic.echo') => ({ jsonrpc:'2.0', id, method });
const response = (id, result) => ({ jsonrpc:'2.0', id, result });

test('reconnect, same original ID, delayed old response cannot complete new request', () => {
  const r = new RpcRouter(), a = connection(), b = connection(), forwards = [];
  r.begin(a); r.forward(a, request(1), x => forwards.push(x));
  r.retire(a); r.begin(b); r.forward(b, request(1), x => forwards.push(x));
  assert.notEqual(forwards[0].id, forwards[1].id);
  assert.equal(r.complete(response(forwards[0].id, 'old')), false);
  assert.deepEqual(b.messages, []);
  assert.equal(r.complete(response(forwards[1].id, 'new')), true);
  assert.deepEqual(b.messages, [response(1, 'new')]);
  assert.equal(r.complete(response(forwards[1].id, 'duplicate')), false);
  assert.equal(r.retire(a), false); assert.equal(r.isCurrent(b), true);
});

test('late direct response cannot write to replacement socket', () => {
  const r = new RpcRouter(), a = connection(), b = connection();
  r.begin(a); r.begin(b);
  assert.equal(r.send(a, response(1, 'late')), false);
  assert.deepEqual(a.messages, []); assert.deepEqual(b.messages, []);
});

test('bounded pending, expiry, and publish failure', () => {
  let now = 0;
  const r = new RpcRouter({ now: () => now, maxPending: 2, ttlMs: 20 });
  const a = connection(), forwarded = []; r.begin(a);
  r.forward(a, request(1), x => forwarded.push(x));
  r.forward(a, request(2), x => forwarded.push(x));
  assert.equal(r.forward(a, request(3), x => forwarded.push(x)), false);
  assert.equal(a.messages[0].error.code, -32003);
  assert.equal(r.pending.size, 2);
  now = 20; assert.equal(r.complete(response(forwarded[0].id, 'expired')), false);
  r.forward(a, request(4), () => { throw Error('renderer gone'); });
  assert.equal(r.pending.size, 0);
  assert.equal(a.messages[1].id, 4);
  assert.equal(a.messages[1].error.code, -32002);
});

test('notifications preserve original payload and do not consume capacity', () => {
  const r = new RpcRouter(), a = connection(), forwards = [];
  const msg = { jsonrpc:'2.0', method:'synthetic.notice' };
  r.begin(a); assert.equal(r.forward(a, msg, x => forwards.push(x)), true);
  assert.deepEqual(forwards, [msg]); assert.equal(r.pending.size, 0);
  assert.equal(r.forward(a, msg, () => {throw Error('renderer gone');}), false);
  r.retire(a); assert.equal(r.forward(a, msg, x => forwards.push(x)), false);
});

test('real Unix sessions isolate delayed renderer response across daemon reconnect', async (t) => {
  const net = require('node:net');
  const fs = require('node:fs');
  const os = require('node:os');
  const path = require('node:path');
  const { once } = require('node:events');
  const readline = require('node:readline');
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'amfl-routing-'));
  const sock = path.join(folder, 'rpc.sock');
  const server = net.createServer();
  const sockets = [];
  try {
    try {
      server.listen(sock); await once(server, 'listening');
    } catch (err) {
      if ((err.code === 'EPERM' || err.code === 'EACCES') && process.env.AMFL_REQUIRE_UNIX_SOCKET !== '1') {
        t.skip('Unix socket listen is restricted in this environment; require with AMFL_REQUIRE_UNIX_SOCKET=1');
        return;
      }
      throw err;
    }
    async function pair() {
      const accepted = once(server, 'connection');
      const client = net.createConnection(sock); sockets.push(client);
      const [peer] = await accepted; sockets.push(peer);
      const lines = readline.createInterface({ input: client });
      return { client, peer, lines };
    }
    const r = new RpcRouter(), a = await pair(), b = await pair();
    const forwarded = []; const received = [];
    a.lines.on('line', line => received.push(['a', JSON.parse(line)]));
    b.lines.on('line', line => received.push(['b', JSON.parse(line)]));
    r.begin(a.peer); r.forward(a.peer, request(1), msg => forwarded.push(msg));
    r.retire(a.peer); a.client.destroy(); a.peer.destroy();
    r.begin(b.peer); r.forward(b.peer, request(1), msg => forwarded.push(msg));
    assert.equal(r.complete(response(forwarded[0].id, 'stale')), false);
    const line = once(b.lines, 'line');
    assert.equal(r.complete(response(forwarded[1].id, 'valid')), true);
    assert.deepEqual(JSON.parse((await line)[0]), response(1, 'valid'));
    assert.deepEqual(received, [['b', response(1, 'valid')]]);
    assert.equal(r.pending.size, 0);
    a.lines.close(); b.lines.close();
  } finally {
    for (const s of sockets) s.destroy();
    await new Promise(resolve => server.close(resolve));
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('worker uses receiver generation and exact renderer IPC response sender', () => {
  const source = require('node:fs').readFileSync(require('node:path').join(__dirname, '../shell/worker.js'), 'utf8');
  assert.match(source, /rpcRouter\.begin\(connection\)/);
  assert.match(source, /if \(!rpcRouter\.isCurrent\(connection\)\) return/);
  assert.match(source, /rpcRouter\.forward\(connection, msg,/);
  assert.match(source, /event\.sender === workerWindow\.webContents/);
  assert.match(source, /ipcMain\.on\('amfl:rpc-response', \(event, resp\) => \{\s+if \(!isWorkerSender\(event\)\) return/);
  assert.match(source, /rpcRouter\.complete\(resp\)/);
  assert.match(source, /if \(!rpcRouter\.retire\(connection\)\) return/);
});
