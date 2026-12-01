import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, readFile, realpath, symlink, writeFile, rm } from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { createApp } from '../server.js';

test('HTTP workflow creates, edits, detects conflict, recovers and retires a shared skill', async t => {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'skill-http-'));
  const homeDir = path.join(directory, 'home');
  await mkdir(homeDir);
  const server = await createApp({ homeDir, dataDir: path.join(directory, 'data') });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(async () => { await new Promise(resolve => server.close(resolve)); await rm(directory, { recursive: true, force: true }); });
  const base = `http://127.0.0.1:${server.address().port}`;
  const { token } = await (await fetch(base + '/api/session')).json();
  const get = async endpoint => { const response = await fetch(base + endpoint); assert.equal(response.status, 200); return response.json(); };
  const post = async (endpoint, payload, status = 200) => { const response = await fetch(base + endpoint, { method: 'POST', headers: { 'content-type': 'application/json', 'x-session-token': token }, body: JSON.stringify(payload) }); const data = await response.json(); assert.equal(response.status, status, JSON.stringify(data)); return data; };
  await post('/api/create-skill', { name: '../escape', description: 'No', body: 'No', target: 'shared' }, 400);
  const { id } = await post('/api/create-skill', { name: 'review-api', description: 'Review API changes', body: '# Review\n\nCheck input validation.', target: 'shared' });
  const overview = await get('/api/overview');
  assert.equal(overview.skills.length, 1);
  assert.equal(overview.skills[0].locations.length, 2);
  const file = await get(`/api/file?id=${id}&file=SKILL.md`);
  const next = await post('/api/save', { id, file: 'SKILL.md', content: file.content + '\nCheck authorization.\n', version: file.version });
  const history = await get(`/api/history?id=${id}&file=SKILL.md`);
  assert.equal(history.revisions[0].content, file.content);
  await writeFile(file.path, next.content + '\nExternal change.\n');
  const conflict = await post('/api/save', { id, file: 'SKILL.md', content: 'Draft', version: next.version }, 409);
  assert.equal(conflict.code, 'CONFLICT');
  assert.match(conflict.current.content, /External change/);
  const restored = await post('/api/restore-file', { id, file: 'SKILL.md', revision: history.revisions[0].id, version: conflict.current.version });
  assert.equal(restored.content, file.content);
  const archive = await post('/api/retire', { id });
  assert.equal((await get('/api/overview')).skills.length, 0);
  await post('/api/restore-skill', { archiveId: archive.id });
  assert.equal(await readFile(file.path, 'utf8'), file.content);
  assert.equal((await get('/api/overview')).skills[0].locations.length, 2);
});

test('configured library reviews use local HTTP protection, binding and one-shot tokens', async (t) => {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'skill-http-library-'));
  const homeDir = path.join(directory, 'home');
  await mkdir(homeDir);
  const server = await createApp({ homeDir, dataDir: path.join(directory, 'data') });
  t.after(async () => {
    await new Promise((resolve) => server.close(resolve));
    await rm(directory, { recursive: true, force: true });
  });
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const base = `http://127.0.0.1:${server.address().port}`;
  const { token } = await (await fetch(base + '/api/session')).json();
  async function post(endpoint, payload, headers = {}) {
    const response = await fetch(base + '/api/' + endpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', ...headers },
      body: JSON.stringify(payload)
    });
    return [response.status, await response.json()];
  }
  const input = { action: 'create', path: '~/library' };
  const auth = { 'x-session-token': token };
  const physicalHome = await realpath(homeDir);
  const parent = path.join(physicalHome, 'work');
  await mkdir(path.join(parent, 'workspace'), { recursive: true });
  await mkdir(path.join(physicalHome, '.claude'));
  await writeFile(path.join(physicalHome, 'notes.txt'), 'Not a folder');
  await symlink(parent, path.join(physicalHome, 'linked-work'), 'dir');
  assert.equal((await post('library-folders', {}))[0], 403);
  assert.equal((await post('library-folders', {}, { ...auth, Origin: 'https://invalid.example' }))[0], 403);
  assert.deepEqual(await post('library-folders', {}, auth), [200, {
    path: physicalHome, parent: null, selectable: false, folders: [{ name: 'work', path: parent }]
  }]);
  assert.deepEqual(await post('library-folders', { path: parent }, auth), [200, {
    path: parent, parent: physicalHome, selectable: true,
    folders: [{ name: 'workspace', path: path.join(parent, 'workspace') }]
  }]);
  assert.equal((await post('library-folders', { path: path.dirname(physicalHome) }, auth))[0], 403);
  assert.equal((await post('library-folders', { path: path.join(physicalHome, 'linked-work') }, auth))[0], 409);
  assert.equal((await post('library-review', input))[0], 403);
  assert.equal((await post('library-review', input, { ...auth, Origin: 'https://invalid.example' }))[0], 403);
  const [status, review] = await post('library-review', input, auth);
  assert.equal(status, 200);
  const apply = { token: review.token, rows: ['root'] };
  assert.equal((await post('library-apply', apply))[0], 403);
  assert.equal((await post('library-apply', apply, auth))[0], 200);
  const [again, failure] = await post('library-apply', apply, auth);
  assert.equal(again, 409);
  assert.equal(failure.code, 'STALE_REVIEW');
  const settings = await (await fetch(base + '/api/library-settings')).json();
  assert.equal(path.basename(settings.root), 'library');
});
