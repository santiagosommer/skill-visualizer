import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { createApp } from '../server.js';

async function setup(t) {
  let writes = 0;
  const server = await createApp({ store: { overview: async () => ({ skills: [] }), metadata: async () => { writes++; return { ok: true }; } } });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const url = `http://127.0.0.1:${server.address().port}`;
  return { url, writes: () => writes };
}

test('local API requires a session token and refuses foreign origins', async t => {
  const app = await setup(t);
  assert.equal((await fetch(app.url + '/api/overview')).status, 200);
  const { token } = await (await fetch(app.url + '/api/session')).json();
  const send = headers => fetch(app.url + '/api/metadata', { method: 'POST', headers: { 'content-type': 'application/json', ...headers }, body: '{}' });
  assert.equal((await send({})).status, 403);
  assert.equal((await send({ 'x-session-token': token, origin: 'https://example.com' })).status, 403);
  assert.equal((await send({ 'x-session-token': token, origin: app.url })).status, 200);
  assert.equal(app.writes(), 1);
});

test('rejects DNS rebinding hosts and cross-site reads', async t => {
  const app = await setup(t);
  const status = await new Promise((resolve, reject) => {
    http.get(app.url + '/api/session', { headers: { host: 'evil.example' } }, res => { res.resume(); resolve(res.statusCode); }).on('error', reject);
  });
  assert.equal(status, 403);
  assert.equal((await fetch(app.url + '/api/overview', { headers: { 'sec-fetch-site': 'cross-site' } })).status, 403);
});

test('does not expose application state or server sources', async t => {
  const app = await setup(t);
  for (const pathname of ['/.data/state.json', '/server.js', '/%2e%2e%2fserver.js', '/package.json']) assert.equal((await fetch(app.url + pathname)).status, 404);
});

test('serves the extracted browser module under the existing security policy', async t => {
  const app = await setup(t);
  const response = await fetch(app.url + '/render-content.js');
  assert.equal(response.status, 200);
  assert.match(response.headers.get('content-type'), /javascript/);
  assert.match(response.headers.get('content-security-policy'), /script-src 'self'/);
  assert.match(await response.text(), /export function markdown/);
});
