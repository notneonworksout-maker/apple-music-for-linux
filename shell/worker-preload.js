const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('amflWorkerBridge', {
  onRpcRequest: (cb) => ipcRenderer.on('amfl:rpc-request', (_e, req) => cb(req)),
  sendRpcResponse: (resp) => ipcRenderer.send('amfl:rpc-response', resp),
  sendNotification: (method, params) =>
    ipcRenderer.send('amfl:rpc-notification', { method, params }),
  saveAuthToken: (token, storefront) =>
    ipcRenderer.send('amfl:save-auth', { token, storefront }),
  clearAuthToken: () => ipcRenderer.send('amfl:clear-auth'),
  getBootstrapConfig: () => ipcRenderer.invoke('amfl:bootstrap-config'),
});
