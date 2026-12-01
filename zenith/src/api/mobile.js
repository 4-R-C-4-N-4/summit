// Android supplies this narrow, asynchronous interface through an origin-checked
// WebMessage listener. It never accepts paths, URLs, headers, or credentials.
export function createMobileApi(call) {
  const invoke = (operation, args = {}) => call({ operation, args });
  const unavailable = () => Promise.reject(new Error('Not available on mobile'));
  return Object.freeze({
    getStatus: () => invoke('getStatus'),
    getPeers: () => invoke('getPeers'),
    getTrust: () => invoke('getTrust'),
    getTrustPending: () => invoke('getTrustPending'),
    trustPeer: publicKey => invoke('trustPeer', { publicKey }),
    blockPeer: publicKey => invoke('blockPeer', { publicKey }),
    getFiles: () => invoke('getFiles'),
    getMessages: peerPublicKey => invoke('getMessages', { peerPublicKey }),
    sendMessage: (publicKey, text) => invoke('sendMessage', { publicKey, text }),
    // Android owns the document picker and streams its URI; JavaScript must not
    // turn the URI into a filesystem path or send a File object over the bridge.
    sendFile: (_file, target) => invoke('pickAndSendFile', { target }),
    inspectSession: unavailable,
    dropSession: unavailable,
    // These desktop-only features have no native mobile implementation and
    // never will; DaemonContext.poll() must not treat their absence as a
    // disconnected daemon, so they resolve to the same empty defaults
    // DaemonContext falls back to on a real failure, rather than rejecting.
    getCacheStats: () => Promise.resolve({ chunks: 0, bytes: 0 }),
    clearCache: unavailable,
    getSchemas: () => Promise.resolve({ schemas: [] }),
    getServices: () => Promise.resolve({ services: [] }),
    getComputeTasks: () => Promise.resolve({ tasks: [] }),
    getComputeTasksForPeer: unavailable,
    submitComputeTask: unavailable,
  });
}

export function createMobileCall(bridge, timeoutMs = 15000) {
  let nextId = 0;
  const pending = new Map();
  bridge.onmessage = event => {
    let reply;
    try { reply = JSON.parse(event.data); } catch { return; }
    if (!reply || !Number.isSafeInteger(reply.id)) return;
    const entry = pending.get(reply.id);
    if (!entry) return;
    pending.delete(reply.id);
    clearTimeout(entry.timer);
    if (reply.ok === true) entry.resolve(reply.value);
    else entry.reject(new Error(typeof reply.error === 'string' ? reply.error : 'Mobile request failed'));
  };
  return request => new Promise((resolve, reject) => {
    const id = ++nextId;
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error('Mobile request timed out'));
    }, timeoutMs);
    pending.set(id, { resolve, reject, timer });
    try { bridge.postMessage(JSON.stringify({ id, ...request })); }
    catch (error) { clearTimeout(timer); pending.delete(id); reject(error); }
  });
}
