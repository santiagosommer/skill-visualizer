import test from 'node:test';
import assert from 'node:assert/strict';
import { createLibrary } from '../lib/application/library.js';
import { createPersonalWorkflows } from '../lib/application/personal-library.js';

test('turning off an external link reports continuing exposure for a disconnected client', async () => {
  const selection = { mode: 'explicit', clients: ['kiro'] };
  const entry = { id: 'review', path: 'skills/review', selection };
  const root = {
    root: '/library', value: { version: 1, id: 'library', skills: [entry] }, location: {}, skills: {}
  };
  const item = { ...entry, name: 'review', folder: '/library/skills/review', relative: entry.path, status: 'registered' };
  const library = createPersonalWorkflows({
    getState: () => ({ personalLibrary: { active: { id: 'library' }, clients: {}, libraries: {} } }),
    newId: () => 'review-token',
    now: () => '2026-12-01',
    port: {
      assertReady() {},
      active: async () => root,
      inventory: async () => [item],
      tree: async () => ({ version: 'version' }),
      manifestStep: () => ({ kind: 'manifest' }),
      clientRoot: async (client) => ({ client, safe: true, missing: [] }),
      link: async (profile) => ({
        status: profile.client === 'kiro' ? 'foreign-matching' : 'missing',
        file: `/${profile.client}/skills/review`, target: item.folder
      })
    }
  });
  const review = await library.review({ action: 'policy', id: item.id, selection: { mode: 'explicit', clients: [] } });
  const row = review.rows.find(({ status }) => status === 'foreign-matching');
  assert.equal(row.path, '/kiro/skills/review');
  assert.equal(row.enabled, false);
  assert.equal(row.operation, undefined);
  assert.match(row.message, /remain/);
  assert.equal(review.rows.filter(({ enabled }) => enabled).length, 1);
});

async function fixture() {
  const item = {
    id: 'skill',
    kind: 'skill',
    scope: 'personal',
    writable: true,
    name: 'Review',
    content: 'first',
    path: '/skill/SKILL.md'
  };
  let persisted = { projects: [], metadata: {}, archives: [] };
  let current = { content: 'first', version: 'v1', path: item.path };
  let revisions = [];
  let rejectState = false;
  const events = [];
  const ports = {
    discovery: {
      scan: async (state) => ({
        skills: [{ ...item, ...state.metadata.skill }],
        instructions: [],
        projects: state.projects,
        archives: state.archives
      })
    },
    localData: {
      loadState: async () => structuredClone(persisted),
      saveState: async (state) => {
        if (rejectState) throw new Error('Storage unavailable');
        persisted = structuredClone(state);
      },
      readHistory: async () => structuredClone(revisions),
      writeHistory: async (id, file, next) => {
        events.push('history');
        revisions = structuredClone(next);
      }
    },
    workspace: {
      resolveFile: async () => item.path,
      readFile: async () => ({ ...current }),
      replaceFile: async (record, file, previous, content) => {
        events.push('replace');
        assert.equal(previous.version, current.version);
        current = { content, version: 'v2', path: item.path };
        return { ...current };
      }
    },
    newId: () => 'revision-id',
    now: () => '2026-11-30T12:00:00.000Z'
  };
  const library = await createLibrary(ports);
  return {
    library,
    ports,
    item,
    events,
    revisions: () => revisions,
    persisted: () => persisted,
    failState: (value) => {
      rejectState = value;
    }
  };
}

test('application backs up before replacing and rejects concurrent stale writes through injected ports', async () => {
  const { library, events, revisions } = await fixture();
  const results = await Promise.allSettled(
    ['second', 'third'].map((content) =>
      library.saveFile({
        id: 'skill',
        file: 'SKILL.md',
        content,
        version: 'v1'
      })
    )
  );
  assert.equal(results[0].status, 'fulfilled');
  assert.equal(results[1].status, 'rejected');
  assert.equal(results[1].reason.code, 'CONFLICT');
  assert.equal(results[1].reason.current.content, 'second');
  assert.deepEqual(events, ['history', 'replace']);
  assert.deepEqual(revisions(), [
    {
      id: 'revision-id',
      createdAt: '2026-11-30T12:00:00.000Z',
      content: 'first'
    }
  ]);
});

test('application denies writes to readonly sources before touching file ports', async () => {
  const { library, item, ports, events } = await fixture();
  item.writable = false;
  ports.workspace.readFile = () =>
    assert.fail('A readonly mutation must not read a target');
  await assert.rejects(
    library.saveFile({
      id: 'skill',
      file: 'SKILL.md',
      content: 'second',
      version: 'v1'
    }),
    { status: 403 }
  );
  assert.deepEqual(events, []);
});

test('failed history persistence prevents replacement and the mutation queue recovers', async () => {
  const { library, ports, events } = await fixture();
  const writeHistory = ports.localData.writeHistory;
  ports.localData.writeHistory = async () => {
    throw new Error('History unavailable');
  };
  await assert.rejects(
    library.saveFile({
      id: 'skill',
      file: 'SKILL.md',
      content: 'second',
      version: 'v1'
    }),
    /History unavailable/
  );
  assert.deepEqual(events, []);
  ports.localData.writeHistory = writeHistory;
  const saved = await library.saveFile({
    id: 'skill',
    file: 'SKILL.md',
    content: 'second',
    version: 'v1'
  });
  assert.equal(saved.content, 'second');
});

test('failed state persistence does not publish metadata and later mutations can succeed', async () => {
  const { library, failState, persisted } = await fixture();
  failState(true);
  await assert.rejects(
    library.metadata({ id: 'skill', favorite: true }),
    /Storage unavailable/
  );
  assert.equal((await library.overview()).skills[0].favorite, undefined);
  assert.deepEqual(persisted().metadata, {});
  failState(false);
  await library.metadata({
    id: 'skill',
    tags: [' code ', 'code'],
    favorite: true
  });
  assert.deepEqual(persisted().metadata.skill, {
    category: '',
    tags: ['code'],
    favorite: true
  });
});

test('copy rewrites the freshly copied content and records provenance after installation', async () => {
  const { library, ports, item, persisted } = await fixture();
  item.description = 'Review changes';
  item.source = 'Plugin';
  item.writable = false;
  ports.workspace.installSkill = async (
    { source, rewrite },
    recordInstalled
  ) => {
    assert.equal(source.id, item.id);
    const fresh =
      '---\nname: old\ndescription: New description\n---\nFresh instructions';
    assert.equal(
      rewrite(fresh),
      fresh.replace('name: old', 'name: personal-review')
    );
    assert.deepEqual(persisted().metadata, {});
    await recordInstalled({ id: 'copy' });
    return { id: 'copy' };
  };
  assert.deepEqual(
    await library.copySkill({ id: 'skill', name: 'personal-review' }),
    { id: 'copy' }
  );
  assert.deepEqual(persisted().metadata.copy.copiedFrom, {
    name: item.name,
    path: item.path,
    source: 'Plugin',
    copiedAt: '2026-11-30T12:00:00.000Z'
  });
});

test('selection reuses discovery while file reads stay live and refresh rescans', async () => {
  const { library, ports } = await fixture();
  let scans = 0;
  const scan = ports.discovery.scan;
  ports.discovery.scan = async (state) => {
    scans++;
    return scan(state);
  };
  ports.workspace.fileList = async () => [{ path: 'SKILL.md', size: 5 }];
  await library.overview();
  await library.detail('skill');
  assert.equal((await library.readFile('skill', 'SKILL.md')).content, 'first');
  await library.history('skill', 'SKILL.md');
  assert.equal(scans, 1);
  ports.workspace.readFile = async () => ({
    content: 'External edit',
    version: 'v2',
    path: '/skill/SKILL.md'
  });
  assert.equal(
    (await library.readFile('skill', 'SKILL.md')).content,
    'External edit'
  );
  assert.equal(scans, 1);
  await library.overview();
  assert.equal(scans, 2);
});

test('writes rediscover permissions even after a catalog has been cached', async () => {
  const { library, item, ports } = await fixture();
  let scans = 0;
  const scan = ports.discovery.scan;
  ports.discovery.scan = async (state) => {
    scans++;
    return scan(state);
  };
  await library.overview();
  item.writable = false;
  ports.workspace.readFile = () =>
    assert.fail('Readonly source must not be touched');
  await assert.rejects(
    library.saveFile({
      id: 'skill',
      file: 'SKILL.md',
      content: 'draft',
      version: 'v1'
    }),
    { status: 403 }
  );
  assert.equal(scans, 2);
});

test('published files remain readable while the full background scan is still blocked', async () => {
  const { library, ports } = await fixture();
  let finish;
  const gate = new Promise((resolve) => {
    finish = resolve;
  });
  const scan = ports.discovery.scan;
  let fullScans = 0;
  ports.discovery.scan = async (state, { onProgress } = {}) => {
    if (!onProgress) {
      fullScans++;
      return scan(state);
    }
    const partial = await scan(state);
    onProgress(partial);
    await gate;
    return partial;
  };
  ports.workspace.fileList = async () => [{ path: 'SKILL.md', size: 5 }];
  try {
    assert.equal(library.catalog().scan.status, 'scanning');
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal((await library.detail('skill')).item.id, 'skill');
    assert.equal(
      (await library.readFile('skill', 'SKILL.md')).content,
      'first'
    );
    assert.equal(fullScans, 0);
    assert.equal(library.catalog().scan.status, 'scanning');
  } finally {
    finish();
  }
});
