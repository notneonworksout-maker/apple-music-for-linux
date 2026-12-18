const { app, BrowserWindow, ipcMain, components, session } = require('electron');
const path = require('path');
const fs = require('fs');
const os = require('os');
const http = require('http');
const net = require('net');
const readline = require('readline');

// Phase 1 strict headless audio-only configuration (~95-120 MB RAM, zero duplicate MPRIS2)
app.disableHardwareAcceleration();
app.commandLine.appendSwitch('disable-gpu');
app.commandLine.appendSwitch('disable-gpu-compositing');
app.commandLine.appendSwitch('disable-software-rasterizer');
app.commandLine.appendSwitch('js-flags', '--max-old-space-size=96');
app.commandLine.appendSwitch('disk-cache-size', '1');
app.commandLine.appendSwitch(
  'disable-features',
  'HardwareMediaKeyHandling,MediaSessionService,BackForwardCache,Translate,Spellcheck'
);
app.commandLine.appendSwitch('no-zygote');
app.commandLine.appendSwitch('in-process-gpu');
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
let rendererReady = false;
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

function sendSocketJson(obj) {
  if (socket && !socket.destroyed && socket.writable) {
    socket.write(JSON.stringify(obj) + '\n');
  }
}

function connectToDaemon() {
  if (!rendererReady) return;
  if (reconnectTimer) {
    clearTimeout(reconnectTimer);
    reconnectTimer = null;
  }
  if (socket && !socket.destroyed) return;

  socket = net.createConnection(WORKER_SOCK);
  const rl = readline.createInterface({ input: socket });

  socket.on('connect', () => {
    console.log('[amfl-worker] Connected to apple-music-daemon over Unix socket:', WORKER_SOCK);
  });

  rl.on('line', (line) => {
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
      workerWindow.webContents.send('amfl:rpc-request', msg);
    } else if (msg.id !== undefined && msg.id !== null) {
      sendSocketJson({
        jsonrpc: '2.0',
        id: msg.id,
        error: { code: -32002, message: 'Headless worker renderer not ready' },
      });
    }
  });

  const scheduleReconnect = () => {
    if (reconnectTimer) return;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      connectToDaemon();
    }, 1000);
  };

  socket.on('error', scheduleReconnect);
  socket.on('close', scheduleReconnect);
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

  workerWindow.webContents.on('will-navigate', (event, target) => {
    if (target !== workerUrl) event.preventDefault();
  });
  workerWindow.webContents.on('render-process-gone', (_event, details) => {
    rendererReady = false;
    console.warn('[amfl-worker] Renderer exited:', details.reason);
    if (socket) socket.destroy();
    setTimeout(() => {
      if (workerWindow && !workerWindow.isDestroyed()) workerWindow.reload();
    }, 2000);
  });
  workerWindow.loadURL(workerUrl);
}

ipcMain.handle('amfl:bootstrap-config', async (event) => {
  if (!workerWindow || workerWindow.isDestroyed() ||
      event.senderFrame !== workerWindow.webContents.mainFrame) {
    throw new Error('Unexpected bootstrap caller');
  }
  // The renderer has installed its RPC listener before requesting config.
  rendererReady = true;
  connectToDaemon();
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

ipcMain.on('amfl:rpc-response', (_e, resp) => {
  sendSocketJson(resp);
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
  });

  app.on('window-all-closed', (e) => {
    // Keep headless worker alive when auth popup closes
    e.preventDefault();
  });

  app.on('before-quit', () => {
    if (localServer) localServer.close();
    if (socket && !socket.destroyed) socket.destroy();
  });
}
