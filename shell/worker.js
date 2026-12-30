const { app, BrowserWindow, ipcMain, components, session } = require('electron');
const path = require('path');
const fs = require('fs');
const os = require('os');
const http = require('http');
const net = require('net');
const readline = require('readline');
const { RpcRouter } = require('./rpc-router');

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
app.commandLine.appendSwitch('no-zygote');
app.commandLine.appendSwitch('in-process-gpu');
app.commandLine.appendSwitch('disable-site-isolation-trials');
app.commandLine.appendSwitch('disable-extensions');
app.commandLine.appendSwitch('disable-breakpad');
app.commandLine.appendSwitch('autoplay-policy', 'no-user-gesture-required');
if (process.argv.includes('--dev')) {
  app.commandLine.appendSwitch('no-verify-widevine-cdm');
}

const CONFIG_DIR = path.join(os.homedir(), '.config', 'apple-music-for-linux');
const AUTH_PATH = path.join(CONFIG_DIR, 'auth.json');
const DEV_TOKEN_CACHE = path.join(CONFIG_DIR, 'dev-token.json');
const RUNTIME_DIR = process.env.XDG_RUNTIME_DIR
  ? path.join(process.env.XDG_RUNTIME_DIR, 'apple-music-for-linux')
  : '/tmp/apple-music-for-linux';
const WORKER_SOCK = process.env.AMFL_WORKER_SOCK || path.join(RUNTIME_DIR, 'worker.sock');

let workerWindow = null;
let authPopupWindow = null;
let localServer = null;
let socket = null;
let reconnectTimer = null;
let quitting = false;
const rpcRouter = new RpcRouter();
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
  // Immediately destroy any temporary Apple ID sign-in window once token is saved
  if (authPopupWindow && !authPopupWindow.isDestroyed()) {
    authPopupWindow.destroy();
    authPopupWindow = null;
  }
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

async function resolveDeveloperToken() {
  const override = readDeveloperTokenOverride();
  if (override) return override;

  // Reuse cached developer token if fetched within the last 12 hours
  try {
    const cached = JSON.parse(fs.readFileSync(DEV_TOKEN_CACHE, 'utf8'));
    if (cached.token && Date.now() - cached.fetchedAt < 12 * 3600 * 1000) {
      return cached.token;
    }
  } catch (_) {}

  // Fetch public Apple Music web bundle to obtain the public MusicKit JWT
  const htmlRes = await fetch('https://music.apple.com/us/browse', {
    signal: AbortSignal.timeout(10000),
    headers: { 'User-Agent': 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36' },
  });
  if (!htmlRes.ok) throw new Error(`Failed to reach music.apple.com (${htmlRes.status})`);
  const html = await htmlRes.text();

  const scriptMatch = html.match(/src="(\/assets\/index[^"]+\.js)"/);
  if (!scriptMatch) throw new Error('Could not locate MusicKit asset bundle');

  const jsRes = await fetch(`https://music.apple.com${scriptMatch[1]}`, {
    signal: AbortSignal.timeout(15000),
  });
  if (!jsRes.ok) throw new Error(`Failed to fetch MusicKit asset bundle (${jsRes.status})`);
  const jsText = await jsRes.text();

  const jwtMatch = jsText.match(/eyJ[A-Za-z0-9_-]{20,}\.eyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}/);
  if (!jwtMatch) throw new Error('Could not extract MusicKit developer JWT');

  const token = jwtMatch[0];
  ensureConfigDir();
  fs.writeFileSync(
    DEV_TOKEN_CACHE,
    JSON.stringify({ token, fetchedAt: Date.now() }, null, 2),
    { mode: 0o600 }
  );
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

    // Native Apple ID login flow on real https://music.apple.com origin:
    // captures `media-user-token` cookie -> saves (0600) -> immediately destroys temporary window!
    if (msg.method === 'auth.login') {
      openTemporaryAppleLoginWindow()
        .then((res) => {
          if (msg.id !== undefined && msg.id !== null) {
            sendSocketJson({ jsonrpc: '2.0', id: msg.id, result: res }, connection);
          }
        })
        .catch((err) => {
          if (msg.id !== undefined && msg.id !== null) {
            sendSocketJson({
              jsonrpc: '2.0',
              id: msg.id,
              error: { code: -32000, message: err.message || String(err) },
            }, connection);
          }
        });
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

function openTemporaryAppleLoginWindow() {
  return new Promise((resolve, reject) => {
    if (authPopupWindow && !authPopupWindow.isDestroyed()) {
      authPopupWindow.focus();
      resolve({ authorized: false, status: 'login_window_open' });
      return;
    }

    let settled = false;
    let pollTimer = null;

    const finish = (ok, payload) => {
      if (settled) return;
      settled = true;
      if (pollTimer) clearInterval(pollTimer);
      if (authPopupWindow && !authPopupWindow.isDestroyed()) {
        authPopupWindow.destroy();
        authPopupWindow = null;
      }
      if (ok) resolve(payload);
      else reject(new Error(payload));
    };

    authPopupWindow = new BrowserWindow({
      width: 540,
      height: 700,
      show: true,
      title: 'Sign in with Apple Music',
      autoHideMenuBar: true,
      webPreferences: {
        contextIsolation: true,
        nodeIntegration: false,
        webSecurity: true,
      },
    });

    authPopupWindow.webContents.setWindowOpenHandler(({ url }) => {
      if (isAllowedAppleAuthUrl(url)) {
        return {
          action: 'allow',
          overrideBrowserWindowOptions: {
            width: 500,
            height: 660,
            show: true,
            title: 'Sign in with Apple',
            autoHideMenuBar: true,
            webPreferences: {
              contextIsolation: true,
              nodeIntegration: false,
              webSecurity: true,
            },
          },
        };
      }
      return { action: 'deny' };
    });

    authPopupWindow.on('closed', () => {
      authPopupWindow = null;
      finish(false, 'Sign-in window closed before authorization completed');
    });

    // Watch for Apple's `media-user-token` cookie once sign-in finishes
    pollTimer = setInterval(async () => {
      try {
        const cookies = await session.defaultSession.cookies.get({ name: 'media-user-token' });
        const found = cookies.find((c) => c.value && c.value.length > 20);
        if (found) {
          const token = decodeURIComponent(found.value);
          saveAuth(token, 'us');
          if (workerWindow && !workerWindow.isDestroyed()) {
            workerWindow.webContents.send('amfl:rpc-request', {
              jsonrpc: '2.0',
              id: null,
              method: 'auth.apply_token',
              params: { token },
            });
          }
          sendSocketJson({
            jsonrpc: '2.0',
            method: 'event.auth_changed',
            params: { authorized: true, storefront: 'us' },
          });
          finish(true, { authorized: true, storefront: 'us' });
        }
      } catch (_) {}
    }, 800);

    authPopupWindow.loadURL('https://music.apple.com/login');
  });
}

function createHeadlessWorkerWindow(workerUrl) {
  // Strictly allow ONLY Widevine EME (mediaKeySystem)
  session.defaultSession.setPermissionRequestHandler((_wc, permission, callback) => {
    callback(permission === 'mediaKeySystem');
  });

  // Scope Origin/Referer rewrite STRICTLY to headless workerWindow (never touch Apple ID sign-in popups!)
  session.defaultSession.webRequest.onBeforeSendHeaders(
    { urls: ['https://*.music.apple.com/*', 'https://*.itunes.apple.com/*'] },
    (details, callback) => {
      if (workerWindow && !workerWindow.isDestroyed() && details.webContentsId === workerWindow.webContents.id) {
        details.requestHeaders['Origin'] = 'https://music.apple.com';
        details.requestHeaders['Referer'] = 'https://music.apple.com/';
      }
      callback({ requestHeaders: details.requestHeaders });
    }
  );

  // Rewrite echoed ACAO header STRICTLY for headless workerWindow requests
  session.defaultSession.webRequest.onHeadersReceived(
    { urls: ['https://*.music.apple.com/*', 'https://*.itunes.apple.com/*'] },
    (details, callback) => {
      if (workerWindow && !workerWindow.isDestroyed() && details.webContentsId === workerWindow.webContents.id) {
        const headers = { ...details.responseHeaders };
        const localOrigin = new URL(workerUrl).origin;
        for (const k of Object.keys(headers)) {
          if (k.toLowerCase() === 'access-control-allow-origin') {
            headers[k] = [localOrigin];
          }
        }
        callback({ responseHeaders: headers });
        return;
      }
      callback({ responseHeaders: details.responseHeaders });
    }
  );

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

  // Temporary visible popup ONLY for Apple ID music.authorize(), destroyed once saved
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

  workerWindow.loadURL(workerUrl);
}

ipcMain.handle('amfl:bootstrap-config', async () => {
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

ipcMain.on('amfl:save-auth', (_e, { token, storefront }) => {
  saveAuth(token, storefront);
});

ipcMain.on('amfl:clear-auth', () => {
  clearAuth();
});

ipcMain.on('amfl:rpc-response', (event, resp) => {
  if (!workerWindow || workerWindow.isDestroyed() || event.sender !== workerWindow.webContents) return;
  rpcRouter.complete(resp);
});

ipcMain.on('amfl:rpc-notification', (_e, { method, params }) => {
  sendSocketJson({ jsonrpc: '2.0', method, params });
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
