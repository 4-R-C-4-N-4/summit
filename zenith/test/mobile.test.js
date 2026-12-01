import test from 'node:test';
import assert from 'node:assert/strict';
import { createMobileApi, createMobileCall } from '../src/api/mobile.js';

test('mobile operations use typed messages and never offer compute', async () => {
  const calls = [];
  const api = createMobileApi(async message => { calls.push(message); return {}; });
  await api.sendMessage('peer', '<hello>');
  await api.sendFile({}, { peer: 'peer' });
  assert.deepEqual(calls, [
    { operation: 'sendMessage', args: { publicKey: 'peer', text: '<hello>' } },
    { operation: 'pickAndSendFile', args: { target: { peer: 'peer' } } },
  ]);
  await assert.rejects(api.submitComputeTask('peer', 'payload'), /Not available/);
  assert.equal(calls.length, 2);
});

test('mobile api is total for every DaemonContext poll() call', async () => {
  const api = createMobileApi(async () => ({}));
  // Every op DaemonContext.poll() calls (with or without .catch) must resolve
  // (not throw synchronously, not reject) so an un-implemented desktop-only
  // feature never masquerades as a disconnected daemon.
  const totalOps = ['getStatus', 'getPeers', 'getTrust', 'getFiles', 'getCacheStats', 'getSchemas', 'getServices', 'getComputeTasks'];
  for (const op of totalOps) {
    assert.equal(typeof api[op], 'function', `${op} must exist on the mobile api`);
    await api[op]();
  }
});

test('desktop-only cache/schema/service/compute reads resolve to empty defaults on mobile', async () => {
  const api = createMobileApi(async () => { throw new Error('native bridge must not be called'); });
  assert.deepEqual(await api.getCacheStats(), { chunks: 0, bytes: 0 });
  assert.deepEqual(await api.getSchemas(), { schemas: [] });
  assert.deepEqual(await api.getServices(), { services: [] });
  assert.deepEqual(await api.getComputeTasks(), { tasks: [] });
});

test('new read ops dispatch typed messages and compute/url/file ops stay rejected', async () => {
  const calls = [];
  const api = createMobileApi(async message => { calls.push(message); return {}; });
  await api.getStatus();
  await api.getTrustPending();
  await api.getMessages('peer');
  assert.deepEqual(calls, [
    { operation: 'getStatus', args: {} },
    { operation: 'getTrustPending', args: {} },
    { operation: 'getMessages', args: { peerPublicKey: 'peer' } },
  ]);
  await assert.rejects(api.getComputeTasksForPeer('peer'), /Not available/);
  await assert.rejects(api.clearCache(), /Not available/);
  await assert.rejects(api.inspectSession('id'), /Not available/);
  await assert.rejects(api.dropSession('id'), /Not available/);
});

test('replies are correlated, malformed replies ignored, and missing replies time out', async () => {
  const sent = [];
  const bridge = { postMessage: value => sent.push(JSON.parse(value)) };
  const call = createMobileCall(bridge, 20);
  const first = call({ operation: 'getStatus', args: {} });
  const second = call({ operation: 'getPeers', args: {} });
  bridge.onmessage({ data: 'garbage' });
  bridge.onmessage({ data: JSON.stringify({ id: sent[1].id, ok: true, value: [2] }) });
  bridge.onmessage({ data: JSON.stringify({ id: sent[0].id, ok: true, value: [1] }) });
  assert.deepEqual(await first, [1]);
  assert.deepEqual(await second, [2]);
  await assert.rejects(call({ operation: 'getTrust', args: {} }), /timed out/);
});
