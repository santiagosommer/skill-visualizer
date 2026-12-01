import test from 'node:test';
import assert from 'node:assert/strict';
import { createCatalog } from '../lib/application/catalog.js';

const snapshot = (id = 'personal') => ({
  skills: [{ id }],
  instructions: [],
  projects: [],
  archives: [],
  warnings: []
});
const turn = () => new Promise((resolve) => setImmediate(resolve));

function fixture() {
  let revision = 0;
  const jobs = [];
  const published = [];
  const catalog = createCatalog({
    state: () => ({ projects: [{ id: 'repo' }], archives: [] }),
    version: () => revision,
    publish: (value) => published.push(value),
    scan: (state, options) =>
      new Promise((resolve, reject) =>
        jobs.push({ state, options, resolve, reject })
      )
  });
  return { catalog, jobs, published, invalidate: () => revision++ };
}

test('cold catalog responds before scanning completes, publishes partials and avoids duplicate scans', async () => {
  const { catalog, jobs, published } = fixture();
  const first = catalog.read();
  assert.equal(first.scan.status, 'scanning');
  assert.equal(first.projects[0].id, 'repo');
  assert.deepEqual(first.skills, []);
  catalog.read();
  await turn();
  assert.equal(jobs.length, 1);
  jobs[0].options.onProgress(snapshot());
  const partial = catalog.read();
  assert.equal(partial.skills[0].id, 'personal');
  assert.equal(partial.scan.status, 'scanning');
  assert.equal(
    catalog.read({ revision: partial.scan.revision }).unchanged,
    true
  );
  jobs[0].resolve(snapshot('project'));
  await turn();
  assert.equal(catalog.read().scan.status, 'complete');
  assert.equal(catalog.read().skills[0].id, 'project');
  assert.equal(published.length, 2);
});

test('warm refresh keeps known files until completion removes missing records', async () => {
  const { catalog, jobs } = fixture();
  catalog.read();
  await turn();
  jobs[0].resolve(snapshot('old'));
  await turn();
  const warm = catalog.refresh();
  assert.equal(warm.skills[0].id, 'old');
  await turn();
  jobs[1].options.onProgress(snapshot('new'));
  assert.deepEqual(
    catalog.read().skills.map((x) => x.id),
    ['old', 'new']
  );
  jobs[1].resolve(snapshot('new'));
  await turn();
  assert.deepEqual(
    catalog.read().skills.map((x) => x.id),
    ['new']
  );
});

test('mutations supersede old scan results and errors can be retried', async () => {
  const { catalog, jobs, invalidate, published } = fixture();
  catalog.read();
  await turn();
  invalidate();
  catalog.read();
  await turn();
  jobs[0].options.onProgress(snapshot('stale'));
  jobs[0].resolve(snapshot('stale'));
  await turn();
  assert.equal(published.length, 0);
  jobs[1].reject(new Error('offline'));
  await turn();
  assert.equal(catalog.read().scan.status, 'error');
  catalog.refresh();
  await turn();
  jobs[2].resolve(snapshot('current'));
  await turn();
  assert.equal(catalog.read().scan.status, 'complete');
  assert.equal(catalog.read().skills[0].id, 'current');
});
