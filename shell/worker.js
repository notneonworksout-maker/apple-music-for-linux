const { app, BrowserWindow, ipcMain, components, session } = require('electron');
const path = require('path');
const fs = require('fs');
const os = require('os');
const http = require('http');
const net = require('net');
const readline = require('readline');
const { RpcRouter } = require('./rpc-router');
const { BackendSnapshot } = require('./backend-state');

// Phase 1 strict headless audio-only configuration (~95-120 MB RAM, zero duplicate MPRIS2)
app.disableHardwareAcceleration();
app.commandLine.appendSwitch('disable-gpu');
app.commandLine.appendSwitch('disable-gpu-compositing');
app.commandLine.appendSwitch('disable-software-rasterizer');
app.commandLine.appendSwitch('renderer-process-limit', '1');
app.commandLine.appendSwitch('js-flags', '--max-old-space-size=96');
app.commandLine.appendSwitch('disk-cache-size', '1');
app.commandLine.appendSwitch(
  'disable-features',
  'HardwareMediaKeyHandling,MediaSessionService,BackForwardCache,Translate,Spellcheck'
);
app.commandLine.appendSwitch('disable-extensions');
app.commandLine.appendSwitch('disable-breakpad');

const CONFIG_DIR = path.join(os.homedir(), '.config', 'apple-music-for-linux');
const AUTH_PATH = path.join(CONFIG_DIR, 'auth.json');
const RUNTIME_DIR = process.env.XDG_RUNTIME_DIR && process.env.XDG_RUNTIME_DIR.trim()
  ? path.join(process.env.XDG_RUNTIME_DIR, 'apple-music-for-linux')
  : '/tmp/apple-music-for-linux-' + process.getuid();
const WORKER_SOCK = process.env.AMFL_WORKER_SOCK || path.join(RUNTIME_DIR, 'worker.sock');

let workerWindow = null;
let authPopupWindow = null;
let localServer = null;
let socket = null;
let reconnectTimer = null;
let quitting = false;
const rpcRouter = new RpcRouter();
const backendSnapshot = new BackendSnapshot();
let connectedSocket = null;
let widevineVersion = 'unknown';

function ensureConfigDir() {
  fs.mkdirSync(CONFIG_DIR, { recursive: true, mode: 0o700 });
}

function readSavedAuth() {
  try {
    const raw = fs.readFileSync(AUTH_PATH, 'utf8');
    return JSON.parse(raw);
  } catch (_) {
    return { token: '', storefront: 'us' };
  }
}

function saveAuth(token, storefront) {
  ensureConfigDir();
  fs.writeFileSync(
    AUTH_PATH,
    JSON.stringify({ token, storefront: storefront || 'us', savedAt: Date.now() }, null, 2),
    { mode: 0o600 }
  );
}

function clearAuth() {
  try {
    fs.unlinkSync(AUTH_PATH);
  } catch (_) {}
}

function readDeveloperTokenOverride() {
  try {
    const cfg = fs.readFileSync(path.join(CONFIG_DIR, 'config.toml'), 'utf8');
    const match = cfg.match(/^\s*developer_token\s*=\s*"([^"]+)"/m);
    if (match && match[1]) return match[1].trim();
  } catch (_) {}
  return null;
}

function resolveDeveloperToken() {
  // Use a developer token provisioned by the application owner through
  // Apple's documented MusicKit developer process. Never scrape another
  // site's public bundle or reuse its token.
  const token = readDeveloperTokenOverride();
  if (!token) throw new Error('Configure your own MusicKit developer_token in config.toml');
  return token;
}

function isAllowedAppleAuthUrl(rawUrl) {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol !== 'https:') return false;
    const host = parsed.hostname.toLowerCase();
    return (
      host === 'apple.com' ||
      host.endsWith('.apple.com') ||
      host === 'icloud.com' ||
      host.endsWith('.icloud.com')
    );
  } catch (_) {
    return false;
  }
}

function startLocalWorkerServer() {
  return new Promise((resolve, reject) => {
    const htmlPath = path.join(__dirname, 'worker.html');
    localServer = http.createServer((req, res) => {
      if (req.url === '/' || req.url === '/worker.html') {
        fs.readFile(htmlPath, (err, data) => {
          if (err) {
            res.writeHead(500);
            res.end('Missing worker.html');
            return;
          }
          res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
          res.end(data);
        });
      } else {
        res.writeHead(404);
        res.end();
      }
    });
    localServer.on('error', reject);
    localServer.listen(0, '127.0.0.1', () => {
      const addr = localServer.address();
      resolve(`http://127.0.0.1:${addr.port}/worker.html`);
    });
  });
}

function sendSocketJson(obj, connection = socket) {
  return rpcRouter.send(connection, obj);
}

function connectToDaemon() {
  if (quitting) return;
  if (reconnectTimer) {
    clearTimeout(reconnectTimer);
    reconnectTimer = null;
  }
  if (socket && !socket.destroyed) return;

  const connection = net.createConnection(WORKER_SOCK);
  socket = connection;
  rpcRouter.begin(connection);
  const rl = readline.createInterface({ input: connection });

  connection.on('connect', () => {
    if (connection !== socket) return;
    connectedSocket = connection;
    backendSnapshot.replay((method, params) => sendSocketJson({ jsonrpc: '2.0', method, params }, connection));
    console.log('[amfl-worker] Connected to apple-music-daemon over Unix socket:', WORKER_SOCK);
  });

  rl.on('line', (line) => {
    if (!rpcRouter.isCurrent(connection)) return;
    const trimmed = line.trim();
    if (!trimmed) return;
    let msg;
    try {
      msg = JSON.parse(trimmed);
    } catch (_) {
      return;
    }

    if (msg.method === 'worker.shutdown') {
      app.quit();
      return;
    }

    if (workerWindow && !workerWindow.isDestroyed()) {
      rpcRouter.forward(connection, msg, (forwarded) =>
        workerWindow.webContents.send('amfl:rpc-request', forwarded));
    } else if (msg.id !== undefined && msg.id !== null) {
      sendSocketJson({
        jsonrpc: '2.0',
        id: msg.id,
        error: { code: -32002, message: 'Headless worker renderer not ready' },
      }, connection);
    }
  });

  const scheduleReconnect = () => {
    if (!rpcRouter.retire(connection)) return;
    if (socket === connection) socket = null;
    if (connectedSocket === connection) connectedSocket = null;
    rl.close();
    if (!connection.destroyed) connection.destroy();
    if (quitting || reconnectTimer) return;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      connectToDaemon();
    }, 1000);
  };

  connection.on('error', scheduleReconnect);
  connection.on('close', scheduleReconnect);
}

function createHeadlessWorkerWindow(workerUrl) {
  backendSnapshot.reset();
  // Allow the standard encrypted media capability of this installed runtime
  // only for the worker. No origin, referer or response-header rewriting.
  session.defaultSession.setPermissionRequestHandler((webContents, permission, callback) => {
    callback(Boolean(workerWindow && !workerWindow.isDestroyed() &&
      webContents === workerWindow.webContents && permission === 'mediaKeySystem'));
  });

  workerWindow = new BrowserWindow({
    width: 1,
    height: 1,
    show: false,
    skipTaskbar: true,
    webPreferences: {
      preload: path.join(__dirname, 'worker-preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      webSecurity: true,
      plugins: true,
      backgroundThrottling: false,
      spellcheck: false,
    },
  });

  // Normal MusicKit user authorization popup. The provider owns login flow.
  workerWindow.webContents.setWindowOpenHandler(({ url }) => {
    if (isAllowedAppleAuthUrl(url)) {
      return {
        action: 'allow',
        overrideBrowserWindowOptions: {
          width: 480,
          height: 640,
          show: true,
          title: 'Sign in with Apple Music',
          autoHideMenuBar: true,
          webPreferences: {
            contextIsolation: true,
            nodeIntegration: false,
            webSecurity: true,
            sandbox: true,
          },
        },
      };
    }
    return { action: 'deny' };
  });

  workerWindow.webContents.on('did-create-window', (childWin) => {
    authPopupWindow = childWin;
    childWin.on('closed', () => {
      if (authPopupWindow === childWin) authPopupWindow = null;
    });
  });

  workerWindow.webContents.on('will-navigate', (event, url) => {
    try {
      if (new URL(url).origin !== new URL(workerUrl).origin) event.preventDefault();
    } catch (_) { event.preventDefault(); }
  });
  workerWindow.webContents.on('render-process-gone', () => {
    const params = { state: 'failed', reason: 'Playback renderer disconnected' };
    backendSnapshot.record('event.backend_state', params);
    if (connectedSocket) sendSocketJson({ jsonrpc: '2.0', method: 'event.backend_state', params }, connectedSocket);
  });
  workerWindow.loadURL(workerUrl);
}

function isWorkerSender(event) {
  return Boolean(workerWindow && !workerWindow.isDestroyed() &&
    event.sender === workerWindow.webContents);
}

ipcMain.handle('amfl:bootstrap-config', async (event) => {
  if (!isWorkerSender(event)) throw new Error('Worker bootstrap denied');
  const saved = readSavedAuth();
  let developerToken = '';
  try {
    developerToken = await resolveDeveloperToken();
  } catch (err) {
    console.error('[amfl-worker] Developer token resolution error:', err.message);
  }
  return {
    developerToken,
    musicUserToken: saved.token || '',
    storefront: saved.storefront || 'us',
    widevineVersion,
  };
});

ipcMain.on('amfl:save-auth', (event, { token, storefront }) => {
  if (!isWorkerSender(event)) return;
  saveAuth(token, storefront);
});

ipcMain.on('amfl:clear-auth', (event) => {
  if (!isWorkerSender(event)) return;
  clearAuth();
});

ipcMain.on('amfl:rpc-response', (event, resp) => {
  if (!isWorkerSender(event)) return;
  rpcRouter.complete(resp);
});

ipcMain.on('amfl:rpc-notification', (event, { method, params }) => {
  if (!isWorkerSender(event)) return;
  backendSnapshot.record(method, params);
  if (connectedSocket) sendSocketJson({ jsonrpc: '2.0', method, params }, connectedSocket);
});

const gotLock = app.requestSingleInstanceLock();
if (!gotLock) {
  app.quit();
} else {
  app.whenReady().then(async () => {
    if (components && typeof components.whenReady === 'function') {
      try {
        await components.whenReady();
        const status = components.status();
        const wv = Object.values(status || {}).find(
          (c) => c && c.name && c.name.toLowerCase().includes('widevine')
        );
        widevineVersion = (wv && wv.version) || 'ready';
        console.log('[amfl-worker] Widevine CDM ready:', widevineVersion);
      } catch (err) {
        console.warn('[amfl-worker] Widevine readiness warning:', err.message);
      }
    }

    const workerUrl = await startLocalWorkerServer();
    createHeadlessWorkerWindow(workerUrl);
    connectToDaemon();
  });

  app.on('window-all-closed', (e) => {
    // Keep headless worker alive when auth popup closes
    e.preventDefault();
  });

  app.on('before-quit', () => {
    quitting = true;
    if (reconnectTimer) clearTimeout(reconnectTimer);
    reconnectTimer = null;
    if (localServer) localServer.close();
    if (socket) {
      rpcRouter.retire(socket);
      if (!socket.destroyed) socket.destroy();
    }
  });
}
