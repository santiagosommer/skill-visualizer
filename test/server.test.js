import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { createApp } from '../server.js';

async function setup(t) {
  let writes = 0;
  const server = await createApp({
    store: {
      overview: async () => ({ skills: [] }),
      metadata: async () => {
        writes++;
        return { ok: true };
      }
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise((resolve) => server.close(resolve)));
  const url = `http://127.0.0.1:${server.address().port}`;
  return { url, writes: () => writes };
}

test('local API requires a session token and refuses foreign origins', async (t) => {
  const app = await setup(t);
  assert.equal((await fetch(app.url + '/api/overview')).status, 200);
  const { token } = await (await fetch(app.url + '/api/session')).json();
  const send = (headers) =>
    fetch(app.url + '/api/metadata', {
      method: 'POST',
      headers: { 'content-type': 'application/json', ...headers },
      body: '{}'
    });
  assert.equal((await send({})).status, 403);
  assert.equal(
    (await send({ 'x-session-token': token, origin: 'https://example.com' }))
      .status,
    403
  );
  assert.equal(
    (await send({ 'x-session-token': token, origin: app.url })).status,
    200
  );
  assert.equal(app.writes(), 1);
});

test('rejects DNS rebinding hosts and cross-site reads', async (t) => {
  const app = await setup(t);
  const status = await new Promise((resolve, reject) => {
    http
      .get(
        app.url + '/api/session',
        { headers: { host: 'evil.example' } },
        (res) => {
          res.resume();
          resolve(res.statusCode);
        }
      )
      .on('error', reject);
  });
  assert.equal(status, 403);
  assert.equal(
    (
      await fetch(app.url + '/api/overview', {
        headers: { 'sec-fetch-site': 'cross-site' }
      })
    ).status,
    403
  );
});

test('does not expose application state or server sources', async (t) => {
  const app = await setup(t);
  for (const pathname of [
    '/.data/state.json',
    '/server.js',
    '/%2e%2e%2fserver.js',
    '/package.json'
  ])
    assert.equal((await fetch(app.url + pathname)).status, 404);
});

test('serves the extracted browser module under the existing security policy', async (t) => {
  const app = await setup(t);
  const response = await fetch(app.url + '/render-content.js');
  assert.equal(response.status, 200);
  assert.match(response.headers.get('content-type'), /javascript/);
  assert.match(
    response.headers.get('content-security-policy'),
    /script-src 'self'/
  );
  assert.match(await response.text(), /export function markdown/);
});

test('external links can open the app document but cannot read local data or mutate it', async (t) => {
  const app = await setup(t);
  const request = (pathname, headers, method = 'GET') =>
    new Promise((resolve, reject) => {
      const req = http.request(
        app.url + pathname,
        { method, headers },
        (res) => {
          res.resume();
          res.on('end', () =>
            resolve({ status: res.statusCode, headers: res.headers })
          );
        }
      );
      req.on('error', reject);
      req.end(method === 'POST' ? '{}' : undefined);
    });
  const headers = {
    'sec-fetch-site': 'cross-site',
    'sec-fetch-mode': 'navigate',
    'sec-fetch-dest': 'document'
  };
  for (const pathname of ['/', '/index.html']) {
    const response = await request(pathname, headers);
    assert.equal(response.status, 200);
    assert.match(response.headers['content-type'], /text\/html/);
    assert.equal(response.headers['access-control-allow-origin'], undefined);
  }
  for (const pathname of ['/api/session', '/api/overview', '/app.js']) {
    assert.equal((await request(pathname, headers)).status, 403);
  }
  assert.equal(
    (await request('/', { ...headers, 'sec-fetch-dest': 'iframe' })).status,
    403
  );
  assert.equal(
    (await request('/', { ...headers, 'sec-fetch-mode': 'cors' })).status,
    403
  );
  assert.equal(
    (await request('/', { ...headers, origin: 'https://example.com' })).status,
    403
  );
  const { token } = await (await fetch(app.url + '/api/session')).json();
  assert.equal(
    (
      await request(
        '/api/metadata',
        {
          ...headers,
          'content-type': 'application/json',
          'x-session-token': token
        },
        'POST'
      )
    ).status,
    403
  );
  assert.equal(app.writes(), 0);
});

test('progressive catalog accepts revision polling and refresh requires a session token', async (t) => {
  let requestedRevision;
  let refreshes = 0;
  const server = await createApp({
    store: {
      catalog: ({ revision }) => {
        requestedRevision = revision;
        return {
          skills: [],
          instructions: [],
          projects: [],
          archives: [],
          warnings: [],
          scan: { status: 'scanning', revision: 1 }
        };
      },
      refreshCatalog: () => {
        refreshes++;
        return { scan: { status: 'scanning', revision: 2 } };
      }
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise((resolve) => server.close(resolve)));
  const url = `http://127.0.0.1:${server.address().port}`;
  const result = await (await fetch(url + '/api/catalog?revision=7')).json();
  assert.equal(result.scan.status, 'scanning');
  assert.equal(requestedRevision, '7');
  const send = (token) =>
    fetch(url + '/api/refresh-library', {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-session-token': token },
      body: '{}'
    });
  assert.equal((await send('bad')).status, 403);
  const { token } = await (await fetch(url + '/api/session')).json();
  assert.equal((await send(token)).status, 200);
  assert.equal(refreshes, 1);
});
